//! Images and diagrams: which ones the documents show, and how large they are.
//!
//! The crate loads nothing and sees no pixels. It keeps one entry for each
//! picture of a document, the host gives it a state, and the layout asks for it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use crate::{document::DocumentId, geometry::Size, target::TargetClass};

/// So many entries that no view shows are kept, for an undo.
const KEPT: usize = 1_024;

/// An image or a diagram of a document. One [`Resources`](crate::Resources) never
/// uses it for another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExternalId(u64);

/// How far the host is with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExternalState {
    /// Nobody has begun. Reports name it.
    Wanted,
    /// The host has begun.
    Loading,
    /// It can be drawn.
    Ready {
        /// Before it is made smaller to fit into its line.
        size: Size,
    },
    /// It cannot be drawn.
    Failed,
    /// It may not be loaded, or not without a gesture of the user.
    Blocked,
}

/// What it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalKind<'a> {
    /// An image.
    Image {
        /// What may be done with its target.
        class: TargetClass,
        /// As it is written, with its escapes and entities replaced.
        target: &'a str,
    },
    /// A Mermaid diagram.
    Diagram {
        /// Without the fences, and without the marks of a list or a quote.
        source: &'a str,
    },
}

/// What is known of an image or a diagram.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct External<'a> {
    /// The text that it is in.
    pub document: &'a DocumentId,
    /// What it is.
    pub kind: ExternalKind<'a>,
    /// How far the host is with it.
    pub state: ExternalState,
}

/// Why a state was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExternalError {
    /// No text shows it any more, or its document was forgotten.
    #[error("the image or diagram is gone")]
    Gone,
    /// An image with this target is never loaded.
    #[error("a target of the class {class:?} is never loaded")]
    NotAllowed {
        /// The class of its target.
        class: TargetClass,
    },
}

/// What a layout depends on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Look {
    /// It has the size of a placeholder.
    Open,
    Ready(Size),
    Failed,
    Blocked,
}

impl From<ExternalState> for Look {
    fn from(state: ExternalState) -> Self {
        match state {
            ExternalState::Wanted | ExternalState::Loading => Self::Open,
            ExternalState::Ready { size } => Self::Ready(size),
            ExternalState::Failed => Self::Failed,
            ExternalState::Blocked => Self::Blocked,
        }
    }
}

/// What a block shows of an entry, and a hold on it: as long as a copy of this is
/// there, a view shows it.
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    pub id: ExternalId,
    pub look: Look,
    _hold: Arc<()>,
}

impl PartialEq for Seen {
    fn eq(&self, other: &Self) -> bool {
        (self.id, self.look) == (other.id, other.look)
    }
}

/// What a block has in its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Of<'a> {
    /// Its target.
    Image(&'a str),
    /// Its source.
    Diagram(&'a str),
}

impl<'a> Of<'a> {
    fn text(self) -> &'a str {
        match self {
            Self::Image(text) | Self::Diagram(text) => text,
        }
    }
}

struct Entry {
    document: DocumentId,
    /// The class of an image, and none for a diagram.
    class: Option<TargetClass>,
    text: Arc<str>,
    state: ExternalState,
    hold: Arc<()>,
    /// When a block last asked for it, by [`Externals::asked`].
    asked: u64,
}

impl Entry {
    fn is_held(&self) -> bool {
        Arc::strong_count(&self.hold) > 1
    }
}

/// The entries of all documents.
///
/// **Invariants:** `names` has every entry under its text, and nothing else.
/// `wanted` are the ones in the state `Wanted`, under their document, and no document
/// without one.
#[derive(Default)]
pub(crate) struct Externals {
    entries: BTreeMap<ExternalId, Entry>,
    names: HashMap<Arc<str>, Vec<ExternalId>>,
    wanted: HashMap<DocumentId, BTreeSet<ExternalId>>,
    next: u64,
    asked: u64,
    /// How often a look has changed or an entry has gone that a view may show.
    version: u64,
    /// With more entries than this, those that nobody holds are counted.
    most: usize,
    /// How many entries were looked at for [`Self::wanted`].
    #[cfg(test)]
    reads: std::cell::Cell<usize>,
}

impl Externals {
    /// What a block of `document` shows for `of`. The first time it gets an entry.
    pub fn find(&mut self, document: &DocumentId, of: Of<'_>) -> Seen {
        self.asked += 1;
        let ids = self.names.get(of.text());
        let is_diagram = matches!(of, Of::Diagram(_));
        let id = ids.into_iter().flatten().copied().find(|id| {
            let entry = &self.entries[id];
            entry.document == *document && entry.class.is_none() == is_diagram
        });
        let id = id.unwrap_or_else(|| self.add(document, of));
        let entry = self.entries.get_mut(&id).expect("found or added");
        entry.asked = self.asked;
        Seen {
            id,
            look: entry.state.into(),
            _hold: Arc::clone(&entry.hold),
        }
    }

    fn add(&mut self, document: &DocumentId, of: Of<'_>) -> ExternalId {
        self.trim();
        let id = ExternalId(self.next);
        self.next += 1;
        let class = match of {
            Of::Image(target) => Some(TargetClass::of(target)),
            Of::Diagram(_) => None,
        };
        let state = match class {
            None | Some(TargetClass::Relative) => ExternalState::Wanted,
            Some(_) => ExternalState::Blocked,
        };
        let text: Arc<str> = of.text().into();
        self.names.entry(Arc::clone(&text)).or_default().push(id);
        let entry = Entry {
            document: document.clone(),
            class,
            text,
            state,
            hold: Arc::new(()),
            asked: self.asked,
        };
        self.entries.insert(id, entry);
        self.want(id, state == ExternalState::Wanted);
        id
    }

    /// Notes whether an entry is in the state `Wanted`.
    fn want(&mut self, id: ExternalId, is_wanted: bool) {
        let document = &self.entries[&id].document;
        if is_wanted {
            let own = self.wanted.entry(document.clone()).or_default();
            own.insert(id);
        } else if let Some(own) = self.wanted.get_mut(document) {
            own.remove(&id);
            if own.is_empty() {
                self.wanted.remove(document);
            }
        }
    }

    /// Drops the entries that nobody holds, but for the [`KEPT`] that were asked
    /// for last. O(n log n) for all n entries, and only when there are [`KEPT`]
    /// more of them than the last time.
    fn trim(&mut self) {
        if self.entries.len() < self.most.max(2 * KEPT) {
            return;
        }
        let free = self.entries.iter().filter(|(_, entry)| !entry.is_held());
        let mut free: Vec<_> = free.map(|(id, entry)| (entry.asked, *id)).collect();
        free.sort_unstable();
        for (_, id) in &free[..free.len().saturating_sub(KEPT)] {
            self.remove(*id);
        }
        self.most = self.entries.len() + KEPT;
    }

    fn remove(&mut self, id: ExternalId) {
        if !self.entries.contains_key(&id) {
            return;
        }
        self.want(id, false);
        let entry = self.entries.remove(&id).expect("it is there");
        if let Some(ids) = self.names.get_mut(&entry.text) {
            ids.retain(|other| *other != id);
            if ids.is_empty() {
                self.names.remove(&entry.text);
            }
        }
    }

    /// How many entries there are, of all documents.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn get(&self, id: ExternalId) -> Option<External<'_>> {
        self.entries.get(&id).map(|entry| External {
            document: &entry.document,
            kind: match entry.class {
                Some(class) => ExternalKind::Image {
                    class,
                    target: &entry.text,
                },
                None => ExternalKind::Diagram {
                    source: &entry.text,
                },
            },
            state: entry.state,
        })
    }

    pub fn set(&mut self, id: ExternalId, state: ExternalState) -> Result<(), ExternalError> {
        let entry = self.entries.get_mut(&id).ok_or(ExternalError::Gone)?;
        match entry.class {
            Some(class @ (TargetClass::Mail | TargetClass::Fragment | TargetClass::Inert))
                if state != ExternalState::Blocked =>
            {
                return Err(ExternalError::NotAllowed { class });
            }
            _ => {}
        }
        if Look::from(entry.state) != state.into() {
            self.version += 1;
        }
        entry.state = state;
        self.want(id, state == ExternalState::Wanted);
        Ok(())
    }

    /// In the order in which they were first shown.
    pub fn of(&self, document: &DocumentId) -> impl Iterator<Item = ExternalId> {
        let own = self.entries.iter();
        own.filter(move |(_, entry)| entry.document == *document)
            .map(|(id, _)| *id)
    }

    pub fn forget(&mut self, document: &DocumentId) {
        let own: Vec<_> = self.of(document).collect();
        self.version += u64::from(!own.is_empty());
        for id in own {
            self.remove(id);
        }
    }

    // ---- For the views ----

    /// As long as it is the same, no look is another one.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Whether `seen` is what a block would show now.
    pub fn is_now(&self, seen: &Seen) -> bool {
        let entry = self.entries.get(&seen.id);
        entry.is_some_and(|entry| Look::from(entry.state) == seen.look)
    }

    /// Those that a view of `document` shows and that nobody has begun to load,
    /// the ones in `first` before the others. O(n log n) for the n of this document
    /// that are wanted.
    pub fn wanted(&self, document: &DocumentId, first: &BTreeSet<ExternalId>) -> Vec<ExternalId> {
        let is_held = |id: &&ExternalId| {
            #[cfg(test)]
            self.reads.set(self.reads.get() + 1);
            self.entries[*id].is_held()
        };
        let own = self.wanted.get(document).into_iter().flatten();
        let mut wanted: Vec<_> = own.filter(is_held).copied().collect();
        wanted.sort_by_key(|id| !first.contains(id));
        wanted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, TextRevision};

    fn document() -> DocumentId {
        Document::new(String::new(), TextRevision(1))
            .unwrap()
            .id()
            .clone()
    }

    const READY: ExternalState = ExternalState::Ready { size: Size::ZERO };

    #[test]
    fn an_entry_is_named_by_its_text() {
        let (a, b) = (document(), document());
        let mut all = Externals::default();
        let one = all.find(&a, Of::Image("a.png"));
        assert_eq!(all.find(&a, Of::Image("a.png")).id, one.id);
        let others = [
            all.find(&b, Of::Image("a.png")),
            all.find(&a, Of::Diagram("a.png")),
            all.find(&a, Of::Image("A.png")),
        ];
        assert!(others.iter().all(|other| other.id != one.id));
        assert_eq!(all.of(&a).count(), 3);
        all.set(one.id, READY).unwrap();
        assert_eq!(
            all.find(&a, Of::Image("a.png")).look,
            Look::Ready(Size::ZERO)
        );
        assert_eq!(all.find(&b, Of::Image("a.png")).look, Look::Open);
        let kind = ExternalKind::Diagram { source: "a.png" };
        assert_eq!(all.get(others[1].id).unwrap().kind, kind);

        // One that is gone never comes back under its name.
        all.forget(&a);
        assert_eq!(all.set(one.id, READY), Err(ExternalError::Gone));
        assert!(all.get(one.id).is_none() && all.of(&a).next().is_none());
        assert_eq!(all.of(&b).count(), 1);
        assert_ne!(all.find(&a, Of::Image("a.png")).id, one.id);
    }

    /// ADR 0022 §5.
    #[test]
    fn what_may_not_be_loaded_is_never_wanted() {
        let document = document();
        let mut all = Externals::default();
        let mut begins = |of| {
            let seen = all.find(&document, of);
            let refused = all.set(seen.id, ExternalState::Loading).is_err();
            (seen.look, refused)
        };
        assert_eq!(begins(Of::Image("a/b.png")), (Look::Open, false));
        assert_eq!(
            begins(Of::Diagram("https://a.example")),
            (Look::Open, false)
        );
        assert_eq!(
            begins(Of::Image("https://a.example")),
            (Look::Blocked, false)
        );
        for target in ["mailto:a", "#a", "", "data:a", "/a", "file:a"] {
            assert_eq!(
                begins(Of::Image(target)),
                (Look::Blocked, true),
                "{target:?}"
            );
        }
        let mail = all.find(&document, Of::Image("mailto:a")).id;
        assert_eq!(all.set(mail, ExternalState::Blocked), Ok(()));
        let class = TargetClass::Mail;
        assert_eq!(
            all.set(mail, READY),
            Err(ExternalError::NotAllowed { class })
        );
    }

    #[test]
    fn what_a_view_shows_is_wanted_until_the_host_begins() {
        let (own, other) = (document(), document());
        let mut all = Externals::default();
        let mut seen: Vec<_> = ["a", "b", "c", "https://d"]
            .iter()
            .map(|target| all.find(&own, Of::Image(target)))
            .collect();
        let _held = all.find(&other, Of::Image("a"));
        let [a, b, c] = [0, 1, 2].map(|i| seen[i].id);
        let none = BTreeSet::new();
        assert_eq!(all.wanted(&own, &none), [a, b, c]);
        assert_eq!(all.wanted(&own, &[c, b].into()), [b, c, a]);
        all.set(b, ExternalState::Loading).unwrap();
        assert_eq!(all.wanted(&own, &none), [a, c]);
        // Nobody shows it now.
        seen.remove(0);
        assert_eq!(all.wanted(&own, &none), [c]);
        assert_eq!(all.find(&own, Of::Image("a")).id, a);
        all.set(b, ExternalState::Wanted).unwrap();
        assert_eq!(all.wanted(&own, &none), [b, c]);
    }

    #[test]
    fn only_another_look_is_news() {
        let document = document();
        let mut all = Externals::default();
        let seen = all.find(&document, Of::Image("a"));
        let mut is_news = |state| {
            let before = all.version();
            all.set(seen.id, state).unwrap();
            (all.version() > before, all.is_now(&seen))
        };
        assert_eq!(is_news(ExternalState::Loading), (false, true));
        assert_eq!(is_news(READY), (true, false));
        assert_eq!(is_news(READY), (false, false));
        assert_eq!(is_news(ExternalState::Failed), (true, false));
        assert_eq!(is_news(ExternalState::Wanted), (true, true));
        let before = all.version();
        all.forget(&document);
        assert!(all.version() > before && !all.is_now(&seen));
    }

    /// What is shown stays, and of the rest the last ones that were.
    #[test]
    fn the_oldest_go() {
        let document = document();
        let mut all = Externals::default();
        let count = 5 * KEPT;
        let name = |i: usize| format!("{i}.png");
        let held: Vec<_> = (0..count)
            .step_by(4)
            .map(|i| all.find(&document, Of::Image(&name(i))))
            .collect();
        for i in 0..count {
            all.find(&document, Of::Image(&name(i)));
            // One that is asked for again and again is not old.
            all.find(&document, Of::Image(&name(1)));
        }
        assert!(held.iter().all(|seen| all.is_now(seen)));
        let is_there = |i: usize| all.names.contains_key(&*name(i));
        assert!(is_there(1) && !is_there(2));
        let last: Vec<_> = (0..count)
            .rev()
            .filter(|i| i % 4 != 0)
            .take(KEPT - 1)
            .collect();
        assert!(last.into_iter().all(is_there));
        assert!(all.entries.len() <= held.len() + 3 * KEPT);
        assert_eq!(all.names.len(), all.entries.len());
        assert_eq!(all.wanted[&document].len(), all.entries.len());
        all.forget(&document);
        assert!(all.wanted.is_empty() && all.names.is_empty());
    }

    /// The panes of one text do not look at the pictures of the others.
    #[test]
    fn a_text_reads_only_its_own_pictures() {
        let (large, small) = (document(), document());
        let mut all = Externals::default();
        let name = |i: usize| format!("{i}.png");
        let _held: Vec<_> = (0..300)
            .map(|i| all.find(&large, Of::Image(&name(i))))
            .collect();
        let none = BTreeSet::new();
        all.reads.set(0);
        assert_eq!(all.wanted(&small, &none), []);
        assert_eq!(all.reads.get(), 0);
        let own = all.find(&small, Of::Image("a.png"));
        assert_eq!(all.wanted(&small, &none), [own.id]);
        assert_eq!(all.reads.get(), 1);
        assert_eq!(all.wanted(&large, &none).len(), 300);
    }
}
