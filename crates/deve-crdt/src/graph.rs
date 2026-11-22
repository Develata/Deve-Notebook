//! Causal ordering of an event set.

use crate::ReplayError;
use deve_model::{Frontier, OpId, TextEvent, TreeEvent};
use std::collections::{BTreeMap, BTreeSet};

/// An event in an op graph: an ID and the parents it was made against.
///
/// A trait rather than a concrete type so that [`causal_order`] serves text
/// and tree events alike.
pub trait Event {
    /// The event's ID.
    fn id(&self) -> OpId;
    /// The parents that order this event (for text: `text_parents` only;
    /// `auth_deps` never order replay).
    fn parents(&self) -> &Frontier;
}

impl Event for TextEvent {
    fn id(&self) -> OpId {
        self.id
    }
    fn parents(&self) -> &Frontier {
        &self.text_parents
    }
}

impl Event for TreeEvent {
    fn id(&self) -> OpId {
        self.id
    }
    fn parents(&self) -> &Frontier {
        &self.parents
    }
}

/// Orders `events` so that every event comes after all of its parents.
/// Among events whose parents are all placed, the smallest ID goes first, so
/// the result depends only on the set, not on the input order.
///
/// Errors: [`ReplayError::DuplicateEvent`] for a repeated ID,
/// [`ReplayError::MissingParent`] for a parent outside the set, and
/// [`ReplayError::Cycle`] if no order exists.
///
/// Kahn's algorithm over ordered maps: O((n + e) log n) for n events and
/// e parent links. The result borrows from `events`, so no event is cloned.
pub fn causal_order<E: Event>(events: &[E]) -> Result<Vec<&E>, ReplayError> {
    let mut by_id: BTreeMap<OpId, &E> = BTreeMap::new();
    for event in events {
        if by_id.insert(event.id(), event).is_some() {
            return Err(ReplayError::DuplicateEvent(event.id()));
        }
    }

    // Invariant: `waiting[id]` is the number of parents of `id` not yet
    // placed; `children[p]` lists the events naming `p` as a parent.
    let mut waiting: BTreeMap<OpId, usize> = BTreeMap::new();
    let mut children: BTreeMap<OpId, Vec<OpId>> = BTreeMap::new();
    for (&id, event) in &by_id {
        for parent in event.parents().iter() {
            if !by_id.contains_key(parent) {
                return Err(ReplayError::MissingParent {
                    event: id,
                    parent: *parent,
                });
            }
            children.entry(*parent).or_default().push(id);
        }
        waiting.insert(id, event.parents().len());
    }

    let mut ready: BTreeSet<OpId> = waiting
        .iter()
        .filter(|&(_, &n)| n == 0)
        .map(|(&id, _)| id)
        .collect();
    let mut order = Vec::with_capacity(by_id.len());
    while let Some(id) = ready.pop_first() {
        order.push(by_id[&id]);
        for child in children.get(&id).into_iter().flatten() {
            let n = waiting.get_mut(child).expect("every child is an event");
            *n -= 1;
            if *n == 0 {
                ready.insert(*child);
            }
        }
    }

    if order.len() == by_id.len() {
        Ok(order)
    } else {
        Err(ReplayError::Cycle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{ActorId, IntentId, TextOp};

    fn ev(id: u64, parents: &[u64]) -> TextEvent {
        TextEvent {
            id: OpId::from_u64(id),
            author: ActorId::from_u64(1),
            intent: IntentId::from_u64(id),
            text_parents: parents.iter().map(|&p| OpId::from_u64(p)).collect(),
            auth_deps: Frontier::root(),
            op: TextOp::Insert {
                pos: 0,
                text: "x".into(),
            },
        }
    }

    fn ids(order: &[&TextEvent]) -> Vec<u64> {
        order
            .iter()
            .map(|e| u64::from_be_bytes(e.id.0[24..].try_into().unwrap()))
            .collect()
    }

    #[test]
    fn orders_parents_first_and_ignores_input_order() {
        let a = [ev(3, &[1]), ev(1, &[]), ev(2, &[1]), ev(4, &[2, 3])];
        let mut b = a.clone();
        b.reverse();
        assert_eq!(ids(&causal_order(&a).unwrap()), vec![1, 2, 3, 4]);
        assert_eq!(ids(&causal_order(&b).unwrap()), vec![1, 2, 3, 4]);
    }

    #[test]
    fn rejects_missing_parent_duplicate_and_cycle() {
        assert_eq!(
            causal_order(&[ev(2, &[1])]).unwrap_err(),
            ReplayError::MissingParent {
                event: OpId::from_u64(2),
                parent: OpId::from_u64(1)
            }
        );
        assert_eq!(
            causal_order(&[ev(1, &[]), ev(1, &[])]).unwrap_err(),
            ReplayError::DuplicateEvent(OpId::from_u64(1))
        );
        assert_eq!(
            causal_order(&[ev(1, &[2]), ev(2, &[1])]).unwrap_err(),
            ReplayError::Cycle
        );
    }
}
