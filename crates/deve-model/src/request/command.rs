//! The durable command catalog and its canonical bytes (S2 §1.4, §1.10 and §6).

use super::{COMMAND_FORM, REQUEST_VERSION, RequestError};
use crate::{ActorId, BranchId, DocId, Frontier, IntentId, NodeId, OpId, RepoId};
use std::{collections::BTreeSet, fmt, str};

pub(crate) const METHOD_VERSION: u16 = 1;
const SPLICES: u8 = 0x01;
const WHOLE: u8 = 0x02;

/// The branch, causal base and intent of a command (S2 §6's B).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandBase {
    /// The resolved branch.
    pub branch: BranchId,
    /// The version against which the command was prepared.
    pub base: Frontier,
    /// The ID of this action within the command author's namespace.
    pub intent: IntentId,
}

/// One splice in the base's Unicode scalar coordinates.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Splice<'a> {
    /// The first scalar to replace, or the insertion point.
    pub pos: u32,
    /// The number of scalars to replace.
    pub len: u32,
    /// The replacement UTF-8 text.
    pub text: &'a str,
}

/// Text edit input. Whole text is carried as given for the host to diff.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EditInput<'a> {
    /// Splices in their supplied order against one base.
    Splices(Vec<Splice<'a>>),
    /// The desired full document content.
    Whole(&'a str),
}

/// The durable methods of S2 §6, with resolved IDs and v1 arguments.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command<'a> {
    /// Create a new document.
    DocCreate {
        /// Directory in which to create the document.
        parent: NodeId,
        /// Branch, base and intent.
        base: CommandBase,
        /// Name of the new document.
        name: &'a str,
    },
    /// Create a new directory.
    DirCreate {
        /// Directory in which to create the child.
        parent: NodeId,
        /// Branch, base and intent.
        base: CommandBase,
        /// Name of the new directory.
        name: &'a str,
    },
    /// Change a node's name.
    TreeRename {
        /// Node to rename.
        node: NodeId,
        /// Branch, base and intent.
        base: CommandBase,
        /// New name of the node.
        name: &'a str,
    },
    /// Change a node's parent.
    TreeMove {
        /// Node to move.
        node: NodeId,
        /// Branch, base and intent.
        base: CommandBase,
        /// Destination parent.
        dst: NodeId,
    },
    /// Move a node to TRASH.
    TreeDelete {
        /// Node to trash.
        node: NodeId,
        /// Branch, base and intent.
        base: CommandBase,
    },
    /// Restore a node from TRASH.
    TreeRestore {
        /// Node to restore.
        node: NodeId,
        /// Branch, base and intent.
        base: CommandBase,
        /// Destination parent.
        dst: NodeId,
    },
    /// Edit the text of a document.
    DocEdit {
        /// Document to edit.
        doc: DocId,
        /// Branch, base and intent.
        base: CommandBase,
        /// Whether the caller permits merging overlapping changes.
        merge: bool,
        /// The desired change or full content.
        input: EditInput<'a>,
    },
    /// Give a version a named anchor.
    AnchorCreate {
        /// Branch, version to anchor and intent.
        base: CommandBase,
        /// Anchor name.
        name: &'a str,
        /// Message attached to the anchor.
        message: &'a str,
    },
    /// Undo an author's intent.
    UndoIntent {
        /// Branch, base and intent of the undo.
        base: CommandBase,
        /// The author of the intent being undone.
        target_author: ActorId,
        /// The intent being undone.
        target_intent: IntentId,
    },
    /// Cancel the given undo operations.
    RedoOps {
        /// Branch, base and intent of the redo.
        base: CommandBase,
        /// The IDs of the undo operations to cancel.
        targets: BTreeSet<OpId>,
    },
    /// Create or update a branch alias.
    BranchAliasPut {
        /// The alias being changed.
        name: &'a str,
        /// Its expected old branch, or absence.
        expected: Option<BranchId>,
        /// The new branch to bind.
        to: BranchId,
        /// The intent of the alias write.
        intent: IntentId,
    },
    /// Remove a branch alias.
    BranchAliasRemove {
        /// The alias being removed.
        name: &'a str,
        /// The branch the alias is expected to point to.
        expected: BranchId,
        /// The intent of the alias write.
        intent: IntentId,
    },
}

/// An encodable v1 command with the request's bound author.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandV1<'a> {
    author: ActorId,
    command: Command<'a>,
}

impl<'a> CommandV1<'a> {
    /// Check that all counts and lengths fit their u32 fields.
    pub fn new(author: ActorId, command: Command<'a>) -> Result<Self, RequestError> {
        command.check_lengths()?;
        Ok(Self { author, command })
    }

    /// The author covered by the request digest.
    pub fn author(&self) -> ActorId {
        self.author
    }

    /// Borrow the resolved method and its arguments.
    pub fn command(&self) -> &Command<'a> {
        &self.command
    }

    /// Take ownership of the method and arguments.
    pub fn into_command(self) -> Command<'a> {
        self.command
    }

    pub(super) fn emit(&self, sink: impl FnMut(&[u8])) {
        let mut out = Writer(sink);
        out.str(self.command.method());
        out.bytes(&METHOD_VERSION.to_be_bytes());
        out.bytes(&self.author.0);
        self.command.emit_args(&mut out);
    }

    pub(super) fn decode(bytes: &'a [u8]) -> Result<(RepoId, Self), DecodeError> {
        let mut r = Reader(bytes);
        let repo = r.header()?;
        r.tag("request form", COMMAND_FORM)?;
        Ok((repo, Self::decode_body(r)?))
    }

    pub(crate) fn decode_body(mut r: Reader<'a>) -> Result<Self, DecodeError> {
        let method = r.str()?;
        let version = u16::from_be_bytes(r.array()?);
        if version != METHOD_VERSION {
            return Err(DecodeError::MethodVersion(version));
        }
        let author = ActorId(r.array()?);
        let command = Command::decode_args(method, &mut r)?;
        if !r.0.is_empty() {
            return Err(DecodeError::TrailingBytes);
        }
        Ok(Self { author, command })
    }
}

macro_rules! command_methods {
    ($($method:ident => $name:literal,)+) => {
        /// A durable v1 method, without its arguments.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum CommandMethod {
            $(#[doc = $name] $method,)+
        }
        impl CommandMethod {
            /// The canonical name in requests and on the wire.
            pub const fn name(self) -> &'static str {
                match self { $(Self::$method => $name,)+ }
            }
            /// Look up an exact, case-sensitive method name.
            pub fn from_name(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$method),)+ _ => None }
            }
        }
        impl Command<'_> {
            /// The method of this command.
            pub const fn command_method(&self) -> CommandMethod {
                match self { $(Self::$method { .. } => CommandMethod::$method,)+ }
            }
            /// The canonical method name.
            pub const fn method(&self) -> &'static str { self.command_method().name() }
        }
    };
}

command_methods! {
    DocCreate => "doc.create",
    DirCreate => "dir.create",
    TreeRename => "tree.rename",
    TreeMove => "tree.move",
    TreeDelete => "tree.delete",
    TreeRestore => "tree.restore",
    DocEdit => "doc.edit",
    AnchorCreate => "anchor.create",
    UndoIntent => "undo.intent",
    RedoOps => "redo.ops",
    BranchAliasPut => "branch.alias.put",
    BranchAliasRemove => "branch.alias.remove",
}

impl<'a> Command<'a> {
    fn check_lengths(&self) -> Result<(), RequestError> {
        fn check(len: usize) -> Result<(), RequestError> {
            u32::try_from(len).map_err(|_| RequestError::Length)?;
            Ok(())
        }

        match self {
            Self::DocCreate { base, name, .. }
            | Self::DirCreate { base, name, .. }
            | Self::TreeRename { base, name, .. } => {
                check(base.base.len())?;
                check(name.len())
            }
            Self::TreeMove { base, .. }
            | Self::TreeDelete { base, .. }
            | Self::TreeRestore { base, .. }
            | Self::UndoIntent { base, .. } => check(base.base.len()),
            Self::DocEdit { base, input, .. } => {
                check(base.base.len())?;
                match input {
                    EditInput::Splices(splices) => {
                        check(splices.len())?;
                        for splice in splices {
                            check(splice.text.len())?;
                        }
                        Ok(())
                    }
                    EditInput::Whole(text) => check(text.len()),
                }
            }
            Self::AnchorCreate {
                base,
                name,
                message,
            } => {
                check(base.base.len())?;
                check(name.len())?;
                check(message.len())
            }
            Self::RedoOps { base, targets } => {
                check(base.base.len())?;
                check(targets.len())
            }
            Self::BranchAliasPut { name, .. } | Self::BranchAliasRemove { name, .. } => {
                check(name.len())
            }
        }
    }

    fn emit_args(&self, out: &mut Writer<impl FnMut(&[u8])>) {
        match self {
            Self::DocCreate { parent, base, name }
            | Self::DirCreate { parent, base, name }
            | Self::TreeRename {
                node: parent,
                base,
                name,
            } => {
                out.bytes(&parent.0);
                out.base(base);
                out.str(name);
            }
            Self::TreeMove { node, base, dst } | Self::TreeRestore { node, base, dst } => {
                out.bytes(&node.0);
                out.base(base);
                out.bytes(&dst.0);
            }
            Self::TreeDelete { node, base } => {
                out.bytes(&node.0);
                out.base(base);
            }
            Self::DocEdit {
                doc,
                base,
                merge,
                input,
            } => {
                out.bytes(&doc.0);
                out.base(base);
                out.bytes(&[u8::from(*merge)]);
                match input {
                    EditInput::Splices(splices) => {
                        out.bytes(&[SPLICES]);
                        out.count(splices.len());
                        for splice in splices {
                            out.bytes(&splice.pos.to_be_bytes());
                            out.bytes(&splice.len.to_be_bytes());
                            out.str(splice.text);
                        }
                    }
                    EditInput::Whole(text) => {
                        out.bytes(&[WHOLE]);
                        out.str(text);
                    }
                }
            }
            Self::AnchorCreate {
                base,
                name,
                message,
            } => {
                out.base(base);
                out.str(name);
                out.str(message);
            }
            Self::UndoIntent {
                base,
                target_author,
                target_intent,
            } => {
                out.base(base);
                out.bytes(&target_author.0);
                out.bytes(&target_intent.0);
            }
            Self::RedoOps { base, targets } => {
                out.base(base);
                out.set32(targets.len(), targets.iter());
            }
            Self::BranchAliasPut {
                name,
                expected,
                to,
                intent,
            } => {
                out.str(name);
                out.bytes(&[u8::from(expected.is_some())]);
                if let Some(expected) = expected {
                    out.bytes(&expected.0);
                }
                out.bytes(&to.0);
                out.bytes(&intent.0);
            }
            Self::BranchAliasRemove {
                name,
                expected,
                intent,
            } => {
                out.str(name);
                out.bytes(&expected.0);
                out.bytes(&intent.0);
            }
        }
    }

    fn decode_args(method: &str, r: &mut Reader<'a>) -> Result<Self, DecodeError> {
        Ok(
            match CommandMethod::from_name(method).ok_or(DecodeError::UnknownMethod)? {
                CommandMethod::DocCreate => Self::DocCreate {
                    parent: NodeId(r.array()?),
                    base: r.base()?,
                    name: r.str()?,
                },
                CommandMethod::DirCreate => Self::DirCreate {
                    parent: NodeId(r.array()?),
                    base: r.base()?,
                    name: r.str()?,
                },
                CommandMethod::TreeRename => Self::TreeRename {
                    node: NodeId(r.array()?),
                    base: r.base()?,
                    name: r.str()?,
                },
                CommandMethod::TreeMove => Self::TreeMove {
                    node: NodeId(r.array()?),
                    base: r.base()?,
                    dst: NodeId(r.array()?),
                },
                CommandMethod::TreeDelete => Self::TreeDelete {
                    node: NodeId(r.array()?),
                    base: r.base()?,
                },
                CommandMethod::TreeRestore => Self::TreeRestore {
                    node: NodeId(r.array()?),
                    base: r.base()?,
                    dst: NodeId(r.array()?),
                },
                CommandMethod::DocEdit => Self::DocEdit {
                    doc: NodeId(r.array()?),
                    base: r.base()?,
                    merge: r.flag("merge")?,
                    input: r.edit_input()?,
                },
                CommandMethod::AnchorCreate => Self::AnchorCreate {
                    base: r.base()?,
                    name: r.str()?,
                    message: r.str()?,
                },
                CommandMethod::UndoIntent => Self::UndoIntent {
                    base: r.base()?,
                    target_author: ActorId(r.array()?),
                    target_intent: IntentId(r.array()?),
                },
                CommandMethod::RedoOps => Self::RedoOps {
                    base: r.base()?,
                    targets: r.set32()?.collect(),
                },
                CommandMethod::BranchAliasPut => Self::BranchAliasPut {
                    name: r.str()?,
                    expected: if r.flag("option")? {
                        Some(BranchId(r.array()?))
                    } else {
                        None
                    },
                    to: BranchId(r.array()?),
                    intent: IntentId(r.array()?),
                },
                CommandMethod::BranchAliasRemove => Self::BranchAliasRemove {
                    name: r.str()?,
                    expected: BranchId(r.array()?),
                    intent: IntentId(r.array()?),
                },
            },
        )
    }
}

struct Writer<F>(F);

impl<F: FnMut(&[u8])> Writer<F> {
    fn bytes(&mut self, bytes: &[u8]) {
        (self.0)(bytes);
    }

    fn count(&mut self, count: usize) {
        // CommandV1 construction checks all variable lengths.
        self.bytes(&(count as u32).to_be_bytes());
    }

    fn str(&mut self, s: &str) {
        self.count(s.len());
        self.bytes(s.as_bytes());
    }

    fn set32<'a>(&mut self, count: usize, ids: impl Iterator<Item = &'a OpId>) {
        self.count(count);
        for id in ids {
            self.bytes(&id.0);
        }
    }

    fn base(&mut self, base: &CommandBase) {
        self.bytes(&base.branch.0);
        self.set32(base.base.len(), base.base.iter());
        self.bytes(&base.intent.0);
    }
}

/// Structural failures decoding a canonical command request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodeError {
    /// A field or collection does not fit in the remaining bytes.
    Length,
    /// The request version is unsupported.
    RequestVersion(u16),
    /// The method version is unsupported.
    MethodVersion(u16),
    /// The method is absent from the durable catalog.
    UnknownMethod,
    /// A discriminator or flag has an unknown value.
    InvalidTag {
        /// The discriminator or flag's field.
        field: &'static str,
        /// The raw value.
        tag: u8,
    },
    /// A set contains repeated or descending IDs.
    SetOrder,
    /// A string contains invalid UTF-8.
    Utf8,
    /// Bytes remain after a complete command.
    TrailingBytes,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Length => f.write_str("request length exceeds available bytes"),
            Self::RequestVersion(version) => write!(f, "unsupported request version {version}"),
            Self::MethodVersion(version) => write!(f, "unsupported method version {version}"),
            Self::UnknownMethod => f.write_str("unknown command method"),
            Self::InvalidTag { field, tag } => write!(f, "unknown {field} tag {tag:#04x}"),
            Self::SetOrder => f.write_str("request set is not strictly increasing"),
            Self::Utf8 => f.write_str("invalid UTF-8 in request"),
            Self::TrailingBytes => f.write_str("trailing bytes in request"),
        }
    }
}

impl std::error::Error for DecodeError {}

pub(crate) struct Reader<'a>(pub(crate) &'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn header(&mut self) -> Result<RepoId, DecodeError> {
        let version = u16::from_be_bytes(self.array()?);
        if version != REQUEST_VERSION {
            return Err(DecodeError::RequestVersion(version));
        }
        Ok(RepoId(self.array()?))
    }

    pub(crate) fn take(&mut self, len: usize) -> Result<&'a [u8], DecodeError> {
        let (value, rest) = self.0.split_at_checked(len).ok_or(DecodeError::Length)?;
        self.0 = rest;
        Ok(value)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let (value, rest) = self.0.split_first_chunk().ok_or(DecodeError::Length)?;
        self.0 = rest;
        Ok(*value)
    }

    pub(crate) fn count(&mut self, min_item_bytes: usize) -> Result<usize, DecodeError> {
        let count = u32::from_be_bytes(self.array()?) as usize;
        if count > self.0.len() / min_item_bytes {
            return Err(DecodeError::Length);
        }
        Ok(count)
    }

    fn str(&mut self) -> Result<&'a str, DecodeError> {
        let len = self.count(1)?;
        str::from_utf8(self.take(len)?).map_err(|_| DecodeError::Utf8)
    }

    fn tag(&mut self, field: &'static str, expected: u8) -> Result<(), DecodeError> {
        let [tag] = self.array()?;
        if tag != expected {
            return Err(DecodeError::InvalidTag { field, tag });
        }
        Ok(())
    }

    fn flag(&mut self, field: &'static str) -> Result<bool, DecodeError> {
        match self.array()? {
            [0] => Ok(false),
            [1] => Ok(true),
            [tag] => Err(DecodeError::InvalidTag { field, tag }),
        }
    }

    fn set32(&mut self) -> Result<impl Iterator<Item = OpId> + use<'a>, DecodeError> {
        let count = self.count(32)?;
        let raw = self.take(count * 32)?;
        let (ids, _) = raw.as_chunks::<32>();
        if ids.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(DecodeError::SetOrder);
        }
        Ok(ids.iter().copied().map(OpId))
    }

    fn base(&mut self) -> Result<CommandBase, DecodeError> {
        Ok(CommandBase {
            branch: BranchId(self.array()?),
            base: self.set32()?.collect(),
            intent: IntentId(self.array()?),
        })
    }

    fn edit_input(&mut self) -> Result<EditInput<'a>, DecodeError> {
        match self.array()? {
            [SPLICES] => {
                let count = self.count(12)?;
                let splices = (0..count)
                    .map(|_| {
                        Ok(Splice {
                            pos: u32::from_be_bytes(self.array()?),
                            len: u32::from_be_bytes(self.array()?),
                            text: self.str()?,
                        })
                    })
                    .collect::<Result<_, _>>()?;
                Ok(EditInput::Splices(splices))
            }
            [WHOLE] => Ok(EditInput::Whole(self.str()?)),
            [tag] => Err(DecodeError::InvalidTag {
                field: "edit input",
                tag,
            }),
        }
    }
}
