//! What a client that sends commands does with a draft once it knows what
//! became of its earlier ones: the version the command names, the positions
//! in it, the command itself, and what its answer leaves for the next one.
//! P5's load through the engine and the wire driver share these rules.

use super::load::{Action, Base};
use super::shared::Class;
use anyhow::{Context, Result, bail, ensure};
use deve_model::{
    DocId, Frontier, OpId, Payload,
    request::{Command, CommandBase, EditInput, Splice},
};
use std::{sync::Mutex, time::Instant};

/// What a generator learns after its send. Sequence 0 is no command.
#[derive(Default)]
pub(crate) struct Feedback {
    /// The last refused command that a successor could name as its base.
    pub refused: u32,
    /// The last command whose length the writer corrected, and that length.
    pub corrected: Option<(u32, u32)>,
}

impl Feedback {
    /// Only the refused command's own successors lose their view. A successor
    /// that is already queued is the head by now, and the writer rebases it.
    pub fn refresh(&self, head: Option<u32>) -> bool {
        head.is_some_and(|seq| seq == self.refused)
    }

    pub fn corrected_len(&self, head: u32) -> Option<u32> {
        self.corrected
            .filter(|(seq, _)| *seq == head)
            .map(|(_, n)| n)
    }
}

/// The client's last command that a successor can name as its base.
pub(crate) struct Head {
    pub seq: u32,
    pub hot: usize,
    /// `None` if it was refused.
    pub id: Option<OpId>,
    /// When its answer came.
    #[cfg_attr(
        not(feature = "engine"),
        allow(dead_code, reason = "P5 counts with it")
    )]
    pub returned: Instant,
    /// The length it ends with, where the writer corrected it.
    pub corrected: Option<u32>,
}

/// The receipt of the command `seq` on hot document `hot`.
pub(crate) fn head(tip: Option<&Head>, seq: u32, hot: usize) -> Result<&Head> {
    tip.filter(|h| h.seq == seq && h.hot == hot)
        .context("missing predecessor receipt")
}

/// Where a draft's base came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Origin {
    /// The client's own last command.
    Own,
    /// A published version.
    Published,
    /// The present heads, since the command it named was refused.
    Rebased,
}

/// The version a draft names.
pub(crate) struct Based {
    pub origin: Origin,
    pub parents: Frontier,
    /// The length the draft's positions must fit, when the one they were drawn
    /// in is no longer known to hold.
    pub len: Option<u32>,
}

/// The version the draft's `base` names. `live` is the newest published
/// version of its document and that version's length.
pub(crate) fn based(
    tip: Option<&Head>,
    hot: usize,
    base: &Base<u32>,
    live: (&[OpId], u32),
) -> Result<Based> {
    Ok(match base {
        Base::Own(seq) => {
            let head = head(tip, *seq, hot)?;
            match head.id {
                Some(id) => Based {
                    origin: Origin::Own,
                    parents: [id].into(),
                    len: head.corrected,
                },
                // Only a base that names the refused command itself is lost. A
                // rebased successor commits on the present heads, so the
                // commands that chain on it have a real base again.
                None => Based {
                    origin: Origin::Rebased,
                    parents: live.0.iter().copied().collect(),
                    len: Some(live.1),
                },
            }
        }
        Base::Published(ids) => Based {
            origin: Origin::Published,
            parents: ids.iter().copied().collect(),
            len: None,
        },
        Base::Block(_) => bail!("unprepared block"),
    })
}

/// Puts the action's positions inside a version of `len` scalars, and gives the
/// length that version then ends with, where the action is a splice.
pub(crate) fn fit(action: &mut Action<u32>, len: u32) -> Result<Option<u32>> {
    Ok(match action {
        Action::Op(Payload::Insert { pos, text }) => {
            *pos = (*pos).min(len);
            Some(len + text.chars().count() as u32)
        }
        Action::Op(Payload::Delete { pos, len: width }) => {
            ensure!(*width <= len, "rebased deletion wider than document");
            *pos = (*pos).min(len - *width);
            Some(len - *width)
        }
        _ => None,
    })
}

fn splice(pos: u32, len: u32, text: &str) -> EditInput<'_> {
    EditInput::Splices(vec![Splice { pos, len, text }])
}

/// The command of `action` on `doc`. `target` is the op a redo cancels, and
/// `whole` the full text an insert sends in place of its splice.
pub(crate) fn command<'a>(
    doc: DocId,
    base: CommandBase,
    action: &'a Action<u32>,
    target: Option<OpId>,
    whole: Option<&'a str>,
) -> Result<Command<'a>> {
    Ok(match action {
        Action::Op(Payload::Insert { pos, text }) => Command::DocEdit {
            doc,
            base,
            merge: false,
            input: match whole {
                Some(draft) => EditInput::Whole(draft),
                None => splice(*pos, 0, text),
            },
        },
        Action::Op(Payload::Delete { pos, len }) => Command::DocEdit {
            doc,
            base,
            merge: false,
            input: splice(*pos, *len, ""),
        },
        Action::Op(Payload::Undo { target }) => Command::UndoIntent {
            base,
            target_author: target.author,
            target_intent: target.intent,
        },
        Action::Redo(_) => Command::RedoOps {
            base,
            targets: [target.context("the redo's target was refused")?].into(),
        },
        _ => bail!("unexpected action"),
    })
}

/// What the answer of command `answered` leaves for the client's next ones.
/// No command chains on a long branch.
pub(crate) fn answered(
    tip: &mut Option<Head>,
    feedback: &Mutex<Feedback>,
    class: Class,
    answered: Head,
) {
    if class == Class::LongBranch {
        return;
    }
    let mut feedback = feedback.lock().unwrap();
    if answered.id.is_none() {
        *feedback = Feedback {
            refused: answered.seq,
            corrected: None,
        };
    } else if let Some(len) = answered.corrected {
        feedback.corrected = Some((answered.seq, len));
    }
    *tip = Some(answered);
}
