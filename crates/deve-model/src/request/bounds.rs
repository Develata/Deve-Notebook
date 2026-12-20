//! P5-0 argument checks, independent of any repository or session.

use super::{Command, EditInput};
use crate::{NodeId, code::InvalidParamsReason};

/// Maximum UTF-8 bytes in a tree name.
pub const MAX_NAME_LEN: usize = 255;
/// Maximum UTF-8 bytes in an anchor name.
pub const MAX_ANCHOR_NAME_LEN: usize = 255;
/// Maximum UTF-8 bytes in an anchor message.
pub const MAX_ANCHOR_MESSAGE_LEN: usize = 16 * 1024;

/// The first invalid command argument, before settlement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldError {
    /// A reserved node or a name or message outside its bounds.
    InvalidParams(InvalidParamsReason),
    /// The main branch cannot be rebound or removed.
    AliasReserved,
    /// The first splice that starts before its predecessor ends.
    SplicesOutOfOrder(usize),
    /// Whole text is disabled.
    Unsupported,
}

type Check = Result<(), FieldError>;

pub(crate) fn node(id: NodeId) -> Check {
    if id.is_reserved() {
        return Err(FieldError::InvalidParams(InvalidParamsReason::ReservedNode));
    }
    Ok(())
}

pub(crate) fn tree_name(name: &str) -> Check {
    if !(1..=MAX_NAME_LEN).contains(&name.len())
        || matches!(name, "." | "..")
        || name.contains(['/', '\0'])
    {
        return Err(FieldError::InvalidParams(InvalidParamsReason::InvalidName));
    }
    Ok(())
}

pub(crate) fn anchor_name(name: &str) -> Check {
    if !(1..=MAX_ANCHOR_NAME_LEN).contains(&name.len()) {
        return Err(FieldError::InvalidParams(InvalidParamsReason::InvalidName));
    }
    Ok(())
}

pub(crate) fn anchor_message(message: &str) -> Check {
    if message.len() > MAX_ANCHOR_MESSAGE_LEN {
        return Err(FieldError::InvalidParams(
            InvalidParamsReason::MessageTooLong,
        ));
    }
    Ok(())
}

pub(crate) fn alias(name: &str) -> Check {
    if name == "main" {
        return Err(FieldError::AliasReserved);
    }
    Ok(())
}

pub(crate) fn edit(input: &EditInput<'_>, whole: bool) -> Check {
    match input {
        EditInput::Whole(_) if !whole => Err(FieldError::Unsupported),
        EditInput::Splices(list) => {
            if let Some(i) = list.windows(2).position(|pair| {
                u64::from(pair[0].pos) + u64::from(pair[0].len) > u64::from(pair[1].pos)
            }) {
                return Err(FieldError::SplicesOutOfOrder(i + 1));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

impl Command<'_> {
    /// Check the command's own bounds in field order, with whole text gated by the diff.
    pub fn fields(&self, whole: bool) -> Result<(), FieldError> {
        match self {
            Self::TreeRename { node: id, name, .. } => {
                node(*id)?;
                tree_name(name)
            }
            Self::TreeMove { node: id, .. }
            | Self::TreeRestore { node: id, .. }
            | Self::TreeDelete { node: id, .. } => node(*id),
            Self::DocCreate { name, .. } | Self::DirCreate { name, .. } => tree_name(name),
            Self::AnchorCreate { name, message, .. } => {
                anchor_name(name)?;
                anchor_message(message)
            }
            Self::BranchAliasPut { name, .. } | Self::BranchAliasRemove { name, .. } => alias(name),
            Self::DocEdit { input, .. } => edit(input, whole),
            Self::UndoIntent { .. } | Self::RedoOps { .. } => Ok(()),
        }
    }
}
