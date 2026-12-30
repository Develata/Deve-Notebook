//! Two independent studies. Every reference outside a site names a signed body.
//! Typed fixture inputs, one slot per event, one fixed insert, no byte decoder.
use crate::grouped::{Pin, Study, key};
use crate::summary::{Facts, Record};
use adoption_model::op::{Actor, Branch, Dag, Ix, Kind, MAIN, Piece, Set};
use adoption_model::rights::Caps;
use adoption_model::scenarios::insert;
use deve_ledger::{op_id, public_key, sign_op, verify_op};
use std::collections::BTreeSet;

type Id = [u8; 32];
const DOC: Dag = Dag::Text(None);

#[derive(Clone, Copy)]
enum Step {
    Insert,
    Decline(Id),
    Cancel(Id),
    Take(Id),
}

#[derive(Clone)]
struct Input {
    actor: u8,
    line: u8,
    nonce: u8,
    grant: u8,
    bases: BTreeSet<Id>,
    step: Step,
}

#[derive(Clone)]
struct Packet(Input, [u8; 64]);

impl Input {
    fn body(&self) -> Vec<u8> {
        let mut bytes = b"\0\0offline/one-repo/one-doc/1".to_vec();
        bytes.extend([self.actor, self.line, self.nonce, self.grant]);
        bytes.push(self.bases.len().try_into().unwrap());
        bytes.extend(self.bases.iter().flatten().copied());
        let (tag, reference) = match self.step {
            Step::Insert => (0, None),
            Step::Decline(x) => (1, Some(x)),
            Step::Cancel(x) => (2, Some(x)),
            Step::Take(x) => (3, Some(x)),
        };
        bytes.push(tag);
        bytes.extend(reference.into_iter().flatten());
        bytes
    }
}

// Public fixture keys only. A grant number selects one capability profile
// for this actor and line. Never sum two profiles.
fn signed(actor: u8, line: u8, nonce: u8, grant: u8, bases: &[Id], step: Step) -> Packet {
    let input = Input {
        actor,
        line,
        nonce,
        grant,
        bases: bases.iter().copied().collect(),
        step,
    };
    let sig = sign_op(&[actor; 32], &input.body());
    Packet(input, sig)
}

struct Site {
    s: Study,
    ids: Vec<Id>,
    cuts: Vec<Pin>,
}

impl Site {
    fn empty() -> Self {
        Self {
            s: Study::new(),
            ids: Vec::new(),
            cuts: Vec::new(),
        }
    }

    fn index(&self, id: Id) -> Result<Ix, &'static str> {
        self.ids.iter().position(|x| *x == id).ok_or("missing")
    }

    fn base(&self, input: &Input) -> Result<Pin, &'static str> {
        let line = Branch(input.line);
        let mut known = Set::EMPTY;
        for &id in &input.bases {
            let at = self.cuts[self.index(id)?];
            if at.line != MAIN {
                return if input.bases.len() == 1 && line == at.line {
                    Ok(at)
                } else {
                    Err("line")
                };
            }
            known |= at.known;
        }
        let main = self.s.main(known);
        Ok(if line == MAIN { main } else { main.fork(line) })
    }

    fn add(&mut self, Packet(input, sig): &Packet) -> Result<Id, &'static str> {
        let bytes = input.body();
        verify_op(&bytes, &public_key(&[input.actor; 32]), sig).map_err(|_| "signature")?;
        let id = op_id(&bytes).0;
        if self.ids.contains(&id) {
            return Ok(id);
        }
        let grant = match input.grant {
            0 => Caps::TEXT,
            1 => Caps::ADOPT,
            2 => Caps::UNDO_ANY,
            3 => Caps::ADOPT.and(Caps::UNDO_ANY),
            4 => Caps::ADOPT.and(Caps::UNDO_OWN),
            _ => return Err("grant"),
        };
        let at = self.base(input)?;
        let author = key(Actor(input.actor.into()), input.nonce.into());
        let applied = match input.step {
            Step::Take(source) => {
                let pin = self.cuts[self.index(source)?];
                self.s.join(at, pin, author, grant)
            }
            other => {
                let op = match other {
                    Step::Insert => insert(0, "仍"),
                    Step::Decline(x) => Kind::Decline {
                        pieces: vec![Piece {
                            op: self.index(x)?,
                            k: 0,
                        }],
                    },
                    Step::Cancel(u) => Kind::Revert {
                        targets: Set::one(self.index(u)?),
                    },
                    Step::Take(_) => unreachable!(),
                };
                self.s.write(at, author, grant, vec![(DOC, op)])
            }
        };
        let pin = applied.map_err(|_| "trial")?;
        self.cuts.push(pin);
        self.ids.push(id);
        assert_eq!(self.ids.len(), self.s.h.len());
        Ok(id)
    }

    fn replay(packets: &[&Packet]) -> Self {
        let mut site = Self::empty();
        for p in packets {
            let next = site.add(p).unwrap();
            assert_eq!(site.add(p), Ok(next));
        }
        site
    }

    fn row(&self) -> Record {
        let x = Piece { op: 0, k: 0 };
        Facts::new(&self.s, x).scan(&self.s, self.s.h.all())
    }

    fn align(&self, other: &Site) -> Record {
        let translate = |s: Set| {
            s.iter()
                .map(|i| other.index(self.ids[i]).unwrap())
                .collect()
        };
        let r = self.row();
        Record {
            known: translate(r.known),
            deciding: translate(r.deciding),
            eligible: translate(r.eligible),
            releasing: translate(r.releasing),
        }
    }

    fn picture(&self) -> String {
        self.s.h.string(&self.s.h.visible(self.s.tip().data, DOC))
    }
}

pub fn run(shared: bool) {
    use Step::{Cancel, Decline, Insert, Take};
    let p = signed(1, 1, 1, 0, &[], Insert);
    let mut seed = Site::empty();
    let x = seed.add(&p).unwrap();
    let no = signed(2, 1, 2, 2, &[x], Decline(x));
    let d = seed.add(&no).unwrap();
    let start = signed(2, 0, 3, 1, &[], Take(d));
    let base = seed.add(&start).unwrap();
    let u = signed(2, 2, 4, 2, &[base], Cancel(d));
    let v = if shared {
        u.clone()
    } else {
        signed(2, 3, 4, 2, &[base], Cancel(d))
    };
    let mut left = Site::replay(&[&p, &no, &start, &u]);
    let mut right = Site::replay(&[&p, &no, &start, &v]);
    let uid = left.ids[3];
    let vid = right.ids[3];
    assert_eq!(uid == vid, shared);
    let a = signed(2, 0, 5, 3, &[base], Take(uid));
    let b = signed(3, 0, 5, 3, &[base], Take(vid));
    for weak in [1, 2, 4] {
        assert_eq!(
            left.add(&signed(2, 0, 5, weak, &[base], Take(uid))),
            Err("trial")
        );
    }
    let aid = left.add(&a).unwrap();
    let bid = right.add(&b).unwrap();
    assert_ne!(aid, bid);
    assert_eq!(left.row(), right.row()); // local slot 4 means a different receipt
    assert_eq!(left.picture(), "仍");
    assert_eq!(right.picture(), "仍");
    let mut tampered = b.clone();
    tampered.0.bases.clear();
    assert_eq!(left.add(&tampered), Err("signature"));
    if !shared {
        assert_eq!(left.add(&b), Err("missing"));
        assert_eq!(right.add(&a), Err("missing"));
        assert_eq!((left.ids.len(), right.ids.len()), (5, 5));
    }
    let mut ab = Site::replay(&[&p, &no, &start, &u, &a, &v, &b]);
    let mut ba = Site::replay(&[&p, &no, &start, &v, &b, &u, &a]);
    assert_eq!(ab.ids.len(), if shared { 6 } else { 7 });
    assert_ne!(ab.ids, ba.ids);
    assert_ne!(left.row().join(right.row()), ab.row());
    assert_eq!(left.align(&ab).join(right.align(&ab)), ab.row());
    assert_eq!(ab.row().eligible.len(), 2);
    assert_eq!(ba.align(&ab), ab.row());
    let rollback = signed(2, 0, 6, 3, &[aid, bid], Cancel(uid));
    let stable = ab.add(&rollback).unwrap();
    assert_eq!(ba.add(&rollback), Ok(stable));
    assert_eq!(ba.align(&ab), ab.row());
    assert_eq!(ab.picture(), if shared { "" } else { "仍" });
    assert_eq!(ab.picture(), ba.picture());
    // A late copy of an approval is not a new approval.
    let observed = ab.row();
    assert_eq!(ab.add(&a), Ok(aid));
    assert_eq!(ab.row(), observed);
    assert_eq!(observed.join(right.align(&ab)), observed);
    println!(
        "signed sites shared={shared}, total={}, after={:?}",
        ab.ids.len(),
        ab.picture()
    );
}
