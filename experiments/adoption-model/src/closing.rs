//! Rules that close the gap in the `ADOPT` rule of DESIGN.md §3 that P8(b)
//! shows: an op with an undo right alone brings proposal content onto `MAIN`
//! that no approver saw there. Each reads signed facts in the past of one op
//! only.
//!
//! [`uncovered`] is the rule of the design `C1ru` (DESIGN.md §8). The others
//! were tried and are kept for comparison (`tests/closing_rules.rs`).

use crate::judge::History;
use crate::op::{CharId, Dag, Ix, Kind, MAIN, Piece, Set};
use crate::review::Review;
use crate::rights::Caps;
use std::collections::BTreeSet;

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

/// The visible characters of proposals at `v` on `MAIN` that their proposal
/// had deleted: a proposal's `Delete` of the character is undone at `v`, and
/// that target is not declined.
fn undeleted(h: &History, v: Set, dag: Dag) -> Vec<CharId> {
    let view = h.view(v, MAIN);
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
    let mut found = h.visible(view, dag);
    found.retain(|&c| is_proposals(h, c.op) && is_deleted(c));
    found
}

fn shows(h: &History, v: Set, c: CharId) -> bool {
    h.visible(h.view(v, MAIN), h.op(c.op).dag).contains(&c)
}

/// The text that the control op `o` on `MAIN` *uncovers*: the characters `c`
/// that a proposal wrote, such that
///
/// 1. `MAIN` shows `c` at `past⁺(o)`, and there a proposal's `Delete` of `c`
///    is undone and not declined;
/// 2. `MAIN` shows `c` neither at `past(o)` nor, for any `z` in the past of
///    `o`, at `past(z)` or `past⁺(z)`.
///
/// So `o` is the first op to show `c`. The rule: such an `o` needs `ADOPT`.
///
/// `past(z)` and not the text that `z` was written on: the parents of a
/// `Delete` can leave out what hides `c`, and then it names a character that
/// `MAIN` never showed.
pub fn uncovered(h: &History, o: Ix) -> Vec<CharId> {
    if !is_control_on_main(h, o) {
        return Vec::new();
    }
    let mut found = undeleted(h, h.past_plus(o), h.op(o).dag);
    found.retain(|&c| {
        let is_new = |z: Ix| !shows(h, h.past(z), c) && !shows(h, h.past_plus(z), c);
        !shows(h, h.past(o), c) && h.past(o).iter().all(is_new)
    });
    found
}

pub fn uncovers(h: &History, o: Ix) -> bool {
    !uncovered(h, o).is_empty()
}

// ---- The report ----

/// When an op `z` on `MAIN` clears the report of a character `c`. Each
/// wording asks that `MAIN` shows `c` right after `z`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clears {
    /// `z` needed `ADOPT`. The first wording. An op about something else, by
    /// someone who has `c` on `MAIN` already, clears it too.
    Needed,
    /// `z` needed `ADOPT`, and showed `c` or adopts its insert. Every later
    /// receipt for the same proposal does.
    NeededAndAdopts,
    /// `z` needed `ADOPT` and is about `c`. In C1r an undo needs no `ADOPT`,
    /// so nobody can sign for what an undo shows.
    NeededAndAbout,
    /// The signer of `z` held `ADOPT`, and `z` is about `c`. The one taken.
    HeldAndAbout,
}

/// `z` is *about* `c` iff it made `c` visible, so that `MAIN` does not show
/// `c` at `past(z)`, or it releases `c`: a receipt that brings a restore of
/// `c`, or an op that cancels what hid `c`.
fn is_about(review: &Review, z: Ix, c: CharId) -> bool {
    !shows(review.h, review.h.past(z), c) || review.releases(z, Piece { op: c.op, k: c.k })
}

fn clears(review: &Review, z: Ix, c: CharId, wording: Clears) -> bool {
    let h = review.h;
    let needed = || h.needs(z).covers(Caps::ADOPT);
    h.op(z).branch == MAIN
        && shows(h, h.past_plus(z), c)
        && match wording {
            Clears::Needed => needed(),
            Clears::NeededAndAdopts => {
                needed() && (!shows(h, h.past(z), c) || h.adopted(z).has(c.op))
            }
            Clears::NeededAndAbout => needed() && is_about(review, z, c),
            Clears::HeldAndAbout => {
                h.held(h.op(z).author, MAIN).covers(Caps::ADOPT) && is_about(review, z, c)
            }
        }
}

/// The uncover rule asked about a version instead of an op: the text on
/// `MAIN` at `v` that a proposal had deleted and that no op in `v` clears. No
/// rule that reads the past of one op can keep this empty, because two ops
/// that do not know each other can show it together. An engine can report it.
pub fn unapproved(review: &Review, v: Set) -> Vec<CharId> {
    unapproved_by(review, v, Clears::HeldAndAbout)
}

pub fn unapproved_by(review: &Review, v: Set, wording: Clears) -> Vec<CharId> {
    let dags: BTreeSet<Dag> = v.iter().map(|i| review.h.op(i).dag).collect();
    let texts = dags.into_iter().filter(|d| matches!(d, Dag::Text(_)));
    let mut found: Vec<CharId> = texts.flat_map(|d| undeleted(review.h, v, d)).collect();
    found.retain(|&c| !v.iter().any(|z| clears(review, z, c, wording)));
    found
}

// ---- Tried and not taken ----

/// The uncover rule without its deletes: a control op on `MAIN` brings up any
/// proposal text that no op with `ADOPT` showed. It also stops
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

/// The uncover rule, read on the proposal's own ops: after `o` they no longer
/// hide `c`, whatever else on `MAIN` does. It stops one of two cancellations
/// side by side. It also stops the undo of an adoption in which the agent
/// replaced a part while a reviewer declined it.
pub fn frees(h: &History, o: Ix) -> bool {
    if !is_control_on_main(h, o) {
        return false;
    }
    // Without the declines, and without what `MAIN` deletes.
    let own = |v: Set| -> Vec<CharId> {
        let view = h.view(v, MAIN);
        let state = h.state(view);
        let live = h.in_dag(view, h.op(o).dag) - state.undone;
        let deletes = |d: Ix| is_proposals(h, d) && !h.targets(d).is_empty();
        let hidden = |c: CharId| {
            let mut hiding = live.filter(deletes).iter();
            hiding.any(|d| h.targets(d).contains(&c))
        };
        let inserts = live.filter(|i| is_proposals(h, i));
        let chars = inserts.iter().flat_map(|i| h.chars(i));
        chars.filter(|&c| !hidden(c)).collect()
    };
    let (old, view) = (own(h.past(o)), h.view(h.past_plus(o), MAIN));
    let undone = h.state(view).undone;
    let was_deleted = |c: CharId| undone.iter().any(|d| h.targets(d).contains(&c));
    let is_new = |c: CharId| h.past(o).iter().all(|z| !shows(h, h.past_plus(z), c));
    let mut now = own(h.past_plus(o)).into_iter();
    now.any(|c| !old.contains(&c) && was_deleted(c) && is_new(c))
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
