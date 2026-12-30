//! The definition: what a version of a history shows, and which ops are
//! admitted. Everything here is a function of a set of ops and of data
//! fixed by an op's own past. No arrival order appears.
//!
//! Sources: `docs/work/1a-semantics.md` (text order, tree),
//! `docs/work/1b-undo.md` (undo, validity), `docs/work/1b-b5.md` §B.3
//! (views), DESIGN.md §1 (receipts).

use crate::closing;
use crate::op::{
    Actor, Adopts, Branch, CharId, Dag, Ix, Key, Kind, Link, MAIN, MAX_OPS, Node, Op, Piece,
    Receipt, Set,
};
use crate::rights::{self, Caps, Rights};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// Why an op is refused. Judged on the op's own past alone.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Reject {
    EmptyOperation,
    OutOfRange,
    EmptyUndo,
    InvalidRevert,
    ReservedNode,
    UnknownNode,
    /// A parent of another graph.
    WrongParentDag,
    /// A parent that is not visible on the op's branch.
    BranchViolation,
    UnknownDocument,
    /// A receipt that names an op outside its past or its source branch.
    InvalidReceipt,
    /// A listed set that lacks a parent or a creating move (r1, r2).
    NotClosed,
    /// C1: a decline of nothing, of a control op, of what is not in its op or
    /// not on its own proposal, or one that is not in ascending order.
    InvalidDecline,
    /// C3: a copy that differs from its source.
    InvalidCopy,
    Unauthorized,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Left,
    Right,
}

/// Where a character hangs in the FugueMax tree. `parent: None` is the
/// root, and `right: None` is the end of the document.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Origin {
    parent: Option<CharId>,
    side: Side,
    right: Option<CharId>,
}

/// What an op's own past fixes about it, computed once.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Derived {
    /// The causal past over both dependency sets, without the op.
    past: Set,
    /// The same over own-DAG parents only.
    replay_past: Set,
    /// `1 +` the largest Lamport value among the own-DAG parents.
    lamport: u32,
    /// Insert: the origin of the first character.
    origin: Option<Origin>,
    /// Delete: the characters it targets.
    targets: Vec<CharId>,
    /// Undo: the primary ops it covers.
    covers: Set,
    /// Receipt: the ops it makes visible on `MAIN`.
    adopted: Set,
    /// Control op: undo level, inherited approval and cross-branch effects.
    control: rights::Control,
    /// Control op, under the uncover rule: what it uncovers.
    uncovers: Vec<CharId>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    pub parent: Node,
    pub name: String,
}

pub type Tree = BTreeMap<Node, Entry>;

/// The undo state of a set of ops.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct State {
    /// The control ops that no effective `Revert` lists.
    pub effective: Set,
    /// The primary ops that an effective `Undo` covers.
    pub undone: Set,
}

/// What a set of ops shows.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Shown {
    /// Per document, the visible characters in order.
    pub text: BTreeMap<Dag, Vec<CharId>>,
    pub tree: Tree,
}

/// A wrong rule, for tests only. Each stands for a mistake that a property
/// must notice (`tests/tripwires.rs`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fault {
    /// A frontier receipt adopts the closure over own-DAG parents only.
    ClosureOverParents,
    /// A frontier receipt adopts from every proposal in its past.
    NoBranchFilter,
    /// The first receipt closes its proposal: later ones adopt nothing.
    ClosingReceipts,
    /// Inserts are replayed by timestamp, at positions in the text so far.
    OrderByTimestamp,
    /// A delete reads its positions in the text that the receiver holds.
    ReceiverPositions,
    /// Who signed the receipt that adopted a piece approves whatever later
    /// happens to it.
    ReceiptAuthorApproves,
    /// The interference detector asks only whether a deleted run is still
    /// visible, not whether it is in one piece.
    RunsMayScatter,
    /// The dispute detector takes no notice of refusals.
    RefusalsIgnored,
    /// A receipt does not name the `MAIN` heads that its signer read.
    HeadsUnnamed,
    /// C3: an `Undo` covers copies in its past only.
    UndoStaysInItsPast,
    /// Restoring needs an undo right and no `ADOPT`.
    RestoreWithoutAdopt,
    /// The interference detector reads the text of others without what the
    /// approving op itself adopts, also where they adopted it too. Tried
    /// against false alarms (DESIGN.md §8).
    OwnOpsSetAside,
    /// The interference detector takes no notice of an op that the signer
    /// knew on the proposal and that reached `MAIN` later (DESIGN.md §8).
    KnownOpsUnnoticed,
    /// C1: a `Decline` may name a control op and then cancels it, as this
    /// format first had it. A v1 `Revert` on the proposal does the same.
    DeclinesOfControlOps,
}

/// Admitted ops, in creation order.
#[derive(Clone)]
pub struct History {
    ops: Vec<Op>,
    derived: Vec<Derived>,
    /// Every character of the history, per document, in FugueMax order. The
    /// order of a version is this list restricted to it. That is P1(c), so
    /// the tests compare it with `order_by_definition`.
    order: BTreeMap<Dag, Vec<CharId>>,
    rights: Rights,
    /// C3: `MAIN` shows copies, and a receipt makes nothing visible.
    copies: bool,
    /// Whether the uncover rule holds (`closing::uncovered`).
    guarded: bool,
    fault: Option<Fault>,
}

impl History {
    pub fn new(rights: Rights) -> Self {
        Self {
            ops: Vec::new(),
            derived: Vec::new(),
            order: BTreeMap::new(),
            rights,
            copies: false,
            guarded: false,
            fault: None,
        }
    }

    /// The same under C3's rules (DESIGN.md §3.1).
    pub fn with_copies(rights: Rights) -> Self {
        Self {
            copies: true,
            ..Self::new(rights)
        }
    }

    /// The same with the uncover rule.
    pub fn guarded(self) -> Self {
        Self {
            guarded: true,
            ..self
        }
    }

    pub fn has_copies(&self) -> bool {
        self.copies
    }

    /// The same with a wrong rule.
    pub fn broken(self, fault: Fault) -> Self {
        Self {
            fault: Some(fault),
            ..self
        }
    }

    /// Changes the wrong rule, for a check that compares two of them. Only for
    /// a fault that the admission of no op so far has read.
    pub fn swap_fault(&mut self, fault: Option<Fault>) -> Option<Fault> {
        std::mem::replace(&mut self.fault, fault)
    }

    pub(crate) fn has_fault(&self, fault: Fault) -> bool {
        self.fault == Some(fault)
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Every op.
    pub fn all(&self) -> Set {
        Set::first(self.len())
    }

    pub fn op(&self, i: Ix) -> &Op {
        &self.ops[i]
    }

    pub fn past(&self, i: Ix) -> Set {
        self.derived[i].past
    }

    /// `past(i) ∪ {i}`.
    pub fn past_plus(&self, i: Ix) -> Set {
        self.past(i).with(i)
    }

    pub fn replay_past(&self, i: Ix) -> Set {
        self.derived[i].replay_past
    }

    pub fn closure(&self, frontier: Set) -> Set {
        let join = |s, i| s | self.past_plus(i);
        frontier.iter().fold(Set::EMPTY, join)
    }

    pub fn lamport(&self, i: Ix) -> u32 {
        self.derived[i].lamport
    }

    /// The Lamport value of an op with these own-DAG parents.
    pub fn next_lamport(&self, parents: Set) -> u32 {
        1 + parents.iter().map(|p| self.lamport(p)).max().unwrap_or(0)
    }

    pub fn replay_closure(&self, frontier: Set) -> Set {
        let join = |s, i| s | self.replay_past(i).with(i);
        frontier.iter().fold(Set::EMPTY, join)
    }

    /// The ops of `s` that are in no other op's past in `s`.
    pub fn heads(&self, s: Set) -> Set {
        s.iter().fold(s, |heads, i| heads - self.past(i))
    }

    /// The same, over own-DAG parents.
    pub fn replay_heads(&self, s: Set) -> Set {
        s.iter().fold(s, |heads, i| heads - self.replay_past(i))
    }

    pub fn is_version(&self, s: Set) -> bool {
        s.iter().all(|i| self.past(i).within(s))
    }

    /// `rules(o) = 2` iff its kind is new or a dependency has `rules = 2`.
    pub fn is_rules_2(&self, i: Ix) -> bool {
        let is_new = |o: Ix| {
            let op = self.op(o);
            op.is_receipt() || op.link.is_some() || matches!(op.kind, Kind::Decline { .. })
        };
        self.past_plus(i).iter().any(is_new)
    }

    // ---- Views (DESIGN.md §1.2) ----

    pub fn adopted(&self, receipt: Ix) -> Set {
        self.derived[receipt].adopted
    }

    pub fn receipts(&self, v: Set) -> Set {
        v.filter(|i| self.op(i).is_receipt())
    }

    pub fn view(&self, v: Set, branch: Branch) -> Set {
        if self.copies {
            // A proposal stops following `MAIN` where a part of it is copied.
            let follows = |p| {
                !self
                    .replay_past(p)
                    .with(p)
                    .iter()
                    .any(|o| self.copies_from(o, branch))
            };
            return v.filter(|p| {
                let op = self.op(p);
                op.dag != Dag::Repo && (op.branch == branch || op.branch == MAIN && follows(p))
            });
        }
        let join = |s, r| s | self.adopted(r);
        let adopted = self.receipts(v).iter().fold(Set::EMPTY, join);
        v.filter(|p| {
            let op = self.op(p);
            op.dag != Dag::Repo && (op.branch == MAIN || op.branch == branch || adopted.has(p))
        })
    }

    /// Whether `o` is a copy of an op on `branch`.
    fn copies_from(&self, o: Ix, branch: Branch) -> bool {
        self.op(o)
            .link
            .is_some_and(|l| self.op(l.source).branch == branch)
    }

    pub fn in_dag(&self, s: Set, dag: Dag) -> Set {
        s.filter(|i| self.op(i).dag == dag)
    }

    // ---- Undo (1b-undo.md §2) ----

    pub fn covers(&self, undo: Ix) -> Set {
        self.derived[undo].covers
    }

    /// What `undo` covers in `s`. In C3 also every concurrent copy in `s` of
    /// an op with its key that the undoer had seen.
    pub fn covers_in(&self, undo: Ix, s: Set) -> Set {
        let own = self.covers(undo) & s;
        if !self.copies || self.has_fault(Fault::UndoStaysInItsPast) {
            return own;
        }
        let Kind::Undo { key } = self.op(undo).kind else {
            return own;
        };
        let copied = |o: Ix| {
            self.op(o).dag == self.op(undo).dag
                && !self.past(o).has(undo)
                && self.op(o).link.is_some_and(|l| {
                    self.op(l.source).key() == key && self.past(undo).has(l.source)
                })
        };
        own | s.filter(|o| self.op(o).is_primary() && copied(o))
    }

    pub fn level(&self, control: Ix) -> Caps {
        self.control(control).level
    }

    pub(crate) fn control(&self, i: Ix) -> rights::Control {
        self.derived[i].control
    }

    /// The primary ops a control op can affect: what an `Undo` covers, or
    /// the union over a `Revert`'s targets.
    pub fn reach(&self, control: Ix) -> Set {
        match &self.op(control).kind {
            Kind::Undo { .. } => self.covers(control),
            Kind::Revert { targets } => {
                let join = |s, t| s | self.reach(t);
                targets.iter().fold(Set::EMPTY, join)
            }
            _ => Set::EMPTY,
        }
    }

    pub fn state(&self, s: Set) -> State {
        let (mut effective, mut cancelled, mut undone) = (Set::EMPTY, Set::EMPTY, Set::EMPTY);
        // Newest first, so every `Revert` is decided before its targets.
        for c in s.iter().rev() {
            if !self.op(c).is_control() || cancelled.has(c) {
                continue;
            }
            effective = effective.with(c);
            match &self.op(c).kind {
                Kind::Revert { targets } => cancelled |= *targets,
                Kind::Decline { pieces } if self.has_fault(Fault::DeclinesOfControlOps) => {
                    cancelled |= pieces.iter().map(|p| p.op).collect();
                }
                Kind::Decline { .. } => {}
                _ => undone |= self.covers_in(c, s),
            }
        }
        State { effective, undone }
    }

    // ---- Text (1a-semantics.md §2, 1b-undo.md §3) ----

    /// Whether the judge compares the IDs of `x` and `y`: two inserts at one
    /// place, or two moves with one Lamport value.
    pub fn is_order_read(&self, x: Ix, y: Ix) -> bool {
        let origin = |i: Ix| self.derived[i].origin.as_ref();
        self.op(x).dag == self.op(y).dag
            && match (&self.op(x).kind, &self.op(y).kind) {
                (Kind::Insert { .. }, Kind::Insert { .. }) => origin(x) == origin(y),
                (Kind::Move { .. }, Kind::Move { .. }) => self.lamport(x) == self.lamport(y),
                _ => false,
            }
    }

    /// Characters compare by op ID, then offset.
    pub fn char_key(&self, c: CharId) -> (u64, usize) {
        (self.op(c.op).id, c.k)
    }

    pub fn value(&self, c: CharId) -> char {
        let mut chars = self.op(c.op).text().chars();
        chars.nth(c.k).expect("a character of the insert")
    }

    pub fn author(&self, c: CharId) -> Actor {
        self.op(c.op).author
    }

    pub fn targets(&self, delete: Ix) -> &[CharId] {
        &self.derived[delete].targets
    }

    fn origin(&self, c: CharId) -> Origin {
        let first = self.derived[c.op].origin.expect("an insert");
        match c.k.checked_sub(1) {
            None => first,
            Some(k) => Origin {
                parent: Some(CharId { op: c.op, k }),
                side: Side::Right,
                right: first.right,
            },
        }
    }

    pub fn chars(&self, insert: Ix) -> impl Iterator<Item = CharId> + use<> {
        let len = self.op(insert).text().chars().count();
        (0..len).map(move |k| CharId { op: insert, k })
    }

    /// The FugueMax traversal of the inserts of `s` in document `dag`,
    /// hidden characters included: left children, the node, right children.
    ///
    /// The right origins of an insert are older than it, so the list of the
    /// inserts before it is enough to compare them.
    pub fn order_by_definition(&self, s: Set, dag: Dag) -> Vec<CharId> {
        if self.has_fault(Fault::OrderByTimestamp) {
            return self.order_by_timestamp(s, dag);
        }
        let mut nodes = Vec::new();
        let mut list = Vec::new();
        for i in self.in_dag(s, dag).iter() {
            if matches!(self.op(i).kind, Kind::Insert { .. }) {
                nodes.extend(self.chars(i));
                list = self.traverse(&nodes, &list);
            }
        }
        list
    }

    fn order_by_timestamp(&self, s: Set, dag: Dag) -> Vec<CharId> {
        let mut inserts: Vec<Ix> = self.in_dag(s, dag).iter().collect();
        inserts.sort_by_key(|&i| (self.derived[i].lamport, self.op(i).id));
        let mut list = Vec::new();
        for i in inserts {
            if let Kind::Insert { pos, .. } = self.op(i).kind {
                let at = pos.min(list.len());
                list.splice(at..at, self.chars(i));
            }
        }
        list
    }

    /// Left siblings ascend by character ID. Right siblings go by right
    /// origin, the last one in the list first, then by character ID.
    fn siblings(
        &self,
        nodes: &[CharId],
        older: &[CharId],
        parent: Option<CharId>,
        side: Side,
    ) -> Vec<CharId> {
        let place = |right: Option<CharId>| match right {
            None => usize::MAX,
            Some(c) => position(older, c),
        };
        let child = |&c: &CharId| {
            let origin = self.origin(c);
            origin.parent == parent && origin.side == side
        };
        let mut found: Vec<CharId> = nodes.iter().copied().filter(child).collect();
        match side {
            Side::Left => found.sort_by_key(|&c| self.char_key(c)),
            Side::Right => {
                found.sort_by_key(|&c| (Reverse(place(self.origin(c).right)), self.char_key(c)));
            }
        }
        found
    }

    fn traverse(&self, nodes: &[CharId], older: &[CharId]) -> Vec<CharId> {
        enum Step {
            Expand(CharId),
            List(CharId),
        }
        // A stack, so a sibling group is pushed last to first.
        let mut stack = Vec::new();
        let expand = |stack: &mut Vec<Step>, parent, side| {
            let siblings = self.siblings(nodes, older, parent, side);
            stack.extend(siblings.into_iter().rev().map(Step::Expand));
        };
        let mut out = Vec::with_capacity(nodes.len());
        expand(&mut stack, None, Side::Right);
        while let Some(step) = stack.pop() {
            match step {
                Step::List(c) => out.push(c),
                Step::Expand(c) => {
                    expand(&mut stack, Some(c), Side::Right);
                    stack.push(Step::List(c));
                    expand(&mut stack, Some(c), Side::Left);
                }
            }
        }
        out
    }

    /// Every character of the inserts of `s` in `dag`, hidden ones included.
    pub fn full_order(&self, s: Set, dag: Dag) -> Vec<CharId> {
        let order = self.order.get(&dag).map_or(&[][..], Vec::as_slice);
        order.iter().copied().filter(|c| s.has(c.op)).collect()
    }

    /// The visible characters of `s` in `dag`: the insert is not undone, the
    /// character is not declined, and no delete in force targets it.
    pub fn visible(&self, s: Set, dag: Dag) -> Vec<CharId> {
        let state = self.state(s);
        let active = s - state.undone;
        let mut order = self.full_order(active, dag);
        order.retain(|&c| {
            !self.is_declined(Piece { op: c.op, k: c.k }, state)
                && self.deletes_of(c, active, state).is_empty()
        });
        order
    }

    /// The deletes of `active` that target `c`, unless `state` declines that
    /// target.
    pub fn deletes_of(&self, c: CharId, active: Set, state: State) -> Set {
        active.filter(|d| {
            let mut targets = self.targets(d).iter();
            let k = targets.position(|&target| target == c);
            k.is_some_and(|k| !self.is_declined(Piece { op: d, k }, state))
        })
    }

    /// C1: whether an effective `Decline` names `p`.
    pub fn is_declined(&self, p: Piece, state: State) -> bool {
        state.effective.iter().any(|d| match &self.op(d).kind {
            Kind::Decline { pieces } => pieces.contains(&p),
            _ => false,
        })
    }

    // ---- File tree (1a-semantics.md §3, 1b-undo.md §4) ----

    /// The node that the move `i` places.
    pub fn child(&self, i: Ix) -> Option<Node> {
        match &self.op(i).kind {
            Kind::Move { child, .. } => Some(child.unwrap_or(Node::Of(i))),
            _ => None,
        }
    }

    /// The sorted replay of the moves of `s` that are not undone in `s`.
    pub fn tree(&self, s: Set) -> Tree {
        self.replay(s).0
    }

    /// The op of the view `s` that gives `node` its entry.
    pub fn placed_by(&self, s: Set, node: Node) -> Option<Ix> {
        self.replay(s).1.get(&node).copied()
    }

    fn replay(&self, s: Set) -> (Tree, BTreeMap<Node, Ix>) {
        let state = self.state(s);
        let moves = (s - state.undone).filter(|i| self.child(i).is_some());
        let declined = |op| self.is_declined(Piece { op, k: 0 }, state);
        let mut moves: Vec<Ix> = moves.filter(|i| !declined(i)).iter().collect();
        moves.sort_by_key(|&i| (self.derived[i].lamport, self.op(i).id));
        let mut tree = Tree::new();
        let mut by = BTreeMap::new();
        for i in moves {
            let Kind::Move { parent, name, .. } = &self.op(i).kind else {
                unreachable!("only moves have a child")
            };
            let node = self.child(i).expect("a move");
            // A self-move or a cycle is skipped.
            if !is_within(&tree, *parent, node) {
                let (parent, name) = (*parent, name.clone());
                tree.insert(node, Entry { parent, name });
                by.insert(node, i);
            }
        }
        (tree, by)
    }

    // ---- What a version shows ----

    /// What the ops of `s` show together, `s` being a view.
    pub fn shown(&self, s: Set) -> Shown {
        let docs = self.order.keys();
        Shown {
            text: docs.map(|&d| (d, self.visible(s, d))).collect(),
            tree: self.tree(s),
        }
    }

    /// `MAIN(v)`.
    pub fn main(&self, v: Set) -> Shown {
        self.shown(self.view(v, MAIN))
    }

    /// The visible text, for scripts and messages.
    pub fn string(&self, chars: &[CharId]) -> String {
        chars.iter().map(|&c| self.value(c)).collect()
    }

    // ---- Decline edits (DESIGN.md §3) ----

    /// The ops of which the edit `d` refuses at least a part. `d` is a
    /// decline edit iff this is not empty: a delete, on a proposal, of text
    /// that someone else wrote there, or a move, on a proposal, of a node
    /// that someone else moved there.
    pub fn refused_by(&self, d: Ix) -> Set {
        let op = self.op(d);
        if op.branch == MAIN {
            return Set::EMPTY;
        }
        let touched: Set = match &op.kind {
            Kind::Delete { .. } => self.targets(d).iter().map(|c| c.op).collect(),
            Kind::Move { .. } => {
                let same_node = |t| self.child(t) == self.child(d);
                self.replay_past(d).filter(same_node)
            }
            _ => Set::EMPTY,
        };
        touched.filter(|t| self.op(t).branch == op.branch && self.op(t).author != op.author)
    }

    // ---- Admission ----

    /// Admits `op`, or says why not. Reads the op and its past only.
    pub fn push(&mut self, op: Op) -> Result<Ix, Reject> {
        self.push_at(op, None)
    }

    // The multi-DAG interpreter resolves the line once for the whole
    // event. The old experiments compute their own single-op view.
    pub(crate) fn push_at(&mut self, op: Op, view: Option<Set>) -> Result<Ix, Reject> {
        assert!(self.len() < MAX_OPS, "a history has at most {MAX_OPS} ops");
        assert!(self.ops.iter().all(|o| o.id != op.id), "op IDs are unique");
        let derived = self.judge(&op, view)?;
        let (i, dag) = (self.len(), op.dag);
        let inserts = derived.origin.is_some();
        self.ops.push(op);
        self.derived.push(derived);
        if inserts {
            let order = self.order_by_definition(self.all(), dag);
            self.order.insert(dag, order);
        }
        if self.guarded {
            let found = closing::uncovered(self, i);
            let op = self.op(i);
            if !found.is_empty() && !self.held(op.author, op.branch).covers(Caps::ADOPT) {
                self.pop();
                return Err(Reject::Unauthorized);
            }
            self.derived[i].uncovers = found;
        }
        Ok(i)
    }

    /// The proposal text that the control op `i` uncovers on `MAIN`. Empty
    /// without the uncover rule.
    pub fn uncovers(&self, i: Ix) -> &[CharId] {
        &self.derived[i].uncovers
    }

    /// An unused ID with exactly `rank` of the history's IDs below it.
    pub fn id_at(&self, rank: usize) -> u64 {
        let mut ids: Vec<u64> = self.ops.iter().map(|o| o.id).collect();
        ids.sort_unstable();
        let below = rank.checked_sub(1).map_or(0, |r| ids[r]);
        let above = ids.get(rank).copied().unwrap_or(1 << 62);
        let id = below + (above - below) / 2;
        assert!(below < id && id < above, "no ID left between two others");
        id
    }

    /// The capabilities that the op `i` needs on its branch.
    pub fn needs(&self, i: Ix) -> Caps {
        let needs = rights::needs(self, self.op(i), self.adopted(i), self.control(i));
        if self.uncovers(i).is_empty() {
            needs
        } else {
            needs.and(Caps::ADOPT)
        }
    }

    pub fn held(&self, actor: Actor, branch: Branch) -> Caps {
        (self.rights)(actor, branch)
    }

    /// How many pieces the op `i` has: the characters of an insert, the
    /// targets of a delete, and one otherwise.
    pub fn size(&self, i: Ix) -> usize {
        match &self.op(i).kind {
            Kind::Insert { text, .. } => text.chars().count(),
            Kind::Delete { .. } => self.targets(i).len(),
            _ => 1,
        }
    }

    /// The proposal that a receipt adopts from.
    pub fn source(&self, i: Ix) -> Option<Branch> {
        match &self.op(i).kind {
            Kind::Receipt(receipt) => Some(receipt.source),
            _ => None,
        }
    }

    /// Removes the newest op.
    pub fn pop(&mut self) {
        let op = self.ops.pop().expect("an op to remove");
        self.derived.pop();
        let i = self.len();
        if let Some(order) = self.order.get_mut(&op.dag) {
            order.retain(|c| c.op != i);
            if order.is_empty() {
                self.order.remove(&op.dag);
            }
        }
    }

    fn judge(&self, op: &Op, view: Option<Set>) -> Result<Derived, Reject> {
        let deps = op.parents | op.auth;
        assert!(deps.within(self.all()), "a dependency comes before the op");
        let past = self.closure(deps);
        let replay_past = self.replay_closure(op.parents);
        self.check_branch(op, view.unwrap_or_else(|| self.view(past, op.branch)))?;
        let mut derived = Derived {
            past,
            replay_past,
            lamport: self.next_lamport(op.parents),
            origin: None,
            targets: Vec::new(),
            covers: Set::EMPTY,
            adopted: Set::EMPTY,
            control: rights::Control::default(),
            uncovers: Vec::new(),
        };
        match &op.kind {
            Kind::Insert { pos, text } => {
                if text.is_empty() {
                    return Err(Reject::EmptyOperation);
                }
                derived.origin = Some(self.insert_origin(replay_past, op.dag, *pos)?);
            }
            Kind::Delete { pos, len } => {
                if *len == 0 {
                    return Err(Reject::EmptyOperation);
                }
                let read = if self.has_fault(Fault::ReceiverPositions) {
                    self.view(self.all(), op.branch)
                } else {
                    replay_past
                };
                let visible = self.visible(read, op.dag);
                let run = visible.get(*pos..pos + len).ok_or(Reject::OutOfRange)?;
                derived.targets = run.to_vec();
            }
            Kind::Move { child, parent, .. } => {
                check_move(self, *child, *parent, replay_past, op.link)?;
            }
            Kind::Undo { key } => {
                // In C3 also the copies of ops with this key.
                let copied = |o: Ix| {
                    let link = self.op(o).link;
                    self.op(o).is_primary() && link.is_some_and(|l| self.op(l.source).key() == *key)
                };
                derived.covers = self.keyed(replay_past, *key) | replay_past.filter(copied);
                if derived.covers.is_empty() {
                    return Err(Reject::EmptyUndo);
                }
            }
            Kind::Revert { targets } => {
                let valid = |t| replay_past.has(t) && self.op(t).is_control();
                if targets.is_empty() || !targets.iter().all(valid) {
                    return Err(Reject::InvalidRevert);
                }
            }
            Kind::Decline { pieces } => {
                let any_kind = self.has_fault(Fault::DeclinesOfControlOps);
                let valid = |p: &Piece| {
                    replay_past.has(p.op)
                        && self.op(p.op).branch == op.branch
                        && (any_kind || self.op(p.op).is_primary())
                        && p.k < self.size(p.op)
                };
                if op.branch == MAIN
                    || pieces.is_empty()
                    || !pieces.iter().all(valid)
                    || !pieces.is_sorted_by(|a, b| a < b)
                {
                    return Err(Reject::InvalidDecline);
                }
            }
            Kind::Receipt(receipt) => derived.adopted = self.check_receipt(receipt, past)?,
        }
        if let Some(link) = op.link
            && !self.is_true_copy(op, link, past, &derived.targets)
        {
            return Err(Reject::InvalidCopy);
        }
        derived.control = rights::control(self, op, derived.covers);
        let needs = rights::needs(self, op, derived.adopted, derived.control);
        if !(self.rights)(op.author, op.branch).covers(needs) {
            return Err(Reject::Unauthorized);
        }
        Ok(derived)
    }

    /// The primary ops of `s` with intent key `key`.
    pub fn keyed(&self, s: Set, key: Key) -> Set {
        s.filter(|o| self.op(o).is_primary() && self.op(o).key() == key)
    }

    /// B5 §B.3, rules 1 to 3.
    fn check_branch(&self, op: &Op, view: Set) -> Result<(), Reject> {
        if op.parents.iter().any(|p| self.op(p).dag != op.dag) {
            return Err(Reject::WrongParentDag);
        }
        if op.dag == Dag::Repo {
            return Ok(());
        }
        if !op.parents.within(view) {
            return Err(Reject::BranchViolation);
        }
        match op.dag {
            Dag::Text(Some(created)) if !self.creates(view, created) => {
                Err(Reject::UnknownDocument)
            }
            _ => Ok(()),
        }
    }

    /// Whether `s` holds the creating move `m`, or a copy of it.
    pub fn creates(&self, s: Set, m: Ix) -> bool {
        s.has(m)
            || s.iter()
                .any(|o| self.op(o).link.is_some_and(|l| l.source == m))
    }

    /// C3's rules for a copy: it does what its source does, on `MAIN`.
    fn is_true_copy(&self, op: &Op, link: Link, past: Set, targets: &[CharId]) -> bool {
        if !self.copies || op.branch != MAIN || !past.has(link.source) {
            return false;
        }
        let source = self.op(link.source);
        if source.branch == MAIN || source.dag != op.dag {
            return false;
        }
        match (&op.kind, &source.kind) {
            (Kind::Insert { text, .. }, Kind::Insert { text: whole, .. }) => {
                let rest: String = whole.chars().skip(link.from).collect();
                rest.starts_with(text.as_str())
            }
            (Kind::Delete { .. }, Kind::Delete { .. }) => {
                let wanted = self.targets(link.source);
                targets
                    .iter()
                    .all(|&c| wanted.contains(&c) || wanted.contains(&self.origin_of(c)))
            }
            (
                Kind::Move {
                    child,
                    parent,
                    name,
                },
                Kind::Move {
                    parent: p, name: n, ..
                },
            ) => *child == self.child(link.source) && parent == p && name == n,
            (Kind::Undo { key }, Kind::Undo { key: k }) => key == k,
            (Kind::Revert { targets }, Kind::Revert { targets: of }) => {
                let copied = |t| self.op(t).link.is_some_and(|l| of.has(l.source));
                targets.iter().all(copied)
            }
            _ => false,
        }
    }

    /// The character that `c` is a copy of, or `c` itself.
    pub fn origin_of(&self, c: CharId) -> CharId {
        match self.op(c.op).link {
            Some(Link { source, from }) => CharId {
                op: source,
                k: from + c.k,
            },
            None => c,
        }
    }

    /// Where the first character of an insert at `pos` hangs, read at the
    /// version its parents name.
    fn insert_origin(&self, version: Set, dag: Dag, pos: usize) -> Result<Origin, Reject> {
        let visible = self.visible(version, dag);
        if pos > visible.len() {
            return Err(Reject::OutOfRange);
        }
        let full = self.full_order(version, dag);
        let left = pos.checked_sub(1).map(|p| visible[p]);
        let next = left.map_or(0, |l| 1 + position(&full, l));
        let right = full.get(next).copied();
        let has_right_child = full.iter().any(|&c| {
            let origin = self.origin(c);
            origin.parent == left && origin.side == Side::Right
        });
        let (parent, side) = if has_right_child {
            (right, Side::Left)
        } else {
            (left, Side::Right)
        };
        Ok(Origin {
            parent,
            side,
            right,
        })
    }

    /// The ops a receipt adopts, after its own rules.
    fn check_receipt(&self, receipt: &Receipt, past: Set) -> Result<Set, Reject> {
        let on_source = |a: Ix| self.op(a).branch == receipt.source && self.op(a).dag != Dag::Repo;
        let (Adopts::Listed(named) | Adopts::Frontier(named)) = receipt.adopts;
        let maps = |&(op, source): &(Ix, Ix)| {
            past.has(op) && past.has(source) && self.op(op).branch == MAIN && on_source(source)
        };
        let is_frontier = matches!(receipt.adopts, Adopts::Frontier(_));
        if receipt.source == MAIN
            || is_frontier && named.is_empty()
            || !named.within(past)
            || !named.iter().all(on_source)
            || !receipt.generated.iter().all(maps)
        {
            return Err(Reject::InvalidReceipt);
        }
        let earlier = self.receipts(past);
        if self.has_fault(Fault::ClosingReceipts) && !earlier.is_empty() {
            return Ok(Set::EMPTY);
        }
        match receipt.adopts {
            Adopts::Frontier(frontier) if self.has_fault(Fault::ClosureOverParents) => {
                Ok(self.replay_closure(frontier).filter(on_source))
            }
            Adopts::Frontier(frontier) if self.has_fault(Fault::NoBranchFilter) => {
                let proposed = |a: Ix| self.op(a).branch != MAIN && self.op(a).dag != Dag::Repo;
                Ok(self.closure(frontier).filter(proposed))
            }
            Adopts::Frontier(frontier) => Ok(self.closure(frontier).filter(on_source)),
            Adopts::Listed(set) => {
                let present = self.view(past, MAIN) | set;
                let closed = |a| (self.op(a).parents | self.creating_move(a)).within(present);
                if set.iter().all(closed) {
                    Ok(set)
                } else {
                    Err(Reject::NotClosed)
                }
            }
        }
    }

    /// The move that created the document of the text op `i`, if the
    /// history holds it.
    pub fn creating_move(&self, i: Ix) -> Set {
        match self.op(i).dag {
            Dag::Text(Some(m)) => Set::one(m),
            _ => Set::EMPTY,
        }
    }
}

/// Undo spec V4: the child and the parent are created in the op's own past.
fn check_move(
    h: &History,
    child: Option<Node>,
    parent: Node,
    replay_past: Set,
    link: Option<Link>,
) -> Result<(), Reject> {
    let known = |node: Node| match node {
        Node::Root | Node::Trash => true,
        Node::Of(i) => {
            h.creates(replay_past, i) && matches!(h.op(i).kind, Kind::Move { child: None, .. })
        }
    };
    // C3: a copied creating move names the node that its source created.
    let copied = |node| link.is_some_and(|l| node == Node::Of(l.source));
    match child {
        Some(Node::Root | Node::Trash) => Err(Reject::ReservedNode),
        Some(node) if !known(node) && !copied(node) => Err(Reject::UnknownNode),
        _ if !known(parent) => Err(Reject::UnknownNode),
        _ => Ok(()),
    }
}

/// Whether `node` is `from` or an ancestor of it.
fn is_within(tree: &Tree, from: Node, node: Node) -> bool {
    let mut at = Some(from);
    while let Some(n) = at {
        if n == node {
            return true;
        }
        at = tree.get(&n).map(|e| e.parent);
    }
    false
}

pub(crate) fn position(list: &[CharId], c: CharId) -> usize {
    let found = list.iter().position(|&o| o == c);
    found.expect("the list holds the character")
}
