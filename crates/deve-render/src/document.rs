//! The text of one revision, and its blocks.

use std::ops::Range;

use crate::source::{
    Parser,
    lines::Lines,
    model::{Body, Kind},
};

/// A label that the host counts up with every change of the text.
///
/// It is not a version of the ledger: a client shows text that no version has
/// yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(pub u64);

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
        have: Revision,
        /// The revision that did not fit.
        given: Revision,
    },
    /// An edit is out of order, outside the text, or inside a character.
    #[error("edit {index} is out of order, outside the text, or inside a character")]
    Range {
        /// Its place in the list, from 0.
        index: usize,
    },
    /// The text would be 4 GiB or longer.
    #[error("the text is 4 GiB or longer")]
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
    #[cfg_attr(not(test), expect(dead_code, reason = "R3 keeps layouts under it"))]
    pub id: BlockId,
    /// Where the block starts in the text.
    pub at: u32,
    pub body: Box<Body>,
}

/// What the last change cost, in things done and not in time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Work {
    /// How often the whole text was parsed.
    pub parses: u32,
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
/// One change costs O(text + blocks + edits) time. It allocates what comrak
/// needs for its tree, which is freed at once, and the blocks that changed.
pub struct Document {
    text: String,
    revision: Revision,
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

impl Document {
    /// A document with `text` at `revision`.
    ///
    /// # Errors
    ///
    /// [`DocumentError::TooLong`].
    pub fn new(text: String, revision: Revision) -> Result<Self, DocumentError> {
        check_length(text.len())?;
        let mut document = Self {
            text,
            revision,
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
        from: Revision,
        to: Revision,
        edits: &[Edit<'_>],
    ) -> Result<(), DocumentError> {
        if from != self.revision {
            return Err(self.wrong(from));
        }
        self.later(to)?;
        let mut kept = Vec::with_capacity(edits.len() + 1);
        let (mut old, mut new) = (0, 0);
        for (index, edit) in edits.iter().enumerate() {
            let Range { start, end } = edit.range;
            if start < old || self.text.get(start..end).is_none() {
                return Err(DocumentError::Range { index });
            }
            let len = start - old;
            kept.push(Kept { new, old, len });
            new += len + edit.text.len();
            old = end;
        }
        let len = self.text.len() - old;
        kept.push(Kept { new, old, len });
        check_length(new + len)?;

        // Every byte moves once, however many edits there are.
        let mut text = String::with_capacity(new + len);
        let mut old = 0;
        for edit in edits {
            text.push_str(&self.text[old..edit.range.start]);
            text.push_str(edit.text);
            old = edit.range.end;
        }
        text.push_str(&self.text[old..]);
        self.text = text;
        self.revision = to;
        self.read(&kept);
        Ok(())
    }

    /// Replaces the whole text, when there is no list of edits from the
    /// revision this document has.
    ///
    /// # Errors
    ///
    /// [`DocumentError::Revision`] if `revision` is not a later one, and
    /// [`DocumentError::TooLong`]. Nothing has changed then.
    pub fn reset(&mut self, text: String, revision: Revision) -> Result<(), DocumentError> {
        self.later(revision)?;
        check_length(text.len())?;
        self.text = text;
        self.revision = revision;
        self.read(&[]);
        Ok(())
    }

    /// The whole text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The revision of the text.
    #[must_use]
    pub fn revision(&self) -> Revision {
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

    fn wrong(&self, given: Revision) -> DocumentError {
        DocumentError::Revision {
            have: self.revision,
            given,
        }
    }

    fn later(&self, to: Revision) -> Result<(), DocumentError> {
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
        work.parses = read.parses;
        work.faults = read.faults;
        self.work = work;
    }
}

#[cfg_attr(not(test), expect(dead_code, reason = "R3 reads the blocks"))]
impl Document {
    pub(crate) fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub(crate) fn work(&self) -> Work {
        self.work
    }
}

fn check_length(len: usize) -> Result<(), DocumentError> {
    // `u32::MAX` itself stays free, so that every offset fits.
    if len < u32::MAX as usize {
        Ok(())
    } else {
        Err(DocumentError::TooLong)
    }
}
