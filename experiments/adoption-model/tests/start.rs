//! A text-only Start in the study. Assume valid text events, without wire admission.
//! No synthetic ID or rewritten parent is ever emitted to another replica.
use deve_crdt::testkit::{
    Rng, TextHistoryConfig, TextUndoConfig, UndoTextModel, delivery_orders, random_delivery_order,
    text_undo_history,
};
use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, VisibleChar, replay, to_string};
use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use std::collections::BTreeSet;

const SEED: OpId = OpId::from_u64(u64::MAX);

fn key(e: &TextEvent) -> IntentKey {
    IntentKey {
        author: e.author,
        intent: e.intent,
    }
}

fn event(n: u64, parents: &[u64], op: TextOp) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(n),
        author: ActorId::from_u64(1 + n % 3),
        intent: IntentId::from_u64(n),
        text_parents: parents.iter().copied().map(OpId::from_u64).collect(),
        auth_deps: Frontier::root(),
        op,
    }
}

fn insert(pos: u32, s: &str) -> TextOp {
    TextOp::Insert {
        pos,
        text: s.to_owned(),
    }
}

fn cancel(n: u64) -> TextOp {
    TextOp::Revert {
        targets: vec![OpId::from_u64(n)],
    }
}

#[derive(Debug, PartialEq)]
struct Start {
    cells: Vec<VisibleChar>,
    ids: BTreeSet<OpId>,
    heads: Frontier,
    keys: BTreeSet<IntentKey>,
}

#[derive(Debug, PartialEq)]
enum Gap {
    OlderBase,
    OldKey,
    OldControl,
    MissingParent,
}

impl Start {
    fn new(prefix: &[TextEvent]) -> Self {
        let ids: BTreeSet<_> = prefix.iter().map(|e| e.id).collect();
        let parents: BTreeSet<_> = prefix
            .iter()
            .flat_map(|e| e.text_parents.iter().copied())
            .collect();
        let heads = ids.difference(&parents).copied().collect();
        let keys = prefix
            .iter()
            .filter(|e| matches!(e.op, TextOp::Insert { .. } | TextOp::Delete { .. }))
            .map(key)
            .collect();
        let cells = replay::<ReferenceText>(prefix).unwrap().visible();
        Self {
            cells,
            ids,
            heads,
            keys,
        }
    }

    fn seed<R: TextReplica>(&self) -> R {
        let mut r = R::default();
        if !self.cells.is_empty() {
            let text = to_string(&self.cells);
            r.apply(&event(u64::MAX, &[], insert(0, &text))).unwrap();
        }
        r
    }

    /// Advance over a nonempty, completely admitted piece in causal order.
    /// Only this start and the intervening events are available here.
    fn extend<R: TextReplica>(&self, piece: &[TextEvent]) -> Self {
        assert!(!piece.is_empty());
        let mut reduced = self.seed::<R>();
        let mut seen = BTreeSet::new();
        let mut heads = self.heads.clone();
        let mut keys = self.keys.clone();
        for edit in piece {
            let local = self.project(&seen, edit).unwrap();
            reduced.apply(&local).unwrap();
            if matches!(edit.op, TextOp::Insert { .. } | TextOp::Delete { .. }) {
                keys.insert(key(edit));
            }
            heads = heads
                .iter()
                .copied()
                .filter(|id| !edit.text_parents.contains(id))
                .chain([edit.id])
                .collect();
            assert!(seen.insert(edit.id));
        }
        Self {
            cells: self.visible(&reduced),
            ids: &self.ids | &seen,
            heads,
            keys,
        }
    }

    fn visible(&self, r: &impl TextReplica) -> Vec<VisibleChar> {
        r.visible()
            .into_iter()
            .map(|c| {
                if c.id.op == SEED {
                    let old = self.cells[c.id.offset as usize];
                    assert_eq!(old.value, c.value);
                    old
                } else {
                    c
                }
            })
            .collect()
    }

    /// A suffix parent already contains all old heads. An initial edit
    /// must supply all of them itself. Missing support never means no-op.
    fn project(&self, seen: &BTreeSet<OpId>, edit: &TextEvent) -> Result<TextEvent, Gap> {
        assert_ne!(edit.id, SEED);
        assert_ne!(edit.intent, IntentId::from_u64(u64::MAX));
        assert!(!self.ids.contains(&edit.id) && !seen.contains(&edit.id));
        let parents = &edit.text_parents;
        let tail: Frontier = parents
            .iter()
            .filter(|p| !self.ids.contains(p))
            .copied()
            .collect();
        if tail.iter().any(|p| !seen.contains(p)) {
            return Err(Gap::MissingParent);
        }
        if tail.is_empty() && !self.heads.iter().all(|h| parents.contains(h)) {
            return Err(Gap::OlderBase);
        }
        match &edit.op {
            TextOp::Undo { target } if self.keys.contains(target) => return Err(Gap::OldKey),
            TextOp::Revert { targets } if targets.iter().any(|t| self.ids.contains(t)) => {
                return Err(Gap::OldControl);
            }
            _ => {}
        }
        let mut projected = edit.clone();
        projected.text_parents = if tail.is_empty() && !self.cells.is_empty() {
            Frontier::from([SEED])
        } else {
            tail
        };
        Ok(projected)
    }
}

struct Pair<R> {
    original: R,
    reduced: R,
}

impl<R: TextReplica> Pair<R> {
    fn load(prefix: &[TextEvent], start: &Start) -> Self {
        Self {
            original: replay::<R>(prefix).unwrap(),
            reduced: start.seed(),
        }
    }

    fn check(&self, start: &Start) {
        assert_eq!(self.original.visible(), start.visible(&self.reduced));
        let mut controls = self.original.control();
        controls.retain(|o| !start.ids.contains(&o.id));
        let mut undone = self.original.undone();
        undone.retain(|o| !start.ids.contains(&o.op));
        assert_eq!(controls, self.reduced.control());
        assert_eq!(undone, self.reduced.undone());
    }

    fn advance(&mut self, start: &Start, edit: &TextEvent, projected: &TextEvent) {
        self.original.apply(edit).unwrap();
        self.reduced.apply(projected).unwrap();
        self.check(start);
    }
}

fn compare(prefix: &[TextEvent], tail: &[TextEvent], order: &[usize]) {
    let start = Start::new(prefix);
    let mut fast = Pair::<EgWalkerText>::load(prefix, &start);
    let mut slow = Pair::<ReferenceText>::load(prefix, &start);
    fast.check(&start);
    slow.check(&start);
    let mut seen = BTreeSet::new();
    for &i in order {
        let edit = &tail[i];
        let projected = start.project(&seen, edit).unwrap();
        fast.advance(&start, edit, &projected);
        slow.advance(&start, edit, &projected);
        assert_eq!(fast.original.visible(), slow.original.visible());
        assert_eq!(fast.original.undone(), slow.original.undone());
        assert_eq!(fast.original.control(), slow.original.control());
        assert!(seen.insert(edit.id));
    }
    assert_eq!(seen.len(), tail.len());
}

#[test]
fn hidden_successors_concurrent_gaps_and_repeated_cuts() {
    // The middle scalar disappears permanently. Keep the original offset
    // of the last one, even when an edit above the start hides it again.
    let old = [
        event(40, &[], insert(0, "甲🦀乙")),
        event(22, &[40], TextOp::Delete { pos: 1, len: 1 }),
    ];
    let d = event(8, &[22], TextOp::Delete { pos: 0, len: 2 });
    let tail = [
        event(3, &[22], insert(1, "a😀")),
        event(1, &[22], insert(1, "b")),
        event(19, &[3], insert(1, "c")),
        d.clone(),
        event(5, &[8], TextOp::Undo { target: key(&d) }),
        event(10, &[5], cancel(5)),
        event(6, &[10], cancel(10)),
        event(17, &[1, 19, 6], insert(2, "d")),
    ];
    let orders = delivery_orders(&tail, 10000);
    assert!(orders.len() < 10000 && orders.len() > 1);
    for order in &orders {
        compare(&old, &tail, order);
    }
    let mut longer = old.to_vec();
    longer.extend_from_slice(&tail[..7]);
    compare(&longer, &tail[7..], &[0]);
    let again = Start::new(&old).extend::<EgWalkerText>(&tail[..7]);
    assert_eq!(again, Start::new(&longer));
    let mut after = again.seed::<EgWalkerText>();
    let last = again.project(&BTreeSet::new(), &tail[7]).unwrap();
    after.apply(&last).unwrap();
    longer.push(tail[7].clone());
    assert_eq!(
        again.visible(&after),
        replay::<ReferenceText>(&longer).unwrap().visible()
    );
    assert!(
        again
            .cells
            .iter()
            .any(|c| c.id.op == old[0].id && c.id.offset == 2)
    );
    println!("all {} legal orders, plus a later start", orders.len());
}

#[test]
fn late_input_waits_for_a_sufficient_start() {
    let a = event(1, &[], insert(0, "甲"));
    let d = event(2, &[1], TextOp::Delete { pos: 0, len: 1 });
    let undo = event(3, &[2], TextOp::Undo { target: key(&d) });
    let old = [a.clone(), d.clone()];
    let start = Start::new(&old);
    assert!(start.cells.is_empty());
    let empty = BTreeSet::new();
    assert_eq!(start.project(&empty, &undo), Err(Gap::OldKey));
    let mut same = event(4, &[2], insert(0, "乙"));
    same.author = d.author;
    same.intent = d.intent;
    let both = event(5, &[4], TextOp::Undo { target: key(&same) });
    assert_eq!(start.project(&empty, &both), Err(Gap::MissingParent));
    assert_eq!(
        start.project(&BTreeSet::from([same.id]), &both),
        Err(Gap::OldKey)
    );
    let normal = event(6, &[2], insert(0, "丙"));
    compare(&old, &[normal], &[0]);
    let slice = [d, same.clone(), both.clone()];
    compare(std::slice::from_ref(&a), &slice, &[0, 1, 2]);
    let full = replay::<ReferenceText>(&[a.clone(), slice[0].clone(), same.clone(), both.clone()])
        .unwrap();
    assert_eq!(to_string(&full.visible()), "甲");
    // Ignoring an old key silently changes what the very same command does.
    let wrong = replay::<ReferenceText>(&[event(4, &[], same.op.clone()), both.clone()]);
    let mut trimmed = same.clone();
    trimmed.text_parents = Frontier::root();
    assert!(wrong.is_err()); // a new intent cannot stand in for the original
    assert!(
        replay::<ReferenceText>(&[trimmed, both])
            .unwrap()
            .visible()
            .is_empty()
    );
    let mid = Start::new(&[a.clone(), slice[0].clone(), undo.clone()]);
    let redo = event(7, &[3], cancel(3));
    assert_eq!(mid.project(&empty, &redo), Err(Gap::OldControl));
    compare(&[a], &[slice[0].clone(), undo, redo], &[0, 1, 2]);
}

#[test]
fn absent_head_is_not_a_current_base() {
    let old = [event(1, &[], insert(0, "a")), event(2, &[], insert(0, "b"))];
    let start = Start::new(&old);
    assert_eq!(start.heads.len(), 2);
    let fork = event(3, &[1], insert(1, "x"));
    assert_eq!(start.project(&BTreeSet::new(), &fork), Err(Gap::OlderBase));
    let mut naive = fork.clone();
    naive.text_parents = Frontier::from([SEED]);
    let mut wrong = start.seed::<EgWalkerText>();
    wrong.apply(&naive).unwrap();
    let mut full = replay::<EgWalkerText>(&old).unwrap();
    full.apply(&fork).unwrap();
    // A missing head alone is enough to demand a fetch, even when this
    // particular position coincidentally renders the same order.
    assert_eq!(start.visible(&wrong), full.visible());
    let join = event(4, &[2, 3], insert(0, "y"));
    compare(
        &[],
        &[old[0].clone(), old[1].clone(), fork, join],
        &[1, 0, 2, 3],
    );
    let old_branch = event(8, &[2], TextOp::Delete { pos: 0, len: 1 });
    assert_eq!(
        start.project(&BTreeSet::new(), &old_branch),
        Err(Gap::OlderBase)
    );
    let mut true_branch = replay::<EgWalkerText>(&old).unwrap();
    true_branch.apply(&old_branch).unwrap();
    compare(
        &[],
        &[old[0].clone(), old[1].clone(), old_branch.clone()],
        &[1, 2, 0],
    );
    let mut forged = start.seed::<EgWalkerText>();
    let mut shifted = old_branch;
    shifted.text_parents = Frontier::from([SEED]);
    forged.apply(&shifted).unwrap();
    assert_eq!(to_string(&true_branch.visible()), "a");
    assert_eq!(to_string(&start.visible(&forged)), "b");
}

// Put the two independently generated DAGs in disjoint namespaces.
// Preserve the same actor and the order of all IDs inside each DAG.
fn relabel(e: &mut TextEvent, tag: u8) {
    let id = |mut p: OpId| {
        p.0[0] = tag;
        p
    };
    e.id = id(e.id);
    e.text_parents = e.text_parents.iter().copied().map(id).collect();
    e.intent.0[0] = tag;
    match &mut e.op {
        TextOp::Undo { target } => target.intent.0[0] = tag,
        TextOp::Revert { targets } => targets.iter_mut().for_each(|t| *t = id(*t)),
        _ => {}
    }
}

fn draw(rng: &mut Rng, steps: usize, tag: u8) -> Vec<TextEvent> {
    let text = TextHistoryConfig {
        steps,
        max_insert: 5,
        merge_percent: 24,
        delete_percent: 46,
        ..Default::default()
    };
    let config = TextUndoConfig {
        text,
        control_percent: 40,
        ..Default::default()
    };
    let mut events = text_undo_history(rng, &config);
    for e in &mut events {
        relabel(e, tag);
    }
    events
}

// Make all new roots depend on the old heads. Draw coordinates afresh
// on each resulting *parent view*, never on a merged arrival state.
fn connect(rng: &mut Rng, old: &[TextEvent], new: &mut [TextEvent]) {
    let mut oracle = replay::<UndoTextModel>(old).unwrap();
    let frontier = Start::new(old).heads;
    let mut below = |n: u32| u32::try_from(rng.below(u64::from(n))).unwrap();
    for e in new {
        if e.text_parents.is_root() {
            e.text_parents = frontier.clone();
        }
        let base = oracle.version(&e.text_parents);
        let n = u32::try_from(oracle.visible_at(&base).len()).unwrap();
        match &mut e.op {
            TextOp::Insert { pos, .. } => *pos = below(n + 1),
            TextOp::Delete { .. } if n == 0 => e.op = insert(0, "中😀"),
            TextOp::Delete { pos, len } => {
                *pos = below(n);
                *len = 1 + below(n - *pos);
            }
            _ => {}
        }
        oracle.apply(e).unwrap();
    }
}

#[test]
fn generated_cuts_preserve_every_arrival_prefix() {
    let mut rng = Rng::new(0x5b_17_6a);
    let mut counts = [0usize; 4];
    let (mut many_heads, mut empty, mut multi_target, mut observations) = (0, 0, 0, 0);
    const TRIALS: usize = 512;
    for trial in 0..TRIALS {
        let tag = 1 + u8::from(trial % 2 == 0);
        let old = draw(&mut rng, 14, tag);
        let start = Start::new(&old);
        many_heads += usize::from(start.heads.len() > 1);
        empty += usize::from(start.cells.is_empty());
        let mut tail = draw(&mut rng, 21, 3 - tag);
        connect(&mut rng, &old, &mut tail);
        // Rebuild the second start once from retained facts and once from
        // scratch, comparing the next frontier and intent keys as well.
        let rebuilt = Start::new(&[old.as_slice(), tail.as_slice()].concat());
        assert_eq!(start.extend::<EgWalkerText>(&tail), rebuilt);
        assert_eq!(start.extend::<ReferenceText>(&tail), rebuilt);
        for e in &tail {
            let bin = match &e.op {
                TextOp::Insert { .. } => 0,
                TextOp::Delete { .. } => 1,
                TextOp::Undo { .. } => 2,
                TextOp::Revert { targets } => {
                    multi_target += usize::from(targets.len() > 1);
                    3
                }
            };
            counts[bin] += 1;
        }
        for order in [
            (0..tail.len()).collect(),
            random_delivery_order(&tail, &mut rng),
            random_delivery_order(&tail, &mut rng),
        ] {
            compare(&old, &tail, &order);
            observations += order.len();
        }
    }
    assert!(many_heads > 0 && empty > 0 && multi_target > 0 && counts.iter().all(|&n| n > 0));
    println!(
        "trials={TRIALS}, many_heads={many_heads}, empty={empty}, kinds={counts:?}, multi_target={multi_target}, steps={observations}"
    );
}

/// Two honest sources. Neither has the invalid ordered pair of identities
/// that a receiver can splice together by reusing a page number.
fn mixed_start<R: TextReplica>(first: &str, second: &str) {
    let p = event(1, &[], insert(0, first));
    let erase = event(2, &[1], TextOp::Delete { pos: 0, len: 2 });
    let mut replacement = event(3, &[2], insert(0, second));
    replacement.author = p.author;
    let d = event(4, &[3], TextOp::Delete { pos: 0, len: 2 });
    let u = event(5, &[4], TextOp::Undo { target: key(&d) });
    let all = [p, erase, replacement, d, u];
    let early = Start::new(&all[..1]);
    let correct = Start::new(&all[..3]);
    let mut mixed = Start::new(&all[..3]);
    mixed.cells[0] = early.cells[0];
    assert_eq!(mixed.cells[0].author, correct.cells[0].author);
    assert!(mixed.cells.iter().all(|c| mixed.ids.contains(&c.id.op)));
    assert_ne!(mixed.cells, correct.cells);
    assert_eq!(
        to_string(&mixed.cells) == to_string(&correct.cells),
        first == second
    );
    // Every closed version in this chain is a prefix.
    for k in 0..=all.len() {
        assert_ne!(replay::<R>(&all[..k]).unwrap().visible(), mixed.cells);
    }
    // d removes all evidence of which origin was taken for the first slot.
    let local = Start::new(&all[..4]);
    assert_eq!(correct.extend::<R>(&all[3..4]), local);
    assert_eq!(mixed.extend::<R>(&all[3..4]), local);
    // Later Undo(d) reads the complete history from the chosen start.
    let expected = replay::<R>(&all).unwrap().visible();
    assert_eq!(early.extend::<R>(&all[1..]).cells, expected);
    assert_eq!(correct.extend::<R>(&all[3..]).cells, expected);
    let broken = mixed.extend::<R>(&all[3..]).cells;
    assert_eq!(broken, mixed.cells);
    assert_ne!(broken, expected);
}

#[test]
fn matching_the_local_start_does_not_certify_mixed_pages() {
    for (first, second) in [("甲乙", "甲乙"), ("旧文", "新字")] {
        mixed_start::<ReferenceText>(first, second);
        mixed_start::<EgWalkerText>(first, second);
    }
}
