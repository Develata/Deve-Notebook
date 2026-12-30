//! One FIFO for the process. Each engine sees only its own judgments.
use super::instance::Owner;
use super::receipt::invalid;
use deve_ledger::store::codec::{OPS_PER_PAGE, RequestKey};
use deve_model::{OpId, SignerKey, wire::*};
use std::io;
use std::sync::{Arc, Mutex};

/// Shared cache bounds (D137 (4)). Sixteen slots limit the linear search. 24 MiB
/// holds a maximum 524,288-ID list (16 MiB) and leaves room for a smaller one.
#[derive(Clone, Copy, Debug)]
pub struct MissingLimits {
    /// Maximum live judgments.
    pub entries: usize,
    /// Bytes for slots and ID buffers, including spare capacity.
    pub bytes: usize,
}

impl Default for MissingLimits {
    fn default() -> Self {
        Self {
            entries: 16,
            bytes: 24 << 20,
        }
    }
}

struct Slot {
    owner: Owner,
    key: RequestKey,
    digest: Digest,
    judgment: Judgment,
    ids: Vec<OpId>,
}

impl Slot {
    fn charge(&self) -> usize {
        size_of::<Self>() + self.ids.capacity() * size_of::<OpId>()
    }
}

#[derive(Default)]
pub(super) struct Judgments(Mutex<Vec<Slot>>);

pub(super) struct Missing {
    limits: MissingLimits,
    pool: Arc<Judgments>,
    owner: Owner,
}

impl Drop for Missing {
    fn drop(&mut self) {
        let mut slots = self.pool.0.lock().unwrap();
        slots.retain(|s| s.owner != self.owner);
        slots.shrink_to_fit();
    }
}

impl Missing {
    #[cfg(test)]
    pub fn new(limits: MissingLimits) -> Self {
        Self::shared(limits, Default::default(), Owner::default())
    }

    pub fn shared(limits: MissingLimits, pool: Arc<Judgments>, owner: Owner) -> Self {
        Self {
            limits,
            pool,
            owner,
        }
    }

    pub fn remove(&mut self, key: RequestKey) {
        let mut slots = self.pool.0.lock().unwrap();
        if let Some(i) = slots
            .iter()
            .position(|s| s.owner == self.owner && s.key == key)
        {
            slots.remove(i);
            slots.shrink_to_fit();
        }
    }

    pub fn remember(
        &mut self,
        key: RequestKey,
        digest: Digest,
        ids: Vec<OpId>,
    ) -> io::Result<Waiting> {
        let mut judgment = [0; 16];
        getrandom::getrandom(&mut judgment).map_err(io::Error::other)?;
        let waiting = Waiting {
            count: ids.len() as u32,
            judgment,
        };
        let mut slots = self.pool.0.lock().unwrap();
        slots.retain(|s| s.owner != self.owner || s.key != key);
        let slot = Slot {
            owner: self.owner.clone(),
            key,
            digest,
            judgment,
            ids,
        };
        let charge = slot.charge();
        if self.limits.entries == 0 || charge > self.limits.bytes {
            slots.shrink_to_fit();
            return Ok(waiting);
        }
        let mut used: usize = slots.iter().map(Slot::charge).sum();
        while slots.len() >= self.limits.entries || used > self.limits.bytes - charge {
            used -= slots.remove(0).charge();
        }
        slots.reserve_exact(1);
        slots.push(slot);
        slots.shrink_to_fit();
        Ok(waiting)
    }

    pub fn page(
        &self,
        key: SignerKey,
        m: RequestMissing,
    ) -> Result<RequestMissingResult, Error<'static>> {
        let slots = self.pool.0.lock().unwrap();
        let slot = slots
            .iter()
            .find(|s| {
                s.owner == self.owner && s.key.creating_key == key && s.judgment == m.judgment
            })
            .ok_or(Error::PageCursorInvalidWaitingExpired(Empty {}))?;
        if slot.key.request_id != m.request_id || slot.digest != m.digest {
            return Err(invalid("judgment", ParamRule::Mismatch));
        }
        let page = slot
            .ids
            .chunks(OPS_PER_PAGE)
            .nth(m.page as usize)
            .ok_or_else(|| invalid("page", ParamRule::NoSuchPage))?;
        Ok(RequestMissingResult {
            missing: page.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespace_mismatch_and_page_order() {
        let mut cache = Missing::new(MissingLimits::default());
        let key = RequestKey {
            creating_key: SignerKey([1; 32]),
            request_id: [2; 16],
        };
        let digest = [3; 32];
        let w = cache.remember(key, digest, vec![OpId([4; 32])]).unwrap();
        let mut m = RequestMissing {
            request_id: [0; 16],
            digest,
            judgment: w.judgment,
            page: u32::MAX,
        };
        assert_eq!(
            cache.page(SignerKey([2; 32]), m.clone()),
            Err(Error::PageCursorInvalidWaitingExpired(Empty {}))
        );
        assert_eq!(
            cache.page(key.creating_key, m.clone()),
            Err(invalid("judgment", ParamRule::Mismatch))
        );
        m.request_id = key.request_id;
        m.digest[0] ^= 1;
        assert_eq!(
            cache.page(key.creating_key, m.clone()),
            Err(invalid("judgment", ParamRule::Mismatch))
        );
        m.digest = digest;
        assert_eq!(
            cache.page(key.creating_key, m),
            Err(invalid("page", ParamRule::NoSuchPage))
        );
    }

    #[test]
    fn two_instances_of_the_same_request_share_only_the_limit() {
        let pool = Arc::new(Judgments::default());
        let limits = MissingLimits {
            entries: 2,
            ..Default::default()
        };
        let mut a = Missing::shared(limits, pool.clone(), Owner::default());
        let mut b = Missing::shared(limits, pool.clone(), Owner::default());
        let key = RequestKey {
            creating_key: SignerKey([5; 32]),
            request_id: [2; 16],
        };
        let digest = [3; 32];
        let put = |cache: &mut Missing, n| {
            let waiting = cache.remember(key, digest, vec![OpId([n; 32])]).unwrap();
            RequestMissing {
                request_id: key.request_id,
                digest,
                judgment: waiting.judgment,
                page: 0,
            }
        };
        let first = put(&mut a, 1);
        let second = put(&mut b, 2);
        let expired = Err(Error::PageCursorInvalidWaitingExpired(Empty {}));
        assert_eq!(b.page(key.creating_key, first.clone()), expired);
        assert_eq!(a.page(key.creating_key, second.clone()), expired);
        assert_eq!(
            a.page(key.creating_key, first.clone()).unwrap().missing,
            [OpId([1; 32])]
        );
        b.remove(key);
        assert!(a.page(key.creating_key, first.clone()).is_ok());
        let _ = put(&mut b, 3);
        b.remember(
            RequestKey {
                request_id: [4; 16],
                ..key
            },
            digest,
            vec![],
        )
        .unwrap();
        assert_eq!(a.page(key.creating_key, first), expired);
        drop(b);
        assert!(pool.0.lock().unwrap().is_empty());
    }

    #[test]
    fn different_creating_keys_share_both_fifo_limits() {
        let defaults = MissingLimits::default();
        let one = size_of::<Slot>() + size_of::<OpId>();
        eprintln!("missing slot: {} bytes", size_of::<Slot>());
        for (limits, capacity) in [
            (defaults, defaults.entries),
            (
                MissingLimits {
                    bytes: 2 * one,
                    ..defaults
                },
                2,
            ),
        ] {
            let mut cache = Missing::new(limits);
            let a = SignerKey([1; 32]);
            let b = SignerKey([2; 32]);
            let remember = |cache: &mut Missing, creating_key, n| {
                let key = RequestKey {
                    creating_key,
                    request_id: [n; 16],
                };
                let digest = [3; 32];
                let w = cache.remember(key, digest, vec![OpId([n; 32])]).unwrap();
                RequestMissing {
                    request_id: key.request_id,
                    digest,
                    judgment: w.judgment,
                    page: 0,
                }
            };
            let first = remember(&mut cache, a, 0);
            let second = remember(&mut cache, b, 0);
            for n in 2..capacity {
                remember(&mut cache, b, n as u8);
            }
            assert_eq!(
                cache.page(b, first.clone()),
                Err(Error::PageCursorInvalidWaitingExpired(Empty {}))
            );
            assert!(cache.page(a, first.clone()).is_ok());
            // Reading A did not make it more recent. B may occupy every slot.
            let last = remember(&mut cache, b, capacity as u8);
            assert_eq!(
                cache.page(a, first),
                Err(Error::PageCursorInvalidWaitingExpired(Empty {}))
            );
            assert!(cache.page(b, second).is_ok());
            assert!(cache.page(b, last).is_ok());
        }
    }

    #[test]
    fn oversized_list_still_answers_waiting_and_charges_spare_capacity() {
        let key = RequestKey {
            creating_key: SignerKey([1; 32]),
            request_id: [2; 16],
        };
        let digest = [3; 32];
        let mut cache = Missing::new(MissingLimits {
            entries: 2,
            bytes: size_of::<Slot>() + 32,
        });
        let old = cache.remember(key, digest, vec![OpId([1; 32])]).unwrap();
        let page = |w: Waiting| RequestMissing {
            request_id: key.request_id,
            digest,
            judgment: w.judgment,
            page: 0,
        };
        assert!(cache.page(key.creating_key, page(old.clone())).is_ok());
        let mut ids = Vec::with_capacity(2);
        ids.push(OpId([2; 32]));
        let new = cache.remember(key, digest, ids).unwrap();
        assert_eq!(new.count, 1);
        for w in [old, new] {
            assert_eq!(
                cache.page(key.creating_key, page(w)),
                Err(Error::PageCursorInvalidWaitingExpired(Empty {}))
            );
        }
    }
}
