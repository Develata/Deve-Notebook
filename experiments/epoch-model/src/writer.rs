//! Control state outside the edit DAG. Each mutating method models a
//! single durable transaction. A candidate number indexes immutable bytes.
use crate::{
    epoch::{Fault, Rule, eligible},
    replay::Hot,
    *,
};

#[derive(Default, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Owner {
    pub issued: BTreeMap<Option<Id>, Id>,
    pub forks: Set,
    pub retired: Set,
    pub uncertain: bool,
}
impl Owner {
    pub fn issue(&mut self, previous: Option<Id>, round: Id) -> Option<Id> {
        if self.uncertain || self.retired & bit(round) != 0 || self.forks != 0 {
            return None;
        }
        Some(*self.issued.entry(previous).or_insert(round))
    }
    pub fn retire(&mut self, round: Id) -> bool {
        if self.uncertain || self.issued.values().any(|&r| r == round) {
            return false;
        }
        self.retired |= bit(round);
        true
    }
    pub fn learn(&mut self, previous: Option<Id>, round: Id) {
        let known = *self.issued.entry(previous).or_insert(round);
        if known != round {
            self.forks |= bit(round) | bit(known)
        }
    }
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Writer {
    pub shown: Set,
    pub committed: Set,
    pub outbox: Set,
    pub composing: bool,
    pub floor: Set,
    pub round: Option<Id>,
    pub uncertain: bool,
}
impl Writer {
    // Pre-publication messages are disjoint from displayed or ACKed work.
    // In particular an ordinary anchor cannot be exempted retroactively.
    pub fn can_vote(&self, h: &Hot, private: Set, f: Set, rule: Rule) -> bool {
        let shown = self.shown | self.committed;
        f & !h.all == 0
            && h.close(f) == f
            && shown & private == 0
            && shown & !f == 0
            && private & !eligible(h, f, rule, Fault::None) == 0
            && ids(private).all(|i| {
                let o = h.rows[&i].op;
                match o.kind {
                    Kind::Anchor(v, None) => v == h.heads(f),
                    Kind::Receipt | Kind::Barrier => o.deps() == h.heads(f),
                    _ => false,
                }
            })
    }
    pub fn prepare(&mut self, owner: &Owner, id: Id, f: Set) -> bool {
        if self.uncertain
            || self.composing
            || self.outbox != 0
            || (self.shown | self.committed | self.floor) & !f != 0
            || owner.forks != 0
            || owner.retired & bit(id) != 0
            || self
                .round
                .is_some_and(|r| r != id && owner.retired & bit(r) == 0)
        {
            return false;
        }
        self.floor = f;
        self.round = Some(id);
        true
    }
    pub fn install(&mut self, id: Id) -> bool {
        if self.round != Some(id) {
            return false;
        }
        self.round = None;
        true
    }
    // Check at enqueue, also on another window's delayed callback.
    pub fn enqueue(&mut self, h: &Hot, rule: Rule, i: Id) -> bool {
        if self.uncertain
            || (self.floor | bit(i)) & !h.all != 0
            || self.floor & bit(i) != 0
            || eligible(h, self.floor, rule, Fault::None) & bit(i) == 0
        {
            return false;
        }
        self.outbox |= bit(i);
        true
    }
    // The server must filter even if its own signing key has no vote.
    pub fn display(&mut self, h: &Hot, rule: Rule, subscription: Option<Id>, v: Set) -> bool {
        if self.uncertain
            || subscription != self.round
            || (self.floor | self.shown) & !v != 0
            || v & !h.all != 0
            || h.close(v) != v
            || v & !eligible(h, self.floor, rule, Fault::None) != 0
        {
            return false;
        }
        self.shown = v;
        true
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Request {
    pub key: u8,
    pub id: u8,
    pub digest: u8,
    pub ops: Set,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ack {
    Waiting,
    Committed,
    Rejected,
    Forgotten,
}
impl Writer {
    pub fn settle(
        &mut self,
        entry: Request,
        returned: Request,
        ack: Ack,
        recovery_durable: bool,
    ) -> bool {
        if entry != returned || entry.ops & !self.outbox != 0 {
            return false;
        }
        match ack {
            Ack::Committed => self.committed |= entry.ops,
            Ack::Rejected if recovery_durable => (),
            _ => return false,
        }
        self.outbox &= !entry.ops;
        true
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Rejoin<'a> {
    Exact(Id),
    Review {
        source: Id,
        base: &'a str,
        end: &'a str,
    },
    Waiting(Id),
}

pub fn rejoin<'a>(i: Id, complete: bool, snapshots: Option<(&'a str, &'a str)>) -> Rejoin<'a> {
    if complete {
        Rejoin::Exact(i)
    } else if let Some((base, end)) = snapshots {
        Rejoin::Review {
            source: i,
            base,
            end,
        }
    } else {
        Rejoin::Waiting(i)
    }
}
