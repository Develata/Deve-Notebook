//! Finite histories. Sets index topological slots. ID and delivery order
//! can vary independently.
pub mod delivery;
pub mod durable;
pub mod epoch;
pub mod judge;
pub mod ledger;
pub mod manual;
pub mod promise;
pub mod replay;
pub mod scenario;
pub mod search;
pub mod writer;

use std::collections::BTreeMap;
pub type Id = usize;
pub type Set = u128;
pub type Char = (Id, usize);
pub const ROOT: Id = 128;
pub fn bit(i: Id) -> Set {
    1u128.checked_shl(i.try_into().unwrap()).unwrap()
}
pub fn ids(mut s: Set) -> impl Iterator<Item = Id> {
    std::iter::from_fn(move || {
        if s == 0 {
            return None;
        }
        let i = s.trailing_zeros() as Id;
        s &= s - 1;
        Some(i)
    })
}
pub fn select(s: Set, mut f: impl FnMut(Id) -> bool) -> Set {
    ids(s).filter(|i| f(*i)).fold(0, |a, i| a | bit(i))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dag {
    Text,
    Tree,
    Repo,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ins(usize, &'static str),
    Del(usize, usize),
    Move(Option<Id>, Id, &'static str),
    Undo(u8, u8),
    Revert(Set),
    Grant(u8, bool),
    Revoke(Id),
    Anchor(Set, Option<Id>),
    Adopt(Id),
    Barrier,
    Receipt,
    Seal { cut: Set, horizon: Set },
}
impl Kind {
    pub fn primary(self) -> bool {
        matches!(self, Self::Ins(..) | Self::Del(..) | Self::Move(..))
    }
    pub fn control(self) -> bool {
        matches!(self, Self::Undo(..) | Self::Revert(..))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Op {
    pub kind: Kind,
    // The raw ID's rank for tie breaking. Legacy fixtures use slot order.
    pub rank: Option<u8>,
    pub dag: Dag,
    pub parents: Set,
    pub auth: Set,
    pub author: u8,
    pub signer: u8,
    pub grant_author: Option<u8>,
    pub intent: u8,
    pub proposal: bool,
    pub version: u8,
    pub grant: Option<Id>,
    // Detached signatures, already checked against this exact proposal.
    pub votes: Set,
}
impl Op {
    pub fn new(kind: Kind, base: Set) -> Self {
        use Kind::*;
        let dag = match kind {
            Move(..) => Dag::Tree,
            Ins(..) | Del(..) | Undo(..) | Revert(..) => Dag::Text,
            _ => Dag::Repo,
        };
        let repo = dag == Dag::Repo;
        let version = if matches!(
            kind,
            Barrier | Receipt | Seal { .. } | Adopt(_) | Anchor(_, Some(_))
        ) {
            2
        } else {
            1
        };
        Self {
            kind,
            rank: None,
            dag,
            parents: if repo { 0 } else { base },
            auth: if repo { base } else { 0 },
            author: 1,
            signer: if matches!(kind, Grant(..) | Revoke(_)) {
                0
            } else {
                1
            },
            grant_author: if let Grant(w, _) = kind {
                Some(w)
            } else {
                None
            },
            intent: 1,
            proposal: false,
            version,
            grant: None,
            votes: 0,
        }
    }
    pub fn order(self, slot: Id) -> Id {
        self.rank.map_or(slot, Id::from)
    }
    pub fn by(mut self, a: u8, k: u8) -> Self {
        self.author = a;
        self.signer = a;
        self.intent = k;
        self
    }
    pub fn signed(mut self, w: u8) -> Self {
        self.signer = w;
        self
    }
    pub fn with(mut self, auth: Set) -> Self {
        self.auth = auth;
        self
    }
    pub fn tree(mut self) -> Self {
        self.dag = Dag::Tree;
        self
    }
    pub fn v2(mut self) -> Self {
        self.version = 2;
        self
    }
    pub fn proposal(mut self) -> Self {
        self.proposal = true;
        self
    }
    pub fn under(mut self, g: Id) -> Self {
        self.grant = Some(g);
        self
    }
    pub fn deps(self) -> Set {
        self.parents | self.auth
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Range,
    EmptyUndo,
    InvalidRevert,
    UnknownNode,
    Unauthorized,
    Version,
    Anchor,
    Branch,
    Dependency,
    Structure,
}
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct View {
    pub text: Vec<(Char, char, u8)>,
    pub tree: BTreeMap<Id, (Id, &'static str)>,
    pub controls: BTreeMap<Id, (u8, Set)>,
    pub undone: BTreeMap<Id, Set>,
}
impl View {
    pub fn string(&self) -> String {
        self.text.iter().map(|x| x.1).collect()
    }
}
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Obs {
    pub main: View,
    pub anchors: BTreeMap<Id, View>,
    pub late: Set,
    pub waiting: Set,
}
