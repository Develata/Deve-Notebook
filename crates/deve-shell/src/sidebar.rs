//! Display order is an index, not a flattened copy of the expanded tree.
//! The first visible row is an ID so a scroll costs only the rows crossed.
use super::*;
use deve_model::wire::Node;
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub type Compare = fn(&str, &str) -> Ordering;

#[derive(Clone)]
struct Key {
    parent: Id,
    folder: bool,
    name: Rc<str>,
    index: usize,
    duplicate: bool,
}
// Even a cyclic collation consumes one input per output. No search relies on it.
fn arrange(ids: &mut [Id], scratch: &mut [Id], less: &impl Fn(Id, Id) -> bool) {
    if ids.len() < 2 {
        return;
    }
    let mid = ids.len() / 2;
    let (left, right) = ids.split_at_mut(mid);
    arrange(left, scratch, less);
    arrange(right, scratch, less);
    let (mut i, mut j) = (0, 0);
    for out in &mut scratch[..left.len() + right.len()] {
        *out = if j == right.len() || i < left.len() && less(left[i], right[j]) {
            i += 1;
            left[i - 1]
        } else {
            j += 1;
            right[j - 1]
        };
    }
    ids.copy_from_slice(&scratch[..ids.len()]);
}
pub(super) struct Sidebar {
    compare: Compare,
    links: BTreeMap<Id, Vec<Id>>,
    dirty: BTreeSet<Id>,
    cache: Option<(Option<Id>, usize, Vec<Widget>)>,
    pub version: u64,
    rows: BTreeMap<Id, Key>,
    expanded: BTreeSet<Id>,
    pub chosen: Option<Id>,
    gap: [Option<Id>; 2],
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
            dirty: Default::default(),
            cache: None,
            version: 0,
            rows: Default::default(),
            expanded: Default::default(),
            chosen: None,
            gap: [None; 2],
            first: None,
            visible: true,
            residual: 0.,
            #[cfg(test)]
            visits: Default::default(),
        }
    }
    pub(super) fn insert(&mut self, n: &Node<'_>) {
        let key = Key {
            parent: n.parent,
            folder: n.kind == NodeKind::Dir,
            name: Rc::from(n.name.as_ref()),
            duplicate: false,
            index: self.links.get(&n.parent).map_or(0, Vec::len),
        };
        self.links.entry(n.parent).or_default().push(n.id);
        self.dirty.insert(n.parent);
        self.rows.insert(n.id, key);
    }
    pub fn arrange(&mut self) {
        if self.dirty.is_empty() {
            return;
        }
        self.version = self.version.wrapping_add(1);
        self.cache = None;
        for parent in std::mem::take(&mut self.dirty) {
            let Some(ids) = self.links.get_mut(&parent) else {
                continue;
            };
            ids.sort_unstable();
            let len = ids.len();
            arrange(ids, &mut vec![Id::ROOT; len], &|i, j| {
                let (a, b) = (&self.rows[&i], &self.rows[&j]);
                b.folder
                    .cmp(&a.folder)
                    .then_with(|| (self.compare)(&a.name, &b.name))
                    .then_with(|| a.name.cmp(&b.name))
                    .then(i.cmp(&j))
                    .is_lt()
            });
            let mut seen = BTreeSet::new();
            for (index, id) in ids.iter().enumerate() {
                let k = self.rows.get_mut(id).unwrap();
                k.index = index;
                k.duplicate = !seen.insert(k.name.clone());
            }
        }
    }
    fn replace(&mut self, id: Id, node: Option<&Node<'_>>) {
        if let Some(old) = self.rows.remove(&id) {
            let set = self.links.get_mut(&old.parent).unwrap();
            self.dirty.insert(old.parent);
            set.swap_remove(old.index);
            if let Some(id) = set.get(old.index) {
                self.rows.get_mut(id).unwrap().index = old.index;
            }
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
            self.dirty.insert(Id::ROOT);
            for n in t.nodes() {
                self.insert(n)
            }
            self.expanded.retain(|id| self.rows.contains_key(id));
        }
        self.arrange();
        if self.chosen.is_some_and(|id| !self.live(id)) {
            self.chosen = None;
            self.gap = [prev, next];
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
    pub fn documents(&self, mut visit: impl FnMut(Id, &str)) {
        let mut stack = vec![Id::ROOT];
        while let Some(id) = stack.pop() {
            if let Some(k) = self.rows.get(&id)
                && !k.folder
            {
                visit(id, &k.name);
                continue;
            }
            if let Some(children) = self.links.get(&id) {
                stack.extend(children.iter().rev().copied());
            }
        }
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
            if self.expanded.insert(id) {
                self.cache = None
            }
        }
    }
    fn root(&self) -> Option<Id> {
        self.child(Id::ROOT)
    }
    fn child(&self, id: Id) -> Option<Id> {
        self.links.get(&id)?.first().copied()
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
    pub(super) fn parent(&self, id: Id) -> Option<Id> {
        Some(self.rows.get(&id)?.parent)
    }
    pub(super) fn named(&self, parent: Id, name: &str) -> Option<Id> {
        self.links
            .get(&parent)?
            .iter()
            .copied()
            .find(|i| self.rows[i].name.as_ref() == name)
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
    fn after_branch(&self, mut id: Id) -> Option<Id> {
        for _ in 0..self.rows.len() {
            let k = self.rows.get(&id)?;
            if let Some(next) = self.links.get(&k.parent)?.get(k.index + 1) {
                return Some(*next);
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
        let Some(prev) = k
            .index
            .checked_sub(1)
            .and_then(|i| self.links[&k.parent].get(i))
        else {
            return (k.parent != Id::ROOT).then_some(k.parent);
        };
        let mut p = *prev;
        for _ in 0..self.rows.len() {
            if !self.expanded.contains(&p) {
                break;
            }
            let Some(last) = self.links.get(&p).and_then(|s| s.last()) else {
                break;
            };
            p = *last;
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
        self.cache = None;
        self.chosen = Some(id);
        if self.rows.get(&id).is_some_and(|k| k.folder) && !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
    }
    pub fn navigate(&mut self, key: KeyPress, limit: usize) {
        let Some(id) = self.chosen.filter(|&x| self.depth(x).is_some()) else {
            let [prev, next] = std::mem::take(&mut self.gap);
            let pair = if key == KeyPress::Up {
                [prev, next]
            } else {
                [next, prev]
            };
            self.chosen = pair
                .into_iter()
                .flatten()
                .find(|&id| self.depth(id).is_some())
                .or(self.first)
                .or_else(|| self.root());
            if let Some(n) = self.chosen
                && !self.visible_ids(limit).any(|i| i == n)
            {
                self.first = Some(n)
            }
            return;
        };
        let k = &self.rows[&id];
        if matches!(key, KeyPress::Left | KeyPress::Right) {
            self.cache = None;
        }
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
    pub fn widgets(&mut self, limit: usize) -> impl Iterator<Item = Widget> + '_ {
        if !self.dirty.is_empty() {
            self.arrange()
        }
        if self
            .cache
            .as_ref()
            .is_none_or(|(first, n, _)| *first != self.first || *n != limit)
        {
            self.cache = Some((self.first, limit, self.build(limit).collect()))
        }
        let chosen = self.chosen;
        self.cache
            .as_ref()
            .unwrap()
            .2
            .iter()
            .cloned()
            .map(move |mut w| {
                w.selected = matches!(w.action,Action::Row(id) if Some(id)==chosen);
                w
            })
    }
    fn build(&self, limit: usize) -> impl Iterator<Item = Widget> + '_ {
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
            w.expanded = k.folder.then(|| self.expanded.contains(&id));
            if k.duplicate {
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
    fn comparisons_do_not_define_identity() {
        use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
        fn random(_: &str, _: &str) -> Ordering {
            static STATE: AtomicU32 = AtomicU32::new(29);
            let n = STATE.fetch_add(0x9e3779b9, Relaxed);
            (n ^ (n >> 13)).count_ones().cmp(&16)
        }
        let plain = ["ガ", "カ", "ｶ", "か", "1", "2", "10", "A"];
        for seed in 0..8u32 {
            let mut x = seed.wrapping_mul(0x9e37_79b9) ^ 0x1234_5678;
            let mut next = |n: usize| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as usize % n
            };
            let mut names = BTreeSet::new();
            for _ in 0..1000 {
                let mut n = plain[next(2)].to_string();
                for _ in 0..1 + next(3) {
                    n.push_str(plain[2 + next(6)])
                }
                names.insert(n);
                if names.len() == 24 {
                    break;
                }
            }
            let mut side = Sidebar::new(random);
            for (i, n) in names.iter().enumerate() {
                side.insert(&node(i as u32 + 1, Id::ROOT, NodeKind::Doc, n))
            }
            side.arrange();
            let ids: Vec<_> = side.visible_ids(25).collect();
            assert_eq!(ids.len(), 24);
            assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), 24);
            for id in ids {
                side.replace(id, None)
            }
            assert!(side.links.is_empty());
        }
    }
    #[test]
    fn repeated_frames_reuse_rows() {
        let mut side = Sidebar::new(str::cmp);
        side.insert(&node(1, Id::ROOT, NodeKind::Doc, "test"));
        for _ in 0..3 {
            assert_eq!(side.widgets(5).count(), 1)
        }
        assert_eq!(side.visits.get(), 1);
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
