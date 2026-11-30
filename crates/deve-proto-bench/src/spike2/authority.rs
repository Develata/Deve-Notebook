//! The authority index (`docs/work/1b-b6.md`, "The authority index").
//!
//! # Definition
//!
//! For an admitted op `o`, `S(o)` is the set of `Grant` and `Revocation`
//! ops (the *governance* ops) in `ledger_past(o)`. It is built at admission
//! from the dependencies:
//!
//! ```text
//! S(o) = ⋃_{d ∈ deps(o)} T(d),   T(d) = S(d) ∪ ({d} if d is governance)
//! ```
//!
//! **Correctness, by induction on admission order.** `ledger_past(o) =
//! ⋃_d ({d} ∪ ledger_past(d))` over `deps(o) = parents ∪ auth_deps`, and
//! every `d` was admitted before `o` (stage 7), so `S(d)` is already the
//! set of governance ops of `ledger_past(d)`. Intersecting both sides with
//! the governance ops gives the formula.
//!
//! # Representation
//!
//! - Each admitted governance op gets a dense *governance index* (`u32`),
//!   in admission order.
//! - A summary is a strictly increasing list of governance indices. The
//!   distinct summaries are interned: summary id `0` is the empty set, and
//!   every other id is the position of its list in `sets`.
//! - Each op's header stores its summary id ([`crate::spike2::store::Header`]).
//! - `with_self[i]` is the id of `T(g)` for governance op `i`.
//! - `unions` caches `union(a, b)` by the unordered pair `(min, max)`.
//!
//! **Invariant (interning).** `sets` has no two equal lists, and
//! `interned[sets[i]] = i` for every `i`. So two ops have the same summary
//! iff they have the same summary id, and `S(o)` costs O(deps) cache hits
//! once its union is cached. New ids appear only when a governance op is
//! admitted and later ops come to include it.
//!
//! **Determinism.** Ids are assigned in the order summaries are first
//! interned, which is the writer's admission order; no `HashMap` iteration
//! reaches an id. The table is persisted in `meta` (`authority`), so a
//! reopened database reads the ids its headers name.

use anyhow::{Context, Result, bail};
use deve_model::{Grant, OpId};
use std::collections::HashMap;

/// A governance op's body, as stage 9 and 10 read it.
#[derive(Clone, Debug)]
pub enum GovBody {
    /// A grant.
    Grant(Grant),
    /// A revocation of the named op.
    Revocation(OpId),
}

/// The authority index (module docs).
#[derive(Clone, Debug)]
pub struct Authority {
    gov: Vec<(OpId, GovBody)>,
    gov_index: HashMap<OpId, u32>,
    sets: Vec<Box<[u32]>>,
    interned: HashMap<Box<[u32]>, u32>,
    unions: HashMap<(u32, u32), u32>,
    with_self: Vec<u32>,
    dirty: bool,
}

impl Default for Authority {
    fn default() -> Self {
        let empty: Box<[u32]> = Box::new([]);
        let mut interned = HashMap::new();
        interned.insert(empty.clone(), 0);
        Self {
            gov: Vec::new(),
            gov_index: HashMap::new(),
            sets: vec![empty],
            interned,
            unions: HashMap::new(),
            with_self: Vec::new(),
            dirty: false,
        }
    }
}

impl Authority {
    /// The summary id of the empty set.
    pub const EMPTY: u32 = 0;

    /// The governance index of `id`, if it is an admitted governance op.
    pub fn gov_index(&self, id: &OpId) -> Option<u32> {
        self.gov_index.get(id).copied()
    }

    /// The governance op of index `i`.
    pub fn gov(&self, i: u32) -> &(OpId, GovBody) {
        &self.gov[i as usize]
    }

    /// The members of summary `s`, ascending.
    pub fn set(&self, s: u32) -> &[u32] {
        &self.sets[s as usize]
    }

    /// Whether governance op `i` is in summary `s`. O(log |s|).
    pub fn contains(&self, s: u32, i: u32) -> bool {
        self.set(s).binary_search(&i).is_ok()
    }

    /// The number of distinct summaries.
    pub fn summaries(&self) -> usize {
        self.sets.len()
    }

    /// The number of admitted governance ops.
    pub fn governance_ops(&self) -> usize {
        self.gov.len()
    }

    /// The id of `list`, interning it if new. **Precondition:** `list` is
    /// strictly increasing.
    fn intern(&mut self, list: Vec<u32>) -> u32 {
        debug_assert!(list.windows(2).all(|w| w[0] < w[1]));
        let list = list.into_boxed_slice();
        if let Some(&id) = self.interned.get(&list) {
            return id;
        }
        let id = u32::try_from(self.sets.len()).expect("fewer than 2^32 summaries");
        self.sets.push(list.clone());
        self.interned.insert(list, id);
        self.dirty = true;
        id
    }

    /// The id of `set(a) ∪ set(b)`. O(1) on a cache hit, else a merge of
    /// the two sorted lists, O(|a| + |b|).
    pub fn union(&mut self, a: u32, b: u32) -> u32 {
        if a == b || b == Self::EMPTY {
            return a;
        }
        if a == Self::EMPTY {
            return b;
        }
        let key = (a.min(b), a.max(b));
        if let Some(&u) = self.unions.get(&key) {
            return u;
        }
        let (x, y) = (self.set(a), self.set(b));
        let mut out = Vec::with_capacity(x.len() + y.len());
        let (mut i, mut j) = (0, 0);
        while i < x.len() && j < y.len() {
            match x[i].cmp(&y[j]) {
                std::cmp::Ordering::Less => {
                    out.push(x[i]);
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    out.push(y[j]);
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    out.push(x[i]);
                    i += 1;
                    j += 1;
                }
            }
        }
        out.extend_from_slice(&x[i..]);
        out.extend_from_slice(&y[j..]);
        let u = self.intern(out);
        self.unions.insert(key, u);
        u
    }

    /// `T(d)` for a dependency `d` with summary `s`: `s` itself, or `s ∪
    /// {d}` when `d` is governance op `gov`.
    pub fn contribution(&self, s: u32, gov: Option<u32>) -> u32 {
        gov.map_or(s, |i| self.with_self[i as usize])
    }

    /// Records the admission of governance op `id` with summary `s`, and
    /// returns its governance index. `T(id) = S(id) ∪ {id}` is interned now.
    ///
    /// **Precondition:** `id` is not already a governance op.
    pub fn admit(&mut self, id: OpId, body: GovBody, s: u32) -> u32 {
        debug_assert!(!self.gov_index.contains_key(&id));
        let i = u32::try_from(self.gov.len()).expect("fewer than 2^32 grants");
        self.gov.push((id, body));
        self.gov_index.insert(id, i);
        // `i` is larger than every index in `s`, so appending keeps order.
        let mut t = self.set(s).to_vec();
        t.push(i);
        let t = self.intern(t);
        self.with_self.push(t);
        self.dirty = true;
        i
    }

    /// Whether the table changed since the last [`Authority::take_dirty`].
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// The persisted form: `u32 n ‖ n × OpId ‖ u32 m ‖ m × (u32 len ‖ len ×
    /// u32)` for the governance ops and the summaries, and `with_self` as
    /// `n × u32`. Bodies are not stored here: they are read back from the
    /// ops' frames.
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&(self.gov.len() as u32).to_be_bytes());
        for (id, _) in &self.gov {
            v.extend_from_slice(&id.0);
        }
        v.extend_from_slice(&(self.sets.len() as u32).to_be_bytes());
        for s in &self.sets {
            v.extend_from_slice(&(s.len() as u32).to_be_bytes());
            for x in s.iter() {
                v.extend_from_slice(&x.to_be_bytes());
            }
        }
        for t in &self.with_self {
            v.extend_from_slice(&t.to_be_bytes());
        }
        v
    }

    /// Rebuilds the index from [`Authority::encode`]'s bytes, reading each
    /// governance op's body with `body`. The union cache starts empty.
    pub fn decode(b: &[u8], mut body: impl FnMut(&OpId) -> Result<GovBody>) -> Result<Self> {
        let mut r = Reader(b);
        let mut a = Self::default();
        a.sets.clear();
        a.interned.clear();
        let n = r.u32()?;
        for i in 0..n {
            let id = OpId(r.bytes32()?);
            a.gov.push((id, body(&id)?));
            a.gov_index.insert(id, i);
        }
        let m = r.u32()?;
        for i in 0..m {
            let len = r.u32()? as usize;
            let mut s = Vec::with_capacity(len);
            for _ in 0..len {
                s.push(r.u32()?);
            }
            let s = s.into_boxed_slice();
            a.interned.insert(s.clone(), i);
            a.sets.push(s);
        }
        if a.sets.first().is_none_or(|s| !s.is_empty()) {
            bail!("summary 0 must be the empty set");
        }
        for _ in 0..n {
            a.with_self.push(r.u32()?);
        }
        if !r.0.is_empty() {
            bail!("trailing bytes in the authority table");
        }
        Ok(a)
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u32(&mut self) -> Result<u32> {
        let (h, t) = self
            .0
            .split_first_chunk::<4>()
            .context("short authority table")?;
        self.0 = t;
        Ok(u32::from_be_bytes(*h))
    }
    fn bytes32(&mut self) -> Result<[u8; 32]> {
        let (h, t) = self
            .0
            .split_first_chunk::<32>()
            .context("short authority table")?;
        self.0 = t;
        Ok(*h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unions_are_interned_and_cached() {
        let mut a = Authority::default();
        let g0 = a.admit(OpId::from_u64(1), GovBody::Revocation(OpId::from_u64(9)), 0);
        let t0 = a.contribution(0, Some(g0));
        let g1 = a.admit(OpId::from_u64(2), GovBody::Revocation(OpId::from_u64(9)), 0);
        let t1 = a.contribution(0, Some(g1));
        let u = a.union(t0, t1);
        assert_eq!(a.set(u), &[0, 1]);
        let n = a.summaries();
        assert_eq!(a.union(t1, t0), u);
        assert_eq!(a.summaries(), n, "a repeated union interns nothing");
        let back =
            Authority::decode(&a.encode(), |_| Ok(GovBody::Revocation(OpId::from_u64(9)))).unwrap();
        assert_eq!(back.sets, a.sets);
        assert_eq!(back.with_self, a.with_self);
        assert_eq!(back.gov_index(&OpId::from_u64(2)), Some(1));
    }
}
