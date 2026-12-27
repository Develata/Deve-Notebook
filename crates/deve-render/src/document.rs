//! The text of one revision, and its blocks.

use std::{
    hash::{Hash, Hasher},
    ops::Range,
    sync::Arc,
};

use crate::{
    changes::{Changes, Pos, Replaced},
    source::{
        Parser,
        lines::Lines,
        model::{Body, Kind},
    },
};

/// A label that the host counts up with every change of the text on screen.
///
/// It is not a version of the ledger, nor what a host calls the revision of a
/// text it has confirmed: a client shows text that no version has yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TextRevision(pub u64);

/// Tells one [`Document`] from every other one, also if both are at the same
/// [`TextRevision`]. No host has to invent it, and two documents never share
/// one.
// The address of an allocation that every copy keeps alive.
#[derive(Clone, Debug)]
pub struct DocumentId(Arc<()>);

impl PartialEq for DocumentId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for DocumentId {}

impl Hash for DocumentId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

/// One replacement in the text of the revision an edit starts from.
///
/// Offsets are UTF-8 bytes and lie on character boundaries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit<'a> {
    /// What is replaced. Empty for an insertion.
    pub range: Range<usize>,
    /// What stands there afterwards.
    pub text: &'a str,
}

/// Why a document did not take a change. It is as it was before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DocumentError {
    /// The edits start from another revision, or do not lead to a later one.
    #[error("the document is at revision {have:?}, not {given:?}, or that is not a later one")]
    Revision {
        /// The revision of the document.
        have: TextRevision,
        /// The revision that did not fit.
        given: TextRevision,
    },
    /// An edit is out of order, outside the text, or inside a character.
    #[error("edit {index} is out of order, outside the text, or inside a character")]
    Range {
        /// Its place in the list, from 0.
        index: usize,
    },
    /// The text would be 4 GiB or longer, or longer than this platform can hold.
    #[error("the text is 4 GiB or longer, or too long for this platform")]
    TooLong,
}

/// A heading of the outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    /// From 1 to 6.
    pub level: u8,
    /// The lines of the heading in the text.
    pub range: Range<usize>,
    /// What it displays, on one line. A formula is given as its source.
    pub title: String,
}

/// Names a block for as long as nothing about it changes. A view keeps what it
/// has laid out for a block under this name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BlockId(pub u64);

#[derive(Debug)]
pub(crate) struct Block {
    pub id: BlockId,
    /// Where the block starts in the text.
    pub at: u32,
    pub body: Box<Body>,
}

/// What the last change cost, in things done and not in time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Work {
    /// Blocks and cells in which the dialect overruled comrak.
    pub again: u32,
    /// Bytes that were looked at to read these again.
    pub steps: usize,
    /// Blocks of the new text.
    pub blocks: u32,
    /// Blocks that were compared with an old one.
    pub compared: u32,
    /// Blocks that were built anew.
    pub projected: u32,
    /// Blocks shown as source because their mapping failed its check. It counts
    /// defects of this crate: no text should give one.
    pub faults: u32,
}

/// The text of one revision, and its blocks.
///
/// **Invariant:** the blocks are those of a new document with the same text,
/// whatever edits led to it. Only their identities depend on the past.
///
/// One change costs O(text + blocks + edits) time. It allocates the new text,
/// what comrak needs for its tree, which is freed at once, and the blocks that
/// changed.
///
/// It remembers its last changes, so that what was found in an earlier text can
/// be brought up to date with [`Document::map`].
pub struct Document {
    id: DocumentId,
    text: String,
    revision: TextRevision,
    changes: Changes,
    lines: Lines,
    blocks: Vec<Block>,
    /// The blocks before the last change; empty between two changes.
    old: Vec<Block>,
    next_id: u64,
    parser: Parser,
    work: Work,
}

/// A stretch of the new text that is old text, byte for byte.
struct Kept {
    new: usize,
    old: usize,
    len: usize,
}

impl Kept {
    /// The bytes of `old` in the old text, which are at `new` now.
    fn of(old: Range<usize>, new: usize) -> Self {
        Self {
            new,
            old: old.start,
            len: old.len(),
        }
    }
}

impl Document {
    /// A document with `text` at `revision`.
    ///
    /// # Errors
    ///
    /// [`DocumentError::TooLong`].
    pub fn new(text: String, revision: TextRevision) -> Result<Self, DocumentError> {
        length([text.len()], LONGEST).ok_or(DocumentError::TooLong)?;
        let mut document = Self {
            id: DocumentId(Arc::new(())),
            text,
            revision,
            changes: Changes::new(revision),
            lines: Lines::default(),
            blocks: Vec::new(),
            old: Vec::new(),
            next_id: 0,
            parser: Parser::default(),
            work: Work::default(),
        };
        document.read(&[]);
        Ok(document)
    }

    /// Takes the text from revision `from` to `to`.
    ///
    /// The ranges of `edits` refer to the text before the change. They are
    /// ascending and do not overlap; two insertions at one place apply in the
    /// order of the list.
    ///
    /// # Errors
    ///
    /// Any [`DocumentError`]. Nothing has changed then.
    pub fn edit(
        &mut self,
        from: TextRevision,
        to: TextRevision,
        edits: &[Edit<'_>],
    ) -> Result<(), DocumentError> {
        if from != self.revision {
            return Err(self.wrong(from));
        }
        self.later(to)?;
        let mut end = 0;
        for (index, edit) in edits.iter().enumerate() {
            if edit.range.start < end || self.text.get(edit.range.clone()).is_none() {
                return Err(DocumentError::Range { index });
            }
            end = edit.range.end;
        }
        // The ranges are disjoint, so what they take away is in the text.
        let taken: usize = edits.iter().map(|e| e.range.len()).sum();
        let parts = edits.iter().map(|e| e.text.len());
        let parts = std::iter::once(self.text.len() - taken).chain(parts);
        let len = length(parts, LONGEST).ok_or(DocumentError::TooLong)?;
        let mut text = String::new();
        let reserved = text.try_reserve_exact(len);
        reserved.map_err(|_| DocumentError::TooLong)?;

        // Nothing fails from here on. Every byte moves once, however many edits
        // there are.
        let mut kept = Vec::with_capacity(edits.len() + 1);
        let mut old = 0;
        for edit in edits {
            kept.push(Kept::of(old..edit.range.start, text.len()));
            text.push_str(&self.text[old..edit.range.start]);
            text.push_str(edit.text);
            old = edit.range.end;
        }
        kept.push(Kept::of(old..self.text.len(), text.len()));
        text.push_str(&self.text[old..]);
        let replaced = edits.iter().map(|edit| Replaced {
            at: edit.range.start as u32,
            old: edit.range.len() as u32,
            new: edit.text.len() as u32,
        });
        self.changes.push(to, replaced);
        self.text = text;
        self.revision = to;
        self.read(&kept);
        Ok(())
    }

    /// Replaces the whole text, when there is no list of edits from the
    /// revision this document has.
    ///
    /// For [`Document::map`] it counts as one replacement: of what lies between
    /// the first difference of the two texts and the last one.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Revision`] if `revision` is not a later one, and
    /// [`DocumentError::TooLong`]. Nothing has changed then.
    pub fn reset(&mut self, text: String, revision: TextRevision) -> Result<(), DocumentError> {
        self.later(revision)?;
        length([text.len()], LONGEST).ok_or(DocumentError::TooLong)?;
        let (old, new) = (self.text.as_bytes(), text.as_bytes());
        let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let before = text.floor_char_boundary(same);
        let rest = old[before..].iter().rev().zip(new[before..].iter().rev());
        let same = rest.take_while(|(a, b)| a == b).count();
        let after = text.len() - text.ceil_char_boundary(text.len() - same);
        let kept = [
            Kept::of(0..before, 0),
            Kept::of(old.len() - after..old.len(), new.len() - after),
        ];
        let replaced = Replaced {
            at: before as u32,
            old: (old.len() - after - before) as u32,
            new: (new.len() - after - before) as u32,
        };
        self.changes.push(revision, std::iter::once(replaced));
        self.text = text;
        self.revision = revision;
        self.read(&kept);
        Ok(())
    }

    /// Where `at`, a place in the text of revision `from`, is in this text.
    ///
    /// It stays with the neighbour that its affinity names. If that one was
    /// deleted, it goes to the nearest one on the same side that is left.
    ///
    /// `None` if this document never had that revision, or if it was too long
    /// ago: the last 8,192 changes are remembered, fewer if they have more than
    /// 8,192 replacements together, and the very last one always.
    #[must_use]
    pub fn map(&self, from: TextRevision, at: Pos) -> Option<Pos> {
        if at.offset > LONGEST {
            return None;
        }
        let now = self.changes.map(from, at)?;
        self.text.is_char_boundary(now.offset).then_some(now)
    }

    /// The identity of this document.
    #[must_use]
    pub fn id(&self) -> &DocumentId {
        &self.id
    }

    /// The whole text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The revision of the text.
    #[must_use]
    pub fn revision(&self) -> TextRevision {
        self.revision
    }

    /// The headings, in order. Built while it is read.
    pub fn outline(&self) -> impl Iterator<Item = Heading> + '_ {
        self.blocks.iter().filter_map(|block| {
            let Kind::Heading { level } = block.body.kind else {
                return None;
            };
            let range = self.range(block);
            let source = &self.text[range.clone()];
            let mut title = String::new();
            for (at, what) in block.body.spans() {
                block.body.display(source, at, what, &mut title);
            }
            let title = title.replace('\n', " ");
            Some(Heading {
                level,
                range,
                title,
            })
        })
    }

    fn range(&self, block: &Block) -> Range<usize> {
        block.at as usize..(block.at + block.body.len) as usize
    }

    /// The text of a block.
    pub(crate) fn source(&self, block: &Block) -> &str {
        &self.text[self.range(block)]
    }

    /// Every byte of the text is in one of them. There is at least one.
    pub(crate) fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    #[cfg(test)]
    pub(crate) fn work(&self) -> Work {
        self.work
    }

    fn wrong(&self, given: TextRevision) -> DocumentError {
        DocumentError::Revision {
            have: self.revision,
            given,
        }
    }

    fn later(&self, to: TextRevision) -> Result<(), DocumentError> {
        if to > self.revision {
            Ok(())
        } else {
            Err(self.wrong(to))
        }
    }

    /// Reads the blocks of the text and keeps the old ones that are the same.
    ///
    /// A block is the same if all its bytes were kept, the old block at that
    /// place had the same bytes, and comrak now says the same about them: a
    /// reference defined elsewhere can change a block that nobody touched.
    /// Both lists are in order, so one walk over each is enough.
    fn read(&mut self, kept: &[Kept]) {
        std::mem::swap(&mut self.blocks, &mut self.old);
        self.lines.read(&self.text);
        let Self {
            text,
            lines,
            blocks,
            old,
            next_id,
            parser,
            ..
        } = self;
        let mut work = Work::default();
        let mut kept = kept.iter().peekable();
        let mut old = old.drain(..).peekable();
        let read = parser.read(text, lines, &mut |range, body| {
            work.blocks += 1;
            let at = range.start as u32;
            while kept.next_if(|k| k.new + k.len < range.end).is_some() {}
            let was = kept
                .peek()
                .filter(|k| k.new <= range.start)
                .map(|k| range.start - k.new + k.old);
            let same = was.and_then(|was| {
                while old.next_if(|b| (b.at as usize) < was).is_some() {}
                let block = old.next_if(|b| b.at as usize == was && b.body.len == body.len)?;
                work.compared += 1;
                (*block.body == *body).then_some(block)
            });
            blocks.push(match same {
                Some(block) => Block { at, ..block },
                None => {
                    work.projected += 1;
                    *next_id += 1;
                    Block {
                        id: BlockId(*next_id),
                        at,
                        body: Box::new(body.clone()),
                    }
                }
            });
        });
        drop(old);
        work.again = read.again;
        work.steps = read.steps;
        work.faults = read.faults;
        self.work = work;
    }
}

/// The longest text. `u32::MAX` itself stays free, so that every offset fits,
/// and no allocation is longer than `isize::MAX`.
pub(crate) const LONGEST: usize = longest(isize::MAX as usize);

const fn longest(allocation: usize) -> usize {
    let offsets = u32::MAX as usize - 1;
    if allocation < offsets {
        allocation
    } else {
        offsets
    }
}

/// The sum of `parts`; `None` if it is over `limit`.
pub(crate) fn length(parts: impl IntoIterator<Item = usize>, limit: usize) -> Option<usize> {
    let mut parts = parts.into_iter();
    let sum = parts.try_fold(0usize, |sum, part| sum.checked_add(part));
    sum.filter(|sum| *sum <= limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::Affinity;

    fn document(text: &str) -> Document {
        Document::new(text.to_owned(), TextRevision(7)).unwrap()
    }

    fn insertion(at: usize, text: &str) -> Edit<'_> {
        Edit {
            range: at..at,
            text,
        }
    }

    #[test]
    fn a_length_is_checked_before_it_is_used() {
        // What a 32-bit platform can allocate, and offsets of 32 bits.
        let small = longest(i32::MAX as usize);
        assert_eq!(small, 0x7fff_ffff);
        assert_eq!(longest(isize::MAX as usize), 0xffff_fffe);
        // B13: one string of 64 KiB, inserted 32,768 times.
        let parts = |n| std::iter::repeat_n(1 << 16, n);
        assert_eq!(length(parts(32_767), small), Some(0x7fff_0000));
        assert_eq!(length(parts(32_768), small), None);
        assert_eq!(length(parts(65_535), LONGEST), Some(0xffff_0000));
        assert_eq!(length(parts(65_536), LONGEST), None);
        // The sum itself does not fit.
        assert_eq!(length([usize::MAX, 1], usize::MAX), None);
        assert_eq!(length([usize::MAX, 0], usize::MAX), Some(usize::MAX));
    }

    #[test]
    fn a_text_that_is_too_long_changes_nothing() {
        // The edits borrow one string, so asking costs nothing.
        let chunk = "a".repeat(1 << 16);
        let edits = vec![insertion(1, &chunk); 65_536];
        let mut document = document("ab");
        let (from, to) = (TextRevision(7), TextRevision(8));
        let error = document.edit(from, to, &edits).unwrap_err();
        assert_eq!(error, DocumentError::TooLong);
        assert_eq!((document.text(), document.revision()), ("ab", from));
        document.edit(from, to, &edits[..1]).unwrap();
        assert_eq!(document.text().len(), 65_538);
    }

    #[test]
    fn two_documents_at_one_revision_are_two() {
        let (a, b) = (document("a"), document("a"));
        assert_eq!(a.revision(), b.revision());
        assert_ne!(a.id(), b.id());
        assert_eq!(a.id(), &a.id().clone());
        // The identity outlives the document, and no later one gets it.
        let id = a.id().clone();
        drop(a);
        for _ in 0..100 {
            assert_ne!(document("a").id(), &id);
        }
    }

    #[test]
    fn an_anchor_follows_the_edit_and_not_the_text() {
        // B2. Both edits lead to the same text and the same block.
        let place = Pos {
            offset: 500,
            affinity: Affinity::After,
        };
        let long = "a".repeat(1000);
        for (at, want) in [(0, 501), (1000, 500)] {
            let mut document = document(&long);
            let (from, to) = (TextRevision(7), TextRevision(8));
            document.edit(from, to, &[insertion(at, "a")]).unwrap();
            assert_eq!(document.text().len(), 1001);
            assert_eq!(document.map(from, place).unwrap().offset, want);
            assert_eq!(document.map(to, place), Some(place));
        }
    }

    #[test]
    fn a_reset_is_one_replacement() {
        let map = |old: &str, new: &str, offset, affinity| {
            let mut document = document(old);
            document.reset(new.to_owned(), TextRevision(8)).unwrap();
            assert_eq!(document.text(), new);
            let at = Pos { offset, affinity };
            document.map(TextRevision(7), at).unwrap().offset
        };
        use Affinity::{After, Before};
        assert_eq!(map("one two", "one 2 two", 4, After), 6);
        assert_eq!(map("one two", "one 2 two", 4, Before), 4);
        assert_eq!(map("one two", "one two", 5, After), 5);
        assert_eq!(map("one x two", "one two", 5, Before), 4);
        assert_eq!(map("a", "", 1, Before), 0);
        // The two characters share their first two bytes, or the last one.
        assert_eq!(map("a\u{4e2d}b", "a\u{4e2e}b", 4, After), 4);
        assert_eq!(map("a\u{4e2d}b", "a\u{4e2e}b", 1, Before), 1);
        assert_eq!(map("a\u{4e2d}b", "a\u{4e2e}b", 4, Before), 1);
        assert_eq!(map("a\u{4e2d}b", "a\u{4ead}b", 4, Before), 1);
        // It keeps the blocks that are the same.
        let mut document = document("x\n\ny\n\nz\n");
        let text = "x\n\nw\n\nz\n".to_owned();
        document.reset(text, TextRevision(8)).unwrap();
        assert_eq!(document.work().projected, 1);
    }

    #[test]
    fn a_place_of_an_unknown_revision_has_no_place() {
        let mut document = document("\u{e9}");
        let place = Pos {
            offset: 0,
            affinity: Affinity::After,
        };
        for revision in [6, 8] {
            assert_eq!(document.map(TextRevision(revision), place), None);
        }
        let outside = |offset| Pos { offset, ..place };
        for offset in [1, 3, usize::MAX] {
            assert_eq!(document.map(TextRevision(7), outside(offset)), None);
        }
        let (from, to) = (TextRevision(7), TextRevision(9));
        document.edit(from, to, &[insertion(0, "a")]).unwrap();
        assert_eq!(document.map(TextRevision(8), place), None);
        assert_eq!(document.map(TextRevision(7), place), Some(outside(1)));
        assert_eq!(document.map(TextRevision(7), outside(usize::MAX)), None);
    }
}
