//! Causal delivery orders of small event sets.

use deve_crdt::Event;
use deve_model::OpId;
use std::collections::BTreeMap;

/// Every causal delivery order (linear extension) of `events`, as index
/// sequences into `events`. Parents outside the set are ignored.
///
/// Exponential in the number of events; call it on at most about 8 events.
/// `limit` caps the number of orders returned.
pub fn delivery_orders<E: Event>(events: &[E], limit: usize) -> Vec<Vec<usize>> {
    let index: BTreeMap<OpId, usize> = events
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id(), i))
        .collect();
    let parents: Vec<Vec<usize>> = events
        .iter()
        .map(|e| {
            e.parents()
                .iter()
                .filter_map(|p| index.get(p).copied())
                .collect()
        })
        .collect();

    let mut out = Vec::new();
    let mut placed = vec![false; events.len()];
    let mut prefix = Vec::with_capacity(events.len());
    extend(&parents, &mut placed, &mut prefix, &mut out, limit);
    out
}

fn extend(
    parents: &[Vec<usize>],
    placed: &mut [bool],
    prefix: &mut Vec<usize>,
    out: &mut Vec<Vec<usize>>,
    limit: usize,
) {
    if out.len() >= limit {
        return;
    }
    if prefix.len() == parents.len() {
        out.push(prefix.clone());
        return;
    }
    for i in 0..parents.len() {
        if !placed[i] && parents[i].iter().all(|&p| placed[p]) {
            placed[i] = true;
            prefix.push(i);
            extend(parents, placed, prefix, out, limit);
            prefix.pop();
            placed[i] = false;
        }
    }
}
