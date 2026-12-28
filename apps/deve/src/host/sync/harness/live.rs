use super::*;
use deve_ledger::{State, store::Pending};
use deve_model::{BranchId, NodeId, NodeKind, NodeRef, OpId, Payload, Target, TreeMove};
use deve_model::{IntentId, IntentKey};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

struct Rng(Cell<u64>);
impl Rng {
    fn new(s: u64) -> Self {
        Self(Cell::new(s.wrapping_mul(0x9E3779B97F4A7C15) | 1))
    }
    fn below(&self, n: u64) -> u64 {
        let mut x = self.0.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0.set(x);
        (x >> 11) % n
    }
}
fn sign(op: deve_model::Op) -> support::Signed {
    let body = deve_ledger::encode(&op);
    support::Signed {
        id: deve_ledger::op_id(&body),
        signature: deve_ledger::sign_op(&support::seed("D1"), &body),
        op,
        body,
    }
}
/// One local op whose parents are this host's heads.
fn local_op(w: &support::World, h: &Host, r: &Rng, n: u64) -> support::Signed {
    let mut op = w.get("t0").op.clone();
    op.intent = IntentId::from_u64(n);
    let tree = h
        .reader
        .at_cut(|v| v.heads(Target::Tree, BranchId::MAIN))
        .unwrap();
    if r.below(5) == 0 {
        op.target = Target::Tree;
        op.parents = tree;
        op.auth_deps = Default::default();
        op.payload = Payload::Move(TreeMove {
            child: if r.below(2) == 0 {
                NodeRef::New(NodeKind::Doc)
            } else {
                NodeRef::Existing(NodeId(w.id("c0").0))
            },
            new_parent: NodeId::ROOT,
            name: format!("n{n}.md"),
        });
        return sign(op);
    }
    let branch = if r.below(3) == 0 {
        support::branch("B")
    } else {
        BranchId::MAIN
    };
    let doc = NodeId(w.id("c0").0);
    op.target = Target::Doc(doc);
    op.branch = branch;
    let main = h
        .reader
        .at_cut(|v| v.heads(Target::Doc(doc), BranchId::MAIN))
        .unwrap();
    let mut heads = h
        .reader
        .at_cut(|v| v.heads(Target::Doc(doc), branch))
        .unwrap();
    if heads.iter().next().is_none() {
        heads = main;
    }
    op.parents = heads.clone();
    op.auth_deps = Default::default();
    let len = h
        .reader
        .at_cut(|v| {
            Ok(v.text_view(doc, &heads, branch)?
                .unwrap()
                .0
                .text()
                .chars()
                .count())
        })
        .unwrap();
    op.payload = match r.below(6) {
        0 if len > 0 => Payload::Delete {
            pos: r.below(len as u64) as u32,
            len: 1,
        },
        1 => Payload::Undo {
            target: IntentKey {
                author: support::actor("P"),
                intent: w.get("t0").op.intent,
            },
        },
        _ => Payload::Insert {
            pos: r.below(len as u64 + 1) as u32,
            text: format!("{n};"),
        },
    };
    sign(op)
}
async fn put(h: &Host, x: &support::Signed) -> Option<State> {
    let data = frame(x);
    h.worker
        .queue
        .visit(&Default::default(), false, move |engine| {
            engine.deliver_product_slice(&[&data], Default::default(), &|| Some(1))?;
            Ok(())
        })
        .await
        .unwrap();
    h.reader.at_cut(|v| v.record_state(x.id)).unwrap()
}
#[derive(PartialEq, Debug, Default)]
struct Whole {
    admitted: BTreeSet<OpId>,
    pending: BTreeMap<OpId, String>,
    heads: BTreeSet<(String, String, OpId)>,
    texts: BTreeMap<String, String>,
}
impl Whole {
    /// Each side has recorded all that the other has admitted.
    fn covered(&self, other: &Self, what: &str) {
        assert!(
            self.admitted.is_subset(&other.recorded()),
            "{what}: the right lacks an op"
        );
        assert!(
            other.admitted.is_subset(&self.recorded()),
            "{what}: the left lacks an op"
        );
    }
    fn recorded(&self) -> BTreeSet<OpId> {
        self.admitted
            .iter()
            .copied()
            .chain(self.pending.keys().copied())
            .collect()
    }
}
fn whole(r: &Reader) -> Whole {
    r.at_cut(|v| {
        let mut out = Whole::default();
        let mut docs = BTreeSet::new();
        v.visit_raw_heads(|t, b, id| {
            out.heads.insert((format!("{t:?}"), format!("{b:?}"), id));
            if let Target::Doc(d) = t {
                docs.insert((d, b));
            }
            Ok(true)
        })?;
        let mut ids = vec![];
        v.visit_pending_ids(100_000, |id| {
            ids.push(id);
            true
        })?;
        for id in ids {
            out.pending.insert(id, format!("{:?}", v.record_state(id)?));
        }
        for t in [Target::Repository, Target::Tree]
            .into_iter()
            .chain(docs.iter().map(|d| Target::Doc(d.0)))
        {
            v.visit_history(t, None, |_, id| {
                out.admitted.insert(id);
                Ok(true)
            })?;
        }
        for (d, b) in docs {
            let heads = v.heads(Target::Doc(d), b)?;
            if let Some((t, _)) = v.text_view(d, &heads, b)? {
                out.texts.insert(format!("{d:?}{b:?}"), t.text());
            }
        }
        Ok(out)
    })
    .unwrap()
}

// A cut and a restricted attempt precede a clean connection. Keep editing
// on both sides while the link is up, then compare durable state.
#[test]
fn random_live() {
    for seed in 1..=4 {
        run(async {
            let r = Rng::new(seed);
            let w = support::World::build();
            let small = seed % 2 == 0;
            let a = Host::new(&["g1", "c0", "t0"]);
            let b = Host::limited(&["g1", "c0", "t0"], small.then_some(12));
            for n in 1..=3 {
                let (mut x, _) = a.session(EndPoint::Dialler, n);
                let (mut y, _) = b.session(EndPoint::Acceptor, n);
                x.slots = [1, 3, 256][r.below(3) as usize];
                y.slots = [1, 3, 256][r.below(3) as usize];
                if n == 1 {
                    let remaining = Cell::new(2 + r.below(6));
                    let peer = if r.below(2) == 0 { &mut x } else { &mut y };
                    peer.handoff = Box::new(move |_| {
                        remaining.set(remaining.get() - 1);
                        remaining.get() != 0
                    });
                } else if n == 2 {
                    y.caps = Pending { rows: 0, bytes: 0 };
                }
                let followers = [x.follower.clone(), y.follower.clone()];
                let [tx, rx] = Link::pair();
                let first = start(x, tx, false);
                let second = start(y, rx, true);
                for i in 0..8 {
                    let h = if r.below(2) == 0 { &a } else { &b };
                    let op = local_op(&w, h, &r, 10_000 + 100 * u64::from(n) + i);
                    assert!(put(h, &op).await.is_some());
                }
                if n == 3 {
                    for _ in 0..500_000 {
                        if followers.iter().all(|f| f.idle()) {
                            break;
                        }
                        tokio::task::yield_now().await;
                    }
                    assert!(followers.iter().all(|f| f.idle()), "seed {seed}");
                    let (p, q) = (whole(&a.reader), whole(&b.reader));
                    if small {
                        p.covered(&q, "small replica");
                    } else {
                        assert_eq!(p, q, "seed {seed}");
                    }
                }
                if n != 1 {
                    first.abort();
                }
                if let Err(e) = first.await {
                    assert!(e.is_cancelled());
                }
                let _ = second.await.unwrap();
            }
            a.close();
            b.close();
        });
    }
}

#[test]
fn ring_and_line() {
    for ring in [false, true] {
        run(async {
            let r = Rng::new(if ring { 7 } else { 13 });
            let w = support::World::build();
            let hosts = [
                Host::new(&["g1", "c0", "t0"]),
                Host::new(&["g1"]),
                Host::new(&["g1", "c0", "t0"]),
            ];
            let mut tasks = vec![];
            for i in 0..if ring { 3 } else { 2 } {
                let (mut x, _) = hosts[i].session(EndPoint::Dialler, i as u8);
                let (mut y, _) = hosts[(i + 1) % 3].session(EndPoint::Acceptor, i as u8);
                x.slots = 1 + r.below(4) as usize;
                y.slots = 1 + r.below(4) as usize;
                let [tx, rx] = Link::pair();
                tasks.push(start(x, tx, false));
                tasks.push(start(y, rx, true));
            }
            for i in 0..12 {
                let h = &hosts[2 * (i % 2)];
                put(h, &local_op(&w, h, &r, 50_000 + i as u64)).await;
            }
            let mut agreed = false;
            for _ in 0..2000 {
                assert!(tasks.iter().all(|t| !t.is_finished()));
                let [a, b, c] = hosts.each_ref().map(|h| whole(&h.reader));
                if a == b && b == c {
                    agreed = true;
                    break;
                }
                for _ in 0..64 {
                    tokio::task::yield_now().await;
                }
            }
            assert!(agreed);
            for t in &tasks {
                t.abort();
            }
            for t in tasks {
                let _ = t.await;
            }
            for h in hosts {
                h.close();
            }
        });
    }
}
