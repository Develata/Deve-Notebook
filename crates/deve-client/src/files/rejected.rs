//! A refusal can carry more detail than fits in one message. Only its
//! current page and a running checksum need to be in memory.
use super::{Files, Temp, hex, sync};
use crate::seal::Sealed;
use deve_model::{
    SignerKey,
    wire::{Digest, Receipt, ReceiptState, RequestDetail, RequestId},
};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

mod reader;
pub use reader::RejectedRequest;

const PAGE: u64 = 65_536;
const HEADER: &[u8; 12] = b"DEVE-REJECT\x01";

fn filename(key: SignerKey, id: RequestId, sum: &[u8]) -> String {
    format!("{}-{}-{}.rej", hex(&key.0), hex(&id), hex(sum))
}

/// A published record. The file name includes key, request ID and checksum.
/// Access the file through the recovery screen, never as a source of resends.
#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Record(PathBuf);

impl Record {
    pub(super) fn from_path(path: &Path) -> Option<Self> {
        named(path.file_name()?.to_str()?).then(|| Self(path.to_owned()))
    }

    /// Location of the record in the private directory.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

pub(super) fn named(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".rej") else {
        return false;
    };
    let mut fields = stem.split('-');
    [64, 32, 64].into_iter().all(|n| {
        fields.next().is_some_and(|s| {
            s.len() == n
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
    }) && fields.next().is_none()
}

impl Files {
    /// List published records without reading their contents. A later
    /// judgement with different detail has its own name.
    pub fn rejected(&self) -> io::Result<Vec<Record>> {
        let mut records = Vec::new();
        for entry in fs::read_dir(self.path())? {
            let entry = entry?;
            if entry.file_name().to_str().is_some_and(named) && entry.file_type()?.is_file() {
                records.push(Record(entry.path()));
            }
        }
        records.sort();
        Ok(records)
    }

    /// Only on the user's request. A token for a different directory
    /// cannot dispose of a record here.
    pub fn dispose(&self, record: &Record) -> io::Result<()> {
        if record.0.parent() != Some(self.path()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        fs::remove_file(&record.0)?;
        sync(self.path())
    }

    /// Called after the protocol has matched the full receipt identity.
    /// None in the argument means RequestConflict (D51), which never
    /// has a receipt. None in the result means the file is durable.
    pub(crate) fn record(
        &self,
        key: SignerKey,
        request_id: RequestId,
        digest: Digest,
        bytes: &[u8],
        receipt: Option<&Receipt>,
    ) -> io::Result<Option<Box<Writing>>> {
        let temp = Temp::new(self.path())?;
        let mut out = Sealed::new(temp.file.try_clone()?);
        out.put(HEADER)?;
        out.put(&key.0)?;
        out.put(&request_id)?;
        out.put(&digest)?;
        out.blob(bytes)?; // RequestV1 includes the repository
        if let Some(r) = receipt {
            let ReceiptState::Rejected(reason) = &r.state else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            out.put(&[1])?;
            out.put(&r.fingerprint)?;
            out.blob(reason.code.name().as_bytes())?;
            out.put(&[u8::from(reason.failing.is_some())])?;
            if let Some(failed) = &reason.failing {
                out.put(&failed.index.to_be_bytes())?;
                out.put(&[u8::from(failed.op.is_some())])?;
                if let Some(id) = failed.op {
                    out.put(&id.0)?;
                }
            }
            out.put(&r.detail_tag.to_be_bytes())?;
            out.put(&r.detail_bytes.to_be_bytes())?;
            if let Some(detail) = &r.detail {
                out.put(&detail.0)?;
            } else {
                return Ok(Some(Box::new(Writing {
                    temp,
                    out,
                    key,
                    left: r.detail_bytes,
                    next: RequestDetail {
                        request_id,
                        digest,
                        fingerprint: r.fingerprint,
                        section: 2,
                        page: 0,
                    },
                })));
            }
        } else {
            out.put(&[2])?;
        }
        publish(self, temp, out, key, request_id, sync)?;
        Ok(None)
    }
}

/// Dropping this on receipt change or connection loss drops only the
/// unpublished temp file. The next attempt starts over at page zero.
pub(crate) struct Writing {
    temp: Temp,
    out: Sealed<File>,
    key: SignerKey,
    left: u64,
    pub next: RequestDetail,
}

impl Writing {
    pub fn expects(&self, page: &[u8]) -> bool {
        page.len() as u64 == self.left.min(PAGE)
    }

    pub fn append(
        mut self: Box<Self>,
        files: &Files,
        page: &[u8],
    ) -> io::Result<Option<Box<Self>>> {
        if !self.expects(page) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.out.put(page)?;
        self.left -= page.len() as u64;
        if self.left != 0 {
            self.next.page += 1;
            return Ok(Some(self));
        }
        publish(
            files,
            self.temp,
            self.out,
            self.key,
            self.next.request_id,
            sync,
        )?;
        Ok(None)
    }
}

fn publish(
    files: &Files,
    temp: Temp,
    out: Sealed<File>,
    key: SignerKey,
    id: RequestId,
    flush: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let sum = out.finish()?;
    super::sync_file(&temp.file)?;
    let name = filename(key, id, &sum);
    temp.publish(files.path().join(name))?;
    flush(files.path())
}

#[cfg(test)]
mod tests;
