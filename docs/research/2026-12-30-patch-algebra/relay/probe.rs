#![forbid(unsafe_code)]
mod atomic;
mod barriers;
mod cases;
mod frontier;
mod graph;
mod replay;
mod signed;

use graph::Graph;
use signed::*;

impl Graph {
    fn open(&mut self, roots: &[Id]) -> Id {
        let base = roots.iter().copied().collect();
        let salt = self.order.len().try_into().unwrap();
        self.add(Packet::sign(0, Entry::Fork { base, salt }))
            .unwrap()
    }

    fn key(&mut self, line: impl Into<Line>, actor: u8, caps: u8) -> Id {
        // The same enrolled device signs on behalf of distinct authors.
        self.add(Packet::sign(
            0,
            Entry::Grant(Grant {
                line: line.into(),
                actor,
                device: 7,
                caps,
            }),
        ))
        .unwrap()
    }

    fn request(
        &self,
        grant: Id,
        dest: &[Id],
        source: &[Id],
        evidence: &[Id],
        action: Action,
    ) -> Packet {
        let Entry::Grant(g) = self.packets[&grant].entry else {
            panic!("grant expected")
        };
        let step = Step {
            rule: self.policy(),
            actor: g.actor,
            line: g.line,
            nonce: self.order.len().try_into().unwrap(),
            grant,
            dest: dest.iter().copied().collect(),
            source: source.iter().copied().collect(),
            evidence: evidence.iter().copied().collect(),
            actions: vec![action],
        };
        Packet::sign(g.device, Entry::Step(step))
    }

    fn write(&mut self, grant: Id, dest: &[Id], action: Action) -> Id {
        self.add(self.request(grant, dest, &[], &[], action))
            .unwrap()
    }

    fn take(&mut self, grant: Id, dest: &[Id], src: &[Id]) -> Id {
        self.add(self.request(grant, dest, src, &[], Action::Import))
            .unwrap()
    }

    fn reject(&mut self, p: Packet, why: &str) {
        let counts = |g: &Self| (g.nodes.len(), g.packets.len(), g.order.len());
        let start = counts(self);
        assert_eq!(self.add(p), Err(why));
        assert_eq!(counts(self), start);
    }

    fn deny(&mut self, grant: Id, dest: &[Id], src: &[Id]) {
        self.reject(
            self.request(grant, dest, src, &[], Action::Import),
            "rights",
        );
    }
}

fn main() {
    for rule in [
        Policy::CrossOnly,
        Policy::FreshControl,
        Policy::EveryControl,
    ] {
        cases::increment(rule);
    }
    cases::prefix();
    cases::width();
    cases::diamond(Policy::EveryControl);
    cases::diamond(Policy::FreshControl);
    cases::returning();
    barriers::run();
    atomic::run();
}
