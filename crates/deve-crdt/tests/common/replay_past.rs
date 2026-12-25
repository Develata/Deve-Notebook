//! Reference membership sources for the trusted replay entry
//! (`docs/work/2-p2c.md`, "Tests"): the replay past computed by test code
//! from the test's own event list, never by a kernel.

use deve_crdt::{LogCorrupt, ReplayPast};
use deve_model::{OpId, TextEvent, TextOp, TreeEvent, TreeOp};
use std::collections::{BTreeMap, BTreeSet};

/// The replay past over the parents of the events it was told about: the
/// closure of an event's parents, by a plain graph walk.
#[derive(Clone, Default, Debug)]
pub struct RefPast {
    parents: BTreeMap<OpId, Vec<OpId>>,
    /// Questions answered, for tests that count them independently.
    pub asked: Vec<(OpId, OpId)>,
}

impl RefPast {
    /// Records `id`'s parents. Call before offering the event.
    pub fn add(&mut self, id: OpId, parents: impl IntoIterator<Item = OpId>) {
        self.parents.insert(id, parents.into_iter().collect());
    }

    /// Whether `id` has been recorded.
    pub fn knows(&self, id: OpId) -> bool {
        self.parents.contains_key(&id)
    }

    /// Forgets `id`: a trial registration of an event the entry refused.
    pub fn remove(&mut self, id: OpId) {
        self.parents.remove(&id);
    }

    /// Records a text event's `text_parents`.
    pub fn add_text(&mut self, e: &TextEvent) {
        self.add(e.id, e.text_parents.iter().copied());
    }

    /// Records a tree event's `parents`.
    pub fn add_tree(&mut self, e: &TreeEvent) {
        self.add(e.id, e.parents.iter().copied());
    }

    /// A source for a list of text events.
    pub fn of_text<'a>(events: impl IntoIterator<Item = &'a TextEvent>) -> Self {
        let mut p = Self::default();
        events.into_iter().for_each(|e| p.add_text(e));
        p
    }

    /// A source for a list of tree events.
    pub fn of_tree<'a>(events: impl IntoIterator<Item = &'a TreeEvent>) -> Self {
        let mut p = Self::default();
        events.into_iter().for_each(|e| p.add_tree(e));
        p
    }

    /// Whether `candidate` is in the closure of `event`'s parents.
    pub fn in_past(&self, event: OpId, candidate: OpId) -> bool {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<OpId> = self.parents.get(&event).cloned().unwrap_or_default();
        while let Some(o) = stack.pop() {
            if o == candidate {
                return true;
            }
            if seen.insert(o) {
                stack.extend(self.parents.get(&o).into_iter().flatten().copied());
            }
        }
        false
    }
}

impl ReplayPast for RefPast {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        self.asked.push((event, candidate));
        Ok(self.in_past(event, candidate))
    }
}

/// The application order of accepted events, with each event's replay past
/// as a bit set over indices, for the test's own `k*`
/// (`docs/work/2-p2c.md`, "Where each check goes"; the text kernel's module
/// docs, "critical prefixes").
///
/// Prefix `p` of the order is critical iff every event at index `≥ p` has
/// all of prefix `p` in its replay past. `k*` for a new event `e` is the
/// largest critical prefix contained in `e`'s replay past.
#[derive(Clone, Default, Debug)]
pub struct Applied {
    ids: Vec<OpId>,
    index: BTreeMap<OpId, usize>,
    /// `lead[j]`: the length of the longest prefix of the order inside the
    /// replay past of event `j`.
    lead: Vec<usize>,
    past: Vec<Vec<u64>>,
}

impl Applied {
    fn bits(&self, parents: &[OpId]) -> Vec<u64> {
        let mut b = vec![0u64; self.ids.len().div_ceil(64)];
        for p in parents {
            let Some(&j) = self.index.get(p) else {
                continue;
            };
            for (w, x) in b.iter_mut().zip(&self.past[j]) {
                *w |= x;
            }
            b[j / 64] |= 1 << (j % 64);
        }
        b
    }

    fn lead_of(&self, bits: &[u64]) -> usize {
        (0..self.ids.len())
            .find(|&i| !holds(bits, i))
            .unwrap_or(self.ids.len())
    }

    /// The index of `id` in the order.
    pub fn index(&self, id: &OpId) -> Option<usize> {
        self.index.get(id).copied()
    }

    /// `k*` for an event with `parents`, which is not yet in the order.
    pub fn k_star(&self, parents: &[OpId]) -> usize {
        let lead = self.lead_of(&self.bits(parents));
        // Suffix minima of `lead`: prefix `p` is critical iff every event
        // at index `≥ p` has a lead of at least `p`.
        let n = self.ids.len();
        let mut min = usize::MAX;
        let mut critical = vec![false; n + 1];
        critical[n] = true;
        for p in (0..n).rev() {
            min = min.min(self.lead[p]);
            critical[p] = min >= p;
        }
        (0..=lead.min(n)).rev().find(|&p| critical[p]).unwrap_or(0)
    }

    /// Appends an accepted event.
    pub fn push(&mut self, id: OpId, parents: &[OpId]) {
        let bits = self.bits(parents);
        let lead = self.lead_of(&bits);
        self.index.insert(id, self.ids.len());
        self.ids.push(id);
        self.lead.push(lead);
        self.past.push(bits);
        // Widen every set to the new length.
        let words = self.ids.len().div_ceil(64);
        for b in &mut self.past {
            b.resize(words, 0);
        }
    }
}

/// [`RefPast`] with chosen answers replaced: an incorrect membership source.
#[derive(Clone, Default, Debug)]
pub struct WrongPast {
    /// The exact source underneath.
    pub exact: RefPast,
    /// `(event, candidate) ↦ answer`, overriding the exact one.
    pub overrides: BTreeMap<(OpId, OpId), bool>,
}

impl WrongPast {
    /// Answers `answer` for `candidate` in `event`'s past.
    pub fn set(&mut self, event: OpId, candidate: OpId, answer: bool) {
        self.overrides.insert((event, candidate), answer);
    }
}

impl ReplayPast for WrongPast {
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        match self.overrides.get(&(event, candidate)) {
            Some(&answer) => Ok(answer),
            None => self.exact.contains(event, candidate),
        }
    }
}

/// The longest text cover that the kernel lists (D114).
pub const TEXT_LISTED: usize = 64;

/// The questions the entry must ask `past` for text event `e`, by the
/// test's own `k*` (`Applied`), all about events at or above it. For an
/// `Undo`, first the newest `Undo` of the intent in order of arrival, unless
/// it is a parent; then every insert and delete of the intent that this
/// one's cover does not answer. For a `Revert`, the targets.
pub fn text_questions(applied: &Applied, kept: &[TextEvent], e: &TextEvent) -> Vec<(OpId, OpId)> {
    text_questions_listing(TEXT_LISTED, applied, kept, e)
}

/// [`text_questions`] of a kernel that lists covers of at most `listed`.
pub fn text_questions_listing(
    listed: usize,
    applied: &Applied,
    kept: &[TextEvent],
    e: &TextEvent,
) -> Vec<(OpId, OpId)> {
    let parents: Vec<OpId> = e.text_parents.iter().copied().collect();
    let k = applied.k_star(&parents);
    let index = |o: &OpId| applied.index(o).expect("applied");
    let asked: Vec<OpId> = match &e.op {
        TextOp::Undo { target } => {
            let mut ops: Vec<OpId> = kept
                .iter()
                .filter(|o| matches!(o.op, TextOp::Insert { .. } | TextOp::Delete { .. }))
                .filter(|o| o.author == target.author && o.intent == target.intent)
                .map(|o| o.id)
                .collect();
            ops.sort_by_key(index);
            let newest = kept
                .iter()
                .filter(|u| matches!(&u.op, TextOp::Undo { target: t } if t == target))
                .map(|u| u.id)
                .max_by_key(index);
            let mut asked: Vec<OpId> = newest.into_iter().collect();
            asked.retain(|u| !parents.contains(u));
            let past = applied.bits(&parents);
            let known: Vec<OpId> = match newest.map(|u| index(&u)).filter(|&u| holds(&past, u)) {
                Some(u) => {
                    let covered = ops.iter().filter(|o| holds(&applied.past[u], index(o)));
                    covered.copied().collect()
                }
                None => Vec::new(),
            };
            // A long cover is read back only as the first ops of all. Of two
            // ops, its ends are the list.
            let readable = known.len() <= listed.max(2) || ops.starts_with(&known);
            asked.extend(ops.iter().filter(|o| !(readable && known.contains(o))));
            asked
        }
        TextOp::Revert { targets } => targets.clone(),
        _ => Vec::new(),
    };
    let above = asked.into_iter().filter(|o| index(o) >= k);
    let mut q: Vec<(OpId, OpId)> = above.map(|o| (e.id, o)).collect();
    q.sort();
    q
}

/// Whether a bit set over indices holds `i`.
fn holds(bits: &[u64], i: usize) -> bool {
    bits[i / 64] & (1 << (i % 64)) != 0
}

/// The longest tree cover that the kernel lists (D114).
pub const TREE_LISTED: usize = 8;

/// The questions for tree event `e`, whose predecessors `kept` are in a
/// causal order: for an `Undo`, first the newest `Undo` of the intent, unless
/// it is a parent; then every move of the intent that this one's cover does
/// not answer. For a `Revert`, every target.
pub fn tree_questions(kept: &[TreeEvent], e: &TreeEvent) -> Vec<(OpId, OpId)> {
    tree_questions_listing(TREE_LISTED, kept, e)
}

/// [`tree_questions`] of a kernel that lists covers of at most `listed`.
pub fn tree_questions_listing(
    listed: usize,
    kept: &[TreeEvent],
    e: &TreeEvent,
) -> Vec<(OpId, OpId)> {
    let mut q: Vec<(OpId, OpId)> = match &e.op {
        TreeOp::Undo { target } => {
            let mut past = RefPast::of_tree(kept);
            past.add_tree(e);
            let mut lamport = BTreeMap::new();
            for o in kept {
                let above = o.parents.iter().map(|p| lamport[p]).max();
                lamport.insert(o.id, 1 + above.unwrap_or(0));
            }
            let ts = |o: &OpId| (lamport[o], *o);
            let mut moves: Vec<OpId> = kept
                .iter()
                .filter(|o| matches!(o.op, TreeOp::Move(_)))
                .filter(|o| o.author == target.author && o.intent == target.intent)
                .map(|o| o.id)
                .collect();
            moves.sort_by_key(ts);
            let newest = kept
                .iter()
                .filter(|u| matches!(&u.op, TreeOp::Undo { target: t } if t == target))
                .map(|u| u.id)
                .max_by_key(ts);
            let question = newest.filter(|u| !e.parents.contains(u));
            let mut asked: Vec<OpId> = question.into_iter().collect();
            let known: Vec<OpId> = match newest.filter(|&u| past.in_past(e.id, u)) {
                Some(u) => {
                    let covered = moves.iter().copied().filter(|&o| past.in_past(u, o));
                    covered.collect()
                }
                None => Vec::new(),
            };
            // A long cover is read back only as the first moves of all.
            let readable = known.len() <= listed || moves.starts_with(&known);
            asked.extend(moves.iter().filter(|o| !(readable && known.contains(o))));
            asked.into_iter().map(|o| (e.id, o)).collect()
        }
        TreeOp::Revert { targets } => targets.iter().map(|&t| (e.id, t)).collect(),
        TreeOp::Move(_) => Vec::new(),
    };
    q.sort();
    q
}

/// The questions `past` recorded since `from`, sorted, with their
/// multiplicity.
pub fn asked_since(past: &RefPast, from: usize) -> Vec<(OpId, OpId)> {
    let mut q = past.asked[from..].to_vec();
    q.sort();
    q
}
