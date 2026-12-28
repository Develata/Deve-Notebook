//! Compare a full-history arm with a freshly rebuilt manual start.
//! Only the driver and the independent judge have access to the transcript.
use crate::{delivery::*, epoch::Rule, manual::Decision, scenario::Trace, *};

#[derive(Clone)]
pub struct Pair {
    pub trace: Trace,
    pub full: Replica,
}

impl Default for Pair {
    fn default() -> Self {
        let trace = Trace::new(Rule::Manual);
        Self {
            full: trace.replica.clone(),
            trace,
        }
    }
}

impl Pair {
    pub fn compare(&mut self) {
        self.trace.compare();
        assert_eq!(self.full.states, self.trace.replica.states);
        assert_eq!(self.full.read(), self.trace.replica.read());
        let cut = self.full.epoch.horizon;
        for (&i, frame) in &self.full.local {
            let stored = self.trace.replica.fetch(i);
            if cut & bit(i) == 0 {
                assert_eq!(stored, Some(*frame));
            } else {
                assert_eq!(stored, None);
            }
        }
    }

    pub fn deliver(&mut self, i: Id) -> Reply {
        let frame = self.trace.log[i].into();
        let reply = self.full.receive(i, frame);
        assert_eq!(self.trace.replica.receive(i, frame), reply);
        self.compare();
        reply
    }

    pub fn offer(&mut self, o: Op) -> Reply {
        let i = self.trace.log.len();
        self.trace.log.push(o);
        self.deliver(i)
    }

    pub fn push(&mut self, o: Op) -> Id {
        let i = self.trace.log.len();
        assert_eq!(self.offer(o), Reply::New(State::Applied), "{i}: {o:?}");
        i
    }

    pub fn cut(&mut self, c: Set) -> Decision {
        let id = self.trace.log.len();
        let d = Decision::issue(&self.full, id, c).unwrap();
        let r = &mut self.trace.replica;
        assert!(d.install(r, true));
        assert!(d.install(&mut self.full, false));
        self.trace.log.push(r.local[&id].op);
        let mut fresh = d.join(id, &d.image, &r.local).unwrap();
        // A joining peer does not inherit local request or waiting tables.
        assert_eq!(fresh.hot, r.hot);
        assert_eq!(fresh.read().unwrap().waiting, 0);
        self.compare();
        d
    }
}
