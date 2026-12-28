//! Display order is an index, not a flattened copy of the expanded tree.
//! The first visible row is an ID so a scroll costs only the rows crossed.
use super::*;
use deve_model::wire::Node;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    ops::Bound::*,
    rc::Rc,
};

pub type Compare = fn(&str, &str) -> Ordering;

#[derive(Clone)]
struct Key {
    id: Id,
    parent: Id,
    folder: bool,
    name: Rc<str>,
    compare: Compare,
}
impl PartialEq for Key {
    fn eq(&self, b: &Self) -> bool {
        self.cmp(b).is_eq()
    }
}
impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, b: &Self) -> Option<Ordering> {
        Some(self.cmp(b))
    }
}
impl Ord for Key {
    fn cmp(&self, b: &Self) -> Ordering {
        b.folder
            .cmp(&self.folder)
            .then_with(|| (self.compare)(&self.name, &b.name))
            .then_with(|| self.name.cmp(&b.name))
            .then(self.id.cmp(&b.id))
    }
}

pub(super) struct Sidebar {
    compare: Compare,
    links: BTreeMap<Id, BTreeSet<Key>>,
    rows: BTreeMap<Id, Key>,
    expanded: BTreeSet<Id>,
    pub chosen: Option<Id>,
    gap: [Option<Id>;2],
    first: Option<Id>,
    pub visible: bool,
    residual: f32,
    #[cfg(test)]
    visits: std::cell::Cell<usize>,
}
impl Sidebar {
    pub fn new(compare: Compare) -> Self {
        Self {
            compare,
            links: Default::default(),
            rows: Default::default(),
            expanded: Default::default(),
            chosen: None,
            gap: [None;2],
            first: None,
            visible: true,
            residual: 0.,
            #[cfg(test)]
            visits: Default::default(),
        }
    }
    pub(super) fn insert(&mut self, n: &Node<'_>) {
        let key = Key {
            id: n.id,
            parent: n.parent,
            folder: n.kind == NodeKind::Dir,
            name: Rc::from(n.name.as_ref()),
            compare: self.compare,
        };
        self.links.entry(n.parent).or_default().insert(key.clone());
        self.rows.insert(n.id, key);
    }
    fn replace(&mut self, id: Id, node: Option<&Node<'_>>) {
        if let Some(old) = self.rows.remove(&id) {
            let set = self.links.get_mut(&old.parent).unwrap();
            set.remove(&old);
            if set.is_empty() {
                self.links.remove(&old.parent);
            }
        }
        if let Some(n) = node {
            self.insert(n)
        } else {
            self.expanded.remove(&id);
        }
    }
    pub fn update(&mut self, t: &deve_client::Tree, delta: Option<&[Id]>) {
        let next = self.chosen.and_then(|id| self.after_branch(id));
        let prev = self.chosen.and_then(|id| self.step(id, false));
        if let Some(ids) = delta {
            for &id in ids {
                self.replace(id, t.node(id));
            }
        } else {
            self.rows.clear();
            self.links.clear();
            for n in t.nodes() {
                self.insert(n)
            }
            self.expanded.retain(|id| self.rows.contains_key(id));
        }
        if self.chosen.is_some_and(|id| !self.live(id)) {
            self.chosen=None;
            self.gap=[prev,next];
        }
        self.first = self.first.filter(|&id| self.depth(id).is_some());
    }
    pub fn live(&self, id: Id) -> bool {
        self.allows(Id::TRASH, id)
    }
    pub fn allows(&self, node: Id, mut dst: Id) -> bool {
        for _ in 0..=self.rows.len() {
            if node == dst {
                return false;
            }
            if dst == Id::ROOT {
                return true;
            }
            let Some(k) = self.rows.get(&dst) else {
                return false;
            };
            dst = k.parent
        }
        false
    }
    pub fn title(&self, id: Id) -> String {
        self.rows
            .get(&id)
            .map_or_else(|| short(id), |k| printable(&k.name))
    }
    pub fn folder(&self, id: Id) -> bool {
        self.rows.get(&id).is_some_and(|k| k.folder)
    }
    pub fn collapsed(&self, id: Id) -> bool {
        self.folder(id) && !self.expanded.contains(&id)
    }
    pub fn expand(&mut self, id: Id) {
        if self.folder(id) {
            self.expanded.insert(id);
        }
    }
    fn root(&self) -> Option<Id> {
        self.child(Id::ROOT)
    }
    fn child(&self, id: Id) -> Option<Id> {
        Some(self.links.get(&id)?.first()?.id)
    }
    fn depth(&self, mut id: Id) -> Option<usize> {
        for depth in 0..self.rows.len() {
            let p = self.rows.get(&id)?.parent;
            if p == Id::ROOT {
                return Some(depth);
            }
            if !self.expanded.contains(&p) {
                break;
            }
            id = p;
        }
        None
    }
    pub fn path(&self, mut id: Id) -> String {
        let mut parts = vec![];
        for _ in 0..self.rows.len().min(32) {
            let Some(k) = self.rows.get(&id) else { break };
            parts.push(printable(&k.name));
            id = k.parent;
        }
        parts.reverse();
        parts.join(" › ")
    }
    fn before(&self, k: &Key) -> Option<&Key> {
        self.links.get(&k.parent)?.range(..k.clone()).next_back()
    }
    fn after_branch(&self, mut id: Id) -> Option<Id> {
        for _ in 0..self.rows.len() {
            let k = self.rows.get(&id)?;
            if let Some(next) = self
                .links
                .get(&k.parent)?
                .range((Excluded(k), Unbounded))
                .next()
            {
                return Some(next.id);
            }
            id = k.parent;
        }
        None
    }
    fn step(&self, id: Id, forward: bool) -> Option<Id> {
        if forward {
            if self.expanded.contains(&id)
                && let Some(c) = self.child(id)
            {
                return Some(c);
            }
            return self.after_branch(id);
        }
        let k = self.rows.get(&id)?;
        let Some(prev) = self.before(k) else {
            return (k.parent != Id::ROOT).then_some(k.parent);
        };
        let mut p = prev.id;
        for _ in 0..self.rows.len() {
            if !self.expanded.contains(&p) {
                break;
            }
            let Some(last) = self.links.get(&p).and_then(|s| s.last()) else {
                break;
            };
            p = last.id;
        }
        Some(p)
    }
    pub fn scroll(&mut self, dy: f32, limit: usize) {
        if !dy.is_finite() {
            return;
        }
        self.residual += dy;
        let steps = (self.residual / 26.).trunc();
        self.residual %= 26.;
        let Some(mut id) = self.first.or_else(|| self.root()) else {
            return;
        };
        for _ in 0..(steps.abs() as usize).min(limit) {
            let Some(n) = self.step(id, steps > 0.) else {
                break;
            };
            id = n
        }
        self.first = Some(id);
    }
    pub fn choose(&mut self, id: Id) {
        self.chosen = Some(id);
        if self.rows.get(&id).is_some_and(|k| k.folder) && !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
    }
    pub fn navigate(&mut self, key: KeyPress, limit: usize) {
        let Some(id) = self.chosen.filter(|&x| self.depth(x).is_some()) else {
            let [prev,next]=std::mem::take(&mut self.gap);
            let pair=if key==KeyPress::Up{[prev,next]}else{[next,prev]};
            self.chosen = pair.into_iter().flatten().find(|&id|self.depth(id).is_some()).or(self.first).or_else(||self.root());
            if let Some(n)=self.chosen && !self.visible_ids(limit).any(|i|i==n){self.first=Some(n)}
            return;
        };
        let k = &self.rows[&id];
        let next = match key {
            KeyPress::Up | KeyPress::Down => self.step(id, key == KeyPress::Down),
            KeyPress::Right if k.folder && !self.expanded.insert(id) => self.child(id),
            KeyPress::Left if !self.expanded.remove(&id) && k.parent != Id::ROOT => Some(k.parent),
            _ => None,
        };
        if let Some(n) = next {
            self.chosen = Some(n);
            if !self.visible_ids(limit).any(|x| x == n) {
                self.first = Some(n);
                if matches!(key, KeyPress::Down | KeyPress::Right) {
                    for _ in 1..limit {
                        let Some(prev) = self.step(self.first.unwrap(), false) else {
                            break;
                        };
                        self.first = Some(prev)
                    }
                }
            }
        }
    }
    fn visible_ids(&self, limit: usize) -> impl Iterator<Item = Id> + '_ {
        std::iter::successors(self.first.or_else(|| self.root()), |&x| self.step(x, true))
            .take(limit)
    }
    pub fn widgets(&self, limit: usize) -> impl Iterator<Item = Widget> + '_ {
        self.visible_ids(limit).enumerate().map(|(i, id)| {
            #[cfg(test)]
            self.visits.set(self.visits.get() + 1);
            let k = &self.rows[&id];
            let depth = self.depth(id).unwrap_or_default().min(9);
            let mut w = Widget::new(
                Action::Row(id),
                Role::TreeItem,
                printable(&k.name),
                [8., 82. + 26. * i as f32, 248., 26.],
            );
            w.indent = 8. + depth as f32 * 14.;
            w.selected = self.chosen == Some(id);
            w.expanded = k.folder.then(|| self.expanded.contains(&id));
            // A directory of the same name precedes even non-adjacent files.
            if self.before(k).is_some_and(|p| p.name == k.name)
                || (!k.folder
                    && self.links[&k.parent]
                        .range(
                            Key {
                                folder: true,
                                id: Id::ROOT,
                                ..k.clone()
                            }..,
                        )
                        .next()
                        .is_some_and(|p| p.folder && p.name == k.name))
            {
                w.hint = short(id);
            }
            w
        })
    }
}
pub(super) fn short(id: Id) -> String {
    format!("{:08x}", u32::from_be_bytes(id.0[..4].try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn node(i: u32, parent: Id, kind: NodeKind, name: &str) -> Node<'_> {
        Node {
            id: Id([i.to_be_bytes(); 8].concat().try_into().unwrap()),
            parent,
            kind,
            name: name.into(),
        }
    }
    #[test]
    fn visible_work_and_equal_names() {
        let mut side = Sidebar::new(str::cmp);
        let dir = node(10001, Id::ROOT, NodeKind::Dir, "folder");
        side.insert(&dir);
        for i in 1..=10000 {
            side.insert(&node(
                i,
                if i <= 5000 { dir.id } else { Id::ROOT },
                NodeKind::Doc,
                "same",
            ));
        }
        side.choose(dir.id);
        let rows = side.widgets(20).collect::<Vec<_>>();
        assert_eq!(side.visits.get(), 20);
        assert!(rows[1].hint.is_empty());
        assert_eq!(rows[2].hint, "00000002");
        side.navigate(KeyPress::Right, 20);
        assert_eq!(side.chosen, Some(node(1, dir.id, NodeKind::Doc, "same").id));
        side.navigate(KeyPress::Left, 20);
        assert_eq!(side.chosen, Some(dir.id));
        for i in 1..=1000 {
            let moved = node(i, Id::ROOT, NodeKind::Doc, "same");
            side.replace(moved.id, Some(&moved));
        }
        assert_eq!(side.links[&dir.id].len(), 4000);
        side.visits.set(0);
        let rows = side.widgets(20).collect::<Vec<_>>();
        assert_eq!(side.visits.get(), 20);
        assert_eq!(
            rows[1].action,
            Action::Row(node(1001, dir.id, NodeKind::Doc, "same").id)
        );
    }
}
