//! C3's commands: a part is adopted by copying it to `MAIN` (DESIGN.md
//! §3.1). The copies come first, the receipt last.

use crate::commands::{choice, proposal, receipt};
use crate::judge::{Reject, position};
use crate::op::{Adopts, Branch, CharId, Ix, Kind, Link, MAIN, Piece, Set};
use crate::review::Design;
use crate::trace::{Draft, Trace, Want, Writer};
use std::collections::BTreeSet;

/// Copies what is pending and not refused, and signs a receipt for all.
pub(crate) fn adopt(
    t: &mut Trace,
    w: &mut Writer,
    source: Branch,
    refuse: &[Piece],
) -> Result<(), Reject> {
    let receipts = t.h.receipts(w.known);
    let settled = receipts.iter().fold(Set::EMPTY, |s, r| s | t.h.adopted(r));
    let on_source = proposal(t, w.known, source);
    if on_source.within(settled) {
        return Ok(());
    }
    let wanted = open_pieces(t, w.known, source);
    let is_wanted = |p: &Piece| !settled.has(p.op) && !refuse.contains(p);
    let wanted: Vec<Piece> = wanted.into_iter().filter(is_wanted).collect();
    copy(t, w, source, &wanted)?;
    sign(t, w, source)
}

/// Copies every piece that has no copy, and signs a receipt if something
/// was pending.
pub(crate) fn merge_in_full(t: &mut Trace, w: &mut Writer, source: Branch) -> Result<(), Reject> {
    let receipts = t.h.receipts(w.known);
    let settled = receipts.iter().fold(Set::EMPTY, |s, r| s | t.h.adopted(r));
    let wanted = open_pieces(t, w.known, source);
    copy(t, w, source, &wanted)?;
    if proposal(t, w.known, source).within(settled) {
        return Ok(());
    }
    sign(t, w, source)
}

fn sign(t: &mut Trace, w: &mut Writer, source: Branch) -> Result<(), Reject> {
    let review = t.review(Design::C3);
    let refused = |p: Piece| review.copies(p, w.known).is_empty();
    let choice = choice(t, Design::C3, w.known, source, &refused);
    let frontier = t.h.heads(proposal(t, w.known, source));
    receipt(t, w, source, Adopts::Frontier(frontier), Vec::new(), choice)?;
    Ok(())
}

/// The pieces on the proposal that have no copy in `known` and that their
/// author has not withdrawn.
fn open_pieces(t: &Trace, known: Set, source: Branch) -> Vec<Piece> {
    let review = t.review(Design::C3);
    let undone = t.h.state(t.h.view(known, source)).undone;
    let ops = proposal(t, known, source) - undone;
    let pieces = ops.iter().flat_map(|i| review.pieces(i));
    pieces
        .filter(|&p| review.copies(p, known).is_empty())
        .collect()
}

/// Copies `pieces`, part by part, oldest first.
pub(crate) fn copy(
    t: &mut Trace,
    w: &mut Writer,
    source: Branch,
    pieces: &[Piece],
) -> Result<(), Reject> {
    let mut rest: BTreeSet<Piece> = pieces.iter().copied().collect();
    let mut groups: Vec<Vec<Piece>> = Vec::new();
    for part in t.parts() {
        groups.push(part.iter().copied().filter(|p| rest.remove(p)).collect());
    }
    // What belongs to no part goes op by op.
    while let Some(&first) = rest.first() {
        let (same, other) = rest.into_iter().partition(|p| p.op == first.op);
        let same: BTreeSet<Piece> = same;
        groups.push(same.into_iter().collect());
        rest = other;
    }
    groups.retain(|g| !g.is_empty());
    groups.sort_by_key(|g| g.iter().map(|p| p.op).min());
    for group in groups {
        let ops: BTreeSet<Ix> = group.iter().map(|p| p.op).collect();
        let of = |op: Ix| -> Vec<usize> {
            let own = group.iter().filter(|p| p.op == op);
            own.map(|p| p.k).collect()
        };
        let (mut deletes, mut inserts) = (Vec::new(), Vec::new());
        for op in ops {
            match t.h.op(op).kind {
                Kind::Insert { .. } => inserts.extend(ranges(op, &of(op))),
                Kind::Delete { .. } => deletes.push((op, of(op))),
                _ => copy_other(t, w, op)?,
            }
        }
        copy_text(t, w, source, &deletes, &inserts)?;
    }
    Ok(())
}

/// A run of characters of one insert.
#[derive(Clone, Copy)]
struct Range {
    op: Ix,
    from: usize,
    len: usize,
}

/// The copies of one command form a chain.
fn write_copy(t: &mut Trace, w: &mut Writer, mut draft: Draft) -> Result<(), Reject> {
    draft.witnesses = t.previous(w);
    t.write(w, draft)?;
    Ok(())
}

/// Who copies something wants it.
fn keep(op: Ix, offsets: impl Iterator<Item = usize>) -> Vec<(Piece, Want)> {
    offsets.map(|k| (Piece { op, k }, Want::Keep)).collect()
}

fn ranges(op: Ix, offsets: &[usize]) -> Vec<Range> {
    let mut found: Vec<Range> = Vec::new();
    for &k in offsets {
        match found.last_mut() {
            Some(r) if r.from + r.len == k => r.len += 1,
            _ => found.push(Range {
                op,
                from: k,
                len: 1,
            }),
        }
    }
    found
}

fn copy_text(
    t: &mut Trace,
    w: &mut Writer,
    source: Branch,
    deletes: &[(Ix, Vec<usize>)],
    inserts: &[Range],
) -> Result<(), Reject> {
    let mut inserts = inserts.iter();
    for (op, offsets) in deletes {
        let dag = t.h.op(*op).dag;
        let targets: Vec<CharId> = offsets.iter().map(|&k| t.h.targets(*op)[k]).collect();
        // One delete per visible run. The first new text goes inside the
        // first run, with the same parents (S2 §2.2).
        loop {
            let view = t.h.view(w.known, MAIN);
            let visible = t.h.visible(view, dag);
            let chosen = |c: &&CharId| targets.contains(c) || targets.contains(&t.h.origin_of(**c));
            let Some(pos) = visible.iter().position(|c| chosen(&c)) else {
                break;
            };
            let len = visible[pos..].iter().take_while(chosen).count();
            let gap = if len > 1 || !is_left_gap_clean(t, *op, &visible, pos) {
                pos + 1
            } else {
                pos
            };
            let parents = t.h.replay_heads(t.h.in_dag(view, dag));
            let link = Link {
                source: *op,
                from: 0,
            };
            let mut draft = Draft::new(MAIN, dag, t.role(*op), Kind::Delete { pos, len });
            draft.link = Some(link);
            draft.parents = Some(parents);
            draft.choice = keep(*op, offsets.iter().copied());
            write_copy(t, w, draft)?;
            if let Some(&first) = inserts.next() {
                write_insert(t, w, first, gap, Some(parents))?;
            }
        }
    }
    for &range in inserts {
        let pos = place(t, w.known, source, range);
        write_insert(t, w, range, pos, None)?;
    }
    Ok(())
}

/// Whether the character at `pos` on `MAIN` still has the left neighbour
/// that the author of the delete saw.
fn is_left_gap_clean(t: &Trace, delete: Ix, visible: &[CharId], pos: usize) -> bool {
    let c = t.h.origin_of(visible[pos]);
    let seen = t.h.visible(t.h.replay_past(delete), t.h.op(delete).dag);
    let Some(at) = seen.iter().position(|&s| s == c || s == visible[pos]) else {
        return true;
    };
    let old = at.checked_sub(1).map(|l| seen[l]);
    let now = pos.checked_sub(1).map(|l| visible[l]);
    old == now || now.is_some_and(|n| old == Some(t.h.origin_of(n)))
}

fn write_insert(
    t: &mut Trace,
    w: &mut Writer,
    range: Range,
    pos: usize,
    parents: Option<Set>,
) -> Result<(), Reject> {
    let Range { op, from, len } = range;
    let chars: Vec<CharId> = t.h.chars(op).skip(from).take(len).collect();
    let text = t.h.string(&chars);
    let dag = t.h.op(op).dag;
    let mut draft = Draft::new(MAIN, dag, t.role(op), Kind::Insert { pos, text });
    draft.labels = chars.iter().map(|&c| t.label(c)).collect();
    draft.link = Some(Link { source: op, from });
    draft.parents = parents;
    draft.choice = keep(op, from..from + len);
    write_copy(t, w, draft)
}

/// Right after the nearest character to the left, in the proposal's full
/// order, that `MAIN` shows itself or through a copy.
fn place(t: &Trace, known: Set, source: Branch, range: Range) -> usize {
    let dag = t.h.op(range.op).dag;
    let first = CharId {
        op: range.op,
        k: range.from,
    };
    let visible = t.h.visible(t.h.view(known, MAIN), dag);
    let full = t.h.full_order(t.h.view(known, source), dag);
    let left = full[..position(&full, first)].iter().rev();
    let shown = |l: &CharId| {
        visible
            .iter()
            .rposition(|&v| v == *l || t.h.origin_of(v) == *l)
    };
    let mut found = left.filter_map(shown);
    found.next().map_or(0, |p| p + 1)
}

/// Copies a move or a control op. A control op that has nothing to act on
/// on `MAIN` is left out.
fn copy_other(t: &mut Trace, w: &mut Writer, op: Ix) -> Result<(), Reject> {
    let dag = t.h.op(op).dag;
    let view = t.h.in_dag(t.h.view(w.known, MAIN), dag);
    let copied = |of: Set| view.filter(|o| t.h.op(o).link.is_some_and(|l| of.has(l.source)));
    let kind = match &t.h.op(op).kind {
        Kind::Move { parent, name, .. } => Kind::Move {
            child: t.h.child(op),
            parent: *parent,
            name: name.clone(),
        },
        Kind::Undo { key } => {
            let has_key = |o: Ix| {
                let link = t.h.op(o).link;
                t.h.op(o).key() == *key || link.is_some_and(|l| t.h.op(l.source).key() == *key)
            };
            if !view.iter().any(has_key) {
                return Ok(());
            }
            Kind::Undo { key: *key }
        }
        Kind::Revert { targets } => {
            let targets = copied(*targets);
            if targets.is_empty() {
                return Ok(());
            }
            Kind::Revert { targets }
        }
        other => unreachable!("C3 has no {other:?} on a proposal"),
    };
    let mut draft = Draft::new(MAIN, dag, t.role(op), kind);
    draft.link = Some(Link {
        source: op,
        from: 0,
    });
    draft.choice = keep(op, 0..1);
    write_copy(t, w, draft)
}
