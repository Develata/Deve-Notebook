//! Runs event lists through the public kernels and prints their counters.
//!
//! Input, one history: `H tree|text|textref LIMIT`, then one line per event
//! `id kind parents key targets pos len`, then `.`. LIMIT is the length up to
//! which a cover is kept as a list, `-` for the product's. Membership is asked
//! of an oracle that walks the graph. Short histories are also compared with
//! the live tree and with the reference interpreter of the text kernel.

use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeLoad, TreeReplica};
use deve_crdt::{LogCorrupt, ReplayPast, testkit::with_listed_covers};
use deve_model::*;
use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead;

#[derive(Default)]
struct Past {
    parents: BTreeMap<OpId, Vec<OpId>>,
    asked: u64,
}
impl ReplayPast for Past {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        self.asked += 1;
        let mut seen = BTreeSet::new();
        let mut stack = self.parents[&event].clone();
        while let Some(o) = stack.pop() {
            if o == candidate {
                return Ok(true);
            }
            if seen.insert(o) {
                stack.extend(&self.parents[&o]);
            }
        }
        Ok(false)
    }
}

struct Ev {
    id: u64,
    kind: char,
    parents: Vec<u64>,
    key: u64,
    targets: Vec<u64>,
    pos: u32,
    len: u32,
}
fn ids(s: &str) -> Vec<u64> {
    s.split(',')
        .filter(|x| !x.is_empty())
        .map(|x| x.parse().unwrap())
        .collect()
}
fn key(k: u64) -> IntentKey {
    IntentKey {
        author: ActorId::from_u64(7),
        intent: IntentId::from_u64(k),
    }
}
fn front(v: &[u64]) -> Frontier {
    v.iter().map(|&p| OpId::from_u64(p)).collect()
}
fn targets(v: &[u64]) -> Vec<OpId> {
    let mut t: Vec<OpId> = v.iter().map(|&p| OpId::from_u64(p)).collect();
    t.sort();
    t
}
fn text(e: &Ev) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(e.id),
        author: ActorId::from_u64(7),
        intent: IntentId::from_u64(e.key),
        text_parents: front(&e.parents),
        auth_deps: Frontier::root(),
        op: match e.kind {
            'I' => TextOp::Insert {
                pos: e.pos,
                text: "x".repeat(e.len as usize),
            },
            'D' => TextOp::Delete {
                pos: e.pos,
                len: e.len,
            },
            'U' => TextOp::Undo { target: key(e.key) },
            _ => TextOp::Revert {
                targets: targets(&e.targets),
            },
        },
    }
}
fn tree(e: &Ev) -> TreeEvent {
    TreeEvent {
        id: OpId::from_u64(e.id),
        author: ActorId::from_u64(7),
        intent: IntentId::from_u64(e.key),
        parents: front(&e.parents),
        op: match e.kind {
            'I' | 'D' => TreeOp::Move(TreeMove {
                child: NodeRef::New(NodeKind::Dir),
                new_parent: NodeId::ROOT,
                name: format!("n{}", e.id),
            }),
            'U' => TreeOp::Undo { target: key(e.key) },
            _ => TreeOp::Revert {
                targets: targets(&e.targets),
            },
        },
    }
}

fn run(kind: &str, limit: Option<usize>, evs: &[Ev]) {
    let mut past = Past::default();
    for e in evs {
        past.parents.insert(
            OpId::from_u64(e.id),
            front(&e.parents).iter().copied().collect(),
        );
    }
    let mut go = || match kind {
        "tree" => {
            let mut load = TreeLoad::default();
            let mut live = MoveTree::default();
            for e in evs {
                load.apply_admitted(&tree(e), &mut past).unwrap();
            }
            let (t, c) = load.finish_counted();
            let t = t.unwrap();
            if evs.len() < 200 {
                for e in evs {
                    live.apply(&tree(e)).unwrap();
                }
                assert!(t == live);
            }
            println!(
                "questions={} visits={}",
                c.past_questions, c.stored_cover_steps
            );
        }
        _ => {
            let mut r = EgWalkerText::new();
            for e in evs {
                r.apply_admitted(&text(e), &mut past).unwrap();
            }
            if evs.len() < 60 || kind == "textref" {
                let mut a = ReferenceText::default();
                for e in evs {
                    a.apply(&text(e)).unwrap();
                }
                assert!(a.visible() == r.visible() && a.undone() == r.undone());
            }
            let (c, s) = (r.replay_counters(), r.stats());
            println!(
                "questions={} visits={} entries={} retreats={} advances={} fast={} walked={} rebuilds={} replayed={} clears={} bases_rejected={} heap={} records={}",
                c.past_questions,
                c.stored_cover_steps,
                s.control_edges,
                s.retreats,
                s.advances,
                s.fast_path,
                s.walked,
                s.rebuilds,
                s.replayed,
                s.clears,
                s.bases_rejected,
                r.heap_bytes(),
                r.internal_records().unwrap_or(0)
            );
            if kind == "textref" {
                let v: Vec<String> = r.visible().iter().map(|c| format!("{:?}", c.id)).collect();
                println!("doc={}", v.join("|"));
            }
        }
    };
    match limit {
        None => go(),
        Some(l) => with_listed_covers(l, go),
    }
}

fn main() {
    let mut head: Option<(String, Option<usize>)> = None;
    let mut evs = vec![];
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let f: Vec<&str> = line.split(' ').collect();
        match f[0] {
            "H" => head = Some((f[1].into(), f[2].parse().ok())),
            "." => {
                let (k, l) = head.take().unwrap();
                run(&k, l, &evs);
                evs.clear();
            }
            _ => evs.push(Ev {
                id: f[0].parse().unwrap(),
                kind: f[1].chars().next().unwrap(),
                parents: ids(f[2]),
                key: f[3].parse().unwrap(),
                targets: ids(f[4]),
                pos: f[5].parse().unwrap(),
                len: f[6].parse().unwrap(),
            }),
        }
    }
}
