//! Full-history oracle. Rebuild the insertion tree from raw events and
//! evaluate each primary's cancellation graph separately. Never read Hot.
use super::*;
use Kind::*;

pub fn ancestors(log: &[Op], mut s: Set, own: bool) -> Set {
    for j in (0..log.len()).rev() {
        if s & bit(j) != 0 {
            s |= if own { log[j].parents } else { log[j].deps() }
        }
    }
    s
}
fn branch(log: &[Op], s: Set, b: bool) -> Set {
    if b {
        return s;
    }
    let mut v = 0;
    for i in ids(s) {
        if log[i].dag == Dag::Repo || !log[i].proposal {
            v |= bit(i)
        }
        if let Adopt(p) = log[i].kind {
            v |= ancestors(log, bit(p), false)
        }
    }
    v
}
#[derive(Default)]
struct Full {
    edges: BTreeMap<Char, (Option<Char>, bool, Option<Char>)>,
    list: Vec<Char>,
    victims: BTreeMap<Id, Vec<Char>>,
    base: Vec<Set>,
    frozen: Vec<Set>,
    depths: Vec<usize>,
}
impl Full {
    fn audit(&self, log: &[Op], s: Set) -> View {
        let mut v = View::default();
        for c in ids(s).filter(|&i| log[i].kind.control()) {
            v.controls.insert(c, (log[c].author, 0));
        }
        for p in ids(s).filter(|&i| log[i].kind.primary()) {
            let mut reaching = 0;
            for &c in v.controls.keys() {
                if self.frozen[c] & bit(p) != 0 {
                    continue;
                }
                let reaches = match log[c].kind {
                    Undo(a, k) => {
                        self.base[c] & bit(p) != 0 && (a, k) == (log[p].author, log[p].intent)
                    }
                    Revert(t) => t & reaching != 0,
                    _ => false,
                };
                if reaches {
                    reaching |= bit(c)
                }
            }
            let mut active = 0;
            for (&c, (_, on)) in v.controls.iter_mut().rev() {
                if reaching & bit(c) == 0 {
                    continue;
                }
                if ids(active).any(|r| matches!(log[r].kind,Revert(t) if t&bit(c)!=0)) {
                    continue;
                }
                active |= bit(c);
                *on |= bit(p);
                if matches!(log[c].kind, Undo(..)) {
                    *v.undone.entry(p).or_default() |= bit(c)
                }
            }
        }
        v
    }
    fn visible(&self, s: Set, v: &View) -> Vec<Char> {
        let enabled = |i| s & bit(i) != 0 && !v.undone.contains_key(&i);
        self.list
            .iter()
            .copied()
            .filter(|c| {
                enabled(c.0)
                    && !self
                        .victims
                        .iter()
                        .any(|(&i, x)| enabled(i) && x.contains(c))
            })
            .collect()
    }
    fn traverse(&self, log: &[Op], parent: Option<Char>, out: &mut Vec<Char>) {
        for side in [true, false] {
            if !side && let Some(id) = parent {
                out.push(id)
            }
            let mut children: Vec<_> = self
                .edges
                .iter()
                .filter(|(_, e)| e.0 == parent && e.1 == side)
                .collect();
            children.sort_by_key(|(id, _)| (log[id.0].order(id.0), id.1));
            if !side {
                children.sort_by_key(|(_, e)| {
                    std::cmp::Reverse(e.2.map_or(usize::MAX, |r| {
                        self.list.iter().position(|x| *x == r).unwrap()
                    }))
                });
            }
            for (&id, _) in children {
                self.traverse(log, Some(id), out)
            }
        }
    }
    fn build(log: &[Op], s: Set) -> Self {
        let mut f = Self::default();
        for (i, o) in log.iter().enumerate() {
            let base = ancestors(log, o.parents, true);
            f.base.push(base);
            let l = ancestors(log, o.deps(), false);
            f.frozen.push(ids(l).fold(0, |a, j| match log[j].kind {
                Seal { horizon, .. } => a | horizon,
                _ => a,
            }));
            // Only the downward closed domain s is guaranteed valid.
            f.depths.push(if s & bit(i) == 0 {
                0
            } else {
                1 + ids(base).map(|p| f.depths[p]).max().unwrap_or(0)
            });
            if s & bit(i) == 0 || !matches!(o.kind, Ins(..) | Del(..)) {
                continue;
            }
            let shown = f.visible(base, &f.audit(log, base));
            match o.kind {
                Del(at, n) => {
                    f.victims.insert(i, shown[at..at + n].to_vec());
                }
                Ins(at, t) => {
                    let mut parent = shown[..at].last().copied();
                    let right = f
                        .list
                        .iter()
                        .filter(|x| base & bit(x.0) != 0)
                        .skip_while(|&&x| parent.is_some() && Some(x) != parent)
                        .nth(usize::from(parent.is_some()))
                        .copied();
                    let mut left = f
                        .edges
                        .iter()
                        .any(|(x, e)| base & bit(x.0) != 0 && e.0 == parent && !e.1);
                    if left {
                        parent = Some(right.unwrap())
                    }
                    for (offset, _) in t.chars().enumerate() {
                        f.edges.insert((i, offset), (parent, left, right));
                        left = false;
                        parent = Some((i, offset));
                    }
                    let mut order = vec![];
                    f.traverse(log, None, &mut order);
                    f.list = order;
                }
                _ => unreachable!(),
            }
        }
        f
    }
    fn view(&self, log: &[Op], s: Set) -> View {
        let mut v = self.audit(log, s);
        for (i, k) in self.visible(s, &v) {
            let Ins(_, t) = log[i].kind else {
                unreachable!()
            };
            v.text
                .push(((i, k), t.chars().nth(k).unwrap(), log[i].author))
        }
        let mut ordered: Vec<_> = ids(s).collect();
        ordered.sort_by_key(|&i| log[i].order(i));
        for h in 1..=self.depths.iter().max().copied().unwrap_or(0) {
            for &i in &ordered {
                let Move(child, p, name) = log[i].kind else {
                    continue;
                };
                if self.depths[i] != h || v.undone.contains_key(&i) {
                    continue;
                }
                let n = child.unwrap_or(i);
                let cycle = std::iter::successors(Some(p), |x| v.tree.get(x).map(|e| e.0))
                    .take(log.len() + 1)
                    .any(|x| x == n);
                if !cycle {
                    v.tree.insert(n, (p, name));
                }
            }
        }
        v
    }
}
pub fn observe(log: &[Op], valid: Set, eligible: Set, waiting: Set) -> Obs {
    assert!(log.len() <= 128 && ancestors(log, valid, false) == valid);
    let f = Full::build(log, valid);
    let mut anchors = BTreeMap::new();
    for i in ids(eligible) {
        if let Anchor(heads, _) = log[i].kind {
            let version = ancestors(log, heads, false);
            anchors.insert(i, f.view(log, branch(log, version, log[i].proposal)));
        }
    }
    Obs {
        main: f.view(log, branch(log, eligible, false)),
        anchors,
        late: valid & !eligible,
        waiting,
    }
}

// For Main, peel revoked leaves in reverse topological order. An old
// grant use survives if any surviving child still needs it. Work with
// the raw graph, independently of the hot union of cached pasts.
fn main_line(log: &[Op], s: Set) -> Set {
    let mut keep = s;
    let mut needed = 0;
    for i in (0..log.len()).rev() {
        if s & bit(i) == 0 {
            continue;
        }
        let op = log[i];
        if needed & bit(i) == 0
            && let Some(g) = op.grant
            && ids(s).any(|j| log[j].kind == Revoke(g))
        {
            keep &= !bit(i);
        } else {
            needed |= op.parents | op.auth;
        }
    }
    keep
}

pub fn eligible(log: &[Op], s: Set, f: Set, rule: epoch::Rule) -> Set {
    if matches!(
        rule,
        epoch::Rule::Unsealed | epoch::Rule::Manual | epoch::Rule::Promise
    ) {
        return s;
    }
    if rule == epoch::Rule::Main {
        return main_line(log, s);
    }
    // For a seal, find violations anywhere in the inclusive past.
    let bad = select(s & !f, |i| {
        let o = log[i];
        if f & !ancestors(log, o.deps(), false) != 0 {
            return true;
        }
        if rule == epoch::Rule::Ledger {
            return false;
        }
        if let Anchor(v, None) = o.kind {
            return f & !ancestors(log, v, false) != 0;
        }
        o.dag != Dag::Repo
            && ids(branch(log, f, o.proposal) & !ancestors(log, o.parents, true))
                .any(|j| log[j].dag == o.dag)
    });
    select(s, |i| ancestors(log, bit(i), false) & bad == 0)
}

// The small manual product can inspect every retained text version,
// including ones that are not ledger cuts (auth edges need not be parents).
pub(crate) fn retained_versions(log: &[Op], h: &replay::Hot, c: Set) -> usize {
    let text = select(h.all, |i| log[i].dag == Dag::Text);
    assert!(log.len() <= 6 && text.count_ones() <= 5);
    let oracle = Full::build(log, h.all);
    let mut checked = 0;
    for s in 0..bit(log.len()) {
        if s & !text == 0 && c & !s == 0 && ancestors(log, s, true) == s {
            assert_eq!(h.view(s), oracle.view(log, s));
            checked += 1;
        }
    }
    checked
}
