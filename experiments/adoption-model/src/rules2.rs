//! Bounded interpreter of the amended rules, independent of the store.
//! Versions contain frame IDs. Only the single-DAG judge sees projected
//! slots. Both sets fit in 64 bits in these histories.
use crate::judge::{History, Reject};
use crate::op::{Actor, Branch, CharId, Dag, Ix, Key, Kind, MAIN, MAX_OPS, Node, Op, Piece, Set};
use crate::rights::{Caps, everything};
use std::collections::{BTreeMap, BTreeSet};

mod cases;
mod cut;
mod delivery;

type Id = usize;
type Addr = (Id, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Tree,
    Doc(Id),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Item {
    Undo(Key),
    Cancel(Vec<Addr>),
    Mask(Id, usize, usize),
}

#[derive(Clone, Debug)]
enum Body {
    Create(String),
    Rename(Id, String, bool),
    Insert(Id, usize, String),
    Delete(Id, usize, usize),
    Control(Vec<(Target, Item)>),
    Take {
        source: Branch,
        frontier: Set,
        start: bool,
    },
    Anchor(Set),
}

// In the fixtures every OpId is a distinct small integer. The tag
// separates forks named by those IDs from every legacy branch.
fn fork(id: Id) -> Branch {
    assert!(id < MAX_OPS);
    Branch(128 + id as u8)
}

fn creation(line: Branch) -> Option<Id> {
    line.0.checked_sub(128).map(usize::from)
}

#[derive(Clone, Debug)]
struct Frame {
    id: Id,
    line: Branch,
    key: Key,
    grant: Grant,
    // The direct dependencies, including the union of group parents.
    deps: Set,
    parents: BTreeMap<Target, Set>,
    body: Body,
}

#[derive(Clone, Copy, Debug, Default)]
struct Scope {
    main: bool,
    proposal: Option<Branch>,
    own_forks: bool,
    forks: Set,
}

impl Scope {
    fn legacy(b: Branch) -> Self {
        Self {
            main: b == MAIN,
            proposal: Some(b),
            ..Self::default()
        }
    }
    fn own() -> Self {
        Self {
            own_forks: true,
            ..Self::default()
        }
    }
    fn named(id: Id) -> Self {
        Self {
            forks: Set::one(id),
            ..Self::default()
        }
    }
}

// One already verified, live, actor-bound grant. Device checks and
// revocations are resolved inputs, never part of fork ownership.
#[derive(Clone, Copy, Debug)]
struct Grant {
    actor: Actor,
    scope: Scope,
    caps: Caps,
}

#[derive(Clone)]
struct Event {
    line: Branch,
    author: Actor,
    past: Set,
    slots: Set,
    incoming: Set,
    take: bool,
    start: bool,
    anchor: Option<Set>,
}

#[derive(Clone)]
struct Book {
    h: History,
    events: BTreeMap<Id, Event>,
    // Reverse address of each projected slot of the single-DAG judge.
    names: Vec<Addr>,
}

#[derive(Debug, PartialEq, Eq)]
enum Error {
    Missing,
    Line,
    Selection,
    Order,
    Address,
    Rights,
    FirstShow,
    Full,
    Replay(Reject),
}

type Result<T> = std::result::Result<T, Error>;

impl Book {
    fn new() -> Self {
        Self {
            h: History::new(everything),
            events: BTreeMap::new(),
            names: vec![],
        }
    }

    fn all(&self) -> Set {
        self.events.keys().copied().collect()
    }

    fn down(&self, frontier: Set) -> Set {
        frontier
            .iter()
            .fold(frontier, |v, i| v | self.events[&i].past)
    }

    fn slots(&self, v: Set) -> Set {
        v.iter().fold(Set::EMPTY, |s, i| s | self.events[&i].slots)
    }

    fn native(&self, v: Set, b: Branch) -> Set {
        self.slots(v.filter(|i| self.events[&i].line == b))
    }

    fn known(&self, v: Set, b: Branch) -> bool {
        creation(b).is_none_or(|i| v.has(i) && self.events[&i].start)
    }

    // Only a following proposal includes the current MAIN view. A
    // start is just the first, immutable incoming set on its own line.
    fn view(&self, v: Set, b: Branch) -> Set {
        let mut data = self.native(v, b);
        if b != MAIN && creation(b).is_none() {
            data |= self.view(v, MAIN);
        }
        for id in v.iter() {
            let e = &self.events[&id];
            if e.line == b {
                data |= e.incoming;
            }
        }
        data
    }

    fn at(&self, b: Branch, f: Set) -> Result<Set> {
        let v = self.down(f);
        let data = self.view(v, b);
        if !self.known(v, b)
            || f.iter().any(|i| {
                let e = &self.events[&i];
                !(e.slots.within(data)
                    && (!e.take || e.line == b || e.line == MAIN && creation(b).is_none()))
            })
        {
            return Err(Error::Selection);
        }
        Ok(data)
    }

    fn slot(&self, (id, k): Addr) -> Result<Ix> {
        self.events
            .get(&id)
            .and_then(|e| e.slots.iter().nth(k as usize))
            .ok_or(Error::Address)
    }

    fn dag(&self, t: Target) -> Result<Dag> {
        match t {
            Target::Tree => Ok(Dag::Tree),
            Target::Doc(id) => {
                let i = self.slot((id, 0))?;
                if !matches!(self.h.op(i).kind, Kind::Move { child: None, .. }) {
                    return Err(Error::Selection);
                }
                Ok(Dag::Text(Some(i)))
            }
        }
    }

    fn heads(&self, v: Set, line: Branch, t: Target) -> Result<Set> {
        let local = self.h.in_dag(self.view(v, line), self.dag(t)?);
        Ok(self
            .h
            .replay_heads(local)
            .iter()
            .map(|i| self.names[i].0)
            .collect())
    }

    // Project a review cut back to a usable line version on retry.
    fn line_heads(&self, v: Set, line: Branch) -> Set {
        let generators = v.filter(|id| {
            let e = &self.events[&id];
            (e.line == line || e.line == MAIN && creation(line).is_none())
                && (e.take || !e.slots.is_empty())
        });
        generators
            .iter()
            .fold(generators, |s, i| s - self.events[&i].past)
    }

    fn authorized(&self, f: &Frame, start: bool) -> bool {
        if f.grant.actor != f.key.author {
            return false;
        }
        let scope = f.grant.scope;
        match creation(f.line) {
            None if f.line == MAIN => scope.main,
            None => scope.proposal == Some(f.line),
            Some(_) if start => scope.own_forks,
            Some(i) => {
                scope.forks.has(i) || scope.own_forks && self.events[&i].author == f.key.author
            }
        }
    }

    // One selected refusal, before coalescing the lists per target.
    fn restore_lines(&self, source: Branch, addr: Addr) -> Result<Vec<Branch>> {
        let i = self.slot(addr)?;
        let op = self.h.op(i);
        let refusal = match op.kind {
            Kind::Decline { .. } => true,
            Kind::Revert { targets } => targets
                .iter()
                .any(|t| self.h.op(t).branch == source && self.h.op(t).author != op.author),
            _ => false,
        };
        if source == MAIN || op.branch != source || !refusal {
            return Err(Error::Selection);
        }
        let live = |b| self.h.state(self.view(self.all(), b)).effective.has(i);
        let main = live(MAIN);
        let mut lines = Vec::new();
        if live(source) && (creation(source).is_some() || !main) {
            lines.push(source);
        }
        if main {
            lines.push(MAIN);
        }
        if lines.is_empty() {
            return Err(Error::Selection);
        }
        Ok(lines)
    }

    fn transfer(
        &self,
        f: &Frame,
        past: Set,
        source: Branch,
        frontier: Set,
        start: bool,
    ) -> Result<Set> {
        if !frontier.within(past) || source == f.line || !start && frontier.is_empty() {
            return Err(Error::Selection);
        }
        let source_cut = self.down(frontier);
        let incoming = if f.line == MAIN && creation(source).is_none() {
            // D177: the entire original proposal in the ledger closure.
            if frontier
                .iter()
                .any(|i| self.events[&i].line != source || self.events[&i].slots.is_empty())
            {
                return Err(Error::Selection);
            }
            self.native(source_cut, source)
        } else {
            self.at(source, frontier)?
        };
        let grant = f.grant.caps;
        if start {
            return Ok(incoming);
        }
        let delta = incoming - self.view(past, f.line);
        if f.line == MAIN {
            if !grant.covers(Caps::ADOPT) {
                return Err(Error::Rights);
            }
        } else {
            if creation(f.line).is_none() {
                return Err(Error::Line);
            }
            if source != MAIN && delta.iter().any(|i| self.h.op(i).branch == MAIN) {
                return Err(Error::Selection);
            }
            if !grant.covers(Caps::TEXT) && !grant.covers(Caps::TREE) {
                return Err(Error::Rights);
            }
            for i in delta.iter() {
                let cap = if self.h.op(i).dag == Dag::Tree {
                    Caps::TREE
                } else {
                    Caps::TEXT
                };
                if !grant.covers(cap) {
                    return Err(Error::Rights);
                }
            }
        }
        let candidates = if f.line == MAIN { incoming } else { delta };
        for i in candidates.iter() {
            if self.h.op(i).branch == MAIN || !self.h.control(i).external {
                continue;
            }
            let edge = if self.h.op(i).author == f.key.author {
                self.h.level(i)
            } else {
                Caps::UNDO_ANY
            };
            if !grant.covers(edge) {
                return Err(Error::Rights);
            }
        }
        Ok(incoming)
    }

    fn parts(&self, body: &Body) -> Result<Vec<(Target, Kind)>> {
        use Body::*;
        let root = Node::Root;
        let single = match body {
            Create(name) => (
                Target::Tree,
                Kind::Move {
                    child: None,
                    parent: root,
                    name: name.clone(),
                },
            ),
            Rename(d, name, trash) => (
                Target::Tree,
                Kind::Move {
                    child: Some(Node::Of(self.slot((*d, 0))?)),
                    parent: if *trash { Node::Trash } else { root },
                    name: name.clone(),
                },
            ),
            Insert(d, pos, text) => (
                Target::Doc(*d),
                Kind::Insert {
                    pos: *pos,
                    text: text.clone(),
                },
            ),
            Delete(d, pos, len) => (
                Target::Doc(*d),
                Kind::Delete {
                    pos: *pos,
                    len: *len,
                },
            ),
            Take { .. } | Anchor(_) => return Ok(vec![]),
            Control(rows) => {
                if rows.is_empty() || !rows.windows(2).all(|w| w[0] < w[1]) {
                    return Err(Error::Order);
                }
                let mut parts = Vec::new();
                let mut last = None;
                for (t, item) in rows {
                    let kind = match item {
                        Item::Undo(key) => Kind::Undo { key: *key },
                        Item::Cancel(names) => {
                            if last == Some(*t)
                                || names.is_empty()
                                || !names.windows(2).all(|w| w[0] < w[1])
                            {
                                return Err(Error::Order);
                            }
                            last = Some(*t);
                            let targets = names
                                .iter()
                                .map(|&a| self.slot(a))
                                .collect::<Result<Set>>()?;
                            Kind::Revert { targets }
                        }
                        Item::Mask(id, lo, hi) => {
                            let op = self.slot((*id, 0))?;
                            if lo >= hi || *hi > self.h.size(op) {
                                return Err(Error::Selection);
                            }
                            if let Some((prev, Kind::Decline { pieces })) = parts.last() {
                                let p = pieces.last().unwrap();
                                if prev == t && p.op == op && p.k + 1 >= *lo {
                                    return Err(Error::Order);
                                }
                            }
                            Kind::Decline {
                                pieces: (*lo..*hi).map(|k| Piece { op, k }).collect(),
                            }
                        }
                    };
                    parts.push((*t, kind));
                }
                return Ok(parts);
            }
        };
        Ok(vec![single])
    }

    // A scratch clone makes even a late error unobservable. The real
    // writer uses one transaction. Receiver admission never runs D96.4.
    fn apply(&mut self, f: &Frame, signing: bool) -> Result<()> {
        if self.events.contains_key(&f.id) {
            return Ok(());
        }
        if !f.deps.within(self.all()) {
            return Err(Error::Missing);
        }
        let mut next = self.clone();
        next.stage(f)?;
        if signing
            && f.line == MAIN
            && matches!(f.body, Body::Control(_))
            && !f.grant.caps.covers(Caps::ADOPT)
            && next.first_show(f.id)
        {
            return Err(Error::FirstShow);
        }
        *self = next;
        Ok(())
    }

    fn stage(&mut self, f: &Frame) -> Result<()> {
        let past = self.down(f.deps);
        let start = matches!(f.body, Body::Take { start: true, .. });
        if start && f.line != fork(f.id) || !start && !self.known(past, f.line) {
            return Err(Error::Line);
        }
        if !self.authorized(f, start) {
            return Err(Error::Rights);
        }
        let mut incoming = Set::EMPTY;
        let mut anchor = None;
        match f.body {
            Body::Take {
                source,
                frontier,
                start,
            } => {
                incoming = self.transfer(f, past, source, frontier, start)?;
            }
            Body::Anchor(frontier) => {
                if !frontier.within(past)
                    || frontier
                        .iter()
                        .any(|i| self.events[&i].past.meets(frontier))
                {
                    return Err(Error::Selection);
                }
                anchor = Some(self.at(f.line, frontier)?);
            }
            _ => {}
        }
        let data = self.view(past, f.line);
        let parts = self.parts(&f.body)?;
        if self.h.len() + parts.len() > MAX_OPS {
            return Err(Error::Full);
        }
        let mut slots = Set::EMPTY;
        for (k, (t, kind)) in parts.into_iter().enumerate() {
            let dag = self.dag(t)?;
            let ids = *f.parents.get(&t).ok_or(Error::Selection)?;
            if !ids.within(f.deps) {
                return Err(Error::Selection);
            }
            let parents = self.h.in_dag(self.slots(ids), dag);
            if ids.iter().any(|i| !self.events[&i].slots.meets(parents)) {
                return Err(Error::Selection);
            }
            let op = Op {
                id: 1 + (f.id * MAX_OPS + k) as u64,
                branch: f.line,
                author: f.key.author,
                intent: f.key.intent,
                dag,
                kind,
                parents,
                auth: self.slots(past) - parents,
                link: None,
            };
            let i = self.h.push_at(op, Some(data)).map_err(Error::Replay)?;
            if !f.grant.caps.covers(self.h.needs(i)) {
                return Err(Error::Rights);
            }
            slots = slots.with(i);
            self.names.push((f.id, k as u32));
        }
        self.events.insert(
            f.id,
            Event {
                line: f.line,
                author: f.key.author,
                past,
                slots,
                incoming,
                take: matches!(f.body, Body::Take { .. }),
                start,
                anchor,
            },
        );
        Ok(())
    }

    fn visible(&self, v: Set) -> BTreeSet<CharId> {
        let data = self.view(v, MAIN);
        let mut set = BTreeSet::new();
        for i in data.iter() {
            let o = self.h.op(i);
            if o.branch != MAIN && matches!(o.kind, Kind::Insert { .. }) {
                set.extend(
                    self.h
                        .visible(data, o.dag)
                        .into_iter()
                        .filter(|c| c.op == i),
                );
            }
        }
        set
    }

    fn first_show(&self, id: Id) -> bool {
        let past = self.events[&id].past;
        let cut = past.with(id);
        let data = self.view(cut, MAIN);
        let state = self.h.state(data);
        let mut unseen = self.visible(cut);
        let mut seen = self.visible(past);
        for z in past.iter() {
            let v = self.events[&z].past;
            seen.extend(self.visible(v));
            seen.extend(self.visible(v.with(z)));
        }
        unseen.retain(|c| !seen.contains(c));
        state.undone.iter().any(|d| {
            self.h.op(d).branch != MAIN
                && self.h.targets(d).iter().enumerate().any(|(k, c)| {
                    unseen.contains(c) && !self.h.is_declined(Piece { op: d, k }, state)
                })
        })
    }
}
