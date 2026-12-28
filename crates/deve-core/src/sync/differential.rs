//! Independent closure oracle with appends between messages.
use super::scratch::tests::Memory;
use super::tests::{capture, create};
use super::*;
use crate::support::{World, seed as secret};
use deve_ledger::store::{Options, Store};
use deve_ledger::{encode, encode_frame, op_id, sign_op};
use deve_model::wire::{
    Bytes,
    sync::{Body, Summary},
};
use deve_model::{BranchId, IntentId, NodeId, Op, Payload};
use std::collections::BTreeSet as Set;

struct Rng(u64);
impl Rng {
    fn n(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

struct Row {
    id: OpId,
    deps: Vec<OpId>,
    rules: u16,
    frame: Vec<u8>,
}

fn sign(op: &Op, by: &str) -> (OpId, Vec<u8>) {
    let body = encode(op);
    (
        op_id(&body),
        encode_frame(&body, &sign_op(&secret(by), &body)),
    )
}

/// Random history in a causal order. `v2` allows rules 2.
fn history(w: &World, r: &mut Rng, n: usize, v2: bool, wide: usize) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for g in ["g1", "g2"] {
        let s = w.get(g);
        rows.push(Row {
            id: s.id,
            deps: vec![],
            rules: 1,
            frame: encode_frame(&s.body, &s.signature),
        });
    }
    // Per target: (id, branch).
    let mut tree: Vec<OpId> = vec![];
    type Document = (NodeId, Vec<(OpId, bool)>);
    let mut docs: Vec<Document> = vec![];
    let mut rules = std::collections::BTreeMap::new();
    rules.insert(rows[0].id, 1u16);
    rules.insert(rows[1].id, 1u16);
    for i in 0..n {
        let all = |r: &mut Rng, rows: &[Row], k: usize| -> Vec<OpId> {
            (0..k)
                .map(|_| {
                    let back = if r.n(3) == 0 {
                        rows.len()
                    } else {
                        rows.len().min(8)
                    };
                    rows[rows.len() - 1 - r.n(back)].id
                })
                .collect()
        };
        let kind = r.n(10);
        let extra = if r.n(4) == 0 { 1 + r.n(3) } else { 0 };
        let (mut op, by) = if kind <= 1 {
            // Repository anchor naming anything through its witnesses.
            let mut op = w.get("AN3").op.clone();
            let mut d = all(r, &rows, 1 + r.0 as usize % 4);
            d.push(w.id("g1"));
            op.auth_deps = d.into_iter().collect();
            (op, "D1")
        } else if docs.is_empty() || kind == 2 {
            let mut op = w.get("c0").op.clone();
            let Payload::Move(m) = &mut op.payload else {
                unreachable!()
            };
            m.name = format!("{i}.md");
            op.parents = (0..r.n(3).min(tree.len()))
                .map(|_| tree[r.n(tree.len())])
                .collect();
            let mut d = all(r, &rows, extra);
            d.push(w.id("g1"));
            op.auth_deps = d.into_iter().collect();
            (op, "D1")
        } else {
            let k = r.n(docs.len());
            let (doc, ops) = &docs[k];
            let side = r.n(4) == 0;
            let mut op = w.get(if side { "k1" } else { "tX" }).op.clone();
            op.target = Target::Doc(*doc);
            let seen: Vec<_> = ops.iter().filter(|o| side || !o.1).map(|o| o.0).collect();
            let near = if r.n(4) == 0 {
                seen.len()
            } else {
                seen.len().min(4)
            };
            let mut parents: Set<OpId> = Set::new();
            if !seen.is_empty() {
                for _ in 0..1 + r.n(wide) {
                    parents.insert(seen[seen.len() - 1 - r.n(near)]);
                }
            }
            op.parents = parents.into_iter().collect();
            op.payload = Payload::Insert {
                pos: 0,
                text: "x".into(),
            };
            let mut d = all(r, &rows, extra);
            d.push(OpId(doc.0));
            d.push(w.id(if side { "g2" } else { "g1" }));
            op.auth_deps = d.into_iter().collect();
            (op, if side { "K" } else { "D1" })
        };
        op.intent = IntentId::from_u64(70_000 + i as u64);
        op.auth_deps = op
            .auth_deps
            .iter()
            .copied()
            .filter(|d| !op.parents.contains(d))
            .collect();
        let deps: Vec<OpId> = op
            .parents
            .iter()
            .chain(op.auth_deps.iter())
            .copied()
            .collect();
        op.rules = deps.iter().map(|d| rules[d]).max().unwrap();
        if v2 && r.n(40) == 0 {
            op.rules = 2;
        }
        let (id, frame) = sign(&op, by);
        rules.insert(id, op.rules);
        match op.target {
            Target::Tree => {
                tree.push(id);
                docs.push((NodeId(id.0), vec![]));
            }
            Target::Doc(d) => docs
                .iter_mut()
                .find(|x| x.0 == d)
                .unwrap()
                .1
                .push((id, op.branch != BranchId::MAIN)),
            _ => {}
        }
        rows.push(Row {
            id,
            deps,
            rules: op.rules,
            frame,
        });
    }
    rows
}

fn feed(s: &mut Store, rows: &[&Row]) {
    for batch in rows.chunks(200) {
        let r = s
            .deliver_batch(
                &batch.iter().map(|r| r.frame.as_slice()).collect::<Vec<_>>(),
                &|| Some(1),
            )
            .unwrap();
        for x in &r {
            assert!(
                matches!(
                    x,
                    deve_ledger::Response::New(_) | deve_ledger::Response::Duplicate(_)
                ),
                "{x:?}"
            );
        }
    }
}

fn admitted(s: &Store) -> Set<OpId> {
    s.ops()
        .unwrap()
        .into_iter()
        .filter(|(_, st)| *st == deve_ledger::State::Admitted)
        .map(|x| x.0)
        .collect()
}
fn recorded(s: &Store) -> Set<OpId> {
    s.ops().unwrap().into_iter().map(|x| x.0).collect()
}

fn down(rows: &[Row], k: &Set<OpId>) -> Set<OpId> {
    let mut c = k.clone();
    for r in rows.iter().rev() {
        if c.contains(&r.id) {
            c.extend(r.deps.iter().copied());
        }
    }
    c
}

fn vers(reader: &Reader) -> Bytes {
    let mut v = vec![0; 8192];
    for &x in reader.supported_versions() {
        v[x as usize / 8] |= 1 << (x % 8)
    }
    Bytes(v)
}

/// One direction with appends on both sides at every step, until the live tip.
#[allow(clippy::too_many_arguments)]
fn one_way(
    rows: &[Row],
    a: &mut Store,
    b: &mut Store,
    r: &mut Rng,
    more_a: &mut Vec<usize>,
    more_b: &mut Vec<usize>,
    page: usize,
    share: usize,
) {
    let pa = Scratch::new(share, 1 << 30, Memory);
    let pb = Scratch::new(share, 1 << 30, Memory);
    let old_a = capture(a, page);
    let old_b = capture(b, page);
    let reference = old_a.compare(&old_b).unwrap();
    let x = Arc::new(Frozen::capture(&a.reader(), &pa).unwrap());
    let y = Arc::new(Frozen::capture(&b.reader(), &pb).unwrap());
    let (s0, a0, r0) = (admitted(a), admitted(b), recorded(b));
    let va = vers(&b.reader());
    let mut grow = |a: &mut Store, b: &mut Store, r: &mut Rng| {
        if r.n(3) == 0
            && let Some(i) = more_a.pop()
        {
            feed(a, &[&rows[i]]);
        }
        if r.n(3) == 0
            && let Some(i) = more_b.pop()
        {
            feed(b, &[&rows[i]]);
        }
    };
    let (mut rx, diff) = Receiver::start(y.clone(), &x.cut()).unwrap();
    let (mut tx, dir) = Source::start(x.clone(), &y.cut(), diff.as_ref(), page).unwrap();
    let mut reply = rx.answer(&dir).unwrap();
    let mut hint = None;
    let (mut probes, mut rounds, mut missing) = (0, 0, 0u64);
    for _ in 0..4 * rows.len() + 8 {
        grow(a, b, r);
        let msg = tx.advance(reply.as_ref()).unwrap();
        if let Body::Boundary {
            rounds: x,
            probes: p,
        } = &msg
        {
            (rounds, probes) = (*x as usize, *p as usize);
            grow(a, b, r);
            hint = Some(rx.boundary(&msg).unwrap());
            break;
        }
        reply = rx.answer(&msg).unwrap();
        let (Body::Heads { ids, .. } | Body::Probe { ids, .. }) = &msg else {
            panic!()
        };
        let Some(Body::Have { mask }) = &reply else {
            panic!()
        };
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(source::bit(mask, i), a0.contains(id), "frozen A");
            missing += u64::from(!source::bit(mask, i));
        }
    }
    let hint = hint.expect("no boundary");
    let k: Set<OpId> = (0..tx.common.len)
        .map(|i| frozen::name(tx.common.get(i).unwrap()))
        .collect();
    assert!(k.is_subset(&s0) && k.is_subset(&a0));
    let c = down(rows, &k);
    let d: Set<OpId> = s0.difference(&c).copied().collect();
    let gap: Set<OpId> = s0.difference(&a0).copied().collect();
    assert!(gap.is_subset(&d));
    assert!(d.len() <= (2 * gap.len()).saturating_sub(1), "§3 bound");
    assert_eq!((rounds, probes), (reference.rounds, reference.probes));
    assert_eq!(k, reference.common.iter().copied().collect());
    // Both routes list D exactly, by (height, id).
    let diff = x.difference(&tx.common).unwrap();
    let walk = x.walk(&diff, usize::MAX).unwrap().unwrap();
    let scan = x.scan(&diff).unwrap();
    assert_eq!((walk.len, scan.len), (d.len(), d.len()));
    let mut last = None;
    assert_eq!(walk.len, reference.residual.len());
    for (i, &(height, id)) in reference.residual.iter().enumerate() {
        let (p, q) = (walk.get(i).unwrap(), scan.get(i).unwrap());
        assert_eq!(p, q);
        assert_eq!(p, source::ordered(height, id));
        assert!(d.contains(&source::vertex(p)) && last < Some(p));
        last = Some(p);
    }
    if let Body::Hint {
        summary: Summary::Bloom(h),
    } = &hint
    {
        // R \ C exactly, never less.
        let want: Vec<_> = r0.difference(&c).copied().collect();
        assert_eq!(h.count as usize, want.len());
        for id in want {
            assert!(
                receiver::positions(&h.salt.0, id, h.bitmap.0.len())
                    .all(|i| source::bit(&h.bitmap, i))
            );
        }
    }
    drop((diff, walk, scan));
    let t: Set<OpId> = rows
        .iter()
        .filter(|r| s0.contains(&r.id) && source::bit(&va, r.rules as usize))
        .map(|r| r.id)
        .collect();
    let mut offers = tx.plan(&hint, &va, page, 2 << 20).unwrap();
    let any_skipped = offers.skipped.0.iter().any(|&b| b != 0);
    assert!(
        offers.slots.len as u64 >= missing || any_skipped,
        "Lane plan"
    );
    let mut first = true;
    let mut done = false;
    for _ in 0..rows.len() + 4 {
        let mut ended = false;
        for _ in 0..=rows.len() {
            grow(a, b, r);
            let p = offers.page().unwrap();
            let Body::Page { slots, mode, .. } = &p else {
                ended = true;
                break;
            };
            let direct = *mode == deve_model::wire::sync::Mode::Direct;
            let selection = (!direct).then(|| want(&b.reader(), &p).unwrap());
            grow(a, b, r);
            let mut raw = Vec::new();
            for i in 0..64 {
                let Some(Body::Part { bytes, .. }) = offers.part(selection.as_ref(), i).unwrap()
                else {
                    break;
                };
                raw.extend(bytes.0);
            }
            let mut at = 0;
            for (i, s) in slots.iter().enumerate() {
                if let Some(Body::Want { mask }) = &selection
                    && !source::bit(mask, i)
                {
                    continue;
                }
                let row = rows.iter().find(|r| r.id == s.id).unwrap();
                assert_eq!(&raw[at..at + s.length as usize], row.frame);
                at += s.length as usize;
                feed(b, &[row]);
            }
            assert_eq!(at, raw.len());
            for s in slots {
                assert!(b.state(&s.id).unwrap().is_some());
            }
        }
        assert!(ended, "no end");
        if first {
            assert!(t.is_subset(&recorded(b)), "T outside R");
            assert_eq!(
                rx.head_gap().unwrap(),
                !(0..x.heads.len)
                    .all(|i| admitted(b).contains(&frozen::name(x.heads.get(i).unwrap())))
            );
            first = false;
        }
        let f = offers.follow().unwrap();
        match f.batch(&va).unwrap() {
            Some(next) => {
                offers = next;
            }
            None => {
                done = true;
                break;
            }
        }
    }
    if done {
        let now = admitted(a);
        let have = recorded(b);
        for r in rows {
            if now.contains(&r.id) && source::bit(&va, r.rules as usize) {
                assert!(have.contains(&r.id), "lost after follow");
            }
        }
    } else {
        panic!("no tip");
    }
    drop((rx, x, y));
    assert_eq!((pa.usage().0, pa.usage().1), (0, 0));
    assert_eq!((pb.usage().0, pb.usage().1), (0, 0));
}

fn subset(rows: &[Row], r: &mut Rng, keep: usize, junk: usize) -> Vec<usize> {
    // A closed set from random seeds, plus a few without their past.
    let mut set: Set<OpId> = Set::new();
    for _ in 0..keep {
        set.insert(rows[r.n(rows.len())].id);
    }
    let mut out: Vec<usize> = {
        let c = down(rows, &set);
        (0..rows.len())
            .filter(|&i| c.contains(&rows[i].id))
            .collect()
    };
    for _ in 0..junk {
        let i = r.n(rows.len());
        if !out.contains(&i) {
            out.push(i)
        }
    }
    out
}

fn campaign(seed: u64, trials: usize, size: usize, wide: usize) {
    let w = World::build();
    let mut r = Rng(seed);

    for t in 0..trials {
        let v2 = t % 2 == 1;
        let n = size / 2 + r.n(size);
        let rows = history(&w, &mut r, n, v2, 1 + wide);
        let (_da, mut a) = create(Options {
            simulated: if v2 { &[2] } else { &[] },
            ..Default::default()
        });
        let (_db, mut b) = create(Default::default());
        a.set_shadow_oracle(false);
        b.set_shadow_oracle(false);
        let (ka, kb) = (1 + r.n(n / 3), 1 + r.n(n / 6));
        let ia = subset(&rows, &mut r, ka, 0);
        let jb = r.n(6);
        let ib: Vec<usize> = subset(&rows, &mut r, kb, jb)
            .into_iter()
            .filter(|&i| rows[i].rules == 1)
            .collect();
        feed(&mut a, &ia.iter().map(|&i| &rows[i]).collect::<Vec<_>>());
        feed(&mut b, &ib.iter().map(|&i| &rows[i]).collect::<Vec<_>>());
        let mut ma: Vec<usize> = (0..rows.len()).rev().filter(|i| !ia.contains(i)).collect();
        let mut mb: Vec<usize> = (0..rows.len())
            .rev()
            .filter(|&i| !ib.contains(&i) && rows[i].rules == 1)
            .collect();
        ma.truncate(20);
        mb.truncate(20);
        let page = [1, 2, 7, 256][r.n(4)];
        let share = [0, 72, 4096, 1 << 22][r.n(4)];
        one_way(&rows, &mut a, &mut b, &mut r, &mut ma, &mut mb, page, share);
        if !v2 {
            one_way(&rows, &mut b, &mut a, &mut r, &mut mb, &mut ma, page, share);
        }
    }
}

#[test]
fn ninety_small_transcripts() {
    campaign(1, 60, 40, 3);
}
#[test]
fn eighteen_large_transcripts() {
    campaign(2, 12, 500, 2);
}
