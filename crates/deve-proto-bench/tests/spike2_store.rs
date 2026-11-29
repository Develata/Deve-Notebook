//! B6.1, test 2: the storage round trip (`docs/work/1b-b6.md`, B6.1).
//!
//! A generated corpus is written through the store-backed validator; the
//! database is closed and reopened, every document is cold-loaded from its
//! log, and each text must equal an in-memory replay of the events captured
//! when the corpus was generated (not re-decoded from the database).

use deve_crdt::text::{EgWalkerText, TextReplica, to_string};
use deve_crdt::tree::TreeReplica;
use deve_ledger::State;
use deve_model::{
    ActorKind, AuthorEntry, Caps, DocId, Frontier, Grant, IntentKey, NodeId, NodeKind, NodeRef,
    OpId, Payload, ProposalScope, Target, TextEvent, TreeMove,
};
use deve_proto_bench::spike2::ids::{self, Repo, Signed, Writer};
use deve_proto_bench::spike2::rng::Rng;
use deve_proto_bench::spike2::store::{self, DOC_OPS, load_doc, text_event};
use deve_proto_bench::spike2::validate::{Decision, Event, Validator, verify};
use redb::ReadableDatabase;
use std::collections::BTreeMap;
use std::sync::Arc;

const ALPHABET: [char; 8] = ['a', 'e', ' ', 'q', '\n', '中', '語', '𝄞'];

fn words(rng: &mut Rng, n: usize) -> String {
    (0..n)
        .map(|_| ALPHABET[rng.index(ALPHABET.len())])
        .collect()
}

fn writer(seed: u64, repo: &Repo, label: &str, parents: Frontier) -> (Writer, Signed) {
    let device = ids::device(seed, label);
    let author = ids::actor(seed, label);
    let g = ids::grant_op(
        repo,
        parents,
        Grant {
            grantee: device.key,
            authors: vec![AuthorEntry {
                actor: author,
                kind: ActorKind::Agent,
                label: label.into(),
            }],
            main: true,
            proposals: ProposalScope::None,
            caps: Caps(Caps::TEXT | Caps::TREE | Caps::UNDO_OWN),
            lease_term: 0,
            enrolment: None,
            label: label.into(),
        },
    );
    (
        Writer {
            device,
            author,
            grant: g.id,
        },
        g,
    )
}

#[test]
fn cold_loads_equal_the_in_memory_replay_after_a_reopen() {
    let seed = 21;
    let repo = Repo::from_seed(seed);
    let mut rng = Rng::derive(seed, "corpus");
    let (a, ga) = writer(seed, &repo, "agent", Frontier::root());
    let (p, gp) = writer(seed, &repo, "person", [ga.id].into_iter().collect());
    let mut frames: Vec<Signed> = vec![ga, gp];
    let mut events: BTreeMap<DocId, Vec<TextEvent>> = BTreeMap::new();
    let mut tree_tip = Frontier::root();
    for k in 0..12 {
        let mv = a.op(
            &repo,
            Target::Tree,
            ids::intent(&mut rng),
            tree_tip.clone(),
            [a.grant].into_iter().collect(),
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: format!("cold-{k}.md"),
            }),
        );
        tree_tip = [mv.id].into_iter().collect();
        let d = NodeId(mv.id.0);
        frames.push(mv);
        let mut tip = Frontier::root();
        let mut len = 0u32;
        let mut push = |s: Signed, tip: &mut Frontier, frames: &mut Vec<Signed>| {
            events
                .entry(d)
                .or_default()
                .push(text_event(s.id, &s.op).unwrap());
            *tip = [s.id].into_iter().collect();
            frames.push(s);
        };
        // Agent blocks, then person edits, one of them concurrent with the
        // edit before it (both on the same parent), then an undo.
        for _ in 0..rng.range(1, 3) {
            let n = rng.range(20, 200) as usize;
            let t = words(&mut rng, n);
            let s = a.text(
                &repo,
                d,
                ids::intent(&mut rng),
                tip.clone(),
                Payload::Insert {
                    pos: rng.range(0, u64::from(len)) as u32,
                    text: t,
                },
            );
            len += n as u32;
            push(s, &mut tip, &mut frames);
        }
        let base = tip.clone();
        let person_intent = ids::intent(&mut rng);
        for e in 0..rng.range(2, 6) {
            let parents = if e == 1 { base.clone() } else { tip.clone() };
            // Every version from `base` on holds at least 20 - 2 * 5 = 10
            // characters (blocks of 20 or more, at most five deletes of 2), so
            // these positions are valid at any parent, concurrent or not.
            let payload = if rng.chance(0.3) {
                Payload::Delete {
                    pos: rng.range(0, 8) as u32,
                    len: 2,
                }
            } else {
                Payload::Insert {
                    pos: rng.range(0, 10) as u32,
                    text: words(&mut rng, 3),
                }
            };
            let s = p.text(&repo, d, person_intent, parents.clone(), payload);
            let mut merged: Vec<OpId> = tip.iter().copied().collect();
            merged.push(s.id);
            push(s, &mut tip, &mut frames);
            if e == 1 {
                // Both heads stay in the frontier: the next edit merges them.
                tip = merged.into_iter().collect();
            }
        }
        let undo = p.text(
            &repo,
            d,
            ids::intent(&mut rng),
            tip.clone(),
            Payload::Undo {
                target: IntentKey {
                    author: p.author,
                    intent: person_intent,
                },
            },
        );
        push(undo, &mut tip, &mut frames);
    }

    let dir = std::env::temp_dir().join(format!("deve-b6-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("corpus.redb");
    {
        let db = Arc::new(store::create(&path).unwrap());
        let mut v: Validator<()> = Validator::create(db, &repo.descriptor).unwrap();
        let mut out: Vec<Decision<()>> = Vec::new();
        for chunk in frames.chunks(40) {
            let mut it = chunk
                .iter()
                .map(|s| verify(s.frame.clone(), &repo.id, &repo.root_key(), ()).unwrap());
            v.batch(|| it.next(), &mut out).unwrap();
            // Evict the replicas so that later ops on a document exercise the
            // writer's cold load inside its own transaction.
            let docs: Vec<DocId> = v.residents().copied().collect();
            for d in docs {
                v.evict(&d);
            }
        }
        assert!(
            out.iter().all(|d| d.event == Event::New(State::Admitted)),
            "every generated op is valid"
        );
        assert_eq!(v.parked_len(), 0);
    }

    let db = Arc::new(store::open(&path).unwrap());
    let v: Validator<()> = Validator::open(db.clone()).unwrap();
    assert_eq!(
        v.tree().nodes().len(),
        events.len(),
        "the tree holds every document"
    );
    let txn = db.begin_read().unwrap();
    let table = txn.open_table(DOC_OPS).unwrap();
    for (d, evs) in &events {
        let mut want = EgWalkerText::new();
        for e in evs {
            want.apply(e).unwrap();
        }
        let got = load_doc(&table, *d).unwrap();
        assert_eq!(got.ops as usize, evs.len());
        assert_eq!(to_string(&got.text.visible()), to_string(&want.visible()));
        assert!(!to_string(&got.text.visible()).is_empty());
    }
    drop((table, txn, v, db));
    std::fs::remove_dir_all(&dir).unwrap();
}
