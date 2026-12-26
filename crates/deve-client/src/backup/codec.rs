//! Private, big endian. Lengths count bytes or elements. Never reserve
//! from an unchecked count, even in a file with an intact checksum.

use super::*;
use crate::seal::{Sealed, checked};
use deve_editor::Swap;
use deve_model::{BranchId, NodeId};
use std::io::{self, Write};

const VERSION: u16 = 1;

impl Backup {
    pub fn write_with(&self, sink: impl Write, takes: &BTreeSet<FileId>) -> io::Result<()> {
        let mut out = Sealed::new(sink);
        out.put(&VERSION.to_be_bytes())?;
        out.put(&self.repo.0)?;
        out.blob(&self.store.0)?;
        out.put(&self.address.branch.0)?;
        out.put(&self.address.doc.0)?;
        out.put(&self.key.0)?;
        out.len(takes.len())?;
        for id in takes {
            out.put(id)?;
        }
        out.len(self.entries.len())?;
        for entry in &self.entries {
            out.put(&[entry.text.perhaps as u8])?;
            match entry.request {
                None => out.put(&[0])?,
                Some((id, digest)) => {
                    out.put(&[1 + u8::from(digest.is_some())])?;
                    out.put(&id)?;
                    if let Some(digest) = digest {
                        out.put(&digest)?;
                    }
                }
            }
            out.len(entry.text.words.len())?;
            for word in &entry.text.words {
                out.blob(word.gone.as_bytes())?;
                out.blob(word.come.as_bytes())?;
            }
        }
        out.finish().map(|_| ())
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        let bad = || io::Error::from(io::ErrorKind::InvalidData);
        let mut input = Input(checked(bytes).ok_or_else(bad)?);
        let version = u16::from_be_bytes(input.fixed().ok_or_else(bad)?);
        if version != VERSION {
            return Err(io::ErrorKind::Unsupported.into());
        }
        input
            .backup()
            .filter(|_| input.0.is_empty())
            .ok_or_else(bad)
    }
}

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn fixed<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn count(&mut self, minimum: usize) -> Option<usize> {
        let n = usize::try_from(u64::from_be_bytes(self.fixed()?)).ok()?;
        (n <= self.0.len() / minimum).then_some(n)
    }

    fn blob(&mut self) -> Option<&'a [u8]> {
        let n = self.count(1)?;
        self.take(n)
    }

    fn string(&mut self) -> Option<String> {
        Some(str::from_utf8(self.blob()?).ok()?.to_owned())
    }

    fn backup(&mut self) -> Option<Backup> {
        let repo = RepoId(self.fixed()?);
        let store = Bytes(self.blob()?.to_vec());
        let address = Address {
            branch: BranchId(self.fixed()?),
            doc: NodeId(self.fixed()?),
        };
        let key = SignerKey(self.fixed()?);
        let mut takes = BTreeSet::new();
        for _ in 0..self.count(16)? {
            if !takes.insert(self.fixed()?) {
                return None;
            }
        }
        let count = self.count(10)?;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let perhaps = match self.fixed()? {
                [0] => false,
                [1] => true,
                _ => return None,
            };
            let request = match self.fixed()? {
                [0] => None,
                [1] => Some((self.fixed()?, None)),
                [2] => Some((self.fixed()?, Some(self.fixed()?))),
                _ => return None,
            };
            let n = self.count(16)?;
            let mut words = Vec::with_capacity(n);
            for _ in 0..n {
                words.push(Swap {
                    gone: self.string()?,
                    come: self.string()?,
                });
            }
            entries.push(Entry {
                text: Kept {
                    edit: None,
                    perhaps,
                    words,
                },
                request,
            });
        }
        Some(Backup {
            repo,
            store,
            address,
            key,
            takes,
            entries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seal(body: &[u8]) -> Vec<u8> {
        let mut out = body.to_vec();
        out.extend(deve_model::request::record_checksum(body));
        out
    }

    #[test]
    fn the_whole_backup_is_checked_before_recovery() {
        let mut b = example();
        b.takes.extend([[6; 16], [7; 16]]);
        b.entries[0].request = Some(([8; 16], None));
        let mut second = b.entries[0].text.clone();
        second.perhaps = true;
        second.words.push(Swap {
            gone: "🌱".into(),
            come: String::new(),
        });
        b.entries.push(Entry {
            text: second,
            request: Some(([9; 16], Some([10; 32]))),
        });
        let mut bytes = vec![];
        b.write_with(&mut bytes, &b.takes).unwrap();
        assert_eq!(Backup::decode(&bytes).unwrap(), b);
        for i in 0..bytes.len() {
            bytes[i] ^= 1;
            assert!(Backup::decode(&bytes).is_err(), "byte {i}");
            bytes[i] ^= 1;
        }
        let body = &bytes[..bytes.len() - 32];
        for i in 0..body.len() {
            assert!(Backup::decode(&seal(&body[..i])).is_err(), "prefix {i}");
        }
        let mut bad = body.to_owned();
        bad[1] += 1;
        assert_eq!(
            Backup::decode(&seal(&bad)).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        bad[1] -= 1;
        bad[34..42].fill(255);
        assert!(Backup::decode(&seal(&bad)).is_err());
        let mut trailing = body.to_owned();
        trailing.push(0);
        assert!(Backup::decode(&seal(&trailing)).is_err());
    }
}
