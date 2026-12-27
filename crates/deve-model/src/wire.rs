//! Typed deve.v1 messages (docs/work/2-p6-wire.md).
//! Each field table fixes the Rust type, decoding order and compact output order.

use crate::json::{Decode, Encode, Failure, Object, Options, Raw, Result, choice, decode, encode};
use crate::{
    ActorId, ActorKind, BranchId, DocId, Frontier, IntentId, NodeId, NodeKind, OpId, RepoId,
    RevocationReason, SignerKey, code::Code,
};
use std::{
    borrow::Cow,
    io::{self, Write},
};

/// Maximum frame and message size in bytes.
pub const MESSAGE_BYTES: usize = 2 * 1024 * 1024;
/// Request identifier within a key namespace.
pub type RequestId = [u8; 16];
/// SHA-256 digest or fingerprint.
pub type Digest = [u8; 32];
/// Handle for a held set of heads.
pub type FrontierRef = [u8; 16];
/// Handle for a waiting judgment.
pub type Judgment = [u8; 16];
/// Text borrowed unless escaped.
pub type Text<'a> = Cow<'a, str>;
/// Arbitrary decoded bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bytes(pub Vec<u8>);
/// Opaque decoded cursor or page token.
pub type Token = Bytes;
/// Fixed-size challenge, encoded as base64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bytes32(pub [u8; 32]);
/// Session proof, encoded as base64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature(pub [u8; 64]);
/// Unescaped JSON string in WTF-8. Only the assembler checks its base64.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartData<'a>(pub(crate) Cow<'a, [u8]>);
impl<'a> PartData<'a> {
    /// Use already base64-encoded text.
    pub fn new(text: &'a str) -> Self {
        Self(Cow::Borrowed(text.as_bytes()))
    }
    /// The bytes to validate and decode at the part's place.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

// A custom reader replaces the ordinary value reader for bounded fields.
macro_rules! object {
    ($name:ident $(<$lt:lifetime>)? { $($field:ident : $ty:ty $( => $(@$mode:ident)? $read:expr)?,)* }) => {
        #[doc = concat!("Wire fields of `", stringify!($name), "` in transmission order.")]
        #[derive(Clone, Debug, Eq, PartialEq)]
        pub struct $name $(<$lt>)? {
            $(#[doc = concat!("Wire member `", stringify!($field),"`.")] pub $field:$ty,)*
        }
        impl<'a> Decode<'a> for $name $(<$lt>)? {
            fn decode(raw: Raw<'a>, options: Options) -> Result<Self> {
                #[allow(unused_mut)]
                let mut fields = Object::new(raw)?;
                let _ = options;
                let result = Self { $($field:object!(@read fields options $field $($(@$mode)? $read)?),)* };
                fields.finish()?;
                Ok(result)
            }
        }
        impl $(<$lt>)? Encode for $name $(<$lt>)? {
            fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
                encode::object(out,|o|{
                    let _ = &o;
                    $(o.put(stringify!($field), &self.$field)?;)*
                    Ok(())
                })
            }
        }
    };
    (@read $f:ident $opt:ident $field:ident @optional $read:expr) => {
        $f.optional(stringify!($field))?.map(|raw|($read)(raw, $opt).map_err(|e|e.field(stringify!($field)))).transpose()?
    };
    (@read $f:ident $opt:ident $field:ident) => { $f.field(stringify!($field), $opt)? };
    (@read $f:ident $opt:ident $field:ident $read:expr) => {
        $f.with(stringify!($field),|raw|($read)(raw, $opt))?
    };
}

macro_rules! choice_codec {
    ($name:ident $(<$lt:lifetime>)? { $($variant:ident $(($ty:ty $(; $reader:expr)?))? => $key:literal,)* }) => {
        impl<'a> Decode<'a> for $name $(<$lt>)? {
            fn decode(raw: Raw<'a>, options: Options) -> Result<Self> {
                let (key, value) = choice(raw)?;
                let _ = options;
                match (key.as_ref(), value) {
                    $(($key, choice_codec!(@slot value $($ty)?)) => Ok(Self::$variant $((
                        choice_codec!(@read value options $ty $(, $reader)?).map_err(|e|e.field($key))?
                    ))?),)*
                    _ => Err(ParamRule::Variant.into())
                }
            }
        }
        impl $(<$lt>)? Encode for $name $(<$lt>)? {
            fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
                match self {
                    $(Self::$variant $((choice_codec!(@bind v $ty)))? => choice_codec!(@write out $key v $($ty)?),)*
                }
            }
        }
    };
    (@read $v:ident $o:ident $ty:ty) => { <$ty>::decode($v, $o) };
    (@read $v:ident $o:ident $ty:ty, $read:expr) => {($read)($v, $o) };
    (@slot $v:ident) => {None };
    (@slot $v:ident $ty:ty) => {Some($v) };
    (@bind $v:ident $ty:ty) => { $v };
    (@write $out:ident $key:literal $v:ident) => { $key.write_json($out) };
    (@write $out:ident $key:literal $v:ident $ty:ty) => { encode::object($out,|o|o.put($key, $v)) };
}
macro_rules! variants {
    ($name:ident $(<$lt:lifetime>)? { $($variant:ident $(($ty:ty $(; $reader:expr)?))? => $key:literal,)* }) => {
        #[doc = concat!("Wire choices for `", stringify!($name), "`.")]
        #[derive(Clone, Debug, Eq, PartialEq)]
        pub enum $name $(<$lt>)? {
            $(#[doc = $key] $variant $(($ty))?,)*
        }
        choice_codec!($name $(<$lt>)? { $($variant $(($ty $(; $reader)?))? => $key,)* });
    }
}

pub(crate) mod command;
mod error;
mod folder;
mod method;
mod read;
mod request;
mod session;
mod stream;
pub mod sync;
mod text;
mod write;
pub use command::CommandCall;
pub use error::*;
pub use folder::*;
pub use method::*;
pub use read::*;
pub use request::*;
pub use session::*;
pub use stream::*;
pub use text::TextList;
pub use write::*;

object!(Empty {});
