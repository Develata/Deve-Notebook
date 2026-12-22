//! Rules that would close the gap in the `ADOPT` rule of DESIGN.md §3 that
//! P8(b) shows: an op with an undo right alone brings proposal content onto
//! `MAIN` that no approver saw there. None of them is part of a candidate.
//! Each reads signed facts in the past of one op only.
//!
//! *Proposal content* is what an op on a proposal, or a copy, wrote.

use crate::judge::History;
use crate::op::{Ix, Kind, MAIN, Set};
use crate::rights::Caps;

fn is_proposals(h: &History, i: Ix) -> bool {
    h.op(i).branch != MAIN || h.op(i).link.is_some()
}

/// What an `Undo` on `MAIN` covers of proposals, and the test for proposal
/// content of an intent that is neither undone in the past of `o` nor by
/// `o`.
fn undone_by(h: &History, o: Ix) -> Option<(Set, Set)> {
    if h.op(o).branch != MAIN || !matches!(h.op(o).kind, Kind::Undo { .. }) {
        return None;
    }
    let view = h.view(h.past(o), MAIN);
    let covers = h.covers(o);
    let gone = h.state(view).undone | covers;
    let of_proposals = |s: Set| s.filter(|i| is_proposals(h, i));
    Some((of_proposals(covers), of_proposals(view - gone)))
}

/// An `Undo` on `MAIN` of a proposal's `Delete` of proposal text that is
/// itself not undone.
pub fn uncovers_text(h: &History, o: Ix) -> bool {
    undone_by(h, o).is_some_and(|(covered, stays)| {
        let mut targets = covered.iter().flat_map(|d| h.targets(d));
        targets.any(|c| stays.has(c.op))
    })
}

/// An `Undo` on `MAIN` of a proposal's `Move` of a node that another
/// proposal `Move`, itself not undone, also places.
pub fn uncovers_place(h: &History, o: Ix) -> bool {
    undone_by(h, o).is_some_and(|(covered, stays)| {
        let places = |m: Ix| stays.iter().any(|i| h.child(i) == h.child(m));
        covered.iter().any(|m| h.child(m).is_some() && places(m))
    })
}

fn undoes_a_proposal(h: &History, u: Ix) -> Set {
    match h.op(u).kind {
        Kind::Undo { .. } if h.op(u).branch == MAIN => h.covers(u).filter(|i| is_proposals(h, i)),
        _ => Set::EMPTY,
    }
}

/// A `Revert` on `MAIN` of an `Undo` of a proposal's op: every redo.
pub fn redoes(h: &History, o: Ix) -> bool {
    match &h.op(o).kind {
        Kind::Revert { targets } if h.op(o).branch == MAIN => {
            targets.iter().any(|u| !undoes_a_proposal(h, u).is_empty())
        }
        _ => false,
    }
}

/// Only the redos of an `Undo` `u` after which someone restored a declined
/// part of what `u` covers: a control op on `MAIN` that needs `ADOPT`, is in
/// the past of `o` and not of `u`, and reaches a decline of an op that `u`
/// covers.
pub fn redoes_more(h: &History, o: Ix) -> bool {
    let Kind::Revert { targets } = &h.op(o).kind else {
        return false;
    };
    // A `Decline` reaches what it names. A decline edit is reached itself.
    let declined = |z: Ix| {
        h.reach(z)
            .iter()
            .fold(h.reach(z), |s, d| s | h.refused_by(d))
    };
    let is_restore = |z: Ix| h.op(z).is_control() && h.needs(z).covers(Caps::ADOPT);
    let restored = |u: Ix| {
        let covered = undoes_a_proposal(h, u);
        let since = h.past(o) - h.past_plus(u);
        since
            .iter()
            .any(|z| is_restore(z) && declined(z).meets(covered))
    };
    h.op(o).branch == MAIN && targets.iter().any(restored)
}
