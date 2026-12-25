//! One text turned into another.

use crate::names::Reader;
use crate::{Confirmed, Name, NameRun, Pos, Role, Text};
use std::ops::Range;

/// What turns one text into another: which ranges go, and what comes in.
///
/// The form is canonical. Between two hunks there is at least one scalar that
/// stays, so a hunk is one gap in the kept text, with what was deleted there
/// and what was inserted there. Where exactly an insertion stood among the
/// deleted scalars is not kept, because no text shows it. So replacements that
/// touch are one replacement.
///
/// All operations are linear in the number of hunks and the inserted text,
/// never in the length of the text they apply to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changes {
    before: u32,
    after: u32,
    /// Everything inserted, joined.
    text: String,
    pieces: Vec<PieceRecord>,
    hunks: Vec<HunkRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PieceRecord {
    len: u32,
    /// Where it ends in `Changes::text`.
    text_end: usize,
    name: Option<Name>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HunkRecord {
    at: u32,
    deleted: u32,
    /// Where its pieces end in `Changes::pieces`.
    pieces_end: usize,
}

/// One gap: `deleted` scalars from `at` on are replaced by `inserted`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hunk<'a> {
    /// Where it begins in the text before.
    pub at: Pos,
    /// How many scalars go.
    pub deleted: u32,
    /// What comes in their place.
    pub inserted: &'a str,
    /// The scalars of `inserted`.
    pub inserted_len: u32,
}

/// A piece of inserted text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Piece<'a> {
    /// The text.
    pub text: &'a str,
    /// Its scalars.
    pub len: u32,
    /// The name of its first scalar. The next scalars have the names behind it.
    /// None for text that was typed here and that the host has not named yet.
    pub name: Option<Name>,
}

/// One replacement in a list, with its place in the text before all of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    /// Where it begins.
    pub at: Pos,
    /// How many scalars it deletes.
    pub len: u32,
    /// What it inserts.
    pub text: String,
}

impl Splice {
    pub(crate) fn borrowed(&self) -> (Pos, u32, &str) {
        (self.at, self.len, &self.text)
    }
}

/// Why changes cannot be built, joined or applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChangeError {
    /// A place or a range is outside the text.
    #[error("a change is outside the text")]
    OutOfRange,
    /// A splice begins before the end of the one before it.
    #[error("the splices are not in order")]
    OutOfOrder,
    /// The changes belong to a text of another length.
    #[error("the changes are for a text of {expected} scalars, not {found}")]
    WrongLength {
        /// The length the changes were made for.
        expected: u32,
        /// The length of the text or changes they met.
        found: u32,
    },
    /// The text would have more than `u32::MAX` scalars.
    #[error("the text would be longer than u32::MAX scalars")]
    TooLong,
    /// A run of names ends behind the last number.
    #[error("a run of names is longer than its numbers")]
    BadName,
    /// The host reports a character without its name.
    #[error("a character has no name")]
    NoName,
    /// Two characters have one name.
    #[error("two characters have one name")]
    NameTwice,
    /// A character is at another place among the ones that stay, or has another
    /// letter.
    #[error("a character changed its place or its letter")]
    NameMoved,
}

pub(crate) fn scalars(text: &str) -> Result<u32, ChangeError> {
    u32::try_from(text.chars().count()).map_err(|_| ChangeError::TooLong)
}

impl Changes {
    /// Changes that change nothing in a text of `len` scalars.
    pub fn identity(len: u32) -> Self {
        Self {
            before: len,
            after: len,
            text: String::new(),
            pieces: Vec::new(),
            hunks: Vec::new(),
        }
    }

    /// The changes made by a list of splices. Each begins at or behind the end
    /// of the one before, and all positions are in the text before the first.
    pub fn from_splices(len_before: u32, splices: &[Splice]) -> Result<Self, ChangeError> {
        Self::from_borrowed(len_before, splices.iter().map(Splice::borrowed))
    }

    /// Also takes replacements straight from a command, without first copying
    /// each string into a separate splice.
    pub(crate) fn from_borrowed<'a>(
        len_before: u32,
        splices: impl Iterator<Item = (Pos, u32, &'a str)>,
    ) -> Result<Self, ChangeError> {
        let mut out = Writer::default();
        let mut done = 0;
        for (at, len, text) in splices {
            let end = at.0.checked_add(len);
            if end.is_none_or(|end| end > len_before) {
                return Err(ChangeError::OutOfRange);
            }
            out.keep(at.0.checked_sub(done).ok_or(ChangeError::OutOfOrder)?);
            out.insert(Piece {
                text,
                len: scalars(text)?,
                name: None,
            });
            out.delete(len);
            done = at.0 + len;
        }
        out.keep(len_before - done);
        out.finish()
    }

    /// The change from a text of `len_before` scalars to another one, when no
    /// one says what happened in between: everything goes, and everything
    /// comes. The names tell what stayed ([`Confirmed::take`]).
    pub fn replace_all(len_before: u32, after: &Confirmed) -> Result<Self, ChangeError> {
        let mut out = Writer::default();
        let text = after.text();
        out.insert_from(text, Some(&mut after.names().reader()), Pos(0)..text.end())?;
        out.delete(len_before);
        out.finish()
    }

    /// The changes that take these back, for the text after them. `before` is
    /// the text they were made on.
    pub fn inverse(&self, before: &Text) -> Result<Self, ChangeError> {
        self.inverse_with(before, None)
    }

    /// The same, with the names of what comes back.
    pub(crate) fn inverse_named(&self, before: &Confirmed) -> Result<Self, ChangeError> {
        self.inverse_with(before.text(), Some(before.names().reader()))
    }

    fn inverse_with(
        &self,
        before: &Text,
        mut names: Option<Reader<'_>>,
    ) -> Result<Self, ChangeError> {
        if before.len() != self.before {
            return Err(ChangeError::WrongLength {
                expected: self.before,
                found: before.len(),
            });
        }
        let mut out = Writer::default();
        let mut done = 0;
        for hunk in self.hunks() {
            out.keep(hunk.at.0 - done);
            if let Some(names) = &mut names {
                names.skip(hunk.at.0 - done);
            }
            done = hunk.at.0 + hunk.deleted;
            out.insert_from(before, names.as_mut(), hunk.at..Pos(done))?;
            out.delete(hunk.inserted_len);
        }
        out.keep(self.before - done);
        out.finish()
    }

    /// The same changes with these names for all the inserted text, in its
    /// order.
    pub(crate) fn with_names(&self, names: &[NameRun]) -> Result<Self, ChangeError> {
        let inserted = self.pieces.iter().map(|piece| u64::from(piece.len)).sum();
        let named: u64 = names.iter().map(|run| u64::from(run.len())).sum();
        if inserted != named {
            let length = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
            return Err(ChangeError::WrongLength {
                expected: length(inserted),
                found: length(named),
            });
        }
        let mut names = names.iter().copied().filter(|run| !run.is_empty());
        let mut run = names.next();
        let mut out = Writer::default();
        let mut spans = self.spans();
        while let Some(span) = spans.head {
            let len = match (span, run) {
                (Span::Insert(_), Some(run)) => run.len(),
                _ => u32::MAX,
            };
            match spans.take(len) {
                Some(Span::Keep(n)) => out.keep(n),
                Some(Span::Delete(n)) => out.delete(n),
                Some(Span::Insert(piece)) => {
                    let (now, rest) = run.ok_or(ChangeError::NoName)?.split(piece.len);
                    out.insert(Piece {
                        name: Some(now.first()),
                        ..piece
                    });
                    run = Some(rest).filter(|rest| !rest.is_empty());
                    run = run.or_else(|| names.next());
                }
                None => break,
            }
        }
        out.finish()
    }

    /// The changes as an ordered list of splices, one for each hunk.
    pub fn splices(&self) -> Vec<Splice> {
        self.hunks()
            .map(|hunk| Splice {
                at: hunk.at,
                len: hunk.deleted,
                text: hunk.inserted.to_owned(),
            })
            .collect()
    }

    /// The length of the text before.
    pub fn len_before(&self) -> u32 {
        self.before
    }

    /// The length of the text after.
    pub fn len_after(&self) -> u32 {
        self.after
    }

    /// Whether nothing changes.
    pub fn is_identity(&self) -> bool {
        self.hunks.is_empty()
    }

    /// How many scalars come.
    pub fn inserted_len(&self) -> u32 {
        self.pieces.iter().map(|piece| piece.len).sum()
    }

    /// How many bytes come.
    pub(crate) fn inserted_bytes(&self) -> usize {
        self.text.len()
    }

    /// How many scalars go.
    pub fn deleted_len(&self) -> u32 {
        self.hunks.iter().map(|hunk| hunk.deleted).sum()
    }

    /// Joins `next` if it goes on in the one gap of these changes, and says
    /// whether it did. Text right behind the last one costs only its own
    /// length.
    pub(crate) fn grow(&mut self, next: &Self) -> bool {
        let ([hunk], [new]) = (&self.hunks[..], &next.hunks[..]) else {
            return false;
        };
        let end = self.after - (self.before - hunk.at - hunk.deleted);
        if new.at == end
            && new.deleted == 0
            && let ([piece], [more]) = (&mut self.pieces[..], &next.pieces[..])
            && (piece.name, more.name) == (None, None)
        {
            self.text.push_str(&next.text);
            piece.len += more.len;
            piece.text_end = self.text.len();
            self.after = next.after;
            return true;
        }
        match self.then(next) {
            Ok(joined) if joined.hunks.len() == 1 => {
                *self = joined;
                true
            }
            _ => false,
        }
    }

    /// The hunks, in the order of the text.
    pub fn hunks(&self) -> impl DoubleEndedIterator<Item = Hunk<'_>> + ExactSizeIterator {
        self.hunks_with_pieces().map(|(hunk, _)| hunk)
    }

    /// The hunks, each with the pieces that it inserts.
    pub(crate) fn hunks_with_pieces(
        &self,
    ) -> impl DoubleEndedIterator<Item = (Hunk<'_>, impl DoubleEndedIterator<Item = Piece<'_>>)>
    + ExactSizeIterator {
        (0..self.hunks.len()).map(|index| {
            let hunk = &self.hunks[index];
            let first = index.checked_sub(1).map_or(0, |i| self.hunks[i].pieces_end);
            let pieces = first..hunk.pieces_end;
            let whole = Hunk {
                at: Pos(hunk.at),
                deleted: hunk.deleted,
                inserted: &self.text[self.text_start(first)..self.text_start(hunk.pieces_end)],
                inserted_len: self.pieces[pieces.clone()]
                    .iter()
                    .map(|piece| piece.len)
                    .sum(),
            };
            (whole, pieces.map(|index| self.piece(index)))
        })
    }

    /// Where the piece `index` begins in the inserted text.
    fn text_start(&self, index: usize) -> usize {
        index.checked_sub(1).map_or(0, |i| self.pieces[i].text_end)
    }

    fn piece(&self, index: usize) -> Piece<'_> {
        let piece = &self.pieces[index];
        Piece {
            text: &self.text[self.text_start(index)..piece.text_end],
            len: piece.len,
            name: piece.name,
        }
    }

    /// These changes and then `next`, as one.
    pub fn then(&self, next: &Self) -> Result<Self, ChangeError> {
        if next.before != self.after {
            return Err(ChangeError::WrongLength {
                expected: next.before,
                found: self.after,
            });
        }
        let mut out = Writer::default();
        let mut first = self.spans();
        let mut second = next.spans();
        loop {
            // What the first change deleted is not in the text between.
            while let Some(Span::Delete(n)) = first.head {
                out.delete(n);
                first.advance();
            }
            let Some(head) = second.head else { break };
            let (n, keeps) = match head {
                Span::Insert(piece) => {
                    out.insert(piece);
                    second.advance();
                    continue;
                }
                Span::Keep(n) => (n, true),
                Span::Delete(n) => (n, false),
            };
            // Both describe the text between, and it has one length.
            let Some(between) = first.head else { break };
            let n = n.min(between.len());
            match (first.take(n), keeps) {
                (Some(Span::Keep(n)), true) => out.keep(n),
                (Some(Span::Keep(n)), false) => out.delete(n),
                (Some(Span::Insert(piece)), true) => out.insert(piece),
                _ => {}
            }
            second.take(n);
        }
        out.finish()
    }

    /// Where a position of the text before is in the text after.
    ///
    /// The map is monotone for one role. A position behind the end counts as
    /// the end.
    pub fn map(&self, at: Pos, role: Role) -> Pos {
        let at = at.0.min(self.before);
        // `at + inserted - deleted`, over the hunks that end before `at`.
        let (mut inserted, mut deleted) = (0, 0);
        for hunk in self.hunks() {
            let end = hunk.at.0 + hunk.deleted;
            if hunk.at.0 > at {
                break;
            }
            if at <= end {
                let behind = match role {
                    Role::Caret => hunk.deleted > 0 && at == end,
                    Role::Start => true,
                    Role::End => false,
                };
                let shown = hunk.at.0 - deleted + inserted;
                return Pos(shown + if behind { hunk.inserted_len } else { 0 });
            }
            inserted += hunk.inserted_len;
            deleted += hunk.deleted;
        }
        Pos(at - deleted + inserted)
    }

    pub(crate) fn spans(&self) -> Spans<'_> {
        let mut spans = Spans {
            changes: self,
            hunk: 0,
            piece: 0,
            done: 0,
            deleted: false,
            head: None,
        };
        spans.advance();
        spans
    }
}

/// A stretch of a change: what happens to the next scalars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Span<'a> {
    Keep(u32),
    Insert(Piece<'a>),
    Delete(u32),
}

impl Span<'_> {
    fn len(self) -> u32 {
        match self {
            Self::Keep(n) | Self::Delete(n) => n,
            Self::Insert(piece) => piece.len,
        }
    }
}

impl<'a> Piece<'a> {
    /// The first `n` scalars and the rest.
    pub(crate) fn split(self, n: u32) -> (Self, Self) {
        let cut = self
            .text
            .char_indices()
            .nth(n as usize)
            .map_or(self.text.len(), |(byte, _)| byte);
        let n = n.min(self.len);
        let (left, right) = self.text.split_at(cut);
        (
            Self {
                text: left,
                len: n,
                name: self.name,
            },
            Self {
                text: right,
                len: self.len - n,
                name: self.name.map(|name| name.after(n)),
            },
        )
    }

    /// Its names. An error for text that the host has not named.
    pub(crate) fn names(self) -> Result<NameRun, ChangeError> {
        NameRun::new(self.name.ok_or(ChangeError::NoName)?, self.len)
    }
}

/// Walks a change from the start of the text to its end. In each hunk, the
/// insertions come before the deletion.
pub(crate) struct Spans<'a> {
    changes: &'a Changes,
    hunk: usize,
    piece: usize,
    /// How much of the text before is already covered by spans.
    done: u32,
    /// Whether the deletion of the current hunk was given out.
    deleted: bool,
    /// The span to work on next.
    pub(crate) head: Option<Span<'a>>,
}

impl<'a> Spans<'a> {
    pub(crate) fn advance(&mut self) {
        self.head = self.next_span();
    }

    fn next_span(&mut self) -> Option<Span<'a>> {
        let changes = self.changes;
        while let Some(hunk) = changes.hunks.get(self.hunk) {
            if self.done < hunk.at {
                let n = hunk.at - self.done;
                self.done = hunk.at;
                return Some(Span::Keep(n));
            }
            if self.piece < hunk.pieces_end {
                self.piece += 1;
                return Some(Span::Insert(changes.piece(self.piece - 1)));
            }
            if !self.deleted && hunk.deleted > 0 {
                self.deleted = true;
                self.done += hunk.deleted;
                return Some(Span::Delete(hunk.deleted));
            }
            self.hunk += 1;
            self.deleted = false;
        }
        let rest = changes.before - self.done;
        self.done = changes.before;
        (rest > 0).then_some(Span::Keep(rest))
    }

    /// Whether the head is text that stands for a deleted stretch.
    pub(crate) fn is_replacement(&self) -> bool {
        matches!(self.head, Some(Span::Insert(_))) && self.changes.hunks[self.hunk].deleted > 0
    }

    /// Takes the first `n` scalars off the head, and all of a shorter one.
    pub(crate) fn take(&mut self, n: u32) -> Option<Span<'a>> {
        let head = self.head?;
        if n >= head.len() {
            self.advance();
            return Some(head);
        }
        let (taken, rest) = match head {
            Span::Keep(len) => (Span::Keep(n), Span::Keep(len - n)),
            Span::Delete(len) => (Span::Delete(n), Span::Delete(len - n)),
            Span::Insert(piece) => {
                let (taken, rest) = piece.split(n);
                (Span::Insert(taken), Span::Insert(rest))
            }
        };
        self.head = Some(rest);
        Some(taken)
    }
}

/// Writes changes in canonical form from spans in any order within a gap.
#[derive(Default)]
pub(crate) struct Writer {
    before: u64,
    after: u64,
    text: String,
    pieces: Vec<PieceRecord>,
    hunks: Vec<HunkRecord>,
    /// Whether the last hunk can still grow, because nothing was kept since.
    open: bool,
}

impl Writer {
    pub(crate) fn keep(&mut self, n: u32) {
        if n > 0 {
            self.open = false;
            self.before += u64::from(n);
            self.after += u64::from(n);
        }
    }

    pub(crate) fn delete(&mut self, n: u32) {
        if n > 0 {
            self.gap().deleted += n;
            self.before += u64::from(n);
        }
    }

    pub(crate) fn insert(&mut self, piece: Piece<'_>) {
        if piece.len == 0 {
            return;
        }
        let first = !self.open || self.gap_is_empty();
        self.gap();
        self.after += u64::from(piece.len);
        self.text.push_str(piece.text);
        let text_end = self.text.len();
        if let Some(last) = self.pieces.last_mut()
            && !first
            && last.name.map(|name| name.after(last.len)) == piece.name
        {
            last.len += piece.len;
            last.text_end = text_end;
            return;
        }
        self.pieces.push(PieceRecord {
            len: piece.len,
            text_end,
            name: piece.name,
        });
        self.gap().pieces_end += 1;
    }

    /// Inserts a range of a text. `names` stands at its start, and moves on to
    /// its end.
    pub(crate) fn insert_from(
        &mut self,
        text: &Text,
        mut names: Option<&mut Reader<'_>>,
        range: Range<Pos>,
    ) -> Result<(), ChangeError> {
        for chunk in text.chunks(range).map_err(|_| ChangeError::OutOfRange)? {
            let mut rest = Piece {
                text: chunk,
                len: scalars(chunk)?,
                name: None,
            };
            while rest.len > 0 {
                let run = names.as_mut().and_then(|names| names.take(rest.len));
                let (mut now, later) = rest.split(run.map_or(u32::MAX, NameRun::len));
                now.name = run.map(NameRun::first);
                self.insert(now);
                rest = later;
            }
        }
        Ok(())
    }

    fn gap_is_empty(&self) -> bool {
        let before = self
            .hunks
            .len()
            .checked_sub(2)
            .map_or(0, |i| self.hunks[i].pieces_end);
        self.pieces.len() == before
    }

    /// The hunk at the current place, begun if there is none.
    fn gap(&mut self) -> &mut HunkRecord {
        if !self.open {
            self.open = true;
            self.hunks.push(HunkRecord {
                // `finish` refuses a text that is too long for this.
                at: self.before as u32,
                deleted: 0,
                pieces_end: self.pieces.len(),
            });
        }
        self.hunks.last_mut().expect("a hunk is open")
    }

    pub(crate) fn finish(self) -> Result<Changes, ChangeError> {
        let length = |n: u64| u32::try_from(n).map_err(|_| ChangeError::TooLong);
        Ok(Changes {
            before: length(self.before)?,
            after: length(self.after)?,
            text: self.text,
            pieces: self.pieces,
            hunks: self.hunks,
        })
    }
}

/// Builds a host's report from edits that are applied one after another, each
/// with its place in the text that the ones before it left.
///
/// Joining `k` edits costs O(log k) passes over them, in whatever order their
/// places are.
pub struct Builder {
    len: u32,
    /// Runs of edits, joined like the digits of a binary counter: each run has
    /// more than the one behind it.
    runs: Vec<(u32, Changes)>,
}

impl Builder {
    /// Begins with a text of `len` scalars.
    pub fn new(len: u32) -> Self {
        Self {
            len,
            runs: Vec::new(),
        }
    }

    /// Inserts `text`, whose first scalar has the name `name`.
    pub fn insert(&mut self, at: Pos, text: &str, name: Name) -> Result<(), ChangeError> {
        let rest = self.len.checked_sub(at.0).ok_or(ChangeError::OutOfRange)?;
        let names = NameRun::new(name, scalars(text)?)?;
        let mut edit = Writer::default();
        edit.keep(at.0);
        edit.insert(Piece {
            text,
            len: names.len(),
            name: Some(name),
        });
        edit.keep(rest);
        self.push(edit)
    }

    /// Deletes `len` scalars from `at` on.
    pub fn delete(&mut self, at: Pos, len: u32) -> Result<(), ChangeError> {
        let rest =
            at.0.checked_add(len)
                .and_then(|end| self.len.checked_sub(end))
                .ok_or(ChangeError::OutOfRange)?;
        let mut edit = Writer::default();
        edit.keep(at.0);
        edit.delete(len);
        edit.keep(rest);
        self.push(edit)
    }

    fn push(&mut self, edit: Writer) -> Result<(), ChangeError> {
        let mut changes = edit.finish()?;
        self.len = changes.after;
        let mut count = 1;
        while let Some((last, _)) = self.runs.last()
            && *last <= count
        {
            let (last, earlier) = self.runs.pop().expect("there is a last run");
            changes = earlier.then(&changes)?;
            count += last;
        }
        self.runs.push((count, changes));
        Ok(())
    }

    /// All edits as one.
    pub fn finish(mut self) -> Result<Changes, ChangeError> {
        let Some((_, mut changes)) = self.runs.pop() else {
            return Ok(Changes::identity(self.len));
        };
        while let Some((_, earlier)) = self.runs.pop() {
            changes = earlier.then(&changes)?;
        }
        Ok(changes)
    }
}
