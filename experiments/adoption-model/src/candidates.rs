//! The review commands of the candidates (DESIGN.md §3). C1, C2 and C4 share
//! the receipt and differ in how a part is declined and restored. C3 writes
//! copies instead.

use crate::commands::{
    agents, choice, decline_by_edits, delete_runs, keys_of, proposal, receipt, write_undos,
};
use crate::copies;
use crate::judge::{Fault, Reject};
use crate::op::{Actor, Adopts, Branch, CharId, Dag, Ix, Kind, MAIN, Piece, Set};
use crate::review::{Design, Status};
use crate::trace::{Draft, Purpose, Role, Trace, Want, Writer};
use std::collections::{BTreeMap, BTreeSet};

// ---- Whole commands ----

/// Declines `refuse` on the proposal, without a receipt.
pub fn decline(
    t: &mut Trace,
    design: Design,
    reviewer: Actor,
    known: Set,
    source: Branch,
    refuse: &[Piece],
) -> Result<Set, Reject> {
    t.command(reviewer, known, Purpose::Other, |t, w| {
        write_declines(t, w, design, source, refuse)
    })
}

/// Cancels the live declines of `pieces`: all of them, or only one's own.
pub fn restore(
    t: &mut Trace,
    design: Design,
    reviewer: Actor,
    known: Set,
    source: Branch,
    pieces: &[Piece],
    own: bool,
) -> Result<Set, Reject> {
    t.command(reviewer, known, Purpose::Other, |t, w| {
        if design == Design::C3 {
            // As in the other designs, only what is declined comes back.
            let review = t.review(design);
            let is_declined = |p: &Piece| matches!(review.status(*p, w.known), Status::Declined(_));
            let declined: Vec<Piece> = pieces.iter().copied().filter(is_declined).collect();
            return copies::copy(t, w, source, &declined);
        }
        let pick = if own { Pick::Own } else { Pick::Named };
        let found = live_declines(t, w, design, source, pieces, pick);
        cancel(t, w, found)
    })
}

/// Undoes, on `MAIN`, what the approving op `z` brought there.
pub fn undo_adoption(t: &mut Trace, actor: Actor, known: Set, z: Ix) -> Result<Set, Reject> {
    let brought = if t.h.has_copies() {
        t.h.keyed(t.h.view(known, MAIN), t.h.op(z).key())
    } else {
        t.h.adopted(z) - t.h.view(t.h.past(z), MAIN)
    };
    let brought = brought.filter(|i| t.h.op(i).is_primary());
    undo(t, actor, known, brought)
}

/// Undoes, on `MAIN`, the intents of the primary ops `ops`.
pub fn undo(t: &mut Trace, actor: Actor, known: Set, ops: Set) -> Result<Set, Reject> {
    t.command(actor, known, Purpose::Other, |t, w| {
        let keys = keys_of(t, ops);
        write_undos(t, w, MAIN, keys)
    })
}

/// Cancels the control ops `undos`.
pub fn redo(t: &mut Trace, actor: Actor, known: Set, undos: Set) -> Result<Set, Reject> {
    t.command(actor, known, Purpose::Other, |t, w| {
        let dags: BTreeSet<Dag> = undos.iter().map(|i| t.h.op(i).dag).collect();
        for dag in dags {
            let targets = t.h.in_dag(undos, dag);
            t.write(
                w,
                Draft::new(MAIN, dag, Role::Control, Kind::Revert { targets }),
            )?;
        }
        Ok(())
    })
}

/// The author undoes, on the proposal, their newest intent there.
pub fn withdraw(t: &mut Trace, author: Actor, known: Set, source: Branch) -> Result<Set, Reject> {
    t.command(author, known, Purpose::Other, |t, w| {
        let view = t.h.view(known, source);
        let own = |i: Ix| {
            let op = t.h.op(i);
            op.author == author && op.branch == source && op.is_primary()
        };
        let state = t.h.state(view);
        let withdrawn = |i: Ix| {
            let mut undos = state.effective.iter();
            undos.any(|u| t.h.op(u).author == author && t.h.covers(u).has(i))
        };
        let open = view.filter(|i| own(i) && !withdrawn(i));
        let Some(newest) = open.iter().map(|i| t.h.op(i).intent).max() else {
            return Err(Reject::EmptyUndo);
        };
        let keys = keys_of(t, open.filter(|i| t.h.op(i).intent == newest));
        write_undos(t, w, source, keys)
    })
}

// ---- Steps ----

/// The pieces that `MAIN` refuses and `source` no longer does: someone
/// cancelled a decline on the proposal and did not know that it was adopted.
/// Without a new decline an adoption would take the cancellation along.
pub(crate) fn reopened(t: &Trace, design: Design, known: Set, source: Branch) -> Vec<Piece> {
    let (on_source, on_main) = (t.h.view(known, source), t.h.view(known, MAIN));
    let review = t.review(design);
    let seen = agents(t, proposal(t, known, source));
    let pieces = seen.iter().flat_map(|i| review.pieces(i));
    let is_refused = |p, view| is_refused_in(t, design, p, view);
    pieces
        .filter(|&p| is_refused(p, on_main) && !is_refused(p, on_source))
        .collect()
}

/// Adopts what is pending, after declining `refuse`. What `MAIN` declines
/// stays declined.
pub(crate) fn adopt(
    t: &mut Trace,
    w: &mut Writer,
    design: Design,
    source: Branch,
    refuse: &[Piece],
) -> Result<(), Reject> {
    if design == Design::C3 {
        return copies::adopt(t, w, source, refuse);
    }
    let review = t.review(design);
    let views = [t.h.view(w.known, source), t.h.view(w.known, MAIN)];
    let seen = agents(t, proposal(t, w.known, source));
    let pieces = seen.iter().flat_map(|i| review.pieces(i));
    let is_refused = |p: &Piece| {
        refuse.contains(p) || views.iter().any(|&view| is_refused_in(t, design, *p, view))
    };
    let refused: Vec<Piece> = pieces.filter(is_refused).collect();
    let mut declines = refuse.to_vec();
    let again = reopened(t, design, w.known, source);
    declines.extend(again.into_iter().filter(|p| !refuse.contains(p)));
    write_declines(t, w, design, source, &declines)?;
    sign_receipt(t, w, design, source, &refused, &[])
}

pub(crate) fn merge_in_full(
    t: &mut Trace,
    w: &mut Writer,
    design: Design,
    source: Branch,
) -> Result<(), Reject> {
    if design == Design::C3 {
        return copies::merge_in_full(t, w, source);
    }
    let review = t.review(design);
    // A `Revert` on the proposal stays: it can be a reviewer's refusal of an
    // `Undo`, and as well a second author's redo of it. A `Decline` of one
    // could only be the first.
    let seen = agents(t, proposal(t, w.known, source));
    let is_told = t.h.has_fault(Fault::DeclinesOfControlOps);
    let (all, controls): (Vec<Piece>, Vec<Piece>) = seen
        .iter()
        .flat_map(|i| review.pieces(i))
        .partition(|p| t.h.op(p.op).is_primary() || is_told);
    let mut on_source = live_declines(t, w, design, source, &all, Pick::All);
    on_source.retain(|(at, _), _| *at == source);
    // The receipt lies between the two. It takes along the cancellations on
    // the proposal, others' included. And no decline on `MAIN` goes before
    // the receipt is there: in between, `MAIN` would show text that the
    // command as a whole does not show.
    cancel(t, w, on_source)?;
    let review = t.review(design);
    let view = t.h.view(w.known, source);
    let still_declined = |p: &Piece| review.is_declined_in(*p, view);
    let later: Vec<Piece> = all.iter().copied().filter(still_declined).collect();
    let refused: Vec<Piece> = controls.into_iter().filter(still_declined).collect();
    let intent = w.intent;
    sign_receipt(t, w, design, source, &refused, &later)?;
    w.intent = intent;
    let on_main = live_declines(t, w, design, source, &all, Pick::All);
    cancel(t, w, on_main)
}

/// A receipt for everything on the proposal, if something there is pending.
/// `refused` is what the reviewer does not want. On `later` a following op of
/// the command decides.
fn sign_receipt(
    t: &mut Trace,
    w: &mut Writer,
    design: Design,
    source: Branch,
    refused: &[Piece],
    later: &[Piece],
) -> Result<(), Reject> {
    let on_source = proposal(t, w.known, source);
    if on_source.within(t.h.view(w.known, MAIN)) {
        return Ok(());
    }
    // The receipt is no part of a decline, nor of a restore.
    w.intent = t.fresh_intent();
    let mut choice = choice(t, design, w.known, source, &|p| refused.contains(&p));
    choice.retain(|(p, _)| !later.contains(p));
    let frontier = Adopts::Frontier(t.h.heads(on_source));
    receipt(t, w, source, frontier, Vec::new(), choice)?;
    Ok(())
}

/// The pieces of `refuse` by part, each part as its reviewer sees it.
fn by_part(t: &Trace, refuse: &[Piece]) -> Vec<Vec<Piece>> {
    let mut rest: BTreeSet<Piece> = refuse.iter().copied().collect();
    let mut found = Vec::new();
    for part in t.parts() {
        let group: Vec<Piece> = part.iter().copied().filter(|p| rest.remove(p)).collect();
        if !group.is_empty() {
            found.push(group);
        }
    }
    if !rest.is_empty() {
        found.push(rest.into_iter().collect());
    }
    found
}

fn write_declines(
    t: &mut Trace,
    w: &mut Writer,
    design: Design,
    source: Branch,
    refuse: &[Piece],
) -> Result<(), Reject> {
    let review = t.review(design);
    let view = t.h.view(w.known, source);
    let open = refuse.iter().filter(|p| !review.is_declined_in(**p, view));
    let refuse: Vec<Piece> = open.copied().collect();
    let mut undone_keys = BTreeSet::new();
    for group in by_part(t, &refuse) {
        w.intent = t.fresh_intent();
        match design {
            Design::C1 => {
                let review = t.review(design);
                let is_whole = |p: &Piece| review.pieces(p.op).all(|q| refuse.contains(&q));
                let (whole, rest): (Vec<Piece>, Vec<Piece>) =
                    group.iter().partition(|p| is_whole(p));
                write_decline_ops(t, w, source, &whole)?;
                decline_by_hand(t, w, source, &rest)?;
            }
            Design::C1Ranges | Design::C1Guarded => write_decline_ops(t, w, source, &group)?,
            Design::C2 => decline_by_edits(t, w, source, &group)?,
            Design::C4 => {
                // Whole intents by `Undo`, the rest by edits.
                let refused_whole = |t: &Trace, i: Ix| {
                    let op = t.h.op(i);
                    let same = |o: Ix| t.h.op(o).key() == op.key() && t.h.op(o).dag == op.dag;
                    let ops = view.filter(|o| t.h.op(o).is_primary() && same(o));
                    let mut pieces = ops.iter().flat_map(|o| t.review(design).pieces(o));
                    pieces.all(|p| refuse.contains(&p))
                };
                let whole = |t: &Trace, p: &Piece| refused_whole(t, p.op);
                let ops: Set = group.iter().filter(|p| whole(t, p)).map(|p| p.op).collect();
                let mut keys = keys_of(t, ops);
                keys.retain(|k| undone_keys.insert(*k));
                for (dag, key) in keys {
                    t.write(w, Draft::new(source, dag, Role::Review, Kind::Undo { key }))?;
                }
                let rest: Vec<Piece> = group.iter().filter(|p| !whole(t, p)).copied().collect();
                decline_by_edits(t, w, source, &rest)?;
            }
            Design::R1 | Design::R2 | Design::C3 => unreachable!("a decline is part of adopting"),
        }
    }
    Ok(())
}

/// Per graph, one `Decline`, and one v1 `Revert` for the control ops.
fn write_decline_ops(
    t: &mut Trace,
    w: &mut Writer,
    source: Branch,
    refuse: &[Piece],
) -> Result<(), Reject> {
    let mut by_dag: BTreeMap<Dag, Vec<Piece>> = BTreeMap::new();
    for p in refuse {
        by_dag.entry(t.h.op(p.op).dag).or_default().push(*p);
    }
    for (dag, mut pieces) in by_dag {
        pieces.sort_unstable();
        let is_named = |t: &Trace, p: &Piece| {
            t.h.op(p.op).is_primary() || t.h.has_fault(Fault::DeclinesOfControlOps)
        };
        let targets = pieces.iter().filter(|p| !is_named(t, p)).map(|p| p.op);
        let targets: Set = targets.collect();
        pieces.retain(|p| is_named(t, p));
        let kinds = [
            (!pieces.is_empty()).then_some(Kind::Decline { pieces }),
            (!targets.is_empty()).then_some(Kind::Revert { targets }),
        ];
        for kind in kinds.into_iter().flatten() {
            t.write(w, Draft::new(source, dag, Role::Review, kind))?;
        }
    }
    Ok(())
}

/// What is left when a decline names whole ops and the wish is smaller (the
/// audit's B1): refused text is deleted by the reviewer, and a delete is
/// declined whole, after which the reviewer deletes the wanted rest.
fn decline_by_hand(
    t: &mut Trace,
    w: &mut Writer,
    source: Branch,
    refuse: &[Piece],
) -> Result<(), Reject> {
    let ops: BTreeSet<Ix> = refuse.iter().map(|p| p.op).collect();
    for op in ops {
        let dag = t.h.op(op).dag;
        let is_refused = |k: usize| refuse.contains(&Piece { op, k });
        let targets = t.h.targets(op).to_vec();
        if targets.is_empty() {
            let refused = |c: CharId| c.op == op && is_refused(c.k);
            delete_runs(t, w, source, dag, Role::Review, &refused)?;
        } else {
            let pieces: Vec<Piece> = (0..targets.len()).map(|k| Piece { op, k }).collect();
            write_decline_ops(t, w, source, &pieces)?;
            let at = |c| targets.iter().position(|&target| target == c);
            let wanted = |c| at(c).is_some_and(|k| !is_refused(k));
            delete_runs(t, w, source, dag, Role::Review, &wanted)?;
        }
    }
    Ok(())
}

/// Which declines a restore cancels.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    /// All that signed facts show: merge in full.
    All,
    /// All of the parts that the person names.
    Named,
    /// Of those, the person's own.
    Own,
}

/// The effective edits in `view` that a reviewer made to be rid of `p`, and
/// that no signed fact ties to it: a retyped character in C2, a delete in
/// C1.
fn by_hand(t: &Trace, p: Piece, view: Set) -> Set {
    let undone = t.h.state(view).undone;
    let target = t.h.targets(p.op).get(p.k).map(|&c| t.label(c));
    let is_of_p = |c: &CharId| (c.op, c.k) == (p.op, p.k);
    (view - undone).filter(|i| {
        t.role(i) == Role::Review
            && (t.h.targets(i).iter().any(is_of_p)
                || target.is_some_and(|l| t.h.chars(i).any(|c| t.label(c) == l)))
    })
}

/// Whether a reviewer who reads `view` sees that `p` was refused. Signed
/// facts miss a retyped character, and in C1 they also name the wanted rest
/// of a delete, which the reviewer deletes again.
pub(crate) fn is_refused_in(t: &Trace, design: Design, p: Piece, view: Set) -> bool {
    let undone = t.h.state(view).undone;
    let is_deleted_again = t.h.targets(p.op).get(p.k).is_some_and(|c| {
        let mut edits = (view - undone)
            .iter()
            .filter(|&i| t.role(i) == Role::Review);
        edits.any(|i| t.h.targets(i).contains(c))
    });
    let is_declined = t.review(design).is_declined_in(p, view);
    (is_declined || !by_hand(t, p, view).is_empty()) && !is_deleted_again
}

/// Per branch and graph: the declines to cancel, and what that restores.
type Declines = BTreeMap<(Branch, Dag), (Set, Vec<Piece>)>;

/// The live declines of `pieces`, on `MAIN` if they are there already and
/// otherwise on the proposal.
fn live_declines(
    t: &Trace,
    w: &Writer,
    design: Design,
    source: Branch,
    pieces: &[Piece],
    pick: Pick,
) -> Declines {
    let main = t.h.view(w.known, MAIN);
    let branch = t.h.view(w.known, source);
    let review = t.review(design);
    let mut found = Declines::new();
    for &p in pieces {
        let mut live = review.live_declines(p, main) | (review.live_declines(p, branch) - main);
        if pick != Pick::All {
            // Whoever names a part finds the edits by hand in the history.
            live |= by_hand(t, p, main) | (by_hand(t, p, branch) - main);
        }
        let mine = live.filter(|d| pick != Pick::Own || t.h.op(d).author == w.author);
        // A decline that is only on the proposal hides nothing on `MAIN`.
        let is_back = (live & main).within(mine);
        for d in mine.iter() {
            let at = if main.has(d) { MAIN } else { source };
            let entry = found.entry((at, t.h.op(d).dag)).or_default();
            entry.0 = entry.0.with(d);
            if is_back && !entry.1.contains(&p) {
                entry.1.push(p);
            }
        }
    }
    found
}

fn cancel(t: &mut Trace, w: &mut Writer, found: Declines) -> Result<(), Reject> {
    for ((at, dag), (declines, restored)) in found {
        let keep = |on_main: bool| -> Vec<(Piece, Want)> {
            let pieces = restored.iter().filter(|_| on_main);
            pieces.map(|&p| (p, Want::Keep)).collect()
        };
        let targets = declines.filter(|d| t.h.op(d).is_control());
        if !targets.is_empty() {
            let mut draft = Draft::new(at, dag, Role::Control, Kind::Revert { targets });
            draft.choice = keep(at == MAIN);
            t.write(w, draft)?;
        }
        for (_, key) in keys_of(t, declines - targets) {
            let mut draft = Draft::new(at, dag, Role::Control, Kind::Undo { key });
            draft.choice = keep(at == MAIN);
            t.write(w, draft)?;
        }
    }
    Ok(())
}
