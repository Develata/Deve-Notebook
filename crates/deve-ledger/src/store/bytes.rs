//! Versioned table values and their B5 primitives.

use super::{Result, StoreError};
use crate::wire::Writer;
use deve_model::{NodeId, Target};

pub(super) const VERSION: u8 = 1;

pub(super) fn value(payload: &[u8]) -> Vec<u8> {
    let mut w = writer(payload.len() + 1);
    w.bytes(payload);
    w.finish()
}

pub(super) fn writer(capacity: usize) -> Writer {
    let mut w = Writer::with_capacity(capacity);
    w.u8(VERSION);
    w
}

pub(super) fn payload(bytes: &[u8]) -> Result<&[u8]> {
    match bytes.split_first() {
        Some((&VERSION, rest)) => Ok(rest),
        _ => Err(StoreError::StoreCorrupt("record version")),
    }
}

pub(super) fn fixed<const N: usize>(bytes: &[u8]) -> Result<[u8; N]> {
    bytes
        .try_into()
        .map_err(|_| StoreError::StoreCorrupt("field width"))
}

pub(super) fn dag(target: Target) -> [u8; 33] {
    let mut key = [0; 33];
    match target {
        Target::Repository => {}
        Target::Tree => key[0] = 1,
        Target::Doc(doc) => {
            key[0] = 2;
            key[1..].copy_from_slice(&doc.0);
        }
    }
    key
}

pub(super) fn target(raw: [u8; 33]) -> Result<Target> {
    match raw {
        [0, rest @ ..] if rest == [0; 32] => Ok(Target::Repository),
        [1, rest @ ..] if rest == [0; 32] => Ok(Target::Tree),
        [2, doc @ ..] => Ok(Target::Doc(NodeId(doc))),
        _ => Err(StoreError::StoreCorrupt("DAG")),
    }
}

pub(super) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub(super) fn versioned(bytes: &'a [u8]) -> Result<Self> {
        Ok(Self::new(payload(bytes)?))
    }

    pub(super) fn take(&mut self, width: usize) -> Result<&'a [u8]> {
        let (head, tail) = self
            .0
            .split_at_checked(width)
            .ok_or(StoreError::StoreCorrupt("truncated field"))?;
        self.0 = tail;
        Ok(head)
    }

    pub(super) fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        fixed(self.take(N)?)
    }

    pub(super) fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }
    pub(super) fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }
    pub(super) fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }
    pub(super) fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    pub(super) fn flag(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(StoreError::StoreCorrupt("flag")),
        }
    }

    pub(super) fn option<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<Option<T>> {
        if self.flag()? {
            read(self).map(Some)
        } else {
            Ok(None)
        }
    }

    pub(super) fn str(&mut self) -> Result<&'a str> {
        let width = self.u32()? as usize;
        std::str::from_utf8(self.take(width)?).map_err(|_| StoreError::StoreCorrupt("UTF-8"))
    }

    pub(super) fn count(&self, n: u64, min_width: usize) -> Result<usize> {
        let n = usize::try_from(n).map_err(|_| StoreError::StoreCorrupt("sequence count"))?;
        if n > self.0.len() / min_width {
            return Err(StoreError::StoreCorrupt("sequence count"));
        }
        Ok(n)
    }

    pub(super) fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(StoreError::StoreCorrupt("trailing bytes"))
        }
    }
}

pub(super) fn put_time(w: &mut Writer, time: Option<u64>) {
    w.option(time.map(u64::to_be_bytes).as_ref());
}
