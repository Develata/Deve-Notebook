//! A seeded synthetic document for tests and smoke runs: a single chain of
//! typing, in transactions of one to four ops by two authors, one intent per
//! transaction (as [`crate::convert::convert`] assigns them).

use deve_model::{ActorId, Frontier, IntentId, OpId, TextEvent, TextOp};

/// SplitMix64 (Steele, Lea and Flood, 2014): a small fixed-seed generator,
/// so the crate needs no `rand` dependency.
pub struct SplitMix64(u64);

impl SplitMix64 {
    /// A generator starting from `seed`.
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `0..n` (`n > 0`); the modulo bias is irrelevant here.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

/// `events` events of typing on one chain: IDs `1..=events`, each event's
/// parent the previous one. About 70% inserts of 1–8 letters at a random
/// position, the rest deletes of 1–5 characters; the first event is an
/// insert at position 0. Transactions of 1–4 ops alternate between authors
/// 0 and 1, transaction `t` having intent `t`.
pub fn document(seed: u64, events: usize) -> Vec<TextEvent> {
    let mut rng = SplitMix64::new(seed);
    let mut out: Vec<TextEvent> = Vec::with_capacity(events);
    let mut len: u64 = 0;
    let mut txn: u64 = 0;
    while out.len() < events {
        let ops = 1 + rng.below(4);
        let author = ActorId::from_u64(txn % 2);
        let intent = IntentId::from_u64(txn);
        for _ in 0..ops {
            if out.len() == events {
                break;
            }
            let op = if len == 0 || rng.below(10) < 7 {
                let n = 1 + rng.below(8);
                let text: String = (0..n)
                    .map(|_| char::from(b'a' + rng.below(26) as u8))
                    .collect();
                let pos = rng.below(len + 1);
                len += n;
                TextOp::Insert {
                    pos: pos as u32,
                    text,
                }
            } else {
                let n = 1 + rng.below(len.min(5));
                let pos = rng.below(len - n + 1);
                len -= n;
                TextOp::Delete {
                    pos: pos as u32,
                    len: n as u32,
                }
            };
            let id = out.len() as u64 + 1;
            let text_parents = match id {
                1 => Frontier::root(),
                _ => Frontier::from([OpId::from_u64(id - 1)]),
            };
            out.push(TextEvent {
                id: OpId::from_u64(id),
                author,
                intent,
                text_parents,
                auth_deps: Frontier::root(),
                op,
            });
        }
        txn += 1;
    }
    out
}
