//! The builder's command path against Claude's independent command oracle
//! (P5-6 step 1): seeded random stores of grants (leases, revocations,
//! dominated and sibling grants, unbound authors) and tree histories (trashed
//! directories, documents), then `doc.create`/`dir.create` commands with
//! random sessions, authors, parents, names, bases and clock readings. Each
//! answer must equal the oracle's decision: the unrecorded code, the recorded
//! code, or the exact op, compared by its `OpId` (so every field and byte).
#![cfg(feature = "testkit")]

#[path = "../../../deve-ledger/tests/common/mod.rs"]
mod common;
#[path = "../oracle/command.rs"]
mod oracle;
#[path = "../../../deve-ledger/tests/support/mod.rs"]
mod support;

use deve_core::{CommandAnswer, DeviceSigner, Engine};
use deve_ledger::store::codec::RequestKey;
use deve_ledger::store::{
    CommandSettlement, DeliverySliceLimits, DeviceSignError, Options, ReceiptState, Settlement,
    Store,
};
use deve_ledger::{Descriptor, Response, State, encode, encode_frame, op_id, sign_op};
use deve_model::request::{Command, CommandBase, RequestV1};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, NodeId, NodeKind,
    NodeRef, Op, OpId, Payload, ProposalScope, Revocation, RevocationReason, SignerKey, Target,
    TreeMove,
};
use oracle::{Create, Decision};
use std::time::Duration;
use support::{World as Fixtures, actor, key, repo, seed};

const CLOCK: deve_ledger::store::Clock<'static> = &|| Some(100);

struct TestSigner(&'static str);

impl DeviceSigner for TestSigner {
    fn public_key(&self) -> SignerKey {
        key(self.0)
    }
    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        Ok(sign_op(&seed(self.0), body))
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

/// One store under test: the engine and the oracle's copy of its ops.
struct Case {
    _dir: tempfile::TempDir,
    engine: Engine,
    world: oracle::World,
    governance_head: OpId,
    next_intent: u64,
    next_request: u64,
}

impl Case {
    fn new() -> Self {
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
        let mut engine = Engine::new(
            store,
            dir.path(),
            u64::MAX,
            Box::new(TestSigner("K")),
            Box::new(|| Some(0)),
        )
        .unwrap();
        // Bootstrap with B5's genesis grant g1 (grantee D1, authors E and P).
        let fixtures = Fixtures::build();
        let g1 = fixtures.get("g1");
        let frame = encode_frame(&g1.body, &g1.signature);
        let inputs = [frame.as_slice()];
        let digest = RequestV1::signed_entry(repo("R1"), &inputs)
            .unwrap()
            .digest();
        let key = RequestKey {
            creating_key: key("D1"),
            request_id: [0; 16],
        };
        match engine
            .settle_entry(key, repo("R1"), digest, &inputs, CLOCK)
            .unwrap()
        {
            Settlement::Receipt(r) => assert_eq!(r.state, ReceiptState::Committed),
            other => panic!("bootstrap: {other:?}"),
        }
        let mut world = oracle::World::default();
        world.insert(g1.id, g1.op.clone());
        Self {
            _dir: dir,
            engine,
            world,
            governance_head: g1.id,
            next_intent: 1,
            next_request: 1,
        }
    }

    fn intent(&mut self) -> IntentId {
        self.next_intent += 1;
        IntentId::from_u64(10_000 + self.next_intent)
    }

    /// Delivers one op signed by `signer`, which must be admitted.
    fn deliver(&mut self, op: Op, signer: &str) -> OpId {
        let body = encode(&op);
        let id = op_id(&body);
        let frame = encode_frame(&body, &sign_op(&seed(signer), &body));
        let limits = DeliverySliceLimits {
            frames: usize::MAX,
            bytes: usize::MAX,
            time: Duration::MAX,
        };
        let slice = self
            .engine
            .deliver_product_slice(&[frame.as_slice()], limits, CLOCK)
            .unwrap();
        assert_eq!(
            slice.responses,
            vec![Response::New(State::Admitted)],
            "{op:?}"
        );
        self.world.insert(id, op);
        id
    }

    fn governance(&mut self, parents: Frontier, payload: Payload) -> OpId {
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
            auth_deps: Frontier::root(),
            payload,
        };
        self.deliver(op, "R")
    }

    /// A grant to the host key `K`.
    fn grant(&mut self, rng: &mut SplitMix64) -> OpId {
        let person = |name: &str| AuthorEntry {
            actor: actor(name),
            kind: ActorKind::Person,
            label: name.into(),
        };
        // Authors sorted by actor ("E" < "P").
        let authors = match rng.below(8) {
            0 => vec![person("E"), person("P")],
            _ => vec![person("P")],
        };
        let caps = *rng.pick(&[Caps::ALL_V1, Caps::ALL_V1, Caps::TREE, Caps::TEXT]);
        let lease_term = *rng.pick(&[0, 0, 50, 100]);
        let main = rng.below(8) != 0;
        // A sibling of the earlier grants, or one that dominates them.
        let parents = if rng.below(2) == 0 {
            [self
                .world
                .ops
                .keys()
                .copied()
                .find(|id| self.is_genesis(*id))
                .unwrap()]
            .into()
        } else {
            [self.governance_head].into()
        };
        let id = self.governance(
            parents,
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

    fn is_genesis(&self, id: OpId) -> bool {
        matches!(&self.world.ops[&id].payload, Payload::Grant(g) if g.grantee == key("D1"))
    }

    fn revoke(&mut self, grant: OpId) {
        let id = self.governance(
            [grant].into(),
            Payload::Revocation(Revocation {
                grant,
                reason: RevocationReason::Revoked,
            }),
        );
        self.governance_head = id;
    }

    /// A tree move by `D1` for author `P` under `g1`, on the current heads.
    fn peer_move(&mut self, child: NodeRef, new_parent: NodeId, name: &str) -> OpId {
        let g1 = self
            .world
            .ops
            .keys()
            .copied()
            .find(|id| self.is_genesis(*id))
            .unwrap();
        let parents: Frontier = self.world.tree_heads().into_iter().collect();
        let past: std::collections::BTreeSet<OpId> = parents
            .iter()
            .flat_map(|h| self.world.closure_l(*h))
            .collect();
        let auth_deps: Frontier = if past.contains(&g1) {
            Frontier::root()
        } else {
            [g1].into()
        };
        let intent = self.intent();
        let op = Op {
            rules: 1,
            repo: repo("R1"),
            target: Target::Tree,
            branch: BranchId::MAIN,
            signer: key("D1"),
            author: actor("P"),
            grant: Some(g1),
            intent,
            parents,
            auth_deps,
            payload: Payload::Move(TreeMove {
                child,
                new_parent,
                name: name.into(),
            }),
        };
        self.deliver(op, "D1")
    }

    /// The engine's answer, reduced to an [`Outcome`].
    fn command(
        &mut self,
        session: SignerKey,
        now_ms: Option<u64>,
        request: &RequestV1<'_>,
    ) -> Outcome {
        self.next_request += 1;
        let mut request_id = [0; 16];
        request_id[..8].copy_from_slice(&self.next_request.to_be_bytes());
        self.engine.test_set_clock(Box::new(move || now_ms));
        match self.engine.command(session, request_id, request).unwrap() {
            CommandAnswer::Settled(CommandSettlement::Unrecorded(code)) => {
                Outcome::Unrecorded(code.name().into())
            }
            CommandAnswer::Settled(CommandSettlement::Settled {
                settlement: Settlement::Receipt(receipt),
                commit,
            }) => match receipt.state {
                ReceiptState::Committed => {
                    let ids: Vec<OpId> = commit
                        .expect("a new commit")
                        .admissions
                        .iter()
                        .map(|a| a.id)
                        .collect();
                    Outcome::Committed(ids)
                }
                ReceiptState::Rejected { code, .. } => Outcome::Refused(code),
            },
            other => panic!("unexpected answer: {other:?}"),
        }
    }
}

/// A command's observable outcome.
#[derive(Debug, Eq, PartialEq)]
enum Outcome {
    Unrecorded(String),
    Refused(String),
    /// The admitted ops' IDs, in order.
    Committed(Vec<OpId>),
}

fn expected(decision: &Decision) -> Outcome {
    match decision {
        Decision::Unrecorded(code) => Outcome::Unrecorded((*code).into()),
        Decision::Refused(code) => Outcome::Refused((*code).into()),
        Decision::Plan(op) => Outcome::Committed(vec![op_id(&encode(op))]),
    }
}

/// One seeded scenario: a governance prefix, then commands interleaved with
/// peer tree moves.
fn scenario(seed_value: u64, seen: &mut std::collections::BTreeMap<String, usize>) {
    let mut rng = SplitMix64(seed_value);
    let mut case = Case::new();
    let mut grants = Vec::new();
    for _ in 0..1 + rng.below(4) {
        grants.push(case.grant(&mut rng));
    }
    for &g in &grants {
        if rng.below(5) == 0 {
            case.revoke(g);
        }
    }
    let names = ["a", "b", "c"];
    for step in 0..24 {
        let tree = case.world.tree();
        let nodes: Vec<NodeId> = tree.keys().copied().collect();
        // Now and then a peer trashes a node or creates a document.
        if !nodes.is_empty() && rng.below(6) == 0 {
            let n = *rng.pick(&nodes);
            let name = tree[&n].1.clone();
            case.peer_move(NodeRef::Existing(n), NodeId::TRASH, &name);
            continue;
        }
        if rng.below(8) == 0 {
            let name = *rng.pick(&names);
            case.peer_move(NodeRef::New(NodeKind::Doc), NodeId::ROOT, name);
            continue;
        }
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
            _ => case.world.tree_heads().into_iter().collect(),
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
        let session = if rng.below(10) == 0 {
            key("D1")
        } else {
            key("K")
        };
        let author = if rng.below(10) == 0 {
            actor("E")
        } else {
            actor("P")
        };
        let now_ms = *rng.pick(&[
            None,
            Some(0),
            Some(49_999),
            Some(50_000),
            Some(99_999),
            Some(100_000),
        ]);
        let intent = case.intent();
        let command_base = CommandBase {
            branch: BranchId::MAIN,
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
        let decision = case.world.create(&Create {
            repo: repo("R1"),
            host_key: key("K"),
            session_key: session,
            author,
            branch: BranchId::MAIN,
            base: &base,
            intent,
            parent,
            name,
            kind,
            now_ms,
        });
        let got = case.command(session, now_ms, &request);
        assert_eq!(
            got,
            expected(&decision),
            "seed {seed_value}, step {step}: {kind:?} {name:?} under {parent:?}, base {base:?}, now {now_ms:?}"
        );
        let label = match &got {
            Outcome::Unrecorded(c) | Outcome::Refused(c) => c.clone(),
            Outcome::Committed(_) => "committed".into(),
        };
        *seen.entry(label).or_default() += 1;
        if let Decision::Plan(op) = decision {
            case.world.insert(op_id(&encode(&op)), *op);
        }
    }
}

#[test]
fn create_against_oracle() {
    let mut seen = std::collections::BTreeMap::new();
    for seed_value in 0..64 {
        scenario(seed_value, &mut seen);
    }
    // Every outcome the oracle models is reached.
    let all = [
        "committed",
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
    eprintln!("{seen:?}");
    for code in all {
        assert!(seen.contains_key(code), "{code} never reached: {seen:?}");
    }
}
