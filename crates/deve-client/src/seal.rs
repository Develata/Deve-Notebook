//! Client files end with a checksum over everything before it.
//! In particular a rejection detail can be written one page at a time.

use sha2::{Digest, Sha256};
use std::io::{self, Write};

pub(crate) struct Sealed<W> {
    sink: W,
    hash: Sha256,
}

impl<W: Write> Sealed<W> {
    pub fn new(sink: W) -> Self {
        Self {
            sink,
            hash: Sha256::new(),
        }
    }

    pub fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.sink.write_all(bytes)?;
        self.hash.update(bytes);
        Ok(())
    }

    pub fn len(&mut self, n: usize) -> io::Result<()> {
        self.put(&(n as u64).to_be_bytes())
    }

    pub fn blob(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.len(bytes.len())?;
        self.put(bytes)
    }

    pub fn finish(mut self) -> io::Result<[u8; 32]> {
        let checksum: [u8; 32] = self.hash.finalize().into();
        self.sink.write_all(&checksum)?;
        self.sink.flush()?;
        Ok(checksum)
    }
}

pub(crate) fn checked(bytes: &[u8]) -> Option<&[u8]> {
    let (body, sum) = bytes.split_at(bytes.len().checked_sub(32)?);
    (Sha256::digest(body)[..] == *sum).then_some(body)
}

/// Lengths are untrusted even when a checksum agrees. Bound the count
/// by the remaining input before reserving space for its elements.
pub(crate) struct Input<'a>(pub &'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    pub fn fixed<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    pub fn count(&mut self, minimum: usize) -> Option<usize> {
        let n = usize::try_from(u64::from_be_bytes(self.fixed()?)).ok()?;
        (n <= self.0.len() / minimum).then_some(n)
    }

    pub fn blob(&mut self) -> Option<&'a [u8]> {
        let n = self.count(1)?;
        self.take(n)
    }

    pub fn string(&mut self) -> Option<String> {
        Some(str::from_utf8(self.blob()?).ok()?.to_owned())
    }
}
