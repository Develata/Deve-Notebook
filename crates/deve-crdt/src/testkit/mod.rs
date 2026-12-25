//! Test and benchmark support (work item W4, `docs/work/1a.md`), behind the
//! `testkit` feature: deterministic random histories, causal delivery
//! orders and history statistics.
//!
//! Not part of the replication API. It is a library module rather than a
//! test helper so that integration tests, the Loro comparison
//! (`tools/loro-diff`) and the Phase 1b benchmark entry can share one
//! generator. Everything here is deterministic: the same seed gives the
//! same history on every platform.
//!
//! # Platform independence
//!
//! Every random choice is drawn with [`Rng::below`] on a `u64` bound, and
//! the result is converted to `usize` only after the reduction, when it is
//! already smaller than a length. So the draws, and therefore the
//! histories, do not depend on the width of `usize`. Config limits are
//! stated in fixed widths (`u32`), not in `usize`, for the same reason.
//!
//! # Generation model
//!
//! Both generators simulate `replicas` replicas. Each replica knows a
//! causally closed set of the events created so far, with its heads (the
//! known events that are no known event's parent). A step either
//!
//! - **edits**: the replica makes one event whose parents are its heads and
//!   whose operation is valid in its own current version; or
//! - **merges**: the replica learns every event another replica knows.
//!
//! Op IDs come from a pool `1..=steps` shuffled by the generator's [`Rng`],
//! so ID order is unrelated to creation order. Replica `r` authors its
//! events as `ActorId::from_u64(r + 1)`, except in [`text_undo_history`] and
//! [`tree_undo_history`], where authors come from intent keys.

mod invalid;
mod undo_model;

pub use crate::replay::{PastWalkSteps, ReplayCounters};
pub use invalid::{Defect, invalid_text_event, invalid_tree_event};
pub use undo_model::UndoTextModel;

use crate::Event;
use crate::text::TextReplica;
use deve_model::{
    ActorId, Frontier, IntentId, IntentKey, NodeId, NodeRef, OpId, TextEvent, TextOp, TreeEvent,
    TreeMove, TreeOp,
};
use std::collections::{BTreeMap, BTreeSet};

/// Runs `f` with every kernel on this thread listing the covers of at most
/// `limit` ops and keeping a longer one by its size (D114), so that small
/// histories reach the paths of long covers.
pub fn with_listed_covers<T>(limit: usize, f: impl FnOnce() -> T) -> T {
    crate::listed::with_listed(limit, f)
}

/// A small deterministic random number generator (xorshift64*), so that
/// histories do not depend on an external RNG crate or on the platform.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    /// A generator seeded with `seed` (a zero seed is replaced, since
    /// xorshift has a fixed point at zero).
    pub fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        // xorshift64* (Vigna 2016): the state never becomes zero.
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A value in `0..n`, by modulo reduction of [`Rng::next_u64`]: close
    /// to uniform, with a bias of at most `n / 2^64` per value, which is
    /// irrelevant for test generation. Panics if `n == 0`.
    pub fn below(&mut self, n: u64) -> u64 {
        assert!(n > 0, "Rng::below(0)");
        self.next_u64() % n
    }
}

/// Shape of a random text history.
#[derive(Clone, Debug)]
pub struct TextHistoryConfig {
    /// Number of replicas (actors), at least 1.
    pub replicas: usize,
    /// Number of generation steps (edits and merges).
    pub steps: usize,
    /// Longest insert, in characters (at least 1).
    pub max_insert: usize,
    /// Longest delete, in characters (at least 1).
    pub max_delete: usize,
    /// Percent of steps that merge another replica's events.
    pub merge_percent: u8,
    /// Percent of edit steps that delete (when the text is non-empty).
    pub delete_percent: u8,
    /// Characters inserts draw from.
    pub alphabet: &'static [char],
}

impl Default for TextHistoryConfig {
    fn default() -> Self {
        Self {
            replicas: 3,
            steps: 30,
            max_insert: 3,
            max_delete: 3,
            merge_percent: 30,
            delete_percent: 30,
            alphabet: &['a', 'b', 'c', 'é', '中', '😀', '\u{301}', ' '],
        }
    }
}

/// A random, valid text history: every edit is made by one replica against
/// its own current version, so its `text_parents` are that replica's heads
/// and its positions are in range there. Op IDs are unrelated to creation
/// order. Returns the events in creation order, which is a causal order.
///
/// Every choice below is drawn with [`Rng::below`] (near-uniform). Each
/// step picks a replica. With one replica there are no merges. Otherwise a
/// step merges with probability `merge_percent`, from one of the other
/// replicas. An edit deletes with probability `delete_percent` when the
/// replica's text is non-empty; a delete starts at a visible position and
/// has a length in `1..=min(max_delete, characters left)`. An insert goes
/// to a position in `0..=visible`, with a length in `1..=max_insert` and
/// characters from `alphabet`. So the history has at most `steps` events.
///
/// Each replica's visible length comes from an [`UndoTextModel`] at its
/// version: the generator needs it only to keep positions in range. Every
/// event gets `intent = IntentId::from_u64(id)`.
///
/// # Valid configurations
///
/// `replicas`, `max_insert` and `max_delete` are at least 1, `alphabet` is
/// non-empty, and `steps × max_insert ≤ u32::MAX`, so that every position
/// and length fits the `u32` of [`TextOp`]. The function panics up front
/// otherwise. Memory grows with `steps × max_insert`.
pub fn text_history(rng: &mut Rng, cfg: &TextHistoryConfig) -> Vec<TextEvent> {
    generate_text(rng, cfg, None)
}

/// Author `A` of the U11 intent keys.
pub const UNDO_AUTHOR_A: ActorId = ActorId::from_u64(1);
/// Author `B` of the U11 intent keys.
pub const UNDO_AUTHOR_B: ActorId = ActorId::from_u64(2);

/// The intent keys of `docs/work/1b-undo.md` U11: `(A, 0)`, `(A, 1)` and
/// `(B, 0)`. Two keys share an author and differ in the intent, two share
/// the intent and differ in the author, so a replica that ignores either
/// half of a key covers ops it must not.
pub const UNDO_KEYS: [IntentKey; 3] = [
    IntentKey {
        author: UNDO_AUTHOR_A,
        intent: IntentId::from_u64(0),
    },
    IntentKey {
        author: UNDO_AUTHOR_A,
        intent: IntentId::from_u64(1),
    },
    IntentKey {
        author: UNDO_AUTHOR_B,
        intent: IntentId::from_u64(0),
    },
];

/// Shape of a random text history with control ops (B3 U4,
/// `docs/work/1b-b3.md`).
#[derive(Clone, Debug)]
pub struct TextUndoConfig {
    /// Replicas, steps, merges and primary ops, as in [`text_history`].
    pub text: TextHistoryConfig,
    /// Percent of edit steps that make a control op, when the replica's
    /// version holds a primary op of one of `keys`.
    pub control_percent: u8,
    /// Percent of control ops that are a `Revert`, when the replica's
    /// version holds a control op.
    pub revert_percent: u8,
    /// Most targets of one `Revert` (at least 1).
    pub max_revert_targets: u32,
    /// The intent keys of primary ops (non-empty). Each primary op draws
    /// one, and its author is the key's author.
    pub keys: &'static [IntentKey],
    /// The author of every control op. `None` derives a control op's
    /// author and intent from its op ID: `keys[id % keys.len()]`, so
    /// control ops share keys with primary ops (an implementation that
    /// covers control ops then fails). `Some(actor)` gives every control op
    /// that author and `intent = IntentId::from_u64(id)`.
    pub undoer: Option<ActorId>,
}

impl Default for TextUndoConfig {
    fn default() -> Self {
        Self {
            text: TextHistoryConfig::default(),
            control_percent: 35,
            revert_percent: 50,
            max_revert_targets: 3,
            keys: &UNDO_KEYS,
            undoer: None,
        }
    }
}

/// A random, valid text history with `Undo` and `Revert` ops, in creation
/// order (a causal order).
///
/// Steps pick replicas, merge, insert and delete exactly as in
/// [`text_history`], with the visible length taken from the undo-aware
/// [`UndoTextModel`] at the replica's version. An edit step makes a control
/// op instead with probability `control_percent`, if the replica's version
/// holds a primary op of some key in `keys`:
///
/// - with probability `revert_percent`, if the version holds a control op,
///   a `Revert` of `k` distinct control ops of the version, `k` in
///   `1..=min(max_revert_targets, control ops)`, sorted by op ID;
/// - otherwise an `Undo` of a key drawn among the `keys` that have a
///   primary op in the version, so it covers at least one (V1).
///
/// A primary op draws its key from `keys`; its author is the key's author
/// (U11). Authors therefore do not follow replicas here. The author and
/// intent of a control op are derived from its op ID or set by `undoer`
/// (see [`TextUndoConfig`]). Every choice is drawn with [`Rng::below`].
///
/// # Valid configurations
///
/// Those of [`text_history`], with `keys` non-empty and
/// `max_revert_targets ≥ 1`; the function panics up front otherwise.
pub fn text_undo_history(rng: &mut Rng, cfg: &TextUndoConfig) -> Vec<TextEvent> {
    assert!(!cfg.keys.is_empty(), "text_undo_history: no intent keys");
    assert!(
        cfg.max_revert_targets >= 1,
        "text_undo_history: max_revert_targets is 0"
    );
    generate_text(rng, &cfg.text, Some(cfg))
}

/// The generator behind [`text_history`] (`undo = None`) and
/// [`text_undo_history`]. With `undo = None` it draws exactly what the 1a
/// generator drew, so 1a configurations and seeds give the 1a histories.
fn generate_text(
    rng: &mut Rng,
    cfg: &TextHistoryConfig,
    undo: Option<&TextUndoConfig>,
) -> Vec<TextEvent> {
    assert!(cfg.replicas >= 1, "text_history: no replicas");
    assert!(cfg.max_insert >= 1, "text_history: max_insert is 0");
    assert!(cfg.max_delete >= 1, "text_history: max_delete is 0");
    assert!(!cfg.alphabet.is_empty(), "text_history: empty alphabet");
    assert!(
        cfg.steps
            .checked_mul(cfg.max_insert)
            .is_some_and(|n| to_u64(n) <= u64::from(u32::MAX)),
        "text_history: steps × max_insert exceeds u32::MAX, the longest document positions can address"
    );

    let ids = shuffled_ids(rng, cfg.steps);
    let replicas = to_u64(cfg.replicas);
    let mut know: Vec<Knowledge> = (0..cfg.replicas).map(|_| Knowledge::default()).collect();
    // One model of every event created so far; each replica reads it at
    // its own (causally closed) version.
    let mut model = UndoTextModel::default();
    let mut events: Vec<TextEvent> = Vec::new();

    for _ in 0..cfg.steps {
        let r = to_index(rng.below(replicas));
        if replicas > 1 && rng.below(100) < u64::from(cfg.merge_percent) {
            let from = other_replica(rng, r, replicas);
            merge(&mut know, r, from);
            continue;
        }

        let version: BTreeSet<OpId> = (0..events.len())
            .filter(|&i| know[r].knows(i))
            .map(|i| events[i].id)
            .collect();
        let id = ids[events.len()];
        let control = undo.and_then(|u| control_op(rng, u, &events, &version));
        let is_control = control.is_some();
        let op = match control {
            Some(op) => op,
            None => primary_op(rng, cfg, to_u64(model.visible_at(&version).len())),
        };
        let (author, intent) = match undo {
            None => (ActorId::from_u64(to_u64(r) + 1), IntentId::from_u64(id)),
            Some(u) if is_control => match u.undoer {
                Some(actor) => (actor, IntentId::from_u64(id)),
                None => {
                    let key = u.keys[to_index(id % to_u64(u.keys.len()))];
                    (key.author, key.intent)
                }
            },
            Some(u) => {
                let key = u.keys[to_index(rng.below(to_u64(u.keys.len())))];
                (key.author, key.intent)
            }
        };
        let event = TextEvent {
            id: OpId::from_u64(id),
            author,
            intent,
            text_parents: know[r].frontier(&events, |e: &TextEvent| e.id),
            auth_deps: Frontier::root(),
            op,
        };
        model
            .apply(&event)
            .expect("an edit is valid in its own replica's version");
        know[r].record_own(events.len());
        events.push(event);
    }
    events
}

/// An insert or delete at a version with `visible` characters, drawn as
/// [`text_history`] describes.
fn primary_op(rng: &mut Rng, cfg: &TextHistoryConfig, visible: u64) -> TextOp {
    if visible > 0 && rng.below(100) < u64::from(cfg.delete_percent) {
        let pos = rng.below(visible);
        let len = 1 + rng.below(to_u64(cfg.max_delete).min(visible - pos));
        TextOp::Delete {
            pos: to_u32(pos),
            len: to_u32(len),
        }
    } else {
        let pos = rng.below(visible + 1);
        let n = 1 + rng.below(to_u64(cfg.max_insert));
        let letters = to_u64(cfg.alphabet.len());
        let text = (0..n)
            .map(|_| cfg.alphabet[to_index(rng.below(letters))])
            .collect();
        TextOp::Insert {
            pos: to_u32(pos),
            text,
        }
    }
}

/// The intent key of a text event.
fn text_key(e: &TextEvent) -> IntentKey {
    IntentKey {
        author: e.author,
        intent: e.intent,
    }
}

fn is_control(op: &TextOp) -> bool {
    matches!(op, TextOp::Undo { .. } | TextOp::Revert { .. })
}

/// A control op for a replica at `version`, or `None` for a primary op
/// (see [`text_undo_history`]).
fn control_op(
    rng: &mut Rng,
    cfg: &TextUndoConfig,
    events: &[TextEvent],
    version: &BTreeSet<OpId>,
) -> Option<TextOp> {
    let known = || events.iter().filter(|e| version.contains(&e.id));
    let undoable: Vec<IntentKey> = cfg
        .keys
        .iter()
        .copied()
        .filter(|&k| known().any(|e| !is_control(&e.op) && text_key(e) == k))
        .collect();
    let controls = || {
        known()
            .filter(|e| is_control(&e.op))
            .map(|e| e.id)
            .collect()
    };
    let rates = (
        cfg.control_percent,
        cfg.revert_percent,
        cfg.max_revert_targets,
    );
    draw_control(rng, rates, &undoable, controls).map(|c| match c {
        Control::Undo(target) => TextOp::Undo { target },
        Control::Revert(targets) => TextOp::Revert { targets },
    })
}

/// A control op drawn by [`draw_control`].
enum Control {
    Undo(IntentKey),
    Revert(Vec<OpId>),
}

/// The control-op draw shared by [`text_undo_history`] and
/// [`tree_undo_history`]: `None` (a primary op) unless some key is
/// `undoable` and a roll falls below `control_percent`; then, with
/// probability `revert_percent` if `controls()` (the control ops of the
/// version) is non-empty, a `Revert` of `k` distinct ones, `k` in
/// `1..=min(max_revert_targets, controls)`, sorted by op ID; otherwise an
/// `Undo` of a key drawn from `undoable`. `rates` is `(control_percent,
/// revert_percent, max_revert_targets)`.
fn draw_control(
    rng: &mut Rng,
    (control_percent, revert_percent, max_revert_targets): (u8, u8, u32),
    undoable: &[IntentKey],
    controls: impl FnOnce() -> Vec<OpId>,
) -> Option<Control> {
    if undoable.is_empty() || rng.below(100) >= u64::from(control_percent) {
        return None;
    }
    let mut controls = controls();
    if !controls.is_empty() && rng.below(100) < u64::from(revert_percent) {
        let n = to_u64(controls.len());
        let k = 1 + rng.below(u64::from(max_revert_targets).min(n));
        // A partial Fisher–Yates shuffle picks `k` distinct targets.
        for i in 0..k {
            let j = i + rng.below(n - i);
            controls.swap(to_index(i), to_index(j));
        }
        let mut targets = controls[..to_index(k)].to_vec();
        targets.sort_unstable();
        return Some(Control::Revert(targets));
    }
    let target = undoable[to_index(rng.below(to_u64(undoable.len())))];
    Some(Control::Undo(target))
}

/// Shape of a random file-tree history.
#[derive(Clone, Debug)]
pub struct TreeHistoryConfig {
    /// Number of replicas (actors), at least 1.
    pub replicas: usize,
    /// Number of generation steps (moves and merges).
    pub steps: usize,
    /// At most this many nodes are created over the whole history (creating
    /// moves, `NodeRef::New`), at least 1. Fewer are created when the steps
    /// run out first.
    pub nodes: usize,
    /// Percent of steps that merge another replica's events.
    pub merge_percent: u8,
    /// Percent of moves that go to `TRASH`.
    pub trash_percent: u8,
}

impl Default for TreeHistoryConfig {
    fn default() -> Self {
        Self {
            replicas: 3,
            steps: 30,
            nodes: 7,
            merge_percent: 30,
            trash_percent: 10,
        }
    }
}

/// Percent of tree moves that attempt a cycle (see [`tree_history`]). A
/// constant rather than a [`TreeHistoryConfig`] field, so that the config's
/// shape stays as other work items already use it.
pub const TREE_CYCLE_PERCENT: u8 = 20;

/// Percent of moves that create a node while the replica knows a node and
/// [`TreeHistoryConfig::nodes`] is not exhausted (see [`tree_history`]). A
/// constant for the same reason as [`TREE_CYCLE_PERCENT`].
pub const TREE_CREATE_PERCENT: u8 = 30;

/// The kind of a node created by event `id`: derived from the ID, not
/// drawn, so the random stream and every history count stay as they were.
/// The kernel ignores kinds (`docs/work/1b-b5-impl.md`, L1), so both appear
/// only to show that changing the kind changes nothing.
pub fn derived_kind(id: u64) -> deve_model::NodeKind {
    if id.is_multiple_of(2) {
        deve_model::NodeKind::Dir
    } else {
        deve_model::NodeKind::Doc
    }
}

/// Whether `e` is a move that creates its node.
fn creates_node(e: &TreeEvent) -> bool {
    matches!(
        &e.op,
        TreeOp::Move(TreeMove {
            child: NodeRef::New(_),
            ..
        })
    )
}

/// A random, valid tree history, in creation order (a causal order), valid
/// under V4 (`docs/work/1b-undo.md` §5): a node's first use is the move
/// that creates it (`NodeRef::New`, the node's ID is that move's ID), and a
/// move names only [`NodeId::ROOT`], [`NodeId::TRASH`] and nodes whose
/// creating move is in the generating replica's causal view.
///
/// Steps pick replicas and merge exactly as in [`text_history`]. A move
/// then creates a node when the replica knows none (or, with
/// [`TREE_CREATE_PERCENT`] chance, when it knows some), as long as fewer
/// than [`TreeHistoryConfig::nodes`] nodes exist; if the budget is spent
/// and the replica knows no node, the step produces no event. Otherwise it
/// moves a known node, drawn uniformly. The new parent is chosen by a roll
/// in `0..100`:
///
/// - below `trash_percent`: [`NodeId::TRASH`];
/// - for a move of an existing node, in the next [`TREE_CYCLE_PERCENT`]: a
///   cycle attempt, a node below the child in the replica's current tree
///   (its sorted replay), or the child itself (a self-move) when it has no
///   descendant;
/// - otherwise: one of [`NodeId::ROOT`] and the nodes the replica knows
///   (for an existing node, the child included: a self-move).
///
/// Every move is named `n<id>` after its op ID, so names are distinct and a
/// comparison can tell which move placed a node. Choices are drawn with
/// [`Rng::below`] (near-uniform).
///
/// # Valid configurations
///
/// `replicas` and `nodes` are at least 1; the function panics up front
/// otherwise. Memory grows with `replicas × steps`.
pub fn tree_history(rng: &mut Rng, cfg: &TreeHistoryConfig) -> Vec<TreeEvent> {
    generate_tree(rng, cfg, None)
}

/// Shape of a random tree history with control ops (B3 U4,
/// `docs/work/1b-b3.md`).
#[derive(Clone, Debug)]
pub struct TreeUndoConfig {
    /// Replicas, steps, merges and moves, as in [`tree_history`].
    pub tree: TreeHistoryConfig,
    /// Percent of steps that make a control op, when the replica's version
    /// holds a move of one of `keys`.
    pub control_percent: u8,
    /// Percent of control ops that are a `Revert`, when the replica's
    /// version holds a tree control op.
    pub revert_percent: u8,
    /// Most targets of one `Revert` (at least 1).
    pub max_revert_targets: u32,
    /// The intent keys of moves (non-empty). Each move draws one, and its
    /// author is the key's author. A control op's author and intent are
    /// `keys[id % keys.len()]`, derived from its op ID.
    pub keys: &'static [IntentKey],
}

impl Default for TreeUndoConfig {
    fn default() -> Self {
        Self {
            tree: TreeHistoryConfig::default(),
            control_percent: 35,
            revert_percent: 50,
            max_revert_targets: 3,
            keys: &UNDO_KEYS,
        }
    }
}

/// A random tree history with `Undo` and `Revert` ops, valid under V1 and
/// V4 (`docs/work/1b-undo.md` §5), in creation order (a causal order).
///
/// Steps pick replicas, merge and move exactly as in [`tree_history`],
/// except that, before a move is drawn, the step makes a control op
/// instead with probability `control_percent` when the replica's version
/// holds a move of some key in `keys`:
///
/// - with probability `revert_percent`, if the version holds a control op,
///   a `Revert` of `k` distinct control ops of the version, `k` in
///   `1..=min(max_revert_targets, control ops)`, sorted by op ID;
/// - otherwise an `Undo` of a key drawn among the `keys` that have a move
///   in the version, so it covers at least one (V1).
///
/// A move draws its key from `keys` after its other choices; its author is
/// the key's author (U11), so authors do not follow replicas here. Undoing
/// a creating move does not uncreate its node for V4, so moves keep
/// drawing nodes from every known creating move. Cycle attempts aim below
/// the child in the replica's move-only tree (control ops ignored), so
/// some of them are not cycles once undo is applied. Every choice is drawn
/// with [`Rng::below`].
///
/// # Valid configurations
///
/// Those of [`tree_history`], with `keys` non-empty and
/// `max_revert_targets ≥ 1`; the function panics up front otherwise.
pub fn tree_undo_history(rng: &mut Rng, cfg: &TreeUndoConfig) -> Vec<TreeEvent> {
    assert!(!cfg.keys.is_empty(), "tree_undo_history: no intent keys");
    assert!(
        cfg.max_revert_targets >= 1,
        "tree_undo_history: max_revert_targets is 0"
    );
    generate_tree(rng, &cfg.tree, Some(cfg))
}

/// A tree control op for a replica whose causal view is `known`, or `None`
/// for a move (see [`tree_undo_history`]).
fn tree_control_op(rng: &mut Rng, cfg: &TreeUndoConfig, known: &[&TreeEvent]) -> Option<TreeOp> {
    let is_move = |e: &TreeEvent| matches!(e.op, TreeOp::Move(_));
    let undoable: Vec<IntentKey> = cfg
        .keys
        .iter()
        .copied()
        .filter(|&k| {
            known.iter().any(|e| {
                is_move(e)
                    && IntentKey {
                        author: e.author,
                        intent: e.intent,
                    } == k
            })
        })
        .collect();
    let controls = || known.iter().filter(|e| !is_move(e)).map(|e| e.id).collect();
    let rates = (
        cfg.control_percent,
        cfg.revert_percent,
        cfg.max_revert_targets,
    );
    draw_control(rng, rates, &undoable, controls).map(|c| match c {
        Control::Undo(target) => TreeOp::Undo { target },
        Control::Revert(targets) => TreeOp::Revert { targets },
    })
}

/// The generator behind [`tree_history`] (`undo = None`) and
/// [`tree_undo_history`]. With `undo = None` it draws exactly what the
/// move-only generator drew, so existing configurations and seeds give the
/// same histories.
fn generate_tree(
    rng: &mut Rng,
    cfg: &TreeHistoryConfig,
    undo: Option<&TreeUndoConfig>,
) -> Vec<TreeEvent> {
    assert!(cfg.replicas >= 1, "tree_history: no replicas");
    assert!(cfg.nodes >= 1, "tree_history: empty node pool");

    let ids = shuffled_ids(rng, cfg.steps);
    let replicas = to_u64(cfg.replicas);
    let budget = to_u64(cfg.nodes);
    let mut made = 0u64;
    let mut know: Vec<Knowledge> = (0..cfg.replicas).map(|_| Knowledge::default()).collect();
    let mut events: Vec<TreeEvent> = Vec::new();

    for _ in 0..cfg.steps {
        let r = to_index(rng.below(replicas));
        if replicas > 1 && rng.below(100) < u64::from(cfg.merge_percent) {
            let from = other_replica(rng, r, replicas);
            merge(&mut know, r, from);
            continue;
        }

        // The replica's causal view, in creation order, and the nodes it
        // knows (each created by a known creating move).
        let known: Vec<&TreeEvent> = (0..events.len())
            .filter(|&i| know[r].knows(i))
            .map(|i| &events[i])
            .collect();
        let id = ids[events.len()];
        if let Some(u) = undo
            && let Some(op) = tree_control_op(rng, u, &known)
        {
            // Derived key: control ops are never covered, so their key
            // never matters except that sharing keys with moves catches an
            // implementation that covers control ops.
            let key = u.keys[to_index(id % to_u64(u.keys.len()))];
            let event = TreeEvent {
                id: OpId::from_u64(id),
                author: key.author,
                intent: key.intent,
                parents: know[r].frontier(&events, |e: &TreeEvent| e.id),
                op,
            };
            know[r].record_own(events.len());
            events.push(event);
            continue;
        }
        let nodes: Vec<NodeId> = known
            .iter()
            .filter(|e| creates_node(e))
            .map(|e| NodeId(e.id.0))
            .collect();
        let may_create = made < budget;
        let create = if nodes.is_empty() {
            if !may_create {
                continue;
            }
            true
        } else {
            may_create && rng.below(100) < u64::from(TREE_CREATE_PERCENT)
        };

        // ROOT, then the known nodes: the uniform non-special parents.
        let any_parent = |rng: &mut Rng| match rng.below(to_u64(nodes.len()) + 1) {
            0 => NodeId::ROOT,
            n => nodes[to_index(n - 1)],
        };
        let trash = u64::from(cfg.trash_percent);
        let (child, new_parent) = if create {
            let roll = rng.below(100);
            let new_parent = if roll < trash {
                NodeId::TRASH
            } else {
                any_parent(rng)
            };
            (NodeRef::New(derived_kind(id)), new_parent)
        } else {
            let child = nodes[to_index(rng.below(to_u64(nodes.len())))];
            let roll = rng.below(100);
            let new_parent = if roll < trash {
                NodeId::TRASH
            } else if roll < trash + u64::from(TREE_CYCLE_PERCENT) {
                let (view, _) = sorted_do_op(&known);
                let below: Vec<NodeId> = view
                    .keys()
                    .copied()
                    .filter(|&n| n != child && walks_up_to(&view, n, child))
                    .collect();
                if below.is_empty() {
                    child
                } else {
                    below[to_index(rng.below(to_u64(below.len())))]
                }
            } else {
                any_parent(rng)
            };
            (NodeRef::Existing(child), new_parent)
        };
        let (author, intent) = match undo {
            None => (ActorId::from_u64(to_u64(r) + 1), IntentId::from_u64(id)),
            Some(u) => {
                let key = u.keys[to_index(rng.below(to_u64(u.keys.len())))];
                (key.author, key.intent)
            }
        };
        let event = TreeEvent {
            id: OpId::from_u64(id),
            author,
            intent,
            parents: know[r].frontier(&events, |e: &TreeEvent| e.id),
            op: TreeOp::Move(TreeMove {
                child,
                new_parent,
                name: format!("n{id}"),
            }),
        };
        made += u64::from(create);
        know[r].record_own(events.len());
        events.push(event);
    }
    events
}

/// Every causal delivery order of `events` (index sequences), up to
/// `limit`. Parents outside the set are ignored.
///
/// Orders are produced depth first, trying the lowest ready index first, so
/// the first `limit` orders are always the same ones. The number of orders
/// is exponential in the number of events: call it on at most about 8
/// events, or with a small `limit`. The recursion is as deep as the number
/// of events, even with `limit = 1`.
///
/// `limit == 0` returns no orders. Otherwise panics if two events share an
/// ID; a cyclic set has no orders and returns an empty list.
pub fn delivery_orders<E: Event>(events: &[E], limit: usize) -> Vec<Vec<usize>> {
    if limit == 0 {
        return Vec::new();
    }
    let dag = Dag::new(events);
    let mut out = Vec::new();
    let mut placed = vec![false; events.len()];
    let mut prefix = Vec::with_capacity(events.len());
    extend(&dag.parents, &mut placed, &mut prefix, &mut out, limit);
    out
}

fn extend(
    parents: &[Vec<usize>],
    placed: &mut [bool],
    prefix: &mut Vec<usize>,
    out: &mut Vec<Vec<usize>>,
    limit: usize,
) {
    if out.len() >= limit {
        return;
    }
    if prefix.len() == parents.len() {
        out.push(prefix.clone());
        return;
    }
    for i in 0..parents.len() {
        if !placed[i] && parents[i].iter().all(|&p| placed[p]) {
            placed[i] = true;
            prefix.push(i);
            extend(parents, placed, prefix, out, limit);
            prefix.pop();
            placed[i] = false;
        }
    }
}

/// One random causal delivery order of `events`: at every step, an event
/// chosen with [`Rng::below`] (near-uniform) among those whose parents are
/// all delivered. Parents outside the set are ignored.
///
/// Panics if two events share an ID or the parent links form a cycle.
pub fn random_delivery_order<E: Event>(events: &[E], rng: &mut Rng) -> Vec<usize> {
    let dag = Dag::new(events);
    let mut waiting: Vec<usize> = dag.parents.iter().map(Vec::len).collect();
    let mut ready: Vec<usize> = (0..events.len()).filter(|&i| waiting[i] == 0).collect();
    let mut order = Vec::with_capacity(events.len());
    while !ready.is_empty() {
        let pick = ready.swap_remove(to_index(rng.below(to_u64(ready.len()))));
        order.push(pick);
        for &child in &dag.children[pick] {
            waiting[child] -= 1;
            if waiting[child] == 0 {
                ready.push(child);
            }
        }
    }
    assert_eq!(order.len(), events.len(), "the events contain a cycle");
    order
}

/// What a text history exercises, for coverage assertions.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct TextHistoryStats {
    /// Events.
    pub events: usize,
    /// Insert events.
    pub inserts: usize,
    /// Delete events.
    pub deletes: usize,
    /// Events with more than one parent in the set.
    pub merges: usize,
    /// Heads of the whole history.
    pub heads: usize,
    /// Inserts of more than one character.
    pub multi_char_inserts: usize,
    /// Inserts with at least one non-ASCII character.
    pub non_ascii_inserts: usize,
    /// Events that share a Lamport level with another event (see
    /// [`concurrent_events`]). Non-zero exactly when two events are
    /// concurrent.
    pub concurrent: usize,
    /// `Undo` events.
    pub undos: usize,
    /// `Revert` events.
    pub reverts: usize,
    /// `Revert`s with a `Revert` among their targets.
    pub reverts_of_reverts: usize,
    /// `Revert`s with more than one target.
    pub multi_target_reverts: usize,
    /// `Undo`s covering two concurrent primary ops: an intent with ops in
    /// several branches of the `Undo`'s past.
    pub branched_undos: usize,
    /// `Undo`s covering a delete (an un-delete, unless cancelled).
    pub delete_undos: usize,
    /// Inserts and deletes with a control op in their past: positions
    /// interpreted against undo-aware visibility.
    pub edits_after_control: usize,
}

/// Counts what `events` exercise. Parents outside the set are ignored, and
/// so is anything outside the set when deciding what an `Undo` covers.
///
/// Panics if two events share an ID or the parent links form a cycle.
pub fn text_stats(events: &[TextEvent]) -> TextHistoryStats {
    let mut stats = TextHistoryStats {
        events: events.len(),
        merges: merges(events),
        heads: heads(events),
        concurrent: concurrent_events(events),
        ..TextHistoryStats::default()
    };
    let closure = closures(events);
    let index: BTreeMap<OpId, usize> = events.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
    for (i, e) in events.iter().enumerate() {
        let after_control = || {
            closure[i]
                .iter()
                .any(|&j| j != i && is_control(&events[j].op))
        };
        match &e.op {
            TextOp::Insert { text, .. } => {
                stats.inserts += 1;
                stats.multi_char_inserts += usize::from(text.chars().nth(1).is_some());
                stats.non_ascii_inserts += usize::from(!text.is_ascii());
                stats.edits_after_control += usize::from(after_control());
            }
            TextOp::Delete { .. } => {
                stats.deletes += 1;
                stats.edits_after_control += usize::from(after_control());
            }
            TextOp::Undo { target } => {
                stats.undos += 1;
                let covered: Vec<usize> = closure[i]
                    .iter()
                    .copied()
                    .filter(|&j| !is_control(&events[j].op) && text_key(&events[j]) == *target)
                    .collect();
                let concurrent = covered.iter().any(|&a| {
                    covered
                        .iter()
                        .any(|&b| !closure[a].contains(&b) && !closure[b].contains(&a))
                });
                stats.branched_undos += usize::from(concurrent);
                stats.delete_undos += usize::from(
                    covered
                        .iter()
                        .any(|&j| matches!(events[j].op, TextOp::Delete { .. })),
                );
            }
            TextOp::Revert { targets } => {
                stats.reverts += 1;
                stats.multi_target_reverts += usize::from(targets.len() > 1);
                stats.reverts_of_reverts += usize::from(targets.iter().any(|t| {
                    index
                        .get(t)
                        .is_some_and(|&j| matches!(events[j].op, TextOp::Revert { .. }))
                }));
            }
        }
    }
    stats
}

/// The causal closure of each event within the set, itself included, by
/// index. Panics on a duplicate ID or a cycle.
fn closures<E: Event>(events: &[E]) -> Vec<BTreeSet<usize>> {
    let dag = Dag::new(events);
    let mut closure = vec![BTreeSet::new(); events.len()];
    for i in topological(events) {
        let mut c = BTreeSet::from([i]);
        for &p in &dag.parents[i] {
            c.extend(closure[p].iter().copied());
        }
        closure[i] = c;
    }
    closure
}

/// What a tree history exercises, for coverage assertions.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct TreeHistoryStats {
    /// Events.
    pub events: usize,
    /// Events with more than one parent in the set.
    pub merges: usize,
    /// Heads of the whole history.
    pub heads: usize,
    /// Events that share a Lamport level with another event (see
    /// [`concurrent_events`]).
    pub concurrent: usize,
    /// Control ops (`Undo`, `Revert`). The statistics below model moves
    /// only and ignore them: they place no node here and their effect on
    /// the tree is not replayed.
    pub controls: usize,
    /// Moves to [`NodeId::TRASH`].
    pub trash_moves: usize,
    /// Moves of a node under itself.
    pub self_moves: usize,
    /// Moves that the sorted replay of the whole history skips: self-moves
    /// and moves under a descendant.
    pub skipped: usize,
    /// Skipped moves that are not self-moves: the cycles the move operation
    /// must refuse.
    pub cycle_skips: usize,
}

/// Counts what `events` exercise. Parents outside the set are ignored.
///
/// `skipped` and `cycle_skips` come from a sorted replay of the whole set
/// (`docs/work/1a-semantics.md` §3) written here for statistics only; tests
/// keep their own oracle. The replay is move-only: control ops are counted
/// in `controls` and otherwise skipped, so on a history with control ops the
/// move statistics describe the moves as if nothing were undone.
///
/// Panics if two events share an ID or the parent links form a cycle.
pub fn tree_stats(events: &[TreeEvent]) -> TreeHistoryStats {
    let order: Vec<&TreeEvent> = topological(events)
        .into_iter()
        .map(|i| &events[i])
        .collect();
    let (_, skipped) = sorted_do_op(&order);
    let mut stats = TreeHistoryStats {
        events: events.len(),
        merges: merges(events),
        heads: heads(events),
        concurrent: concurrent_events(events),
        ..TreeHistoryStats::default()
    };
    for e in events {
        let Some((child, new_parent)) = move_ends(e) else {
            stats.controls += 1;
            continue;
        };
        stats.trash_moves += usize::from(new_parent == NodeId::TRASH);
        stats.self_moves += usize::from(new_parent == child);
    }
    for e in skipped {
        let (child, new_parent) = move_ends(e).expect("only moves are replayed");
        stats.skipped += 1;
        stats.cycle_skips += usize::from(new_parent != child);
    }
    stats
}

/// Events that share a Lamport level with another event, where
/// `lamport(e) = 1 + max` over `e`'s parents in the set (0 for none).
///
/// Some level holds two events exactly when two events are concurrent: two
/// events on one level are concurrent, because a parent has a smaller
/// level; and if `a` and `b` are concurrent with `lamport(a) ≤ lamport(b)`,
/// the longest parent chain below `b` passes level `lamport(a)` at an event
/// other than `a` (else `a` would be in `b`'s past).
///
/// Parents outside the set are ignored. Panics if two events share an ID
/// or the parent links form a cycle.
pub fn concurrent_events<E: Event>(events: &[E]) -> usize {
    let dag = Dag::new(events);
    let mut lamport = vec![0u64; events.len()];
    for i in topological(events) {
        lamport[i] = 1 + dag.parents[i]
            .iter()
            .map(|&p| lamport[p])
            .max()
            .unwrap_or(0);
    }
    let mut levels: BTreeMap<u64, usize> = BTreeMap::new();
    for &l in &lamport {
        *levels.entry(l).or_default() += 1;
    }
    levels.values().filter(|&&n| n > 1).sum()
}

/// Events with more than one parent in the set.
fn merges<E: Event>(events: &[E]) -> usize {
    let dag = Dag::new(events);
    dag.parents.iter().filter(|p| p.len() > 1).count()
}

/// Events that are no event's parent.
fn heads<E: Event>(events: &[E]) -> usize {
    let dag = Dag::new(events);
    dag.children.iter().filter(|c| c.is_empty()).count()
}

/// Parent and child links of an event set, by index. Parents outside the
/// set are dropped.
struct Dag {
    parents: Vec<Vec<usize>>,
    children: Vec<Vec<usize>>,
}

impl Dag {
    fn new<E: Event>(events: &[E]) -> Self {
        let mut index: BTreeMap<OpId, usize> = BTreeMap::new();
        for (i, e) in events.iter().enumerate() {
            let previous = index.insert(e.id(), i);
            assert!(previous.is_none(), "two events share the ID {:?}", e.id());
        }
        let parents: Vec<Vec<usize>> = events
            .iter()
            .map(|e| {
                e.parents()
                    .iter()
                    .filter_map(|p| index.get(p).copied())
                    .collect()
            })
            .collect();
        let mut children = vec![Vec::new(); events.len()];
        for (i, ps) in parents.iter().enumerate() {
            for &p in ps {
                children[p].push(i);
            }
        }
        Self { parents, children }
    }
}

/// A deterministic topological order (Kahn's algorithm, the lowest ready
/// index first). Panics on a cycle.
fn topological<E: Event>(events: &[E]) -> Vec<usize> {
    let dag = Dag::new(events);
    let mut waiting: Vec<usize> = dag.parents.iter().map(Vec::len).collect();
    let mut ready: BTreeSet<usize> = (0..events.len()).filter(|&i| waiting[i] == 0).collect();
    let mut order = Vec::with_capacity(events.len());
    while let Some(i) = ready.pop_first() {
        order.push(i);
        for &child in &dag.children[i] {
            waiting[child] -= 1;
            if waiting[child] == 0 {
                ready.insert(child);
            }
        }
    }
    assert_eq!(order.len(), events.len(), "the events contain a cycle");
    order
}

/// Sorted replay over `events`, which must be in a causal order: Lamport
/// numbers over the set, then `do_op` in increasing `(lamport, id)`.
/// Returns `child ↦ parent` and the skipped moves.
fn sorted_do_op<'a>(events: &[&'a TreeEvent]) -> (BTreeMap<NodeId, NodeId>, Vec<&'a TreeEvent>) {
    let mut lamport: BTreeMap<OpId, u64> = BTreeMap::new();
    for e in events {
        let l = 1 + e
            .parents
            .iter()
            .filter_map(|p| lamport.get(p))
            .max()
            .copied()
            .unwrap_or(0);
        lamport.insert(e.id, l);
    }
    let mut sorted = events.to_vec();
    sorted.sort_by_key(|e| (lamport[&e.id], e.id));
    let mut tree = BTreeMap::new();
    let mut skipped = Vec::new();
    for e in sorted {
        // Control ops place nothing in this move-only replay.
        let Some((child, new_parent)) = move_ends(e) else {
            continue;
        };
        if walks_up_to(&tree, new_parent, child) {
            skipped.push(e);
        } else {
            tree.insert(child, new_parent);
        }
    }
    (tree, skipped)
}

/// `(child, new_parent)` of a move event, or `None` for a control op; a
/// creating move's node is its own `OpId`.
fn move_ends(e: &TreeEvent) -> Option<(NodeId, NodeId)> {
    match &e.op {
        TreeOp::Move(m) => {
            let child = match m.child {
                NodeRef::Existing(id) => id,
                NodeRef::New(_) => NodeId(e.id.0),
            };
            Some((child, m.new_parent))
        }
        TreeOp::Undo { .. } | TreeOp::Revert { .. } => None,
    }
}

/// Whether walking parent links up from `from` (inclusive) reaches
/// `target`. The tree must be acyclic, which `do_op` guarantees.
fn walks_up_to(tree: &BTreeMap<NodeId, NodeId>, from: NodeId, target: NodeId) -> bool {
    let mut cur = from;
    loop {
        if cur == target {
            return true;
        }
        match tree.get(&cur) {
            Some(&parent) => cur = parent,
            None => return false,
        }
    }
}

/// What one replica knows during generation: a causally closed set of
/// creation indices and its heads.
#[derive(Default)]
struct Knowledge {
    /// `known[i]`: whether the replica knows event `i`. Shorter than the
    /// history when the newest events are unknown.
    known: Vec<bool>,
    /// The known events that are no known event's parent, ascending.
    heads: Vec<usize>,
}

impl Knowledge {
    fn knows(&self, i: usize) -> bool {
        self.known.get(i).copied().unwrap_or(false)
    }

    fn mark(&mut self, i: usize) {
        if self.known.len() <= i {
            self.known.resize(i + 1, false);
        }
        self.known[i] = true;
    }

    /// Records an event this replica made against its heads: it becomes the
    /// only head.
    fn record_own(&mut self, i: usize) {
        self.mark(i);
        self.heads = vec![i];
    }

    /// The heads as a frontier.
    fn frontier<E>(&self, events: &[E], id: impl Fn(&E) -> OpId) -> Frontier {
        self.heads.iter().map(|&i| id(&events[i])).collect()
    }
}

/// A replica other than `r`, chosen with [`Rng::below`]; `replicas ≥ 2`.
/// Computed without overflow for any `replicas`.
fn other_replica(rng: &mut Rng, r: usize, replicas: u64) -> usize {
    let r = to_u64(r);
    let offset = 1 + rng.below(replicas - 1); // in 1..replicas
    let to_end = replicas - r; // in 1..=replicas
    to_index(if offset >= to_end {
        offset - to_end
    } else {
        r + offset
    })
}

/// Replica `r` learns everything replica `from` knows. Returns the newly
/// learned indices in ascending order, which is creation order and so a
/// causal order.
///
/// Heads of the union: a head `h` of `r` stays a head unless `from` knows
/// it without it being a head there (then a known event of `from` has it
/// as a parent; if `from` does not know `h`, no event of `from`'s closed set
/// can name it). The same holds the other way round.
fn merge(know: &mut [Knowledge], r: usize, from: usize) -> Vec<usize> {
    if r == from {
        return Vec::new();
    }
    let other = std::mem::take(&mut know[from]);
    let me = &mut know[r];
    let learned: Vec<usize> = (0..other.known.len())
        .filter(|&i| other.known[i] && !me.knows(i))
        .collect();
    let mut heads: Vec<usize> = me
        .heads
        .iter()
        .copied()
        .filter(|&h| !other.knows(h) || other.heads.contains(&h))
        .collect();
    for &g in &other.heads {
        if (!me.knows(g) || me.heads.contains(&g)) && !heads.contains(&g) {
            heads.push(g);
        }
    }
    heads.sort_unstable();
    for &i in &learned {
        me.mark(i);
    }
    me.heads = heads;
    know[from] = other;
    learned
}

/// The pool `1..=n`, shuffled (Fisher–Yates with [`Rng::below`]).
fn shuffled_ids(rng: &mut Rng, n: usize) -> Vec<u64> {
    let mut ids: Vec<u64> = (1..=to_u64(n)).collect();
    for i in (1..ids.len()).rev() {
        let j = to_index(rng.below(to_u64(i) + 1));
        ids.swap(i, j);
    }
    ids
}

fn to_u64(n: usize) -> u64 {
    u64::try_from(n).expect("usize fits in u64")
}

/// Converts a value already reduced below some length.
fn to_index(n: u64) -> usize {
    usize::try_from(n).expect("a value below a length fits in usize")
}

fn to_u32(n: u64) -> u32 {
    u32::try_from(n).expect("generated documents stay below u32::MAX characters")
}
