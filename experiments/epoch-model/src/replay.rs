//! The hot projection. No query here can reach the archive or full judge.
use super::*;
use Kind::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    // Insert strings are stripped. The order index owns their values.
    pub op: Op,
    pub ledger: Set,
    pub replay: Set,
    pub height: usize,
    pub reach: Set,
    pub any: bool,
    pub targets: Vec<Char>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub id: Char,
    pub value: Option<char>,
    parent: Option<Char>,
    left: bool,
    right: Option<Char>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hot {
    pub rows: BTreeMap<Id, Row>,
    pub order: Vec<Cell>,
    pub all: Set,
    // A manual cut can pass a permanent name. Only these historical
    // views may be served below the new start, including through aliases.
    pub(crate) saved: BTreeMap<Id, View>,
}
impl Hot {
    pub fn close(&self, s: Set) -> Set {
        ids(s).fold(s, |a, i| a | self.rows[&i].ledger)
    }
    pub fn heads(&self, s: Set) -> Set {
        ids(s).fold(s, |a, i| a & !self.rows[&i].ledger)
    }
    pub fn project(&self, s: Set, proposal: bool) -> Set {
        let adopted = ids(s).fold(0, |a, i| match self.rows[&i].op.kind {
            Adopt(j) => a | self.close(bit(j)),
            _ => a,
        });
        select(s, |i| {
            self.rows[&i].op.dag == Dag::Repo
                || proposal
                || !self.rows[&i].op.proposal
                || adopted & bit(i) != 0
        })
    }
    pub fn in_dag(&self, s: Set, d: Dag) -> Set {
        select(s, |i| self.rows[&i].op.dag == d)
    }
    pub(crate) fn revoked(&self, s: Set) -> Set {
        ids(s).fold(0, |a, i| match self.rows[&i].op.kind {
            Revoke(j) => a | bit(j),
            _ => a,
        })
    }
    pub fn members(&self, s: Set) -> Set {
        ids(s & !self.revoked(s)).fold(0, |a, i| match self.rows[&i].op.kind {
            Grant(w, _) => a | bit(w as Id),
            _ => a,
        })
    }
    fn state(&self, s: Set) -> View {
        let mut out = View::default();
        let mut off = [0; 128];
        let mut todo = s;
        while todo != 0 {
            let i = 127 - todo.leading_zeros() as Id;
            todo ^= bit(i);
            let r = &self.rows[&i];
            if !r.op.kind.control() {
                continue;
            }
            let on = r.reach & !off[i];
            out.controls.insert(i, (r.op.author, on));
            match r.op.kind {
                Revert(t) => {
                    for j in ids(t) {
                        off[j] |= on
                    }
                }
                Undo(..) => {
                    for j in ids(on) {
                        *out.undone.entry(j).or_default() |= bit(i)
                    }
                }
                _ => unreachable!(),
            }
        }
        out
    }
    pub fn visible_ids(&self, s: Set) -> Vec<Char> {
        let state = self.state(s);
        self.shown(s, &state).map(|c| c.id).collect()
    }
    fn shown<'a>(&'a self, s: Set, state: &View) -> impl Iterator<Item = &'a Cell> {
        let live = select(s, |i| !state.undone.contains_key(&i));
        let deleted: std::collections::BTreeSet<_> = ids(live)
            .flat_map(|i| self.rows[&i].targets.iter().copied())
            .collect();
        self.order
            .iter()
            .filter(move |c| live & bit(c.id.0) != 0 && !deleted.contains(&c.id))
    }
    pub fn view(&self, s: Set) -> View {
        let mut out = self.state(s);
        out.text = self
            .shown(s, &out)
            .map(|c| {
                (
                    c.id,
                    c.value.expect("needed a reclaimed scalar"),
                    self.rows[&c.id.0].op.author,
                )
            })
            .collect();
        let mut moves: Vec<_> = ids(s)
            .filter(|i| matches!(self.rows[i].op.kind, Move(..)) && !out.undone.contains_key(i))
            .collect();
        moves.sort_by_key(|i| (self.rows[i].height, self.rows[i].op.order(*i)));
        for i in moves {
            let Move(n, p, label) = self.rows[&i].op.kind else {
                unreachable!()
            };
            let n = n.unwrap_or(i);
            let mut at = p;
            for _ in 0..=out.tree.len() {
                if at == n {
                    break;
                }
                if let Some(&(next, _)) = out.tree.get(&at) {
                    at = next
                } else {
                    out.tree.insert(n, (p, label));
                    break;
                }
            }
        }
        out
    }
    pub fn observe(&self, eligible: Set, waiting: Set) -> Obs {
        let mut anchors = BTreeMap::new();
        for i in ids(eligible) {
            let op = self.rows[&i].op;
            if let Anchor(heads, alias) = op.kind {
                let view = self
                    .saved
                    .get(&alias.unwrap_or(i))
                    .cloned()
                    .unwrap_or_else(|| self.view(self.project(self.close(heads), op.proposal)));
                anchors.insert(i, view);
            }
        }
        Obs {
            main: self.view(self.project(eligible, false)),
            anchors,
            late: self.all & !eligible,
            waiting,
        }
    }

    pub fn push(&mut self, op: Op) -> Result<Id, Error> {
        let i = self.all.count_ones() as Id;
        self.add(i, op)?;
        Ok(i)
    }
    pub fn add(&mut self, i: Id, op: Op) -> Result<(), Error> {
        self.index(i, op, false, None)
    }

    /// The authenticated chain already includes the net effect of this
    /// primary. Its intent and graph still matter to later checks.
    pub(crate) fn frozen_primary(&mut self, i: Id, op: Op) -> Result<(), Error> {
        assert_eq!(op.kind, Ins(0, ""));
        self.index(i, op, true, None)
    }

    // Draft 2 can void an earlier decision. The ordinary epoch model
    // instead takes the union of all seals visible when signing.
    pub(crate) fn at_start(&mut self, i: Id, op: Op, start: Set) -> Result<(), Error> {
        self.index(i, op, false, Some(start))
    }

    fn index(&mut self, i: Id, mut op: Op, frozen: bool, start: Option<Set>) -> Result<(), Error> {
        use Error as E;
        let deps = op.deps();
        assert!(self.all & bit(i) == 0 && deps < bit(i));
        if deps & !self.all != 0 {
            return Err(E::Dependency);
        }
        if ids(deps).any(|j| self.rows[&j].op.version > op.version) {
            return Err(E::Version);
        }
        let ledger = self.close(deps);
        let replay = ids(op.parents).fold(op.parents, |s, j| s | self.rows[&j].replay);
        if op.parents & !self.in_dag(ledger, op.dag) != 0 {
            return Err(E::Structure);
        }
        if op.parents & !self.project(ledger, op.proposal) != 0 {
            return Err(E::Branch);
        }
        let mut h = 0;
        let mut floor = 0;
        for j in ids(ledger) {
            if let Seal { cut, horizon } = self.rows[&j].op.kind {
                h |= horizon;
                floor |= cut
            }
        }
        let h = start.unwrap_or(h);
        let mut any = false;
        let mut reach = 0;
        match op.kind {
            Undo(a, k) => {
                any = a != op.author;
                reach = select(replay & !h, |j| {
                    let o = self.rows[&j].op;
                    o.kind.primary() && (o.author, o.intent) == (a, k)
                });
            }
            Revert(t) => {
                if t & !replay != 0 {
                    return Err(E::InvalidRevert);
                }
                for j in ids(t) {
                    let r = &self.rows[&j];
                    if !r.op.kind.control() {
                        return Err(E::InvalidRevert);
                    }
                    any |= r.op.author != op.author || r.any;
                    reach |= r.reach & !h;
                }
                if reach == 0 {
                    return Err(E::InvalidRevert);
                }
            }
            Anchor(f, alias) => {
                if f & !ledger != 0
                    || self.heads(f) != f
                    || f & !self.project(ledger, op.proposal) != 0
                {
                    return Err(E::Anchor);
                }
                if let Some(j) = alias {
                    if ledger & bit(j) == 0
                        || !matches!(self.rows[&j].op.kind,Anchor(old,None) if old==f)
                        || self.rows[&j].op.proposal != op.proposal
                    {
                        return Err(E::Anchor);
                    }
                } else if floor & !self.close(f) != 0 {
                    return Err(E::Anchor);
                }
            }
            Revoke(j) if ledger & bit(j) == 0 || !matches!(self.rows[&j].op.kind, Grant(..)) => {
                return Err(E::Structure);
            }
            Adopt(j) if ledger & bit(j) == 0 || !self.rows[&j].op.proposal => {
                return Err(E::Structure);
            }
            _ => (),
        }
        // None means pre-authorized in this slice. A named grant binds
        // one signer to one author, both branches and an undo level.
        if matches!(op.kind, Grant(..) | Revoke(_)) && op.signer != 0 {
            return Err(E::Unauthorized);
        }
        if let Some(g) = op.grant
            && (ledger & bit(g) == 0
                || !matches!(self.rows[&g].op.kind,Grant(a,wide) if a==op.signer && self.rows[&g].op.grant_author==Some(op.author) && (wide||!any))
                || ids(ledger).any(|j| self.rows[&j].op.kind == Revoke(g)))
        {
            return Err(E::Unauthorized);
        }
        let mut targets = vec![];
        match op.kind {
            Undo(..) if reach == 0 => return Err(E::EmptyUndo),
            Move(n, p, _) => {
                for x in n.into_iter().chain((p != ROOT).then_some(p)) {
                    if replay & bit(x) == 0 || !matches!(self.rows[&x].op.kind, Move(None, ..)) {
                        return Err(E::UnknownNode);
                    }
                }
            }
            Del(at, len) => {
                let v = self.visible_ids(replay);
                targets = v.get(at..at.saturating_add(len)).ok_or(E::Range)?.to_vec();
            }
            Ins(at, text) if !frozen => {
                assert!((1..=4).contains(&text.chars().count()));
                let v = self.visible_ids(replay);
                if at > v.len() {
                    return Err(E::Range);
                }
                let left = at.checked_sub(1).map(|k| v[k]);
                let base: Vec<_> = self
                    .order
                    .iter()
                    .filter(|c| replay & bit(c.id.0) != 0)
                    .collect();
                let gap = left.map_or(0, |x| 1 + base.iter().position(|c| c.id == x).unwrap());
                let right = base.get(gap).map(|c| c.id);
                let as_left = base.iter().any(|c| !c.left && c.parent == left);
                let parent = if as_left { Some(right.unwrap()) } else { left };
                let k = self.slot(parent, as_left, right, op.order(i));
                self.order.splice(
                    k..k,
                    text.chars().enumerate().map(|(offset, value)| Cell {
                        id: (i, offset),
                        value: Some(value),
                        right,
                        left: offset == 0 && as_left,
                        parent: if offset == 0 {
                            parent
                        } else {
                            Some((i, offset - 1))
                        },
                    }),
                );
                op.kind = Ins(at, "");
            }
            _ => (),
        }
        let height = 1 + ids(op.parents)
            .map(|j| self.rows[&j].height)
            .max()
            .unwrap_or(0);
        self.rows.insert(
            i,
            Row {
                op,
                ledger,
                replay,
                height,
                reach,
                any,
                targets,
            },
        );
        self.all |= bit(i);
        Ok(())
    }

    // D162 probe. Start with a chain, independent of the old origins
    // and tombstones. Preserve even noncontiguous offsets in one insert.
    pub(crate) fn chain(&mut self, text: &[(Char, char, u8)]) {
        let mut parent = None;
        self.order.clear();
        for &(id, value, _) in text {
            self.order.push(Cell {
                id,
                value: Some(value),
                parent,
                left: false,
                right: None,
            });
            parent = Some(id);
        }
    }

    // Jump whole sibling subtrees, including their invisible left children.
    fn slot(&self, parent: Option<Char>, left: bool, right: Option<Char>, i: Id) -> usize {
        let at = |id| self.order.iter().position(|c| c.id == id).unwrap();
        let rank = |id: Option<Char>| std::cmp::Reverse(id.map_or(usize::MAX, at));
        let mut k = parent.map_or(0, |p| at(p) + usize::from(!left));
        let below = |mut child: Char, root: Char| {
            for _ in 0..=self.order.len() {
                if child == root {
                    return true;
                }
                let Some(p) = self.order[at(child)].parent else {
                    return false;
                };
                child = p
            }
            unreachable!()
        };
        for c in self
            .order
            .iter()
            .filter(|c| c.parent == parent && c.left == left)
        {
            let sibling = self.rows[&c.id.0].op.order(c.id.0);
            if (left && sibling > i) || (!left && (rank(c.right), sibling) > (rank(right), i)) {
                return self.order.iter().position(|x| below(x.id, c.id)).unwrap();
            }
            if !left {
                k = 1 + self.order.iter().rposition(|x| below(x.id, c.id)).unwrap()
            }
        }
        k
    }
}
