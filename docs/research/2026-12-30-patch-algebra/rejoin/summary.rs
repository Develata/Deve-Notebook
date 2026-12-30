//! One admitted history. A Set indexes its immutable slots, never delivery positions.
//! The first slot names the whole decision. Only whole-event cuts reach the cache.
use crate::grouped::{Event, Study};
use adoption_model::op::{Ix, Piece, Set};
use adoption_model::review::Status;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub known: Set,
    pub deciding: Set,
    pub releasing: Set,
    pub eligible: Set,
}

impl Record {
    // Neither record knows the other's order. A missing ID can be displaced
    // only if the side omitting it already knows that ID.
    pub fn join(self, rhs: Self) -> Self {
        let retain = |a: Set, b: Set| (a & b) | (a - rhs.known) | (b - self.known);
        Self {
            known: self.known | rhs.known,
            deciding: retain(self.deciding, rhs.deciding),
            releasing: self.releasing | rhs.releasing,
            eligible: retain(self.eligible, rhs.eligible),
        }
    }

    pub fn attribution(self, active: bool) -> (Set, bool) {
        if !active {
            (Set::EMPTY, false)
        } else if self.eligible.is_empty() {
            assert!(!self.releasing.is_empty());
            (self.releasing, true)
        } else {
            (self.eligible, false)
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Facts {
    keep: Set,
    refuse: Set,
    release: Set,
}

fn first(s: Set) -> Ix {
    s.iter().next().unwrap()
}

impl Facts {
    // A grouped approval sees all siblings in one post-state, never an intermediate cut.
    pub fn new(s: &Study, p: Piece) -> Self {
        let mut rows = Self::default();
        let r = s.review();
        let approving = r.approving(s.h.all());
        for e in &s.events {
            if !e.parts.meets(approving) {
                continue;
            }
            let z = first(e.parts);
            if r.acts(p, e.after()) {
                rows.keep = rows.keep.with(z);
            }
            if matches!(r.status(p, e.after()), Status::Declined(_)) {
                rows.refuse = rows.refuse.with(z);
            }
            if e.parts.iter().any(|i| r.releases(i, p)) {
                rows.release = rows.release.with(z);
            }
        }
        assert!(!rows.keep.meets(rows.refuse));
        rows
    }

    // Ground truth from all old releasers and all later refusals, including nonmaximal ones.
    pub fn scan(self, s: &Study, v: Set) -> Record {
        assert!(s.whole(v) && s.h.is_version(v));
        let previous = |subset: Set| subset.iter().fold(Set::EMPTY, |old, i| old | s.h.past(i));
        let votes = v & (self.keep | self.refuse);
        let releasing = v & self.release;
        Record {
            known: v,
            deciding: votes - previous(votes),
            releasing,
            eligible: (releasing & self.keep) - previous(v & self.refuse),
        }
    }

    // Append to a replica that may already contain approvals concurrent
    // with the incoming event. Only its own past can be superseded.
    fn append(self, old: Record, e: Event) -> Record {
        assert!(e.before.within(old.known) && !e.parts.meets(old.known));
        let z = first(e.parts);
        let mut out = old;
        out.known |= e.parts;
        if self.keep.has(z) || self.refuse.has(z) {
            out.deciding = (out.deciding - e.before).with(z);
        }
        if self.release.has(z) {
            out.releasing = out.releasing.with(z);
            if self.keep.has(z) {
                out.eligible = out.eligible.with(z);
            }
        }
        if self.refuse.has(z) {
            out.eligible = out.eligible - e.before;
        }
        out
    }

    pub fn dispute(self, row: Record, active: bool) -> bool {
        let keep = self.keep.meets(row.deciding);
        (keep && self.refuse.meets(row.deciding)) || (!keep && active)
    }
}

pub fn all_versions(s: &Study, pieces: &[Piece]) -> (usize, usize, usize) {
    let mut steps = 0;
    let mut versions = vec![Set::EMPTY];
    for e in &s.events {
        for j in 0..versions.len() {
            let v = versions[j];
            if e.before.within(v) {
                versions.push(v | e.parts);
            }
        }
    }
    let flat = s.events.iter().all(|e| e.parts.len() == 1);
    let r = s.review();
    for &p in pieces {
        let f = Facts::new(s, p);
        let mut rows = std::collections::BTreeMap::new();
        for &v in &versions {
            let row = f.scan(s, v);
            let active = r.acts(p, v);
            let dispute = f.dispute(row, active);
            assert_eq!(dispute, s.disputed(p, v));
            if flat {
                assert_eq!(dispute, r.disputed(p, v));
                assert_eq!(row.deciding, r.deciding(p, v));
                if active {
                    let (sources, joint) = row.attribution(true);
                    let mut actors: Vec<_> = sources.iter().map(|i| s.h.op(i).author).collect();
                    actors.sort_unstable();
                    actors.dedup();
                    let oracle = r.approvers(p, v);
                    assert_eq!(actors, oracle.who);
                    assert_eq!(joint, oracle.joint);
                }
            }
            assert!(rows.insert(v, row).is_none());
        }
        for &a in rows.values() {
            for &e in &s.events {
                if !e.parts.meets(a.known) && e.before.within(a.known) {
                    assert_eq!(f.append(a, e), rows[&(a.known | e.parts)]);
                    steps += 1;
                }
            }
            for &b in rows.values() {
                let combined = a.join(b);
                assert_eq!(combined, rows[&(a.known | b.known)]);
                let bad = |r: Record| r.releasing - r.eligible;
                assert_eq!(bad(combined), bad(a) | bad(b));
            }
        }
    }
    let n = versions.len();
    (n, n * n * pieces.len(), steps)
}
