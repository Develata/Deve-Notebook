//! The key/value grammar in 3-publish. Field order is stated once per
//! record. Counted fields check the remaining bytes before allocation.

use super::*;
use crate::store::{
    Result, StoreError,
    bytes::{self, Reader},
};
use crate::wire::Writer;
use deve_model::{BranchId, IntentId, OpId};

// The generic primitives also decode op tables. Reclassify *only*
// their format errors, before they reach the ledger's stop policy.
fn field<T>(result: Result<T>) -> Result<T> {
    result.map_err(|e| match e {
        StoreError::StoreCorrupt(message) => StoreError::FolderCorrupt(message),
        other => other,
    })
}

fn valid(ok: bool) -> Result<()> {
    ok.then_some(())
        .ok_or(StoreError::FolderCorrupt("folder field"))
}

trait Field: Sized {
    fn put(&self, w: &mut Writer);
    fn get(r: &mut Reader<'_>) -> Result<Self>;
}

impl<const N: usize> Field for [u8; N] {
    fn put(&self, w: &mut Writer) {
        w.bytes(self)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        r.array()
    }
}

impl<T: Field> Field for Option<T> {
    fn put(&self, w: &mut Writer) {
        self.is_some().put(w);
        if let Some(value) = self {
            value.put(w)
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        r.option(T::get)
    }
}

impl<T: Field> Field for Box<T> {
    fn put(&self, w: &mut Writer) {
        self.as_ref().put(w)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        T::get(r).map(Box::new)
    }
}

impl<A: Field, B: Field> Field for (A, B) {
    fn put(&self, w: &mut Writer) {
        self.0.put(w);
        self.1.put(w)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok((A::get(r)?, B::get(r)?))
    }
}

impl Field for bool {
    fn put(&self, w: &mut Writer) {
        w.u8(u8::from(*self))
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        r.flag()
    }
}

impl Field for u64 {
    fn put(&self, w: &mut Writer) {
        w.u64(*self)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        r.u64()
    }
}

impl Field for Vec<u8> {
    fn put(&self, w: &mut Writer) {
        w.count(self.len());
        w.bytes(self)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let n = r.u32()? as usize;
        Ok(r.take(n)?.to_vec())
    }
}

impl Field for String {
    fn put(&self, w: &mut Writer) {
        w.str(self)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok(r.str()?.into())
    }
}

impl Field for Time {
    fn put(&self, w: &mut Writer) {
        w.bytes(&self.seconds.to_be_bytes());
        w.u32(self.nanos)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let seconds = i64::from_be_bytes(r.array()?);
        let nanos = r.u32()?;
        valid(nanos < 1_000_000_000)?;
        Ok(Self { seconds, nanos })
    }
}

impl Field for Frontier {
    fn put(&self, w: &mut Writer) {
        w.u64(self.len() as u64);
        for head in self.iter() {
            w.bytes(&head.0)
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let count = r.u64()?;
        let n = r.count(count, 32)?;
        let ids = r.take(32 * n)?.as_chunks::<32>().0;
        valid(ids.windows(2).all(|p| p[0] < p[1]))?;
        Ok(ids.iter().copied().map(OpId).collect())
    }
}

impl Field for History {
    fn put(&self, w: &mut Writer) {
        self.witness.put(w);
        w.u16(self.visits.len() as u16);
        for visit in &self.visits {
            visit.put(w)
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let witness = Option::get(r)?;
        let n = r.u16()?;
        valid((1..=256).contains(&n) && (n == 256 || witness.is_none()))?;
        let visits = (0..n).map(|_| Visit::get(r)).collect::<Result<_>>()?;
        Ok(Self { witness, visits })
    }
}

impl Field for std::ops::Range<u64> {
    fn put(&self, w: &mut Writer) {
        w.u64(self.start);
        w.u64(self.end)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let range = r.u64()?..r.u64()?;
        valid(range.start <= range.end)?;
        Ok(range)
    }
}

macro_rules! fixed {
    ($($ty:ty),*) => {$(
        impl Field for $ty {
            fn put(&self, w: &mut Writer) { w.bytes(&self.0) }
            fn get(r: &mut Reader<'_>) -> Result<Self> { Ok(Self(r.array()?)) }
        }
    )*};
}
fixed!(ActorId, NodeId, BranchId, IntentId);

macro_rules! codes {
    ($ty:ident: $($variant:ident),+ $(,)?) => {
        impl Field for $ty {
            fn put(&self, w: &mut Writer) { w.u8(*self as u8) }
            fn get(r: &mut Reader<'_>) -> Result<Self> {
                match r.u8()? {
                    $(tag if tag == Self::$variant as u8 => Ok(Self::$variant),)+
                    _ => Err(StoreError::StoreCorrupt(stringify!($ty)))
                }
            }
        }
    }
}
codes!(Answer: None, Files, Notebook);
codes!(Strategy: Exchange, TwoRenames, ReplaceFile);
codes!(PauseCode: NotUtf8, FileTooLarge, KeptFull, TooManyChanges, BaseNotRepresentable, CapacityExceeded);
codes!(Reason: NoSingleBase, Conflict, AmbiguousSlide, StandsTwice, OldVersionUnknown, CutShort, TooMuchWork, Restored);
codes!(Kind: Kept, TakenBack, SavedOver, Overlap, OtherFile);

impl Field for Option<Halt> {
    fn put(&self, w: &mut Writer) {
        w.u8(self.map_or(0, |h| h as u8))
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok(match r.u8()? {
            0 => None,
            1 => Some(Halt::Folder),
            2 => Some(Halt::ManyMissing),
            3 => Some(Halt::ManyNames),
            4 => Some(Halt::Restored),
            5 => Some(Halt::Occupied),
            _ => return Err(StoreError::StoreCorrupt("folder halt")),
        })
    }
}

macro_rules! fields {
    ($ty:ident { $($field:ident),+ $(,)? }) => {
        impl Field for $ty {
            fn put(&self, w: &mut Writer) { $(self.$field.put(w);)+ }
            fn get(r: &mut Reader<'_>) -> Result<Self> {
                Ok(Self { $($field: Field::get(r)?,)+ })
            }
        }
    }
}
fields!(IntentKey { author, intent });
fields!(Place { parent, name });
fields!(FileId { inode, birth });
fields!(Attributes {
    size,
    modified,
    changed
});
fields!(Fingerprint { hash, len });
fields!(Version { heads, text });
fields!(Visit { version, save });
fields!(Pause {
    code,
    old,
    copied,
    since
});
fields!(Destination { at, chosen_for });
fields!(Document {
    history,
    observed,
    read,
    pause,
    published
});
fields!(Folder {
    attached,
    path,
    root,
    strategy,
    can_ask,
    identity,
    author,
    halt,
    answer,
    run,
    next
});
fields!(Record {
    at,
    chosen_for,
    file,
    gone,
    missing,
    present,
    trashed,
    answer,
    doc
});
fields!(Old {
    doc,
    history,
    expected,
    also,
    since
});
fields!(Candidate {
    doc,
    base,
    version,
    reason,
    time
});
fields!(Mark {
    kind,
    intent,
    heads,
    range
});

impl Field for Publish {
    fn put(&self, w: &mut Writer) {
        match self {
            Self::Write {
                to,
                stage,
                old,
                file,
                version,
            } => {
                w.u8(1);
                to.put(w);
                stage.put(w);
                old.put(w);
                file.put(w);
                version.put(w);
            }
            Self::Rename { to, via } => {
                w.u8(2);
                to.put(w);
                via.put(w);
            }
            Self::Remove(name) => {
                w.u8(3);
                name.put(w);
            }
            Self::RemoveDir => w.u8(4),
        }
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok(match r.u8()? {
            1 => Self::Write {
                to: Destination::get(r)?,
                stage: r.array()?,
                old: Option::get(r)?,
                file: FileId::get(r)?,
                version: Version::get(r)?,
            },
            2 => Self::Rename {
                to: Destination::get(r)?,
                via: Option::get(r)?,
            },
            3 => Self::Remove(r.array()?),
            4 => Self::RemoveDir,
            _ => return Err(StoreError::StoreCorrupt("publish tag")),
        })
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Length(pub u32);
impl Length {
    /// Only called on an encoded or validated Kept value.
    pub(super) fn of_payload(value: &[u8]) -> Self {
        Self((value.len() - 5) as u32)
    }
}
impl Field for Length {
    fn put(&self, w: &mut Writer) {
        w.u32(self.0)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        Ok(Self(r.u32()?))
    }
}

impl Field for Kept {
    fn put(&self, w: &mut Writer) {
        self.0.put(w)
    }
    fn get(r: &mut Reader<'_>) -> Result<Self> {
        let n = r.u32()? as usize;
        valid(n <= MAX_COPY)?;
        Ok(Self(r.take(n)?.to_vec()))
    }
}

// Kept contents are bounded separately, before a big copy. The caller can
// check the combined quota without loading older versions of the bytes.
pub(super) const MAX_COPY: usize = 16 * 1024 * 1024;

fn local(place: &Place) -> bool {
    !place.name.is_empty() && !place.name.starts_with('.') && !place.name.contains(['/', '\0'])
}

fn history(h: &History) -> bool {
    (1..=256).contains(&h.visits.len()) && (h.visits.len() == 256 || h.witness.is_none())
}

/// Sealed inside the store. Consumers can only select one of the eight
/// typed keys and values, never supply a table name or a decoder.
pub trait Stored: Sized {
    type Key: Copy;
    const TABLE: &'static str;
    fn key(key: Self::Key) -> Vec<u8>;
    fn parse(key: &[u8]) -> Result<Self::Key>;
    fn encode(&self, key: Self::Key) -> Result<Vec<u8>>;
    fn decode(key: Self::Key, bytes: &[u8]) -> Result<Self>;
}

fn time(t: Time) -> bool {
    t.nanos < 1_000_000_000
}

fn identity(file: FileId) -> bool {
    file.birth.is_none_or(time)
}

fn document(d: &Document) -> bool {
    history(&d.history) && d.read.is_none_or(|r| time(r.modified) && time(r.changed))
}

macro_rules! tables {
    ($($ty:ty, $key:ty, $name:literal, |$k:ident, $v:ident| $ok:expr;)+) => {
        $(
            impl Row for $ty {}
            impl Stored for $ty {
                type Key = $key;
                const TABLE: &'static str = $name;

                fn key(key: Self::Key) -> Vec<u8> {
                    let mut w = Writer::with_capacity(std::mem::size_of::<Self::Key>());
                    key.put(&mut w);
                    w.finish()
                }
                fn parse(key: &[u8]) -> Result<Self::Key> {
                    let mut r = Reader::new(key);
                    let key = field(Self::Key::get(&mut r))?;
                    field(r.finish())?;
                    Ok(key)
                }
                fn encode(&self, key: Self::Key) -> Result<Vec<u8>> {
                    let ($k, $v) = (key, self);
                    valid($ok)?;
                    let mut w = bytes::writer(128);
                    self.put(&mut w);
                    Ok(w.finish())
                }
                fn decode(key: Self::Key, bytes: &[u8]) -> Result<Self> {
                    if let Some(&version)=bytes.first() && version!=bytes::VERSION {
                        return Err(StoreError::FolderVersionUnsupported(version));
                    }
                    let mut r = field(Reader::versioned(bytes))?;
                    let row = field(Self::get(&mut r))?;
                    field(r.finish())?;
                    let ($k, $v) = (key, &row);
                    valid($ok)?;
                    Ok(row)
                }
            }
        )+
        pub(in crate::store) const TABLES: &[&str] = &[$($name),+];

        pub(super) fn validate(name: &str, key: &[u8], value: &[u8]) -> Result<()> {
            match name {
                $($name => { <$ty>::decode(<$ty>::parse(key)?, value)?; },)+
                _ => return Err(StoreError::StoreCorrupt("unknown folder table")),
            }
            Ok(())
        }
    };
}

tables! {
    Folder, Token, "folder", |_k, v| v.path.starts_with(b"/") && !v.path.contains(&0)
        && v.next != Some(v.run) && identity(v.root);
    Record, (Token, NodeId), "folder_files", |k, v| !k.1.is_reserved()
        && local(&v.at) && identity(v.file) && v.doc.as_deref().is_none_or(document);
    Publish, (Token, NodeId), "folder_publish", |k, v| !k.1.is_reserved() && match v {
        Publish::Write { to, stage, old, file, .. } => local(&to.at) && identity(*file)
            && old.as_ref() != Some(stage),
        Publish::Rename { to, .. } => local(&to.at),
        _ => true,
    };
    Old, (Token, Token), "folder_old", |_k, v| !v.doc.is_reserved() && history(&v.history);
    Candidate, BranchId, "folder_candidates", |k, v| k != BranchId::MAIN && !v.doc.is_reserved();
    Mark, (DocId, u64), "folder_marks", |k, v| !k.0.is_reserved() && v.range.start <= v.range.end;
    Length, (DocId, [u8; 32]), "folder_kept", |k,v| !k.0.is_reserved() && v.0 as usize <= MAX_COPY;
    Kept, (DocId, [u8; 32]), "folder_kept_bytes", |k, v| !k.0.is_reserved() && v.0.len() <= MAX_COPY
        && Fingerprint::of(&v.0).hash == k.1;
}

#[cfg(test)]
mod tests;
