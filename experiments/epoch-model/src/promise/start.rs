//! A cold image has no hot rows, cached closures, grant pointers,
//! positions, tombstones, original frames or first signatures of C.
use super::*;
use crate::delivery::{Frame, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Payload {
    Primary(u8),
    Undo(u8, u8),
    Revert(Set),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fact {
    parents: Set,
    auth: Set,
    version: u8,
    author: u8,
    payload: Payload,
    rank: Option<u8>,
}

impl Fact {
    fn capture(o: Op) -> Self {
        Self {
            parents: o.parents,
            rank: o.rank,
            auth: o.auth,
            version: o.version,
            author: o.author,
            payload: match o.kind {
                Ins(..) | Del(..) => Payload::Primary(o.intent),
                Undo(a, k) => Payload::Undo(a, k),
                Revert(t) => Payload::Revert(t),
                _ => unreachable!(),
            },
        }
    }

    fn load(self, h: &mut Hot, i: Id) -> Result<(), Error> {
        // These are trusted index inputs, never re-signed or exported.
        let (kind, key) = match self.payload {
            Payload::Primary(k) => (Ins(0, ""), k),
            Payload::Undo(a, k) => (Undo(a, k), 0),
            Payload::Revert(t) => (Revert(t), 0),
        };
        let mut op = Op::new(kind, self.parents)
            .with(self.auth)
            .by(self.author, key);
        op.version = self.version;
        op.rank = self.rank;
        match self.payload {
            Payload::Primary(_) => h.frozen_primary(i, op),
            _ => h.add(i, op),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Image {
    facts: BTreeMap<Id, Fact>,
    cells: Vec<(Char, char)>,
    names: BTreeMap<Id, View>,
}

impl Image {
    fn capture(h: &Hot, w: Set, c: Set) -> Self {
        Self {
            facts: ids(c).map(|i| (i, Fact::capture(h.rows[&i].op))).collect(),
            cells: h.view(c).text.into_iter().map(|(i, v, _)| (i, v)).collect(),
            names: manual::saved(h, w, c),
        }
    }

    fn load(&self, all: Set, frames: &BTreeMap<Id, Frame>) -> Option<Hot> {
        let mut h = Hot {
            saved: self.names.clone(),
            ..Hot::default()
        };
        let chain: Vec<_> = self
            .cells
            .iter()
            .map(|&(i, v)| (i, v, self.facts[&i.0].author))
            .collect();
        h.chain(&chain);
        // Interleave the other DAGs. Even an interior text fact may
        // depend on a grant that depends in turn on earlier text.
        for i in ids(all) {
            if let Some(fact) = self.facts.get(&i) {
                fact.load(&mut h, i).ok()?;
            } else {
                let f = frames.get(&i)?;
                if f.sig == 0 {
                    return None;
                }
                h.add(i, f.op).ok()?;
            }
        }
        Some(h)
    }
}

/// Equality with the committed image models authentication. IDs bind
/// bodies, and this token can be created only by the serialized issuer.
#[derive(Clone, Debug)]
pub struct Decision {
    image: Image,
    previous: Option<Id>,
    asked: Set,
    blocked: Set,
    epoch: Epoch,
    pub(crate) record: Op,
}

impl Decision {
    /// The issuer supplies an isolated projection at the exact union W.
    /// Roster, issue and retirement are checked in the protocol product.
    pub fn issue(r: &Replica, id: Id, asked: Set) -> Option<Self> {
        let h = r.hot.as_ref()?;
        let w = h.all;
        if r.rule != Rule::Promise
            || r.fork != 0
            || w >= bit(id)
            || r.states.contains_key(&id)
            || !complete(h, asked)
        {
            return None;
        }
        let c = manual::latest(h, r.epoch.horizon, asked)?;
        Some(Self {
            image: Image::capture(h, w, c),
            previous: r.epoch.last,
            asked,
            blocked: h.revoked(w),
            epoch: Epoch {
                last: Some(id),
                cut: w,
                horizon: c,
                stable: c,
            },
            record: Op::new(Seal { cut: c, horizon: c }, h.heads(w)).by(0, 0),
        })
    }

    pub fn text_cut(&self) -> Set {
        self.epoch.horizon
    }

    fn matches(&self, r: &Replica) -> bool {
        r.rule == Rule::Promise
            && r.fork == 0
            && r.epoch.last == self.previous
            && r.promise.is_some_and(|p| {
                p.asked == self.asked
                    && p.report & !self.epoch.cut == 0
                    && self.blocked & !p.blocked == 0
            })
    }

    /// The signed inventory can release a waiting input even if the
    /// agreed start will be smaller. The old installed floor still holds.
    pub fn cover(&self, r: &mut Replica) -> bool {
        if !self.matches(r) {
            return false;
        }
        r.promise.as_mut().unwrap().covered = self.epoch.cut;
        r.retry();
        true
    }

    fn publish(&self, r: &mut Replica) -> Option<()> {
        let id = self.epoch.last?;
        let h = r.hot.as_mut()?;
        if r.states.contains_key(&id) || h.heads(self.epoch.cut) != self.record.deps() {
            return None;
        }
        h.add(id, self.record).ok()?;
        r.local.insert(id, self.record.into());
        r.states.insert(id, State::Applied);
        r.epoch = self.epoch;
        r.promise = None;
        r.retry();
        Some(())
    }

    pub fn install(&self, r: &mut Replica, prune: bool) -> Option<()> {
        let h = r.hot.as_ref()?;
        let w = self.epoch.cut;
        if !self.matches(r)
            || w & !h.all != 0
            // Recheck actual tail inputs. Equal pixels cannot detect an
            // old writer that bypassed the promise and undid the start.
            || ids(h.all & !w).any(|i| unsafe_at(h, self.text_cut(), self.blocked, h.rows[&i].op))
            || self.image != Image::capture(h, w, self.text_cut())
        {
            return None;
        }
        let mut next = r.clone();
        if prune {
            next.local.retain(|&i, _| self.text_cut() & bit(i) == 0);
            let new = self.image.load(h.all, &next.local)?;
            if new.observe(new.all, 0) != h.observe(h.all, 0) {
                return None;
            }
            next.hot = Some(new);
        }
        self.publish(&mut next)?;
        *r = next;
        Some(())
    }

    pub fn join(&self, tip: Id, frames: &BTreeMap<Id, Frame>) -> Option<Replica> {
        if self.epoch.last != Some(tip) {
            return None;
        }
        let w = self.epoch.cut;
        let mut r = Replica {
            rule: Rule::Promise,
            hot: Some(self.image.load(w, frames)?),
            states: ids(w).map(|i| (i, State::Applied)).collect(),
            local: ids(w & !self.text_cut()).map(|i| (i, frames[&i])).collect(),
            ..Replica::default()
        };
        self.publish(&mut r)?;
        Some(r)
    }
}

#[cfg(test)]
mod omissions;
