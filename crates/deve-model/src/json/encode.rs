//! Compact JSON, shared by measurement and emission.
use crate::wire::{Bytes, Bytes32, Call, Error, PartData, Push, Reply, Signature};
use crate::{ActorId, BranchId, Frontier, IntentId, NodeId, OpId, RepoId, SignerKey};
use data_encoding::{BASE64, HEXLOWER};
use std::{
    borrow::Cow,
    collections::BTreeSet,
    io::{self, Write},
};

/// Compact wire form. Use an in-memory writer or measure without buffering.
pub trait Encode {
    /// Write the compact representation to a byte sink.
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()>;
    /// Length in UTF-8 bytes.
    fn encoded_len(&self) -> usize {
        let mut counter = Counter(0);
        self.write_json(&mut counter).expect("infallible count");
        counter.0
    }
    /// Collect the compact message.
    fn to_json(&self) -> String {
        let mut out = Vec::new();
        self.write_json(&mut out).expect("infallible buffer");
        String::from_utf8(out).expect("JSON is UTF-8")
    }
    #[doc(hidden)]
    fn absent(&self) -> bool {
        false
    }
}
struct Counter(usize);
impl Write for Counter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0 += b.len();
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) struct Fields<'a> {
    out: &'a mut dyn Write,
    first: bool,
}

pub(crate) fn object(
    out: &mut dyn Write,
    fields: impl FnOnce(&mut Fields) -> io::Result<()>,
) -> io::Result<()> {
    out.write_all(b"{")?;
    fields(&mut Fields { out, first: true })?;
    out.write_all(b"}")
}
impl Fields<'_> {
    pub(crate) fn put<T: Encode + ?Sized>(&mut self, key: &str, value: &T) -> io::Result<()> {
        if value.absent() {
            return Ok(());
        }
        self.required(key, value)
    }
    fn required<T: Encode + ?Sized>(&mut self, key: &str, value: &T) -> io::Result<()> {
        if !self.first {
            self.out.write_all(b",")?;
        }
        self.first = false;
        key.write_json(self.out)?;
        self.out.write_all(b":")?;
        value.write_json(self.out)
    }
}
pub(crate) fn array<T: Encode>(
    out: &mut dyn Write,
    items: impl IntoIterator<Item = T>,
) -> io::Result<()> {
    out.write_all(b"[")?;
    for (i, item) in items.into_iter().enumerate() {
        if i != 0 {
            out.write_all(b",")?;
        }
        item.write_json(out)?;
    }
    out.write_all(b"]")
}

impl<T: Encode + ?Sized> Encode for &T {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        (**self).write_json(out)
    }
}
impl<T: Encode> Encode for Box<T> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        (**self).write_json(out)
    }
}
impl<T: Encode> Encode for Option<T> {
    fn absent(&self) -> bool {
        self.is_none()
    }
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        match self {
            Some(x) => x.write_json(out),
            None => out.write_all(b"null"),
        }
    }
}
impl<T: Encode> Encode for Vec<T> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        array(out, self)
    }
}
impl<T: Encode> Encode for BTreeSet<T> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        array(out, self)
    }
}
impl Encode for Frontier {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        array(out, self.iter())
    }
}
macro_rules! scalar {
    ($($ty:ty),*) => { $(
        impl Encode for $ty {
            fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
                serde_json::to_writer(out, self).map_err(Into::into)
            }
        }
    )* }
}
scalar!(bool, u8, u16, u32, i32, str, Cow<'_, str>);
impl Encode for u64 {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        write!(out, "\"{self}\"")
    }
}
impl<const N: usize> Encode for [u8; N] {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        out.write_all(b"\"")?;
        for chunk in self.chunks(32) {
            let mut buf = [0; 64];
            let encoded = &mut buf[..chunk.len() * 2];
            HEXLOWER.encode_mut(chunk, encoded);
            out.write_all(encoded)?;
        }
        out.write_all(b"\"")
    }
}
macro_rules! ids {
    ($($id:ident),*) => { $(
        impl Encode for $id {
            fn write_json(&self, out: &mut dyn Write) -> io::Result<()> { self.0.write_json(out) }
        }
    )* }
}
ids!(OpId, ActorId, BranchId, IntentId, NodeId, SignerKey, RepoId);

pub(crate) struct Base64<'a>(pub(crate) &'a [u8]);
impl Encode for Base64<'_> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        out.write_all(b"\"")?;
        let mut buf = [0; 4096];
        for chunk in self.0.chunks(3072) {
            let encoded = &mut buf[..BASE64.encode_len(chunk.len())];
            BASE64.encode_mut(chunk, encoded);
            out.write_all(encoded)?;
        }
        out.write_all(b"\"")
    }
}
macro_rules! blobs {
    ($($ty:ty),*) => { $(
        impl Encode for $ty {
            fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {Base64(&self.0).write_json(out) }
        }
    )* }
}
blobs!(Bytes, Bytes32, Signature);

// Write the valid spans of a WTF-8 string without intermediate strings.
struct Fragment;
impl serde_json::ser::Formatter for Fragment {
    fn begin_string<W: ?Sized + Write>(&mut self, _: &mut W) -> io::Result<()> {
        Ok(())
    }
    fn end_string<W: ?Sized + Write>(&mut self, _: &mut W) -> io::Result<()> {
        Ok(())
    }
}

impl Encode for PartData<'_> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        // Invalid uploads may contain lone surrogates. Preserve them on replay.
        let mut bytes = self.0.as_ref();
        if let Ok(s) = std::str::from_utf8(bytes) {
            return s.write_json(out);
        }
        out.write_all(b"\"")?;
        while !bytes.is_empty() {
            let n = std::str::from_utf8(bytes).map_or_else(|e| e.valid_up_to(), str::len);
            let s = std::str::from_utf8(&bytes[..n]).unwrap();
            serde::Serialize::serialize(
                s,
                &mut serde_json::Serializer::with_formatter(&mut *out, Fragment),
            )?;
            bytes = &bytes[n..];
            if bytes.is_empty() {
                break;
            }
            let [0xed, b @ 0xa0..=0xbf, c @ 0x80..=0xbf, rest @ ..] = bytes else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            let unit = 0xd000 | (u16::from(*b & 63) << 6) | u16::from(*c & 63);
            write!(out, "\\u{unit:04x}")?;
            bytes = rest;
        }
        out.write_all(b"\"")
    }
}

/// A borrowed JSON-RPC envelope. IDs have already passed step 5.
pub enum Outgoing<'a> {
    /// Request and its call ID.
    Call(&'a str, &'a Call<'a>),
    /// Successful result and its call ID.
    Result(&'a str, &'a Reply<'a>),
    /// A JSON-RPC refusal. No ID if the envelope could not be read.
    Error(Option<&'a str>, &'a Error<'a>),
    /// Server notification.
    Push(&'a Push<'a>),
}
impl Encode for Outgoing<'_> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        object(out, |o| {
            o.put("jsonrpc", "2.0")?;
            match *self {
                Self::Call(id, call) => {
                    o.put("id", id)?;
                    o.put("method", call.method().name())?;
                    o.put("params", call)
                }
                Self::Result(id, reply) => {
                    o.put("id", id)?;
                    o.put("result", reply)
                }
                Self::Error(id, error) => {
                    // This is the one nullable member on the wire.
                    o.required("id", &id)?;
                    o.put("error", error)
                }
                Self::Push(push) => {
                    o.put("method", push.name())?;
                    o.put("params", push)
                }
            }
        })
    }
}
