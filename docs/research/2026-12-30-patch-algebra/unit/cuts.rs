//! Rebuildable state, in admitted (topological) order. No visible slot-level versions.
use super::wire::*;
use std::collections::BTreeMap;

pub type Line = Option<Id>;
pub type Members = BTreeMap<Id, u8>;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Version {
    pub line: Line,
    pub heads: Set,
}

impl Version {
    pub fn at(line: Line, id: Id) -> Self {
        Self {
            line,
            heads: Set::from([id]),
        }
    }
}

#[derive(Clone)]
struct Node {
    line: Line,
    data: Set,
    known: Set,
    action: Action,
}

#[derive(Clone, Default)]
pub struct History {
    graph: BTreeMap<Id, Node>,
    pub order: Vec<Id>,
}

impl History {
    pub fn past(&self, id: Id) -> &Set {
        &self.graph[&id].data
    }

    fn expand(&self, roots: &Set, evidence: bool) -> Result<Set> {
        let mut all = roots.clone();
        for id in roots {
            let n = self.graph.get(id).ok_or("missing")?;
            all.extend(if evidence { &n.known } else { &n.data });
        }
        Ok(all)
    }

    fn maximal(&self, all: &Set, evidence: bool) -> Set {
        let mut heads = all.clone();
        for id in all {
            let n = &self.graph[id];
            for old in if evidence { &n.known } else { &n.data } {
                heads.remove(old);
            }
        }
        heads
    }

    fn owner(&self, heads: &Set) -> Result<Line> {
        let line = heads.first().and_then(|id| self.graph[id].line);
        if heads.iter().any(|id| self.graph[id].line != line) {
            return Err("mixed lines");
        }
        Ok(line)
    }

    // Only ports for complete versions use this function. Do not expand an
    // explicitly claimed sub-batch into a different, more permissive request.
    fn resolve(&self, v: &Version) -> Result<Set> {
        let all = self.expand(&v.heads, false)?;
        if self.maximal(&all, false) != v.heads {
            return Err("redundant");
        }
        if self.owner(&v.heads)? != v.line {
            return Err("line");
        }
        Ok(all)
    }

    pub fn tip(&self, line: Line) -> Result<Version> {
        let local: Set = self
            .order
            .iter()
            .filter(|id| self.graph[*id].line == line)
            .copied()
            .collect();
        if line.is_some() && local.is_empty() {
            return Err("unknown line");
        }
        Ok(Version {
            line,
            heads: self.maximal(&local, false),
        })
    }

    // Full-replica receipt of validated originals. This is not the selected data view.
    pub fn inventory(&self) -> Set {
        self.maximal(&self.order.iter().copied().collect(), true)
    }

    pub fn remaining(&self, acknowledged: &Set) -> Result<Vec<usize>> {
        let stored = self.expand(acknowledged, true)?;
        if self.maximal(&stored, true) != *acknowledged {
            return Err("inventory");
        }
        Ok(self
            .order
            .iter()
            .enumerate()
            .filter_map(|(i, x)| (!stored.contains(x)).then_some(i))
            .collect())
    }

    pub fn members(&self, v: &Version) -> Result<Members> {
        Ok(self
            .resolve(v)?
            .into_iter()
            .map(|id| (id, self.graph[&id].action.slots()))
            .collect())
    }

    pub fn exact(&self, v: &Version, claim: &Members) -> Result<()> {
        if &self.members(v)? != claim {
            return Err("incomplete");
        }
        Ok(())
    }

    pub fn image(&self, v: &Version) -> Result<u8> {
        let mut active = self.members(v)?;
        let mut hidden = 0;
        for id in self.order.iter().rev() {
            let Some(&slots) = active.get(id) else {
                continue;
            };
            match self.graph[id].action {
                Action::Hide(_) => hidden |= slots,
                Action::Cancel(t, _) => *active.get_mut(&t).expect("causal target") &= !slots,
                Action::Fork => {}
            }
        }
        Ok(hidden)
    }

    // Local encoder accepts a complete cut, never silently adds a target to it.
    pub fn plan(
        &self,
        v: &Version,
        additional: Set,
        nonce: u128,
        action: Action,
    ) -> Result<Record> {
        let all = self.resolve(v)?;
        let forced = action.forced();
        if !forced.is_subset(&all) {
            return Err("outside");
        }
        self.slots(action)?;
        let data = v.heads.difference(&forced).copied().collect();
        let mut known = self.expand(&additional, true)?;
        known.extend(self.expand(&v.heads, true)?);
        let proof = self
            .maximal(&known, true)
            .difference(&all)
            .copied()
            .collect();
        Ok(Record {
            nonce,
            action,
            data,
            proof,
        })
    }

    fn slots(&self, action: Action) -> Result<()> {
        if action != Action::Fork && !(1..=7).contains(&action.slots()) {
            return Err("slots");
        }
        if let Action::Cancel(id, m) = action {
            let target = self.graph.get(&id).ok_or("missing")?;
            if m & !target.action.slots() != 0 {
                return Err("outside slots");
            }
        }
        Ok(())
    }

    // Independently recover the data heads, then require the unique residual frontiers.
    pub fn add(&mut self, id: Id, r: Record) -> Result<()> {
        if self.graph.contains_key(&id) {
            return Err("duplicate");
        }
        let forced = r.action.forced();
        let raw: Set = r.data.union(&forced).copied().collect();
        let data = self.expand(&raw, false)?;
        let heads = self.maximal(&data, false);
        let parent_line = self.owner(&heads)?;
        if r.data != heads.difference(&forced).copied().collect() {
            return Err("data heads");
        }
        let mut known = self.expand(&raw, true)?;
        known.extend(self.expand(&r.proof, true)?);
        if r.proof
            != self
                .maximal(&known, true)
                .difference(&data)
                .copied()
                .collect()
        {
            return Err("evidence heads");
        }
        self.slots(r.action)?;
        let line = if r.action == Action::Fork {
            Some(id)
        } else {
            parent_line
        };
        self.graph.insert(
            id,
            Node {
                line,
                data,
                known,
                action: r.action,
            },
        );
        self.order.push(id);
        Ok(())
    }
}
