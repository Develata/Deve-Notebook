//! A signed rules-1 witness. Compare the retained facts modulo the names
//! of deleted IDs. Different bodies have different IDs throughout this test.
#![forbid(unsafe_code)]

use deve_ledger::{
    AnchorFault, Descriptor, Ledger, Rejection, Response, State, encode, encode_frame, op_id,
    sign_op,
};
use deve_model::{
    ActorId, Anchor, Frontier, IntentId, IntentKey, NodeId, Op, OpId, Payload, RepoId, SignerKey,
    Target,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::read;

type Ids = BTreeSet<OpId>;

fn fixture(l: &mut Ledger, name: &str) -> OpId {
    let b = read(format!("{name}.body")).unwrap();
    let sig = read(format!("{name}.signature"))
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(
        l.deliver(&encode_frame(&b, &sig)),
        Response::New(State::Admitted)
    );
    op_id(&b)
}

fn send(l: &mut Ledger, o: &Op, want: State) -> OpId {
    let body = encode(o);
    // Public, synthetic B5 D1 test signer.
    let frame = encode_frame(&body, &sign_op(&[2; 32], &body));
    assert_eq!(l.deliver(&frame), Response::New(want));
    op_id(&body)
}

fn before(l: &Ledger, id: OpId, all: bool) -> Ids {
    let op = l.op(&id).unwrap();
    let mut out: Ids = op.parents.iter().copied().collect();
    if all {
        out.extend(op.auth_deps.iter().copied());
    }
    for x in out.clone() {
        out.extend(before(l, x, all));
    }
    out
}

fn maxima(l: &Ledger, ids: &Ids, all: bool) -> Ids {
    ids.iter()
        .fold(ids.clone(), |left, &id| &left - &before(l, id, all))
}

fn height(l: &Ledger, id: OpId, all: bool) -> usize {
    before(l, id, all)
        .iter()
        .map(|&p| 1 + height(l, p, all))
        .max()
        .unwrap_or(usize::from(!all))
}

#[derive(Debug, PartialEq, Eq)]
struct Facts {
    retained: BTreeMap<OpId, Vec<u8>>,
    ids: BTreeSet<char>,
    p_heads: BTreeSet<char>,
    intents: BTreeSet<(ActorId, IntentId)>,
    letters: Vec<(char, u32, char, ActorId, OpId)>,
    // Both heights, rules, then exact per-target tips restricted AFTER traversal.
    boundaries: BTreeMap<char, (usize, usize, u16, Ids)>,
    // There are no proposals, clearers, anchors or local requests at this cut.
}

struct Case {
    facts: Facts,
    y: OpId,
    maxima: BTreeSet<char>,
    old_key_docs: BTreeSet<NodeId>,
    anchor: State,
}

fn initial() -> (Ledger, OpId, OpId, OpId) {
    let pin = RepoId(read("R1").unwrap().try_into().unwrap());
    let descriptor = Descriptor {
        root_key: SignerKey(read("root").unwrap().try_into().unwrap()),
        nonce: [0; 16],
    };
    let mut l = Ledger::new(pin, &descriptor, &[1]).unwrap();
    let g = fixture(&mut l, "g1");
    let a = fixture(&mut l, "c0");
    let t = fixture(&mut l, "t0"); // "ab"
    (l, g, a, t)
}

fn project(
    l: &Ledger,
    a: OpId,
    kept: Ids,
    labels: BTreeMap<OpId, char>,
) -> (Facts, BTreeSet<char>) {
    let cut: Ids = labels.keys().copied().collect();
    let names = |ids: Ids| ids.iter().map(|i| labels[i]).collect::<BTreeSet<_>>();
    let keys = |i| {
        let o = l.op(&i).unwrap();
        (o.author, o.intent)
    };
    let retained = kept
        .iter()
        .map(|i| {
            (
                *i,
                encode_frame(l.kept_body(i).unwrap(), l.kept_signature(i).unwrap()),
            )
        })
        .collect();
    let snap = l.snapshot();
    let letters = snap.docs[&NodeId(a.0)]
        .visible
        .iter()
        .map(|c| {
            let id = c.id.op;
            (
                labels[&id],
                c.id.offset,
                c.value,
                c.author,
                l.op(&id).unwrap().grant.unwrap(),
            )
        })
        .collect();
    // Give the reader MORE than required: the data for every deleted row,
    // including the two later references even when neither is a head.
    let boundaries = cut
        .iter()
        .map(|&id| {
            let outside = &before(l, id, true) & &kept;
            let mut heads = Ids::new();
            for target in kept.iter().map(|i| l.op(i).unwrap().target) {
                let slice = outside
                    .iter()
                    .filter(|i| l.op(i).unwrap().target == target)
                    .copied()
                    .collect();
                heads.extend(maxima(l, &slice, true));
            }
            (
                labels[&id],
                (
                    height(l, id, true),
                    height(l, id, false),
                    l.op(&id).unwrap().rules,
                    heads,
                ),
            )
        })
        .collect();
    let facts = Facts {
        retained,
        ids: labels.values().copied().collect(),
        p_heads: names(maxima(l, &cut, false)),
        intents: cut
            .iter()
            .copied()
            .filter(|i| {
                matches!(
                    l.op(i).unwrap().payload,
                    Payload::Insert { .. } | Payload::Delete { .. }
                )
            })
            .map(keys)
            .collect(),
        letters,
        boundaries,
    };
    let maxima = names(maxima(l, &cut, true));
    (facts, maxima)
}

fn case(linked: bool, extend: bool) -> Case {
    let (mut l, g, a, t) = initial();
    let mut create = l.op(&a).unwrap().clone();
    create.parents = Frontier::from([a]);
    create.intent = IntentId::from_u64(1101);
    let Payload::Move(m) = &mut create.payload else {
        unreachable!()
    };
    m.name = "other.md".into();
    let b = send(&mut l, &create, State::Admitted);

    let mut k = l.op(&t).unwrap().clone();
    k.target = Target::Doc(NodeId(b.0));
    k.intent = IntentId::from_u64(1102);
    k.auth_deps = Frontier::from([b]);
    k.author.0[0] = b'E'; // g1 names both E and P.
    let z = send(&mut l, &k, State::Admitted);

    // x on A shares E's key with z on B. y is by P. Only y's evidence
    // differs. The two deletes always read the exact same parent text.
    k.target = Target::Doc(NodeId(a.0));
    k.parents = Frontier::from([t]);
    k.auth_deps = Frontier::root();
    k.payload = Payload::Delete { pos: 0, len: 1 };
    let x = send(&mut l, &k, State::Admitted);
    let mut op = l.op(&t).unwrap().clone();
    op.parents = Frontier::from([t]);
    op.auth_deps = if linked {
        Frontier::from([z, x])
    } else {
        Frontier::from([z])
    };
    op.intent = IntentId::from_u64(1103);
    op.payload = Payload::Delete { pos: 1, len: 1 };
    let y = send(&mut l, &op, State::Admitted);
    assert_eq!(height(&l, x, true), height(&l, z, true));
    assert_eq!(before(&l, y, false), Ids::from([t]));
    assert_eq!(l.text(&NodeId(a.0)).as_deref(), Some(""));

    let mut labels = BTreeMap::from([(x, 'x'), (y, 'y'), (t, 't')]);
    if extend {
        op.parents = Frontier::from([x, y]);
        op.auth_deps = Frontier::root();
        op.intent = IntentId::from_u64(1104);
        op.payload = Payload::Insert {
            pos: 0,
            text: "!".into(),
        };
        labels.insert(send(&mut l, &op, State::Admitted), 's');
    }
    let (facts, maxima) = project(&l, a, Ids::from([g, a, b, z]), labels);
    let keys = |i| {
        let o = l.op(&i).unwrap();
        (o.author, o.intent)
    };
    let old_key_docs = before(&l, y, true)
        .into_iter()
        .filter(|&i| keys(i) == keys(x))
        .map(|i| match l.op(&i).unwrap().target {
            Target::Doc(d) => d,
            _ => unreachable!(),
        })
        .collect();
    // Test an independent, late question with a real admission outcome.
    op.target = Target::Repository;
    op.intent = IntentId::from_u64(1105);
    op.parents = Frontier::from([g]);
    op.auth_deps = Frontier::from([x, y]);
    op.payload = Payload::Anchor(Anchor {
        name: "both".into(),
        message: String::new(),
        frontier: Frontier::from([x, y]),
    });
    let want = if linked {
        State::Rejected(Rejection::InvalidAnchor(AnchorFault::NotAntichain))
    } else {
        State::Admitted
    };
    let id = send(&mut l, &op, want);
    Case {
        facts,
        y,
        maxima,
        old_key_docs,
        anchor: l.state(&id).unwrap(),
    }
}

#[test]
fn two_deleted_heads_and_a_late_question() {
    for extended in [false, true] {
        let a = case(false, extended);
        let b = case(true, extended);
        assert_ne!(a.y, b.y);
        assert_eq!(a.facts, b.facts);
        assert_eq!(
            a.facts.p_heads,
            if extended {
                BTreeSet::from(['s'])
            } else {
                BTreeSet::from(['x', 'y'])
            }
        );
        assert_eq!(
            a.maxima,
            if extended {
                BTreeSet::from(['s'])
            } else {
                BTreeSet::from(['x', 'y'])
            }
        );
        assert_eq!(
            b.maxima,
            if extended {
                BTreeSet::from(['s'])
            } else {
                BTreeSet::from(['y'])
            }
        );
        assert_eq!(a.old_key_docs.len(), 1);
        assert!(a.old_key_docs.is_subset(&b.old_key_docs));
        assert_eq!(b.old_key_docs.len(), 2);
        assert_ne!(a.anchor, b.anchor);
        println!(
            "extended={extended} normalized facts agree, key docs 1/2, anchor {:?}/{:?}",
            a.anchor, b.anchor
        );
    }
}

#[test]
fn knowing_the_ledger_heads_does_not_determine_the_text_base() {
    let trial = |parent| {
        let (mut l, g, a, t) = initial();
        let mut o = l.op(&t).unwrap().clone();
        let target = IntentKey {
            author: o.author,
            intent: o.intent,
        };
        o.intent = IntentId::from_u64(1201);
        let x = send(&mut l, &o, State::Admitted);
        o.intent = IntentId::from_u64(1202);
        o.payload = Payload::Undo { target };
        (o.parents, o.auth_deps) = if parent {
            (Frontier::from([t, x]), Frontier::root())
        } else {
            (Frontier::from([t]), Frontier::from([x]))
        };
        let y = send(&mut l, &o, State::Admitted);
        assert_eq!(l.text(&NodeId(a.0)).as_deref(), Some("ab"));
        let (mut facts, tops) = project(
            &l,
            a,
            Ids::from([g, a]),
            BTreeMap::from([(x, 'x'), (y, 'y'), (t, 't')]),
        );
        assert_eq!(tops, BTreeSet::from(['y']));
        assert_eq!(facts.letters.len(), 2);
        assert!(facts.letters.iter().all(|c| c.0 == 'x'));
        let replay = std::mem::take(&mut facts.p_heads);
        o.intent = IntentId::from_u64(1203);
        o.parents = Frontier::from([y]);
        o.auth_deps = Frontier::root();
        o.payload = Payload::Insert {
            pos: 1,
            text: "!".into(),
        };
        let want = if parent {
            State::Admitted
        } else {
            State::Rejected(Rejection::OutOfRange)
        };
        let id = send(&mut l, &o, want);
        if parent {
            assert_eq!(l.text(&NodeId(a.0)).as_deref(), Some("a!b"));
        }
        (y, facts, replay, l.state(&id).unwrap())
    };
    let (y0, a, p0, r0) = trial(false);
    let (y1, b, p1, r1) = trial(true);
    assert_ne!(y0, y1);
    assert_eq!(a, b);
    assert_eq!(p0, BTreeSet::from(['x', 'y']));
    assert_eq!(p1, BTreeSet::from(['y']));
    println!("L heads equal, P heads differ, insert {r0:?}/{r1:?}");
}
