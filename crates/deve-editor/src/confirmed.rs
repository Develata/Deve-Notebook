//! The host's text as the editor last took it in, and the step to a later one.

use crate::changes::{Piece, Writer};
use crate::names::each_once;
use crate::{ChangeError, Changes, Name, NameRun, Names, Text};

/// The host's text at one revision, with the names of its characters. A copy
/// shares nearly everything.
#[derive(Clone, Debug)]
pub struct Confirmed {
    text: Text,
    names: Names,
}

impl Confirmed {
    /// A text and the names of all its characters.
    pub fn new(text: Text, names: Names) -> Result<Self, ChangeError> {
        if names.len() != text.len() {
            return Err(ChangeError::WrongLength {
                expected: names.len(),
                found: text.len(),
            });
        }
        Ok(Self { text, names })
    }

    /// The text.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The names of its characters.
    pub fn names(&self) -> &Names {
        &self.names
    }

    /// Takes in what the host reports since this text, and finds the step from
    /// the text on screen, which is this one with `shown`.
    ///
    /// `shown` is the edit that the host says is in the document now, or
    /// nothing. `inserted` names all the text it inserted, in its order.
    /// `actual` is everything the host reports, from whomever.
    ///
    /// The step keeps every character that is in both texts by its name. For a
    /// host whose texts have one common order of characters, that is every
    /// character that stays visible (`docs/work/6a-editor.md`, Claims 1 and 2).
    ///
    /// An error says that the host's report cannot be right. It changes
    /// nothing.
    pub fn take(
        &mut self,
        shown: &Changes,
        inserted: &[NameRun],
        actual: &Changes,
    ) -> Result<Changes, ChangeError> {
        let mut on_screen = self.clone();
        let step = on_screen.absorb(shown, inserted, actual)?;
        *self = Self {
            text: on_screen.text.changed(&step)?,
            names: on_screen.names.changed(&step)?,
        };
        Ok(step)
    }

    /// The same, but this becomes the text on screen and not yet the later one.
    pub(crate) fn absorb(
        &mut self,
        shown: &Changes,
        inserted: &[NameRun],
        actual: &Changes,
    ) -> Result<Changes, ChangeError> {
        let shown = shown.with_names(inserted)?;
        // Everything that was typed goes, and everything that was deleted
        // comes back. Then the host's report follows. What goes and comes under
        // one name has stayed.
        let raw = shown.inverse_named(self)?.then(actual)?;
        let on_screen = Self {
            text: self.text.changed(&shown)?,
            names: self.names.changed(&shown)?,
        };
        let step = on_screen.correct(&raw)?;
        *self = on_screen;
        Ok(step)
    }

    /// The same report, which keeps what it deletes and inserts under one name.
    ///
    /// It is an error if a name goes twice or comes twice, or if a character
    /// comes at another place than it went, or with another letter. A name that
    /// is also somewhere the report does not touch is not found. No host may do
    /// that: if the first of the two goes later and comes back, the second is
    /// taken for it. The next snapshot finds it if both are still there.
    pub fn correct(&self, report: &Changes) -> Result<Changes, ChangeError> {
        if report.len_before() != self.text.len() {
            return Err(ChangeError::WrongLength {
                expected: report.len_before(),
                found: self.text.len(),
            });
        }
        let gone = self.deleted(report)?;
        let pieces = report.hunks_with_pieces().flat_map(|hunk| hunk.1);
        let mut come = pieces.map(Piece::names).collect::<Result<Vec<_>, _>>()?;
        come.sort_unstable();
        each_once(come)?;
        let mut out = Writer::default();
        let mut done = 0;
        for (hunk, pieces) in report.hunks_with_pieces() {
            // It is enough to look within each hunk. A hunk lies between two
            // characters that stay. A character between them in one text is
            // between them in the other too, if the texts have one order.
            out.keep(hunk.at.0 - done);
            done = hunk.at.0 + hunk.deleted;
            // Up to here, the deleted stretch is dealt with.
            let mut at = hunk.at.0;
            for mut rest in pieces {
                while rest.len > 0 {
                    let (place, len) = find(&gone, rest.names()?.first());
                    let (now, later) = rest.split(len);
                    rest = later;
                    let Some(place) = place else {
                        out.insert(now);
                        continue;
                    };
                    if place < at || place + now.len > done || !self.reads(place, now.text) {
                        return Err(ChangeError::NameMoved);
                    }
                    out.delete(place - at);
                    out.keep(now.len);
                    at = place + now.len;
                }
            }
            out.delete(done - at);
        }
        out.keep(report.len_before() - done);
        out.finish()
    }

    /// The names that a report deletes, sorted, with their places.
    fn deleted(&self, report: &Changes) -> Result<Vec<Held>, ChangeError> {
        let mut names = self.names.reader();
        let mut gone = Vec::new();
        let mut done = 0;
        for hunk in report.hunks() {
            names.skip(hunk.at.0 - done);
            let mut at = hunk.at.0;
            done = at + hunk.deleted;
            while let Some(run) = names.take(done - at) {
                gone.push(Held { run, at });
                at += run.len();
            }
        }
        gone.sort_unstable();
        each_once(gone.iter().map(|held| held.run))?;
        Ok(gone)
    }

    /// Whether the text has these letters at this place.
    fn reads(&self, at: u32, letters: &str) -> bool {
        let chars = self.text.rope().chars_at(at as usize);
        chars.zip(letters.chars()).all(|(a, b)| a == b)
    }
}

/// A run of names and where it is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Held {
    run: NameRun,
    at: u32,
}

/// Where the named scalar is, and for how many scalars from there on the answer
/// holds. `held` is sorted, and no name is in it twice.
fn find(held: &[Held], name: Name) -> (Option<u32>, u32) {
    let next = held.partition_point(|held| held.run.first() <= name);
    let last = next.checked_sub(1).map(|last| held[last]);
    if let Some(Held { run, at }) = last.filter(|held| held.run.first().run == name.run) {
        let skip = name.offset - run.first().offset;
        if skip < run.len() {
            return (Some(at + skip), run.len() - skip);
        }
    }
    let next = held.get(next).map(|held| held.run.first());
    let free = next.filter(|next| next.run == name.run);
    (
        None,
        free.map_or(u32::MAX, |next| next.offset - name.offset),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::reads;
    use crate::{Builder, Pos, RunId};

    /// A text of `len` characters, each a run of its own.
    fn of_single_runs(len: u32, first: u32) -> Confirmed {
        let name = |number: u32| {
            let mut run = [0; 32];
            run[..4].copy_from_slice(&number.to_be_bytes());
            let run = RunId(run);
            NameRun::new(Name { run, offset: 0 }, 1).unwrap()
        };
        let names = Names::new((first..first + len).map(name)).unwrap();
        let text = "a".repeat(len as usize);
        Confirmed::new(text.as_str().try_into().unwrap(), names).unwrap()
    }

    /// Reading names never begins again at the start. The counts are of chunks
    /// that were looked at, so nothing here depends on a clock.
    #[test]
    fn a_report_reads_each_chunk_a_few_times() {
        const CHUNKS: u32 = 400;
        let len = 64 * CHUNKS;
        let nothing = Changes::identity(len);
        // The same text again, and one where everything moved on by half.
        for first in [0, len / 2] {
            let mut base = of_single_runs(len, 0);
            let later = of_single_runs(len, first);
            let snapshot = Changes::replace_all(len, &later).unwrap();
            let (reads, step) = reads::during(|| base.take(&nothing, &[], &snapshot));
            assert_eq!(step.unwrap().is_identity(), first == 0);
            assert!(reads <= 4 * CHUNKS as usize, "{reads} looks");
        }
        // Two changes in every chunk.
        let mut base = of_single_runs(len, 0);
        let mut report = Builder::new(len);
        for at in (0..len).step_by(32) {
            report.delete(Pos(at - at / 32), 1).unwrap();
        }
        let report = report.finish().unwrap();
        assert_eq!(report.hunks().len(), 2 * CHUNKS as usize);
        let (reads, step) = reads::during(|| base.take(&nothing, &[], &report));
        assert_eq!(step.unwrap(), report);
        assert!(reads <= 4 * CHUNKS as usize, "{reads} looks");
    }
}
