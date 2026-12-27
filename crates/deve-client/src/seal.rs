//! Both kinds of file end with a checksum over everything before it.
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
