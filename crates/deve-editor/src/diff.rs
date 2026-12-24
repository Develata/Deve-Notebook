//! Changes between two texts when no one says what happened between them.

use crate::{ChangeError, Changes, Pos, Text, changes};
use changes::{Piece, Writer, scalars};

/// Where a text has a part of the edit that waits for an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnRun {
    /// Where the part begins in the text.
    pub at: Pos,
    /// Which scalar of the edit's inserted text is the first one
    /// ([`Piece::own`]).
    pub own: u32,
    /// The scalars of the part.
    pub len: u32,
}

/// Changes from `old` to `new` that keep their common beginning and end, and
/// replace the middle. For a new snapshot of a text the editor already shows.
///
/// `own` lists the parts of `new` that belong to the edit without an answer, in
/// the order of the text. They are never matched with `old`, which does not
/// have them.
///
/// Reads both texts once.
pub fn replaced_middle(old: &Text, new: &Text, own: &[OwnRun]) -> Result<Changes, ChangeError> {
    let mut end = 0;
    for run in own {
        if run.at.0 < end {
            return Err(ChangeError::OutOfOrder);
        }
        end = run
            .at
            .0
            .checked_add(run.len)
            .filter(|end| *end <= new.len())
            .ok_or(ChangeError::OutOfRange)?;
    }
    let shorter = old.len().min(new.len());
    let before_own = own.first().map_or(shorter, |run| run.at.0.min(shorter));
    let head = old
        .rope()
        .chars()
        .zip(new.rope().chars())
        .take(before_own as usize)
        .take_while(|(a, b)| a == b)
        .count() as u32;
    // Behind the last own run, and behind what the beginning took.
    let behind_own = (shorter - head).min(new.len() - end);
    let mut old_end = old.rope().chars_at(old.rope().len_chars());
    let mut new_end = new.rope().chars_at(new.rope().len_chars());
    let tail = (0..behind_own)
        .take_while(|_| old_end.prev() == new_end.prev())
        .count() as u32;

    let mut out = Writer::default();
    out.keep(head);
    let mut at = head;
    let mut insert = |out: &mut Writer, to: u32, mut own: Option<u32>| {
        let chunks = new
            .chunks(Pos(at)..Pos(to))
            .map_err(|_| ChangeError::OutOfRange)?;
        for text in chunks {
            let len = scalars(text)?;
            out.insert(Piece { text, len, own });
            own = own.map(|own| own + len);
        }
        at = to;
        Ok::<_, ChangeError>(())
    };
    for run in own {
        insert(&mut out, run.at.0, None)?;
        insert(&mut out, run.at.0 + run.len, Some(run.own))?;
    }
    insert(&mut out, new.len() - tail, None)?;
    out.delete(old.len() - head - tail);
    out.keep(tail);
    out.finish()
}
