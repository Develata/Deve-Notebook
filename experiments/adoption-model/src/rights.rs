//! Capabilities (DESIGN.md §4). Signers and grants are not modelled: a
//! `Rights` table says what each actor holds on each branch.

use crate::judge::{Fault, History};
use crate::op::{Actor, Branch, Kind, MAIN, Op, Set};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Caps(pub u8);

impl Caps {
    pub const NONE: Self = Self(0);
    pub const TEXT: Self = Self(1);
    pub const TREE: Self = Self(2);
    pub const UNDO_OWN: Self = Self(4);
    pub const UNDO_ANY: Self = Self(8);
    pub const ADOPT: Self = Self(16);
    pub const ALL: Self = Self(31);

    pub const fn and(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether holding `self` satisfies `need`. `UNDO_ANY` implies
    /// `UNDO_OWN` (undo spec V3).
    pub fn covers(self, need: Self) -> bool {
        let held = if self.0 & Self::UNDO_ANY.0 != 0 {
            self.and(Self::UNDO_OWN)
        } else {
            self
        };
        need.0 & !held.0 == 0
    }

    /// The higher of two undo levels: `NONE < UNDO_OWN < UNDO_ANY`.
    fn higher(self, other: Self) -> Self {
        Self(self.0.max(other.0))
    }
}

pub type Rights = fn(Actor, Branch) -> Caps;

/// Every actor may do everything: for histories that are not about rights.
pub fn everything(_: Actor, _: Branch) -> Caps {
    Caps::ALL
}

/// The undo level of a control op, fixed by its past (undo spec V3).
pub(crate) fn level(h: &History, op: &Op) -> Caps {
    match &op.kind {
        Kind::Undo { key } if key.author == op.author => Caps::UNDO_OWN,
        Kind::Undo { .. } => Caps::UNDO_ANY,
        Kind::Revert { targets } => highest_edge(h, op.author, *targets),
        Kind::Decline { .. } => Caps::UNDO_ANY,
        _ => Caps::NONE,
    }
}

/// `edge(a, t)` is `t`'s own level if `a` wrote it, and `UNDO_ANY` otherwise.
fn highest_edge(h: &History, author: Actor, targets: Set) -> Caps {
    targets.iter().fold(Caps::NONE, |high, t| {
        high.higher(if h.op(t).author == author {
            h.level(t)
        } else {
            Caps::UNDO_ANY
        })
    })
}

/// What `op` needs on its own branch.
pub(crate) fn needs(h: &History, op: &Op, adopted: Set, covers: Set) -> Caps {
    // `E` of DESIGN.md §4: the level of the adopted control ops that reach
    // outside the proposal.
    let reaching = |adopted: Set, source: Branch| {
        let outside = |c| h.reach(c).iter().any(|o| h.op(o).branch != source);
        let controls = adopted.filter(|c| h.op(c).is_control() && outside(c));
        highest_edge(h, op.author, controls)
    };
    if let Some(link) = op.link {
        let source = h.op(link.source).branch;
        return Caps::ADOPT.and(reaching(Set::one(link.source), source));
    }
    match &op.kind {
        Kind::Insert { .. } | Kind::Delete { .. } => Caps::TEXT,
        Kind::Move { .. } => Caps::TREE,
        Kind::Undo { .. } | Kind::Revert { .. } | Kind::Decline { .. } => {
            let adopt = if restores(h, op, covers) && !h.has_fault(Fault::RestoreWithoutAdopt) {
                Caps::ADOPT
            } else {
                Caps::NONE
            };
            level(h, op).and(adopt)
        }
        Kind::Receipt(receipt) => Caps::ADOPT.and(reaching(adopted, receipt.source)),
    }
}

/// The `ADOPT` rule of DESIGN.md §3: on `MAIN`, a `Revert` of a control op
/// from a proposal, or an `Undo` that covers a decline edit.
pub(crate) fn restores(h: &History, op: &Op, covers: Set) -> bool {
    op.branch == MAIN
        && match &op.kind {
            Kind::Undo { .. } => covers.iter().any(|t| !h.refused_by(t).is_empty()),
            Kind::Revert { targets } => targets.iter().any(|t| h.op(t).branch != MAIN),
            _ => false,
        }
}
