//! Carrying the user's queued edits over a step that someone else caused.

use crate::changes::{Span, Writer};
use crate::{ChangeError, Changes};

/// Two changes to one text, each made ready to follow the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rebased {
    /// The queued edit, for the text that the step led to.
    pub queued: Changes,
    /// The step, for the text with the queued edit.
    pub step: Changes,
}

/// Carries `queued` over `step`. Both are changes to the same text, and both
/// orders lead to the same one: `step` then `queued'`, and `queued` then
/// `step'`.
///
/// - What one of them deletes is gone. What the other inserted inside it stays.
/// - Where both insert into one gap, the queued text comes first. The exception
///   is queued text directly behind a stretch that the step replaced: it stays
///   behind the replacement. [`Role::Caret`](crate::Role::Caret) follows the
///   same rule, so the caret stays with the text it stands at.
pub fn rebase(queued: &Changes, step: &Changes) -> Result<Rebased, ChangeError> {
    if queued.len_before() != step.len_before() {
        return Err(ChangeError::WrongLength {
            expected: queued.len_before(),
            found: step.len_before(),
        });
    }
    let (mut queued_out, mut step_out) = (Writer::default(), Writer::default());
    let mut mine = queued.spans();
    let mut theirs = step.spans();
    // Text that replaces something waits here until the end of what it
    // replaces: queued text at any place before that end goes first.
    let mut waiting = Vec::new();
    loop {
        if let Some(Span::Insert(_)) = theirs.head {
            while let Some(Span::Insert(piece)) = theirs.head {
                waiting.push(piece);
                theirs.advance();
            }
        }
        let replaces = matches!(theirs.head, Some(Span::Delete(_)));
        if !replaces {
            // Either a plain insertion, where queued text goes first, or the
            // end of a replaced stretch, which was emptied below.
            while let Some(Span::Insert(piece)) = mine.head {
                queued_out.insert(piece);
                step_out.keep(piece.len);
                mine.advance();
            }
            for piece in waiting.drain(..) {
                queued_out.keep(piece.len);
                step_out.insert(piece);
            }
            let Some(Span::Keep(n)) = theirs.head else {
                break;
            };
            // Only up to the next insertion of the queue.
            let n = match mine.head {
                Some(Span::Keep(m) | Span::Delete(m)) => n.min(m),
                _ => break,
            };
            theirs.take(n);
            match mine.take(n) {
                Some(Span::Delete(_)) => queued_out.delete(n),
                _ => {
                    queued_out.keep(n);
                    step_out.keep(n);
                }
            }
            continue;
        }
        // Inside a stretch that the step deletes.
        while let Some(Span::Delete(n)) = theirs.head {
            match mine.head {
                Some(Span::Insert(piece)) => {
                    queued_out.insert(piece);
                    step_out.keep(piece.len);
                    mine.advance();
                }
                Some(Span::Keep(m)) => {
                    let n = n.min(m);
                    step_out.delete(n);
                    mine.take(n);
                    theirs.take(n);
                }
                Some(Span::Delete(m)) => {
                    let n = n.min(m);
                    mine.take(n);
                    theirs.take(n);
                }
                None => break,
            }
        }
        for piece in waiting.drain(..) {
            queued_out.keep(piece.len);
            step_out.insert(piece);
        }
    }
    Ok(Rebased {
        queued: queued_out.finish()?,
        step: step_out.finish()?,
    })
}
