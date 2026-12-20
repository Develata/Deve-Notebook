//! Subscriptions, pushes and staged charges.

use super::*;
use crate::request::MAX_NAME_LEN;

object! { Subscription {
    subscription: u32,
    window_bytes: u32,
} }

object! { StreamOpen {
    branch: BranchId,
    scope: Scope => stream_scope,
    window_bytes: u32 => window,
} }

object! { StreamResume {
    branch: BranchId,
    scope: Scope => stream_scope,
    cursor: Token,
    frontier_fingerprint: Digest,
    window_bytes: u32 => window,
} }

object! { StreamAck {
    subscription: u32,
    consumed_message: u64,
    applied_cursor: Option<Token>,
} }

object! { StreamClose {
    subscription: u32,
} }

object! { SnapshotBegin {
    subscription: u32,
    message: u64,
    version: Version,
} }

object! { SnapshotPart<'a> {
    subscription: u32,
    message: u64,
    part: u32,
    content: SnapshotContent<'a>,
} }

variants! { SnapshotContent<'a> {
    Tree(Vec<Node<'a>>) => "tree",
    Text(TextSlice<'a>) => "text",
} }

object! { TextSlice<'a> {
    text: Text<'a>,
    runs: Vec<Run>,
} }

object! { SnapshotEnd {
    subscription: u32,
    message: u64,
    parts: u32,
    bytes: u64,
    cursor: Token,
    fingerprint: Digest,
} }

object! { StreamPart<'a> {
    subscription: u32,
    message: u64,
    part: u32,
    content: ChangeContent<'a>,
} }

variants! { ChangeContent<'a> {
    Text(Vec<TextChange<'a>>) => "text",
    Tree(Vec<TreeChange<'a>>) => "tree",
} }

variants! { TextChange<'a> {
    Insert(InsertChange<'a>) => "insert",
    Delete(DeletePayload) => "delete",
} }

object! { InsertChange<'a> {
    pos: u32,
    op: OpId,
    offset: u32,
    len: u32,
    author: ActorId,
    text: Text<'a>,
} }

object! { TreeChange<'a> {
    id: NodeId,
    kind: NodeKind,
    before: Option<Placement<'a>>,
    after: Option<Placement<'a>>,
} }

object! { Placement<'a> {
    parent: NodeId,
    name: Text<'a> => |r, _| decode::bounded_text(r, 1, MAX_NAME_LEN),
} }

object! { CommitEnd {
    subscription: u32,
    message: u64,
    parts: u32,
    cursor: Token,
    version: Version,
} }

object! { StreamReset {
    subscription: u32,
    message: u64,
    code: ErrorCode => reset_code,
    detail: SnapshotLimit,
} }

object! { SnapshotLimit {
    limit: Option<u64>,
} }

fn window(raw: Raw<'_>, options: Options) -> Result<u32> {
    let value = u32::decode(raw, options)?;
    if value < options.window_min_bytes {
        return Err(ParamRule::Value.into());
    }
    Ok(value)
}
fn stream_scope(raw: Raw<'_>, options: Options) -> Result<Scope> {
    match Scope::decode(raw, options)? {
        s @ (Scope::Tree | Scope::Doc(_)) => Ok(s),
        _ => Err(ParamRule::Unsupported.into()),
    }
}
fn reset_code(raw: Raw<'_>, options: Options) -> Result<ErrorCode> {
    let code = ErrorCode::decode(raw, options)?;
    if !code.disposition().reset {
        return Err(ParamRule::Value.into());
    }
    Ok(code)
}

macro_rules! pushes {
    ($($variant:ident($ty:ty) => $name:literal,)*) => {
        /// A typed server notification.
        #[derive(Clone, Debug, Eq, PartialEq)]
        pub enum Push<'a> {
            $(#[doc = $name] $variant($ty),)*
        }
        impl<'a> Push<'a> {
            /// Notification method.
            pub const fn name(&self) -> &'static str {
                match self { $(Self::$variant(_) => $name,)* }
            }
            pub(crate) fn read(name: &str, raw: Raw<'a>) -> Result<Self> {
                let push = match name {
                    $($name => Self::$variant(<$ty>::decode(raw, Options::default())?),)*
                    _ => return Err(ParamRule::Variant.into()),
                };
                if let Self::StreamReset(r) = &push
                    && (r.code == ErrorCode::SnapshotTooLarge) != r.detail.limit.is_some()
                {
                    return Err(ParamRule::Value.into());
                }
                Ok(push)
            }
        }
        impl Encode for Push<'_> {
            fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
                match self { $(Self::$variant(p) => p.write_json(out),)* }
            }
        }
    }
}
pushes! {
    SnapshotBegin(SnapshotBegin) => "snapshot.begin",
    SnapshotPart(SnapshotPart<'a>) => "snapshot.part",
    SnapshotEnd(SnapshotEnd) => "snapshot.end",
    StreamPart(StreamPart<'a>) => "stream.part",
    CommitEnd(CommitEnd) => "commit.end",
    StreamReset(StreamReset) => "stream.reset",
}

/// Fixed bytes charged once at the start of each staged snapshot or commit.
pub const STAGED_FIXED_BYTES: u64 = 1024;
const PART: u64 = 128;
const RUN: u64 = 72;
const NODE: u64 = 96;
const TEXT_CHANGE: u64 = 104;
const TREE_CHANGE: u64 = 152;

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Run>() <= RUN as usize);
    assert!(size_of::<Node<'static>>() <= NODE as usize);
    assert!(size_of::<TextChange<'static>>() <= TEXT_CHANGE as usize);
    assert!(size_of::<TreeChange<'static>>() <= TREE_CHANGE as usize);
    // Include both end records, counters, paging and all container headers.
    type Fixed = (
        SnapshotBegin,
        SnapshotEnd,
        CommitEnd,
        [u64; 8],
        Vec<OpId>,
        Vec<SnapshotPart<'static>>,
        Vec<StreamPart<'static>>,
        [u8; 219],
    );
    assert!(size_of::<Fixed>() <= STAGED_FIXED_BYTES as usize);
    assert!(size_of::<SnapshotPart<'static>>() <= PART as usize);
    assert!(size_of::<StreamPart<'static>>() <= PART as usize);
};

impl Push<'_> {
    /// Incremental charge. The first part starts a commit, or its end does if empty.
    pub fn staged_bytes(&self) -> u64 {
        match self {
            Self::SnapshotBegin(p) => STAGED_FIXED_BYTES + 32 * u64::from(p.version.count),
            Self::SnapshotPart(p) => {
                PART + match &p.content {
                    SnapshotContent::Text(t) => t.text.len() as u64 + RUN * t.runs.len() as u64,
                    SnapshotContent::Tree(nodes) => {
                        nodes.iter().map(|n| NODE + n.name.len() as u64).sum()
                    }
                }
            }
            Self::StreamPart(p) => {
                let fixed = if p.part == 0 { STAGED_FIXED_BYTES } else { 0 };
                fixed
                    + PART
                    + match &p.content {
                        ChangeContent::Text(changes) => changes
                            .iter()
                            .map(|c| {
                                TEXT_CHANGE
                                    + match c {
                                        TextChange::Insert(i) => i.text.len() as u64,
                                        TextChange::Delete(_) => 0,
                                    }
                            })
                            .sum::<u64>(),
                        ChangeContent::Tree(changes) => changes
                            .iter()
                            .map(|c| {
                                TREE_CHANGE
                                    + c.before
                                        .iter()
                                        .chain(&c.after)
                                        .map(|p| p.name.len() as u64)
                                        .sum::<u64>()
                            })
                            .sum(),
                    }
            }
            Self::CommitEnd(p) => {
                32 * u64::from(p.version.count) + if p.parts == 0 { STAGED_FIXED_BYTES } else { 0 }
            }
            Self::SnapshotEnd(_) | Self::StreamReset(_) => 0,
        }
    }
}
