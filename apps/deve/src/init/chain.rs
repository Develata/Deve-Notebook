//! `init.request` and the recovery records behind it (P7, "A rejected first genesis"). Each
//! is a whole first request, and only the last one is ever sent.

use super::{
    InitError, RECORD_READ_LIMIT, existing,
    record::{First, Link, Record},
};
use deve_ledger::Descriptor;
use deve_local::key_file::Directory;
use deve_model::RepoId;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    ffi::{CStr, CString},
};

const FIRST: &CStr = c"init.request";
const STEM: &str = "init.recovery.";

/// Whether this is the name of a record, sound or not.
pub(super) fn is_record(name: &CStr) -> bool {
    name == FIRST || name.to_bytes().starts_with(STEM.as_bytes())
}

/// The name of the record behind the link, or of the first one.
fn name(link: Option<Link>) -> CString {
    match link {
        None => FIRST.to_owned(),
        Some(Link { n, .. }) => CString::new(format!("{STEM}{n}")).expect("it has no NUL"),
    }
}

/// The number in a name: from 1, in decimal, and in no other spelling.
fn number(digits: &[u8]) -> Option<u32> {
    let n: u32 = std::str::from_utf8(digits).ok()?.parse().ok()?;
    (n > 0 && n.to_string().as_bytes() == digits).then_some(n)
}

/// Every record of a configuration, the active one last.
pub(super) struct Chain {
    before: Vec<Record>,
    active: Record,
    /// The whole file of the active one.
    bytes: Vec<u8>,
}

impl Chain {
    /// One that begins with this record, whose file these bytes are.
    pub(super) fn begin(active: Record, bytes: Vec<u8>) -> Self {
        Self {
            before: Vec::new(),
            active,
            bytes,
        }
    }

    /// Read the records, if there are any. Each is sound as a file, and bound to the one
    /// before it. What it asks for is checked by [`verified`](Self::verified).
    pub(super) fn read(dir: &Directory) -> Result<Option<Self>, InitError> {
        let mut numbers = BTreeSet::new();
        for name in dir.names()? {
            if let Some(digits) = name.to_bytes().strip_prefix(STEM.as_bytes()) {
                numbers.insert(number(digits).ok_or(InitError::InitRecordCorrupt)?);
            }
        }
        let Some(bytes) = existing(dir, FIRST, RECORD_READ_LIMIT)? else {
            return match numbers.is_empty() {
                true => Ok(None),
                false => Err(InitError::InitRecordCorrupt),
            };
        };
        let first = Record::decode(&bytes)?;
        if first.link.is_some() {
            return Err(InitError::InitRecordCorrupt);
        }
        let mut chain = Self::begin(first, bytes);
        for n in numbers {
            let link = chain.next()?;
            // A number past the gap, or a record that is gone since.
            if n != link.n {
                return Err(InitError::InitRecordCorrupt);
            }
            let bytes = existing(dir, &name(Some(link)), RECORD_READ_LIMIT)?;
            let bytes = bytes.ok_or(InitError::InitRecordCorrupt)?;
            let record = Record::decode(&bytes)?;
            let old = &chain.active;
            if record.link != Some(link)
                || record.entry.key().creating_key != old.entry.key().creating_key
                || record.instance != old.instance
            {
                return Err(InitError::InitRecordCorrupt);
            }
            let old = std::mem::replace(&mut chain.active, record);
            chain.before.push(old);
            chain.bytes = bytes;
        }
        Ok(Some(chain))
    }

    /// The record whose request counts.
    pub(super) fn active(&self) -> &Record {
        &self.active
    }

    /// Its file.
    pub(super) fn file(&self) -> (CString, &[u8]) {
        (name(self.active.link), &self.bytes)
    }

    /// The full check of every record, and what the active one names.
    pub(super) fn verified(&self, pin: RepoId, descriptor: Descriptor) -> Result<First, InitError> {
        for record in &self.before {
            record.verified(pin, descriptor)?;
        }
        self.active.verified(pin, descriptor)
    }

    /// The place of the record that would replace the active one.
    pub(super) fn next(&self) -> Result<Link, InitError> {
        let n = self.active.link.map_or(0, |link| link.n);
        Ok(Link {
            n: n.checked_add(1).ok_or(InitError::InitRecordCorrupt)?,
            prev: Sha256::digest(&self.bytes).into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_has_one_spelling() {
        assert_eq!(number(b"1"), Some(1));
        assert_eq!(number(b"4294967295"), Some(u32::MAX));
        for other in [
            &b""[..],
            b"0",
            b"01",
            b"+1",
            b"-1",
            b" 1",
            b"1 ",
            b"1a",
            b"4294967296",
            b"\xff",
        ] {
            assert_eq!(number(other), None, "{other:?}");
        }
    }
}
