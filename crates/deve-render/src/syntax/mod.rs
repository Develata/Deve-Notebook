//! Syntax-aware edits on the source bytes (ADR 0022 §§2, 6).

mod convert;
mod list;

pub use list::ListAction;

use std::{borrow::Cow, ops::Range};

use crate::{
    Document, DocumentId, Edit, Stale, TextRevision, document::Block, source::model::MarkKind,
};

/// An intent computed on a particular text. The renderer never applies it.
#[derive(Debug)]
pub struct Plan {
    document: DocumentId,
    revision: TextRevision,
    edits: Vec<Replacement>,
    skipped: Vec<Skipped>,
}

#[derive(Debug)]
struct Replacement {
    range: Range<usize>,
    text: Cow<'static, str>,
}

/// A source range left alone by a command. A skipped join need not prevent a
/// delimiter change on the same formula.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    /// Bytes of the original document.
    pub range: Range<usize>,
    /// Why this part of the change was omitted.
    pub reason: SkipReason,
}

/// Why part of an intent did not give an edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// Only part of the formula was selected.
    Partial,
    /// Removing whitespace might change what the formula means.
    UnsafeJoin,
    /// Changing the delimiters did not preserve the formula in context.
    Delimiter,
}

/// A refused syntax command. There is no edit to submit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SyntaxError {
    /// The range is reversed, outside the text or cuts a character.
    #[error("expected a range on UTF-8 character boundaries")]
    Range,
    /// The target is not a task box of this document.
    #[error("expected the brackets of one task item")]
    NotTask,
    /// The position does not admit the requested list action.
    #[error("expected a list item at the caret")]
    NotItem,
    /// The conversion would need another pass or change a formula's extent.
    #[error("the conversion is not stable in this context")]
    NonIdempotent,
}

impl Plan {
    fn new(doc: &Document) -> Self {
        Self {
            document: doc.id().clone(),
            revision: doc.revision(),
            edits: Vec::new(),
            skipped: Vec::new(),
        }
    }

    fn replace(&mut self, range: Range<usize>, text: impl Into<Cow<'static, str>>) {
        self.edits.push(Replacement {
            range,
            text: text.into(),
        });
    }

    /// Identity of the document the command read.
    pub fn document(&self) -> &DocumentId {
        &self.document
    }

    /// The revision the command read.
    pub fn revision(&self) -> TextRevision {
        self.revision
    }

    /// Skipped changes in the original revision.
    pub fn skipped(&self) -> &[Skipped] {
        &self.skipped
    }

    /// Replacements in source order for [Document::edit]. An empty vector
    /// calls for no edit. The strings borrow the plan alone.
    ///
    /// # Errors
    ///
    /// [Stale::Document] or [Stale::Revision] if the target changed.
    pub fn edits<'a>(&'a self, doc: &Document) -> Result<Vec<Edit<'a>>, Stale> {
        if doc.id() != &self.document {
            return Err(Stale::Document);
        }
        if doc.revision() != self.revision {
            return Err(Stale::Revision {
                have: doc.revision(),
            });
        }
        Ok(self
            .edits
            .iter()
            .map(|e| Edit {
                range: e.range.clone(),
                text: &e.text,
            })
            .collect())
    }
}

fn block_at(doc: &Document, at: usize) -> &Block {
    // Even the empty document has a block starting at zero.
    let blocks = doc.blocks();
    let next = blocks.partition_point(|b| b.at as usize <= at);
    &blocks[next - 1]
}

impl Document {
    /// Set a task box to a target state. Give the entire bracketed range
    /// returned by [Object](crate::Object). A checked upper-case X is kept.
    ///
    /// # Errors
    ///
    /// [SyntaxError::Range] for invalid offsets, [SyntaxError::NotTask] if
    /// the range does not match a parsed task box.
    pub fn set_checked(&self, marker: Range<usize>, checked: bool) -> Result<Plan, SyntaxError> {
        let raw = self.text().get(marker.clone()).ok_or(SyntaxError::Range)?;
        let current = match raw {
            "[ ]" => false,
            "[x]" | "[X]" => true,
            _ => return Err(SyntaxError::NotTask),
        };
        let block = block_at(self, marker.start);
        if !block.body.marks.iter().any(|m| {
            m.kind == MarkKind::Task
                && (block.at + m.start) as usize == marker.start
                && (block.at + m.end) as usize == marker.end
        }) {
            return Err(SyntaxError::NotTask);
        }
        let mut plan = Plan::new(self);
        if current != checked {
            plan.replace(
                marker.start + 1..marker.end - 1,
                if checked { "x" } else { " " },
            );
        }
        Ok(plan)
    }
}
