//! One slot shared by writes and Frontier registrations.
use super::Reservation;
use crate::{
    limits::PARTS,
    parts::{Identity, Payload},
};
use deve_model::wire::*;

type Result<T> = std::result::Result<T, Error<'static>>;

#[derive(Default)]
pub(crate) struct Assembler {
    open: Option<UploadState>,
    last: u32,
}
struct UploadState {
    payload: Payload,
    deadline: u64,
    width: usize,
    count: u32,
    received: u32,
    total: usize,
    lengths: [u32; PARTS],
}

fn invalid(field: &'static str) -> Error<'static> {
    Error::InvalidParams(InvalidParamsDetail {
        field: field.into(),
        rule: ParamRule::Value,
    })
}
fn limit(limit: AssemblyLimitKind) -> Error<'static> {
    Error::AssemblyLimit(AssemblyLimitDetail { limit })
}

impl Assembler {
    pub fn deadline(&self) -> Option<u64> {
        self.open.as_ref().map(|s| s.deadline)
    }
    pub fn expire(&mut self, now: u64) {
        if self.deadline().is_some_and(|d| now >= d) {
            self.open = None;
        }
    }
    pub fn begin(
        &mut self,
        conn: &Reservation,
        now: u64,
        identity: Identity,
        size: u64,
        count: u32,
    ) -> Result<Upload> {
        let limits = conn.limits();
        let w = &limits.wire;
        match identity {
            Identity::Write { .. } if size > u64::from(w.request_bytes) => {
                return Err(Error::RequestTooLarge(ByteLimit {
                    limit: w.request_bytes,
                }));
            }
            Identity::Frontier(_) => {
                let heads = size
                    .checked_sub(4)
                    .filter(|n| n % 32 == 0)
                    .and_then(|n| u32::try_from(n / 32).ok())
                    .ok_or_else(|| invalid("total_bytes"))?;
                let limit = (w.request_bytes - 4) / 32;
                if heads > limit {
                    return Err(Error::FrontierTooWide(HeadLimit { limit }));
                }
            }
            _ => {}
        }
        if size == 0 {
            return Err(invalid("total_bytes"));
        }
        if size.div_ceil(w.part_bytes.into()) != u64::from(count) || count > w.parts {
            return Err(invalid("part_count"));
        }
        if let Some(s) = &self.open {
            if s.payload.identity == identity && s.payload.bytes.len() == size as usize {
                return Ok(Upload {
                    upload_id: self.last,
                    received: s.received,
                });
            }
            return Err(limit(AssemblyLimitKind::Connection));
        }
        if self.last == limits.last_upload {
            return Err(limit(AssemblyLimitKind::Connection));
        }
        let charge = conn
            .charge(size)
            .ok_or_else(|| limit(AssemblyLimitKind::Host))?;
        self.last += 1;
        self.open = Some(UploadState {
            payload: Payload {
                identity,
                bytes: vec![0; size as usize],
                _charge: charge,
            },
            deadline: now.saturating_add(w.assembly_ms.into()),
            width: w.part_bytes as usize,
            count,
            received: 0,
            total: 0,
            lengths: [0; PARTS],
        });
        Ok(Upload {
            upload_id: self.last,
            received: 0,
        })
    }

    // Take only a matching kind and ID. From here every failure discards
    // the payload. Only a successful part puts it back.
    fn take(&mut self, id: u32, write: Option<Identity>) -> Result<UploadState> {
        let s = self
            .open
            .take_if(|s| {
                id == self.last
                    && matches!(s.payload.identity, Identity::Write { .. }) == write.is_some()
            })
            .ok_or(Error::UnknownUpload(Empty {}))?;
        if write.is_some_and(|w| w != s.payload.identity) {
            return Err(Error::AssemblyBrokenIdentityChanged(Empty {}));
        }
        Ok(s)
    }

    pub fn part(
        &mut self,
        id: u32,
        write: Option<Identity>,
        index: u32,
        data: PartData<'_>,
    ) -> Result<Received> {
        let mut s = self.take(id, write)?;
        if index > s.received || index >= s.count {
            return Err(Error::AssemblyBrokenGap(Empty {}));
        }
        let start = index as usize * s.width;
        let end = (start + s.width).min(s.payload.bytes.len());
        let place = &mut s.payload.bytes[start..end];
        let repeat = index < s.received;
        let length = &mut s.lengths[index as usize];
        let mut n = 0;
        let mut changed = false;
        data.decode_chunks(|chunk| {
            let next = n + chunk.len();
            if next <= place.len() {
                if repeat {
                    changed |= &place[n..next] != chunk;
                } else {
                    place[n..next].copy_from_slice(chunk);
                }
            }
            n = next;
        })
        .map_err(|_| Error::AssemblyBrokenInvalidBase64(Empty {}))?;
        if n > place.len() {
            return Err(Error::AssemblyBrokenPartTooLarge(Empty {}));
        }
        if repeat {
            if changed || n != *length as usize {
                return Err(Error::AssemblyBrokenPartChanged(Empty {}));
            }
        } else {
            *length = n as u32;
            s.received += 1;
            s.total += n;
        }
        let received = s.received;
        self.open = Some(s);
        Ok(Received { received })
    }

    pub fn finish(&mut self, id: u32, write: Option<Identity>) -> Result<Payload> {
        let s = self.take(id, write)?;
        if s.received != s.count || s.total != s.payload.bytes.len() {
            return Err(Error::AssemblyBrokenIncomplete(Empty {}));
        }
        Ok(s.payload)
    }

    pub fn abort(&mut self, id: u32, write: Option<Identity>) -> Result<Empty> {
        self.take(id, write)?;
        Ok(Empty {})
    }
}
