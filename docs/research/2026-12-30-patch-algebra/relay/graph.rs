//! Reference interpretation. Full sets make the two closure relations observable.
use super::signed::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub level: u8,
    pub crossed: bool,
    pub guarded: bool,
}

#[derive(Clone)]
pub struct Node {
    pub line: Line,
    pub actor: u8,
    pub items: BTreeMap<Id, Item>,
    pub data: Set,
    pub carry: Set,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub action: Action,
    pub control: Option<Control>,
}

impl Node {
    pub fn controls(&self) -> impl Iterator<Item = Control> + '_ {
        self.items.values().filter_map(|item| item.control)
    }

    pub fn has_control(&self) -> bool {
        self.controls().next().is_some()
    }
}

#[derive(Default)]
pub struct Graph {
    policy: Policy,
    pub nodes: BTreeMap<Id, Node>,
    pub packets: BTreeMap<Id, Packet>,
    known: BTreeMap<Id, Set>,
    pub order: Vec<Id>,
}

fn can(caps: u8, level: u8) -> Result<()> {
    if Caps(caps).covers(Caps(level)) {
        Ok(())
    } else {
        Err("rights")
    }
}

impl Graph {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    pub fn add(&mut self, p: Packet) -> Result<Id> {
        let id = p.verify()?;
        if self.packets.contains_key(&id) {
            return Ok(id);
        }
        let mut known = Set::from([id]);
        let mut ready = None;
        match &p.entry {
            Entry::Fork { base, .. } => {
                if p.signer != 0 {
                    return Err("root");
                }
                for h in base {
                    known.extend(self.known.get(h).ok_or("missing")?);
                }
                let (_, mut data) = self.resolve(base)?;
                let mut carry = self.scope(base);
                data.insert(id);
                carry.insert(id);
                ready = Some(Node {
                    line: Some(id),
                    actor: 0,
                    items: BTreeMap::new(),
                    data,
                    carry,
                });
            }
            Entry::Grant(g) => {
                if let Some(root) = g.line {
                    if !matches!(
                        self.packets.get(&root).ok_or("missing")?.entry,
                        Entry::Fork { .. }
                    ) {
                        return Err("pin");
                    }
                    known.extend(&self.known[&root]);
                }
                if p.signer != 0
                    || g.device == 0
                    || g.actor == 0
                    || (g.line != MAIN && g.caps & ADOPT != 0)
                {
                    return Err("grant");
                }
            }
            Entry::Revoke(grant) => {
                if p.signer != 0 {
                    return Err("root");
                }
                self.grant(*grant)?;
                known.extend(&self.known[grant]);
            }
            Entry::Step(t) => {
                for input in t.dest.iter().chain(&t.source).chain(&t.evidence) {
                    known.extend(self.known.get(input).ok_or("missing")?);
                }
                if t.rule != self.policy {
                    return Err("rules");
                }
                known.extend(self.known.get(&t.grant).ok_or("missing")?);
                let g = self.grant(t.grant)?;
                if (g.actor, g.line, g.device) != (t.actor, t.line, p.signer) {
                    return Err("binding");
                }
                if known.iter().any(|x| {
                    self.packets
                        .get(x)
                        .is_some_and(|q| matches!(q.entry, Entry::Revoke(g) if g == t.grant))
                }) {
                    return Err("revoked");
                }
                ready = Some(self.trial(id, t, &known, g.caps)?);
            }
        }
        if let Some(node) = ready {
            self.nodes.insert(id, node);
        }
        self.packets.insert(id, p);
        self.known.insert(id, known);
        self.order.push(id);
        Ok(id)
    }

    pub fn policy(&self) -> Policy {
        self.policy
    }

    fn grant(&self, id: Id) -> Result<Grant> {
        match self.packets.get(&id).ok_or("missing")?.entry {
            Entry::Grant(g) => Ok(g),
            _ => Err("grant"),
        }
    }

    fn resolve(&self, roots: &Set) -> Result<(Line, Set)> {
        let mut owner = None;
        let mut full = Set::new();
        for id in roots {
            let node = self.nodes.get(id).ok_or("not data")?;
            if owner.replace(node.line).is_some_and(|v| v != node.line) {
                return Err("mixed");
            }
            if roots.intersection(&node.data).count() != 1 {
                return Err("redundant");
            }
            full.extend(&node.data);
        }
        Ok((owner.unwrap_or(MAIN), full))
    }

    // Single original line in the older proposal model. The latter follows L.
    // Enough for a discrepancy witness, intentionally not a compatibility adapter.
    pub fn old_slice(&self, head: Id) -> Set {
        let line = self.nodes[&head].line;
        self.known[&head]
            .iter()
            .copied()
            .filter(|x| {
                self.nodes
                    .get(x)
                    .is_some_and(|n| n.line == line && !n.items.is_empty())
            })
            .collect()
    }

    pub fn scope(&self, heads: &Set) -> Set {
        heads
            .iter()
            .flat_map(|h| self.nodes[h].carry.iter().copied())
            .collect()
    }

    pub fn level(&self, actor: u8, scope: &Set, cross_only: bool) -> u8 {
        scope
            .iter()
            .flat_map(|id| {
                let n = &self.nodes[id];
                n.controls()
                    .filter(move |c| !cross_only || c.crossed)
                    .map(move |c| if actor == n.actor { c.level } else { ANY })
            })
            .max()
            .unwrap_or(0)
    }

    fn source(&self, t: &Step, data: &Set, caps: u8) -> Result<Set> {
        let main = t.line == MAIN;
        let (line, incoming) = self.resolve(&t.source)?;
        if line == t.line {
            return Err("source line");
        }
        if line != MAIN
            && incoming
                .difference(data)
                .any(|x| self.nodes[x].line == MAIN)
        {
            return Err("main gap");
        }
        let fresh = !main && matches!(self.policy, Policy::FreshControl | Policy::Restart);
        let level = if fresh {
            let delta = incoming.difference(data).copied().collect();
            let level = self.level(t.actor, &delta, false);
            assert_eq!(level, self.fresh(&t.source, data, t.actor));
            level
        } else {
            if line == MAIN {
                return Err("advance");
            }
            let scope = self.scope(&t.source);
            assert!(incoming.difference(data).all(|x| scope.contains(x)));
            self.level(t.actor, &scope, main || self.policy == Policy::CrossOnly)
        };
        can(caps, level | if main { ADOPT } else { STAGE })?;
        Ok(incoming)
    }

    fn items(&self, id: Id, t: &Step, data: &Set, caps: u8) -> Result<BTreeMap<Id, Item>> {
        let main = t.line == MAIN;
        let grouped = t.actions.len() > 1;
        let mut items = BTreeMap::new();
        let mut targets = Set::new();
        for (index, &action) in t.actions.iter().enumerate() {
            let control = match action {
                Action::Import => continue,
                Action::Put(_) => {
                    can(caps, TEXT)?;
                    None
                }
                Action::Undo(i) | Action::Revert(i) => {
                    if !targets.insert(i) {
                        return Err("duplicate");
                    }
                    let (old, item) = data
                        .iter()
                        .find_map(|key| {
                            let n = &self.nodes[key];
                            n.items.get(&i).map(|it| (n, it))
                        })
                        .ok_or(if data.contains(&i) {
                            "target kind"
                        } else {
                            "outside"
                        })?;
                    let (own, inherited, guard) = match (action, item.action, item.control) {
                        (Action::Undo(_), Action::Put(_), _) => (OWN, false, false),
                        (Action::Revert(_), _, Some(c)) => (c.level, c.crossed, c.guarded),
                        _ => return Err("target kind"),
                    };
                    let level = if t.actor == old.actor { own } else { ANY };
                    let guarded = !main || guard;
                    can(caps, level | if main && guarded { ADOPT } else { 0 })?;
                    Some(Control {
                        level,
                        crossed: inherited || old.line != t.line,
                        guarded,
                    })
                }
            };
            let key = if grouped { slot(id, index) } else { id };
            assert!(items.insert(key, Item { action, control }).is_none());
        }
        Ok(items)
    }

    fn trial(&self, id: Id, t: &Step, known: &Set, caps: u8) -> Result<Node> {
        let (owner, mut data) = self.resolve(&t.dest)?;
        if owner != t.line && !(self.policy == Policy::Restart && owner == MAIN) {
            return Err("foreign base");
        }
        let main = t.line == MAIN;
        let importing = t.actions == [Action::Import];
        let grouped = t.actions.len() > 1;
        if t.actions.is_empty()
            || (grouped
                && t.actions
                    .iter()
                    .any(|a| matches!(a, Action::Import | Action::Put(_))))
        {
            return Err("shape");
        }
        if importing == t.source.is_empty() {
            return Err("source");
        }
        if importing {
            let checked = self.source(t, &data, caps)?;
            data.extend(checked);
        }
        let items = self.items(id, t, &data, caps)?;
        if main
            && (importing
                || items
                    .values()
                    .any(|it| it.control.is_some_and(|c| c.guarded)))
            && known.iter().any(|x| {
                self.nodes
                    .get(x)
                    .is_some_and(|n| n.line == MAIN && !data.contains(x))
            })
        {
            return Err("review");
        }
        // Q follows explicit non-MAIN inputs and every same-origin data ancestor.
        let mut carry = Set::new();
        if !main {
            carry.insert(id);
            carry.extend(self.scope(&t.dest));
            carry.extend(self.scope(&t.source));
            for x in &data {
                if self.nodes[x].line == t.line {
                    carry.extend(&self.nodes[x].carry);
                }
            }
        }
        data.insert(id);
        Ok(Node {
            line: t.line,
            actor: t.actor,
            items,
            data,
            carry,
        })
    }
}
