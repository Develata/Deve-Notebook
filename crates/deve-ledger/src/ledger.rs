//! The in-memory ledger: stages 1–12 of `docs/work/1b-b5.md` §A.7, the
//! five outcomes and per-delivery responses, the re-evaluation fixpoint,
//! holds, limit raising and version upgrades.
//!
//! # Stages
//!
//! | Stage | Check | Here |
//! |---|---|---|
//! | 1 | framing | [`parse_frame`] in [`Ledger::deliver`] |
//! | 2 | rules prefix | [`rules_version`] against the supported set: 1 only, plus simulated versions under `testkit` |
//! | 3 | the body | [`decode_body`]; under `testkit`, the rules-1 grammar for a simulated version |
//! | 4 | repository binding | [`check_binding`] |
//! | 5 | `OpId` known | the store, kept signature first |
//! | 6 | strict signature | [`verify_op`] |
//! | 7 | dependencies | [`stage7`] |
//! | 8 | version monotonic | [`judge`] |
//! | 9 | structure and references | [`views::check_structure`] |
//! | 10 | authorization | [`authz::authorize`] |
//! | 11, 12 | kernel semantics, replica limits | [`Replicas::apply`] |
//!
//! Stages 11 and 12 are one call of the kernel's `apply`, which reports its
//! validity errors before `CapacityExceeded` and changes nothing on error.
//!
//! # The fixpoint (§A.7, "Re-evaluation")
//!
//! Whenever an op is stored or its state changes, every pending (parked or
//! held) op naming it as a dependency is re-run from stage 7, repeatedly,
//! until no state changes ([`Ledger::settle`]). It is one dynamic work
//! list: each step re-runs the smallest `OpId` in the list as it is then,
//! and ops woken by that step join the same list, so a smaller woken op
//! runs before a larger one already waiting, and an op may run more than
//! once. The run is deterministic, and which of the ops in the list runs
//! first never depends on when each arrived.
//!
//! A persistent store keeps the settled states and restores them at a
//! reopen; it never recomputes them. A later trigger, under the same
//! limits, then runs the same list in the same order as this ledger does
//! (`docs/work/2-s1.md` §6). That does not make the settled states a
//! function of the stored set beyond the limits: an op judged when it is
//! delivered can take room before one delivered later (below).
//!
//! **Quiescence (postcondition of every public method).** No pending op
//! would change state if re-run from stage 7 now, except that an op held by
//! `CapacityExceeded` is re-run only by [`Ledger::raise_limits`]: its
//! dependencies are admitted, which is terminal, so nothing else could wake
//! it.
//!
//! **Termination.** Admitted and rejected are terminal. Between raises a
//! document's hold is never cleared, so a `CapacityExceeded` op stays held,
//! a `DependsOnHeld` op can only become rejected, and a parked op can only
//! become held, rejected or admitted: every op changes state finitely often.
//! A raise puts every held op in the initial work list; an op woken again
//! during it can run again, and from then on the same argument holds.
//!
//! **Order independence.** Within the replica limits, nothing is ever held;
//! stage 7 ranks a recorded rejection first, and every later stage reads
//! only the op and its own past, which is fixed once its dependencies are
//! admitted. So the settled state is a function of the stored set alone.
//! Beyond the limits, which op holds depends on arrival order (G10): an op
//! judged when it is delivered can take room before one delivered later.
//! Within one fixpoint, each step takes the smallest `OpId` in the list as
//! it is then; that is not a promise about which op wins the room over the
//! whole run, since an op woken later can be smaller than one already run.

use crate::authz;
use crate::check::check_binding;
use crate::crypto::{SIGNATURE_LEN, key_is_valid, verify_op};
#[cfg(feature = "testkit")]
use crate::decode::decode_body_with_rules1_grammar;
use crate::decode::{Decoded, decode_body};
use crate::error::Error;
use crate::frame::{Frame, parse_frame, rules_version};
use crate::hash::repo_id;
use crate::layout::RULES_V1;
use crate::reject::{Hold, Rejection, Response, State};
use crate::state::{Level, Store};
use crate::views::{self, Context};
use deve_crdt::ReplayError;
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeReplica};
// Only the `testkit` whole-replica snapshot reads these kernel outputs.
#[cfg(feature = "testkit")]
use deve_crdt::text::VisibleChar;
#[cfg(feature = "testkit")]
use deve_crdt::tree::TreeEntry;
#[cfg(feature = "testkit")]
use deve_crdt::{ControlState, UndoneOp};
use deve_model::{
    ActorId, BranchId, DocId, NodeId, NodeKind, NodeRef, Op, OpId, Payload, RepoId, SignerKey,
    Target, TextEvent, TextOp, TreeEvent, TreeOp,
};
use std::collections::{BTreeMap, BTreeSet};

/// A repository descriptor `(root_key, nonce)` (§B.2). Its `RepoId` is
/// `SHA-256(TAG_REPO ‖ root_key ‖ nonce)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Descriptor {
    /// The repository's root key: it signs grants and revocations.
    pub root_key: SignerKey,
    /// The nonce drawn when the repository was created.
    pub nonce: [u8; 16],
}

/// Why a [`Ledger`] cannot be built or upgraded.
#[derive(Clone, Copy, PartialEq, Eq, Debug, thiserror::Error)]
pub enum LedgerError {
    /// The descriptor does not hash to the pinned `RepoId` (§B.2): it is
    /// refused, whatever channel it came from.
    #[error("the repository descriptor does not hash to the pinned RepoId")]
    DescriptorMismatch,
    /// The descriptor hashes to the pin, but its root key fails §A.5 check
    /// 1 (not a canonical encoding of a point outside the small-order
    /// subgroup). No signature by it could verify, so the repository could
    /// never admit its first grant.
    #[error("the repository's root key is not a valid Ed25519 key (§A.5 check 1)")]
    InvalidRootKey,
    /// A rules version this build has no decoder and validator for. Stage 2
    /// dispatches a supported version to *that version's* decoder (§A.7),
    /// so a version cannot be supported without one. B5 has rules 1's only;
    /// version 0 has none in any build.
    #[error("no decoder for rules version {0}")]
    NoDecoder(u16),
}

/// The kernel replicas: one text replica per document with an admitted op,
/// the tree, and the documents that hold.
///
/// **Invariants.** `docs[d]` holds exactly the admitted ops of `Doc(d)`,
/// and has at least one; `tree` holds exactly the admitted tree ops;
/// `held` holds exactly the documents one of whose ops got
/// `CapacityExceeded` at stage 12 since the last raise.
#[derive(Clone, Debug, Default)]
struct Replicas {
    docs: BTreeMap<DocId, EgWalkerText>,
    held: BTreeSet<DocId>,
    tree: MoveTree,
    /// The test limit given to every text replica (`testkit`).
    #[cfg(feature = "testkit")]
    limit: Option<usize>,
}

impl Replicas {
    /// A fresh text replica, with the test limit if one is set.
    fn new_text(&self) -> EgWalkerText {
        #[cfg(feature = "testkit")]
        if let Some(n) = self.limit {
            let mut replica = EgWalkerText::new();
            replica.set_capacity_limit(n);
            return replica;
        }
        EgWalkerText::new()
    }

    /// Stages 11 and 12 for the op of `cx`, whose `OpId` is `id`, after it
    /// passed stages 7–10. On `Ok` the op is applied to its replica; on
    /// `Err` the replica is unchanged and the error is the op's state.
    fn apply(&mut self, cx: &mut Context<'_>, id: OpId) -> Result<(), State> {
        match cx.op.target {
            Target::Repository => Ok(()),
            Target::Tree => self.apply_tree(cx, id),
            Target::Doc(d) => self.apply_text(d, cx.op, id),
        }
    }

    /// A text op. In a held document stage 11 cannot run, so the op is
    /// held (§A.7, "Holds within a DAG"); otherwise the kernel judges
    /// `OutOfRange` or `EmptyUndo`, then its own limit.
    fn apply_text(&mut self, d: DocId, op: &Op, id: OpId) -> Result<(), State> {
        if self.held.contains(&d) {
            return Err(State::Held(Hold::CapacityExceeded));
        }
        let text = match &op.payload {
            Payload::Insert { pos, text } => TextOp::Insert {
                pos: *pos,
                text: text.clone(),
            },
            Payload::Delete { pos, len } => TextOp::Delete {
                pos: *pos,
                len: *len,
            },
            Payload::Undo { target } => TextOp::Undo { target: *target },
            Payload::Revert { targets } => TextOp::Revert {
                targets: targets.clone(),
            },
            _ => unreachable!("stage 3: only text kinds target a document"),
        };
        let event = TextEvent {
            id,
            author: op.author,
            intent: op.intent,
            text_parents: op.parents.clone(),
            auth_deps: op.auth_deps.clone(),
            op: text,
        };
        let fresh = !self.docs.contains_key(&d);
        if fresh {
            let replica = self.new_text();
            self.docs.insert(d, replica);
        }
        let result = self.docs.get_mut(&d).expect("inserted above").apply(&event);
        if result.is_err() && fresh {
            // Keep the invariant that a replica exists only for a document
            // with an admitted op.
            self.docs.remove(&d);
        }
        match result {
            Ok(()) => Ok(()),
            Err(ReplayError::CapacityExceeded(_)) => {
                self.held.insert(d);
                Err(State::Held(Hold::CapacityExceeded))
            }
            Err(e) => Err(State::Rejected(kernel_rejection(e))),
        }
    }

    /// A tree op. The tree never holds. For a move, `NotADirectory` is
    /// judged here, after the kernel's `UnknownNode` for the child and then
    /// the new parent: the ledger answers it only when both ends are
    /// created in the move's replay past, and otherwise lets the kernel
    /// report `UnknownNode` in its own order.
    fn apply_tree(&mut self, cx: &mut Context<'_>, id: OpId) -> Result<(), State> {
        let op = cx.op;
        let tree_op = match &op.payload {
            Payload::Move(m) => {
                let child_known = match m.child {
                    NodeRef::New(_) => true,
                    NodeRef::Existing(n) => cx.created_in_replay(n).is_some(),
                };
                let parent_is_doc = !m.new_parent.is_reserved()
                    && cx.created_in_replay(m.new_parent) == Some(NodeKind::Doc);
                if child_known && parent_is_doc {
                    return Err(State::Rejected(Rejection::NotADirectory));
                }
                TreeOp::Move(m.clone())
            }
            Payload::Undo { target } => TreeOp::Undo { target: *target },
            Payload::Revert { targets } => TreeOp::Revert {
                targets: targets.clone(),
            },
            _ => unreachable!("stage 3: only tree kinds target the tree"),
        };
        let event = TreeEvent {
            id,
            author: op.author,
            intent: op.intent,
            parents: op.parents.clone(),
            op: tree_op,
        };
        self.tree
            .apply(&event)
            .map_err(|e| State::Rejected(kernel_rejection(e)))
    }
}

/// The stage-11 rejection for a kernel validity error.
///
/// The ledger's earlier stages exclude every other error: stage 5 and the
/// replica invariants rule out `DuplicateEvent`, stage 7 `MissingParent`,
/// stage 3 `EmptyOperation`, `ReservedNode` and (by the 1 MiB body bound)
/// `InsertTooLong`, and `apply` never reports `Cycle`. Stage 9 already
/// checked a `Revert`'s targets, so the kernel's `InvalidRevert` would mean
/// the two disagree.
fn kernel_rejection(e: ReplayError) -> Rejection {
    match e {
        ReplayError::OutOfRange { .. } => Rejection::OutOfRange,
        ReplayError::EmptyUndo(_) => Rejection::EmptyUndo,
        ReplayError::UnknownNode { .. } => Rejection::UnknownNode,
        ReplayError::InvalidRevert(_) => {
            debug_assert!(false, "stage 9 and the kernel disagree on a Revert");
            Rejection::InvalidRevert
        }
        other => unreachable!("excluded by stages 3, 5 and 7: {other}"),
    }
}

/// Stage 7: the dependencies (`parents ∪ auth_deps`), ranked as the spec
/// orders them: any with a recorded rejection gives `DependsOnRejected`;
/// else any held gives `DependsOnHeld`; else any not admitted (not stored,
/// or parked) gives `MissingDependency`. `None` when all are admitted.
///
/// A dependency rejected at stages 2–4 is never stored, so it counts as
/// missing (G10).
fn stage7(store: &Store, op: &Op) -> Option<State> {
    let (mut held, mut missing) = (false, false);
    for d in op.parents.iter().chain(op.auth_deps.iter()) {
        match store.get(d).map(|r| r.state) {
            Some(State::Rejected(_)) => {
                return Some(State::Rejected(Rejection::DependsOnRejected));
            }
            Some(State::Held(_)) => held = true,
            Some(State::Admitted) => {}
            Some(State::Parked) | None => missing = true,
        }
    }
    if held {
        Some(State::Held(Hold::DependsOnHeld))
    } else if missing {
        Some(State::Parked)
    } else {
        None
    }
}

/// Stages 7–12 for the stored op at position `i`: its new state and, for an
/// admitted control op, its level.
///
/// **Side effects:** only an `Admitted` result changes a kernel replica
/// (the op is applied), and only a stage-12 `CapacityExceeded` marks a
/// document held. Every other result leaves the replicas as they were.
///
/// Cost: O(deps) for stages 7–8. Stages 9–10 walk the op's ledger past at
/// most once, only when a check asks about it (never for a `Grant`, which
/// costs O(parents)), and its replay past at most once (a `Revert`, or a
/// move naming a created node): O(|past|) each (`views::Context`). Then one
/// kernel `apply`.
fn judge(
    store: &Store,
    replicas: &mut Replicas,
    root_key: &SignerKey,
    i: usize,
) -> (State, Option<Level>) {
    let record = &store.records[i];
    let op = &record.op;
    if let Some(state) = stage7(store, op) {
        return (state, None);
    }
    // Stage 8: each direct dependency's rules version is at most the op's.
    // By induction this holds over the whole past.
    let regression = record
        .dependencies()
        .any(|d| store.records[store.admitted(d)].op.rules > op.rules);
    if regression {
        return (State::Rejected(Rejection::RulesVersionRegression), None);
    }
    let mut cx = Context::new(store, op);
    let targets = match views::check_structure(&mut cx) {
        Ok(targets) => targets,
        Err(r) => return (State::Rejected(r), None),
    };
    let level = match authz::authorize(&mut cx, root_key, &targets) {
        Ok(level) => level,
        Err(u) => return (State::Rejected(u.into()), None),
    };
    match replicas.apply(&mut cx, record.id) {
        Ok(()) => (State::Admitted, level),
        Err(state) => (state, None),
    }
}

/// An in-memory Op v1 ledger for one repository: it judges every delivered
/// copy through stages 1–12 and keeps the stored ops, their states, kept
/// signatures and the kernel replicas. No persistence (B6) and no sync.
///
/// **Construction** pins the repository: the `RepoId` comes from a trusted
/// channel, and the descriptor must hash to it (§B.2).
#[derive(Clone, Debug)]
pub struct Ledger {
    repo: RepoId,
    root_key: SignerKey,
    /// Supported rules versions, ascending. **Invariant:** each has a
    /// decoder: 1 (`decode_body`), or, under `testkit` only, a version in
    /// `simulated`.
    supported: Vec<u16>,
    /// The simulated later versions, decoded with the rules-1 grammar
    /// (`Ledger::upgrade_simulated`). Test support only.
    #[cfg(feature = "testkit")]
    simulated: BTreeSet<u16>,
    store: Store,
    replicas: Replicas,
}

impl Ledger {
    /// A ledger for the repository pinned as `pinned`, with the descriptor
    /// `descriptor`, supporting the rules versions `supported`.
    ///
    /// Stage 2 dispatches a supported version to that version's own decoder
    /// and validator (§A.7), and B5 has rules 1's only, so `supported` may
    /// hold only 1 (repeats are fine; an empty set supports nothing). Every
    /// other version is then copy-refused `UnsupportedRules` at stage 2, and
    /// version 0 is `Malformed{rules}`.
    ///
    /// # Errors
    ///
    /// In this order:
    ///
    /// - [`LedgerError::DescriptorMismatch`] if `descriptor` does not hash
    ///   to `pinned`;
    /// - [`LedgerError::InvalidRootKey`] if its root key fails §A.5 check 1;
    /// - [`LedgerError::NoDecoder`] for the first version of `supported`
    ///   other than 1.
    pub fn new(
        pinned: RepoId,
        descriptor: &Descriptor,
        supported: &[u16],
    ) -> Result<Self, LedgerError> {
        if repo_id(&descriptor.root_key, &descriptor.nonce) != pinned {
            return Err(LedgerError::DescriptorMismatch);
        }
        if !key_is_valid(&descriptor.root_key) {
            return Err(LedgerError::InvalidRootKey);
        }
        let mut ledger = Self {
            repo: pinned,
            root_key: descriptor.root_key,
            supported: Vec::new(),
            #[cfg(feature = "testkit")]
            simulated: BTreeSet::new(),
            store: Store::default(),
            replicas: Replicas::default(),
        };
        ledger.upgrade(supported)?;
        Ok(ledger)
    }

    /// Judges one delivered frame through stages 1–12 (§A.7) and answers it.
    ///
    /// - Stages 1–4 fail: `copy-refused` for bad framing or an unsupported
    ///   version, `rejected` (not recorded) otherwise. Nothing changes.
    /// - Stage 5, the `OpId` is stored: with the kept signature's exact
    ///   bytes, `duplicate:<state>`; with other bytes the signature is
    ///   verified first, giving `duplicate:<state>` (not kept) or
    ///   `copy-refused:BadSignature`. Nothing changes.
    /// - Stage 6 fails: `copy-refused:BadSignature`. Nothing changes.
    /// - Otherwise the op is stored with this signature, judged from
    ///   stage 7, and the fixpoint settles: `new:<state>`.
    pub fn deliver(&mut self, frame: &[u8]) -> Response {
        let Frame { body, signature } = match parse_frame(frame) {
            Ok(f) => f,
            Err(e) => return Response::CopyRefused(e),
        };
        let decoded = match self.static_stages(body) {
            Ok(d) => d,
            Err(e) if e.is_copy_refused() => return Response::CopyRefused(e),
            Err(e) => return Response::Rejected(e),
        };
        if let Some(r) = self.store.get(&decoded.id) {
            if r.signature == *signature {
                return Response::Duplicate(r.state);
            }
            return match verify_op(body, &decoded.op.signer, signature) {
                Ok(()) => Response::Duplicate(r.state),
                Err(e) => Response::CopyRefused(e),
            };
        }
        if let Err(e) = verify_op(body, &decoded.op.signer, signature) {
            return Response::CopyRefused(e);
        }
        let Decoded { op, id } = decoded;
        // Stored: from here the op has a state and a kept signature. Being
        // stored is a change, so its pending dependents re-run whatever its
        // first state is.
        let i = self.store.insert(id, op, body.to_vec(), *signature);
        let (state, level) = judge(&self.store, &mut self.replicas, &self.root_key, i);
        self.store.set_state(i, state, level);
        let woken = self.store.wake(i);
        self.settle(woken);
        // The fixpoint cannot change the op's own state: it re-runs only
        // ops that depend on it, and dependencies are acyclic (an `OpId`
        // hashes its dependencies' `OpId`s).
        Response::New(self.store.records[i].state)
    }

    /// Stages 2–4 of a framed body.
    fn static_stages(&self, body: &[u8]) -> Result<Decoded, Error> {
        let version = rules_version(body, &self.supported)?;
        let decoded = self.decode(version, body)?;
        check_binding(&decoded.op, &self.repo, &self.root_key)?;
        Ok(decoded)
    }

    /// Stage 3: the decoder of a version stage 2 accepted.
    fn decode(&self, version: u16, body: &[u8]) -> Result<Decoded, Error> {
        if version == RULES_V1 {
            return decode_body(body);
        }
        #[cfg(feature = "testkit")]
        if self.simulated.contains(&version) {
            return decode_body_with_rules1_grammar(body);
        }
        // Not reached: every supported version has a decoder (the
        // `supported` invariant). Refusing the copy is the safe answer.
        Err(Error::UnsupportedRules(version))
    }

    /// The fixpoint rule: re-runs each pending op of `work` from stage 7,
    /// and whenever an op's state changes, its pending dependents too, until
    /// nothing changes. The work list is ordered by `OpId`: the smallest
    /// pending `OpId` in it re-runs first (module docs, "The fixpoint").
    ///
    /// **Precondition:** every state change not yet propagated is that of
    /// an op whose pending dependents are all in `work`. **Postcondition:**
    /// quiescence (module docs). Each re-run costs one [`judge`] and
    /// O(log |work|) for the ordered set; an op is re-run only when a
    /// dependency changed (or on a raise).
    fn settle(&mut self, work: impl IntoIterator<Item = usize>) {
        // Keyed by `OpId` first, so the order is a function of the stored
        // set, not of positions (which are arrival order, S1). The position
        // rides along to avoid an index lookup; `OpId` is `Copy`.
        let records = &self.store.records;
        let mut work: BTreeSet<(OpId, usize)> =
            work.into_iter().map(|i| (records[i].id, i)).collect();
        while let Some((_, i)) = work.pop_first() {
            let old = self.store.records[i].state;
            if !old.is_pending() {
                continue;
            }
            let (new, level) = judge(&self.store, &mut self.replicas, &self.root_key, i);
            if new != old {
                self.store.set_state(i, new, level);
                let woken = self.store.wake(i);
                let records = &self.store.records;
                work.extend(woken.into_iter().map(|j| (records[j].id, j)));
            }
        }
    }

    /// Raises the replica limits (§A.7, "Raising the limits"): every
    /// document's hold is cleared, every held op re-runs from stage 7, and
    /// the fixpoint settles. This is the entry point of an upgrade or a
    /// configuration change; with the kernel's fixed limit it re-holds what
    /// still does not fit.
    pub fn raise_limits(&mut self) {
        self.replicas.held.clear();
        let held: Vec<usize> = self.store.held().collect();
        self.settle(held);
    }

    /// **Test support (`testkit`).** Sets the text kernel's replica limit
    /// of every current and future document to `first_illegal`, through
    /// `EgWalkerText::set_capacity_limit`: after an op, the totals of
    /// events, inserted characters and parent links of its document must
    /// each stay strictly below it. Without this call the kernel's own
    /// limit, `u32::MAX`, applies; the ledger has no limit of its own.
    ///
    /// It re-judges nothing: call [`Ledger::raise_limits`] after raising.
    #[cfg(feature = "testkit")]
    pub fn set_capacity_limit(&mut self, first_illegal: usize) {
        self.replicas.limit = Some(first_illegal);
        for replica in self.replicas.docs.values_mut() {
            replica.set_capacity_limit(first_illegal);
        }
    }

    /// Adds the rules versions `versions` to the supported set (§A.7,
    /// "Upgrading the supported versions"). Support is never removed, so
    /// stored records need no re-validation; ops of a newly supported
    /// version are judged when they are delivered again.
    ///
    /// A version is supported only with its own decoder and validator, and
    /// B5 has rules 1's only, so `versions` may hold only 1.
    ///
    /// # Errors
    ///
    /// [`LedgerError::NoDecoder`] for the first version other than 1. The
    /// supported set is then unchanged.
    pub fn upgrade(&mut self, versions: &[u16]) -> Result<(), LedgerError> {
        if let Some(&v) = versions.iter().find(|&&v| v != RULES_V1) {
            return Err(LedgerError::NoDecoder(v));
        }
        if !versions.is_empty() {
            self.support(RULES_V1);
        }
        Ok(())
    }

    /// **Test seam (`testkit`).** Supports each version of `versions` as a
    /// **simulated** later rules version, the "simulated rules 2" of §F:
    /// stage 2 accepts it, stage 3 decodes it with
    /// [`decode_body_with_rules1_grammar`] (the rules-1 grammar under
    /// another version prefix), and stages 4–12 judge it by rules 1's rules.
    /// It stands in for that version's own decoder and validator, which B5
    /// does not have; no default build has this method.
    ///
    /// Version 1 keeps its real decoder: listing it adds it as
    /// [`Ledger::upgrade`] does.
    ///
    /// # Errors
    ///
    /// [`LedgerError::NoDecoder`] for version 0, which has no grammar. The
    /// supported set is then unchanged.
    #[cfg(feature = "testkit")]
    pub fn upgrade_simulated(&mut self, versions: &[u16]) -> Result<(), LedgerError> {
        if versions.contains(&0) {
            return Err(LedgerError::NoDecoder(0));
        }
        for &v in versions {
            if v != RULES_V1 {
                self.simulated.insert(v);
            }
            self.support(v);
        }
        Ok(())
    }

    /// Adds `v` to the supported set, kept ascending and without repeats.
    /// **Precondition:** `v` has a decoder.
    fn support(&mut self, v: u16) {
        if let Err(at) = self.supported.binary_search(&v) {
            self.supported.insert(at, v);
        }
    }

    /// The pinned `RepoId`.
    pub fn repo(&self) -> RepoId {
        self.repo
    }

    /// The root key of the pinned descriptor.
    pub fn root_key(&self) -> SignerKey {
        self.root_key
    }

    /// The supported rules versions, ascending.
    pub fn supported_versions(&self) -> &[u16] {
        &self.supported
    }

    /// The recorded state of a stored op; `None` if it was never stored
    /// (never delivered, copy-refused, or rejected at stages 2–4).
    pub fn state(&self, id: &OpId) -> Option<State> {
        self.store.get(id).map(|r| r.state)
    }

    /// The kept signature of a stored op: the first copy that verified
    /// (§A.4).
    pub fn kept_signature(&self, id: &OpId) -> Option<&[u8; SIGNATURE_LEN]> {
        self.store.get(id).map(|r| &r.signature)
    }

    /// The body of a stored op, which with [`Ledger::kept_signature`] is
    /// its original.
    pub fn kept_body(&self, id: &OpId) -> Option<&[u8]> {
        self.store.get(id).map(|r| r.body.as_slice())
    }

    /// The decoded op of a stored `OpId`.
    pub fn op(&self, id: &OpId) -> Option<&Op> {
        self.store.get(id).map(|r| &r.op)
    }

    /// Every stored op and its state, in arrival order.
    pub fn ops(&self) -> impl Iterator<Item = (OpId, State)> + '_ {
        self.store.records.iter().map(|r| (r.id, r.state))
    }

    /// The retained capability level and author of an admitted control op
    /// (undo spec V3, retention); `None` for any other op.
    pub fn control_level(&self, id: &OpId) -> Option<(Level, ActorId)> {
        self.store.lookup(id).and_then(|i| self.store.level(i))
    }

    /// The kind of `node`, if an admitted move created it. Reserved nodes
    /// have no creating move.
    pub fn node_kind(&self, node: &NodeId) -> Option<NodeKind> {
        let r = self.store.get(&OpId(node.0))?;
        match (&r.state, &r.op.payload) {
            (State::Admitted, Payload::Move(m)) => match m.child {
                NodeRef::New(kind) => Some(kind),
                NodeRef::Existing(_) => None,
            },
            _ => None,
        }
    }

    /// The admitted revocations naming `grant`, in arrival order. Stage 10
    /// counts only those in an op's own ledger past.
    pub fn revocations_of(&self, grant: &OpId) -> Vec<OpId> {
        // The index is in admission order (S6); positions are arrival order.
        let mut positions = self.store.revocations_of(grant).to_vec();
        positions.sort_unstable();
        positions
            .into_iter()
            .map(|i| self.store.records[i].id)
            .collect()
    }

    /// `vis(op, branch)` (§B.3) for a stored text or tree op; `None` for a
    /// governance op, which has no branch view, or an unknown `OpId`.
    pub fn is_visible(&self, id: &OpId, branch: BranchId) -> Option<bool> {
        let op = self.op(id)?;
        views::has_view(op).then(|| views::visible(op, branch))
    }

    /// Whether the document holds (§A.7): one of its own ops got
    /// `CapacityExceeded` at stage 12 since the last raise.
    pub fn is_held(&self, doc: &DocId) -> bool {
        self.replicas.held.contains(doc)
    }

    /// **Test diagnostic (`testkit`).** How many times the ledger has walked
    /// a past (`ledger_past`, `replay_past`, or an anchor's antichain
    /// check) since it was built. A `Grant` walks none.
    #[cfg(feature = "testkit")]
    pub fn past_walks(&self) -> u64 {
        self.store.walks()
    }

    /// **Test diagnostic (`testkit`).** How many ops the reverse dependency
    /// index keeps an entry for: those that something waits on and that
    /// can still change (not stored, parked or held).
    #[cfg(feature = "testkit")]
    pub fn waiting_entries(&self) -> usize {
        self.store.waiting_entries()
    }

    /// **Test diagnostic (`testkit`), not a branch view.** The text kernel
    /// replica of a document with an admitted op. It holds the document's
    /// admitted ops **on every branch**, `MAIN` and proposal branches
    /// together, so it is not `view(V, b)` of §B.3 for any branch. B5 has
    /// no branch-view read API.
    #[cfg(feature = "testkit")]
    pub fn text_replica(&self, doc: &DocId) -> Option<&EgWalkerText> {
        self.replicas.docs.get(doc)
    }

    /// **Test diagnostic (`testkit`), not a branch view.** The text of
    /// [`Ledger::text_replica`]: the document materialized over its admitted
    /// ops **on every branch**. A proposal op is included even though it is
    /// not visible on `MAIN` (§B.3).
    #[cfg(feature = "testkit")]
    pub fn text(&self, doc: &DocId) -> Option<String> {
        self.text_replica(doc)
            .map(|r| deve_crdt::text::to_string(&r.visible()))
    }

    /// **Test diagnostic (`testkit`), not a branch view.** The tree kernel
    /// replica. It holds the admitted tree ops **on every branch**.
    #[cfg(feature = "testkit")]
    pub fn tree(&self) -> &MoveTree {
        &self.replicas.tree
    }

    /// Everything a delivery can change, as comparable values: for tests of
    /// "a refused copy changes nothing" and of equal states across arrival
    /// orders. O(n + visible characters).
    ///
    /// The kernel outputs it holds cover **every branch**: each document's
    /// and the tree's replica over all their admitted ops, `MAIN` and
    /// proposals together. They are not branch views (§B.3), so the method
    /// exists only under `testkit` (L4 delta review).
    #[cfg(feature = "testkit")]
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            ops: self
                .store
                .records
                .iter()
                .map(|r| {
                    let op = OpSnapshot {
                        state: r.state,
                        signature: r.signature,
                        level: r.level,
                    };
                    (r.id, op)
                })
                .collect(),
            held: self.replicas.held.clone(),
            docs: self
                .replicas
                .docs
                .iter()
                .map(|(d, r)| {
                    let doc = DocSnapshot {
                        visible: r.visible(),
                        undone: r.undone(),
                        control: r.control(),
                    };
                    (*d, doc)
                })
                .collect(),
            tree: TreeSnapshot {
                nodes: self.replicas.tree.nodes(),
                undone: self.replicas.tree.undone(),
                control: self.replicas.tree.control(),
            },
            supported: self.supported.clone(),
        }
    }
}

/// The comparable state of a [`Ledger`] ([`Ledger::snapshot`]). Its kernel
/// outputs cover every branch; they are not branch views (§B.3).
#[cfg(feature = "testkit")]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Snapshot {
    /// Every stored op.
    pub ops: BTreeMap<OpId, OpSnapshot>,
    /// The documents that hold.
    pub held: BTreeSet<DocId>,
    /// The kernel output of every document with an admitted op, over its
    /// admitted ops on every branch.
    pub docs: BTreeMap<DocId, DocSnapshot>,
    /// The tree kernel's output, over the admitted tree ops on every branch.
    pub tree: TreeSnapshot,
    /// The supported rules versions.
    pub supported: Vec<u16>,
}

/// One stored op in a [`Snapshot`].
#[cfg(feature = "testkit")]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OpSnapshot {
    /// Its recorded state.
    pub state: State,
    /// Its kept signature.
    pub signature: [u8; SIGNATURE_LEN],
    /// Its retained level, for an admitted control op.
    pub level: Option<Level>,
}

/// One document's kernel output in a [`Snapshot`].
#[cfg(feature = "testkit")]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DocSnapshot {
    /// The visible characters.
    pub visible: Vec<VisibleChar>,
    /// The undone inserts and deletes.
    pub undone: Vec<UndoneOp>,
    /// The control ops and where they take effect.
    pub control: Vec<ControlState>,
}

/// The tree kernel's output in a [`Snapshot`].
#[cfg(feature = "testkit")]
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TreeSnapshot {
    /// Every placed node.
    pub nodes: BTreeMap<NodeId, TreeEntry>,
    /// The undone moves.
    pub undone: Vec<UndoneOp>,
    /// The tree control ops and where they take effect.
    pub control: Vec<ControlState>,
}
