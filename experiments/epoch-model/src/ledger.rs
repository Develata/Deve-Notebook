//! Draft 2. A book is a corpus of intrinsic candidates, never the set
//! displayed at a replica. Only signed edges can contribute to validation.
pub mod kept;
pub mod rounds;
use crate::{Kind::*, replay::Hot, *};

type Letters = Vec<(Char, char, u8)>;

#[derive(Clone, Debug)]
pub enum Record {
    Ask {
        heads: Set,
    },
    Promise(Id),
    Cut {
        ask: Id,
        heads: Set,
        digest: Letters,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Body(Error),
    Authority,
    Open,
    Busy,
    Start,
    MissingVotes,
    Digest,
    BelowStart,
    Ambiguous,
}

#[derive(Clone, Default)]
pub struct Book {
    pub hot: Hot,
    pub log: Vec<Op>,
    records: BTreeMap<Id, Record>,
    rights: Set,
    servers: Set,
    order: Vec<u8>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub open: Set,
    pub void: Set,
    pub advances: Set,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Display {
    pub admitted: Set,
    pub waiting: Set,
    pub late: Set,
    pub missing: Set,
}

impl Book {
    pub fn ranked(order: Vec<u8>) -> Self {
        assert!(order.len() <= 128);
        let mut seen = 0;
        for &id in &order {
            let b = bit(id.into());
            assert_eq!(seen & b, 0);
            seen |= b;
        }
        Self {
            order,
            ..Self::default()
        }
    }

    pub fn all(&self) -> Set {
        self.hot.all
    }

    pub fn text(&self, v: Set) -> Set {
        self.hot.in_dag(v, Dag::Text)
    }

    pub fn heads(&self, c: Set) -> Set {
        ids(c).fold(c, |s, i| s & !self.hot.rows[&i].replay)
    }

    fn expand(&self, v: Set, heads: Set) -> Result<Set, Refusal> {
        if heads & !self.text(v) != 0 || self.heads(heads) != heads {
            return Err(Refusal::Start);
        }
        Ok(ids(heads).fold(heads, |s, i| s | self.hot.rows[&i].replay))
    }

    fn past(&self, i: Id) -> Set {
        self.hot.rows[&i].ledger
    }

    fn requested(&self, a: Id) -> Set {
        let Record::Ask { heads } = self.records[&a] else {
            unreachable!()
        };
        self.expand(self.past(a), heads).unwrap()
    }

    fn start(&self, i: Id) -> Set {
        let Seal { horizon, .. } = self.log[i].kind else {
            unreachable!()
        };
        horizon
    }

    fn promises(&self, v: Set, a: Id) -> Set {
        select(
            v,
            |i| matches!(self.records.get(&i), Some(Record::Promise(b)) if *b == a),
        )
    }

    // Each replacing ask closes every still-open request in its own past.
    // Reconstruct the direct replacements even through later cancellations.
    fn replaced(&self, a: Id) -> Set {
        let v = self.past(a);
        let mut open = 0;
        for i in ids(v) {
            match self.records.get(&i) {
                Some(Record::Ask { .. }) => open = (open & !self.past(i)) | bit(i),
                Some(Record::Cut { ask, .. }) => open &= !bit(*ask),
                _ => (),
            }
        }
        open
    }

    pub fn outcome(&self, v: Set) -> Outcome {
        let mut out = Outcome::default();
        for i in ids(v) {
            match self.records.get(&i) {
                Some(Record::Ask { .. }) => out.open = (out.open & !self.past(i)) | bit(i),
                Some(Record::Cut { ask, .. }) => {
                    out.open &= !bit(*ask);
                    let old = self.replaced(*ask);
                    if old != 0 {
                        out.void |= select(
                            v & !self.past(i),
                            |j| matches!(self.records.get(&j), Some(Record::Cut {ask, ..}) if old & bit(*ask) != 0),
                        );
                    }
                    if self.start(i) != 0 {
                        out.advances |= bit(i);
                    }
                }
                _ => (),
            }
        }
        out.advances &= !out.void;
        out
    }

    /// A fork or a surviving child of a void start has no draft answer.
    /// Refusal here is diagnostic, not a tie-break or a proposed protocol.
    pub fn floor(&self, v: Set) -> Result<Set, Refusal> {
        let o = self.outcome(v);
        let mut seen = 0;
        let mut base = 0;
        for i in ids(o.advances) {
            let retroactive = self.past(i) & o.void & !self.outcome(self.past(i)).void;
            if seen & !self.past(i) != 0 || retroactive != 0 {
                return Err(Refusal::Ambiguous);
            }
            seen |= bit(i);
            base = self.start(i);
        }
        Ok(base)
    }

    fn fits(&self, i: Id, c: Set) -> bool {
        let r = &self.hot.rows[&i];
        c & !r.replay == 0 && r.reach & c == 0
    }

    // A safe set is an initial segment in ANY topological order.
    pub fn greatest(&self, v: Set, x: Set) -> Result<Set, Refusal> {
        let base = self.floor(v)?;
        let text = self.text(v);
        let mut c = 0;
        let mut best = None;
        for next in ids(text).map(Some).chain([None]) {
            if base & !c == 0 && ids(text & !c).all(|i| self.fits(i, c)) {
                best = Some(c);
            }
            let Some(i) = next else { break };
            if bit(i) & x == 0 || self.log[i].proposal {
                break;
            }
            c |= bit(i);
        }
        best.ok_or(Refusal::Start)
    }

    fn check(&self, v: Set, g: Id, key: u8, r: &Record) -> Result<Set, Refusal> {
        use Refusal::*;
        let open = self.outcome(v).open;
        let members = self.hot.members(v);
        let base = self.floor(v)?;
        match *r {
            Record::Ask { heads } => {
                if self.rights & bit(g) == 0 {
                    return Err(Authority);
                }
                if ids(open).any(|i| members & bit(self.log[i].signer.into()) != 0) {
                    return Err(Open);
                }
                let c = self.expand(v, heads)?;
                if c == base || self.greatest(v, c)? != c {
                    return Err(Start);
                }
            }
            Record::Promise(a) => {
                if open & bit(a) == 0 {
                    return Err(Open);
                }
                if ids(open & !bit(a))
                    .any(|b| ids(self.promises(v, b)).any(|p| self.log[p].signer == key))
                {
                    return Err(Busy);
                }
            }
            Record::Cut {
                ask,
                heads,
                ref digest,
            } => {
                if open & bit(ask) == 0 {
                    return Err(Open);
                }
                if self.log[ask].signer != key || self.rights & bit(g) == 0 {
                    return Err(Authority);
                }
                let c = self.expand(v, heads)?;
                if self.hot.view(c).text != *digest {
                    return Err(Digest);
                }
                if c == base {
                    return Ok(0);
                }
                let voted =
                    ids(self.promises(v, ask)).fold(0, |s, p| s | bit(self.log[p].signer.into()));
                if members & !voted != 0 {
                    return Err(MissingVotes);
                }
                if self.greatest(v, self.requested(ask))? != c {
                    return Err(Start);
                }
                return Ok(c);
            }
        }
        Ok(0)
    }

    fn index(&mut self, mut op: Op, base: Set) -> Result<Id, Refusal> {
        let i = self.log.len();
        assert!(i < 128);
        if !self.order.is_empty() {
            op.rank = Some(self.order[i]);
        }
        self.hot.at_start(i, op, base).map_err(Refusal::Body)?;
        self.log.push(op);
        Ok(i)
    }

    pub fn grant(&mut self, key: u8, cut: bool, deps: Set) -> Id {
        let g = self.add(Op::new(Grant(key, true), deps).v2()).unwrap();
        if cut {
            self.rights |= bit(g);
        }
        g
    }

    pub fn server(&mut self, key: u8) -> Id {
        let g = self.grant(key, false, 0);
        self.servers |= bit(g);
        g
    }

    // Admission of grants is timeless. Only the transport has a clock.
    pub fn live(&self, v: Set, key: u8, ended: Set) -> bool {
        ids(v & !self.hot.revoked(v) & !ended)
            .any(|i| matches!(self.log[i].kind, Grant(k, _) if k == key))
    }

    pub fn add(&mut self, op: Op) -> Result<Id, Refusal> {
        if op.grant.is_some_and(|g| self.servers & bit(g) != 0)
            && !matches!(op.kind, Undo(a,_) if a == op.author)
        {
            return Err(Refusal::Authority);
        }
        if matches!(op.kind, Seal { .. } | Barrier | Receipt | Adopt(_)) {
            return Err(Refusal::Authority);
        }
        if op.deps() & !self.all() != 0 {
            return Err(Refusal::Body(Error::Dependency));
        }
        let v = self.hot.close(op.deps());
        let base = if op.dag == Dag::Text {
            self.floor(v)?
        } else {
            0
        };
        if base != 0 {
            let replay = ids(op.parents).fold(op.parents, |s, i| s | self.hot.rows[&i].replay);
            if base & !replay != 0 || matches!(op.kind, Revert(t) if t & base != 0) {
                return Err(Refusal::BelowStart);
            }
        }
        self.index(op, base)
    }

    /// The three projected repository kinds let the old text judge read
    /// these edges. No archive, epoch validator or detached votes run.
    pub fn sign(&mut self, g: Id, deps: Set, r: Record) -> Result<Id, Refusal> {
        if deps & !self.all() != 0 || self.hot.close(deps) & bit(g) == 0 {
            return Err(Refusal::Authority);
        }
        let Grant(key, _) = self.log[g].kind else {
            return Err(Refusal::Authority);
        };
        let v = self.hot.close(deps);
        let advance = self.check(v, g, key, &r)?;
        let kind = match r {
            Record::Ask { .. } => Barrier,
            Record::Promise(_) => Receipt,
            Record::Cut { .. } => Seal {
                cut: 0,
                horizon: advance,
            },
        };
        let op = Op::new(kind, self.hot.heads(v)).by(key, 0).under(g);
        let i = self.index(op, 0)?;
        self.records.insert(i, r);
        Ok(i)
    }

    pub fn ask(&mut self, g: Id, v: Set, c: Set) -> Result<Id, Refusal> {
        self.sign(
            g,
            v,
            Record::Ask {
                heads: self.heads(c),
            },
        )
    }

    pub fn end(&mut self, g: Id, v: Set, ask: Id, c: Set) -> Result<Id, Refusal> {
        self.sign(
            g,
            v,
            Record::Cut {
                ask,
                heads: self.heads(c),
                digest: self.hot.view(c).text,
            },
        )
    }

    // Delivery input includes bodies kept aside. Stage the whole closure
    // before publication. A strict admitted-only receiver is tested apart.
    pub fn display(&self, have: Set, key: u8) -> Result<Display, Refusal> {
        let v = select(have, |i| self.past(i) & !have == 0);
        self.floor(v)?;
        let o = self.outcome(v);
        let held = select(o.open, |a| {
            self.log[a].signer != key && ids(self.promises(v, a)).any(|p| self.log[p].signer == key)
        });
        let mut d = Display {
            missing: have & !v,
            ..Display::default()
        };
        for i in ids(v) {
            let past = self.past(i);
            let text = self.log[i].dag == Dag::Text;
            if past & d.late != 0
                || (text
                    && ids(o.advances)
                        .any(|j| self.past(j) & bit(i) == 0 && !self.fits(i, self.start(j))))
            {
                d.late |= bit(i);
            } else if past & d.waiting != 0
                || (text
                    && ids(held).any(|a| {
                        !ids(self.promises(v, a))
                            .any(|p| self.log[p].signer == key && self.past(p) & bit(i) != 0)
                            && !self.fits(i, self.requested(a))
                    }))
            {
                d.waiting |= bit(i);
            } else {
                d.admitted |= bit(i);
            }
        }
        Ok(d)
    }
}
