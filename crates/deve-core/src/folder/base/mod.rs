//! Choose the file version the writer could have read. Held versions are
//! newest first. Unpublished MAIN never competes on distance.
mod evidence;
#[cfg(test)]
mod tests;
mod text;

use crate::diff::lines::{self, Budget, Script, lines};
use deve_ledger::store::{DiffRun, StoreError, codec::RangeReason};
use deve_model::Frontier;
use evidence::Windows;
use text::Deleted;
pub(super) use text::{Piece, Text};

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error(transparent)]
    Diff(#[from] lines::Error),
    #[error(transparent)]
    Read(#[from] StoreError),
    #[error("inconsistent folder history")]
    Invalid,
}

/// The ledger can supply changed runs without loading 256 whole versions.
/// Index 0 is N. The extra pair at len-1 looks back to the oldest dropped
/// version. Only nearest-version comparisons need older texts.
pub(super) trait History {
    fn pieces(&mut self, newer: usize) -> Result<Vec<Piece>, Error>;
    fn older(&mut self, at: usize) -> Result<Text, Error>;
    fn since(&mut self, at: usize) -> Result<Vec<DiffRun>, Error>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Publish,
    Save,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reason {
    NoSingleBase,
    Conflict,
    AmbiguousSlide,
    StandsTwice,
    OldVersionUnknown,
    TooMuchWork,
    CutShort,
    Restored,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Kept,
    TakenBack,
    SavedOver,
    Overlap,
    OtherFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mark {
    pub kind: Kind,
    /// The version containing this range, even for a deletion.
    pub at: usize,
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Known {
    Main,
    Last,
    Elsewhere(Frontier),
    Candidate,
}

#[derive(Debug)]
pub(super) enum Decision {
    Known(Known),
    Ask(Reason, Script),
    Edit {
        at: usize,
        script: Script,
        marks: Vec<Mark>,
    },
}

pub(super) struct Save<'a> {
    pub last: &'a Text,
    pub main: &'a Text,
    pub draft: &'a str,
    pub held: &'a [Source],
    pub cut: bool,
    pub known: Option<Known>,
    pub exact_older: bool,
}

struct News {
    at: usize,
    piece: Piece,
    lost: bool,
}

struct Nearest {
    distance: u64,
    at: usize,
    tie: bool,
    earlier: Option<(Text, Script)>,
}

impl Save<'_> {
    pub(super) fn decide(self, history: &mut impl History) -> Result<Decision, Error> {
        self.choose(history, 24, Budget::default())
    }

    fn choose(
        self,
        history: &mut impl History,
        trace: usize,
        mut budget: Budget,
    ) -> Result<Decision, Error> {
        let e = self.draft;
        if self.held.is_empty() || self.held.len() > 256 {
            return Err(Error::Invalid);
        }
        if self.main.value == e {
            return Ok(Decision::Known(Known::Main));
        }
        if self.last.value == e {
            return Ok(Decision::Known(Known::Last));
        }
        if let Some(known) = self.known {
            return Ok(Decision::Known(known));
        }
        if !lines::breaks::alone(&self.last.value, e) {
            budget.read(self.last.value.chars().count());
        }
        let last = lines(&self.last.value, e, &mut budget, true)?;
        if budget.spent {
            return Ok(Decision::Ask(Reason::TooMuchWork, last));
        }
        // Counting a returning deletion scans both texts. Charge the passes
        // even for short pieces, so many independent losses cannot turn a
        // single save into an unbounded series of full-text scans.
        let scan = self.last.value.chars().count() + e.chars().count();
        let mut news = vec![];
        let mut shows_piece = false;
        {
            let removed = Deleted::new(self.last, &last);
            let before = Windows::new(&self.last.value, trace);
            let after = Windows::new(e, trace);
            for at in 0..self.held.len() - 1 {
                for piece in history.pieces(at)? {
                    budget.read(piece.value.chars().count());
                    if budget.spent {
                        return Ok(Decision::Ask(Reason::TooMuchWork, last));
                    }
                    let lost = if piece.came {
                        let (shown, present) = piece.shows(self.last, &removed, trace);
                        shows_piece |= shown && present;
                        !shown
                    } else {
                        budget.read(scan);
                        if budget.spent {
                            return Ok(Decision::Ask(Reason::TooMuchWork, last));
                        }
                        after.brings_back(&before, &piece.value)
                    };
                    news.push(News { at, piece, lost });
                }
            }
            if self.cut && !shows_piece {
                for piece in history.pieces(self.held.len() - 1)? {
                    budget.read(piece.value.chars().count());
                    if budget.spent {
                        return Ok(Decision::Ask(Reason::TooMuchWork, last));
                    }
                    let undone = if piece.came {
                        !piece.shows(self.last, &removed, trace).0
                    } else {
                        budget.read(scan);
                        if budget.spent {
                            return Ok(Decision::Ask(Reason::TooMuchWork, last));
                        }
                        after.brings_back(&before, &piece.value)
                    };
                    if undone {
                        return Ok(Decision::Ask(Reason::OldVersionUnknown, last));
                    }
                }
            }
        }
        let mut best = Nearest {
            distance: last.distance(),
            at: 0,
            tie: false,
            earlier: None,
        };
        if news.iter().any(|p| p.lost) && !self.exact_older {
            let mut only_saves = true;
            for i in 1..self.held.len() {
                only_saves &= self.held[i - 1] == Source::Save;
                let old = history.older(i)?;
                budget.read(old.value.chars().count());
                if budget.spent {
                    return Ok(Decision::Ask(Reason::TooMuchWork, last));
                }
                let script = lines(&old.value, e, &mut budget, false)?;
                if budget.spent {
                    return Ok(Decision::Ask(Reason::TooMuchWork, last));
                }
                let cost = script.distance();
                if cost > best.distance {
                    continue;
                }
                let mut impossible = false;
                for (_, _, s) in script.inserted(e).filter(|(_, _, s)| s.len() >= trace) {
                    let added = Windows::new(s, trace);
                    if news.iter().filter(|p| p.at < i && p.piece.came).any(|p| {
                        budget.read(p.piece.value.len());
                        budget.spent || added.shares(&p.piece.value)
                    }) {
                        impossible = true;
                        break;
                    }
                }
                if budget.spent {
                    return Ok(Decision::Ask(Reason::TooMuchWork, last));
                }
                if impossible {
                    continue;
                }
                // Collapse versions separated only by saves *after* measuring
                // their distances. A tie of identical texts uses the newest.
                let at = if only_saves { 0 } else { i };
                if cost < best.distance {
                    best = Nearest {
                        distance: cost,
                        at,
                        tie: false,
                        earlier: (!only_saves).then_some((old, script)),
                    };
                } else {
                    let a = best.earlier.as_ref().map_or(self.last, |(text, _)| text);
                    let b = if only_saves { self.last } else { &old };
                    best.tie |= a.value != b.value;
                }
            }
        }
        if best.tie {
            return Ok(Decision::Ask(Reason::NoSingleBase, last));
        }
        let at = best.at;
        let (base, script) = best
            .earlier
            .as_ref()
            .map_or((self.last, &last), |(v, s)| (v, s));
        if script.len() > 100_000 {
            return Err(lines::Error::TooManyChanges.into());
        }
        let delta = history.since(at)?;
        let overlaps = crate::command::folder_overlaps(script, e, &delta)?;
        if at != 0 && !overlaps.is_empty() {
            return Ok(Decision::Ask(Reason::Conflict, last));
        }
        if overlaps
            .iter()
            .any(|r| r.reason == RangeReason::AmbiguousSlide)
        {
            return Ok(Decision::Ask(Reason::AmbiguousSlide, last));
        }
        if evidence::twice(script, e, self.main, &delta) {
            return Ok(Decision::Ask(Reason::StandsTwice, last));
        }
        let mut marks = vec![];
        if !news.is_empty() {
            let removed = Deleted::new(base, script);
            let fresh = evidence::fresh(script, e, base, self.main);
            let gained: Vec<_> = fresh
                .iter()
                .filter(|s| s.len() >= trace)
                .map(|s| Windows::new(s, trace))
                .collect();
            for News { at, piece, lost } in news {
                let after = if piece.came {
                    !piece.shows(self.main, &removed, trace).0
                } else {
                    piece.value.len() >= trace
                        && gained.iter().any(|s| {
                            budget.read(piece.value.len());
                            budget.spent || s.shares(&piece.value)
                        })
                };
                if budget.spent {
                    return Ok(Decision::Ask(Reason::TooMuchWork, last));
                }
                if lost || after {
                    let kind = if self.held[at] == Source::Save {
                        Kind::SavedOver
                    } else if at < best.at && !after {
                        Kind::Kept
                    } else {
                        Kind::TakenBack
                    };
                    marks.push(Mark {
                        kind,
                        at: at + usize::from(!piece.came),
                        start: piece.start,
                        end: piece.start + piece.value.chars().count() as u32,
                    });
                }
            }
        }
        marks.extend(overlaps.into_iter().map(|r| Mark {
            kind: Kind::Overlap,
            at,
            start: r.lo,
            end: r.hi,
        }));
        Ok(Decision::Edit {
            at,
            script: best.earlier.map_or(last, |(_, s)| s),
            marks,
        })
    }
}
