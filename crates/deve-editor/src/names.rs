//! Which character is which: the names a host gives to the characters of a
//! text.

use crate::{ChangeError, Changes};
use std::sync::Arc;

/// A run of characters that came into the document together. The host draws it,
/// and the editor only compares it.
///
/// It has room for a whole SHA-256, so a host whose operations are known by
/// their hash needs neither a table nor a shorter form that two of them could
/// share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RunId(pub [u8; 32]);

/// The name of one character. It has it for ever, also while it is deleted and
/// when it comes back, and no other character ever has it.
///
/// The editor takes this on trust. That a character got another name looks
/// just like its deletion and the arrival of an equal one.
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

/// Neighbouring characters with consecutive names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NameRun {
    first: Name,
    len: u32,
}

impl NameRun {
    /// `len` characters, the first of them named `first`. This is the one place
    /// where the numbers of a host come in, so no later sum can overflow.
    pub fn new(first: Name, len: u32) -> Result<Self, ChangeError> {
        match first.offset.checked_add(len) {
            Some(_) => Ok(Self { first, len }),
            None => Err(ChangeError::BadName),
        }
    }

    /// The name of the first character.
    pub fn first(self) -> Name {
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
            first: self.first.after(n),
            len: self.len - n,
        };
        (Self { len: n, ..self }, rest)
    }

    /// Whether `next` goes on where this run ends.
    fn goes_on(self, next: Self) -> bool {
        self.first.after(self.len) == next.first
    }
}

/// Whether no name is in two of the runs, which are sorted.
pub(crate) fn each_once(sorted: impl IntoIterator<Item = NameRun>) -> Result<(), ChangeError> {
    let mut last: Option<NameRun> = None;
    for run in sorted {
        if let Some(last) = last
            && last.first.run == run.first.run
            && last.first.offset + last.len > run.first.offset
        {
            return Err(ChangeError::NameTwice);
        }
        last = Some(run);
    }
    Ok(())
}

/// The names of all characters of a text, in its order.
///
/// The runs lie in chunks of at most `CHUNK`. Copies share them. Two
/// neighbours never fit into one chunk, so on average half of it is filled.
#[derive(Clone, Debug, Default)]
pub struct Names {
    chunks: Vec<Chunk>,
    len: u32,
}

#[derive(Clone, Debug)]
struct Chunk {
    len: u32,
    runs: Arc<[NameRun]>,
}

const CHUNK: usize = 64;

impl Names {
    /// The names in the order of the text. No name may be there twice.
    pub fn new(runs: impl IntoIterator<Item = NameRun>) -> Result<Self, ChangeError> {
        let mut out = Writer::default();
        let mut sorted = Vec::new();
        let mut len = 0_u32;
        for run in runs {
            len = len.checked_add(run.len).ok_or(ChangeError::TooLong)?;
            out.push(run);
            sorted.push(run);
        }
        sorted.retain(|run| !run.is_empty());
        sorted.sort_unstable();
        each_once(sorted)?;
        Ok(out.finish())
    }

    /// The number of characters.
    pub fn len(&self) -> u32 {
        self.len
    }

    /// Whether there are no characters.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The runs in the order of the text.
    pub fn runs(&self) -> impl Iterator<Item = NameRun> + '_ {
        let runs = self.chunks.iter().flat_map(|chunk| chunk.runs.iter());
        runs.copied()
    }

    pub(crate) fn reader(&self) -> Reader<'_> {
        Reader {
            chunks: self.chunks.iter(),
            runs: [].iter(),
            rest: None,
            left: 0,
        }
    }

    /// The names after a change of the text. Reads each chunk once and copies
    /// the runs of those that the change touches.
    pub(crate) fn changed(&self, changes: &Changes) -> Result<Self, ChangeError> {
        let mut old = self.reader();
        let mut out = Writer::default();
        out.done.chunks.reserve(self.chunks.len() + 1);
        let mut done = 0;
        for (hunk, pieces) in changes.hunks_with_pieces() {
            old.copy(hunk.at.0 - done, &mut out);
            old.skip(hunk.deleted);
            done = hunk.at.0 + hunk.deleted;
            for piece in pieces {
                out.push(piece.names()?);
            }
        }
        old.copy(self.len - done, &mut out);
        Ok(out.finish())
    }
}

/// Reads names from the start of a text to its end, and never goes back. So a
/// pass costs one look at each chunk, however many ranges it asks for.
pub(crate) struct Reader<'a> {
    chunks: std::slice::Iter<'a, Chunk>,
    /// The chunk that is begun: its next runs, what is left of the last one,
    /// and the characters of both.
    runs: std::slice::Iter<'a, NameRun>,
    rest: Option<NameRun>,
    left: u32,
}

impl<'a> Reader<'a> {
    /// The next chunk, if none is begun and this one has at most `n`
    /// characters.
    fn whole(&mut self, n: u32) -> Option<&'a Chunk> {
        let next = self.chunks.as_slice().first()?;
        if self.left > 0 || next.len > n {
            return None;
        }
        #[cfg(test)]
        reads::one();
        self.chunks.next()
    }

    /// The names of the next characters, as many as go on, but at most `n`.
    /// None if `n` is zero or the text ends.
    pub(crate) fn take(&mut self, n: u32) -> Option<NameRun> {
        if n == 0 {
            return None;
        }
        if self.left == 0 {
            let chunk = self.whole(u32::MAX)?;
            self.runs = chunk.runs.iter();
            self.left = chunk.len;
        }
        let run = match self.rest.take() {
            Some(rest) => rest,
            None => *self.runs.next()?,
        };
        let (now, rest) = run.split(n);
        self.rest = Some(rest).filter(|rest| !rest.is_empty());
        self.left -= now.len;
        Some(now)
    }

    /// Goes `n` characters further.
    pub(crate) fn skip(&mut self, mut n: u32) {
        while n > 0 {
            let passed = match self.whole(n) {
                Some(chunk) => Some(chunk.len),
                None => self.take(n).map(NameRun::len),
            };
            let Some(passed) = passed else { return };
            n -= passed;
        }
    }

    fn copy(&mut self, mut n: u32, out: &mut Writer) {
        while n > 0 {
            if let Some(chunk) = self.whole(n) {
                n -= chunk.len;
                out.share(chunk);
            } else if let Some(run) = self.take(n) {
                n -= run.len;
                out.push(run);
            } else {
                return;
            }
        }
    }
}

/// Writes names from the start of a text to its end.
#[derive(Default)]
struct Writer {
    done: Names,
    open: Vec<NameRun>,
}

impl Writer {
    /// Adds a run, as a part of the last one where the names go on.
    fn push(&mut self, run: NameRun) {
        if run.is_empty() {
            return;
        }
        if let Some(last) = self.open.last_mut()
            && last.goes_on(run)
        {
            last.len += run.len;
            return;
        }
        if self.open.len() == CHUNK {
            self.close();
        } else if self.open.is_empty() && self.fits(CHUNK - 1) {
            self.reopen();
            return self.push(run);
        }
        self.open.push(run);
    }

    /// Adds a whole chunk. It stays as it is, unless it fits behind the runs
    /// before it.
    fn share(&mut self, chunk: &Chunk) {
        let room = CHUNK - chunk.runs.len();
        if self.open.is_empty() && self.fits(room) {
            self.reopen();
        }
        if !self.open.is_empty() && self.open.len() <= room {
            chunk.runs.iter().for_each(|run| self.push(*run));
            return;
        }
        self.close();
        self.done.len += chunk.len;
        self.done.chunks.push(chunk.clone());
    }

    /// Whether the last chunk has at most so many runs.
    fn fits(&self, room: usize) -> bool {
        let last = self.done.chunks.last();
        last.is_some_and(|last| last.runs.len() <= room)
    }

    /// Takes the last chunk back, to go on behind its runs.
    fn reopen(&mut self) {
        if let Some(last) = self.done.chunks.pop() {
            self.done.len -= last.len;
            self.open.extend_from_slice(&last.runs);
        }
    }

    fn close(&mut self) {
        if self.open.is_empty() {
            return;
        }
        let len = self.open.iter().map(|run| run.len).sum();
        self.done.len += len;
        self.done.chunks.push(Chunk {
            len,
            runs: self.open.as_slice().into(),
        });
        self.open.clear();
    }

    fn finish(mut self) -> Names {
        self.close();
        let mut pairs = self.done.chunks.windows(2);
        debug_assert!(pairs.all(|pair| pair[0].runs.len() + pair[1].runs.len() > CHUNK));
        self.done
    }
}

/// Counts the chunks that readers look at.
#[cfg(test)]
pub(crate) mod reads {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn one() {
        COUNT.set(COUNT.get() + 1);
    }

    pub(crate) fn during<T>(call: impl FnOnce() -> T) -> (usize, T) {
        let before = COUNT.get();
        let result = call();
        (COUNT.get() - before, result)
    }
}
