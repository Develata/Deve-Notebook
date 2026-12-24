//! The host's text as the editor last took it in, and the step to a later one.

use crate::changes::Writer;
use crate::{ChangeError, Changes, Name, NameRun, Names, Pos, Text};
use std::ops::Range;

/// The host's text at one revision, with the names of its characters.
#[derive(Clone, Debug)]
pub struct Confirmed {
    text: Text,
    names: Names,
}

/// The step from the shown text to the host's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Correction {
    /// From the shown text to the host's.
    pub step: Changes,
    /// The stretches of the shown text about which the step cannot say what
    /// stayed. Something without a name went and something came, or something
    /// went and something without a name came, so it can be the same text or
    /// another. The step keeps what is equal at both ends of such a stretch,
    /// which is good enough for the caret. It is not good enough for a queued
    /// edit ([`Changes::touches`]). Also the text of the shown edit, if it has
    /// no names, and characters that changed their place or their letter.
    pub unsure: Vec<Range<Pos>>,
    /// False if this step saw that the host's names cannot be right: one name
    /// twice, at another place or with another letter, or names for a text of
    /// another length than the edit's. The text is still the host's.
    pub sound: bool,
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
    /// nothing. `inserted` names the text it inserted, in its order, and is
    /// empty if the host cannot. `actual` is everything the host reports, from
    /// whomever. An error changes nothing.
    ///
    /// The step keeps every character that is in both texts by its name. For a
    /// host whose texts have one common order of characters, that is every
    /// character that stays visible (`docs/work/6a-editor.md`, Claim 1).
    pub fn take(
        &mut self,
        shown: &Changes,
        inserted: &[NameRun],
        actual: &Changes,
    ) -> Result<Correction, ChangeError> {
        let named = shown.with_names(inserted);
        let known = named.is_some() || inserted.is_empty();
        let mut unsure = Vec::new();
        if named.is_none() {
            unsure.extend(shown.inserted_ranges());
        }
        let shown = named.as_ref().unwrap_or(shown);
        // Everything that was typed goes, and everything that was deleted
        // comes back. Then the host's report follows. What goes and comes under
        // one name has stayed.
        let raw = shown
            .inverse_named(&self.text, Some(&self.names))?
            .then(actual)?;
        let before = self.text.changed(shown)?;
        let after = self.text.changed(actual)?;
        // From here on nothing can fail.
        self.names.apply(shown);
        let (certain, moved, sound) = recognised(&raw, &before, &self.names);
        let (step, stretches) = guessed(&certain, &before, &self.names);
        unsure.extend(stretches);
        unsure.extend(moved);
        self.names.apply(&certain);
        self.text = after;
        Ok(Correction {
            step,
            unsure,
            sound: sound && known,
        })
    }
}

/// A run of named scalars and where it is.
#[derive(Clone, Copy)]
struct Held {
    name: Name,
    len: u32,
    at: u32,
}

/// Where the named scalar is, and for how many scalars from there on the answer
/// holds. `runs` is sorted by name.
fn find(runs: &[Held], name: Name) -> (Option<u32>, u32) {
    let next = runs.partition_point(|run| run.name <= name);
    if let Some(run) = next.checked_sub(1).map(|last| runs[last])
        && run.name.run == name.run
        && name.offset - run.name.offset < run.len
    {
        let skip = name.offset - run.name.offset;
        return (Some(run.at + skip), run.len - skip);
    }
    let next = runs.get(next).filter(|run| run.name.run == name.run);
    let free = next.map_or(u32::MAX, |run| run.name.offset - name.offset);
    (None, free)
}

/// The same changes, which keep what they delete and insert under one name.
/// Also the stretches of `before` whose characters are inserted at another
/// place or with another letter, and whether there are none and no name comes
/// in twice.
///
/// It is enough to look within each hunk. A hunk lies between two characters
/// that stay. A character between them in one text is between them in the other
/// too, if the texts have one order.
fn recognised(raw: &Changes, before: &Text, names: &Names) -> (Changes, Vec<Range<Pos>>, bool) {
    let mut out = Writer::default();
    let (mut gone, mut come) = (Vec::new(), Vec::new());
    let mut done = 0;
    for (hunk, pieces) in raw.hunks_with_pieces() {
        out.keep(hunk.at.0 - done);
        done = hunk.at.0 + hunk.deleted;
        let mut old = held(names, hunk.at.0..done);
        old.sort_unstable_by_key(|run| run.name);
        // Up to here, the deleted stretch is dealt with.
        let mut at = hunk.at.0;
        for mut rest in pieces {
            while rest.len > 0 {
                let (place, len) = rest.name.map_or((None, u32::MAX), |name| find(&old, name));
                let (now, later) = rest.split(len);
                rest = later;
                match place {
                    Some(place) if place >= at && same(before, place, now.text) => {
                        gone.extend(held(names, at..place));
                        out.delete(place - at);
                        out.keep(now.len);
                        at = place + now.len;
                    }
                    _ => {
                        come.extend(now.name.map(|name| Held {
                            name,
                            len: now.len,
                            at: 0,
                        }));
                        out.insert(now);
                    }
                }
            }
        }
        gone.extend(held(names, at..done));
        out.delete(done - at);
    }
    out.keep(raw.len_before() - done);
    // What is still both gone and come is not where it was among the characters
    // that stay, or not what it was.
    gone.sort_unstable_by_key(|run| run.name);
    come.sort_unstable_by_key(|run| run.name);
    let mut moved = Vec::new();
    for run in &come {
        let mut done = 0;
        while done < run.len {
            let (place, len) = find(&gone, run.name.after(done));
            let len = len.min(run.len - done);
            moved.extend(place.map(|at| Pos(at)..Pos(at + len)));
            done += len;
        }
    }
    let once = come.windows(2).all(|two| {
        two[0].name.run != two[1].name.run
            || two[0].name.after(two[0].len).offset <= two[1].name.offset
    });
    let sound = once && moved.is_empty();
    (finish(out), moved, sound)
}

fn held(names: &Names, range: Range<u32>) -> Vec<Held> {
    let mut at = range.start;
    let runs = names.slice(Pos(range.start)..Pos(range.end));
    runs.filter_map(|run| {
        let from = at;
        at += run.len();
        run.first().map(|name| Held {
            name,
            len: run.len(),
            at: from,
        })
    })
    .collect()
}

fn same(text: &Text, at: u32, other: &str) -> bool {
    let chars = text.rope().chars_at(at as usize);
    chars.zip(other.chars()).all(|(a, b)| a == b)
}

/// The same changes, which also keep equal text at both ends of a stretch where
/// no name says whether it is the same. Also these stretches.
fn guessed(certain: &Changes, before: &Text, names: &Names) -> (Changes, Vec<Range<Pos>>) {
    let mut out = Writer::default();
    let mut unsure = Vec::new();
    let mut done = 0;
    for (hunk, pieces) in certain.hunks_with_pieces() {
        out.keep(hunk.at.0 - done);
        done = hunk.at.0 + hunk.deleted;
        let pieces: Vec<_> = pieces.collect();
        let (mut head, mut tail) = (0, 0);
        if hunk.deleted > 0 && hunk.inserted_len > 0 {
            let old: Vec<_> = names.slice(hunk.at..Pos(done)).collect();
            let new: Vec<_> = pieces.iter().map(|piece| piece.names()).collect();
            if old.iter().chain(&new).any(|run| run.first().is_none()) {
                unsure.push(hunk.at..Pos(done));
                (head, tail) = equal_ends(before, done, hunk.inserted, &old, &new);
                if tail == 0 {
                    // Else only an insertion is left, at the end of the stretch,
                    // and queued text there would go in front of it. But what
                    // is inserted can be the text that it was typed behind.
                    head = head.min(hunk.deleted - 1);
                }
            }
        }
        out.keep(head);
        out.delete(hunk.deleted - head - tail);
        let (mut skip, mut left) = (head, hunk.inserted_len - head - tail);
        for piece in pieces {
            let (skipped, rest) = piece.split(skip);
            let (now, _) = rest.split(left);
            skip -= skipped.len;
            left -= now.len;
            out.insert(now);
        }
        out.keep(tail);
    }
    out.keep(certain.len_before() - done);
    (finish(out), unsure)
}

/// How many scalars are equal at the start and at the end of a deleted stretch,
/// which ends at `end` of `before`, and of `inserted`. Two that both have names
/// are not equal, since the names differ.
fn equal_ends(
    before: &Text,
    end: u32,
    inserted: &str,
    old: &[NameRun],
    new: &[NameRun],
) -> (u32, u32) {
    let sum = |runs: &[NameRun]| runs.iter().map(|run| run.len()).sum::<u32>();
    let shorter = sum(old).min(sum(new));
    let named = |run: &NameRun| std::iter::repeat_n(run.first().is_some(), run.len() as usize);
    let equal = |((a, b), (a_named, b_named)): &((char, char), (bool, bool))| {
        a == b && !(*a_named && *b_named)
    };
    let rope = before.rope();
    let text = rope
        .chars_at((end - sum(old)) as usize)
        .zip(inserted.chars());
    let names = old.iter().flat_map(named).zip(new.iter().flat_map(named));
    let head = text.zip(names).take(shorter as usize);
    let head = head.take_while(equal).count() as u32;

    let text = rope
        .chars_at(end as usize)
        .reversed()
        .zip(inserted.chars().rev());
    let names = old.iter().rev().flat_map(named);
    let names = names.zip(new.iter().rev().flat_map(named));
    let tail = text.zip(names).take((shorter - head) as usize);
    (head, tail.take_while(equal).count() as u32)
}

/// These changes lead from one valid text to another, so no length overflows.
fn finish(out: Writer) -> Changes {
    out.finish().expect("both texts are valid")
}
