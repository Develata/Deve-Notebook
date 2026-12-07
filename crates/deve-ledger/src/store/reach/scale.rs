use super::{Paired, Rng};
use crate::store::{Counters, DeliveryBudget, Options, QueryKind, Store, disk::Tab};
use crate::{
    Descriptor, Response, State, encode, encode_frame, op_id, public_key, repo_id, sign_op,
};
use deve_model::{
    ActorId, ActorKind, Anchor, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, NodeId,
    NodeKind, NodeRef, Op, OpId, Payload, ProposalScope, RepoId, Target, TreeMove,
};
use redb::{ReadableDatabase, ReadableTable, ReadableTableMetadata};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

const ROOT: [u8; 32] = [71; 32];
const EDITOR: [u8; 32] = [72; 32];
const AUTHOR: ActorId = ActorId([73; 32]);

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "deve-reach-scale-{}-{}",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create test directory: {e}"),
            }
        }
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn batch_options() -> Options<'static> {
    Options {
        delivery: DeliveryBudget {
            total_bytes: 0,
            ..DeliveryBudget::default()
        },
        ..Options::default()
    }
}

#[derive(Clone)]
struct Frame {
    op: Op,
    id: OpId,
    wire: Vec<u8>,
}

struct Stream {
    descriptor: Descriptor,
    pin: RepoId,
    editor: deve_model::SignerKey,
    next: u64,
}

impl Stream {
    fn new() -> Self {
        let descriptor = Descriptor {
            root_key: public_key(&ROOT),
            nonce: [4; 16],
        };
        let pin = repo_id(&descriptor.root_key, &descriptor.nonce);
        Self {
            descriptor,
            pin,
            editor: public_key(&EDITOR),
            next: 0,
        }
    }

    fn make(
        &mut self,
        target: Target,
        grant: Option<OpId>,
        parents: Frontier,
        auth_deps: Frontier,
        payload: Payload,
    ) -> Frame {
        let (signer, author, secret) = if grant.is_some() {
            (self.editor, AUTHOR, &EDITOR)
        } else {
            (self.descriptor.root_key, ActorId::ROOT, &ROOT)
        };
        let op = Op {
            rules: 1,
            repo: self.pin,
            target,
            branch: BranchId::MAIN,
            signer,
            author,
            grant,
            intent: IntentId::from_u64(self.next),
            parents,
            auth_deps,
            payload,
        };
        self.next += 1;
        let body = encode(&op);
        Frame {
            op,
            id: op_id(&body),
            wire: encode_frame(&body, &sign_op(secret, &body)),
        }
    }

    fn grant(&mut self, parent: Option<OpId>) -> Frame {
        self.make(
            Target::Repository,
            None,
            parent.into_iter().collect(),
            Frontier::root(),
            Payload::Grant(Grant {
                grantee: self.editor,
                authors: vec![AuthorEntry {
                    actor: AUTHOR,
                    kind: ActorKind::Person,
                    label: "editor".into(),
                }],
                main: true,
                proposals: ProposalScope::None,
                caps: Caps(Caps::ALL_V1),
                lease_term: 0,
                enrolment: None,
                label: "grant".into(),
            }),
        )
    }

    fn create_doc(&mut self, grant: OpId, tree: Option<OpId>) -> Frame {
        self.make(
            Target::Tree,
            Some(grant),
            tree.into_iter().collect(),
            [grant].into(),
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: format!("doc-{}", self.next),
            }),
        )
    }

    fn edit(&mut self, doc: OpId, grant: OpId, parents: Frontier, auth: Frontier) -> Frame {
        self.make(
            Target::Doc(NodeId(doc.0)),
            Some(grant),
            parents,
            auth,
            Payload::Insert {
                pos: 0,
                text: "x".into(),
            },
        )
    }

    fn anchor(
        &mut self,
        grant: OpId,
        parents: Frontier,
        auth: Frontier,
        frontier: Frontier,
    ) -> Frame {
        self.make(
            Target::Repository,
            Some(grant),
            parents,
            auth,
            Payload::Anchor(Anchor {
                name: "anchor".into(),
                message: String::new(),
                frontier,
            }),
        )
    }
}

fn ingest(store: &mut Store, frames: &[Frame]) {
    let mut batch = Vec::<&[u8]>::new();
    let mut bytes = 0;
    for frame in frames {
        if batch.len() == 256 || bytes + frame.wire.len() > 4 * 1024 * 1024 {
            assert_admitted(store, &batch);
            batch.clear();
            bytes = 0;
        }
        batch.push(&frame.wire);
        bytes += frame.wire.len();
    }
    if !batch.is_empty() {
        assert_admitted(store, &batch);
    }
}

fn assert_admitted(store: &mut Store, batch: &[&[u8]]) {
    let responses = store.deliver_batch(batch, &|| None).unwrap();
    for answer in responses {
        assert_eq!(answer, Response::New(State::Admitted));
    }
}

struct History {
    frames: Vec<Frame>,
    grant: OpId,
    tree: OpId,
    hot: OpId,
    hot_head: OpId,
    cold_tail: Vec<OpId>,
}

fn mixed(stream: &mut Stream, len: usize) -> History {
    let mut frames = Vec::with_capacity(len);
    let mut grant = None;
    for _ in 0..(len / 3) {
        let frame = stream.grant(grant);
        grant = Some(frame.id);
        frames.push(frame);
    }
    let grant = grant.unwrap();
    let hot = stream.create_doc(grant, None);
    let hot_id = hot.id;
    frames.push(hot);
    let mut edit = stream.edit(hot_id, grant, Frontier::root(), [hot_id, grant].into());
    let base = edit.id;
    frames.push(edit);
    let mut head = base;
    for _ in 0..3 {
        let mut fork = Vec::new();
        for _ in 0..16 {
            edit = stream.edit(hot_id, grant, [head].into(), [grant].into());
            fork.push(edit.id);
            frames.push(edit);
        }
        edit = stream.edit(hot_id, grant, fork.into_iter().collect(), [grant].into());
        head = edit.id;
        frames.push(edit);
    }
    let extra_fork = stream.edit(hot_id, grant, [base].into(), [grant].into());
    let fork_head = extra_fork.id;
    frames.push(extra_fork);
    let join = stream.edit(hot_id, grant, [head, fork_head].into(), [grant].into());
    let mut hot_head = join.id;
    frames.push(join);
    for _ in 0..len / 20 {
        let next = stream.edit(hot_id, grant, [hot_head].into(), Frontier::root());
        hot_head = next.id;
        frames.push(next);
    }
    let mut tree = hot_id;
    let mut cold_tail = vec![hot_head];
    while frames.len() < len {
        let create = stream.create_doc(grant, Some(tree));
        tree = create.id;
        frames.push(create);
        if frames.len() < len {
            let cross = cold_tail.last().copied().unwrap();
            let first = stream.edit(tree, grant, Frontier::root(), [tree, cross].into());
            let first_id = first.id;
            frames.push(first);
            let tail = if frames.len() < len {
                let second = stream.edit(tree, grant, [first_id].into(), [grant].into());
                let tail = second.id;
                frames.push(second);
                tail
            } else {
                first_id
            };
            // Keep eight independent cross-document chains of dependencies.
            if cold_tail.len() < 8 {
                cold_tail.insert(0, tail);
            } else {
                cold_tail.pop();
                cold_tail.insert(0, tail);
            }
        }
    }
    History {
        frames,
        grant,
        tree,
        hot: hot_id,
        hot_head,
        cold_tail,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Space {
    leaves: u64,
    branches: u64,
    d44: u64,
    rows: u64,
}

fn compare_p1(history: &[Frame], store: &Store, seed: u64) -> (Space, [u64; 2]) {
    let mut map = HashMap::<OpId, u32>::new();
    let mut children = vec![0; history.len()];
    let mut several_parents = 0;
    let mut paired = [Paired::new(), Paired::new()];
    let mut total = Space::default();
    let mut max = Space::default();
    let mut docs = HashMap::<NodeId, (u64, Space)>::new();
    for (i, f) in history.iter().enumerate() {
        several_parents += u64::from(f.op.parents.len() > 1);
        let parents: Vec<_> = f.op.parents.iter().map(|id| map[id]).collect();
        for &p in &parents {
            children[p as usize] += 1;
        }
        let l: Vec<_> = parents
            .iter()
            .copied()
            .chain(f.op.auth_deps.iter().map(|id| map[id]))
            .collect();
        let mut op = Space::default();
        for (pair, deps) in paired.iter_mut().zip([&l, &parents]) {
            let (leaves, branches, row) = pair.add(deps, parents.len());
            op.leaves += leaves;
            op.branches += branches;
            op.d44 += 32 + 24 * leaves + 36 * branches;
            op.rows += 51
                + 8 * u64::from(row.root.is_some())
                + 34 * leaves
                + 43 * branches
                + 17 * u64::from(row.pos == 0);
        }
        total.leaves += op.leaves;
        total.branches += op.branches;
        total.d44 += op.d44;
        total.rows += op.rows;
        max.leaves = max.leaves.max(op.leaves);
        max.branches = max.branches.max(op.branches);
        max.d44 = max.d44.max(op.d44);
        max.rows = max.rows.max(op.rows);
        if let Target::Doc(doc) = f.op.target {
            let (n, space) = docs.entry(doc).or_default();
            *n += 1;
            space.leaves += op.leaves;
            space.d44 += op.d44;
            space.rows += op.rows;
        }
        map.insert(f.id, i as u32);
    }

    use crate::store::bytes::Reader;
    use crate::store::disk::{ReadRows, Value};
    use redb::AccessGuard;
    let txn = store.db.begin_read().unwrap();
    let rows = ReadRows::read(&txn).unwrap();
    let mut chain_counts = [0; 2];
    let mut rng = Rng(seed);
    for (side, (op_tab, chain_tab, node_tab)) in [
        (Tab::ReachLOp, Tab::ReachLChain, Tab::ReachLNode),
        (Tab::ReachROp, Tab::ReachRChain, Tab::ReachRNode),
    ]
    .into_iter()
    .enumerate()
    {
        let expected = &paired[side].port;
        let mut extensions = 0u64;
        for (f, expected) in history.iter().zip(&expected.ops) {
            let row: AccessGuard<'_, Value> = rows.required(op_tab, &f.id.0).unwrap();
            let mut r = Reader::versioned(row.value()).unwrap();
            assert_eq!(r.u64().unwrap(), expected.chain);
            let pos = r.u64().unwrap();
            assert_eq!(pos, expected.pos);
            extensions += u64::from(pos != 0);
        }
        let k = history.len() as u64 - extensions;
        assert_eq!(rows[chain_tab].len().unwrap(), k);
        for (i, entry) in rows[chain_tab].iter().unwrap().enumerate() {
            let (key, _) = entry.unwrap();
            assert_eq!(key.value(), &(i as u64).to_be_bytes());
        }
        chain_counts[side] = k;
        let tag_counts = rows[node_tab]
            .iter()
            .unwrap()
            .map(|e| e.unwrap().1.value()[1])
            .fold([0u64; 3], |mut counts, tag| {
                counts[tag as usize] += 1;
                counts
            });
        assert_eq!(tag_counts, [0, expected.leaves, expected.branches]);
        // Compare sampled stored lookups with the index used by the P1 oracle.
        let cut = store.test_read().unwrap();
        for _ in 0..40 {
            let f = &history[rng.next() as usize % history.len()];
            let g = &history[rng.next() as usize % history.len()];
            let ps: Vec<_> =
                f.op.parents
                    .iter()
                    .chain(f.op.auth_deps.iter().filter(|_| side == 0))
                    .map(|id| map[id])
                    .collect();
            let r = paired[side].p1.in_past(&ps, map[&g.id]).0;
            assert_eq!(
                cut.test_membership(f.id, &f.op, g.id, side == 1).unwrap(),
                r
            );
        }
    }

    println!(
        "F stream={} chains={chain_counts:?} per_1000={:?} multi_parents={several_parents} multi_children={}",
        history.len(),
        chain_counts.map(|n| n as f64 * 1000.0 / history.len() as f64),
        children.into_iter().filter(|&n| n > 1).count()
    );
    let mut doc_costs = BTreeMap::<(u64, u64, u64, u64), u64>::new();
    for (ops, space) in docs.into_values() {
        *doc_costs
            .entry((ops, space.leaves, space.d44, space.rows))
            .or_default() += 1;
    }
    println!(
        "F stream={} D44_bytes/additional_leaf_rows+full_logical total={total:?} maxima={max:?} doc_cost_histogram(ops, leaves, D44_bytes, full_bytes)={doc_costs:?}",
        history.len()
    );

    let mut full = 0;
    let mut physical = 0;
    for &tab in Tab::ALL.iter().filter(|t| t.name().starts_with("reach_")) {
        let stats = rows[tab].stats().unwrap();
        let logical = rows[tab]
            .iter()
            .unwrap()
            .map(|e| {
                let (k, v) = e.unwrap();
                (k.value().len() + v.value().len()) as u64
            })
            .sum::<u64>();
        let held = stats.stored_bytes() + stats.metadata_bytes() + stats.fragmented_bytes();
        full += logical;
        physical += held;
        println!(
            "F {} table={} full={} stored={} metadata={} fragmented={} leaf_pages={} branch_pages={}",
            history.len(),
            tab.name(),
            logical,
            stats.stored_bytes(),
            stats.metadata_bytes(),
            stats.fragmented_bytes(),
            stats.leaf_pages(),
            stats.branch_pages()
        );
    }
    assert_eq!(full, total.rows);
    println!(
        "F {} per_op D44={:.3} leaves={:.5} full={:.3} redb={:.3} redb/D44={:.3} exceeds_4x={}",
        history.len(),
        total.d44 as f64 / history.len() as f64,
        total.leaves as f64 / history.len() as f64,
        full as f64 / history.len() as f64,
        physical as f64 / history.len() as f64,
        physical as f64 / total.d44 as f64,
        physical > 4 * total.d44
    );
    (total, chain_counts)
}

fn check_a3(c: &Counters, chains: [u64; 2], frames: impl IntoIterator<Item = (OpId, Op)>) {
    let frames: HashMap<_, _> = frames.into_iter().collect();
    assert_eq!(c.stage_reruns, 0);
    assert_eq!(c.walk_visits, 0);
    for j in &c.judgments {
        assert_eq!(j.grant, frames[&j.op].grant);
        assert!(
            j.dependency_frames.is_empty() || j.dependency_frames.as_slice() == j.grant.as_slice(),
            "{j:?}"
        );
    }
    for q in &c.queries {
        let op = &frames[&q.op];
        let index = match q.kind {
            QueryKind::TreeMove | QueryKind::ReplayPast => 1,
            QueryKind::Revocation | QueryKind::Antichain => continue,
            _ => 0,
        };
        let k = chains[index];
        let dependencies = op.parents.len() + if index == 0 { op.auth_deps.len() } else { 0 };
        assert_eq!(q.dependencies, dependencies as u64);
        let bound = if k == 0 {
            0
        } else {
            1 + dependencies as u64 * (u64::from(u64::BITS - (k - 1).leading_zeros()) + 2)
        };
        assert!(
            q.work.op_rows + q.work.node_rows <= bound,
            "{q:?}, k={k}, bound={bound}"
        );
    }
}

fn check_cold_replay(c: &Counters, expected_rows: u64) {
    assert_eq!(c.stored_row_predicates, 0, "stage 3 predicates in load");
    assert_eq!(c.kernel_replay, 0);
    assert_eq!(c.kernel_judgments, 0);
    assert_eq!(c.kernel_past_walk_steps, 0);
    assert_eq!(c.replica_load_frames, expected_rows);
    assert_eq!(c.trusted_replay, expected_rows);
    // The P2b stream has no Undo or Revert.
    assert_eq!(c.replay_past_questions, 0);
    assert_eq!(c.replay_past_index_reads, 0);
}

fn group_f(len: usize) {
    let dir = Directory::new();
    let mut stream = Stream::new();
    let history = mixed(&mut stream, len);
    let mut store = Store::create(
        &dir.0,
        &stream.descriptor,
        stream.pin,
        batch_options(),
        &|| None,
    )
    .unwrap();
    store.set_shadow_oracle(false);
    ingest(&mut store, &history.frames);
    let (_, chains) = compare_p1(&history.frames, &store, 0x0630);
    store.set_a3_counting(true);

    let governance = stream.grant(Some(history.grant));
    let other_grant = governance.id;
    let tree = stream.create_doc(history.grant, Some(history.tree));
    let edit = stream.edit(
        history.hot,
        history.grant,
        [history.hot_head].into(),
        Frontier::root(),
    );
    for (name, frame) in [
        ("repository", governance),
        ("tree", tree),
        ("document", edit),
    ] {
        let begin = Instant::now();
        assert_admitted(&mut store, &[&frame.wire]);
        let elapsed = begin.elapsed();
        let counters = store.take_a3_counters();
        let load_rows = if matches!(frame.op.target, Target::Doc(_)) {
            history
                .frames
                .iter()
                .filter(|prior| prior.op.target == frame.op.target)
                .count() as u64
        } else {
            0
        };
        check_cold_replay(&counters, load_rows);
        check_a3(&counters, chains, [(frame.id, frame.op)]);
        assert_eq!(counters.judgments.len(), 1);
        assert_eq!(counters.wake_ups, 0);
        println!(
            "F {len} append={name} time_us={} counters={counters:?}",
            elapsed.as_micros()
        );
    }

    let trigger = stream.create_doc(history.grant, Some(history.tree));
    let mut parked = (0..12)
        .map(|i| {
            let grant = if i % 2 == 0 {
                history.grant
            } else {
                other_grant
            };
            stream.edit(
                trigger.id,
                grant,
                Frontier::root(),
                [trigger.id, grant].into(),
            )
        })
        .collect::<Vec<_>>();
    for f in &parked {
        assert_eq!(
            store.deliver(&f.wire, &|| None).unwrap(),
            Response::New(State::Parked)
        );
    }
    store.take_a3_counters();
    assert_admitted(&mut store, &[&trigger.wire]);
    let wake = store.take_a3_counters();
    check_cold_replay(&wake, 0);
    assert_eq!(wake.wake_ups, 12);
    assert_eq!(wake.judgments.len(), 13);
    assert!(
        wake.judgments
            .iter()
            .all(|j| j.dependency_frames.as_slice() == j.grant.as_slice())
    );
    assert_eq!(
        wake.judgments
            .iter()
            .filter(|j| j.grant == Some(other_grant))
            .count(),
        6
    );
    check_a3(
        &wake,
        [chains[0] + 13, chains[1] + 13],
        parked
            .iter()
            .chain([&trigger])
            .map(|f| (f.id, f.op.clone())),
    );
    println!(
        "F {len} wake_ups={} judgments={} dependency_frames={} stage_reruns={} walk_visits={} replica_load_frames={} kernel_replay={}",
        wake.wake_ups,
        wake.judgments.len(),
        wake.judgments
            .iter()
            .map(|j| j.dependency_frames.len())
            .sum::<usize>(),
        wake.stage_reruns,
        wake.walk_visits,
        wake.replica_load_frames,
        wake.kernel_replay
    );
    parked.sort_unstable_by_key(|f| f.id);
    let current: Frontier = parked.iter().take(2).map(|f| f.id).collect();
    let last = *history.cold_tail.last().unwrap();
    // A distinct cross-DAG edge to the newest cold doc and an independent
    // frontier member on the freshly woken document.
    let mut bridge = stream.grant(Some(history.grant));
    bridge.op.auth_deps = [last].into();
    let body = encode(&bridge.op);
    bridge.id = op_id(&body);
    bridge.wire = encode_frame(&body, &sign_op(&ROOT, &body));
    assert_admitted(&mut store, &[&bridge.wire]);
    store.take_a3_counters();
    let frontier: Frontier = [parked[0].id, last].into();
    let anchor = stream.anchor(history.grant, [bridge.id].into(), current, frontier);
    assert_admitted(&mut store, &[&anchor.wire]);
    let a = store.take_a3_counters();
    check_cold_replay(&a, 0);
    let anchor_past: Vec<_> = a
        .queries
        .iter()
        .filter(|q| q.kind == QueryKind::AnchorPast)
        .collect();
    assert!(anchor_past.iter().any(|q| q.work.probes > 0));
    assert_eq!(
        anchor_past
            .iter()
            .filter(|q| q.target != Some(history.grant))
            .map(|q| q.work.probes)
            .sum::<u64>(),
        1
    );
    check_a3(
        &a,
        [chains[0] + 14, chains[1] + 14],
        [(anchor.id, anchor.op.clone())],
    );
    let Payload::Anchor(payload) = &anchor.op.payload else {
        unreachable!()
    };
    let view = store.test_read().unwrap();
    let selected = a
        .queries
        .iter()
        .find(|q| q.kind == QueryKind::Antichain)
        .unwrap();
    assert_eq!(selected.work.scan, Some(false));
    for scan in [false, true] {
        assert!(view.test_antichain_work(&payload.frontier, scan).unwrap().0);
    }
    println!("F {len} fixed anchor counters={a:?}");
}

#[test]
fn group_f_1k() {
    group_f(1_000);
}
#[test]
fn group_f_10k() {
    group_f(10_000);
}
#[test]
#[ignore = "100,000 admitted operations and a P1 comparison"]
fn group_f_100k() {
    group_f(100_000);
}

#[test]
#[ignore = "repository-wide anchor with 100 million literal pairs"]
fn group_c_repository_wide_anchor_from_disk() {
    let dir = Directory::new();
    let mut stream = Stream::new();
    let first = stream.grant(None);
    let grant = first.id;
    let mut frames = vec![first];
    let mut heads = Vec::new();
    let mut tree = None;
    for _ in 0..10_000 {
        let create = stream.create_doc(grant, tree);
        let doc = create.id;
        tree = Some(doc);
        frames.push(create);
        let mut head = None;
        for _ in 0..3 {
            let auth = if head.is_none() {
                [doc, grant].into()
            } else {
                [grant].into()
            };
            let text = stream.edit(doc, grant, head.into_iter().collect(), auth);
            head = Some(text.id);
            frames.push(text);
        }
        heads.push(head.unwrap());
    }
    let frontier: Frontier = heads.into_iter().collect();
    let anchor = stream.anchor(grant, [grant].into(), frontier.clone(), frontier.clone());
    let mut store = Store::create(
        &dir.0,
        &stream.descriptor,
        stream.pin,
        batch_options(),
        &|| None,
    )
    .unwrap();
    store.set_shadow_oracle(false);
    ingest(&mut store, &frames);
    store.close().unwrap();
    for (name, mode) in [
        ("NotInPast", None),
        ("literal", Some(false)),
        ("scan", Some(true)),
    ] {
        let store = Store::open(&dir.0, stream.pin, batch_options(), &|| None).unwrap();
        let cut = store.test_read().unwrap();
        let start = Instant::now();
        let (answer, work) = match mode {
            None => cut.test_anchor_past(&frontier, &anchor.op).unwrap(),
            Some(scan) => cut.test_antichain_work(&frontier, scan).unwrap(),
        };
        let elapsed = start.elapsed();
        assert!(answer);
        match mode {
            None => assert_eq!((work.probes, work.node_rows), (0, 0)),
            Some(false) => assert_eq!(work.literal_lookups, 10_000 * 9_999),
            Some(true) => assert_eq!(work.scan_entries, 20_000),
        }
        println!(
            "C I6-like {name} elapsed_us={} {work:?} fresh redb open, OS page cache retained",
            elapsed.as_micros()
        );
    }
}
