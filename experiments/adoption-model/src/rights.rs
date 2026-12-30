//! Capabilities (DESIGN.md §4). Signers and grants are not modelled: a
//! `Rights` table says what each actor holds on each branch.

use crate::judge::{Fault, History};
use crate::op::{Actor, Branch, Kind, MAIN, Op, Set};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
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

/// Facts fixed at admission. Only the first two determine a control's rights
/// on MAIN. The receipt uses the third without changing v1 undo reach.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Control {
    pub level: Caps,
    pub guarded: bool,
    pub(crate) external: bool,
}

pub(crate) fn control(h: &History, op: &Op, covers: Set) -> Control {
    let proposal = op.branch != MAIN;
    let foreign = |i| h.op(i).branch != op.branch;
    match &op.kind {
        Kind::Undo { key } => Control {
            level: if key.author == op.author {
                Caps::UNDO_OWN
            } else {
                Caps::UNDO_ANY
            },
            guarded: proposal || covers.iter().any(|t| !h.refused_by(t).is_empty()),
            external: covers.iter().any(foreign),
        },
        Kind::Revert { targets } => Control {
            level: highest_edge(h, op.author, *targets),
            guarded: proposal || targets.iter().any(|t| h.control(t).guarded),
            external: targets.iter().any(|t| foreign(t) || h.control(t).external),
        },
        // Declines can only mask primaries on their own proposal.
        Kind::Decline { .. } => Control {
            level: Caps::UNDO_ANY,
            guarded: true,
            external: false,
        },
        _ => Control::default(),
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
pub(crate) fn needs(h: &History, op: &Op, adopted: Set, control: Control) -> Caps {
    // Adoption preserves each op's original branch, even on a later receipt.
    let reaching = |adopted: Set| {
        let controls = adopted.filter(|c| h.control(c).external);
        highest_edge(h, op.author, controls)
    };
    if let Some(link) = op.link {
        return Caps::ADOPT.and(reaching(Set::one(link.source)));
    }
    match &op.kind {
        Kind::Insert { .. } | Kind::Delete { .. } => Caps::TEXT,
        Kind::Move { .. } => Caps::TREE,
        Kind::Undo { .. } | Kind::Revert { .. } | Kind::Decline { .. } => {
            if op.branch == MAIN && control.guarded && !h.has_fault(Fault::RestoreWithoutAdopt) {
                control.level.and(Caps::ADOPT)
            } else {
                control.level
            }
        }
        Kind::Receipt(_) => Caps::ADOPT.and(reaching(adopted)),
    }
}
