//! Erase routing markers only after admission. Keep each original edit's own past.
use super::{Graph, signed::*};
use deve_crdt::text::{self, EgWalkerText, ReferenceText, TextReplica, VisibleChar};
use deve_model::{ActorId, Frontier, IntentId, IntentKey, TextEvent, TextOp};

impl Graph {
    fn text_ids(&self, h: Id) -> Set {
        self.nodes[&h]
            .data
            .iter()
            .copied()
            .filter(|x| !self.nodes[x].items.is_empty())
            .collect()
    }

    fn intent(&self, owner: Id, id: Id) -> IntentKey {
        IntentKey {
            author: ActorId::from_u64(self.nodes[&owner].actor.into()),
            intent: IntentId(id.0[..16].try_into().unwrap()),
        }
    }

    fn event(&self, owner: Id, id: Id) -> TextEvent {
        let n = &self.nodes[&owner];
        let key = self.intent(owner, id);
        let mut past = self.text_ids(owner);
        past.remove(&owner);
        let text_parents = past
            .iter()
            .copied()
            .filter(|x| {
                !past
                    .iter()
                    .any(|y| y != x && self.nodes[y].data.contains(x))
            })
            .flat_map(|i| self.nodes[&i].items.keys().copied())
            .collect();
        let op = match n.items[&id].action {
            Action::Put(c) => TextOp::Insert {
                pos: 0,
                text: c.to_string(),
            },
            Action::Undo(i) => TextOp::Undo {
                target: self.intent(i, i),
            },
            Action::Revert(i) => TextOp::Revert { targets: vec![i] },
            Action::Import => unreachable!(),
        };
        TextEvent {
            id,
            author: key.author,
            intent: key.intent,
            text_parents,
            auth_deps: Frontier::root(),
            op,
        }
    }

    pub fn view(&self, h: Id) -> Vec<VisibleChar> {
        let ids = self.text_ids(h);
        let events: Vec<_> = self
            .order
            .iter()
            .filter(|i| ids.contains(i))
            .flat_map(|&x| self.nodes[&x].items.keys().map(move |&k| self.event(x, k)))
            .collect();
        let intents: std::collections::BTreeSet<_> =
            events.iter().map(|e| (e.author, e.intent)).collect();
        assert_eq!(intents.len(), events.len());
        assert_eq!(
            events.iter().map(|e| e.id).collect::<Set>().len(),
            events.len()
        );
        let mut eg = EgWalkerText::default();
        for e in &events {
            eg.apply(e).unwrap();
        }
        let reference = text::replay::<ReferenceText>(&events).unwrap();
        assert_eq!(eg.visible(), reference.visible());
        assert_eq!(eg.control(), reference.control());
        assert_eq!(eg.undone(), reference.undone());
        eg.visible()
    }

    pub fn expect(&self, h: Id, want: &str) {
        assert_eq!(text::to_string(&self.view(h)), want);
    }

    pub fn check(&self, case: &str) {
        let rule = self.policy();
        let mut copy = Self::new(rule);
        let mut queue: Vec<_> = self.order.iter().copied().rev().collect();
        let mut waiting = 0;
        while !queue.is_empty() {
            let size = queue.len();
            queue.retain(|&id| {
                let p = self.packets[&id].clone();
                match copy.add(p.clone()) {
                    Ok(actual) => {
                        assert_eq!(id, actual);
                        assert_eq!(copy.add(p), Ok(id));
                        false
                    }
                    Err("missing") => {
                        waiting += 1;
                        true
                    }
                    Err(e) => panic!("unexpected rejection: {e}"),
                }
            });
            assert!(queue.len() < size);
        }
        assert!(waiting > 0);
        assert_eq!(copy.order.len(), self.order.len());
        for (&id, old) in &self.nodes {
            let new = &copy.nodes[&id];
            assert_eq!(new.data, old.data);
            assert_eq!(new.carry, old.carry);
            assert_eq!(new.items, old.items);
            assert_eq!(copy.view(id), self.view(id));
        }
        println!(
            "{case} {rule:?}: packets={}, versions={}, deferred={waiting}",
            self.order.len(),
            self.nodes.len()
        );
    }
}
