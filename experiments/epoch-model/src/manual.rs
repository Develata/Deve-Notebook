//! D162 experiment. C is a text version. W is the much larger agreed
//! ledger inventory, including retained history above C and in other DAGs.
use crate::{replay::Hot, *};

/// Every exterior event must follow the whole prefix in *replay* order.
/// In particular, the prefix is initial in every topological listing.
pub fn critical(h: &Hot, c: Set) -> bool {
    let text = h.in_dag(h.all, Dag::Text);
    c & !text == 0
        && ids(c).all(|i| h.rows[&i].replay & !c == 0)
        && ids(text & !c).all(|i| c & !h.rows[&i].replay == 0)
}

/// An effective bit at the tip cannot answer the same question at
/// every retained version. Include cancelled and mixed controls.
pub fn crossing(h: &Hot, c: Set) -> Set {
    select(h.in_dag(h.all, Dag::Text) & !c, |i| {
        h.rows[&i].reach & c != 0
    })
}

fn choose(h: &Hot, old: Set, asked: Set, budget: u64, bytes: impl Fn(Id) -> u64) -> Option<Set> {
    let text = h.in_dag(h.all, Dag::Text);
    // One start cannot stand for two branch views. Refuse even a
    // closed proposal in this model, which has no release certificate.
    if old & !asked != 0 || ids(text).any(|i| h.rows[&i].op.proposal) {
        return None;
    }
    let mut prefix = old;
    let mut left = budget;
    let mut best = None;
    for i in ids(text & !old) {
        if asked & bit(i) == 0 || bytes(i) > left {
            break;
        }
        left -= bytes(i);
        prefix |= bit(i);
        if critical(h, prefix) && crossing(h, prefix) == 0 {
            best = Some(prefix);
        }
    }
    best
}

/// Return no change rather than pass the requested frontier.
pub fn latest(h: &Hot, old: Set, asked: Set) -> Option<Set> {
    choose(h, old, asked, u64::MAX, |_| 0)
}

/// Weigh remaining signed frames once, independently of local page layout.
/// Slots model at most 128 frames, each length fits a u32.
pub fn half(h: &Hot, old: Set, bytes: &[u32]) -> Option<Set> {
    let weight = |i: Id| u64::from(bytes[i]);
    let total: u64 = ids(h.in_dag(h.all, Dag::Text) & !old).map(weight).sum();
    choose(h, old, h.all, total / 2, weight)
}
