//! What signed facts say about a review: status, approvers and the dispute
//! detector (DESIGN.md §5.1). Nothing here reads a ghost.

use crate::judge::{Fault, History};
use crate::op::{Actor, CharId, Ix, Kind, MAIN, Piece, Set};
use crate::rights;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Design {
    /// Control: approver-generated ops with a source map (`bd9c99359`).
    R1,
    /// Control: reuse only, with decline edits under the receipt's intent
    /// (`ffba41f8a`).
    R2,
    /// `Decline` of whole ops. For less than an op, the reviewer's own
    /// deletes.
    C1,
    /// `Decline` of pieces: character ranges and single targets.
    C1Ranges,
    /// The same with the uncover rule (`closing::uncovered`).
    C1Guarded,
    /// Ordinary edits, each decline under its own intent.
    C2,
    /// Linked copies on `MAIN`.
    C3,
    /// One intent per part, declined by v1 `Undo`. For less than an intent,
    /// C2's edits.
    C4,
}

impl Design {
    pub const CANDIDATES: [Self; 6] = [
        Self::C1,
        Self::C1Ranges,
        Self::C1Guarded,
        Self::C2,
        Self::C3,
        Self::C4,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::R1 => "r1",
            Self::R2 => "r2",
            Self::C1 => "C1",
            Self::C1Ranges => "C1r",
            Self::C1Guarded => "C1ru",
            Self::C2 => "C2",
            Self::C3 => "C3",
            Self::C4 => "C4",
        }
    }

    /// r1 and r2 name no detector. A dispute there is silent.
    pub fn has_detectors(self) -> bool {
        !matches!(self, Self::R1 | Self::R2)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Declined(Vec<Actor>),
    Adopted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approvers {
    pub who: Vec<Actor>,
    /// No single approving op showed the piece as it is now.
    pub joint: bool,
}

#[derive(Clone, Copy)]
pub struct Review<'a> {
    pub h: &'a History,
    pub design: Design,
}

impl Review<'_> {
    pub fn pieces(&self, op: Ix) -> impl Iterator<Item = Piece> + use<> {
        (0..self.h.size(op)).map(move |k| Piece { op, k })
    }

    // ---- Declines (DESIGN.md §3) ----

    /// Whether the op `d` declines `p`, whatever its state.
    pub fn declines(&self, d: Ix, p: Piece) -> bool {
        match self.design {
            Design::R1 | Design::C3 => false,
            Design::C1 | Design::C1Ranges | Design::C1Guarded => match &self.h.op(d).kind {
                Kind::Decline { pieces } => pieces.contains(&p),
                Kind::Revert { targets } => targets.has(p.op) && self.is_others(d, p.op),
                _ => false,
            },
            Design::R2 | Design::C2 => self.edit_declines(d, p),
            Design::C4 => self.undo_declines(d, p) || self.edit_declines(d, p),
        }
    }

    /// Whether `d` stands on a proposal where someone else wrote `i`. C1
    /// refuses a control op by a v1 `Revert` that lists it there.
    fn is_others(&self, d: Ix, i: Ix) -> bool {
        let (d, i) = (self.h.op(d), self.h.op(i));
        d.branch != MAIN && d.branch == i.branch && d.author != i.author
    }

    /// C2's form: a delete or a move, on the proposal, of what someone else
    /// wrote there.
    fn edit_declines(&self, d: Ix, p: Piece) -> bool {
        self.h.refused_by(d).has(p.op)
            && match &self.h.op(d).kind {
                Kind::Delete { .. } => {
                    let mut targets = self.h.targets(d).iter();
                    targets.any(|c| (c.op, c.k) == (p.op, p.k))
                }
                _ => true,
            }
    }

    /// C4's form: an `Undo`, on the proposal, of someone else's intent.
    fn undo_declines(&self, d: Ix, p: Piece) -> bool {
        let op = self.h.op(d);
        match op.kind {
            Kind::Undo { key } => {
                op.branch != MAIN && key.author != op.author && self.h.covers(d).has(p.op)
            }
            _ => false,
        }
    }

    /// The live declines of `p` in `view`.
    pub fn live_declines(&self, p: Piece, view: Set) -> Set {
        let declines = view.filter(|d| self.declines(d, p));
        if declines.is_empty() {
            return declines;
        }
        let state = self.h.state(view);
        declines
            .filter(|d| state.effective.has(d) || self.h.op(d).is_primary() && !state.undone.has(d))
    }

    /// Whether a live decline in `view` refuses `p`.
    pub fn is_declined_in(&self, p: Piece, view: Set) -> bool {
        !self.live_declines(p, view).is_empty()
    }

    // ---- What stands for a proposal op on `MAIN` ----

    /// C3: the ops of `v` that hold a copy of `p`.
    pub fn copies(&self, p: Piece, v: Set) -> Set {
        if !self.h.has_copies() {
            return Set::EMPTY;
        }
        let holds = |o: Ix| match &self.h.op(o).kind {
            Kind::Insert { .. } => {
                let source = CharId { op: p.op, k: p.k };
                self.h.chars(o).any(|c| self.h.origin_of(c) == source)
            }
            Kind::Delete { .. } => {
                let target = self.h.targets(p.op)[p.k];
                let mut targets = self.h.targets(o).iter();
                targets.any(|&c| c == target || self.h.origin_of(c) == target)
            }
            _ => true,
        };
        v.filter(|o| self.h.op(o).link.is_some_and(|l| l.source == p.op) && holds(o))
    }

    /// r1: the generated ops of `v` that stand for the op `source`.
    pub fn stand_ins(&self, source: Ix, v: Set) -> Set {
        let mut found = Set::EMPTY;
        for r in self.h.receipts(v).iter() {
            if let Kind::Receipt(receipt) = &self.h.op(r).kind {
                let of = receipt.generated.iter().filter(|(_, s)| *s == source);
                found |= of.map(|(op, _)| *op).collect();
            }
        }
        found
    }

    /// Whether `p` has its effect on `MAIN` at `v`.
    pub fn acts(&self, p: Piece, v: Set) -> bool {
        let view = self.h.view(v, MAIN);
        let state = self.h.state(view);
        let in_force = |o: Ix| {
            view.has(o)
                && if self.h.op(o).is_control() {
                    state.effective.has(o)
                } else {
                    !state.undone.has(o)
                }
        };
        if self.h.has_copies() {
            return self.copies(p, v).iter().any(in_force);
        }
        in_force(p.op) && self.live_declines(p, view).is_empty()
            || self.stand_ins(p.op, v).iter().any(in_force)
    }

    /// Whether an undo that is no decline of `p` covers it in `view`.
    pub fn is_withdrawn(&self, p: Piece, view: Set) -> bool {
        let undos = self.h.state(view).effective.iter();
        let mut undos = undos.filter(|&u| !self.declines(u, p));
        undos.any(|u| self.h.covers_in(u, view).has(p.op))
    }

    /// Whether an undo or a withdrawal, and not a decline, explains why `p`
    /// does not act at `v`.
    pub fn is_undone(&self, p: Piece, v: Set) -> bool {
        if self.h.has_copies() && self.copies(p, v).is_empty() {
            // Withdrawn on the proposal, or an undo of what was not copied.
            let view = self.h.view(v, self.h.op(p.op).branch);
            let reached = self.h.reach(p.op).iter();
            let mut pieces = reached.flat_map(|o| self.pieces(o));
            return if self.h.op(p.op).is_control() {
                !pieces.any(|q| self.acts(q, v))
            } else {
                self.is_withdrawn(p, view)
            };
        }
        let view = self.h.view(v, MAIN);
        let state = self.h.state(view);
        let undos = state.effective.filter(|u| !self.declines(u, p));
        let stands = (self.stand_ins(p.op, v) | self.copies(p, v)).with(p.op) & view;
        let undone = |o: Ix| {
            if self.h.op(o).is_control() {
                !state.effective.has(o)
            } else {
                undos.iter().any(|u| self.h.covers_in(u, view).has(o))
            }
        };
        !stands.is_empty() && stands.iter().all(undone)
    }

    pub fn status(&self, p: Piece, v: Set) -> Status {
        if !(self.stand_ins(p.op, v) | self.copies(p, v)).is_empty() {
            return Status::Adopted;
        }
        let receipts = self.h.receipts(v);
        let adopting = receipts.filter(|r| self.h.adopted(r).has(p.op));
        if adopting.is_empty() {
            return Status::Pending;
        }
        if self.h.has_copies() {
            return Status::Declined(self.authors(adopting));
        }
        let live = self.live_declines(p, self.h.view(v, MAIN));
        if live.is_empty() {
            Status::Adopted
        } else {
            Status::Declined(self.authors(live))
        }
    }

    fn authors(&self, ops: Set) -> Vec<Actor> {
        let mut who: Vec<Actor> = ops.iter().map(|i| self.h.op(i).author).collect();
        who.sort_unstable();
        who.dedup();
        who
    }

    // ---- Approving ops ----

    /// The approving ops of `v`: receipts, copies, and what the `ADOPT` rule
    /// or the uncover rule names.
    pub fn approving(&self, v: Set) -> Set {
        v.filter(|z| {
            let op = self.h.op(z);
            op.is_receipt()
                || op.link.is_some()
                || op.is_control() && rights::restores(self.h, op, self.covers(z))
                || !self.h.uncovers(z).is_empty()
        })
    }

    fn covers(&self, z: Ix) -> Set {
        match self.h.op(z).kind {
            Kind::Undo { .. } => self.h.covers(z),
            _ => Set::EMPTY,
        }
    }

    /// `Z(z)`: `z`, and in C3 what its command wrote before it.
    pub fn batch(&self, z: Ix) -> Set {
        if !self.h.has_copies() {
            return Set::one(z);
        }
        let key = self.h.op(z).key();
        self.h.past_plus(z).filter(|o| self.h.op(o).key() == key)
    }

    pub fn keeps(&self, z: Ix, p: Piece) -> bool {
        self.acts(p, self.h.past_plus(z))
    }

    pub fn refuses(&self, z: Ix, p: Piece) -> bool {
        matches!(self.status(p, self.h.past_plus(z)), Status::Declined(_))
    }

    /// Whether the control op `o` was signed to hide `p`: an `Undo` that
    /// covers it, a `Decline`, or a `Revert` of it or of something that shows
    /// it.
    fn hides(&self, o: Ix, p: Piece) -> bool {
        match &self.h.op(o).kind {
            Kind::Undo { .. } => self.h.covers(o).has(p.op),
            Kind::Decline { pieces } => pieces.contains(&p),
            Kind::Revert { targets } => {
                targets.has(p.op) || targets.iter().any(|t| self.shows(t, p))
            }
            _ => false,
        }
    }

    /// Whether the control op `o` cancels something that hides `p`: a
    /// `Revert` of it, or an `Undo` of a decline edit.
    fn shows(&self, o: Ix, p: Piece) -> bool {
        match &self.h.op(o).kind {
            Kind::Undo { .. } => self.h.covers(o).iter().any(|d| self.declines(d, p)),
            Kind::Revert { targets } => targets.iter().any(|t| self.hides(t, p)),
            // Only in the form that `Fault::DeclinesOfControlOps` admits.
            Kind::Decline { pieces } => pieces.iter().any(|q| self.hides(q.op, p)),
            _ => false,
        }
    }

    /// Whether the approving op `z` *releases* `p`.
    pub fn releases(&self, z: Ix, p: Piece) -> bool {
        if self.h.has_copies() {
            return !self.copies(p, self.batch(z)).is_empty();
        }
        let new = match &self.h.op(z).kind {
            Kind::Receipt(receipt) => {
                let rewrites = |&(_, source): &(Ix, Ix)| source == p.op;
                if receipt.generated.iter().any(rewrites) {
                    return true;
                }
                self.newly_adopted(z)
            }
            _ => Set::one(z),
        };
        let uncovers = |&c: &CharId| (c.op, c.k) == (p.op, p.k);
        new.has(p.op)
            || new.iter().any(|o| self.shows(o, p))
            || self.h.uncovers(z).iter().any(uncovers)
    }

    /// What the receipt `z` adopts that its signer did not see on `MAIN`.
    pub fn newly_adopted(&self, z: Ix) -> Set {
        self.h.adopted(z) - self.h.view(self.h.past(z), MAIN)
    }

    /// The approvers of a piece that acts at `v`.
    pub fn approvers(&self, p: Piece, v: Set) -> Approvers {
        if self.h.has_fault(Fault::ReceiptAuthorApproves) {
            let adopting = self.h.receipts(v).filter(|r| self.h.adopted(r).has(p.op));
            let who = self.authors(adopting);
            return Approvers { who, joint: false };
        }
        let approving = self.approving(v);
        let releasing = approving.filter(|z| self.releases(z, p));
        let refused_later = |z: Ix| {
            let later = approving.filter(|o| self.h.past(o).has(z));
            later.iter().any(|o| self.refuses(o, p))
        };
        let single = releasing.filter(|z| self.keeps(z, p) && !refused_later(z));
        let joint = single.is_empty();
        let who = self.authors(if joint { releasing } else { single });
        Approvers { who, joint }
    }

    // ---- The dispute detector ----

    /// `M(p, v)`: the newest approving ops that decide on `p`.
    pub fn deciding(&self, p: Piece, v: Set) -> Set {
        let decides = |z| self.keeps(z, p) || self.refuses(z, p);
        self.h.heads(self.approving(v).filter(decides))
    }

    /// The dispute detector.
    pub fn disputed(&self, p: Piece, v: Set) -> bool {
        if !self.design.has_detectors() {
            return false;
        }
        let deciding = self.deciding(p, v);
        let kept = deciding.iter().any(|z| self.keeps(z, p));
        let refused = deciding.iter().any(|z| self.refuses(z, p));
        let refused = refused && !self.h.has_fault(Fault::RefusalsIgnored);
        kept && refused || !kept && self.acts(p, v)
    }
}
