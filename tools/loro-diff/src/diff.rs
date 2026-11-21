//! Comparison of Loro with the FugueMax reference: classify a difference,
//! shrink it to a minimal history, and probe whether it comes from the
//! algorithm or from the ID mapping. Plain Fugue ([`crate::fugue`]) serves
//! as the hypothesis the differences are checked against.

use crate::fugue::fugue_visible;
use crate::{LoroDiffError, loro_visible};
use deve_crdt::text::{ReferenceText, TextReplica, VisibleChar, replay, to_string};
use deve_crdt::{ReplayError, causal_order};
use deve_model::{ActorId, CharId, Frontier, OpId, TextEvent, TextOp};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// What kind of difference a history shows.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    /// Same visible characters, different order.
    Order,
    /// Different visible characters: a delete hid a different character,
    /// or a position was interpreted differently. See
    /// [`differs_at_delete_base`] for which of the two.
    Content,
    /// Loro could not replay the history (an API mismatch).
    LoroFailed,
}

/// The outputs of one differing history.
#[derive(Debug)]
pub struct Difference {
    /// The kind of difference.
    pub kind: Kind,
    /// FugueMax reference output.
    pub fugue: Vec<VisibleChar>,
    /// Plain-Fugue output ([`crate::fugue`]), for classification.
    pub plain: Vec<VisibleChar>,
    /// Loro output (empty when Loro failed).
    pub loro: Vec<VisibleChar>,
    /// Loro's error, when it failed.
    pub error: Option<String>,
}

/// Compares Loro with the reference on one history. `Ok(None)` means the
/// outputs are equal; `Err` means the history itself is invalid.
pub fn compare(events: &[TextEvent]) -> Result<Option<Difference>, ReplayError> {
    let reference: ReferenceText = replay(events)?;
    let fugue = reference.visible();
    let (loro, error) = match loro_visible(events) {
        Ok(l) => (l, None),
        Err(LoroDiffError(e)) => (Vec::new(), Some(e)),
    };
    if error.is_none() && loro == fugue {
        return Ok(None);
    }
    let kind = if error.is_some() {
        Kind::LoroFailed
    } else {
        let a: BTreeSet<CharId> = fugue.iter().map(|c| c.id).collect();
        let b: BTreeSet<CharId> = loro.iter().map(|c| c.id).collect();
        if a == b { Kind::Order } else { Kind::Content }
    };
    Ok(Some(Difference {
        kind,
        plain: fugue_visible(events),
        fugue,
        loro,
        error,
    }))
}

/// The kind of difference `events` shows, or `None` if it shows none or is
/// invalid.
pub fn kind_of(events: &[TextEvent]) -> Option<Kind> {
    compare(events).ok().flatten().map(|d| d.kind)
}

/// Whether Loro's output differs from plain Fugue's on a valid history
/// (`false` for an invalid one).
pub fn loro_differs_from_plain_fugue(events: &[TextEvent]) -> bool {
    if replay::<ReferenceText>(events).is_err() {
        return false;
    }
    match loro_visible(events) {
        Ok(l) => l != fugue_visible(events),
        Err(_) => true,
    }
}

/// The first delete (in causal order) whose parent version already shows a
/// difference, with that difference's kind. A `Content` difference with
/// such a delete is a consequence of an earlier difference: the delete names
/// a position in a version the two order differently, so it hides different
/// characters. `None` means no delete base differs.
pub fn differs_at_delete_base(events: &[TextEvent]) -> Option<(OpId, Kind)> {
    let order = causal_order(events).ok()?;
    let mut closure: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    for e in &order {
        let mut set: BTreeSet<OpId> = e
            .text_parents
            .iter()
            .flat_map(|p| closure[p].iter().copied())
            .collect();
        if matches!(e.op, TextOp::Delete { .. }) {
            let base: Vec<TextEvent> = events
                .iter()
                .filter(|x| set.contains(&x.id))
                .cloned()
                .collect();
            if let Some(kind) = kind_of(&base) {
                return Some((e.id, kind));
            }
        }
        set.insert(e.id);
        closure.insert(e.id, set);
    }
    None
}

/// `events` without event `i`. Every child of the removed event inherits
/// its parents, so the result is causally closed; whether its positions are
/// still in range is checked by the caller.
fn remove_event(events: &[TextEvent], i: usize) -> Vec<TextEvent> {
    let gone = &events[i];
    events
        .iter()
        .enumerate()
        .filter(|&(j, _)| j != i)
        .map(|(_, e)| {
            let mut e = e.clone();
            if e.text_parents.contains(&gone.id) {
                e.text_parents = e
                    .text_parents
                    .iter()
                    .filter(|p| **p != gone.id)
                    .chain(gone.text_parents.iter())
                    .copied()
                    .collect();
            }
            e
        })
        .collect()
}

/// Applies `shift` to the position of every strict descendant of `of`.
fn shift_descendants(events: &mut [TextEvent], of: OpId, shift: impl Fn(u32) -> u32) {
    let Ok(order) = causal_order(events) else {
        return;
    };
    let mut desc: BTreeSet<OpId> = BTreeSet::from([of]);
    for e in order {
        if e.text_parents.iter().any(|p| desc.contains(p)) {
            desc.insert(e.id);
        }
    }
    desc.remove(&of);
    for e in events.iter_mut().filter(|e| desc.contains(&e.id)) {
        match &mut e.op {
            TextOp::Insert { pos, .. } | TextOp::Delete { pos, .. } => *pos = shift(*pos),
        }
    }
}

/// The position shift that undoes `n` characters inserted at `p`.
fn undo_insert(p: u32, n: u32) -> impl Fn(u32) -> u32 {
    move |pos| {
        if pos > p {
            pos.saturating_sub(n).max(p)
        } else {
            pos
        }
    }
}

/// The position shift that undoes `n` characters deleted at `p`.
fn undo_delete(p: u32, n: u32) -> impl Fn(u32) -> u32 {
    move |pos| if pos >= p { pos + n } else { pos }
}

/// [`remove_event`], with the positions of the removed event's descendants
/// shifted to undo its effect. Exact for descendants that see no
/// concurrent change near the removed edit; the caller checks validity
/// either way.
fn remove_event_shifted(events: &[TextEvent], i: usize) -> Vec<TextEvent> {
    let gone = &events[i];
    // Shift first (the removed event is still there to find descendants),
    // then remove.
    let mut v = events.to_vec();
    match &gone.op {
        TextOp::Insert { pos, text } => shift_descendants(
            &mut v,
            gone.id,
            undo_insert(*pos, text.chars().count() as u32),
        ),
        TextOp::Delete { pos, len } => shift_descendants(&mut v, gone.id, undo_delete(*pos, *len)),
    }
    remove_event(&v, i)
}

/// Smaller variants of `events`: one event removed, one parent dropped, one
/// insert or delete made one character shorter, or one edit moved one
/// position left.
fn candidates(events: &[TextEvent]) -> Vec<Vec<TextEvent>> {
    let mut out = Vec::new();
    for i in (0..events.len()).rev() {
        out.push(remove_event(events, i));
        out.push(remove_event_shifted(events, i));
    }
    // Dropping one parent: the event then sees less, which can free the
    // dropped parent's subtree for removal.
    for i in 0..events.len() {
        for p in events[i].text_parents.iter() {
            let mut v = events.to_vec();
            v[i].text_parents = events[i]
                .text_parents
                .iter()
                .filter(|q| *q != p)
                .copied()
                .collect();
            out.push(v);
        }
    }
    for i in 0..events.len() {
        let id = events[i].id;
        let mut variants = Vec::new();
        // One character shorter, at either end, with and without shifting
        // the descendants' positions.
        match &events[i].op {
            TextOp::Insert { pos, text } if text.chars().count() > 1 => {
                let n = text.chars().count();
                let p = *pos;
                let last: String = text.chars().take(n - 1).collect();
                let first: String = text.chars().skip(1).collect();
                for (text, dropped_at) in [(last, p + n as u32 - 1), (first, p)] {
                    let op = TextOp::Insert { pos: p, text };
                    variants.push((op.clone(), None));
                    variants.push((op, Some(dropped_at)));
                }
            }
            TextOp::Delete { pos, len } if *len > 1 => {
                // Either end of the range comes back, at visible position
                // `pos` of the result.
                let p = *pos;
                for start in [p, p + 1] {
                    let op = TextOp::Delete {
                        pos: start,
                        len: len - 1,
                    };
                    variants.push((op.clone(), None));
                    variants.push((op, Some(p)));
                }
            }
            _ => {}
        }
        // Moving an edit one position left: needed to free a base event
        // for removal. Every move lowers (events, parent links, characters,
        // sum of positions) lexicographically, so shrinking terminates.
        match &events[i].op {
            TextOp::Insert { pos, text } if *pos > 0 => variants.push((
                TextOp::Insert {
                    pos: pos - 1,
                    text: text.clone(),
                },
                None,
            )),
            TextOp::Delete { pos, len } if *pos > 0 => variants.push((
                TextOp::Delete {
                    pos: pos - 1,
                    len: *len,
                },
                None,
            )),
            _ => {}
        }
        for (op, shift_at) in variants {
            let mut v = events.to_vec();
            let is_insert = matches!(op, TextOp::Insert { .. });
            v[i].op = op;
            match shift_at {
                Some(at) if is_insert => shift_descendants(&mut v, id, undo_insert(at, 1)),
                Some(at) => shift_descendants(&mut v, id, undo_delete(at, 1)),
                None => {}
            }
            out.push(v);
        }
    }
    out
}

/// Greedily shrinks `events` while `keep` holds and the history stays
/// valid. The result is 1-minimal for the candidate moves: removing any
/// event, shortening any edit by one character or moving it one position
/// left, or dropping any parent makes `keep` fail or the history invalid.
pub fn shrink(events: &[TextEvent], keep: impl Fn(&[TextEvent]) -> bool) -> Vec<TextEvent> {
    let mut cur = events.to_vec();
    'outer: loop {
        for cand in candidates(&cur) {
            if replay::<ReferenceText>(&cand).is_ok() && keep(&cand) {
                cur = cand;
                continue 'outer;
            }
        }
        return cur;
    }
}

/// Renames op IDs to `1..=n` preserving their order, authors to `1..` in
/// order of first appearance, and returns the events in causal order. The
/// ID order, and so both outputs up to renaming, is unchanged.
pub fn renumber(events: &[TextEvent]) -> Vec<TextEvent> {
    let ids: BTreeSet<OpId> = events.iter().map(|e| e.id).collect();
    let map: BTreeMap<OpId, OpId> = ids
        .into_iter()
        .enumerate()
        .map(|(r, id)| (id, OpId::from_u64(r as u64 + 1)))
        .collect();
    let order = causal_order(events).expect("valid history");
    let mut authors: BTreeMap<ActorId, ActorId> = BTreeMap::new();
    order
        .into_iter()
        .map(|e| {
            let next = ActorId::from_u64(authors.len() as u64 + 1);
            let author = *authors.entry(e.author).or_insert(next);
            TextEvent {
                id: map[&e.id],
                author,
                text_parents: e.text_parents.iter().map(|p| map[p]).collect(),
                auth_deps: Frontier::root(),
                op: e.op.clone(),
            }
        })
        .collect()
}

/// Replaces every inserted character with a letter naming its op (op `1`
/// inserts `a`s, op `2` `b`s, and so on, after [`renumber`]) and every
/// author with the actor numbered like the op. Neither values nor authors
/// affect order in FugueMax, plain Fugue or Loro (whose peers come from op
/// IDs), so both outputs are unchanged up to that renaming; it makes
/// histories that differ only in labels equal.
pub fn canonical_labels(events: &[TextEvent]) -> Vec<TextEvent> {
    let ids: BTreeSet<OpId> = events.iter().map(|e| e.id).collect();
    let letter: BTreeMap<OpId, char> = ids
        .into_iter()
        .zip("abcdefghijklmnopqrstuvwxyz".chars().cycle())
        .collect();
    events
        .iter()
        .map(|e| {
            let mut e = e.clone();
            if let TextOp::Insert { text, .. } = &mut e.op {
                *text = text.chars().map(|_| letter[&e.id]).collect();
            }
            e.author = ActorId(e.id.0);
            e
        })
        .collect()
}

/// Result of swapping the op IDs of the first pair of characters the two
/// outputs order differently.
#[derive(Debug)]
pub struct SwapProbe {
    /// The pair, `a` first in FugueMax's output, `b` first in Loro's.
    pub pair: (CharId, CharId),
    /// Whether FugueMax's order of the pair flips when the IDs are swapped.
    pub fugue_flips: bool,
    /// Whether Loro's order of the pair flips when the IDs are swapped.
    pub loro_flips: bool,
}

impl SwapProbe {
    /// What the probe says about the cause of the difference.
    pub fn verdict(&self) -> &'static str {
        match (self.fugue_flips, self.loro_flips) {
            (false, true) => {
                "real: Loro orders the pair by ID where FugueMax orders it structurally"
            }
            (true, false) => {
                "real: FugueMax orders the pair by ID where Loro orders it structurally"
            }
            (true, true) => "artifact: both order the pair by ID, in opposite directions",
            (false, false) => "real: both order the pair structurally, by different rules",
        }
    }
}

/// Swaps the op IDs of the first disagreeing pair and reports which side's
/// order of that pair depends on the IDs. `None` if the outputs do not
/// differ in order, or the pair comes from one op.
pub fn swap_probe(events: &[TextEvent], d: &Difference) -> Option<SwapProbe> {
    if d.kind != Kind::Order {
        return None;
    }
    let k = d
        .fugue
        .iter()
        .zip(&d.loro)
        .position(|(f, l)| f.id != l.id)?;
    let (a, b) = (d.fugue[k].id, d.loro[k].id);
    if a.op == b.op {
        return None;
    }
    let swap = |id: OpId| {
        if id == a.op {
            b.op
        } else if id == b.op {
            a.op
        } else {
            id
        }
    };
    let variant: Vec<TextEvent> = events
        .iter()
        .map(|e| TextEvent {
            id: swap(e.id),
            text_parents: e.text_parents.iter().map(|p| swap(*p)).collect(),
            ..e.clone()
        })
        .collect();
    let a2 = CharId {
        op: b.op,
        offset: a.offset,
    };
    let b2 = CharId {
        op: a.op,
        offset: b.offset,
    };
    let a_first = |chars: &[VisibleChar]| -> Option<bool> {
        let ia = chars.iter().position(|c| c.id == a2)?;
        let ib = chars.iter().position(|c| c.id == b2)?;
        Some(ia < ib)
    };
    let fugue = replay::<ReferenceText>(&variant).ok()?.visible();
    let loro = loro_visible(&variant).ok()?;
    Some(SwapProbe {
        pair: (a, b),
        // Before the swap, FugueMax put a first and Loro put b first.
        fugue_flips: !a_first(&fugue)?,
        loro_flips: a_first(&loro)?,
    })
}

/// What one history exercises.
#[derive(Clone, Copy, Default, Debug)]
pub struct Coverage {
    /// Events.
    pub events: usize,
    /// Insert events.
    pub inserts: usize,
    /// Delete events.
    pub deletes: usize,
    /// Events with more than one parent.
    pub merges: usize,
    /// Pairs of insert events neither of which is an ancestor of the other.
    pub concurrent_insert_pairs: usize,
}

/// Counts what `events` exercise.
pub fn coverage(events: &[TextEvent]) -> Coverage {
    let order = causal_order(events).expect("valid history");
    let mut anc: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    for e in &order {
        let mut set = BTreeSet::new();
        for p in e.text_parents.iter() {
            set.insert(*p);
            set.extend(anc[p].iter().copied());
        }
        anc.insert(e.id, set);
    }
    let inserts: Vec<OpId> = order
        .iter()
        .filter(|e| matches!(e.op, TextOp::Insert { .. }))
        .map(|e| e.id)
        .collect();
    let mut pairs = 0;
    for (i, x) in inserts.iter().enumerate() {
        for y in &inserts[i + 1..] {
            if !anc[x].contains(y) && !anc[y].contains(x) {
                pairs += 1;
            }
        }
    }
    Coverage {
        events: events.len(),
        inserts: inserts.len(),
        deletes: events.len() - inserts.len(),
        merges: events.iter().filter(|e| e.text_parents.len() > 1).count(),
        concurrent_insert_pairs: pairs,
    }
}

fn short(id: OpId) -> String {
    if id.0[..24].iter().all(|&b| b == 0) {
        u64::from_be_bytes(id.0[24..].try_into().expect("8 bytes")).to_string()
    } else {
        id.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

fn short_actor(id: ActorId) -> String {
    short(OpId(id.0))
}

/// A history as fixture-style lines (`ins(id, author, &[parents], pos,
/// "text")` or `del(...)`), one event per line, in causal order.
pub fn fmt_history(events: &[TextEvent]) -> String {
    let mut out = String::new();
    for e in causal_order(events).expect("valid history") {
        let parents: Vec<String> = e.text_parents.iter().map(|p| short(*p)).collect();
        let (id, author, parents) = (short(e.id), short_actor(e.author), parents.join(", "));
        let _ = match &e.op {
            TextOp::Insert { pos, text } => {
                writeln!(out, "ins({id}, {author}, &[{parents}], {pos}, {text:?})")
            }
            TextOp::Delete { pos, len } => {
                writeln!(out, "del({id}, {author}, &[{parents}], {pos}, {len})")
            }
        };
    }
    out
}

/// An output as its text followed by its character IDs (`op.offset`).
pub fn fmt_output(chars: &[VisibleChar]) -> String {
    let ids: Vec<String> = chars
        .iter()
        .map(|c| format!("{}.{}", short(c.id.op), c.id.offset))
        .collect();
    format!("{:?} [{}]", to_string(chars), ids.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{del, fixtures, ins, probes};

    #[test]
    fn remove_event_rewires_children_to_its_parents() {
        let events = vec![
            ins(1, 1, &[], 0, "a"),
            ins(2, 1, &[1], 1, "b"),
            ins(3, 1, &[2], 2, "c"),
        ];
        let v = remove_event(&events, 1);
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].text_parents, Frontier::from([OpId::from_u64(1)]));
    }

    #[test]
    fn shrink_reaches_a_one_minimal_history() {
        // Predicate: the text contains `x`. Minimal: a single insert of `x`.
        let events = vec![
            ins(1, 1, &[], 0, "ab"),
            ins(2, 2, &[1], 1, "xy"),
            ins(3, 1, &[1], 0, "c"),
        ];
        let keep = |e: &[TextEvent]| {
            replay::<ReferenceText>(e)
                .map(|r| to_string(&r.visible()).contains('x'))
                .unwrap_or(false)
        };
        let min = shrink(&events, keep);
        assert_eq!(min.len(), 1);
        assert_eq!(
            min[0].op,
            TextOp::Insert {
                pos: 0,
                text: "x".into()
            }
        );
    }

    #[test]
    fn renumber_preserves_id_order_and_output() {
        let events = vec![ins(70, 9, &[], 0, "a"), ins(30, 4, &[], 0, "b")];
        let r = renumber(&events);
        let before = to_string(&replay::<ReferenceText>(&events).unwrap().visible());
        let after = to_string(&replay::<ReferenceText>(&r).unwrap().visible());
        assert_eq!(before, after);
        assert!(r.iter().all(|e| short(e.id) == "1" || short(e.id) == "2"));
    }

    // The findings, pinned: these fail if the Loro version, the mapping or
    // either oracle changes behaviour.

    fn fig7_swapped() -> Vec<TextEvent> {
        fixtures()
            .into_iter()
            .find(|f| f.name.starts_with("[F] Fig. 7 with Y's id below X's"))
            .unwrap()
            .events
    }

    #[test]
    fn loro_gives_the_plain_fugue_order_on_fig7_with_swapped_ids() {
        let d = compare(&fig7_swapped()).unwrap().unwrap();
        assert_eq!(d.kind, Kind::Order);
        assert_eq!(to_string(&d.fugue), "AXYBC");
        assert_eq!(to_string(&d.loro), "AYXBC");
        assert_eq!(d.loro, d.plain);
        let p = swap_probe(&fig7_swapped(), &d).unwrap();
        assert!(!p.fugue_flips && p.loro_flips);
    }

    #[test]
    fn loro_equals_plain_fugue_on_fixtures_and_a_seed_range() {
        for f in fixtures().into_iter().chain(probes()) {
            assert!(!loro_differs_from_plain_fugue(&f.events), "{}", f.name);
        }
        let cfg = deve_crdt::testkit::TextHistoryConfig::default();
        for seed in 1..=100 {
            let events = crate::history::source(&mut deve_crdt::testkit::Rng::new(seed), &cfg);
            assert!(!loro_differs_from_plain_fugue(&events), "seed {seed}");
        }
    }

    #[test]
    fn a_content_difference_comes_from_the_order_at_the_delete_base() {
        // Minimal history 7 of the report.
        let events = vec![
            ins(1, 1, &[], 0, "a"),
            ins(3, 3, &[1], 1, "c"),
            ins(5, 5, &[], 0, "e"),
            ins(2, 2, &[1, 5], 1, "b"),
            del(4, 4, &[2, 3], 1, 1),
        ];
        let d = compare(&events).unwrap().unwrap();
        assert_eq!(d.kind, Kind::Content);
        assert_eq!(to_string(&d.fugue), "abe");
        assert_eq!(to_string(&d.loro), "ace");
        assert_eq!(
            differs_at_delete_base(&events),
            Some((OpId::from_u64(4), Kind::Order))
        );
    }
}
