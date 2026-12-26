//! The builder's command path against Claude's independent command oracle
//! (P5-6 steps 1, 3, 4 and 5; `doc.edit` is in [`edit`], the other tree
//! commands, anchors and aliases in [`change`], undo and redo in [`control`]):
//! seeded random stores of grants (leases, revocations,
//! dominated and sibling grants, grants dominated through `auth_deps`,
//! unbound authors), sessions held open across them, and tree histories (trashed directories, documents, a
//! proposal branch), then `doc.create`/`dir.create` commands with random
//! sessions, authors, branches, parents, names, bases and clock readings; and
//! fixed cases for B5's visibility and 1a's replay order.
//!
//! Each answer must equal the oracle's decision whole (2-p5.md, "The oracle"):
//! - unrecorded: the code, no signature, and no record on an independent read;
//! - refused: the code, no failing frame, zero ops, the detail's tag and bytes,
//!   no signature, and the same receipt on an independent read;
//! - committed: the receipt's new ops in order and its detail, one signature
//!   for each op, over the oracle's bodies; and the builder's frames and the
//!   oracle's, each given to its own copy of the reference `Ledger` holding
//!   the same history, are all admitted.

mod change;
#[path = "../../../deve-ledger/tests/common/mod.rs"]
mod common;
mod control;
mod edit;
mod models;
#[path = "../oracle/command.rs"]
mod oracle;
#[path = "../../../deve-ledger/tests/support/mod.rs"]
mod support;

use deve_core::diff::DiffLimits;
use deve_core::{CommandAnswer, DeviceSigner, Engine, Session};
use deve_ledger::store::codec::{self, Detail, ReceiptOp, RequestKey};
use deve_ledger::store::{
    Admission, CommandSettlement, DeliverySliceLimits, DeviceSignError, Options, Receipt,
    ReceiptState, RequestStatus, Settlement, Store,
};
use deve_ledger::{
    Descriptor, Ledger, Response, State, decode_body, encode, encode_frame, op_id, parse_frame,
    sign_op,
};
use deve_model::request::{Command, CommandBase, RequestV1};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, NodeId, NodeKind,
    NodeRef, Op, OpId, Payload, ProposalScope, Revocation, RevocationReason, SignerKey, Target,
    TreeMove,
};
use oracle::{Call, Create, Decision};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use support::{World as Fixtures, actor, branch, key, repo, seed, unhex};

const CLOCK: deve_ledger::store::Clock<'static> = &|| Some(100);

fn p5_vectors() -> &'static serde_json::Value {
    static V: OnceLock<serde_json::Value> = OnceLock::new();
    V.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../../docs/research/2026-12-15-p5-vectors/vectors.json"
        ))
        .unwrap()
    })
}

fn fixtures() -> &'static Fixtures {
    static W: OnceLock<Fixtures> = OnceLock::new();
    W.get_or_init(Fixtures::build)
}

/// A B5 fixture's frame, or P5's host grant `gH`.
fn fixture(name: &str) -> Vec<u8> {
    if name == "gH" {
        let body = unhex(
            p5_vectors()["p5_fixture_ops"]["gH"]["body"]
                .as_str()
                .unwrap(),
        );
        return encode_frame(&body, &sign_op(&seed("R"), &body));
    }
    let f = fixtures().get(name);
    encode_frame(&f.body, &f.signature)
}

/// Every body the device signed, with its signature, in order.
type Signed = (Vec<u8>, [u8; 64]);

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<Signed>>>);

struct Recorder(&'static str, Log);

impl DeviceSigner for Recorder {
    fn public_key(&self) -> SignerKey {
        key(self.0)
    }
    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        let signature = sign_op(&seed(self.0), body);
        self.1.0.lock().unwrap().push((body.to_vec(), signature));
        Ok(signature)
    }
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

/// An open session, with the key it was opened for and the author the oracle
/// bound at the same moment.
#[derive(Clone, Copy)]
struct Held {
    session: Session,
    key: SignerKey,
    author: Option<ActorId>,
}

/// One store under test: the engine, the oracle's copy of its ops, and the
/// reference `Ledger` holding the same history.
struct Case {
    _dir: tempfile::TempDir,
    engine: Engine,
    world: oracle::World,
    ledger: Ledger,
    log: Log,
    genesis: OpId,
    governance_head: OpId,
    next_intent: u64,
    next_request: u64,
    /// The engine's body limit, as [`Self::limit_bodies`] set it.
    body_limit: usize,
    /// How often [`Self::open`] compared the author beside an external
    /// editor, by what the host's grants named then.
    beside_editors: BTreeMap<&'static str, usize>,
}

impl Case {
    /// A store bootstrapped by `frames[0]`, a genesis grant, then the rest
    /// delivered in order; each must be admitted.
    fn with_frames(frames: &[Vec<u8>]) -> Self {
        Self::with_limits(frames, 64, 10_000)
    }

    /// As [`Self::with_frames`], with the diff's `D_max` and `W_max`.
    fn with_limits(frames: &[Vec<u8>], d_max: u32, w_max: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let descriptor = Descriptor {
            root_key: key("R"),
            nonce: [0; 16],
        };
        let store = Store::create(
            dir.path(),
            &descriptor,
            repo("R1"),
            Options::default(),
            CLOCK,
        )
        .unwrap();
        let log = Log::default();
        let mut engine = Engine::with_diff_limits(
            store,
            dir.path(),
            u64::MAX,
            Box::new(Recorder("K", log.clone())),
            Box::new(|| Some(0)),
            DiffLimits::for_tests(d_max, w_max),
        )
        .unwrap();
        let inputs = [frames[0].as_slice()];
        let digest = RequestV1::signed_entry(repo("R1"), &inputs)
            .unwrap()
            .digest();
        let entry = RequestKey {
            creating_key: key("D1"),
            request_id: [0; 16],
        };
        match engine
            .settle_entry(entry, repo("R1"), digest, &inputs, CLOCK)
            .unwrap()
        {
            Settlement::Receipt(r) => assert_eq!(r.state, ReceiptState::Committed),
            other => panic!("bootstrap: {other:?}"),
        }
        let mut ledger = Ledger::new(repo("R1"), &descriptor, &[1]).unwrap();
        assert_eq!(ledger.deliver(&frames[0]), Response::New(State::Admitted));
        let genesis = op_id(parse_frame(&frames[0]).unwrap().body);
        let mut world = oracle::World::default();
        world.insert(genesis, decode(&frames[0]));
        let mut case = Self {
            _dir: dir,
            engine,
            world,
            ledger,
            log,
            genesis,
            governance_head: genesis,
            next_intent: 1,
            next_request: 1,
            body_limit: 1 << 20,
            beside_editors: BTreeMap::new(),
        };
        for frame in &frames[1..] {
            case.admit(frame);
        }
        case
    }

    fn new() -> Self {
        Self::with_frames(&[fixture("g1")])
    }

    fn limit_bodies(&mut self, bytes: usize) {
        self.engine.test_set_chunk_bound(bytes);
        self.body_limit = bytes;
    }

    fn intent(&mut self) -> IntentId {
        self.next_intent += 1;
        IntentId::from_u64(10_000 + self.next_intent)
    }

    /// Delivers one frame, which the engine and the reference ledger must
    /// both admit.
    fn admit(&mut self, frame: &[u8]) -> OpId {
        let limits = DeliverySliceLimits {
            frames: usize::MAX,
            bytes: usize::MAX,
            time: Duration::MAX,
        };
        let slice = self
            .engine
            .deliver_product_slice(&[frame], limits, CLOCK)
            .unwrap();
        assert_eq!(slice.responses, vec![Response::New(State::Admitted)]);
        assert_eq!(self.ledger.deliver(frame), Response::New(State::Admitted));
        let id = op_id(parse_frame(frame).unwrap().body);
        self.world.insert(id, decode(frame));
        id
    }

    fn deliver(&mut self, op: Op, signer: &str) -> OpId {
        let body = encode(&op);
        self.admit(&encode_frame(&body, &sign_op(&seed(signer), &body)))
    }

    fn governance(&mut self, parents: Frontier, auth_deps: Frontier, payload: Payload) -> OpId {
        let intent = self.intent();
        let op = Op {
            rules: 1,
            repo: repo("R1"),
            target: Target::Repository,
            branch: BranchId::MAIN,
            signer: key("R"),
            author: ActorId::ROOT,
            grant: None,
            intent,
            parents,
            auth_deps,
            payload,
        };
        self.deliver(op, "R")
    }

    /// A grant to the host key `K`.
    fn grant(&mut self, rng: &mut SplitMix64) -> OpId {
        let named = |name: &str, kind| AuthorEntry {
            actor: actor(name),
            kind,
            label: name.into(),
        };
        let person = |name| named(name, ActorKind::Person);
        let editor = |name| named(name, ActorKind::ExternalEditor);
        // Authors sorted by actor ("E" < "P").
        let authors = match rng.below(32) {
            0..=2 => vec![person("E"), person("P")],
            3..=5 => vec![person("E")],
            6..=9 => vec![editor("E"), person("P")],
            10 | 11 => vec![editor("E")],
            12 => vec![editor("P")],
            _ => vec![person("P")],
        };
        let caps = *rng.pick(&[Caps::ALL_V1, Caps::ALL_V1, Caps::TREE, Caps::TEXT]);
        let lease_term = *rng.pick(&[0, 0, 50, 100]);
        let main = rng.below(8) != 0;
        // A sibling of the earlier grants, one that dominates them through
        // `parents`, or one that dominates them through `auth_deps` only.
        let (parents, auth_deps) = match rng.below(3) {
            0 => ([self.genesis].into(), Frontier::root()),
            1 => ([self.governance_head].into(), Frontier::root()),
            // The two sets must be disjoint (B5's `Deps`).
            _ if self.governance_head != self.genesis => {
                ([self.genesis].into(), [self.governance_head].into())
            }
            _ => ([self.genesis].into(), Frontier::root()),
        };
        let id = self.governance(
            parents,
            auth_deps,
            Payload::Grant(Grant {
                grantee: key("K"),
                authors,
                main,
                proposals: ProposalScope::Any,
                caps: Caps(caps),
                lease_term,
                enrolment: None,
                label: "host".into(),
            }),
        );
        self.governance_head = id;
        id
    }

    /// A grant to `K` beside the genesis grant, for every branch.
    fn host_grant(&mut self, authors: &[&str], caps: u16, lease_term: u64) -> OpId {
        let person = |name: &&str| AuthorEntry {
            actor: actor(name),
            kind: ActorKind::Person,
            label: (*name).into(),
        };
        let payload = Payload::Grant(Grant {
            grantee: key("K"),
            authors: authors.iter().map(person).collect(),
            main: true,
            proposals: ProposalScope::Any,
            caps: Caps(caps),
            lease_term,
            enrolment: None,
            label: "host".into(),
        });
        self.governance([self.genesis].into(), Frontier::root(), payload)
    }

    fn revoke(&mut self, grant: OpId) {
        let id = self.governance(
            [grant].into(),
            Frontier::root(),
            Payload::Revocation(Revocation {
                grant,
                reason: RevocationReason::Revoked,
            }),
        );
        self.governance_head = id;
    }

    /// A `MAIN` tree move by `D1` for author `P` under the genesis grant.
    fn peer_move_on(
        &mut self,
        parents: Frontier,
        intent: IntentId,
        child: NodeRef,
        new_parent: NodeId,
        name: &str,
    ) -> OpId {
        let payload = Payload::Move(TreeMove {
            child,
            new_parent,
            name: name.into(),
        });
        self.peer_op(Target::Tree, parents, intent, &[], payload)
    }

    /// A `MAIN` op by `D1` for author `P` under the genesis grant.
    fn peer_op(
        &mut self,
        target: Target,
        parents: Frontier,
        intent: IntentId,
        witnesses: &[OpId],
        payload: Payload,
    ) -> OpId {
        let witnesses = witnesses.iter().copied().chain([self.genesis]).collect();
        let auth_deps = self.world.auth_deps(&parents, &witnesses);
        let op = Op {
            rules: 1,
            repo: repo("R1"),
            target,
            branch: BranchId::MAIN,
            signer: key("D1"),
            author: actor("P"),
            grant: Some(self.genesis),
            intent,
            parents,
            auth_deps,
            payload,
        };
        self.deliver(op, "D1")
    }

    fn peer_move(&mut self, child: NodeRef, new_parent: NodeId, name: &str) -> OpId {
        let parents = self.world.tree_heads(BranchId::MAIN).into_iter().collect();
        let intent = self.intent();
        self.peer_move_on(parents, intent, child, new_parent, name)
    }

    /// Runs one command and checks the builder's whole outcome against the
    /// oracle's decision; returns the outcome's label.
    fn check(
        &mut self,
        held: &Held,
        now_ms: Option<u64>,
        request: &RequestV1<'_>,
        decision: Decision,
        what: &str,
    ) -> String {
        self.next_request += 1;
        let mut request_id = [0; 16];
        request_id[..8].copy_from_slice(&self.next_request.to_be_bytes());
        let key = RequestKey {
            creating_key: held.key,
            request_id,
        };
        self.engine.test_set_clock(Box::new(move || now_ms));
        let answer = self
            .engine
            .command(&held.session, request_id, request)
            .unwrap();
        let signed: Vec<_> = std::mem::take(&mut *self.log.0.lock().unwrap());
        let status = self.engine.request_status(key, request.digest()).unwrap();
        let CommandAnswer::Settled(answer) = answer else {
            panic!("{what}: field error {answer:?}")
        };
        match decision {
            Decision::Unrecorded(code) => {
                let CommandSettlement::Unrecorded(got) = answer else {
                    panic!("{what}: want unrecorded {code}, got {answer:?}")
                };
                assert_eq!(got.name(), code, "{what}");
                assert!(signed.is_empty(), "{what}: signed");
                assert_eq!(status, RequestStatus::Unknown, "{what}");
                code.into()
            }
            Decision::Refused(code, detail) => {
                let (r, admissions) = receipt(answer, what);
                assert_eq!(admissions, None, "{what}: a refusal admits nothing");
                let want = expected(key, request.digest(), Some((code, None)), &[], &detail);
                assert_eq!(r, want, "{what}: {detail:?}");
                assert!(signed.is_empty(), "{what}: signed");
                assert_eq!(status, RequestStatus::Receipt(r), "{what}");
                code.into()
            }
            Decision::Rejected(code, op) => {
                let (r, admissions) = receipt(answer, what);
                assert_eq!(admissions, None, "{what}: a refusal admits nothing");
                let body = encode(&op);
                let failing = Some((code, Some(op_id(&body))));
                let want = expected(key, request.digest(), failing, &[], &Detail::None);
                assert_eq!(r, want, "{what}");
                assert_eq!(status, RequestStatus::Receipt(r), "{what}");
                let [(got, signature)] = signed.as_slice() else {
                    panic!("{what}: one signature")
                };
                assert_eq!(*got, body, "{what}");
                let frame = encode_frame(got, signature);
                let judged = self.ledger.clone().deliver(&frame);
                let Response::New(State::Rejected(why)) = judged else {
                    panic!("{what}: {judged:?}")
                };
                assert_eq!(why.name(), code, "{what}");
                code.into()
            }
            Decision::Plan(ops, detail) => {
                let bodies: Vec<_> = ops.iter().map(encode).collect();
                let ids: Vec<OpId> = bodies.iter().map(|b| op_id(b)).collect();
                let (r, admissions) = receipt(answer, what);
                // No history here parks an op, so the commit wakes none; a
                // command without a new op makes no delivery commit.
                let new = |id: &OpId| !self.world.ops.contains_key(id);
                let admitted: Vec<_> = ids
                    .iter()
                    .zip(&ops)
                    .filter(|(id, _)| new(id))
                    .map(|(&id, op)| Admission {
                        id,
                        target: op.target,
                        branch: op.branch,
                    })
                    .collect();
                let commit = (!admitted.is_empty()).then_some(admitted);
                assert_eq!(admissions, commit, "{what}: admissions");
                let listed: Vec<_> = ids
                    .iter()
                    .map(|&id| ReceiptOp { id, new: new(&id) })
                    .collect();
                let want = expected(key, request.digest(), None, &listed, &detail);
                assert_eq!(r, want, "{what}: {detail:?}");
                assert_eq!(status, RequestStatus::Receipt(r), "{what}");
                let got: Vec<_> = signed.iter().map(|(b, _)| b.clone()).collect();
                assert!(got == bodies, "{what}: signed bodies\n{ops:#?}\n{:#?}", {
                    let ops = got.iter().map(|b| decode_body(b).unwrap().op);
                    ops.collect::<Vec<_>>()
                });
                let mut reference = self.ledger.clone();
                for (body, (_, signature)) in bodies.iter().zip(&signed) {
                    let ours = encode_frame(body, &sign_op(&seed("K"), body));
                    let theirs = encode_frame(body, signature);
                    let admitted = if new(&op_id(body)) {
                        Response::New(State::Admitted)
                    } else {
                        Response::Duplicate(State::Admitted)
                    };
                    assert_eq!(reference.deliver(&ours), admitted, "{what}: the oracle's");
                    assert_eq!(
                        self.ledger.deliver(&theirs),
                        admitted,
                        "{what}: the builder's"
                    );
                }
                // What any op of the command carries.
                let mut label = if ops.is_empty() {
                    "committed, no op"
                } else {
                    "committed, no witness"
                };
                for op in ops.iter().filter(|op| !op.auth_deps.is_empty()) {
                    if op.auth_deps.contains(&op.grant.unwrap()) {
                        label = "committed, grant witness";
                        continue;
                    }
                    let content = |d: &OpId| self.world.ops[d].target != Target::Repository;
                    assert!(op.auth_deps.iter().any(content), "{what}: its witnesses");
                    if label == "committed, no witness" {
                        label = "committed, content witness";
                    }
                }
                for (id, op) in ids.into_iter().zip(ops) {
                    self.world.insert(id, op);
                }
                label.into()
            }
        }
    }

    /// Opens a session; both sides must bind the same author.
    fn open(&mut self, with: SignerKey) -> Held {
        let author = self.world.session_author(key("K"), with);
        let session = self.engine.open_session(with).unwrap();
        assert_eq!((session.key(), session.author()), (with, author));
        let [editors, others] = self.world.named_authors(key("K"));
        let named = match others.len() {
            _ if with != key("K") || editors.is_empty() => None,
            0 => Some("no author beside external editors alone"),
            1 if editors.is_disjoint(&others) => Some("an author beside an external editor"),
            1 => Some("an author that is an external editor too"),
            _ => None,
        };
        if let Some(named) = named {
            *self.beside_editors.entry(named).or_default() += 1;
        }
        Held {
            session,
            key: with,
            author,
        }
    }

    /// What every command carries, for the oracle.
    fn call<'a>(
        held: &Held,
        author: ActorId,
        on: BranchId,
        base: &'a Frontier,
        intent: IntentId,
        now_ms: Option<u64>,
    ) -> Call<'a> {
        Call {
            repo: repo("R1"),
            host_key: key("K"),
            session_key: held.key,
            session_author: held.author,
            author,
            branch: on,
            base,
            intent,
            now_ms,
        }
    }

    /// [`Self::create_in`] a session opened just before the command.
    #[allow(clippy::too_many_arguments)]
    fn create(
        &mut self,
        session: SignerKey,
        author: ActorId,
        on: BranchId,
        base: Frontier,
        parent: NodeId,
        name: &str,
        kind: NodeKind,
        now_ms: Option<u64>,
    ) -> (Decision, String) {
        let held = self.open(session);
        self.create_in(&held, author, on, base, parent, name, kind, now_ms)
    }

    /// One creation command, decided by the oracle and checked.
    #[allow(clippy::too_many_arguments)]
    fn create_in(
        &mut self,
        held: &Held,
        author: ActorId,
        on: BranchId,
        base: Frontier,
        parent: NodeId,
        name: &str,
        kind: NodeKind,
        now_ms: Option<u64>,
    ) -> (Decision, String) {
        let intent = self.intent();
        let command_base = CommandBase {
            branch: on,
            base: base.clone(),
            intent,
        };
        let command = match kind {
            NodeKind::Doc => Command::DocCreate {
                parent,
                base: command_base,
                name,
            },
            NodeKind::Dir => Command::DirCreate {
                parent,
                base: command_base,
                name,
            },
        };
        let request = RequestV1::command(repo("R1"), author, command).unwrap();
        let decision = self.world.create(&Create {
            call: Self::call(held, author, on, &base, intent, now_ms),
            parent,
            name,
            kind,
            body_limit: self.body_limit,
        });
        let what =
            format!("{kind:?} {name:?} under {parent:?} on {on:?}, base {base:?}, now {now_ms:?}");
        let label = self.check(held, now_ms, &request, decision.clone(), &what);
        (decision, label)
    }
}

fn decode(frame: &[u8]) -> Op {
    decode_body(parse_frame(frame).unwrap().body).unwrap().op
}

/// The receipt, and the first admissions of the commit that answered it.
fn receipt(answer: CommandSettlement, what: &str) -> (Receipt, Option<Vec<Admission>>) {
    let CommandSettlement::Settled {
        settlement: Settlement::Receipt(r),
        commit,
    } = answer
    else {
        panic!("{what}: want a receipt, got {answer:?}")
    };
    (r, commit.map(|c| c.admissions))
}

/// The receipt of a decision, its fingerprint hashed here from S1 §3 and its
/// errata after D52 (U1 to U3) over the record's bytes. Every section here fits
/// in one page. A rejection has its code, and the first built op's ID if B5
/// refused it.
fn expected(
    key: RequestKey,
    digest: [u8; 32],
    rejected: Option<(&str, Option<OpId>)>,
    ops: &[ReceiptOp],
    detail: &Detail,
) -> Receipt {
    let (detail_tag, bytes) = codec::encode_detail(detail).unwrap();
    assert!(ops.len() <= 1024 && bytes.len() <= 65536, "one page each");
    // `requests`' value (S1 §3): version, digest, form (a command), state;
    // a rejection's code and `failing` (index, op), or the op count; the
    // detail's tag and length.
    let mut hash = Sha256::new();
    hash.update(b"deve-notebook.receipt\0");
    hash.update([1]);
    hash.update(digest);
    hash.update([1]);
    if let Some((code, failing)) = rejected {
        hash.update([2]);
        hash.update((code.len() as u32).to_be_bytes());
        hash.update(code);
        match failing {
            None => hash.update([0]),
            Some(op) => {
                hash.update([1, 0, 0, 0, 0, 1]);
                hash.update(op.0);
            }
        }
    } else {
        hash.update([1]);
        hash.update((ops.len() as u64).to_be_bytes());
    }
    hash.update(detail_tag.to_be_bytes());
    hash.update((bytes.len() as u64).to_be_bytes());
    for op in ops {
        hash.update(op.id.0);
        hash.update([u8::from(op.new)]);
    }
    hash.update(&bytes);
    Receipt {
        repo: repo("R1"),
        key,
        digest,
        state: match rejected {
            None => ReceiptState::Committed,
            Some((code, failing)) => ReceiptState::Rejected {
                code: code.into(),
                failing: failing.map(|op| codec::Failing {
                    index: 0,
                    op: Some(op),
                }),
            },
        },
        op_count: ops.len() as u64,
        detail_tag,
        detail_bytes: bytes.len() as u64,
        fingerprint: hash.finalize().into(),
        inline_ops: ops.to_vec(),
        inline_detail: Some(bytes),
    }
}

/// Outcome labels, per method.
type Seen = BTreeMap<(NodeKind, String), usize>;

/// One seeded scenario: a governance prefix, then commands in sessions held
/// open across grants, revocations and peer tree moves. The first session
/// opens before any grant to the host.
fn scenario(seed_value: u64, seen: &mut Seen, facets: &mut BTreeMap<&'static str, usize>) {
    let mut rng = SplitMix64(seed_value);
    let mut case = Case::new();
    // Another key with one author, `P`, beside `D1`, whose `g1` names an
    // external editor too.
    case.admit(&fixture("g4"));
    let mut sessions = vec![case.open(key("K"))];
    let mut grants = Vec::new();
    for _ in 0..1 + rng.below(4) {
        grants.push(case.grant(&mut rng));
    }
    for &g in &grants {
        if rng.below(5) == 0 {
            case.revoke(g);
        }
    }
    sessions.push(case.open(key("K")));
    let names = ["a", "b", "c"];
    let proposal = branch("B");
    for step in 0..24 {
        if rng.below(6) == 0 {
            if rng.below(2) == 0 {
                grants.push(case.grant(&mut rng));
            } else {
                let g = *rng.pick(&grants);
                case.revoke(g);
            }
        }
        if rng.below(8) == 0 {
            let i = rng.below(sessions.len());
            sessions[i] = case.open(key("K"));
        }
        let tree = case.world.tree(BranchId::MAIN);
        let main_nodes: Vec<NodeId> = tree.keys().copied().collect();
        // Now and then a peer trashes a node or creates a document on MAIN.
        if !main_nodes.is_empty() && rng.below(6) == 0 {
            let n = *rng.pick(&main_nodes);
            let name = tree[&n].1.clone();
            case.peer_move(NodeRef::Existing(n), NodeId::TRASH, &name);
            continue;
        }
        if rng.below(8) == 0 {
            let name = *rng.pick(&names);
            case.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, name);
            continue;
        }
        let on = if rng.below(4) == 0 {
            proposal
        } else {
            BranchId::MAIN
        };
        let nodes: Vec<NodeId> = case.world.tree(on).keys().copied().collect();
        // Any tree op, on either branch: one only the proposal sees is not
        // visible on MAIN.
        let tree_ops: Vec<OpId> = case
            .world
            .ops
            .iter()
            .filter(|(_, o)| o.target == Target::Tree)
            .map(|(id, _)| *id)
            .collect();
        let base: Frontier = match rng.below(8) {
            0 => Frontier::root(),
            1 if !tree_ops.is_empty() => [*rng.pick(&tree_ops)].into(),
            2 => [OpId([0x5a; 32])].into(),
            3 => [grants[0]].into(),
            _ => case.world.tree_heads(on).into_iter().collect(),
        };
        let parent = match rng.below(8) {
            0 => NodeId::TRASH,
            1 => NodeId([0x5a; 32]),
            2 | 3 => NodeId::ROOT,
            _ if !nodes.is_empty() => *rng.pick(&nodes),
            _ => NodeId::ROOT,
        };
        let kind = *rng.pick(&[NodeKind::Doc, NodeKind::Dir, NodeKind::Dir]);
        let name = *rng.pick(&names);
        let held = if rng.below(10) == 0 {
            case.open(key(rng.pick::<&str>(&["D1", "D2"])))
        } else {
            // Mostly a session with an author: the others answer before any
            // other check.
            let bound: Vec<Held> = sessions
                .iter()
                .copied()
                .filter(|h| h.author.is_some())
                .collect();
            if bound.is_empty() || rng.below(4) == 0 {
                *rng.pick(&sessions)
            } else {
                *rng.pick(&bound)
            }
        };
        let author = match (rng.below(10), held.author) {
            (0, _) => actor("E"),
            (1..9, Some(bound)) => bound,
            _ => actor("P"),
        };
        // The author a session opened at this cut would have.
        let fresh = case.world.session_author(key("K"), held.key);
        let now_ms = *rng.pick(&[
            None,
            Some(0),
            Some(49_999),
            Some(50_000),
            Some(99_999),
            Some(100_000),
        ]);
        let hidden = on == BranchId::MAIN
            && base
                .iter()
                .any(|h| case.world.ops.get(h).is_some_and(|o| o.branch == proposal));
        let (decision, label) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            case.create_in(&held, author, on, base, parent, name, kind, now_ms)
        }))
        .unwrap_or_else(|e| {
            eprintln!("seed {seed_value}, step {step}");
            std::panic::resume_unwind(e)
        });
        let lifetime = match &decision {
            Decision::Plan(..) if fresh != Some(author) => {
                Some("committed for an author a new session would not have")
            }
            Decision::Refused("SigningRefused:Revoked", _) if fresh != Some(author) => {
                Some("SigningRefused:Revoked for an author a new session would not have")
            }
            Decision::Unrecorded("AuthorNotBound") if fresh == Some(author) => {
                Some("AuthorNotBound for the author a new session would have")
            }
            _ => None,
        };
        let facet = match &decision {
            Decision::Refused("NameExists", Detail::TreePositions(v)) if v.len() > 1 => {
                Some("NameExists, several holders")
            }
            Decision::Refused("UnknownBase", _) if hidden => {
                Some("UnknownBase, a head only the proposal sees")
            }
            Decision::Plan(ops, _) if ops[0].branch == proposal => {
                Some("committed on the proposal")
            }
            _ => None,
        };
        for f in facet.into_iter().chain(lifetime) {
            *facets.entry(f).or_default() += 1;
        }
        *seen.entry((kind, label)).or_default() += 1;
    }
    for (named, opened) in case.beside_editors {
        *facets.entry(named).or_default() += opened;
    }
}

#[test]
fn create_against_oracle() {
    let mut seen = Seen::new();
    let mut facets = BTreeMap::new();
    for seed_value in 0..128 {
        scenario(seed_value, &mut seen, &mut facets);
    }
    eprintln!(
        "{seen:#?}
{facets:#?}"
    );
    for f in [
        "NameExists, several holders",
        "UnknownBase, a head only the proposal sees",
        "committed on the proposal",
        "committed for an author a new session would not have",
        "SigningRefused:Revoked for an author a new session would not have",
        "AuthorNotBound for the author a new session would have",
        "no author beside external editors alone",
        "an author beside an external editor",
        "an author that is an external editor too",
    ] {
        assert!(facets.contains_key(f), "{f} never reached");
    }
    // Every outcome the oracle models is reached by each method; a committed
    // op both with and without the grant as its witness.
    let all = [
        "committed, no witness",
        "committed, grant witness",
        "AuthorNotBound",
        "CommandNeedsHostSession",
        "ClockUnavailable",
        "UnknownBase",
        "NodeNotInBase",
        "NodeNotPlaced:parent",
        "NotADirectoryTarget:parent",
        "NameExists",
        "SigningRefused:Revoked",
        "SigningRefused:LeaseExpired",
        "SigningRefused:NoGrant",
    ];
    for kind in [NodeKind::Doc, NodeKind::Dir] {
        for code in all {
            assert!(
                seen.contains_key(&(kind, code.to_string())),
                "{kind:?}: {code} never reached"
            );
        }
    }
    let labels: std::collections::BTreeSet<&str> = seen.keys().map(|(_, l)| l.as_str()).collect();
    assert!(
        labels.iter().all(|l| all.contains(l)),
        "an outcome outside the modelled list: {labels:?}"
    );
}

/// `store_S`: `g1`, `gH`, `c0`, `t0`, `m1`.
fn store_s(extra: &[Vec<u8>]) -> Case {
    let mut frames: Vec<Vec<u8>> = ["g1", "gH", "c0", "t0", "m1"]
        .iter()
        .map(|n| fixture(n))
        .collect();
    frames.extend_from_slice(extra);
    Case::with_frames(&frames)
}

fn plan_grant(d: &Decision) -> OpId {
    match d {
        Decision::Plan(ops, _) => ops[0].grant.unwrap(),
        other => panic!("want a plan: {other:?}"),
    }
}

/// B5 §B.3: an anchor has no branch view, so a base naming one is not
/// contained, even on `MAIN`.
#[test]
fn anchor_head_is_not_contained() {
    let mut case = store_s(&[fixture("AN3")]);
    let anchor = op_id(parse_frame(&fixture("AN3")).unwrap().body);
    let (d, _) = case.create(
        key("K"),
        actor("P"),
        BranchId::MAIN,
        [anchor].into(),
        NodeId::ROOT,
        "new",
        NodeKind::Doc,
        Some(1000),
    );
    assert_eq!(d, Decision::Refused("UnknownBase", Detail::None));
}

/// B5 §B.3: a proposal sees `MAIN`'s tree ops, so `m1` is a valid base on
/// `B`, and the move is built on `MAIN`'s heads.
#[test]
fn proposal_sees_main() {
    let mut case = store_s(&[]);
    let m1 = op_id(parse_frame(&fixture("m1")).unwrap().body);
    let (d, _) = case.create(
        key("K"),
        actor("P"),
        branch("B"),
        [m1].into(),
        NodeId::ROOT,
        "new",
        NodeKind::Dir,
        Some(1000),
    );
    let Decision::Plan(ops, _) = &d else {
        panic!("{d:?}")
    };
    assert_eq!(ops[0].parents, [m1].into());
}

/// 1a §3: concurrent moves apply in `(lamport, OpId)` order, not by ID among
/// the ready ones. `X` and `Y` move one node from the same head; `Z` follows
/// `X` and trashes it. With `Z < Y` by ID, a ready-set order would apply `Y`
/// last and leave the node at `ROOT/taken`; the sorted replay leaves it in
/// `TRASH`, so creating `ROOT/taken` succeeds.
#[test]
fn concurrent_moves_replay_by_timestamp() {
    let mut case = store_s(&[]);
    let head = case.peer_move(NodeRef::New(NodeKind::Dir), NodeId::ROOT, "n");
    let node = NodeId(head.0);
    // Choose intents so that X < Y and Z < Y by ID.
    let body = |case: &Case, parents: Frontier, intent: u64, to: NodeId, name: &str| {
        let past: std::collections::BTreeSet<OpId> = parents
            .iter()
            .flat_map(|h| case.world.closure_l(*h))
            .collect();
        let op = Op {
            rules: 1,
            repo: repo("R1"),
            target: Target::Tree,
            branch: BranchId::MAIN,
            signer: key("D1"),
            author: actor("P"),
            grant: Some(case.genesis),
            intent: IntentId::from_u64(intent),
            parents,
            auth_deps: if past.contains(&case.genesis) {
                Frontier::root()
            } else {
                [case.genesis].into()
            },
            payload: Payload::Move(TreeMove {
                child: NodeRef::Existing(node),
                new_parent: to,
                name: name.into(),
            }),
        };
        op_id(&encode(&op))
    };
    let (mut xi, mut yi, mut zi) = (None, None, None);
    'search: for x in 4000..4100 {
        let xid = body(&case, [head].into(), x, NodeId::ROOT, "interim");
        for y in 5000..5100 {
            let yid = body(&case, [head].into(), y, NodeId::ROOT, "taken");
            if xid > yid {
                continue;
            }
            for z in 6000..6100 {
                // X's past holds the genesis grant, so Z needs no witness.
                let zop_id = {
                    let op = Op {
                        rules: 1,
                        repo: repo("R1"),
                        target: Target::Tree,
                        branch: BranchId::MAIN,
                        signer: key("D1"),
                        author: actor("P"),
                        grant: Some(case.genesis),
                        intent: IntentId::from_u64(z),
                        parents: [xid].into(),
                        auth_deps: Frontier::root(),
                        payload: Payload::Move(TreeMove {
                            child: NodeRef::Existing(node),
                            new_parent: NodeId::TRASH,
                            name: "interim".into(),
                        }),
                    };
                    op_id(&encode(&op))
                };
                if zop_id < yid {
                    (xi, yi, zi) = (Some(x), Some(y), Some(z));
                    break 'search;
                }
            }
        }
    }
    let (x, y, z) = (xi.unwrap(), yi.unwrap(), zi.unwrap());
    let xid = case.peer_move_on(
        [head].into(),
        IntentId::from_u64(x),
        NodeRef::Existing(node),
        NodeId::ROOT,
        "interim",
    );
    let yid = case.peer_move_on(
        [head].into(),
        IntentId::from_u64(y),
        NodeRef::Existing(node),
        NodeId::ROOT,
        "taken",
    );
    let zid = case.peer_move_on(
        [xid].into(),
        IntentId::from_u64(z),
        NodeRef::Existing(node),
        NodeId::TRASH,
        "interim",
    );
    assert!(xid < yid && zid < yid);
    assert_eq!(case.world.tree(BranchId::MAIN)[&node].0, NodeId::TRASH);
    let (d, _) = case.create(
        key("K"),
        actor("P"),
        BranchId::MAIN,
        [yid, zid].into(),
        NodeId::ROOT,
        "taken",
        NodeKind::Doc,
        Some(1000),
    );
    assert!(matches!(d, Decision::Plan(..)), "{d:?}");
}

/// S2 §1.3: a grant whose `auth_deps` hold an older grant dominates it,
/// though its `parents` do not; the command signs under the newer grant even
/// when the older one has the smaller ID.
#[test]
fn grant_dominated_through_auth_deps() {
    let gh = decode(&fixture("gH"));
    let gh_id = op_id(&encode(&gh));
    let g1 = op_id(parse_frame(&fixture("g1")).unwrap().body);
    let newer = (3000..3100)
        .map(|n| {
            let mut op = gh.clone();
            op.intent = IntentId::from_u64(n);
            op.parents = [g1].into();
            op.auth_deps = [gh_id].into();
            op
        })
        .find(|op| op_id(&encode(op)) > gh_id)
        .unwrap();
    let newer_id = op_id(&encode(&newer));
    let frame = {
        let body = encode(&newer);
        encode_frame(&body, &sign_op(&seed("R"), &body))
    };
    let mut case = store_s(&[frame]);
    let (d, _) = case.create(
        key("K"),
        actor("P"),
        BranchId::MAIN,
        Frontier::root(),
        NodeId::ROOT,
        "x",
        NodeKind::Doc,
        Some(1000),
    );
    assert_eq!(plan_grant(&d), newer_id);
}

/// S1 §3, `0x0013`: a candidate lists every admitted revocation of its
/// grant, in ID order; here two concurrent ones of `gH`. A TEXT-only grant
/// keeps `P` bound to `K`.
#[test]
fn candidate_lists_every_revocation() {
    let mut case = store_s(&[]);
    let gh = op_id(parse_frame(&fixture("gH")).unwrap().body);
    let genesis = case.genesis;
    case.governance(
        [genesis].into(),
        Frontier::root(),
        Payload::Grant(Grant {
            grantee: key("K"),
            authors: vec![AuthorEntry {
                actor: actor("P"),
                kind: ActorKind::Person,
                label: "P".into(),
            }],
            main: true,
            proposals: ProposalScope::Any,
            caps: Caps(Caps::TEXT),
            lease_term: 0,
            enrolment: None,
            label: "text".into(),
        }),
    );
    case.revoke(gh);
    case.revoke(gh);
    let (d, _) = case.create(
        key("K"),
        actor("P"),
        BranchId::MAIN,
        Frontier::root(),
        NodeId::ROOT,
        "x",
        NodeKind::Dir,
        Some(1000),
    );
    let Decision::Refused("SigningRefused:Revoked", Detail::SigningRefused { candidates, .. }) = &d
    else {
        panic!("{d:?}")
    };
    let c = candidates.iter().find(|c| c.grant == gh).unwrap();
    assert_eq!(c.revocations.len(), 2);
}
