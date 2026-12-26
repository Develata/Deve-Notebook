//! The check across pages belongs here, beside the per-message checks.
//! Keep the next call explicit so a shared connection can give another
//! document a turn between pages.

use super::{Failure, check, fingerprint};
use crate::limits::HostLimits;
use deve_model::{OpId, wire::*};

/// A single version, in this connection only.
pub struct Heads {
    ids: Vec<OpId>,
    count: u32,
    expected: Digest,
    next: FrontierHeads,
}

impl Heads {
    /// Start with a version from a checked reply or stream. The advertised
    /// limit can be lower than our own but cannot enlarge it.
    pub fn new(version: &Version, limits: &Limits) -> Result<Self, Failure> {
        let budget = limits
            .snapshot_bytes
            .min(HostLimits::default().wire.snapshot_bytes);
        if u64::from(version.count) * 32 > budget || !check::version(version) {
            return Err(Failure::Protocol);
        }
        let ids = match &version.heads {
            Some(heads) => heads.clone(),
            None => Vec::with_capacity(version.count as usize),
        };
        Ok(Self {
            ids,
            count: version.count,
            expected: version.fingerprint,
            next: FrontierHeads {
                frontier_ref: version.frontier_ref,
                page: 0,
            },
        })
    }

    /// The next page, or none once the declared count has arrived.
    pub fn call(&self) -> Option<Call<'static>> {
        (self.ids.len() < self.count as usize).then(|| Call::FrontierHeads(self.next.clone()))
    }

    /// Take the checked answer to that call. No page can grow the buffer
    /// or leave the number of missing heads unchanged.
    pub fn accept(&mut self, page: FrontierHeadsResult) -> Result<(), Failure> {
        if page.heads.is_empty()
            || page.heads.len() > self.count as usize - self.ids.len()
            || self.ids.last().is_some_and(|last| last >= &page.heads[0])
            || !page.heads.is_sorted_by(|a, b| a < b)
        {
            return Err(Failure::Protocol);
        }
        self.ids.extend(page.heads);
        self.next.page += 1;
        Ok(())
    }

    /// Return the exact set, only once it agrees with the fingerprint.
    pub fn finish(self) -> Result<Vec<OpId>, Failure> {
        if self.ids.len() != self.count as usize
            || fingerprint(self.count, self.ids.iter()) != self.expected
        {
            return Err(Failure::Protocol);
        }
        Ok(self.ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide() -> (Version, Vec<OpId>) {
        let ids: Vec<_> = (0..1025).map(OpId::from_u64).collect();
        (
            Version {
                count: 1025,
                fingerprint: fingerprint(1025, ids.iter()),
                frontier_ref: [5; 16],
                heads: None,
            },
            ids,
        )
    }

    #[test]
    fn one_allocation_for_the_checked_count() {
        let (version, ids) = wide();
        let mut limits = HostLimits::default().wire;
        limits.snapshot_bytes = 1025 * 32 - 1;
        assert!(Heads::new(&version, &limits).is_err());
        limits.snapshot_bytes += 1;
        let mut reader = Heads::new(&version, &limits).unwrap();
        let buffer = reader.ids.as_ptr();
        assert_eq!(reader.ids.capacity(), 1025);
        for (n, chunk) in ids.chunks(1024).enumerate() {
            assert!(
                matches!(reader.call(), Some(Call::FrontierHeads(c)) if c.page == n as u32 && c.frontier_ref == [5; 16])
            );
            reader
                .accept(FrontierHeadsResult {
                    heads: chunk.to_vec(),
                })
                .unwrap();
            assert_eq!(reader.ids.as_ptr(), buffer);
        }
        assert!(reader.call().is_none());
        assert_eq!(reader.finish().unwrap(), ids);
        limits.snapshot_bytes = u64::MAX;
        let too_many = Version {
            count: (1 << 20) + 1,
            ..version
        };
        assert!(Heads::new(&too_many, &limits).is_err());
    }

    #[test]
    fn malformed_pages_do_not_extend_the_version() {
        let (version, ids) = wide();
        let limits = HostLimits::default().wire;
        let mut reader = Heads::new(&version, &limits).unwrap();
        assert!(
            reader
                .accept(FrontierHeadsResult { heads: vec![] })
                .is_err()
        );
        assert!(
            reader
                .accept(FrontierHeadsResult {
                    heads: vec![ids[1], ids[0]]
                })
                .is_err()
        );
        reader
            .accept(FrontierHeadsResult {
                heads: ids[..1024].to_vec(),
            })
            .unwrap();
        for heads in [vec![ids[1023]], vec![ids[1024], OpId::from_u64(1025)]] {
            assert!(reader.accept(FrontierHeadsResult { heads }).is_err());
        }
        reader
            .accept(FrontierHeadsResult {
                heads: vec![OpId::from_u64(2000)],
            })
            .unwrap();
        assert!(reader.finish().is_err());
        let short = Version {
            fingerprint: fingerprint(0, [].iter()),
            ..version
        };
        assert!(Heads::new(&short, &limits).unwrap().finish().is_err());
    }
}
