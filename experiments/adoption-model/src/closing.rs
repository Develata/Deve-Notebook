//! Rules that close the gap in the `ADOPT` rule of DESIGN.md §3 that P8(b)
//! shows: an op with an undo right alone brings proposal content onto `MAIN`
//! that no approver saw there. Each reads signed facts in the past of one op
//! only.
//!
//! [`uncovered`] is the rule of the design `C1ru` (DESIGN.md §8). The others
//! were tried and are kept for comparison (`tests/closing_rules.rs`).

use crate::judge::History;
use crate::op::{CharId, Ix, Kind, MAIN, Piece, Set};
use crate::rights::Caps;

/// Whether a proposal wrote `i`, itself or through a copy.
fn is_proposals(h: &History, i: Ix) -> bool {
    h.op(i).branch != MAIN || h.op(i).link.is_some()
}

fn is_control_on_main(h: &History, o: Ix) -> bool {
    h.op(o).branch == MAIN && h.op(o).is_control()
}

/// The ops in the past of `o` that needed `ADOPT`.
fn approving(h: &History, o: Ix) -> Set {
    h.past(o).filter(|z| h.needs(z).covers(Caps::ADOPT))
}

// ---- The uncover rule ----

/// The text that the control op `o` on `MAIN` *uncovers*: the characters `c`
/// that a proposal wrote, such that
///
/// 1. `MAIN` shows `c` at `past⁺(o)` and not at `past(o)`;
/// 2. a proposal's `Delete` of `c` is undone at `past⁺(o)` and not declined;
/// 3. `MAIN` shows `c` at `past⁺(z)` for no `z` in the past of `o` that
///    needed `ADOPT`.
///
/// The rule: such an `o` needs `ADOPT`. Without 3, whoever may undo an
/// adoption could not do so where it brought a delete of text that was
/// adopted earlier.
pub fn uncovered(h: &History, o: Ix) -> Vec<CharId> {
    if !is_control_on_main(h, o) {
        return Vec::new();
    }
    let dag = h.op(o).dag;
    let view = h.view(h.past_plus(o), MAIN);
    let state = h.state(view);
    let deletes = |d: Ix| is_proposals(h, d) && !h.targets(d).is_empty();
    let undone = h.in_dag(state.undone, dag).filter(deletes);
    if undone.is_empty() {
        return Vec::new();
    }
    let is_deleted = |c: CharId| {
        undone.iter().any(|d| {
            let k = h.targets(d).iter().position(|&target| target == c);
            k.is_some_and(|k| !h.is_declined(Piece { op: d, k }, state))
        })
    };
    let shows = |v: Set, c: CharId| h.visible(h.view(v, MAIN), dag).contains(&c);
    let approving = approving(h, o);
    let mut found = h.visible(view, dag);
    found.retain(|&c| {
        is_proposals(h, c.op)
            && is_deleted(c)
            && !shows(h.past(o), c)
            && !approving.iter().any(|z| shows(h.past_plus(z), c))
    });
    found
}

pub fn uncovers(h: &History, o: Ix) -> bool {
    !uncovered(h, o).is_empty()
}

// ---- Tried and not taken ----

/// The uncover rule without its second condition: a control op on `MAIN`
/// brings up any proposal text that no op with `ADOPT` showed. It also stops
/// a redo that shows what an approver restored under the undo.
pub fn shows_unapproved(h: &History, o: Ix) -> bool {
    if !is_control_on_main(h, o) {
        return false;
    }
    let text = |v: Set| h.visible(h.view(v, MAIN), h.op(o).dag);
    let shown = approving(h, o).iter().flat_map(|z| text(h.past_plus(z)));
    let old: Vec<CharId> = shown.chain(text(h.past(o))).collect();
    let mut new = text(h.past_plus(o)).into_iter();
    new.any(|c| is_proposals(h, c.op) && !old.contains(&c))
}

/// An `Undo` on `MAIN` of a proposal's `Delete` of proposal text that is
/// itself not undone.
pub fn undoes_a_delete(h: &History, o: Ix) -> bool {
    if h.op(o).branch != MAIN || !matches!(h.op(o).kind, Kind::Undo { .. }) {
        return false;
    }
    let view = h.view(h.past(o), MAIN);
    let covers = h.covers(o);
    let stays = view - h.state(view).undone - covers;
    let mut deletes = covers.iter().filter(|&d| is_proposals(h, d));
    deletes.any(|d| {
        let mut targets = h.targets(d).iter();
        targets.any(|c| is_proposals(h, c.op) && stays.has(c.op))
    })
}

/// The proposals' moves that give their node its entry after `o` and not
/// before, and that no op with `ADOPT` showed. With each, whether a proposal
/// moves the node again later in the replay order and that move is undone.
fn freed_moves(h: &History, o: Ix) -> Vec<(Ix, bool)> {
    if !is_control_on_main(h, o) {
        return Vec::new();
    }
    let view = h.view(h.past_plus(o), MAIN);
    let state = h.state(view);
    let key = |m: Ix| (h.lamport(m), h.op(m).id);
    let hides = |x: Ix, m: Ix| {
        is_proposals(h, x)
            && h.child(x) == h.child(m)
            && key(x) > key(m)
            && !h.is_declined(Piece { op: x, k: 0 }, state)
    };
    let places = |v: Set, m: Ix| {
        let node = h.child(m).expect("a move");
        h.placed_by(h.view(v, MAIN), node) == Some(m)
    };
    let approving = approving(h, o);
    let moves = view.filter(|m| h.child(m).is_some() && is_proposals(h, m));
    let new = moves.filter(|m| {
        places(h.past_plus(o), m)
            && !places(h.past(o), m)
            && !approving.iter().any(|z| places(h.past_plus(z), m))
    });
    let is_hidden = |m: Ix| state.undone.iter().any(|x| hides(x, m));
    new.iter().map(|m| (m, is_hidden(m))).collect()
}

/// The uncover rule for places, with a later move of the same node in the
/// role of the delete.
pub fn uncovers_a_place(h: &History, o: Ix) -> bool {
    freed_moves(h, o).iter().any(|&(_, is_hidden)| is_hidden)
}

/// What that rule does not name: a move takes effect that no undone move of
/// its node hides. It was skipped as a cycle before.
pub fn frees_a_skipped_move(h: &History, o: Ix) -> bool {
    freed_moves(h, o).iter().any(|&(_, is_hidden)| !is_hidden)
}
