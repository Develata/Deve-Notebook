//! B6.1, test 1: differential authorization (`docs/work/1b-b6.md`,
//! "Correctness checks", the authority index).
//!
//! Small histories, generated from fixed seeds, of grants for several
//! devices and authors, revocations in an op's past and concurrent with it,
//! text ops on several documents, and wrong signers, authors, caps and
//! grants, within the kinds the prototype supports. Every frame is
//! delivered to the store-backed validator and to `deve_ledger::Ledger` in
//! the same order: generation order (with a reopen of the database halfway),
//! a shuffled causal order, and an arbitrary shuffle that parks ops, each
//! followed by re-sends of a sample of its frames. The response to every
//! delivered copy (first copies and re-sends) and every op's final state
//! must be the same in both, rejection codes included.
//!
//! Witnesses (B6 review 11):
//!
//! - **each exact-walk kind** (document existence, `NotAGrant` against
//!   `GrantNotInPast`, a `Revert`'s targets) has a fixed positive and a
//!   fixed negative case, whose expected states are asserted;
//! - **concurrent revocation** is witnessed by first admission: a
//!   revocation of `g` admitted before an op under `g` is first judged, not
//!   in the op's dependency closure (computed explicitly), and the op is
//!   admitted;
//! - **the reopen** has its own test, bound to one grant and one
//!   revocation admitted before it.

use deve_ledger::{Ledger, Response, State};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Caps, DocId, Frontier, Grant, IntentId, IntentKey,
    NodeId, NodeKind, NodeRef, Op, OpId, Payload, ProposalScope, Target, TreeMove,
};
use deve_proto_bench::spike2::ids::{self, Device, Repo, Signed, Writer};
use deve_proto_bench::spike2::rng::Rng;
use deve_proto_bench::spike2::store;
use deve_proto_bench::spike2::validate::{Decision, Event, Refused, Validator, Verified, verify};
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
    /// The fixed walk witnesses: the op, its expected state, and the walk
    /// kind it exercises.
    witnesses: Vec<(OpId, &'static str, &'static str)>,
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

    let witnesses = walk_witnesses(&repo, &writer(0), &mut frames);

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
        witnesses,
    }
}

/// The fixed positive and negative case of each exact-walk kind, on three
/// documents of their own, all under writer `w` (TEXT, TREE, UNDO_OWN).
/// Appends the frames and returns `(op, expected state, walk kind)`.
fn walk_witnesses(
    repo: &Repo,
    w: &Writer,
    frames: &mut Vec<Signed>,
) -> Vec<(OpId, &'static str, &'static str)> {
    let g: Frontier = [w.grant].into_iter().collect();
    let i = |n: u64| IntentId::from_u64(1000 + n);
    let mv = |parents: Frontier, name: &str| {
        w.op(
            repo,
            Target::Tree,
            i(0),
            parents,
            g.clone(),
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: name.into(),
            }),
        )
    };
    let ins = |doc: NodeId, intent, parents: Frontier, auth: Frontier, text: &str| {
        w.op(
            repo,
            Target::Doc(doc),
            intent,
            parents,
            auth,
            Payload::Insert {
                pos: 0,
                text: text.into(),
            },
        )
    };
    let one = |x: OpId| -> Frontier { [x].into_iter().collect() };
    let two = |a: OpId, b: OpId| -> Frontier { [a, b].into_iter().collect() };
    // Doc W; doc X created after W (its tree parent), doc Y unrelated.
    let m_w = mv(Frontier::root(), "w.md");
    let m_x = mv(one(m_w.id), "x.md");
    let m_y = mv(Frontier::root(), "y.md");
    let (dw, dx) = (NodeId(m_w.id.0), NodeId(m_x.id.0));
    let t1 = ins(dw, i(1), Frontier::root(), two(w.grant, m_w.id), "ab");
    let tx = ins(dx, i(2), Frontier::root(), two(w.grant, m_x.id), "x");
    // Document existence: W's move reachable only through X's move.
    let doc_pos = ins(dw, i(3), Frontier::root(), two(w.grant, m_x.id), "p");
    let doc_neg = ins(dw, i(4), Frontier::root(), two(w.grant, m_y.id), "n");
    // NotAGrant: the grant field names t1, a parent. GrantNotInPast: it
    // names tx, admitted but not in the past.
    let as_grant = |grant: OpId, intent| {
        Writer { grant, ..w.clone() }.op(
            repo,
            Target::Doc(dw),
            intent,
            one(t1.id),
            Frontier::root(),
            Payload::Insert {
                pos: 0,
                text: "g".into(),
            },
        )
    };
    let grant_pos = as_grant(t1.id, i(5));
    let grant_neg = as_grant(tx.id, i(6));
    // Revert targets: u1 is in r1's past but not its parent; u2 is a
    // concurrent undo, not in r2's past.
    let undo = |intent| {
        w.op(
            repo,
            Target::Doc(dw),
            intent,
            one(t1.id),
            g.clone(),
            Payload::Undo {
                target: IntentKey {
                    author: w.author,
                    intent: i(1),
                },
            },
        )
    };
    let u1 = undo(i(7));
    let u2 = undo(i(8));
    let t2 = ins(dw, i(9), one(u1.id), g.clone(), "c");
    let revert = |target: OpId, intent| {
        w.op(
            repo,
            Target::Doc(dw),
            intent,
            one(t2.id),
            g.clone(),
            Payload::Revert {
                targets: vec![target],
            },
        )
    };
    let r_pos = revert(u1.id, i(10));
    let r_neg = revert(u2.id, i(11));
    let out = vec![
        (doc_pos.id, "admitted", "document"),
        (doc_neg.id, "UnknownDocument", "document"),
        (grant_pos.id, "Unauthorized:NotAGrant", "grant"),
        (grant_neg.id, "Unauthorized:GrantNotInPast", "grant"),
        (r_pos.id, "admitted", "revert"),
        (r_neg.id, "InvalidRevert", "revert"),
    ];
    frames.extend([
        m_w, m_x, m_y, t1, tx, doc_pos, doc_neg, grant_pos, grant_neg, u1, u2, t2, r_pos, r_neg,
    ]);
    out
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
    let mut out = vec![
        ("generation", gen_order),
        ("causal", causal),
        ("arbitrary", arbitrary),
    ];
    // Re-sends: a sample of each order's frames, delivered again at its end.
    for (_, o) in &mut out {
        let mut again: Vec<usize> = o.iter().copied().filter(|_| rng.chance(0.15)).collect();
        rng.shuffle(&mut again);
        o.extend(again);
    }
    out
}

/// Every dependency of `id`, transitively, over the history's frames.
fn closure(h: &History, id: OpId) -> BTreeSet<OpId> {
    let by: HashMap<OpId, &Signed> = h.frames.iter().map(|s| (s.id, s)).collect();
    let mut seen = BTreeSet::new();
    let mut stack: Vec<OpId> = by
        .get(&id)
        .map(|s| {
            s.op.parents
                .iter()
                .chain(s.op.auth_deps.iter())
                .copied()
                .collect()
        })
        .unwrap_or_default();
    while let Some(x) = stack.pop() {
        if seen.insert(x)
            && let Some(s) = by.get(&x)
        {
            stack.extend(s.op.parents.iter().chain(s.op.auth_deps.iter()).copied());
        }
    }
    seen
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
/// What one delivery run saw besides the final states.
struct Seen {
    /// The validator's walks by kind, summed over its lives.
    walks: BTreeMap<&'static str, u64>,
    /// Ops admitted under a grant whose revocation was admitted before the
    /// op was first judged, and is not in the op's dependency closure.
    concurrent_revocation_admitted: usize,
    /// Copies whose responses were compared.
    responses: usize,
}

fn add_walks(
    seen: &mut BTreeMap<&'static str, u64>,
    c: &deve_proto_bench::spike2::validate::Counts,
) {
    *seen.entry("document").or_default() += c.walks_document;
    *seen.entry("grant").or_default() += c.walks_grant;
    *seen.entry("revert").or_default() += c.walks_revert;
}

/// The reference ledger's response to a copy, as the validator reports it.
fn as_response(e: &Event) -> Option<Response> {
    match *e {
        Event::New(s) => Some(Response::New(s)),
        Event::Duplicate(s) => Some(Response::Duplicate(s)),
        Event::Woken(_) => None,
    }
}

/// Delivers `order` to a fresh `Ledger` and a fresh validator and compares
/// the response to every delivered copy, then every op's final state.
/// Returns the ledger's final states. Panics on any difference.
fn run(h: &History, order_name: &str, order: &[usize], seed: u64) -> (BTreeMap<OpId, State>, Seen) {
    let mut ledger = Ledger::new(h.repo.id, &h.repo.descriptor, &[1]).unwrap();
    let path = temp_db(&format!("{seed}-{order_name}"));
    let db = Arc::new(store::create(&path).unwrap());
    // The meta of a copy is its delivery index `k`.
    let mut v: Validator<usize> = Validator::create(db, &h.repo.descriptor).unwrap();
    let mut rng = Rng::derive(seed, order_name);
    let mut pending: Vec<Verified<usize>> = Vec::new();
    let mut out: Vec<Decision<usize>> = Vec::new();
    let mut expected: Vec<Option<Response>> = Vec::with_capacity(order.len());
    let mut compared = 0usize;
    let mut responses = 0usize;
    // Responses per delivery index: every verified copy gets exactly one.
    let mut answered: Vec<u32> = vec![0; order.len()];
    let mut check =
        |out: &[Decision<usize>], expected: &[Option<Response>], compared: &mut usize| {
            for d in &out[*compared..] {
                if let Some(got) = as_response(&d.event) {
                    let want = expected[d.meta].expect("a copy the validator accepted");
                    assert_eq!(got, want, "{order_name}: delivery {} ({:?})", d.meta, d.id);
                    answered[d.meta] += 1;
                    responses += 1;
                }
            }
            *compared = out.len();
        };
    let flush = |v: &mut Validator<usize>, pending: &mut Vec<Verified<usize>>, out: &mut Vec<_>| {
        let mut it = pending.drain(..);
        v.batch(|| it.next(), out).unwrap();
    };
    let half = order.len() / 2;
    let mut walks = BTreeMap::new();
    for (k, &i) in order.iter().enumerate() {
        let frame = &h.frames[i].frame;
        let response = ledger.deliver(frame);
        match verify(frame.clone(), &h.repo.id, &h.repo.root_key(), k) {
            Ok(ver) => {
                expected.push(Some(response));
                pending.push(ver);
            }
            Err(Refused::CopyRefused(e)) => {
                assert_eq!(response, Response::CopyRefused(e));
                expected.push(None);
            }
            Err(Refused::Rejected(e)) => {
                assert_eq!(response, Response::Rejected(e));
                expected.push(None);
            }
        }
        if pending.len() >= rng.range(1, 6) as usize {
            flush(&mut v, &mut pending, &mut out);
            check(&out, &expected, &mut compared);
        }
        // Reopen halfway through generation order, when nothing is parked:
        // the summary ids in the headers must still resolve.
        if order_name == "generation" && k == half {
            flush(&mut v, &mut pending, &mut out);
            check(&out, &expected, &mut compared);
            assert_eq!(v.parked_len(), 0);
            let db = v.db().clone();
            add_walks(&mut walks, v.counts());
            drop(v);
            v = Validator::open(db).unwrap();
        }
    }
    flush(&mut v, &mut pending, &mut out);
    check(&out, &expected, &mut compared);
    for (k, e) in expected.iter().enumerate() {
        let want = u32::from(e.is_some());
        assert_eq!(
            answered[k], want,
            "{order_name}: delivery {k} got {} responses",
            answered[k]
        );
    }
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
    add_walks(&mut walks, v.counts());
    drop(v);
    std::fs::remove_file(&path).unwrap();

    // Concurrency by first admission (module docs).
    let mut admitted_at: HashMap<OpId, usize> = HashMap::new();
    let mut first_judged: HashMap<OpId, usize> = HashMap::new();
    for (pos, d) in out.iter().enumerate() {
        if matches!(
            d.event,
            Event::New(State::Admitted) | Event::Woken(State::Admitted)
        ) {
            admitted_at.entry(d.id).or_insert(pos);
        }
        if matches!(d.event, Event::New(_)) {
            first_judged.entry(d.id).or_insert(pos);
        }
    }
    let mut concurrent = 0;
    for s in &h.frames {
        let (Some(g), Some(State::Admitted)) = (s.op.grant, states.get(&s.id)) else {
            continue;
        };
        let Some(r) = h.revokes.get(&g) else {
            continue;
        };
        if let (Some(&ra), Some(&oj)) = (admitted_at.get(r), first_judged.get(&s.id))
            && ra < oj
            && !closure(h, s.id).contains(r)
        {
            concurrent += 1;
        }
    }
    (
        states,
        Seen {
            walks,
            concurrent_revocation_admitted: concurrent,
            responses,
        },
    )
}

#[test]
fn store_backed_validator_matches_the_reference_ledger() {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut concurrent_revocation_admitted = 0;
    let mut walks: BTreeMap<&'static str, u64> = BTreeMap::new();
    let mut responses = 0;
    for seed in [11u64, 12, 13] {
        let h = generate(seed);
        for (name, order) in orders(&h, seed) {
            let (states, more) = run(&h, name, &order, seed);
            for (k, n) in more.walks {
                *walks.entry(k).or_default() += n;
            }
            concurrent_revocation_admitted += more.concurrent_revocation_admitted;
            responses += more.responses;
            for &(id, want, kind) in &h.witnesses {
                let got = states.get(&id).map(ToString::to_string);
                assert_eq!(
                    got.as_deref(),
                    Some(want),
                    "{name}: the {kind} walk witness"
                );
            }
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
        }
    }
    eprintln!(
        "outcomes: {seen:?}; admitted under a concurrent revocation: {concurrent_revocation_admitted}; walks {walks:?}; responses compared {responses}"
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
    assert!(
        concurrent_revocation_admitted > 0,
        "no concurrent-revocation witness"
    );
    for kind in ["document", "grant", "revert"] {
        assert!(
            walks.get(kind).copied().unwrap_or(0) > 0,
            "no {kind} walk ran"
        );
    }
    assert!(responses > 0);
}

/// The reopen witness (B6 review 11), bound to one grant and one
/// revocation: both are admitted before the database is closed; after it
/// is reopened, an op under that grant with the revocation in its past is
/// `Revoked`, and one without it is admitted, as in the reference ledger.
#[test]
fn a_reopened_validator_keeps_the_revocation_it_admitted() {
    let seed = 41;
    let repo = Repo::from_seed(seed);
    let dev = ids::device(seed, "d");
    let a = ids::actor(seed, "a");
    let g = ids::grant_op(
        &repo,
        Frontier::root(),
        grant(&dev, &[a], true, false, Caps::TEXT | Caps::TREE),
    );
    let w = Writer {
        device: dev,
        author: a,
        grant: g.id,
    };
    let m = w.op(
        &repo,
        Target::Tree,
        IntentId::from_u64(1),
        Frontier::root(),
        [g.id].into_iter().collect(),
        Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: NodeId::ROOT,
            name: "d.md".into(),
        }),
    );
    let d = NodeId(m.id.0);
    let ins = |parents: Frontier, auth: Frontier, n: u64| {
        w.op(
            &repo,
            Target::Doc(d),
            IntentId::from_u64(n),
            parents,
            auth,
            Payload::Insert {
                pos: 0,
                text: "t".into(),
            },
        )
    };
    let t0 = ins(Frontier::root(), [g.id, m.id].into_iter().collect(), 2);
    let r = ids::revocation_op(&repo, [g.id].into_iter().collect(), Frontier::root(), g.id);
    let tip: Frontier = [t0.id].into_iter().collect();
    let revoked = ins(tip.clone(), [g.id, r.id].into_iter().collect(), 3);
    let concurrent = ins(tip, [g.id].into_iter().collect(), 4);

    let mut ledger = Ledger::new(repo.id, &repo.descriptor, &[1]).unwrap();
    let path = temp_db("reopen-witness");
    let db = Arc::new(store::create(&path).unwrap());
    let mut v: Validator<()> = Validator::create(db, &repo.descriptor).unwrap();
    let deliver = |v: &mut Validator<()>, ledger: &mut Ledger, frames: &[&Signed]| {
        let mut out = Vec::new();
        let mut it = frames.iter().map(|s| {
            ledger.deliver(&s.frame);
            verify(s.frame.clone(), &repo.id, &repo.root_key(), ()).unwrap()
        });
        v.batch(|| it.next(), &mut out).unwrap();
    };
    deliver(&mut v, &mut ledger, &[&g, &m, &t0, &r]);
    assert_eq!(v.state(&r.id).unwrap(), Some(State::Admitted));
    // Drop the last handle: the file is closed, then reopened by path.
    drop(v);
    let db = Arc::new(store::open(&path).unwrap());
    let mut v: Validator<()> = Validator::open(db).unwrap();
    deliver(&mut v, &mut ledger, &[&revoked, &concurrent]);
    let revoked_state = State::Rejected(deve_ledger::Rejection::Unauthorized(
        deve_ledger::Unauthorized::Revoked,
    ));
    for (s, want) in [(&revoked, revoked_state), (&concurrent, State::Admitted)] {
        assert_eq!(ledger.state(&s.id), Some(want));
        assert_eq!(v.state(&s.id).unwrap(), Some(want));
    }
    drop(v);
    std::fs::remove_file(&path).unwrap();
}
