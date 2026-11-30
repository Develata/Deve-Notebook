//! B6 review 12: the prototype's support claim, narrowed. Input outside it
//! aborts the batch with an "unsupported by the prototype" error, never a
//! B5 code; parked ops live in memory only and are not recovered across a
//! reopen.

use deve_ledger::State;
use deve_model::{
    ActorKind, Anchor, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentKey, NodeId, NodeKind,
    NodeRef, OpId, Payload, ProposalScope, Target, TreeMove,
};
use deve_proto_bench::spike2::ids::{self, Repo, Signed, Writer};
use deve_proto_bench::spike2::store;
use deve_proto_bench::spike2::validate::{Decision, Event, Validator, verify};
use std::path::PathBuf;
use std::sync::Arc;

struct Fixture {
    repo: Repo,
    w: Writer,
    base: Vec<Signed>,
    dir: NodeId,
    doc: NodeId,
}

fn fixture() -> Fixture {
    let seed = 31;
    let repo = Repo::from_seed(seed);
    let device = ids::device(seed, "w");
    let author = ids::actor(seed, "w");
    let g = ids::grant_op(
        &repo,
        Frontier::root(),
        Grant {
            grantee: device.key,
            authors: vec![AuthorEntry {
                actor: author,
                kind: ActorKind::Agent,
                label: String::new(),
            }],
            main: true,
            proposals: ProposalScope::Any,
            caps: Caps(Caps::ALL_V1),
            lease_term: 0,
            enrolment: None,
            label: String::new(),
        },
    );
    let w = Writer {
        device,
        author,
        grant: g.id,
    };
    let mv = |kind, parent, parents: Frontier, name: &str| {
        w.op(
            &repo,
            Target::Tree,
            deve_model::IntentId([1; 16]),
            parents,
            [w.grant].into_iter().collect(),
            Payload::Move(TreeMove {
                child: NodeRef::New(kind),
                new_parent: parent,
                name: name.into(),
            }),
        )
    };
    let dir = mv(NodeKind::Dir, NodeId::ROOT, Frontier::root(), "dir");
    let doc = mv(
        NodeKind::Doc,
        NodeId::ROOT,
        [dir.id].into_iter().collect(),
        "doc.md",
    );
    Fixture {
        dir: NodeId(dir.id.0),
        doc: NodeId(doc.id.0),
        base: vec![g, dir, doc],
        repo,
        w,
    }
}

fn path(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("deve-b6-support-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(format!("{tag}.redb"));
    let _ = std::fs::remove_file(&p);
    p
}

/// A validator that admitted the fixture's grant, directory and document.
fn validator(f: &Fixture, tag: &str) -> Validator<()> {
    let db = Arc::new(store::create(&path(tag)).unwrap());
    let mut v = Validator::create(db, &f.repo.descriptor).unwrap();
    let mut out: Vec<Decision<()>> = Vec::new();
    let mut it = f
        .base
        .iter()
        .map(|s| verify(s.frame.clone(), &f.repo.id, &f.repo.root_key(), ()).unwrap());
    v.batch(|| it.next(), &mut out).unwrap();
    assert!(out.iter().all(|d| d.event == Event::New(State::Admitted)));
    v
}

fn deliver(v: &mut Validator<()>, f: &Fixture, s: &Signed) -> anyhow::Result<Vec<Decision<()>>> {
    let mut out = Vec::new();
    let mut one = Some(verify(s.frame.clone(), &f.repo.id, &f.repo.root_key(), ()).unwrap());
    v.batch(|| one.take(), &mut out)?;
    Ok(out)
}

#[test]
fn input_outside_the_claim_aborts() {
    let f = fixture();
    let tip: Frontier = [f.base[2].id].into_iter().collect();
    let auth: Frontier = [f.w.grant].into_iter().collect();
    let intent = deve_model::IntentId([2; 16]);
    let mv = |child, parent| {
        f.w.op(
            &f.repo,
            Target::Tree,
            intent,
            tip.clone(),
            auth.clone(),
            Payload::Move(TreeMove {
                child,
                new_parent: parent,
                name: "x".into(),
            }),
        )
    };
    let mut off_main =
        f.w.text(
            &f.repo,
            f.doc,
            intent,
            Frontier::root(),
            Payload::Insert {
                pos: 0,
                text: "a".into(),
            },
        )
        .op;
    off_main.branch = BranchId([7; 16]);
    let cases: Vec<(&str, Signed)> = vec![
        (
            "a creating move under a directory",
            mv(NodeRef::New(NodeKind::Doc), f.dir),
        ),
        (
            "a creating move under a document",
            mv(NodeRef::New(NodeKind::Doc), f.doc),
        ),
        (
            "a move of an existing node",
            mv(NodeRef::Existing(f.doc), NodeId::ROOT),
        ),
        (
            "an anchor",
            f.w.op(
                &f.repo,
                Target::Repository,
                intent,
                [f.base[0].id].into_iter().collect(),
                Frontier::root(),
                Payload::Anchor(Anchor {
                    name: "v1".into(),
                    message: String::new(),
                    frontier: Frontier::root(),
                }),
            ),
        ),
        ("a text op off MAIN", ids::sign(off_main, &f.w.device.seed)),
        (
            "a tree undo",
            f.w.op(
                &f.repo,
                Target::Tree,
                intent,
                tip.clone(),
                auth.clone(),
                Payload::Undo {
                    target: IntentKey {
                        author: f.w.author,
                        intent: deve_model::IntentId([1; 16]),
                    },
                },
            ),
        ),
    ];
    for (i, (name, s)) in cases.iter().enumerate() {
        let mut v = validator(&f, &format!("case{i}"));
        let e = deliver(&mut v, &f, s).expect_err(name);
        assert!(
            e.to_string().contains("unsupported by the prototype"),
            "{name}: {e}"
        );
    }
    // A creating move of a directory under ROOT is inside the claim.
    let mut v = validator(&f, "dir-under-root");
    let ok = deliver(&mut v, &f, &mv(NodeRef::New(NodeKind::Dir), NodeId::ROOT)).unwrap();
    assert_eq!(ok[0].event, Event::New(State::Admitted));
}

#[test]
fn parked_ops_are_not_recovered_across_a_reopen() {
    let f = fixture();
    let mut v = validator(&f, "parked");
    let missing = OpId([9; 32]);
    let s = f.w.text(
        &f.repo,
        f.doc,
        deve_model::IntentId([3; 16]),
        [missing].into_iter().collect(),
        Payload::Insert {
            pos: 0,
            text: "p".into(),
        },
    );
    assert_eq!(
        deliver(&mut v, &f, &s).unwrap()[0].event,
        Event::New(State::Parked)
    );
    assert_eq!(v.state(&s.id).unwrap(), Some(State::Parked));
    let db = v.db().clone();
    drop(v);
    let mut v: Validator<()> = Validator::open(db).unwrap();
    // The claim: a parked op lives in memory only. After a reopen it has
    // no state, and a re-sent copy is judged as new.
    assert_eq!(v.state(&s.id).unwrap(), None);
    assert_eq!(
        deliver(&mut v, &f, &s).unwrap()[0].event,
        Event::New(State::Parked)
    );
}
