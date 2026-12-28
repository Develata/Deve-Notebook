//! Build a signed transcript alongside the system under test.
use crate::{delivery::*, epoch::*, replay::Hot, *};
use Kind::*;

#[derive(Clone)]
pub struct Trace {
    pub log: Vec<Op>,
    pub replica: Replica,
}
impl Trace {
    pub fn new(rule: Rule) -> Self {
        Self {
            log: vec![],
            replica: Replica {
                rule,
                ..Replica::default()
            },
        }
    }
    pub fn h(&self) -> &Hot {
        self.replica.hot.as_ref().unwrap()
    }
    pub fn offer(&mut self, o: Op) -> Reply {
        let i = self.log.len();
        self.log.push(o);
        self.replica.receive(i, o.into())
    }
    pub fn push(&mut self, o: Op) -> Id {
        let i = self.log.len();
        assert_eq!(self.offer(o), Reply::New(State::Applied), "at {i}: {o:?}");
        i
    }
    pub fn main(&self) -> Set {
        self.replica.with(|s| s == State::Applied)
    }
    pub fn compare(&mut self) {
        let valid = self.replica.valid();
        assert_eq!(
            self.main(),
            judge::eligible(&self.log, valid, self.replica.epoch.cut, self.replica.rule)
        );
        let want = judge::observe(
            &self.log,
            valid,
            self.main(),
            self.replica
                .with(|s| matches!(s, State::Held | State::Pending | State::Parked)),
        );
        assert_eq!(self.replica.read().unwrap(), want);
        if self.replica.rule == Rule::Main {
            // Drop late events even from the judge's insertion tree. The
            // projection over all admitted rows must still agree.
            let mut fresh = judge::observe(&self.log, self.main(), self.main(), want.waiting);
            fresh.late = valid & !self.main();
            assert_eq!(want, fresh);
        }
    }
    pub fn components(&mut self, f: Set) -> Set {
        let heads = self.h().heads(f);
        let mut evidence = bit(self.push(Op::new(Anchor(heads, None), heads).v2()));
        if self.replica.rule == Rule::Ledger {
            return evidence;
        }
        for w in ids(self.h().members(f)) {
            evidence |= bit(self.push(Op::new(Barrier, heads).by(w as u8, 0)));
        }
        self.replica.archive = self.replica.inventory();
        evidence |= bit(self.push(Op::new(Receipt, heads).by(ARCHIVIST, 0)));
        evidence
    }
    pub fn seal(&mut self) -> Id {
        let cut = self.main();
        let horizon = self.replica.epoch.cut;
        let evidence = self.components(cut);
        let mut m = Op::new(Seal { cut, horizon }, evidence).by(0, 0);
        if self.replica.rule == Rule::Ledger {
            m.votes = self.h().members(cut)
        }
        self.push(m)
    }
    pub fn reclaim(&mut self) {
        self.compare();
        self.replica.online = true;
        self.replica.archive = self.replica.inventory();
        assert!(self.replica.compact(0));
        self.replica.online = false;
        self.compare();
    }
}
