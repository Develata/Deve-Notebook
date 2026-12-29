//! A cache can always decline to keep a result. No writer waits for a
//! neighbour to evict anything, even when the whole device is at its limit.
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

/// A process-wide count for one kind of cache.
pub struct Allowance {
    limit: u64,
    free: AtomicU64,
    pressure: Box<dyn Fn() + Send + Sync>,
}

impl Allowance {
    /// The callback only requests a future trim. It must not wait for one.
    pub fn new(limit: u64, pressure: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            limit,
            free: AtomicU64::new(limit),
            pressure: Box::new(pressure),
        })
    }

    /// An empty share. Keep this after the cache's entries in drop order.
    pub fn share(self: &Arc<Self>) -> Share {
        Share {
            allowance: self.clone(),
            held: 0,
        }
    }
}

/// The part held by one cache. Only its own thread changes it.
pub struct Share {
    allowance: Arc<Allowance>,
    held: u64,
}

impl Share {
    /// No cache can ever keep more than this.
    pub fn limit(&self) -> u64 {
        self.allowance.limit
    }

    /// Current resident charge.
    pub fn held(&self) -> u64 {
        self.held
    }

    /// Reserve before insertion. A failed attempt costs nothing.
    pub fn take(&mut self, bytes: u64) -> bool {
        // Only the count crosses threads. Neither success nor failure
        // publishes a cache entry to a different writer.
        if self
            .allowance
            .free
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |free| {
                free.checked_sub(bytes)
            })
            .is_err()
        {
            return false;
        }
        self.held += bytes;
        true
    }

    /// After running out of local victims, ask the other caches to trim.
    pub fn request_trim(&self) {
        (self.allowance.pressure)()
    }

    /// Drop the evicted value before making its bytes available elsewhere.
    pub fn discard<T>(&mut self, bytes: u64, value: T) {
        drop(value);
        self.give_back(bytes);
    }

    /// Return the charge after removal or transfer to job-local memory.
    pub fn give_back(&mut self, bytes: u64) {
        self.held = self.held.checked_sub(bytes).expect("resident charge");
        self.allowance.free.fetch_add(bytes, Ordering::Relaxed);
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.give_back(self.held);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eviction_finishes_before_the_next_take() {
        struct LastOwner(Share);
        impl Drop for LastOwner {
            fn drop(&mut self) {
                assert!(!self.0.take(1), "two live owners of the last byte");
            }
        }
        let pool = Allowance::new(1, || ());
        let mut cache = pool.share();
        assert!(cache.take(1));
        cache.discard(1, LastOwner(pool.share()));
        assert!(pool.share().take(1));
    }

    #[test]
    fn every_interleaving_of_two_caches() {
        // Linearization points are the two atomic updates. Enumerate the
        // shuffles of reserve, grow, shrink, return, including refusal.
        for schedule in 0u16..256 {
            if schedule.count_ones() != 4 {
                continue;
            }
            for limit in [1, 2, 3, 4] {
                let pool = Allowance::new(limit, || ());
                let mut shares = [pool.share(), pool.share()];
                let mut phases = [0; 2];
                let mut live = [0; 2];
                for i in 0..8 {
                    let k = ((schedule >> i) & 1) as usize;
                    let share = &mut shares[k];
                    match phases[k] {
                        0 => {
                            let free = pool.free.load(Ordering::Relaxed);
                            assert_eq!(share.take(2), free >= 2);
                        }
                        1 => live[k] = share.held(),
                        2 => live[k] = 0,
                        3 => share.give_back(share.held()),
                        _ => unreachable!(),
                    }
                    phases[k] += 1;
                    let held = shares.iter().map(Share::held).sum::<u64>();
                    assert!(live[0] + live[1] <= held && held <= limit);
                    assert_eq!(held + pool.free.load(Ordering::Relaxed), limit);
                }
                assert_eq!(pool.free.load(Ordering::Relaxed), limit);
            }
        }
    }

    #[test]
    fn a_refused_cache_never_waits_for_the_other() {
        let p = Allowance::new(u64::MAX, || ());
        let mut a = p.share();
        assert!(a.take(u64::MAX));
        let mut b = p.share();
        let mut b = std::thread::spawn(move || {
            assert!(!b.take(1));
            b
        })
        .join()
        .unwrap();
        drop(a);
        assert!(b.take(u64::MAX));
    }
}
