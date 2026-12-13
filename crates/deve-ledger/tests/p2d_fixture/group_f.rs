//! The same P2b group F stream and append checks for cold and warm stores.
use super::reference_crate::store::{Counters, DeliveryBudget, Options, QueryKind, Store};
use super::reference_crate::{
    Descriptor, Response, State, encode, encode_frame, op_id, public_key, repo_id, sign_op,
};
use deve_model::{
    ActorId, ActorKind, Anchor, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, NodeId,
    NodeKind, NodeRef, Op, OpId, Payload, ProposalScope, RepoId, Target, TreeMove,
};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

const ROOT: [u8; 32] = [71; 32];
const EDITOR: [u8; 32] = [72; 32];
const AUTHOR: ActorId = ActorId([73; 32]);

pub struct Directory(pub PathBuf);
impl Directory {
    pub fn new() -> Self {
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

pub fn batch_options() -> Options<'static> {
    Options {
        delivery: DeliveryBudget {
            total_bytes: 0,
            ..DeliveryBudget::default()
        },
        ..Options::default()
    }
}

#[derive(Clone)]
pub struct Frame {
    pub op: Op,
    pub id: OpId,
    pub wire: Vec<u8>,
}

pub struct Stream {
    pub descriptor: Descriptor,
    pub pin: RepoId,
    editor: deve_model::SignerKey,
    next: u64,
}

impl Stream {
    pub fn new() -> Self {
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

    pub fn grant(&mut self, parent: Option<OpId>) -> Frame {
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

    pub fn create_doc(&mut self, grant: OpId, tree: Option<OpId>) -> Frame {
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

    pub fn edit(&mut self, doc: OpId, grant: OpId, parents: Frontier, auth: Frontier) -> Frame {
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

    pub fn anchor(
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

pub fn ingest(store: &mut Store, frames: &[Frame]) {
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

pub fn assert_admitted(store: &mut Store, batch: &[&[u8]]) {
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

fn check_a3(c: &Counters, chains: [u64; 2], frames: impl IntoIterator<Item = (OpId, Op)>) {
    let frames: HashMap<_, _> = frames.into_iter().collect();
    assert_eq!(c.stage_reruns, 0);
    assert_eq!(c.walk_visits, 0);
    assert_eq!(c.judgment_kernel_walk_steps, 0);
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

pub fn group_f(len: usize, warm: bool, index_chains: impl FnOnce(&[Frame], &Store) -> [u64; 2]) {
    let dir = Directory::new();
    let mut stream = Stream::new();
    let history = mixed(&mut stream, len);
    let options = Options {
        replica_budget: if warm { u64::MAX } else { 0 },
        ..batch_options()
    };
    let mut store =
        Store::create(&dir.0, &stream.descriptor, stream.pin, options, &|| None).unwrap();
    store.set_shadow_oracle(false);
    ingest(&mut store, &history.frames);
    let chains = index_chains(&history.frames, &store);
    if warm {
        store.test_check_hot().unwrap();
    }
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
        let document = matches!(frame.op.target, Target::Doc(_));
        assert_eq!(counters.hot_hits, u64::from(warm && document));
        let load_rows = if document && !warm {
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
    let begin = Instant::now();
    assert_admitted(&mut store, &[&trigger.wire]);
    let wake_time = begin.elapsed();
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
        "F {len} wake_time_us={} wake_ups={} judgments={} dependency_frames={} stage_reruns={} walk_visits={} replica_load_frames={} kernel_replay={}",
        wake_time.as_micros(),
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
    let begin = Instant::now();
    assert_admitted(&mut store, &[&anchor.wire]);
    let anchor_time = begin.elapsed();
    let a = store.take_a3_counters();
    check_cold_replay(&a, 0);
    assert_eq!(a.hot_hits, 0);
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
    println!(
        "F {len} anchor_time_us={} counters={a:?}",
        anchor_time.as_micros()
    );
    if warm {
        store.test_check_hot().unwrap();
    }
}
