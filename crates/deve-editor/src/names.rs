//! Which character is which: the names a host gives to the characters of a
//! text.

use crate::{ChangeError, Changes, Pos};
use std::ops::Range;

/// A run of characters that came into the document together. The host draws it,
/// and the editor only compares it.
///
/// Sixteen bytes hold a part of a hash, so a host whose operations have long
/// hashes for names needs no table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RunId(pub [u8; 16]);

/// The name of one character. It has it for ever, also while it is deleted and
/// when it comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name {
    /// The run it came with.
    pub run: RunId,
    /// Its place in that run.
    pub offset: u32,
}

impl Name {
    /// The name `n` characters further. A [`NameRun`] has room for it.
    pub(crate) fn after(self, n: u32) -> Self {
        Self {
            offset: self.offset + n,
            ..self
        }
    }
}

/// Neighbouring characters with consecutive names, or without names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameRun {
    first: Option<Name>,
    len: u32,
}

impl NameRun {
    /// `len` characters, the first of them named `first`. This is the one place
    /// where the numbers of a host come in, so no later sum can overflow.
    pub fn new(first: Option<Name>, len: u32) -> Result<Self, ChangeError> {
        if first.is_some_and(|name| name.offset.checked_add(len).is_none()) {
            return Err(ChangeError::BadName);
        }
        Ok(Self { first, len })
    }

    /// The name of the first character, if the host gave any.
    pub fn first(self) -> Option<Name> {
        self.first
    }

    /// The number of characters. Never zero in a [`Names`].
    pub fn len(self) -> u32 {
        self.len
    }

    /// Whether the run has no characters.
    pub fn is_empty(self) -> bool {
        self.len == 0
    }

    /// The first `n` characters and the rest.
    pub(crate) fn split(self, n: u32) -> (Self, Self) {
        let n = n.min(self.len);
        let rest = Self {
            first: self.first.map(|name| name.after(n)),
            len: self.len - n,
        };
        (Self { len: n, ..self }, rest)
    }
}

/// The names of all characters of a text, in its order.
///
/// The runs lie in chunks of at most [`CHUNK`]. An edit writes the chunks it
/// touches and reads the length of each chunk before them.
#[derive(Clone, Debug, Default)]
pub struct Names {
    chunks: Vec<Chunk>,
    len: u32,
}

#[derive(Clone, Debug)]
struct Chunk {
    len: u32,
    runs: Vec<NameRun>,
}

const CHUNK: usize = 64;

impl Names {
    /// The names in the order of the text.
    pub fn new(runs: impl IntoIterator<Item = NameRun>) -> Result<Self, ChangeError> {
        let mut all = Vec::new();
        let mut len = 0_u32;
        for run in runs {
            len = len.checked_add(run.len).ok_or(ChangeError::TooLong)?;
            join(&mut all, run);
        }
        let chunks = chunks(&all).collect();
        Ok(Self { chunks, len })
    }

    /// `len` characters without names.
    pub fn unnamed(len: u32) -> Self {
        let run = NameRun { first: None, len };
        Self::new([run]).expect("one length fits")
    }

    /// The number of characters.
    pub fn len(&self) -> u32 {
        self.len
    }

    /// Whether there are no characters.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The names of a range, which ends with the text at the latest.
    pub fn slice(&self, range: Range<Pos>) -> impl Iterator<Item = NameRun> + '_ {
        let mut skip = range.start.0;
        let mut left = range.end.0.saturating_sub(range.start.0);
        let first = self.chunks.iter().position(|chunk| {
            let holds = skip < chunk.len;
            if !holds {
                skip -= chunk.len;
            }
            holds
        });
        let chunks = &self.chunks[first.unwrap_or(self.chunks.len())..];
        let mut runs = chunks.iter().flat_map(|chunk| &chunk.runs);
        std::iter::from_fn(move || {
            while left > 0 {
                let (passed, run) = runs.next()?.split(skip);
                skip -= passed.len;
                let (run, _) = run.split(left);
                if run.len > 0 {
                    left -= run.len;
                    return Some(run);
                }
            }
            None
        })
    }

    /// Follows a change of the text.
    pub(crate) fn apply(&mut self, changes: &Changes) {
        // Last to first, so that each place is still the one in the text before.
        for (hunk, pieces) in changes.hunks_with_pieces().rev() {
            let runs = pieces.map(|piece| piece.names());
            self.splice(hunk.at.0, hunk.deleted, runs);
        }
    }

    fn splice(&mut self, at: u32, deleted: u32, inserted: impl Iterator<Item = NameRun>) {
        let end = at + deleted;
        // The chunks that hold a scalar of the range or touch it.
        let (mut first, mut from) = (0, 0);
        while first < self.chunks.len() && from + self.chunks[first].len < at {
            from += self.chunks[first].len;
            first += 1;
        }
        let (mut last, mut to) = (first, from);
        while last < self.chunks.len() && (to < end || last == first) {
            to += self.chunks[last].len;
            last += 1;
        }
        let mut runs = Vec::with_capacity(CHUNK);
        for run in self.slice(Pos(from)..Pos(at)) {
            join(&mut runs, run);
        }
        inserted.for_each(|run| join(&mut runs, run));
        for run in self.slice(Pos(end)..Pos(to)) {
            join(&mut runs, run);
        }
        // Few runs go together with the next ones, so chunks stay filled.
        if runs.len() < CHUNK / 2
            && let Some(next) = self.chunks.get(last)
        {
            next.runs.iter().for_each(|run| join(&mut runs, *run));
            last += 1;
        }
        let before: u32 = self.chunks[first..last].iter().map(|chunk| chunk.len).sum();
        self.len = self.len - before + chunks_len(&runs);
        self.chunks.splice(first..last, chunks(&runs));
    }
}

fn chunks_len(runs: &[NameRun]) -> u32 {
    runs.iter().map(|run| run.len).sum()
}

fn chunks(runs: &[NameRun]) -> impl Iterator<Item = Chunk> + '_ {
    runs.chunks(CHUNK).map(|runs| Chunk {
        len: chunks_len(runs),
        runs: runs.to_vec(),
    })
}

/// Adds a run, as a part of the last one where the names go on.
fn join(runs: &mut Vec<NameRun>, run: NameRun) {
    if run.len == 0 {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.first.map(|name| name.after(last.len)) == run.first
    {
        last.len += run.len;
        return;
    }
    runs.push(run);
}
