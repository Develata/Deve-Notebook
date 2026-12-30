//! Frozen B5 originals, distributed as incomplete transfer batches.
//! Only Ledger::deliver determines admission. No product code or wire changes.
#![forbid(unsafe_code)]
use deve_ledger::{Descriptor, Ledger, Response, State, encode_frame};
use deve_model::{NodeId, OpId, RepoId, SignerKey};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::read;

fn empty() -> Ledger {
    let pin = RepoId(read("R1").unwrap().try_into().unwrap());
    let root_key = SignerKey(read("root").unwrap().try_into().unwrap());
    Ledger::new(
        pin,
        &Descriptor {
            root_key,
            nonce: [0; 16],
        },
        &[1],
    )
    .unwrap()
}

struct Row {
    id: OpId,
    frame: Vec<u8>,
}

fn load(name: &str) -> Row {
    let id = OpId(read(format!("{name}.op_id")).unwrap().try_into().unwrap());
    let body = read(format!("{name}.body")).unwrap();
    let sig = read(format!("{name}.signature"))
        .unwrap()
        .try_into()
        .unwrap();
    Row {
        id,
        frame: encode_frame(&body, &sig),
    }
}

#[derive(Debug, Default)]
struct Needed {
    present: BTreeSet<OpId>,
    frontier: BTreeSet<OpId>,
}

fn walk(l: &Ledger, head: OpId) -> Needed {
    let mut out = Needed::default();
    let mut stack = vec![head];
    while let Some(x) = stack.pop() {
        if let Some(op) = l.op(&x) {
            if out.present.insert(x) {
                stack.extend(op.parents.iter().chain(op.auth_deps.iter()).copied());
            }
        } else {
            out.frontier.insert(x);
        }
    }
    out
}

fn frozen(l: &Ledger, head: OpId) -> Option<Ledger> {
    let needed = walk(l, head);
    if !needed.frontier.is_empty()
        || needed
            .present
            .iter()
            .any(|id| l.state(id) != Some(State::Admitted))
    {
        return None;
    }
    let mut selected = empty();
    for id in needed.present {
        let bytes = encode_frame(l.kept_body(&id)?, l.kept_signature(&id)?);
        assert!(matches!(selected.deliver(&bytes), Response::New(_)));
    }
    assert_eq!(selected.state(&head), Some(State::Admitted));
    Some(selected)
}

type Rows = BTreeMap<&'static str, Row>;
fn rows() -> Rows {
    [
        "g1", "c0", "t0", "g2", "k1", "uA", "uP", "v1", "tX", "g7", "e1",
    ]
    .into_iter()
    .map(|n| (n, load(n)))
    .collect()
}

fn take(l: &mut Ledger, r: &Rows, names: &[&str]) {
    for name in names {
        let op = &r[name];
        assert!(matches!(
            l.deliver(&op.frame),
            Response::New(_) | Response::Duplicate(_)
        ));
        assert_eq!(
            encode_frame(
                l.kept_body(&op.id).unwrap(),
                l.kept_signature(&op.id).unwrap()
            ),
            op.frame
        );
    }
}

// Independent direct dependencies from B5 §F, without decoding frame bytes.
// Include tX as an available but off-target concurrent event.
const NAMES: [&str; 9] = ["g1", "c0", "t0", "g2", "k1", "uA", "uP", "v1", "tX"];
const DEPS: [&[usize]; 9] = [&[], &[0], &[1], &[], &[2, 3], &[4], &[2], &[5, 6], &[2]];

#[test]
fn every_partial_supply() {
    let r = rows();
    let id = |i: usize| r[NAMES[i]].id;
    let mut baseline = empty();
    take(&mut baseline, &r, &NAMES[..8]);
    let expected = baseline.snapshot();
    assert_eq!(baseline.text(&NodeId(id(1).0)).as_deref(), Some("zab"));
    let mut complete = 0;
    for mask in 0_u16..512 {
        let has = |i: usize| mask & (1 << i) != 0;
        let mut l = empty();
        for i in (0..9).rev().filter(|&i| has(i)) {
            take(&mut l, &r, &[NAMES[i]]);
        }
        let mut reached = BTreeSet::from([7]);
        for i in (0..8).rev() {
            if reached.contains(&i) && has(i) {
                reached.extend(DEPS[i]);
            }
        }
        let known = walk(&l, id(7));
        let required = |want| {
            reached
                .iter()
                .copied()
                .filter(|&i| has(i) == want)
                .map(id)
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(known.frontier, required(false));
        assert_eq!(known.present, required(true));
        let ok = mask & 255 == 255;
        assert_eq!(l.state(&id(7)) == Some(State::Admitted), ok);
        let selected = frozen(&l, id(7));
        assert_eq!(selected.is_some(), ok);
        if let Some(view) = selected {
            assert_eq!(view.snapshot(), expected);
            complete += 1;
        }
    }
    assert_eq!(complete, 2);
    println!("supplies 512 complete {complete}");
}

#[test]
fn three_partial_batches_and_a_concurrent_branch() {
    let r = rows();
    let doc = NodeId(r["c0"].id.0);
    let head = r["v1"].id;
    let batches: [&[&str]; 3] = [
        &["uP", "t0", "c0", "g1", "tX"],
        &["uA", "k1", "g2"],
        &["v1"],
    ];
    let mut base = empty();
    take(&mut base, &r, &NAMES[..8]);
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut l = empty();
        for (step, i) in order.into_iter().enumerate() {
            take(&mut l, &r, batches[i]);
            take(&mut l, &r, batches[i]); // delayed duplicates
            let selected = frozen(&l, head);
            if step < 2 {
                assert!(selected.is_none());
            } else {
                assert_ne!(l.text(&doc), base.text(&doc));
                assert_eq!(selected.unwrap().snapshot(), base.snapshot());
            }
        }
    }
}

#[test]
fn missing_authority_exposes_another_text_dependency() {
    let r = rows();
    let head = r["e1"].id;
    let mut l = empty();
    take(&mut l, &r, &["e1", "g1", "c0", "t0"]);
    for name in ["g7", "tX"] {
        assert_eq!(l.state(&head), Some(State::Parked));
        assert_eq!(walk(&l, head).frontier, BTreeSet::from([r[name].id]));
        assert!(frozen(&l, head).is_none());
        take(&mut l, &r, &[name]);
    }
    let selected = frozen(&l, head).unwrap();
    assert_eq!(selected.text(&NodeId(r["c0"].id.0)).as_deref(), Some("Xa"));
    let mut baseline = empty();
    take(&mut baseline, &r, &["g1", "c0", "t0", "tX", "g7", "e1"]);
    assert_eq!(selected.snapshot(), baseline.snapshot());
}

#[test]
fn all_originals_is_not_admission() {
    let r = rows();
    let mut l = empty();
    let head = r["v1"].id;
    l.set_capacity_limit(2);
    take(&mut l, &r, &NAMES[..8]);
    assert!(walk(&l, head).frontier.is_empty());
    assert!(matches!(l.state(&r["t0"].id), Some(State::Held(_))));
    assert!(frozen(&l, head).is_none());
    l.set_capacity_limit(100);
    l.raise_limits();
    assert_eq!(frozen(&l, head).unwrap().snapshot(), l.snapshot());
}
