//! The step from the text that the editor shows to the text the host has.

use crate::changes::{Piece, Span, Writer, scalars};
use crate::{ChangeError, Changes, Pos, Text};
use std::collections::VecDeque;

/// What [`correct`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Correction {
    /// From the shown text to the host's.
    pub step: Changes,
    /// Whether every label made sense. If not, the text is still the host's,
    /// but some of the user's own text counts as someone else's.
    pub sound: bool,
}

/// A stretch of the shown text.
#[derive(Clone, Copy)]
enum Shown<'a> {
    /// These scalars of the base.
    Base { at: u32, len: u32 },
    /// This part of what the edit inserted.
    Own { at: u32, piece: Piece<'a> },
}

/// The step from `base` with `shown` to `base` with `actual`.
///
/// `shown` is the edit the editor made on `base`. `actual` is everything the
/// host reports since `base`, with the parts of that edit labelled
/// ([`Piece::own`]). For an edit that the host refused, it has no labels.
///
/// The step keeps what is in both texts and only deletes and inserts around
/// it. For a host whose texts have one common order of characters, that is
/// every character that stays visible (`docs/work/6a-editor.md`, Claim 1). For
/// any other host the result is still the host's text: a character that
/// changed its place is deleted and inserted.
pub fn correct(base: &Text, shown: &Changes, actual: &Changes) -> Result<Correction, ChangeError> {
    for changes in [shown, actual] {
        if changes.len_before() != base.len() {
            return Err(ChangeError::WrongLength {
                expected: changes.len_before(),
                found: base.len(),
            });
        }
    }
    let mut walk = Walk {
        shown: stretches(shown),
        out: Writer::default(),
    };
    let mut sound = true;
    let mut at = 0;
    let mut spans = actual.spans();
    while let Some(span) = spans.head {
        match span {
            Span::Keep(len) => {
                walk.base(base, at, len)?;
                at += len;
            }
            Span::Delete(len) => at += len,
            Span::Insert(piece) => match piece.own {
                None => walk.out.insert(unlabelled(piece)),
                Some(own) => sound &= walk.own(own, piece),
            },
        }
        spans.advance();
    }
    while let Some(stretch) = walk.shown.pop_front() {
        walk.out.delete(stretch.len());
    }
    Ok(Correction {
        step: walk.out.finish()?,
        sound,
    })
}

fn stretches(shown: &Changes) -> VecDeque<Shown<'_>> {
    let (mut at, mut own) = (0, 0);
    let mut all = VecDeque::new();
    let mut spans = shown.spans();
    while let Some(span) = spans.head {
        match span {
            Span::Keep(len) => {
                all.push_back(Shown::Base { at, len });
                at += len;
            }
            Span::Delete(len) => at += len,
            Span::Insert(piece) => {
                all.push_back(Shown::Own { at: own, piece });
                own += piece.len;
            }
        }
        spans.advance();
    }
    all
}

fn unlabelled(piece: Piece<'_>) -> Piece<'_> {
    Piece { own: None, ..piece }
}

impl Shown<'_> {
    fn len(self) -> u32 {
        match self {
            Self::Base { len, .. } => len,
            Self::Own { piece, .. } => piece.len,
        }
    }
}

struct Walk<'a> {
    /// What of the shown text is not yet kept or deleted.
    shown: VecDeque<Shown<'a>>,
    out: Writer,
}

impl Walk<'_> {
    /// The host's text goes on with `len` scalars of the base from `at` on.
    fn base(&mut self, base: &Text, mut at: u32, mut len: u32) -> Result<(), ChangeError> {
        while len > 0 {
            // The stretches of the base ascend, so the first one that ends
            // behind `at` is the only one that can hold it.
            let next = self.shown.iter().find_map(|stretch| match *stretch {
                Shown::Base { at: from, len } if from + len > at => Some((from, len)),
                _ => None,
            });
            let missing = next.map_or(len, |(from, _)| from.saturating_sub(at).min(len));
            if missing > 0 {
                // The edit deleted it, and the host has it.
                let chunks = base
                    .chunks(Pos(at)..Pos(at + missing))
                    .map_err(|_| ChangeError::OutOfRange)?;
                for text in chunks {
                    self.out.insert(Piece {
                        text,
                        len: scalars(text)?,
                        own: None,
                    });
                }
                at += missing;
                len -= missing;
                continue;
            }
            let Some((from, held)) = next else { break };
            self.pass(|stretch| matches!(stretch, Shown::Base { at, .. } if *at == from));
            let skip = at - from;
            let n = len.min(held - skip);
            self.out.delete(skip);
            self.out.keep(n);
            self.shown.pop_front();
            if skip + n < held {
                self.shown.push_front(Shown::Base {
                    at: at + n,
                    len: held - skip - n,
                });
            }
            at += n;
            len -= n;
        }
        Ok(())
    }

    /// The host's text goes on with the user's own text from `at` on. False if
    /// the label cannot be right.
    fn own(&mut self, mut at: u32, piece: Piece<'_>) -> bool {
        let mut rest = piece;
        while rest.len > 0 {
            let next = self.shown.iter().find_map(|stretch| match *stretch {
                Shown::Own { at: from, piece } if from + piece.len > at => Some((from, piece)),
                _ => None,
            });
            let Some((from, held)) = next.filter(|(from, _)| *from <= at) else {
                break;
            };
            let (skipped, held) = held.split(at - from);
            let n = rest.len.min(held.len);
            let (same, left) = held.split(n);
            let (now, later) = rest.split(n);
            if same.text != now.text {
                break;
            }
            self.pass(|stretch| matches!(stretch, Shown::Own { at, .. } if *at == from));
            self.out.delete(skipped.len);
            self.out.keep(n);
            self.shown.pop_front();
            if left.len > 0 {
                self.shown.push_front(Shown::Own {
                    at: at + n,
                    piece: left,
                });
            }
            at += n;
            rest = later;
        }
        self.out.insert(unlabelled(rest));
        rest.len == 0
    }

    /// Deletes what comes before the stretch that `is_next` names.
    fn pass(&mut self, is_next: impl Fn(&Shown<'_>) -> bool) {
        while let Some(stretch) = self.shown.pop_front_if(|stretch| !is_next(stretch)) {
            self.out.delete(stretch.len());
        }
    }
}
