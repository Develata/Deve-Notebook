//! B6.1, test 1: differential authorization (`docs/work/1b-b6.md`,
//! "Correctness checks", the authority index).
//!
//! Small histories, generated from fixed seeds, of grants for several
//! devices and authors, revocations in an op's past and concurrent with it,
//! text ops on several documents, and wrong signers, authors, caps and
//! grants, within the kinds the prototype supports. Every frame is
//! delivered to the store-backed validator and to `deve_ledger::Ledger` in
//! the same order: generation order (with a reopen of the database halfway),
//! a shuffled causal order, and an arbitrary shuffle that parks ops. Every
//! op must end in the same state in both, rejection codes included.

use deve_ledger::{Ledger, Response, State};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Caps, DocId, Frontier, Grant, IntentId, IntentKey,
    NodeId, NodeKind, NodeRef, Op, OpId, Payload, ProposalScope, Target, TreeMove,
};
use deve_proto_bench::spike2::ids::{self, Device, Repo, Signed, Writer};
use deve_proto_bench::spike2::rng::Rng;
use deve_proto_bench::spike2::store;
use deve_proto_bench::spike2::validate::{Decision, Refused, Validator, Verified, verify};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

/// One generated history: frames in generation order (a causal order),
/// each with its `OpId` and dependencies.
struct History {
    repo: Repo,
    frames: Vec<Signed>,
    /// Revocations, by the grant they name.
    revokes: HashMap<OpId, OpId>,
}

const CHARS: [&str; 6] = ["a", "b", "z", "中", "文", "😀"];

fn text(rng: &mut Rng) -> String {
    (0..rng.range(1, 3))
        .map(|_| CHARS[rng.index(CHARS.len())])
        .collect()
}

fn pick<'a, T>(rng: &mut Rng, v: &'a [T]) -> &'a T {
    &v[rng.index(v.len())]
}

/// A random subset of `pool` of at most `k` elements.
fn subset(rng: &mut Rng, pool: &[OpId], k: usize) -> Vec<OpId> {
    let mut v = pool.to_vec();
    rng.shuffle(&mut v);
    v.truncate(rng.index(k + 1));
    v
}

fn grant(device: &Device, authors: &[ActorId], main: bool, any: bool, caps: u16) -> Grant {
    let mut authors: Vec<AuthorEntry> = authors
        .iter()
        .map(|&actor| AuthorEntry {
            actor,
            kind: ActorKind::Person,
            label: String::new(),
        })
        .collect();
    authors.sort_by_key(|a| a.actor);
    Grant {
        grantee: device.key,
        authors,
        main,
        proposals: if any {
            ProposalScope::Any
        } else {
            ProposalScope::None
        },
        caps: Caps(caps),
        lease_term: 0,
        enrolment: None,
        label: "dev".into(),
    }
}

fn generate(seed: u64) -> History {
    let repo = Repo::from_seed(seed);
    let mut rng = Rng::derive(seed, "history");
    let dev: Vec<Device> = (0..4)
        .map(|i| ids::device(seed, &format!("d{i}")))
        .collect();
    let act: Vec<ActorId> = (0..4).map(|i| ids::actor(seed, &format!("a{i}"))).collect();
    let mut frames: Vec<Signed> = Vec::new();
    let mut repo_ops: Vec<OpId> = Vec::new();
    let push_repo = |frames: &mut Vec<Signed>, s: Signed, repo_ops: &mut Vec<OpId>| {
        repo_ops.push(s.id);
        frames.push(s);
    };

    // Grants: (device, authors, main, proposals any, caps).
    let full = Caps::TEXT | Caps::TREE | Caps::UNDO_OWN;
    let specs: [(usize, Vec<usize>, bool, bool, u16); 5] = [
        (0, vec![0, 1], true, false, full),
        (1, vec![1], true, false, full | Caps::UNDO_ANY),
        (2, vec![2], true, false, Caps::TREE),
        (3, vec![3], false, true, Caps::ALL_V1),
        (0, vec![2], true, false, Caps::TEXT | Caps::UNDO_OWN),
    ];
    let mut grants: Vec<(OpId, usize, Vec<usize>)> = Vec::new();
    for (d, authors, main, any, caps) in &specs {
        let parents = subset(&mut rng, &repo_ops, 2);
        let a: Vec<ActorId> = authors.iter().map(|&i| act[i]).collect();
        let s = ids::grant_op(
            &repo,
            parents.into_iter().collect(),
            grant(&dev[*d], &a, *main, *any, *caps),
        );
        grants.push((s.id, *d, authors.clone()));
        push_repo(&mut frames, s, &mut repo_ops);
    }
    // A grant signed by a device, not the root: RootOnly.
    {
        let mut s = ids::grant_op(
            &repo,
            Frontier::root(),
            grant(&dev[1], &[act[1]], true, false, full),
        );
        s.op.signer = dev[0].key;
        frames.push(ids::sign(s.op, &dev[0].seed));
    }

    let writer = |g: usize| {
        let (id, d, ref authors) = grants[g];
        Writer {
            device: dev[d].clone(),
            author: act[authors[0]],
            grant: id,
        }
    };
    // Documents, created by grants 0 and 1.
    let mut tree_ops: Vec<OpId> = Vec::new();
    let mut docs: Vec<DocId> = Vec::new();
    for k in 0..3 {
        let w = writer(k % 2);
        let parents = subset(&mut rng, &tree_ops, 1);
        let s = w.op(
            &repo,
            Target::Tree,
            ids::intent(&mut rng),
            parents.into_iter().collect(),
            [w.grant].into_iter().collect(),
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: format!("doc{k}.md"),
            }),
        );
        tree_ops.push(s.id);
        docs.push(NodeId(s.id.0));
        frames.push(s);
    }

    let mut revokes: HashMap<OpId, OpId> = HashMap::new();
    let mut revocations: Vec<OpId> = Vec::new();
    let mut doc_ops: HashMap<DocId, Vec<(OpId, ActorId, IntentId)>> = HashMap::new();
    let mut est_len: HashMap<DocId, u32> = HashMap::new();
    let mut all_text: Vec<OpId> = Vec::new();
    // Each text op's author, intent, and whether it is a control op.
    let mut meta: HashMap<OpId, (ActorId, IntentId, bool)> = HashMap::new();
    let intents: Vec<IntentId> = (0..4).map(|_| ids::intent(&mut rng)).collect();
    // The generator consults a reference ledger only to steer choices
    // (parents mostly among admitted ops), so that later stages are reached.
    let mut oracle = Ledger::new(repo.id, &repo.descriptor, &[1]).unwrap();
    let mut fed = 0;

    for step in 0..90 {
        // Occasional revocations: of grant 1 (TEXT|UNDO_ANY) at step 30, of
        // grant 0 at step 60, and one naming a text op.
        if step == 30 || step == 60 {
            let g = grants[if step == 30 { 1 } else { 0 }].0;
            let mut parents: BTreeSet<OpId> = subset(&mut rng, &repo_ops, 1).into_iter().collect();
            parents.insert(g);
            let s = ids::revocation_op(&repo, parents.into_iter().collect(), Frontier::root(), g);
            revokes.insert(g, s.id);
            revocations.push(s.id);
            push_repo(&mut frames, s, &mut repo_ops);
        }
        // A revocation of a grant not in its past: InvalidRevocation, read
        // from S(o).
        if step == 50 {
            let s = ids::revocation_op(&repo, Frontier::root(), Frontier::root(), grants[4].0);
            push_repo(&mut frames, s, &mut repo_ops);
        }
        let admitted_text: Vec<OpId> = all_text
            .iter()
            .copied()
            .filter(|x| oracle.state(x) == Some(State::Admitted))
            .collect();
        if step == 45 && !admitted_text.is_empty() {
            let named = *pick(&mut rng, &admitted_text);
            let s = ids::revocation_op(
                &repo,
                Frontier::root(),
                [named].into_iter().collect(),
                named,
            );
            push_repo(&mut frames, s, &mut repo_ops);
        }

        while fed < frames.len() {
            oracle.deliver(&frames[fed].frame);
            fed += 1;
        }
        // An insert, its undo and a redo (a `Revert` of the undo) by one
        // writer, so that valid control ops are admitted too.
        if step % 20 == 5 {
            let d = docs[(step / 20) % docs.len()];
            let w = writer(if step < 30 { 1 } else { 0 });
            let tip: Frontier = doc_ops
                .get(&d)
                .and_then(|v| {
                    v.iter()
                        .rev()
                        .find(|x| oracle.state(&x.0) == Some(State::Admitted))
                })
                .map(|x| x.0)
                .into_iter()
                .collect();
            let i = ids::intent(&mut rng);
            let ins = w.text(
                &repo,
                d,
                i,
                tip,
                Payload::Insert {
                    pos: 0,
                    text: "u".into(),
                },
            );
            let undo = w.text(
                &repo,
                d,
                ids::intent(&mut rng),
                [ins.id].into_iter().collect(),
                Payload::Undo {
                    target: IntentKey {
                        author: w.author,
                        intent: i,
                    },
                },
            );
            let redo = w.text(
                &repo,
                d,
                ids::intent(&mut rng),
                [undo.id].into_iter().collect(),
                Payload::Revert {
                    targets: vec![undo.id],
                },
            );
            for (s, control) in [(ins, false), (undo, true), (redo, true)] {
                oracle.deliver(&s.frame);
                fed += 1;
                meta.insert(s.id, (w.author, s.op.intent, control));
                doc_ops
                    .entry(d)
                    .or_default()
                    .push((s.id, w.author, s.op.intent));
                all_text.push(s.id);
                frames.push(s);
            }
        }
        let ok = |id: &OpId| oracle.state(id) == Some(State::Admitted);
        let d = *pick(&mut rng, &docs);
        let on_doc_any: Vec<OpId> = doc_ops
            .get(&d)
            .map_or_else(Vec::new, |v| v.iter().map(|x| x.0).collect());
        let on_doc_ok: Vec<OpId> = on_doc_any.iter().copied().filter(|x| ok(x)).collect();
        let on_doc = if rng.chance(0.9) {
            on_doc_ok
        } else {
            on_doc_any
        };
        let text_ok: Vec<OpId> = all_text.iter().copied().filter(|x| ok(x)).collect();
        // The writer, valid or faulty.
        let fault = rng.below(16);
        let g = rng.index(grants.len());
        let mut w = writer(g);
        let mut root_signed = false;
        match fault {
            0 => w.device = dev[(grants[g].1 + 1) % 4].clone(), // SignerMismatch
            1 => w.author = act[(grants[g].2[0] + 1) % 4],      // AuthorNotGranted (mostly)
            2 => {
                w.grant = *pick(
                    &mut rng,
                    &revocations
                        .iter()
                        .chain(repo_ops.iter())
                        .copied()
                        .collect::<Vec<_>>(),
                )
            }
            // NotAGrant when the named text op is in the past (a parent,
            // below), GrantNotInPast otherwise.
            3 if !text_ok.is_empty() => w.grant = *pick(&mut rng, &text_ok),
            4 => root_signed = true,
            _ => {}
        }
        // Parents: recent ops on the document, any state; sometimes none,
        // sometimes one from another document.
        let mut parents: BTreeSet<OpId> = if on_doc.is_empty() || rng.chance(0.1) {
            BTreeSet::new()
        } else {
            let tail = &on_doc[on_doc.len().saturating_sub(4)..];
            subset(&mut rng, tail, 2).into_iter().collect()
        };
        if !on_doc.is_empty() && parents.is_empty() && rng.chance(0.5) {
            parents.insert(*on_doc.last().unwrap());
        }
        if fault == 3 && rng.chance(0.5) {
            parents.insert(w.grant);
        }
        if rng.chance(0.06) && !text_ok.is_empty() {
            parents.insert(*pick(&mut rng, &text_ok)); // WrongParentDag, sometimes
        }
        let mut auth: BTreeSet<OpId> = BTreeSet::new();
        if rng.chance(0.8) {
            auth.insert(w.grant);
        }
        if parents.is_empty() && rng.chance(0.85) {
            auth.insert(OpId(d.0));
        }
        if !revocations.is_empty() && rng.chance(0.35) {
            auth.insert(*pick(&mut rng, &revocations));
        }
        if rng.chance(0.1) && !all_text.is_empty() {
            auth.insert(*pick(&mut rng, &all_text));
        }
        for p in &parents {
            auth.remove(p);
        }
        let len = est_len.get(&d).copied().unwrap_or(0);
        let intent = *pick(&mut rng, &intents);
        let payload = match rng.below(10) {
            0..=5 => Payload::Insert {
                pos: rng.range(0, u64::from(len) + 1) as u32,
                text: text(&mut rng),
            },
            6 | 7 => Payload::Delete {
                pos: rng.range(0, u64::from(len)) as u32,
                len: rng.range(1, 2) as u32,
            },
            // An undo of a parent's intent covers it; a random intent key
            // may cover nothing (EmptyUndo).
            8 if rng.chance(0.7) && parents.iter().any(|p| meta.contains_key(p)) => {
                let ps: Vec<OpId> = parents
                    .iter()
                    .copied()
                    .filter(|p| meta.contains_key(p))
                    .collect();
                let (author, intent, _) = meta[pick(&mut rng, &ps)];
                Payload::Undo {
                    target: IntentKey { author, intent },
                }
            }
            9 if rng.chance(0.7) && parents.iter().any(|p| meta.get(p).is_some_and(|m| m.2)) => {
                let t: Vec<OpId> = parents
                    .iter()
                    .copied()
                    .filter(|p| meta.get(p).is_some_and(|m| m.2))
                    .collect();
                Payload::Revert { targets: t }
            }
            8 => Payload::Undo {
                target: IntentKey {
                    author: if rng.chance(0.7) {
                        w.author
                    } else {
                        *pick(&mut rng, &act)
                    },
                    intent: *pick(&mut rng, &intents),
                },
            },
            _ => {
                let pool: Vec<OpId> = if rng.chance(0.8) {
                    on_doc.clone()
                } else {
                    all_text.clone()
                };
                if pool.is_empty() {
                    Payload::Insert {
                        pos: 0,
                        text: "r".into(),
                    }
                } else {
                    let mut t: Vec<OpId> = subset(&mut rng, &pool, 2);
                    if t.is_empty() {
                        t.push(*pool.last().unwrap());
                    }
                    t.sort();
                    t.dedup();
                    Payload::Revert { targets: t }
                }
            }
        };
        let op = Op {
            rules: 1,
            repo: repo.id,
            target: Target::Doc(d),
            branch: BranchId::MAIN,
            signer: if root_signed {
                repo.root_key()
            } else {
                w.device.key
            },
            author: w.author,
            grant: Some(w.grant),
            intent,
            parents: parents.into_iter().collect(),
            auth_deps: auth.into_iter().collect(),
            payload,
        };
        let seed_bytes = if root_signed {
            repo.root_seed
        } else {
            w.device.seed
        };
        let s = ids::sign(op, &seed_bytes);
        oracle.deliver(&s.frame);
        fed += 1;
        if oracle.state(&s.id) == Some(State::Admitted) {
            match &s.op.payload {
                Payload::Insert { text, .. } => {
                    est_len.insert(d, len + text.chars().count() as u32);
                }
                Payload::Delete { len: n, .. } => {
                    est_len.insert(d, len.saturating_sub(*n));
                }
                _ => {}
            }
        }
        let control = matches!(s.op.payload, Payload::Undo { .. } | Payload::Revert { .. });
        meta.insert(s.id, (w.author, intent, control));
        doc_ops.entry(d).or_default().push((s.id, w.author, intent));
        all_text.push(s.id);
        frames.push(s);
    }

    // Stage 2–4 and stage 6 refusals, a duplicate, and an op parked for
    // ever on a dependency that is never stored.
    let w = writer(0);
    let mut wrong = w
        .text(
            &repo,
            docs[0],
            intents[0],
            Frontier::root(),
            Payload::Insert {
                pos: 0,
                text: "w".into(),
            },
        )
        .op;
    wrong.repo = deve_model::RepoId([7; 32]);
    let wrong = ids::sign(wrong, &w.device.seed);
    let wrong_id = wrong.id;
    frames.push(wrong);
    let orphan = w.text(
        &repo,
        docs[0],
        intents[0],
        [wrong_id].into_iter().collect(),
        Payload::Insert {
            pos: 0,
            text: "o".into(),
        },
    );
    frames.push(orphan);
    let mut bad_sig = frames[frames.len() / 2].clone();
    let n = bad_sig.frame.len();
    bad_sig.frame[n - 1] ^= 1;
    frames.push(bad_sig);
    let dup = frames[frames.len() / 3].clone();
    frames.push(dup);

    History {
        repo,
        frames,
        revokes,
    }
}

/// A delivery order: generation order, a random causal order, or an
/// arbitrary shuffle.
fn orders(h: &History, seed: u64) -> Vec<(&'static str, Vec<usize>)> {
    let n = h.frames.len();
    let gen_order: Vec<usize> = (0..n).collect();
    // A random topological order: repeatedly pick a ready frame (all of
    // whose dependencies generated in this history are placed).
    let mut index: HashMap<OpId, usize> = HashMap::new();
    for (i, s) in h.frames.iter().enumerate() {
        index.entry(s.id).or_insert(i);
    }
    let deps: Vec<Vec<usize>> = h
        .frames
        .iter()
        .map(|s| {
            s.op.parents
                .iter()
                .chain(s.op.auth_deps.iter())
                .filter_map(|d| index.get(d).copied())
                .collect()
        })
        .collect();
    let mut rng = Rng::derive(seed, "orders");
    let mut placed = vec![false; n];
    let mut causal = Vec::with_capacity(n);
    while causal.len() < n {
        let ready: Vec<usize> = (0..n)
            .filter(|&i| !placed[i] && deps[i].iter().all(|&d| placed[d] || d == i))
            .collect();
        let i = *pick(&mut rng, &ready);
        placed[i] = true;
        causal.push(i);
    }
    let mut arbitrary = gen_order.clone();
    rng.shuffle(&mut arbitrary);
    vec![
        ("generation", gen_order),
        ("causal", causal),
        ("arbitrary", arbitrary),
    ]
}

fn temp_db(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("deve-b6-authz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{tag}.redb"));
    // `store::create` refuses an existing path; a left-over file is stale.
    let _ = std::fs::remove_file(&path);
    path
}

/// Delivers `order` to a fresh `Ledger` and a fresh validator, and returns
/// the ledger's final states. Panics on any difference.
/// What one delivery run saw besides the states: the validator's exact past
/// walks, and the rejections decided after the reopen.
struct Seen {
    walks: u64,
    after_reopen: Vec<State>,
}

fn run(h: &History, order_name: &str, order: &[usize], seed: u64) -> (BTreeMap<OpId, State>, Seen) {
    let mut ledger = Ledger::new(h.repo.id, &h.repo.descriptor, &[1]).unwrap();
    let path = temp_db(&format!("{seed}-{order_name}"));
    let db = Arc::new(store::create(&path).unwrap());
    let mut v: Validator<usize> = Validator::create(db, &h.repo.descriptor).unwrap();
    let mut rng = Rng::derive(seed, order_name);
    let mut pending: Vec<Verified<usize>> = Vec::new();
    let mut out: Vec<Decision<usize>> = Vec::new();
    let flush = |v: &mut Validator<usize>, pending: &mut Vec<Verified<usize>>, out: &mut Vec<_>| {
        let mut it = pending.drain(..);
        v.batch(|| it.next(), out).unwrap();
    };
    let half = order.len() / 2;
    let mut walks = 0;
    let mut reopened_at = None;
    for (k, &i) in order.iter().enumerate() {
        let frame = &h.frames[i].frame;
        let response = ledger.deliver(frame);
        match verify(frame.clone(), &h.repo.id, &h.repo.root_key(), i) {
            Ok(ver) => {
                assert!(
                    matches!(response, Response::New(_) | Response::Duplicate(_)),
                    "{order_name}: frame {i}: ledger {response}, validator accepted the copy"
                );
                pending.push(ver);
            }
            Err(Refused::CopyRefused(e)) => assert_eq!(response, Response::CopyRefused(e)),
            Err(Refused::Rejected(e)) => assert_eq!(response, Response::Rejected(e)),
        }
        if pending.len() >= rng.range(1, 6) as usize {
            flush(&mut v, &mut pending, &mut out);
        }
        // Reopen halfway through generation order, when nothing is parked:
        // the summary ids in the headers must still resolve.
        if order_name == "generation" && k == half {
            flush(&mut v, &mut pending, &mut out);
            assert_eq!(v.parked_len(), 0);
            let db = v.db().clone();
            walks += v.counts().past_walks;
            drop(v);
            v = Validator::open(db).unwrap();
            reopened_at = Some(out.len());
        }
    }
    flush(&mut v, &mut pending, &mut out);
    let mut states = BTreeMap::new();
    for s in &h.frames {
        let want = ledger.state(&s.id);
        let got = v.state(&s.id).unwrap();
        assert_eq!(
            got, want,
            "{order_name}: op {:?} ({:?})",
            s.id, s.op.payload
        );
        if let Some(st) = want {
            states.insert(s.id, st);
        }
    }
    walks += v.counts().past_walks;
    drop(v);
    std::fs::remove_file(&path).unwrap();
    let after_reopen = reopened_at.map_or_else(Vec::new, |k| {
        out[k..]
            .iter()
            .filter_map(|d| match d.event {
                deve_proto_bench::spike2::validate::Event::New(st)
                | deve_proto_bench::spike2::validate::Event::Woken(st) => Some(st),
                deve_proto_bench::spike2::validate::Event::Duplicate(_) => None,
            })
            .collect()
    });
    (
        states,
        Seen {
            walks,
            after_reopen,
        },
    )
}

#[test]
fn store_backed_validator_matches_the_reference_ledger() {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut concurrent_revocation_admitted = 0;
    let (mut walks, mut revoked_after_reopen) = (0, 0);
    for seed in [11u64, 12, 13] {
        let h = generate(seed);
        for (name, order) in orders(&h, seed) {
            let (states, more) = run(&h, name, &order, seed);
            walks += more.walks;
            revoked_after_reopen += more
                .after_reopen
                .iter()
                .filter(|st| st.to_string() == "Unauthorized:Revoked")
                .count();
            for s in &h.frames {
                let Some(st) = states.get(&s.id) else {
                    continue;
                };
                *seen.entry(st.to_string()).or_default() += 1;
                if *st == State::Admitted {
                    let kind = match s.op.payload {
                        Payload::Undo { .. } => "admitted Undo",
                        Payload::Revert { .. } => "admitted Revert",
                        Payload::Delete { .. } => "admitted Delete",
                        _ => continue,
                    };
                    *seen.entry(kind.to_string()).or_default() += 1;
                }
            }
            // An op admitted although a revocation of its grant was
            // delivered (and admitted) before it: the revocation is
            // concurrent, so S(o) must not contain it.
            if name == "generation" {
                let pos: HashMap<OpId, usize> =
                    order.iter().map(|&i| (h.frames[i].id, i)).collect();
                for s in &h.frames {
                    let (Some(g), Some(State::Admitted)) = (s.op.grant, states.get(&s.id)) else {
                        continue;
                    };
                    if let Some(r) = h.revokes.get(&g)
                        && states.get(r) == Some(&State::Admitted)
                        && pos[r] < pos[&s.id]
                    {
                        concurrent_revocation_admitted += 1;
                    }
                }
            }
        }
    }
    eprintln!(
        "outcomes: {seen:?}; admitted under a concurrent revocation: {concurrent_revocation_admitted}"
    );
    for want in [
        "admitted",
        "parked",
        "DependsOnRejected",
        "WrongParentDag",
        "UnknownDocument",
        "InvalidRevert",
        "InvalidRevocation",
        "Unauthorized:RootOnly",
        "Unauthorized:RootCannotWrite",
        "Unauthorized:GrantNotInPast",
        "Unauthorized:NotAGrant",
        "Unauthorized:SignerMismatch",
        "Unauthorized:AuthorNotGranted",
        "Unauthorized:BranchNotGranted",
        "Unauthorized:CapabilityNotGranted",
        "Unauthorized:Revoked",
        "OutOfRange",
        "EmptyUndo",
        "admitted Undo",
        "admitted Revert",
        "admitted Delete",
    ] {
        assert!(
            seen.contains_key(want),
            "no history reached `{want}`: {seen:?}"
        );
    }
    assert!(concurrent_revocation_admitted > 0);
    // The exact-walk paths ran (rule 3, NotAGrant, Revert targets), and the
    // reopened validator still judged ops under a grant revoked before it.
    assert!(walks > 0, "no exact past walk ran");
    assert!(
        revoked_after_reopen > 0,
        "no Revoked decision after a reopen"
    );
    eprintln!("past walks: {walks}; Revoked after a reopen: {revoked_after_reopen}");
}
