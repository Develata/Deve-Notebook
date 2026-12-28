//! Finite durability slice. The old root needs both segments. The new
//! root needs their checked replacement and the current tail. One atomic
//! transition per durable write, with arbitrary restart between writes.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Break {
    None,
    EarlySwitch,
    EarlyDelete,
    StaleSwitch,
    StaleBatch,
    LoseTail,
    WholeSegment,
    NoReceipt,
    ForgetFork,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Disk {
    pub round: u8,
    pub votes: u8,
    pub archived: bool,
    pub issued: bool,
    pub published: bool,
    pub written: bool,
    pub bad: bool,
    pub verified: bool,
    pub switched: bool,
    pub deleted: u8,
    pub fork: bool,
    pub pinned: bool,
    pub append: bool,
    pub linked: bool,
    pub mixed: bool,
}
impl Disk {
    pub fn crash(self, bug: Break) -> Self {
        // Only this record survives. No cached permission to delete survives.
        Self {
            fork: self.fork && bug != Break::ForgetFork,
            ..self
        }
    }
    pub fn boot(self) -> bool {
        if self.switched {
            self.verified && !self.bad && (!self.append || self.linked)
        } else {
            self.deleted == 0
        }
    }
    pub fn step(mut self, writers: u8, bug: Break) -> Option<Self> {
        let all = (1 << writers) - 1;
        let safe = !self.fork && !self.pinned;
        if self.round == 2 {
            return None;
        }
        if self.votes != all {
            return None;
        }
        if !self.archived && bug != Break::NoReceipt {
            self.archived = true
        } else if !self.issued {
            self.issued = true
        } else if !self.published {
            self.published = true
        } else if !self.written {
            self.written = true
        } else if !self.verified && bug != Break::EarlySwitch {
            if self.bad {
                return None;
            }
            self.verified = true
        } else if !self.switched {
            if !safe && bug != Break::StaleSwitch {
                return None;
            }
            if bug == Break::EarlyDelete {
                self.deleted = 1
            } else {
                self.switched = true;
                self.linked = self.append && bug != Break::LoseTail;
            }
        } else if self.deleted < 2 {
            if !safe && bug != Break::StaleBatch {
                return None;
            }
            if self.mixed && bug != Break::WholeSegment {
                return None;
            }
            self.deleted += 1
        } else {
            if !safe {
                return None;
            }
            self = Self {
                round: self.round + 1,
                ..Self::default()
            }
        }
        Some(self)
    }
    pub fn valid_step(self, next: Self) -> bool {
        next.boot()
            && (!next.switched || next.archived)
            && (!(self.fork || self.pinned)
                || (self.switched == next.switched && self.deleted == next.deleted))
            && (!self.mixed || self.deleted == next.deleted || next.round != self.round)
    }
}
#[derive(Default, Debug)]
pub struct Count {
    pub states: usize,
    pub steps: usize,
    pub crashes: usize,
    pub finished: usize,
}

pub fn explore(writers: u8) -> Count {
    use std::collections::HashSet;
    assert!((2..=3).contains(&writers));
    let mut seen = HashSet::new();
    let mut todo = vec![Disk::default()];
    let mut n = Count::default();
    while let Some(d) = todo.pop() {
        if !seen.insert(d) {
            continue;
        }
        n.states += 1;
        assert!(n.states <= 100_000);
        let recovered = d.crash(Break::None);
        assert_eq!(d, recovered);
        assert!(recovered.boot());
        n.crashes += 1;
        if d.round == 2 {
            n.finished += 1;
            continue;
        }
        let mut successors = vec![];
        for i in 0..writers {
            if d.votes & (1 << i) == 0 {
                successors.push(Disk {
                    votes: d.votes | (1 << i),
                    ..d
                })
            }
        }
        if let Some(next) = d.step(writers, Break::None) {
            successors.push(next)
        }
        // Fault-free quiet progress, even if a tail arrived during staging.
        if !d.bad && !d.fork && !d.pinned && !d.mixed {
            assert!(!successors.is_empty())
        }
        if d.published || d.round > 0 {
            successors.push(Disk { fork: true, ..d })
        }
        if !d.written {
            successors.push(Disk { bad: true, ..d })
        }
        if d.verified {
            successors.push(Disk { pinned: true, ..d });
            successors.push(Disk { mixed: true, ..d });
            successors.push(Disk {
                append: true,
                linked: d.switched,
                ..d
            });
        }
        for next in successors {
            assert!(d.valid_step(next), "{d:?} -> {next:?}");
            n.steps += 1;
            assert!(n.steps <= 1_000_000);
            if !seen.contains(&next) {
                todo.push(next)
            }
        }
    }
    assert!(n.finished > 0);
    n
}
