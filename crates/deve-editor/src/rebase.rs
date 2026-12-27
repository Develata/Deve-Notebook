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

/// Whose text comes first where both only insert into one gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// The queued text, so that text on screen stays before a caret behind it.
    Queued,
    /// The step's. For text that left the screen and may be in the document: it
    /// can come in with the step, and what was typed behind it then stays
    /// behind it. Also for text of the view that was typed behind such a text,
    /// as long as the host has said something that does not show.
    Step,
}

/// Carries `queued` over `step`. Both are changes to the same text, and both
/// orders lead to the same one: `step` then `queued'`, and `queued` then
/// `step'`.
///
/// - What one of them deletes is gone. What the other inserted inside it stays.
/// - Where both only insert into one gap, `first` says whose text comes first.
///   So it does for queued text in a stretch that the step deletes as a whole:
///   it goes before what the step put there, or behind it.
/// - A replacement keeps the place of what it replaces. So queued text directly
///   behind a stretch that the step replaced stays behind the replacement, and
///   a queued replacement stays behind what the step inserted directly before.
/// - A queued replacement has that place as long as the first character that it
///   replaces is left. Without it, it is a plain insertion where that was.
///
/// [`Role::Caret`](crate::Role::Caret) is where a queued insertion goes, not
/// where a queued replacement does. A caret behind either is behind text of
/// `queued`, so it is carried by `Rebased::step` and stays with that text.
pub fn rebase(queued: &Changes, step: &Changes, first: First) -> Result<Rebased, ChangeError> {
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
        while let Some(Span::Insert(piece)) = theirs.head {
            waiting.push(piece);
            theirs.advance();
        }
        let replaces = matches!(theirs.head, Some(Span::Delete(_)));
        if first == First::Step || !replaces && mine.is_replacement() {
            for piece in waiting.drain(..) {
                queued_out.keep(piece.len);
                step_out.insert(piece);
            }
        }
        if !replaces {
            // A plain insertion of the step waits, or nothing does.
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
