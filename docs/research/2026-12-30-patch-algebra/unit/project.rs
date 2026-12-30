//! Private differential oracle. Project the same admitted whole decisions to
//! scope-local v1 controls, never use those independent controls as sync input.
use crate::{baseline, cuts::*, fixture::*, signed::*, store::Snapshot, wire::*};
use deve_core::{At, Engine};
use deve_model::{Frontier, IntentId, IntentKey, Op, OpId, Payload};
use std::collections::BTreeMap;

type Index = BTreeMap<(Id, usize), OpId>;

fn roots(e: &Engine, all: Frontier) -> Frontier {
    e.test_reader()
        .at_cut(|c| c.maximal_l(&all))
        .unwrap()
        .unwrap()
}

fn version(e: &Engine, old: [OpId; 3], selected: &Members, slots: &Index) -> Frontier {
    let extra = slots
        .iter()
        .filter(|((id, _), _)| selected.contains_key(id))
        .map(|(_, id)| *id);
    roots(e, old.into_iter().chain(extra).collect())
}

pub fn compare(
    name: &str,
    context: Id,
    snapshot: &Snapshot,
    cuts: &[Version],
    fork: &Version,
) -> Index {
    let (mut e, nodes, old) = pair(name);
    let h = &snapshot.history;
    let mut slots = Index::new();
    for wire in &snapshot.frames {
        let (unit, rec) = decode(context, wire).unwrap();
        let mut batch = Vec::new();
        for (j, base) in old.into_iter().enumerate() {
            if rec.action.slots() & (1 << j) == 0 {
                continue;
            }
            let seed = read(&e, base);
            let same = h
                .past(unit)
                .iter()
                .filter_map(|id| slots.get(&(*id, j)).copied());
            let parents = roots(&e, std::iter::once(base).chain(same).collect());
            let payload = match rec.action {
                Action::Hide(_) => Payload::Undo {
                    target: IntentKey {
                        author: seed.author,
                        intent: IntentId::from_u64(101),
                    },
                },
                Action::Cancel(t, _) => Payload::Revert {
                    targets: vec![slots[&(t, j)]],
                },
                Action::Fork => unreachable!(),
            };
            let raw = original(&Op {
                intent: IntentId::from_u64(500 + u64::try_from(rec.nonce).unwrap()),
                parents,
                auth_deps: Frontier::root(),
                payload,
                ..seed
            });
            assert!(slots.insert((unit, j), id(&raw)).is_none());
            batch.push(raw);
        }
        if !batch.is_empty() {
            receive(&mut e, &batch, batch.len(), false)
        }
    }
    let mut e = reopen(e, name);
    for v in cuts {
        let projected = version(&e, old, &h.members(v).unwrap(), &slots);
        baseline::check(
            &mut e,
            nodes,
            old,
            At::Frontier(projected),
            h.image(v).unwrap(),
        );
    }

    // Continue writing on a fork with x hidden. Its evidence includes a
    // main-line recovery of x. The new edit must not inherit that recovery.
    let pin = h.members(fork).unwrap();
    let text = old[0];
    let parent = roots(
        &e,
        std::iter::once(text)
            .chain(
                slots
                    .iter()
                    .filter(|((id, j), _)| *j == 0 && pin.contains_key(id))
                    .map(|(_, x)| *x),
            )
            .collect(),
    );
    let typed = insertion(&read(&e, text), MAIN, 911, '新', parent, Frontier::root());
    let new = id(&typed);
    let before = version(&e, old, &pin, &slots);
    receive(&mut e, &[typed], 1, false);
    let mut e = reopen(e, name);
    let after = roots(&e, before.iter().copied().chain([new]).collect());
    let [left, right, a, b] = nodes;
    page(&mut e, left, At::Frontier(after.clone()), "新", new);
    page(&mut e, right, At::Frontier(after.clone()), "乙", old[1]);
    parents(&mut e, At::Frontier(after), a, b, true);
    baseline::check(&mut e, nodes, old, At::Frontier(before), 5);
    e.close().unwrap();
    slots
}
