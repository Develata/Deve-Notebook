//! Lower only the view's replay data, keeping the original parents of
//! each item. No branch, grant or transaction semantics in the kernels.

use super::Study;
use crate::kernels::{same_text, same_tree, text_event, tree_event};
use adoption_model::op::{Dag, Kind, Set};
use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeReplica};
use deve_model::{NodeKind, NodeRef, TreeOp};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub struct Replica {
    seen: Set,
    docs: BTreeMap<Dag, (EgWalkerText, ReferenceText)>,
    tree: MoveTree,
}

impl Replica {
    /// Two private schedules. Among ready cells pick the smallest
    /// creation index in one pass and the largest in the other.
    pub fn verify(s: &Study, data: Set) {
        for reverse in [false, true] {
            assert!(Self::default().publish(s, data, reverse));
        }
    }

    pub fn publish(&mut self, s: &Study, data: Set, reverse: bool) -> bool {
        let h = &s.h;
        if !self.seen.within(data)
            || !s.closed_data(data)
            || data
                .iter()
                .any(|i| !(h.op(i).parents | h.creating_move(i)).within(data))
        {
            return false;
        }
        let mut next = self.clone();
        while next.seen != data {
            let mut ready = (data - next.seen)
                .iter()
                .filter(|&i| (h.op(i).parents | h.creating_move(i)).within(next.seen));
            let i = if reverse {
                ready.next_back()
            } else {
                ready.next()
            }
            .expect("acyclic");
            let op = h.op(i);
            assert!(
                !matches!(op.kind, Kind::Decline { .. }),
                "not representable in v1"
            );
            match op.dag {
                Dag::Repo => panic!("receipt in replay data"),
                Dag::Tree => {
                    let mut event = tree_event(h, op);
                    if s.documents.has(i) {
                        let TreeOp::Move(m) = &mut event.op else {
                            panic!("document creator")
                        };
                        assert!(matches!(m.child, NodeRef::New(_)));
                        m.child = NodeRef::New(NodeKind::Doc);
                    }
                    next.tree.apply(&event).unwrap();
                }
                doc => {
                    let (fast, reference) = next.docs.entry(doc).or_default();
                    let edit = text_event(h, op);
                    fast.apply(&edit).unwrap();
                    reference.apply(&edit).unwrap();
                }
            }
            next.seen = next.seen.with(i);
        }
        next.check(s, data);
        *self = next;
        true
    }

    pub fn check(&self, s: &Study, data: Set) {
        assert_eq!(self.seen, data);
        let h = &s.h;
        same_tree(h, h.in_dag(data, Dag::Tree), &self.tree);
        for (&doc, (fast, reference)) in &self.docs {
            let items = h.in_dag(data, doc);
            same_text(h, items, doc, fast);
            same_text(h, items, doc, reference);
            assert_eq!(h.order_by_definition(items, doc), h.full_order(items, doc));
        }
    }
}
