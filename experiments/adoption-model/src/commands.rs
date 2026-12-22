//! What people do, per design: adopt with some parts refused, merge in full,
//! undo the agent (DESIGN.md §3). Each command reads one version, `known`,
//! and writes all of its ops or none.

use crate::judge::{Entry, Reject, position};
use crate::op::{Actor, Adopts, Branch, CharId, Dag, Ix, Key, Kind, MAIN, Node, Receipt, Set};
use crate::review::{Design, Piece, Review};
use crate::trace::{Draft, Purpose, Role, Trace, Want, Writer};
use std::collections::BTreeSet;

pub const AGENT: Actor = Actor(1);
/// The person, who also reviews.
pub const P: Actor = Actor(2);
/// A second reviewer.
pub const Q: Actor = Actor(3);
/// The person's second device.
pub const D: Actor = Actor(4);

impl Trace {
    pub fn review(&self, design: Design) -> Review<'_> {
        Review { h: &self.h, design }
    }
}

/// Adopts what `known` holds of the proposal `source`, without `refuse`.
/// Parts that are declined already stay declined.
pub fn adopt(
    t: &mut Trace,
    design: Design,
    reviewer: Actor,
    known: Set,
    source: Branch,
    refuse: &[Piece],
) -> Result<Set, Reject> {
    t.atomically(|t| {
        let mut w = t.begin(reviewer, known, Purpose::Other);
        match design {
            Design::R1 => r1_adopt(t, &mut w, source, refuse)?,
            Design::R2 => r2_adopt(t, &mut w, source, refuse)?,
        }
        Ok(w.known - known)
    })
}

/// Restores every decline in `known` and adopts the rest.
pub fn merge_in_full(
    t: &mut Trace,
    design: Design,
    reviewer: Actor,
    known: Set,
    source: Branch,
) -> Result<Set, Reject> {
    t.atomically(|t| {
        let mut w = t.begin(reviewer, known, Purpose::Other);
        match design {
            // The r1 walk's step 3 adopts what is not on `MAIN` yet. Its
            // text gives no other rule.
            Design::R1 => r1_adopt(t, &mut w, source, &[])?,
            Design::R2 => r2_merge(t, &mut w, source)?,
        }
        Ok(w.known - known)
    })
}

/// Undoes, on `MAIN`, every op of the agent that `MAIN` holds: one `Undo`
/// per graph and intent, as one request.
pub fn undo_agent(t: &mut Trace, actor: Actor, known: Set) -> Result<Set, Reject> {
    t.atomically(|t| {
        let mut w = t.begin(actor, known, Purpose::UndoAgent);
        let view = t.h.view(known, MAIN);
        let active = view - t.h.state(view).undone;
        let by_agent = |i: Ix| t.h.op(i).is_primary() && t.h.op(i).author == AGENT;
        let ops = active.filter(by_agent);
        let keys: BTreeSet<(Dag, Key)> = ops
            .iter()
            .map(|i| (t.h.op(i).dag, t.h.op(i).key()))
            .collect();
        for (dag, key) in keys {
            let undo = Kind::Undo { key };
            t.write(&mut w, Draft::new(MAIN, dag, Role::Control, undo))?;
        }
        Ok(w.known - known)
    })
}

// ---- Shared steps ----

/// The text and tree ops of `known` that were written on `source`.
fn proposal(t: &Trace, known: Set, source: Branch) -> Set {
    known.filter(|i| t.h.op(i).branch == source && t.h.op(i).dag != Dag::Repo)
}

fn agents(t: &Trace, ops: Set) -> Set {
    ops.filter(|i| t.h.op(i).author == AGENT)
}

fn docs(t: &Trace, ops: Set) -> BTreeSet<Dag> {
    let dags = ops.iter().map(|i| t.h.op(i).dag);
    dags.filter(|d| matches!(d, Dag::Text(_))).collect()
}

/// Deletes the visible characters that `chosen` picks, one delete per run.
fn delete_runs(
    t: &mut Trace,
    w: &mut Writer,
    branch: Branch,
    dag: Dag,
    role: Role,
    chosen: &dyn Fn(CharId) -> bool,
) -> Result<Set, Reject> {
    let mut written = Set::EMPTY;
    loop {
        let visible = t.h.visible(t.h.view(w.known, branch), dag);
        let Some(end) = visible.iter().rposition(|&c| chosen(c)) else {
            return Ok(written);
        };
        let run = visible[..=end].iter().rev().take_while(|&&c| chosen(c));
        let len = run.count();
        let pos = end + 1 - len;
        let i = t.write(w, Draft::new(branch, dag, role, Kind::Delete { pos, len }))?;
        written = written.with(i);
    }
}

/// The visible position right after the nearest visible character to the
/// left of `c`, in the full order of `branch`.
fn place_beside(t: &Trace, known: Set, branch: Branch, dag: Dag, c: CharId) -> usize {
    let view = t.h.view(known, branch);
    let visible = t.h.visible(view, dag);
    let full = t.h.full_order(view, dag);
    let left = full[..position(&full, c)].iter().rev();
    let mut found = left.filter_map(|l| visible.iter().position(|v| v == l));
    found.next().map_or(0, |p| p + 1)
}

/// The entry that the node of the move `m` had before it, on its branch. A
/// node that `m` created goes to the trash.
fn entry_before(t: &Trace, m: Ix) -> Entry {
    let view = t.h.view(t.h.past(m), t.h.op(m).branch);
    let node = t.h.child(m).expect("a move");
    let before = t.h.tree(view).remove(&node);
    before.unwrap_or_else(|| Entry {
        parent: Node::Trash,
        name: t.h.tree(view.with(m))[&node].name.clone(),
    })
}

fn receipt(
    t: &mut Trace,
    w: &mut Writer,
    source: Branch,
    adopts: Adopts,
    generated: Vec<(Ix, Ix)>,
    choice: Vec<(Piece, Want)>,
) -> Result<Ix, Reject> {
    let body = Receipt {
        source,
        adopts,
        generated,
    };
    let mut draft = Draft::new(MAIN, Dag::Repo, Role::Control, Kind::Receipt(body));
    draft.choice = choice;
    t.write(w, draft)
}

/// What the reviewer wants of the agent's ops `seen`. Withdrawn parts are
/// left out: there is nothing to decide on.
fn choice(t: &Trace, seen: Set, view: Set, refused: &dyn Fn(Piece) -> bool) -> Vec<(Piece, Want)> {
    let undone = t.h.state(view).undone;
    let review = t.review(Design::R1); // Only its pieces are used.
    let pieces = (seen - undone).iter().flat_map(|i| review.pieces(i));
    pieces
        .map(|p| (p, if refused(p) { Want::Refuse } else { Want::Keep }))
        .collect()
}

// ---- r2 (`ffba41f8a`, §B.6) ----

fn r2_adopt(t: &mut Trace, w: &mut Writer, source: Branch, refuse: &[Piece]) -> Result<(), Reject> {
    let seen = agents(t, proposal(t, w.known, source));
    // Step 2: the edits, under the receipt's intent, that hide the parts
    // not adopted.
    for dag in docs(t, seen) {
        let refused = |c: CharId| refuse.contains(&Piece { op: c.op, k: c.k });
        delete_runs(t, w, source, dag, Role::Review, &refused)?;
        // No edit brings a deleted character back, so it is typed again.
        let lost: Vec<CharId> = refuse
            .iter()
            .filter(|p| t.h.op(p.op).dag == dag)
            .filter_map(|p| t.h.targets(p.op).get(p.k).copied())
            .collect();
        retype(t, w, source, dag, &lost)?;
    }
    let mut moved_back = BTreeSet::new();
    for p in refuse {
        if let Some(node) = t.h.child(p.op)
            && moved_back.insert(node)
        {
            let Entry { parent, name } = entry_before(t, p.op);
            let back = Kind::Move {
                child: Some(node),
                parent,
                name,
            };
            t.write(w, Draft::new(source, Dag::Tree, Role::Review, back))?;
        }
    }
    // Step 3: the receipt.
    let adopted = proposal(t, w.known, source);
    let view = t.h.view(w.known, source);
    let review = t.review(Design::R2);
    let refused = |p: Piece| refuse.contains(&p) || review.is_declined_in(p, view);
    let choice = choice(t, seen, view, &refused);
    receipt(t, w, source, Adopts::Listed(adopted), Vec::new(), choice)?;
    Ok(())
}

/// Types the hidden characters `lost` again, where they were.
fn retype(
    t: &mut Trace,
    w: &mut Writer,
    branch: Branch,
    dag: Dag,
    lost: &[CharId],
) -> Result<(), Reject> {
    let full = t.h.full_order(t.h.view(w.known, branch), dag);
    let mut lost: Vec<CharId> = full.into_iter().filter(|c| lost.contains(c)).collect();
    // Last first, so that the places of the others do not move. Characters
    // with one place go in one insert.
    while let Some(&last) = lost.last() {
        let pos = place_beside(t, w.known, branch, dag, last);
        let same = |c: &&CharId| place_beside(t, w.known, branch, dag, **c) == pos;
        let from = lost.len() - lost.iter().rev().take_while(same).count();
        let run = lost.split_off(from);
        let text = t.h.string(&run);
        let mut draft = Draft::new(branch, dag, Role::Review, Kind::Insert { pos, text });
        draft.labels = run.iter().map(|&c| t.label(c)).collect();
        t.write(w, draft)?;
    }
    Ok(())
}

fn r2_merge(t: &mut Trace, w: &mut Writer, source: Branch) -> Result<(), Reject> {
    let keep_all = |t: &Trace, w: &Writer| {
        let seen = agents(t, proposal(t, w.known, source));
        choice(t, seen, t.h.view(w.known, source), &|_| false)
    };
    // 1. "undo, on MAIN, the intent of every receipt from b in view"
    for r in t.h.receipts(w.known).iter() {
        if !matches!(&t.h.op(r).kind, Kind::Receipt(body) if body.source == source) {
            continue;
        }
        let key = t.h.op(r).key();
        let covered = t.h.keyed(t.h.view(w.known, MAIN), key);
        let mut dags: BTreeSet<Dag> = covered.iter().map(|i| t.h.op(i).dag).collect();
        if dags.is_empty() {
            // Nothing to cover. The command as written still says to undo.
            let adopted = t.h.adopted(r).iter().next().expect("a receipt adopts");
            dags.insert(t.h.op(adopted).dag);
        }
        for dag in dags {
            let mut draft = Draft::new(MAIN, dag, Role::Control, Kind::Undo { key });
            draft.choice = keep_all(t, w);
            t.write(w, draft)?;
        }
    }
    // 2. "adopt every op of b not yet visible on MAIN"
    let rest = proposal(t, w.known, source) - t.h.view(w.known, MAIN);
    if !rest.is_empty() {
        let choice = keep_all(t, w);
        receipt(t, w, source, Adopts::Listed(rest), Vec::new(), choice)?;
    }
    Ok(())
}

// ---- r1 (`bd9c99359`, §B.6) ----

fn r1_adopt(t: &mut Trace, w: &mut Writer, source: Branch, refuse: &[Piece]) -> Result<(), Reject> {
    let review = t.review(Design::R1);
    let on_main = t.h.view(w.known, MAIN);
    let seen = agents(t, proposal(t, w.known, source));
    let open = (proposal(t, w.known, source) - on_main)
        .filter(|i| review.stand_ins(i, w.known).is_empty());
    let kept = |i: Ix| review.pieces(i).all(|p| !refuse.contains(&p));
    // The ops that a closed receipt can reuse. A dependency is older, so one
    // pass in creation order is enough.
    let mut reused = Set::EMPTY;
    for i in open.filter(kept).iter() {
        let needs = t.h.op(i).parents | t.h.creating_move(i);
        if needs.within(on_main | reused) {
            reused = reused.with(i);
        }
    }
    let choice = choice(t, seen, t.h.view(w.known, source), &|p| refuse.contains(&p));
    if !reused.is_empty() {
        // The first receipt says nothing yet about what is written again.
        let mut first = choice.clone();
        first.retain(|(p, _)| reused.has(p.op));
        receipt(t, w, source, Adopts::Listed(reused), Vec::new(), first)?;
    }
    // The rest of what is wanted is written again on `MAIN`.
    let mut generated = Vec::new();
    for i in (open - reused).iter() {
        generated.extend(r1_generate(t, w, source, i, refuse, &generated)?.map(|o| (o, i)));
    }
    if !generated.is_empty() {
        receipt(t, w, source, Adopts::Listed(Set::EMPTY), generated, choice)?;
    }
    Ok(())
}

/// Writes the kept part of the proposal op `i` as an op of the approver's
/// own on `MAIN`. `None` if nothing of it is kept, or if r1 has no way to
/// write it.
fn r1_generate(
    t: &mut Trace,
    w: &mut Writer,
    source: Branch,
    i: Ix,
    refuse: &[Piece],
    generated: &[(Ix, Ix)],
) -> Result<Option<Ix>, Reject> {
    let dag = t.h.op(i).dag;
    match t.h.op(i).kind.clone() {
        Kind::Insert { .. } => {
            let refused = |c: &CharId| refuse.contains(&Piece { op: c.op, k: c.k });
            let kept: Vec<CharId> = t.h.chars(i).filter(|c| !refused(c)).collect();
            let Some(&first) = kept.first() else {
                return Ok(None);
            };
            let pos = r1_place(t, w.known, source, dag, first, generated);
            let text = t.h.string(&kept);
            let mut draft = Draft::new(MAIN, dag, Role::Agent, Kind::Insert { pos, text });
            draft.labels = kept.iter().map(|&c| t.label(c)).collect();
            t.write(w, draft).map(Some)
        }
        Kind::Delete { .. } => {
            let targets = t.h.targets(i).to_vec();
            let chosen = |c: CharId| {
                let k = targets.iter().position(|&target| target == c);
                k.is_some_and(|k| !refuse.contains(&Piece { op: i, k }))
            };
            let written = delete_runs(t, w, MAIN, dag, Role::Agent, &chosen)?;
            Ok(written.iter().next())
        }
        _ => Ok(None),
    }
}

/// After the nearest character to the left of `c` on the proposal that
/// `MAIN` shows, itself or through a generated op.
fn r1_place(
    t: &Trace,
    known: Set,
    source: Branch,
    dag: Dag,
    c: CharId,
    generated: &[(Ix, Ix)],
) -> usize {
    let visible = t.h.visible(t.h.view(known, MAIN), dag);
    let full = t.h.full_order(t.h.view(known, source), dag);
    let left = full[..position(&full, c)].iter().rev();
    let on_main = |l: &CharId| {
        let copy = |v: &CharId| generated.contains(&(v.op, l.op)) && t.h.value(*v) == t.h.value(*l);
        visible.iter().rposition(|v| v == l || copy(v))
    };
    let mut found = left.filter_map(on_main);
    found.next().map_or(0, |p| p + 1)
}
