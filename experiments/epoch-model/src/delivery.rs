//! Replica-local originals and B5 delivery. Admission and current
//! eligibility are distinct. An archive is never an input to validity.
use crate::{replay::Hot, *};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Applied,
    Late,
    Parked,
    Pending,
    Held,
    Rejected(Error),
}
use State::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    New(State),
    Duplicate(State),
    BadCopy,
    UnknownRules,
    Malformed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub op: Op,
    pub sig: u8,
}
impl From<Op> for Frame {
    fn from(op: Op) -> Self {
        Self { op, sig: 1 }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Archive {
    pub frames: BTreeMap<Id, Frame>,
    pub side: BTreeMap<Id, State>,
    pub authorized: bool,
}
impl Archive {
    pub fn covers(&self, old: &Archive) -> bool {
        self.authorized
            && old
                .frames
                .iter()
                .all(|(i, f)| self.frames.get(i) == Some(f))
            && old.side.iter().all(|(i, s)| self.side.get(i) == Some(s))
    }
}
#[derive(Clone, Debug)]
pub struct Replica {
    pub local: BTreeMap<Id, Frame>,
    pub archive: Archive,
    pub online: bool,
    pub version: u8,
    pub hot: Option<Hot>,
    pub states: BTreeMap<Id, State>,
    pub limited: Set,
    pub fork: Set,
    pub rule: epoch::Rule,
    pub promise: Option<promise::Promise>,
    pub epoch: epoch::Epoch,
    pub fault: epoch::Fault,
}
impl Default for Replica {
    fn default() -> Self {
        Self {
            local: BTreeMap::new(),
            archive: Archive::default(),
            online: true,
            version: 2,
            hot: Some(Hot::default()),
            states: BTreeMap::new(),
            limited: 0,
            fork: 0,
            rule: epoch::Rule::Unsealed,
            promise: None,
            epoch: epoch::Epoch::default(),
            fault: epoch::Fault::None,
        }
    }
}
impl Replica {
    pub fn with(&self, f: impl Fn(State) -> bool) -> Set {
        self.states
            .iter()
            .filter(|(_, s)| f(**s))
            .fold(0, |a, (&i, _)| a | bit(i))
    }
    pub fn valid(&self) -> Set {
        self.with(|s| matches!(s, Applied | Late))
    }
    pub fn inventory(&self) -> Archive {
        let mut all = self.archive.clone();
        all.frames.extend(self.local.clone());
        all.side = self
            .states
            .iter()
            .filter(|(_, s)| **s != Applied)
            .map(|(&i, &s)| (i, s))
            .collect();
        all.authorized = true;
        all
    }
    pub fn fetch(&self, i: Id) -> Option<Frame> {
        self.local
            .get(&i)
            .or_else(|| {
                if self.online {
                    self.archive.frames.get(&i)
                } else {
                    None
                }
            })
            .copied()
    }
    pub fn receipted(&self, s: Set) -> bool {
        self.archive.authorized
            && ids(s).all(|i| {
                self.local
                    .get(&i)
                    .is_some_and(|f| self.archive.frames.get(&i) == Some(f))
            })
    }
    pub fn evict_c0(&mut self, s: Set) -> bool {
        if s == 0 || s & !self.valid() != 0 || !self.receipted(s) {
            return false;
        }
        self.local.retain(|i, _| bit(*i) & s == 0);
        self.hot = None;
        true
    }
    pub fn restore(&mut self) -> bool {
        if self.hot.is_some() {
            return true;
        }
        let mut h = Hot::default();
        for i in ids(self.valid()) {
            let Some(f) = self.fetch(i) else { return false };
            h.add(i, f.op).unwrap();
        }
        self.hot = Some(h);
        true
    }
    pub fn read(&mut self) -> Option<Obs> {
        if self.fork != 0 || !self.restore() {
            return None;
        }
        Some(self.hot.as_ref().unwrap().observe(
            self.with(|s| s == Applied),
            self.with(|s| matches!(s, Pending | Parked | Held)),
        ))
    }
    pub fn receive(&mut self, i: Id, f: Frame) -> Reply {
        use Kind::*;
        let op = f.op;
        if op.version > self.version || (self.rule == epoch::Rule::Main && op.version > 1) {
            return Reply::UnknownRules;
        }
        if op.version == 0
            || (op.version == 1
                && matches!(
                    op.kind,
                    Seal { .. } | Receipt | Barrier | Adopt(_) | Anchor(_, Some(_))
                ))
            || op.parents & op.auth != 0
            || matches!(op.kind, Ins(_, "") | Del(_, 0) | Revert(0))
        {
            return Reply::Malformed;
        }
        if f.sig == 0 {
            return Reply::BadCopy;
        }
        if let Some(s) = self.states.get(&i) {
            return Reply::Duplicate(*s);
        }
        self.local.insert(i, f);
        self.states.insert(i, Parked);
        self.retry();
        Reply::New(self.states[&i])
    }
    pub fn retry(&mut self) {
        // Topological ID allocation makes one pass enough after each arrival.
        for i in ids(self.with(|s| matches!(s, Parked | Pending | Held))) {
            if self.fork != 0 {
                break;
            }
            let op = self.local[&i].op;
            let deps = op.deps();
            let new = if deps & self.with(|s| matches!(s, Rejected(_))) != 0 {
                Rejected(Error::Dependency)
            } else if deps & self.with(|s| s == Held) != 0 {
                Held
            } else if deps & !self.valid() != 0 {
                Parked
            } else if !self.restore() {
                Pending
            } else {
                let h = self.hot.as_mut().unwrap();
                if matches!(op.kind, Kind::Seal { .. }) {
                    let previous = epoch::Epoch::preceding(h, h.close(deps));
                    let mut next = h.clone();
                    match next
                        .add(i, op)
                        .and_then(|()| previous.advance(&next, i, self.rule, self.fault))
                    {
                        Ok(_) if previous.last != self.epoch.last => {
                            let sibling = ids(h.all)
                                .find(|j| {
                                    matches!(h.rows[j].op.kind, Kind::Seal { .. })
                                        && epoch::Epoch::preceding(h, h.rows[j].ledger).last
                                            == previous.last
                                })
                                .unwrap();
                            self.fork = bit(sibling) | bit(i);
                            Parked
                        }
                        Ok(e) => {
                            self.epoch = e;
                            *h = next;
                            Applied
                        }
                        Err(e) => Rejected(e),
                    }
                } else if match self.rule {
                    epoch::Rule::Manual => manual::needs_recovery(h, self.epoch, op),
                    epoch::Rule::Promise => promise::wait(h, self.epoch, self.promise, i, op),
                    _ => false,
                } {
                    // Keep the submitted copy. Its old position may be
                    // unverifiable, so do not report validated Late.
                    Pending
                } else if self.limited & bit(i) != 0 {
                    match h.clone().add(i, op) {
                        Ok(()) => Held,
                        Err(e) => Rejected(e),
                    }
                } else {
                    match h.add(i, op) {
                        Ok(()) => Applied,
                        Err(e) => Rejected(e),
                    }
                }
            };
            self.states.insert(i, new);
        }
        self.classify();
    }
}

// Deliberately weak meaning of forget, outside equivalence. A tombstone
// records loss of this archive's original. Existing remote copies survive.
#[derive(Default)]
pub struct Forget {
    pub owner: bool,
    pub same_repo: bool,
    pub authorized: Set,
    pub gone: Set,
}
impl Forget {
    pub fn release(&mut self, a: &mut Archive, s: Set, pinned: Set) -> bool {
        if !self.owner
            || !self.same_repo
            || s == 0
            || s & (!self.authorized | pinned) != 0
            || ids(s).any(|i| !a.frames.contains_key(&i) || a.side.contains_key(&i))
        {
            return false;
        }
        self.gone |= s;
        a.frames.retain(|&i, _| s & bit(i) == 0);
        true
    }
}
