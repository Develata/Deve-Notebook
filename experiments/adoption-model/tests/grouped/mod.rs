//! A bounded experiment. One published event has several independently
//! addressable controls. The old judge supplies the per-DAG effects and
//! D176 levels. Only this wrapper may decide which full cuts can be read.

use adoption_model::judge::{History, Reject};
use adoption_model::op::{Actor, Adopts, Branch, Dag, Key, Kind, MAIN, MAX_OPS, Op, Receipt, Set};
use adoption_model::review::{Design, Review};
use adoption_model::rights::{Caps, everything};
use std::collections::BTreeSet;

pub mod replay;
mod review;

/// Immutable pins built from MAIN, a fork of MAIN, or an earlier write on
/// that fork. Extra evidence need not be replayed on the fork.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pin {
    pub line: Branch,
    pub data: Set,
    pub known: Set,
}

impl Pin {
    pub fn fork(self, line: Branch) -> Self {
        assert_eq!(self.line, MAIN);
        assert_ne!(line, MAIN);
        Self { line, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    BrokenCut,
    WrongSource,
    BadBatch,
    Full,
    Judge(Reject),
    Rights,
    FirstShow,
}

#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub before: Set,
    pub data_before: Set,
    pub parts: Set,
    pub grant: Caps,
}

impl Event {
    pub fn after(self) -> Set {
        self.before | self.parts
    }
}

/// One author, one named capability set, one common basis. A slot is
/// represented by a distinct op ID in the old judge, never a new version.
#[derive(Clone)]
pub struct Study {
    pub h: History,
    pub events: Vec<Event>,
    /// Fixture metadata. The old judge's Move omits the node kind.
    pub documents: Set,
}

pub type Rows = Vec<(Dag, Kind)>;

impl Study {
    pub fn new() -> Self {
        Self {
            // Derive requirements first. Check the actual grant at the
            // event boundary below. Do not enable the op-wise C1ru check.
            h: History::new(everything),
            events: vec![],
            documents: Set::EMPTY,
        }
    }

    pub fn review(&self) -> Review<'_> {
        Review {
            h: &self.h,
            design: Design::C1Ranges,
        }
    }

    pub fn whole(&self, s: Set) -> bool {
        self.events
            .iter()
            .all(|e| !s.meets(e.parts) || e.parts.within(s))
    }

    /// The stored data basis spans all DAGs. Per-DAG parents alone
    /// cannot tell whether another document was part of that basis.
    pub fn closed_data(&self, data: Set) -> bool {
        self.whole(data)
            && self
                .events
                .iter()
                .all(|e| !data.meets(e.parts) || e.data_before.within(data))
    }

    pub fn main(&self, known: Set) -> Pin {
        assert!(known.within(self.h.all()) && self.h.is_version(known) && self.whole(known));
        Pin {
            line: MAIN,
            data: self.h.view(known, MAIN),
            known,
        }
    }

    pub fn tip(&self) -> Pin {
        self.main(self.h.all())
    }

    fn check(&self, pin: Pin) -> Result<(), Refusal> {
        let h = &self.h;
        if !pin.known.within(h.all())
            || !h.is_version(pin.known)
            || !self.whole(pin.known)
            || !self.closed_data(pin.data)
            || !pin.data.within(h.view(pin.known, pin.line))
            || pin.line == MAIN && pin.data != h.view(pin.known, MAIN)
            || pin.data.iter().any(|i| {
                !h.creating_move(i).within(self.documents)
                    || !(h.op(i).parents | h.creating_move(i)).within(pin.data)
            })
        {
            return Err(Refusal::BrokenCut);
        }
        Ok(())
    }

    /// A whole key can cover several DAGs. Emit siblings, each reading the
    /// *same* base, even when several keys belong to one DAG.
    pub fn undo(&self, at: Pin, keys: &[Key]) -> Rows {
        let mut rows = Vec::new();
        for &key in keys {
            let dags: BTreeSet<_> = self
                .h
                .keyed(at.data, key)
                .iter()
                .map(|i| self.h.op(i).dag)
                .collect();
            if dags.is_empty() {
                return vec![];
            }
            rows.extend(dags.into_iter().map(|d| (d, Kind::Undo { key })));
        }
        rows
    }

    pub fn cancel(&self, parts: Set) -> Rows {
        parts
            .iter()
            .map(|i| {
                (
                    self.h.op(i).dag,
                    Kind::Revert {
                        targets: Set::one(i),
                    },
                )
            })
            .collect()
    }

    /// Address within one stored undo decision, never all undos of a key.
    pub fn slots(&self, event: Set, key: Key) -> Set {
        assert!(self.events.iter().any(|e| e.parts == event));
        event.filter(|i| matches!(self.h.op(i).kind, Kind::Undo { key: k } if k == key))
    }

    pub fn write(&mut self, at: Pin, who: Key, grant: Caps, rows: Rows) -> Result<Pin, Refusal> {
        self.check(at)?;
        if rows.is_empty()
            || rows
                .iter()
                .any(|(d, k)| *d == Dag::Repo || matches!(k, Kind::Receipt(_)))
        {
            return Err(Refusal::BadBatch);
        }
        if rows.len() > 1
            && !rows
                .iter()
                .all(|(_, k)| matches!(k, Kind::Undo { .. } | Kind::Revert { .. }))
        {
            return Err(Refusal::BadBatch);
        }
        let mut named = Set::EMPTY;
        for (i, (d, k)) in rows.iter().enumerate() {
            if rows[..i].contains(&(*d, k.clone())) {
                return Err(Refusal::BadBatch);
            }
            if let Kind::Revert { targets } = k {
                if targets.meets(named) {
                    return Err(Refusal::BadBatch);
                }
                named |= *targets;
            }
        }
        self.trial(at, who, grant, rows, None)
    }

    /// Name each maximal *decision* by its first slot in this model.
    /// data_before is the complete data past, not merely direct parents.
    pub fn data_heads(&self, pin: Pin) -> Set {
        let source = pin.data.filter(|i| self.h.op(i).branch == pin.line);
        let selected = || self.events.iter().filter(|e| e.parts.meets(source));
        let old = selected().fold(Set::EMPTY, |v, e| v | e.data_before);
        selected()
            .filter(|e| !e.parts.meets(old))
            .map(|e| e.parts.iter().next().expect("nonempty decision"))
            .collect()
    }

    pub fn expand(&self, line: Branch, heads: Set) -> Set {
        self.events
            .iter()
            .filter(|e| heads.meets(e.parts))
            .fold(Set::EMPTY, |v, e| v | e.parts | e.data_before)
            .filter(|i| self.h.op(i).branch == line)
    }

    /// Receipt for an exact reviewed source pin. The model's frontier
    /// closure follows evidence too, so check what it *actually* brings.
    pub fn join(&mut self, dest: Pin, source: Pin, who: Key, grant: Caps) -> Result<Pin, Refusal> {
        self.check(dest)?;
        self.check(source)?;
        if dest.line != MAIN || source.line == MAIN {
            return Err(Refusal::WrongSource);
        }
        let known = dest.known | source.known;
        let at = self.main(known);
        if at.data != dest.data || !self.h.receipts(known).within(dest.known) {
            return Err(Refusal::WrongSource);
        }
        let claimed = self.expand(source.line, self.data_heads(source));
        let reviewed = source.data.filter(|i| self.h.op(i).branch == source.line);
        if claimed.is_empty() || claimed != reviewed {
            return Err(Refusal::WrongSource);
        }
        let frontier = self.h.heads(claimed);
        let expanded = self
            .h
            .closure(frontier)
            .filter(|i| self.h.op(i).branch == source.line);
        // Use the study's existing explicit-list representation as the
        // reference meaning when an evidence frontier would bring extra data.
        let adopts = if expanded == claimed {
            Adopts::Frontier(frontier)
        } else {
            Adopts::Listed(claimed)
        };
        let receipt = Receipt {
            source: source.line,
            adopts,
            generated: vec![],
        };
        self.trial(
            at,
            who,
            grant,
            vec![(Dag::Repo, Kind::Receipt(receipt))],
            Some(claimed),
        )
    }

    fn trial(
        &mut self,
        at: Pin,
        who: Key,
        grant: Caps,
        rows: Rows,
        claimed: Option<Set>,
    ) -> Result<Pin, Refusal> {
        if self.h.len() + rows.len() > MAX_OPS {
            return Err(Refusal::Full);
        }
        // This is a reference transition, not an implementation of storage.
        let mut next = self.clone();
        let mut parts = Set::EMPTY;
        let basis = self.h.heads(at.known);
        for (dag, kind) in rows {
            let parents = if dag == Dag::Repo {
                self.h.heads(self.h.receipts(at.known))
            } else {
                self.h.replay_heads(self.h.in_dag(at.data, dag))
            };
            let op = Op {
                id: next.h.len() as u64 + 1,
                author: who.author,
                intent: who.intent,
                branch: at.line,
                dag,
                parents,
                auth: basis - parents,
                kind,
                link: None,
            };
            let i = next.h.push(op).map_err(Refusal::Judge)?;
            assert_eq!(next.h.past(i), at.known);
            if let Some(want) = claimed
                && next.h.adopted(i) != want
            {
                return Err(Refusal::WrongSource);
            }
            if !grant.covers(next.h.needs(i)) {
                return Err(Refusal::Rights);
            }
            parts = parts.with(i);
        }
        let e = Event {
            before: at.known,
            data_before: at.data,
            parts,
            grant,
        };
        if at.line == MAIN && !grant.covers(Caps::ADOPT) && !next.first_show(e).is_empty() {
            return Err(Refusal::FirstShow);
        }
        next.events.push(e);
        let pin = if at.line == MAIN {
            next.main(e.after())
        } else {
            Pin {
                line: at.line,
                data: at.data | parts,
                known: e.after(),
            }
        };
        next.check(pin)?;
        *self = next;
        Ok(pin)
    }
}

pub fn key(author: Actor, intent: u32) -> Key {
    Key { author, intent }
}
