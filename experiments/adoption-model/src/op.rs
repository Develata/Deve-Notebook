//! Ops, sets of ops, and the names used in both (DESIGN.md §1.1).

/// An op, named by its place in the history's creation order. Creation
/// order is causal: a dependency always has a smaller index.
pub type Ix = usize;

/// The most ops one history can hold.
pub const MAX_OPS: usize = 64;

/// A set of ops of one history.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Set(u64);

impl Set {
    pub const EMPTY: Self = Self(0);

    pub fn one(i: Ix) -> Self {
        assert!(i < MAX_OPS, "a history has at most {MAX_OPS} ops");
        Self(1 << i)
    }

    /// The first `n` ops.
    pub fn first(n: usize) -> Self {
        (0..n).collect()
    }

    pub fn has(self, i: Ix) -> bool {
        (self.0 >> i) & 1 == 1
    }

    pub fn with(self, i: Ix) -> Self {
        self | Self::one(i)
    }

    pub fn within(self, other: Self) -> bool {
        self.0 & !other.0 == 0
    }

    pub fn meets(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    /// Ascending, so in creation order.
    pub fn iter(self) -> impl DoubleEndedIterator<Item = Ix> + Clone {
        let end = MAX_OPS - self.0.leading_zeros() as usize;
        (0..end).filter(move |&i| self.has(i))
    }

    pub fn filter(self, keep: impl Fn(Ix) -> bool) -> Self {
        self.iter().filter(|&i| keep(i)).collect()
    }
}

impl std::ops::BitOr for Set {
    type Output = Self;
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for Set {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::ops::BitAnd for Set {
    type Output = Self;
    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

/// Set difference.
impl std::ops::Sub for Set {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

impl FromIterator<Ix> for Set {
    fn from_iter<I: IntoIterator<Item = Ix>>(items: I) -> Self {
        items.into_iter().fold(Self::EMPTY, Self::with)
    }
}

impl std::fmt::Debug for Set {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Actor(pub u32);

/// Branch 0 is `MAIN`. Every other branch is a proposal.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Branch(pub u8);

pub const MAIN: Branch = Branch(0);

/// The intent key of the undo spec: `(author, intent)`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Key {
    pub author: Actor,
    pub intent: u32,
}

/// The `k`-th character of the insert `op`. Characters of different ops
/// compare through `History::char_key`, never by this derived order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct CharId {
    pub op: Ix,
    pub k: usize,
}

/// The smallest thing a reviewer can decide on: one character of an insert,
/// one target of a delete, a move, or a control op.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Piece {
    pub op: Ix,
    pub k: usize,
}

/// A tree node: reserved, or named by the move that created it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Node {
    Root,
    Trash,
    Of(Ix),
}

/// The graph an op belongs to. `Text(None)` is a document older than the
/// history. `Text(Some(m))` is the document that the move `m` created.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Dag {
    Text(Option<Ix>),
    Tree,
    Repo,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Kind {
    // Primary ops.
    Insert {
        pos: usize,
        text: String,
    },
    Delete {
        pos: usize,
        len: usize,
    },
    /// `child: None` creates a node, named by this op.
    Move {
        child: Option<Node>,
        parent: Node,
        name: String,
    },
    // Control ops.
    Undo {
        key: Key,
    },
    Revert {
        targets: Set,
    },
    /// C1: cancels these pieces wherever it is visible.
    Decline {
        pieces: Vec<Piece>,
    },
    // Repository ops.
    Receipt(Receipt),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Receipt {
    pub source: Branch,
    pub adopts: Adopts,
    /// r1 only: `(generated op on MAIN, the proposal op it rewrites)`.
    pub generated: Vec<(Ix, Ix)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Adopts {
    /// The adopted ops one by one (r1's `reused`, r2's `adopted`).
    Listed(Set),
    /// The source branch's part of the closure of a frontier.
    Frontier(Set),
}

/// C3: which proposal op an op on `MAIN` copies.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Link {
    pub source: Ix,
    /// Insert: the offset in the source's text at which the copy starts.
    pub from: usize,
}

/// One signed op, without its derived data.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Op {
    /// The op ID, as far as the semantics use it: a unique number that
    /// breaks ties and says nothing about creation order.
    pub id: u64,
    pub author: Actor,
    pub intent: u32,
    pub branch: Branch,
    pub dag: Dag,
    /// Own-DAG parents. They need not be an antichain.
    pub parents: Set,
    /// Dependencies that never order replay.
    pub auth: Set,
    pub kind: Kind,
    pub link: Option<Link>,
}

impl Op {
    pub fn key(&self) -> Key {
        Key {
            author: self.author,
            intent: self.intent,
        }
    }

    pub fn is_primary(&self) -> bool {
        matches!(
            self.kind,
            Kind::Insert { .. } | Kind::Delete { .. } | Kind::Move { .. }
        )
    }

    pub fn is_control(&self) -> bool {
        matches!(
            self.kind,
            Kind::Undo { .. } | Kind::Revert { .. } | Kind::Decline { .. }
        )
    }

    pub fn is_receipt(&self) -> bool {
        matches!(self.kind, Kind::Receipt(_))
    }

    /// The text of an insert. Empty for any other op.
    pub fn text(&self) -> &str {
        match &self.kind {
            Kind::Insert { text, .. } => text,
            _ => "",
        }
    }
}
