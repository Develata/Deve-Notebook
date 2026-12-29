//! Independent v1 histories. No reduction is substituted into the engine.
use crate::{fixture::*, grant_agent};
use deve_core::{At, Engine, Scope, SnapshotPage};
use deve_model::{
    DocId, IntentId, Op, OpId, Payload,
    request::{Command, EditInput, Splice},
};
use std::num::NonZeroUsize;

fn get(e: &Engine, id: OpId) -> Op {
    e.test_reader().at_cut(|cut| cut.op(id)).unwrap().unwrap()
}

fn page(e: &mut Engine, d: DocId, at: At, expected: &str, sources: &[OpId]) {
    let result = e
        .view_get(MAIN, &at, Scope::Document(d), None, NonZeroUsize::MAX)
        .unwrap();
    assert!(result.next.is_none());
    let SnapshotPage::Document(doc) = result.items else {
        panic!()
    };
    assert_eq!(doc.text, expected);
    let ids: Vec<_> = doc.runs.iter().map(|r| r.op).collect();
    assert_eq!(ids, sources);
}

#[test]
fn deleting_the_same_identity_under_three_intent_keys() {
    for (name, key, by_agent) in [
        ("same", 101, false),
        ("other-intent", 102, false),
        ("other-author", 101, true),
    ] {
        let mut e = open(name, true);
        let agent = grant_agent(&mut e);
        let (d, i) = create(&mut e, 101);
        let delete = Command::DocEdit {
            doc: d,
            base: base(key, [i]),
            merge: false,
            input: EditInput::Splices(vec![Splice {
                pos: 0,
                len: 1,
                text: "",
            }]),
        };
        let receipt = if by_agent {
            submit_as(&mut e, 3, AGENT, agent, delete)
        } else {
            submit(&mut e, 3, delete)
        };
        let del = receipt.inline_ops[0].id;
        let ins = get(&e, i);
        let removed = get(&e, del);
        let same = (ins.author, ins.intent) == (removed.author, removed.intent);
        assert_eq!(same, name == "same");
        assert_eq!(removed.parents, [i].into());
        page(&mut e, d, At::Tip, "", &[]);

        // A late concurrent edit still locates its insertion after the hidden character.
        let wire = original(&Op {
            intent: IntentId::from_u64(103),
            parents: [i].into(),
            payload: Payload::Insert {
                pos: 1,
                text: "乙".into(),
            },
            ..ins
        });
        let late = id(&wire);
        receive(&mut e, &[wire], 1, false);
        page(&mut e, d, At::Tip, "乙", &[late]);
        let undo_delete = Command::UndoIntent {
            base: base(104, [del, late]),
            target_author: removed.author,
            target_intent: removed.intent,
        };
        let u = submit(&mut e, 4, undo_delete).inline_ops[0].id;
        assert_eq!(get(&e, u).parents, [del, late].into());
        let mut e = reopen(e, name);
        if same {
            page(&mut e, d, At::Tip, "乙", &[late]);
        } else {
            page(&mut e, d, At::Tip, "仍乙", &[i, late]);
        }
        submit(&mut e, 5, redo(base(105, [u]), &[u]));
        let mut e = reopen(e, name);
        page(&mut e, d, At::Tip, "乙", &[late]);
        page(&mut e, d, At::Frontier([i].into()), "仍", &[i]);
        page(&mut e, d, At::Frontier([del].into()), "", &[]);
        e.close().unwrap();
    }
}

#[test]
fn deleting_each_single_candidate_misses_a_smaller_support() {
    use deve_model::{Frontier, IntentKey};
    for reverse in [false, true] {
        let name = if reverse {
            "support-cba"
        } else {
            "support-abc"
        };
        let mut e = open(name, true);
        let (d, i) = create(&mut e, 101);
        let seed = get(&e, i);
        let target = IntentKey {
            author: seed.author,
            intent: seed.intent,
        };
        let undos = [102, 103, 104].map(|n| {
            original(&Op {
                intent: IntentId::from_u64(n),
                parents: [i].into(),
                payload: Payload::Undo { target },
                ..seed.clone()
            })
        });
        let [u0, u1, u2] = undos.each_ref().map(|f| id(f));
        receive(&mut e, &undos, 3, false);
        let revert = |n, parents: Frontier, mut targets: Vec<OpId>| {
            targets.sort_unstable();
            original(&Op {
                intent: IntentId::from_u64(n),
                parents,
                payload: Payload::Revert { targets },
                ..seed.clone()
            })
        };
        let old = [
            revert(105, [u1].into(), vec![u1]),
            revert(106, [u2].into(), vec![u2]),
        ];
        let [r1, r2] = old.each_ref().map(|f| id(f));
        receive(&mut e, &old, 2, false);
        let roots = Frontier::from([u0, r1, r2]);
        let mut batch = [
            revert(107, roots.clone(), vec![u0]),
            revert(108, roots.clone(), vec![r1, u2]),
            revert(109, roots.clone(), vec![r2, u1]),
        ];
        let names = batch.each_ref().map(|f| id(f));
        if reverse {
            batch.reverse();
        }
        for wire in batch {
            receive(&mut e, &[wire], 1, false);
        }
        let mut e = reopen(e, name);
        page(&mut e, d, At::Tip, "仍", &[i]);
        // Each candidate carries the full old base. All eight cuts are legal.
        for mask in 0..8 {
            let version = if mask == 0 {
                roots.clone()
            } else {
                (0..3)
                    .filter(|j| mask & (1 << j) != 0)
                    .map(|j| names[j])
                    .collect()
            };
            let at = At::Frontier(version);
            if mask == 1 || mask == 7 {
                page(&mut e, d, at, "仍", &[i]);
            } else {
                page(&mut e, d, at, "", &[]);
            }
        }
        e.close().unwrap();
    }
}

#[test]
fn shortcuts_and_transitive_reduction_are_different() {
    for name in ["both", "direct", "via"] {
        let mut e = open(name, true);
        let (d, i) = create(&mut e, 101);
        let u = submit(&mut e, 3, undo(base(102, [i]), 101)).inline_ops[0].id;
        let r = submit(&mut e, 4, redo(base(103, [u]), &[u])).inline_ops[0].id;
        let mut targets = match name {
            "both" => vec![u, r],
            "direct" => vec![u],
            _ => vec![r],
        };
        targets.sort_unstable();
        // Core RedoOps only names Undo. Peer frames can name older Reverts too.
        let mut control = get(&e, r);
        control.intent = IntentId::from_u64(104);
        control.parents = [r].into();
        control.payload = Payload::Revert { targets };
        let wire = original(&control);
        let c = id(&wire);
        receive(&mut e, &[wire], 1, false);
        let mut e = reopen(e, name);
        assert_eq!(get(&e, c), control);
        if name == "via" {
            page(&mut e, d, At::Tip, "", &[]);
        } else {
            page(&mut e, d, At::Tip, "仍", &[i]);
        }
        control.intent = IntentId::from_u64(105);
        control.parents = [c].into();
        control.payload = Payload::Revert { targets: vec![c] };
        receive(&mut e, &[original(&control)], 1, false);
        page(&mut e, d, At::Tip, "仍", &[i]);
        page(&mut e, d, At::Frontier([u].into()), "", &[]);
        e.close().unwrap();
    }
}
