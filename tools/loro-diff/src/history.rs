//! A small random history source, standing in for
//! `deve_crdt::testkit::text_history` until W4 lands it. The signature is
//! the same, so switching is a one-line change in [`source`].

use deve_crdt::testkit::{Rng, TextHistoryConfig};
use deve_crdt::text::{ReferenceText, TextReplica};
use deve_model::{ActorId, Frontier, OpId, TextEvent, TextOp};
use std::collections::BTreeSet;

/// The history source the runner uses. Switch to
/// `deve_crdt::testkit::text_history` once W4 has landed.
pub fn source(rng: &mut Rng, cfg: &TextHistoryConfig) -> Vec<TextEvent> {
    deve_crdt::testkit::text_history(rng, cfg)
}

/// A random, valid text history with the contract of
/// `testkit::text_history`: every edit is made by one replica against its
/// own current version, so its `text_parents` are that replica's heads and
/// its positions are in range there. Op IDs are random, unrelated to
/// creation order. Events come in creation order, which is causal.
///
/// A merge step makes one replica learn every event another replica knows.
pub fn text_history(rng: &mut Rng, cfg: &TextHistoryConfig) -> Vec<TextEvent> {
    assert!(cfg.replicas >= 1 && cfg.max_insert >= 1 && cfg.max_delete >= 1);
    assert!(!cfg.alphabet.is_empty());
    let mut events: Vec<TextEvent> = Vec::new();
    let mut used: BTreeSet<OpId> = BTreeSet::new();
    // For each replica, the indices (into `events`) it knows.
    let mut known: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); cfg.replicas];

    for _ in 0..cfg.steps {
        let r = rng.below(cfg.replicas as u64) as usize;
        if cfg.replicas > 1 && rng.below(100) < u64::from(cfg.merge_percent) {
            let mut s = rng.below(cfg.replicas as u64 - 1) as usize;
            if s >= r {
                s += 1;
            }
            let theirs = known[s].clone();
            known[r].extend(theirs);
            continue;
        }

        // The replica's current version: its known events, replayed in
        // creation order (a causal order).
        let mut replica = ReferenceText::default();
        for &i in &known[r] {
            replica
                .apply(&events[i])
                .expect("generated history is valid");
        }
        let len = replica.visible().len() as u64;
        let parents: Frontier = known[r]
            .iter()
            .filter(|&&i| {
                !known[r]
                    .iter()
                    .any(|&j| events[j].text_parents.contains(&events[i].id))
            })
            .map(|&i| events[i].id)
            .collect();

        let op = if len > 0 && rng.below(100) < u64::from(cfg.delete_percent) {
            let pos = rng.below(len);
            let max = (cfg.max_delete as u64).min(len - pos);
            TextOp::Delete {
                pos: pos as u32,
                len: 1 + rng.below(max) as u32,
            }
        } else {
            let n = 1 + rng.below(cfg.max_insert as u64) as usize;
            let text = (0..n)
                .map(|_| cfg.alphabet[rng.below(cfg.alphabet.len() as u64) as usize])
                .collect();
            TextOp::Insert {
                pos: rng.below(len + 1) as u32,
                text,
            }
        };

        let id = loop {
            let id = OpId::from_u64(1 + rng.below(1 << 20));
            if used.insert(id) {
                break id;
            }
        };
        known[r].insert(events.len());
        events.push(TextEvent {
            id,
            author: ActorId::from_u64(r as u64 + 1),
            text_parents: parents,
            auth_deps: Frontier::root(),
            op,
        });
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_crdt::text::replay;

    #[test]
    fn histories_are_valid_and_deterministic() {
        let cfg = TextHistoryConfig::default();
        for seed in 1..50 {
            let a = text_history(&mut Rng::new(seed), &cfg);
            let b = text_history(&mut Rng::new(seed), &cfg);
            assert_eq!(a, b);
            replay::<ReferenceText>(&a).unwrap();
        }
    }
}
