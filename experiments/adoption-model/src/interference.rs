//! The interference detector (DESIGN.md §5.1): did something that the signer
//! of an approving op did not see touch what they approved? It reads signed
//! facts only.

use crate::judge::{Fault, Shown};
use crate::op::{CharId, Dag, Ix, Kind, MAIN, Node, Set};
use crate::review::Review;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Alarm {
    Text(Dag),
    Node(Node),
}

/// One change of a text: between two characters that stay, some go and some
/// come. `None` is an end of the document.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hunk {
    pub left: Option<CharId>,
    pub deleted: Vec<CharId>,
    pub inserted: Vec<CharId>,
    pub right: Option<CharId>,
}

/// The hunks from `old` to `new`. Characters in both have the same order in
/// both (P1(c)).
pub fn hunks(old: &[CharId], new: &[CharId]) -> Vec<Hunk> {
    let mut found = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut left = None;
    loop {
        let deleted: Vec<CharId> = old[i..]
            .iter()
            .copied()
            .take_while(|c| !new.contains(c))
            .collect();
        let inserted: Vec<CharId> = new[j..]
            .iter()
            .copied()
            .take_while(|c| !old.contains(c))
            .collect();
        i += deleted.len();
        j += inserted.len();
        let right = old.get(i).copied();
        if !deleted.is_empty() || !inserted.is_empty() {
            found.push(Hunk {
                left,
                deleted,
                inserted,
                right,
            });
        }
        if right.is_none() {
            return found;
        }
        left = right;
        i += 1;
        j += 1;
    }
}

/// `W` of DESIGN.md §5.1: what of `v` is neither in `batch` nor after it.
pub fn beside(review: &Review, batch: Set, v: Set) -> Set {
    v.filter(|o| !review.h.past_plus(o).meets(batch))
}

/// The alarms for the approving op `z` at `v`.
pub fn alarms(review: &Review, z: Ix, v: Set) -> Vec<Alarm> {
    if !review.design.has_detectors() {
        return Vec::new();
    }
    let h = review.h;
    let may_scatter = h.has_fault(Fault::RunsMayScatter);
    let batch = review.batch(z);
    let w = beside(review, batch, v);
    let before = h.main(h.past(z) - batch);
    let shown = h.main(h.past_plus(z));
    let set_aside = if h.has_fault(Fault::OwnOpsSetAside) {
        review.newly_adopted(z)
    } else {
        Set::EMPTY
    };
    let others = h.shown(h.view(w, MAIN) - set_aside);
    let mut found = Vec::new();
    let empty = Vec::new();
    for (&dag, new) in &shown.text {
        let old = before.text.get(&dag).unwrap_or(&empty);
        let mut current = others.text.get(&dag).unwrap_or(&empty).clone();
        current.retain(|c| old.contains(c) || !new.contains(c));
        let hunks = hunks(old, new);
        if hunks
            .iter()
            .any(|hunk| !fits(hunk, &current, may_scatter) || is_touched(review, z, w, dag, hunk))
        {
            found.push(Alarm::Text(dag));
        }
    }
    found.extend(node_alarms(review, w | batch, &before, &shown, &others));
    found.dedup();
    found
}

/// S2 §2.2's rule: a deleted run is still visible, consecutive and in order,
/// and an insertion's neighbours are still adjacent.
fn fits(hunk: &Hunk, current: &[CharId], may_scatter: bool) -> bool {
    let place = |c: CharId| current.iter().position(|&o| o == c);
    if let Some(&first) = hunk.deleted.first() {
        if may_scatter {
            return hunk.deleted.iter().all(|&c| place(c).is_some());
        }
        return place(first).is_some_and(|at| current[at..].starts_with(&hunk.deleted));
    }
    let after_left = match hunk.left {
        Some(c) => place(c).map(|at| at + 1),
        None => Some(0),
    };
    let right = match hunk.right {
        Some(c) => place(c),
        None => Some(current.len()),
    };
    after_left.is_some() && after_left == right
}

/// Whether an effective op of `MAIN` that was not there for `z` targets,
/// covers or cancels an op behind the hunk. The signer of `z` may have known
/// it on the proposal, where it had no effect on `MAIN` yet.
fn is_touched(review: &Review, z: Ix, w: Set, dag: Dag, hunk: &Hunk) -> bool {
    let h = review.h;
    let batch = review.batch(z);
    let approved = h.in_dag(h.view(h.past_plus(z), MAIN), dag);
    let deletes = |d: Ix| h.targets(d).iter().any(|c| hunk.deleted.contains(c));
    let inserts = |i: Ix| hunk.inserted.iter().any(|c| c.op == i);
    let new = approved - h.view(h.past(z) - batch, MAIN);
    let behind =
        approved.filter(|o| deletes(o) || inserts(o) || h.op(o).is_control() && new.has(o));
    let view = h.view(w | batch, MAIN);
    let state = h.state(view);
    let known = if h.has_fault(Fault::KnownOpsUnnoticed) {
        h.past(z)
    } else {
        approved
    };
    let new_to_z = h.in_dag(view, dag).filter(|o| {
        w.has(o)
            && !known.has(o)
            && !state.undone.has(o)
            && (!h.op(o).is_control() || state.effective.has(o))
    });
    new_to_z.iter().any(|o| match &h.op(o).kind {
        Kind::Delete { .. } => h.targets(o).iter().any(|c| hunk.inserted.contains(c)),
        Kind::Undo { .. } => h.covers_in(o, view).meets(behind),
        Kind::Revert { targets } => targets.meets(behind),
        Kind::Decline { pieces } => pieces.iter().any(|p| behind.has(p.op)),
        _ => false,
    })
}

fn node_alarms(
    review: &Review,
    v: Set,
    before: &Shown,
    shown: &Shown,
    others: &Shown,
) -> Vec<Alarm> {
    let after = review.h.main(v).tree;
    let mut found = Vec::new();
    let is_placed = |n: &Node| shown.tree.get(n) != before.tree.get(n);
    for (&node, entry) in shown.tree.iter().filter(|(n, _)| is_placed(n)) {
        // The node's old entry, and its new parent with the ancestors.
        let mut moved = others.tree.get(&node) != before.tree.get(&node);
        let mut at = entry.parent;
        while let Some(old) = before.tree.get(&at) {
            moved |= others.tree.get(&at) != Some(old);
            at = old.parent;
        }
        if moved || after.get(&node) != Some(entry) {
            found.push(Alarm::Node(node));
        }
    }
    let elsewhere = after.iter().filter(|(n, _)| !is_placed(n));
    let changed = elsewhere.filter(|(n, entry)| others.tree.get(n) != Some(entry));
    found.extend(changed.map(|(&n, _)| Alarm::Node(n)));
    let gone = others
        .tree
        .keys()
        .filter(|n| !is_placed(n) && !after.contains_key(n));
    found.extend(gone.map(|&n| Alarm::Node(n)));
    found
}
