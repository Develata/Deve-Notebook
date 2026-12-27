//! Post-Open peer pushes. See docs/work/5-sync.md §7.
use super::*;
use crate::json::parse;

/// Encoded message ceiling, in bytes.
pub const MESSAGE: usize = 128 << 10;
/// Full raw part.
pub const PART: usize = 64 << 10;
/// Page and sender credit in bytes.
pub const WINDOW: usize = 2 << 20;
/// Maximum number of entries on one page.
pub const ITEMS: usize = 256;

variants!(EndPoint { Dialler => "dialler", Acceptor => "acceptor", });
variants!(Mode { Direct => "direct", Exact => "exact", });
variants!(Abort {
    Protocol => "Protocol", Limit => "Limit", Copy => "Copy", Busy => "Busy",
    Timeout => "Timeout", Reset => "Reset", Authority => "Authority", Store => "Store",
});

// Check decoded length before Bytes allocates (including the last padded group).
fn blob<const MIN: usize, const MAX: usize>(raw: Raw<'_>, options: Options) -> Result<Bytes> {
    let s = parse::string(raw)?;
    let n = s.len() / 4 * 3;
    let pad = usize::from(s.ends_with('=')) + usize::from(s.ends_with("=="));
    if !s.len().is_multiple_of(4) || !(MIN..=MAX).contains(&n.saturating_sub(pad)) {
        return Err(ParamRule::Length.into());
    }
    Bytes::decode(raw, options)
}

impl Body {
    /// Validate locally built data with the same limits as received pushes.
    /// All variable metadata outside arrays and blobs is fixed-width or
    /// minimal integer text. Even the largest such header fits 4 KiB.
    pub fn check(&self) -> std::result::Result<(), Abort> {
        use Body::*;
        let versions_ok = |v: &Bytes| v.0.len() == 8192 && v.0[0] & 1 == 0;
        let page = |n| (1..=ITEMS).contains(&n);
        let valid = match self {
            Hello {
                versions,
                message,
                part,
                window,
                items,
                ..
            } => {
                versions_ok(versions)
                    && (
                        *message as usize,
                        *part as usize,
                        *window as usize,
                        *items as usize,
                    ) == (MESSAGE, PART, WINDOW, ITEMS)
            }
            Cut {
                position,
                heads,
                digests,
            } => {
                position.generation.0.len() == 16
                    && match digests {
                        Some(v) => *heads > ITEMS as u64 && v.len() == ITEMS,
                        None => *heads <= ITEMS as u64,
                    }
            }
            Diff { mask } => mask.0.len() == 32,
            Heads { target, ids, .. } => {
                target.0.len() == 33
                    && match target.0[0] {
                        0 | 1 => target.0[1..].iter().all(|&x| x == 0),
                        2 => true,
                        _ => false,
                    }
                    && page(ids.len())
            }
            Probe { ids, .. } => page(ids.len()),
            Have { mask } | Want { mask } | Deferred { mask, .. } => {
                (1..=32).contains(&mask.0.len())
            }
            Hint {
                summary: Summary::Bloom(b),
            } => {
                let bits = b.count.checked_mul(10).ok_or(Abort::Protocol)?;
                b.salt.0.len() == 16
                    && b.bitmap.0.len() <= PART
                    && bits.div_ceil(8) == b.bitmap.0.len() as u64
                    && (bits.is_multiple_of(8)
                        || b.bitmap.0.last().is_some_and(|v| v >> (bits % 8) == 0))
                    && match &b.exceptions {
                        Exceptions::List(ids) => {
                            ids.len() <= ITEMS
                                && ids.len() as u64 <= b.count
                                && ids.windows(2).all(|w| w[0] < w[1])
                        }
                        Exceptions::Overflow => b.count > ITEMS as u64,
                    }
            }
            Plan {
                position,
                skipped_versions,
                ..
            } => position.generation.0.len() == 16 && versions_ok(skipped_versions),
            Page { slots, .. } => {
                if slots.iter().any(|s| s.length as usize > WINDOW) {
                    return Err(Abort::Limit);
                }
                page(slots.len())
                    && slots.iter().all(|s| s.length >= 70)
                    && slots.iter().map(|s| s.length as usize).sum::<usize>() <= WINDOW
            }
            Part { bytes, .. } => (1..=PART).contains(&bytes.0.len()),
            Done {
                position, states, ..
            } => position.generation.0.len() == 16 && states.0.len() == 1 && states.0[0] < 16,
            Incomplete { position } => position.generation.0.len() == 16,
            _ => true,
        };
        valid.then_some(()).ok_or(Abort::Protocol)
    }
}

/// Streaming §2 directory digest for one ordered group.
pub struct Group(sha2::Sha256);
impl Group {
    /// Begin with the domain and one group byte.
    pub fn new(index: u8) -> Self {
        use sha2::Digest;
        Self(
            sha2::Sha256::new()
                .chain_update(b"deve.sync.heads\0")
                .chain_update([index]),
        )
    }
    /// Feed a target header once, before its first head.
    pub fn target(&mut self, target: &[u8], total: u64) {
        use sha2::Digest;
        self.0.update(target);
        self.0.update(total.to_be_bytes());
    }
    /// Feed consecutive heads.
    pub fn heads(&mut self, ids: &[OpId]) {
        use sha2::Digest;
        for id in ids {
            self.0.update(id.0);
        }
    }
    /// Compare this digest to the advertised value even for an empty group.
    pub fn finish(self) -> Digest {
        use sha2::Digest;
        self.0.finalize().into()
    }
}
fn ids(raw: Raw<'_>, options: Options) -> Result<Vec<OpId>> {
    decode::list(raw, options, 1, ITEMS)
}

object!(Position { generation: Bytes => blob::<16,16>, number:u64, prefix:Digest, });
object!(Slot { id:OpId, length:u32, received:Option<u64>, });
object!(Bloom {
    salt: Bytes => blob::<16,16>,
    count:u64,
    bitmap:Bytes => blob::<0,PART>,
    exceptions: Exceptions,
});
variants!(Exceptions {
    List(Vec<OpId>; |r,o| decode::list(r,o,0,ITEMS)) => "list",
    Overflow => "overflow",
});
variants!(Summary { Exact => "exact", Bloom(Bloom) => "bloom", });

/// One data push or an unnumbered control. The method selects the data
/// schema. Only replies carry a reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Push {
    /// Numbered in one direction on one lane.
    Data {
        /// Authority binding.
        binding: Digest,
        /// Source of this lane.
        lane: EndPoint,
        /// Sender number from one.
        m: u64,
        /// Number of the push being answered.
        reply: Option<u64>,
        /// Method and payload.
        body: Body,
    },
    /// Cumulative receipt.
    Credit {
        /// Authority binding.
        binding: Digest,
        /// Source of this lane.
        lane: EndPoint,
        /// Highest staged number.
        through: u64,
    },
    /// Voluntary close.
    Stop(Digest),
    /// Failure.
    Abort(Digest, Abort),
}

macro_rules! messages {
    ($($name:ident { $($field:ident : $ty:ty $(=> $(@$mode:ident)? $read:expr)?,)* })*)=>{
        /// Data methods, in wire order within each method.
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub enum Body {
            $(#[doc=stringify!($name)]
            $name { $(#[doc=stringify!($field)] $field:$ty,)* },)*
        }
        impl Body {
            fn method(&self)->&'static str{
                match self {$(Self::$name{..}=>stringify!($name),)*}
            }
            fn fields(&self,o:&mut encode::Fields<'_>)->io::Result<()>{
                match self {$(Self::$name{$($field,)*}=>{$(o.put(stringify!($field),$field)?;)*}),*}
                Ok(())
            }
            pub(crate) fn read(method:&str,mut fields:Object<'_>,options:Options)->Result<Self>{
                let v = match method {
                    $(stringify!($name)=>Self::$name{
                        $($field:object!(@read fields options $field $($(@$mode)? $read)?),)*
                    },)*
                    _=>return Err(ParamRule::Variant.into())
                };
                fields.finish()?;
                Ok(v)
            }
        }
    }
}

messages! {
    Hello { repo:RepoId, versions:Bytes => blob::<8192,8192>, message:u32, part:u32, window:u32, items:u32, }
    Cut { position:Position, heads:u64, digests:Option<Vec<Digest>> => @optional |r,o| decode::list(r,o,ITEMS,ITEMS), }
    Diff { mask:Bytes => blob::<32,32>, }
    Dir { targets:u64, heads:u64, }
    Heads { target:Bytes => blob::<33,33>, total:u64, offset:u64, ids:Vec<OpId> => ids, }
    Probe { round:u64, total:u64, offset:u64, ids:Vec<OpId> => ids, }
    Have { mask:Bytes => blob::<1,32>, }
    Boundary { rounds:u64, probes:u64, }
    Hint { summary:Summary, }
    Plan { position:Position, pages:u64, slots:u64, bytes:u64, skipped_versions:Bytes => blob::<8192,8192>, }
    Queued { index:u64, }
    Ready { index:u64, }
    Page { index:u64, mode:Mode, slots:Vec<Slot> => |r,o| decode::list(r,o,1,ITEMS), }
    Want { mask:Bytes => blob::<1,32>, }
    Part { page:u64, index:u64, bytes:Bytes => blob::<1,PART>, }
    Recorded { page:u64, }
    Deferred { page:u64, mask:Bytes => blob::<1,32>, }
    End { pages:u64, slots:u64, }
    Done { position:Position, states:Bytes => blob::<1,1>, head_gap:Option<bool>, }
    Incomplete { position:Position, }
}

struct Params<'a>(&'a Push);
impl Encode for Params<'_> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        encode::object(out, |o| match self.0 {
            Push::Data {
                binding,
                lane,
                m,
                reply,
                body,
            } => {
                o.put("binding", binding)?;
                o.put("lane", lane)?;
                o.put("m", m)?;
                o.put("reply", reply)?;
                body.fields(o)
            }
            Push::Credit {
                binding,
                lane,
                through,
            } => {
                o.put("binding", binding)?;
                o.put("lane", lane)?;
                o.put("through", through)
            }
            Push::Abort(binding, code) => {
                o.put("binding", binding)?;
                o.put("code", code)
            }
            Push::Stop(binding) => o.put("binding", binding),
        })
    }
}
impl Encode for Push {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        let method = match self {
            Self::Data { body, .. } => body.method(),
            Self::Credit { .. } => "Credit",
            Self::Stop(_) => "Stop",
            Self::Abort(..) => "Abort",
        };
        encode::object(out, |o| {
            o.put("jsonrpc", "2.0")?;
            o.put("method", method)?;
            o.put("params", &Params(self))
        })
    }
}
