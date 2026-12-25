//! What is drawn beside its source: of which part of a block, when it is drawn
//! anew, and what is shown until then.

use std::{ops::Range, sync::Arc};

use crate::{
    block::Laid,
    document::{BlockId, TextRevision},
    externals::Look as Answer,
    frame::Millis,
    math,
    reveal::{Reveal, cell_around},
    shown::Thing,
    source::model::{Body, Fence, Kind, What},
    text::Style,
};

/// The least time between two tries, in milliseconds.
const INTERVAL: u64 = 100;

/// How a preview stands to its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewState {
    /// It shows the source.
    Current,
    /// The source is newer than what it shows, or a diagram is not drawn yet.
    /// Something else comes by itself.
    Waiting,
    /// The source cannot be drawn. It shows the last one that could.
    Dimmed,
    /// The source cannot be drawn, and nothing was before. It is as high as a line
    /// of text.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Of {
    Formula,
    Diagram,
    Table,
}

/// Something in a block that can have a preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Subject {
    pub of: Of,
    /// Relative to the block, without a line ending behind it.
    pub range: Range<u32>,
}

impl Subject {
    fn whole(of: Of, source: &str) -> Self {
        let end = source.trim_end_matches(['\n', '\r']).len();
        Self {
            of,
            range: 0..end as u32,
        }
    }

    /// Whether it is a part of a text and not a block.
    pub fn is_inline(&self, body: &Body) -> bool {
        self.of == Of::Formula && body.kind != Kind::Math
    }

    /// What `selection` is inside of and has its preview below the source. Both
    /// ends count. The selection begins in the block that starts at `at`.
    pub fn companion(
        source: &str,
        body: &Body,
        reveal: &Reveal,
        at: usize,
        selection: &Range<usize>,
    ) -> Option<Self> {
        let whole = match body.kind {
            Kind::Paragraph | Kind::Heading { .. } => {
                return Self::formula(body, at, selection, true);
            }
            Kind::Math => Self::whole(Of::Formula, source),
            Kind::Code {
                fence: Fence::Mermaid,
                ..
            } => Self::whole(Of::Diagram, source),
            Kind::Table { .. } if *reveal == Reveal::All => {
                // Of a table a caret is inside anywhere, and a selection in a cell.
                let is_inside = selection.is_empty() || cell_around(body, at, selection).is_some();
                is_inside.then(|| Self::whole(Of::Table, source))?
            }
            _ => return None,
        };
        (selection.end <= at + whole.range.end as usize).then_some(whole)
    }

    /// The same for one that floats beside the line. In a table that is any
    /// formula, since there is no room below one in a cell.
    pub fn float(body: &Body, at: usize, selection: &Range<usize>) -> Option<Self> {
        match body.kind {
            Kind::Paragraph | Kind::Heading { .. } => Self::formula(body, at, selection, false),
            Kind::Table { .. } => [false, true]
                .into_iter()
                .find_map(|display| Self::formula(body, at, selection, display)),
            _ => None,
        }
    }

    /// The first formula in the text that has all of `selection` in it. O(log
    /// spans + marks).
    fn formula(body: &Body, at: usize, selection: &Range<usize>, is_display: bool) -> Option<Self> {
        let start = selection.start - at;
        let end = selection.end - at;
        // One can end where the selection begins.
        let near = body.spans_from(start.saturating_sub(1));
        let mut near = near.take_while(|(range, _)| range.start <= start);
        let (range, _) = near.find(|(range, what)| {
            let is_it = matches!(what, What::Math { display, .. } if *display == is_display);
            is_it && start <= range.end && end <= range.end
        })?;
        let range = range.start as u32..range.end as u32;
        (!body.in_images()(range.start)).then_some(Self {
            of: Of::Formula,
            range,
        })
    }
}

/// A subject by itself, laid out.
#[derive(Clone, Debug)]
pub(crate) struct Shot {
    /// The text that it is of, and where it was there.
    pub revision: TextRevision,
    pub place: Place,
    pub laid: Arc<Laid>,
}

/// What a try has led to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Good,
    /// A diagram without a size.
    Open,
    Bad,
    /// There is nothing to show, and that is right.
    Empty,
}

impl Verdict {
    fn of(of: Of, laid: &Laid) -> Self {
        let has_error = || laid.shown.looks.iter().any(|l| l.style.has(Style::ERROR));
        match laid.shown.objects.first().map(|object| &object.thing) {
            _ if of == Of::Table => Self::Good,
            Some(Thing::Formula(formula)) => {
                debug_assert!(!matches!(
                    formula.state,
                    math::State::Blank | math::State::Failed
                ));
                Self::Good
            }
            Some(Thing::Diagram(seen)) => match seen.look {
                Answer::Open => Self::Open,
                Answer::Ready(_) => Self::Good,
                Answer::Failed => Self::Bad,
                Answer::Blocked => Self::Empty,
            },
            // The source of a formula, as text.
            _ if has_error() => Self::Bad,
            _ => Self::Empty,
        }
    }
}

/// The preview of one subject, as long as the selection is inside of it.
#[derive(Clone, Debug)]
pub(crate) struct Picture {
    /// Where the subject is in the text of the last update.
    pub place: Place,
    /// The source of the last try, when it was, and what came of it.
    source: String,
    tried: Millis,
    last: Shot,
    verdict: Verdict,
    /// Of a diagram: the source and the body of its block at the last try, since
    /// the host answers later, and often after the next letter.
    pub asked: Option<(String, Box<Body>)>,
    /// What was good before that, if it was not good itself. Else it would hold
    /// images that nobody sees.
    good: Option<Shot>,
    /// The subject has another source now.
    is_late: bool,
}

/// Where a subject is in a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub subject: Subject,
    pub block: usize,
    pub id: BlockId,
    /// The start of the block.
    pub at: usize,
    /// In how many containers it is.
    pub depth: usize,
}

impl Place {
    pub fn range(&self) -> Range<usize> {
        let Range { start, end } = self.subject.range;
        self.at + start as usize..self.at + end as usize
    }
}

impl Picture {
    /// The first try, or the next one after `old`.
    pub fn new(
        old: Option<Self>,
        place: Place,
        (block, body): (&str, &Body),
        now: Millis,
        last: Shot,
    ) -> Self {
        let Range { start, end } = place.subject.range;
        let source = &block[start as usize..end as usize];
        let verdict = Verdict::of(place.subject.of, &last.laid);
        // Another state of a picture, or another number, is no new try.
        let same = old.as_ref().filter(|old| old.source == source);
        let tried = same.map_or(now, |old| old.tried);
        let good = old.and_then(|old| match old.verdict {
            Verdict::Good => Some(old.last),
            _ => old.good,
        });
        Self {
            asked: (place.subject.of == Of::Diagram)
                .then(|| (block.to_owned(), Box::new(body.clone()))),
            place,
            source: source.to_owned(),
            tried,
            last,
            good: good.filter(|_| matches!(verdict, Verdict::Open | Verdict::Bad)),
            verdict,
            is_late: false,
        }
    }

    pub fn is_of(&self, source: &str) -> bool {
        self.source == source
    }

    /// Whether another source can be tried. A clock that was set back stops
    /// nothing.
    pub fn is_due(&self, now: Millis) -> bool {
        now < self.tried || now.0 - self.tried.0 >= INTERVAL
    }

    /// When that will be, if there is another one.
    pub fn next(&self) -> Option<Millis> {
        let next = Millis(self.tried.0.saturating_add(INTERVAL));
        self.is_late.then_some(next)
    }

    /// The same try with the answer of the host.
    pub fn answered(mut self, laid: Laid) -> Self {
        self.last.laid = Arc::new(laid);
        self.verdict = Verdict::of(self.place.subject.of, &self.last.laid);
        if matches!(self.verdict, Verdict::Good | Verdict::Empty) {
            self.good = None;
        }
        self
    }

    /// Keeps what it shows, for a source or a block that is another one by now.
    pub fn wait(self, place: Place) -> Self {
        Self {
            place,
            is_late: true,
            ..self
        }
    }

    /// Keeps what it shows, for the same source in the text of `revision`.
    ///
    /// **Pre:** its block is the same one.
    pub fn stay(mut self, place: Place, revision: TextRevision) -> Self {
        self.last.revision = revision;
        self.last.place = place.clone();
        Self {
            place,
            is_late: false,
            ..self
        }
    }

    /// Where the subject was in the text that the last try is of.
    pub fn shown_at(&self) -> &Place {
        &self.last.place
    }

    /// The last try, to see whether it still holds.
    pub fn last(&self) -> &Laid {
        &self.last.laid
    }

    /// `None` if there is nothing to show.
    pub fn state(&self) -> Option<PreviewState> {
        Some(match (self.verdict, self.is_late, &self.good) {
            (Verdict::Empty, ..) => return None,
            (Verdict::Good, false, _) => PreviewState::Current,
            (Verdict::Good, true, _) | (Verdict::Open, ..) => PreviewState::Waiting,
            (Verdict::Bad, _, Some(_)) => PreviewState::Dimmed,
            (Verdict::Bad, _, None) => PreviewState::Failed,
        })
    }

    /// What it shows. `None` if that is nothing or only a mark.
    pub fn shot(&self) -> Option<&Shot> {
        match self.verdict {
            Verdict::Good => Some(&self.last),
            Verdict::Open => Some(self.good.as_ref().unwrap_or(&self.last)),
            Verdict::Bad => self.good.as_ref(),
            Verdict::Empty => None,
        }
    }

    /// Whether it shows what was good before the last try. A new view has no such
    /// thing.
    #[cfg(test)]
    pub fn is_past(&self) -> bool {
        self.good.is_some()
    }

    /// Everything of it that one can see.
    pub fn look(&self) -> Look {
        Look {
            range: self.place.range(),
            state: self.state(),
            laid: self.shot().map(|shot| Arc::clone(&shot.laid)),
        }
    }
}

/// What one sees of a preview. Two layouts are only equal if they are the same
/// one, which each of the two keeps alive.
#[derive(Debug)]
pub(crate) struct Look {
    range: Range<usize>,
    state: Option<PreviewState>,
    laid: Option<Arc<Laid>>,
}

impl PartialEq for Look {
    fn eq(&self, other: &Self) -> bool {
        let laid = |one: &Self| one.laid.as_ref().map(Arc::as_ptr);
        (&self.range, self.state, laid(self)) == (&other.range, other.state, laid(other))
    }
}
