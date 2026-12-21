//! Each query borrows a single snapshot and one L or R index.
use super::super::disk::{Key, Rows, Value};
use super::map::{self, Aggregate, Build, Inclusive, Maxima};
use super::trie::{self, Id, Node, Nodes};
use super::{Index, Query, Result, Row, StoreError};
use deve_model::{Frontier, OpId};
use redb::ReadableTable;

struct MapNodes<'a, Q>(&'a Q);
impl<T: ReadableTable<Key, Value>> Nodes for MapNodes<'_, Query<'_, T>> {
    fn node(&self, id: Id) -> Result<Node> {
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        self.0.count(|w| w.map_node_rows += 1);
        self.0.node(id)
    }
}

enum Mode {
    Probes,
    Lazy {
        spent: usize,
        threshold: usize,
        first: Option<OpId>,
        members: Option<Build<Inclusive>>,
    },
    Ready(Inclusive),
}

/// Reusable membership at a single cut. The map is private until complete.
pub struct FrontierQuery<'a, T> {
    query: Query<'a, T>,
    members: &'a Frontier,
    budget: usize,
    mode: Mode,
}

impl<'a, T: ReadableTable<Key, Value>> FrontierQuery<'a, T> {
    pub(in crate::store) fn new(rows: &'a Rows<T>, index: Index, members: &'a Frontier) -> Self {
        let budget = map::budget();
        let query = Query::new(rows, index);
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        let query = query.measured();
        Self {
            query,
            members,
            budget,
            mode: if budget == 0 || members.is_empty() {
                Mode::Probes
            } else {
                Mode::Lazy {
                    spent: 0,
                    threshold: members.len(),
                    first: None,
                    members: None,
                }
            },
        }
    }

    pub(in crate::store) fn bound_to(&self, members: &Frontier) -> bool {
        std::ptr::eq(self.members, members)
    }

    #[cfg(any(feature = "testkit", feature = "store-metrics"))]
    /// Fetch counts for the lifetime of this query.
    pub fn work(&self) -> super::super::QueryWork {
        self.query.work()
    }

    #[cfg(feature = "testkit")]
    pub(in crate::store) fn take_work(&self) -> super::super::QueryWork {
        self.query.take_work()
    }

    fn size(&self, row: Row) -> Result<usize> {
        let Some(root) = row.root else { return Ok(0) };
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        self.query.count(|w| w.size_rows += 1);
        let leaves = self.query.node(root)?.size();
        Ok(usize::try_from(leaves.saturating_mul(2) - 1).unwrap_or(usize::MAX))
    }

    fn prepare<A: Aggregate>(
        &self,
        mut sizes: Option<(OpId, &mut usize)>,
    ) -> Result<Option<Build<A>>> {
        let Some(mut build) = Build::new(self.members.len(), self.budget) else {
            return Ok(None);
        };
        for &id in self.members.iter() {
            #[cfg(any(feature = "testkit", feature = "store-metrics"))]
            self.query.count(|w| w.map_op_rows += 1);
            let row = self.query.row(id)?;
            if !build.member(id, row) {
                return Ok(None);
            }
            if let Some((first, total)) = &mut sizes
                && *first != id
            {
                **total = total.saturating_add(self.size(row)?);
            }
        }
        Ok(Some(build))
    }

    pub(in crate::store) fn maxima(&self) -> Result<Option<Frontier>> {
        let Some(build) = self.prepare::<Maxima>(None)? else {
            return Ok(None);
        };
        Ok(build.finish(&MapNodes(&self.query))?.map(Maxima::finish))
    }

    fn complete(&mut self, build: Build<Inclusive>) -> Result<()> {
        self.mode = match build.finish(&MapNodes(&self.query))? {
            Some(map) => Mode::Ready(map),
            None => Mode::Probes,
        };
        Ok(())
    }

    pub(in crate::store) fn eager(&mut self) -> Result<()> {
        if !matches!(self.mode, Mode::Lazy { .. }) {
            return Ok(());
        }
        let Mode::Lazy { members, .. } = std::mem::replace(&mut self.mode, Mode::Probes) else {
            unreachable!()
        };
        if let Some(build) = match members {
            Some(build) => Some(build),
            None => self.prepare(None)?,
        } {
            self.complete(build)?;
        }
        Ok(())
    }

    // Reconsider within a path, too. Size the already fetched head first:
    // its root alone may suffice to postpone all remaining work. Reuse
    // the member pass for the remaining sizes (at most n extra node reads).
    fn charge(&mut self, reads: usize, head: OpId, row: Row) -> Result<()> {
        let Mode::Lazy {
            spent, threshold, ..
        } = &mut self.mode
        else {
            return Ok(());
        };
        *spent = spent.saturating_add(reads);
        if *spent <= *threshold {
            return Ok(());
        }
        let Mode::Lazy {
            spent,
            mut threshold,
            mut first,
            mut members,
        } = std::mem::replace(&mut self.mode, Mode::Probes)
        else {
            unreachable!()
        };
        let cap = self
            .members
            .len()
            .saturating_add(map::node_limit(self.budget));
        if first.is_none() {
            first = Some(head);
            threshold = threshold.saturating_add(self.size(row)?).min(cap);
        }
        if spent > threshold && members.is_none() {
            let sizes = first.map(|id| (id, &mut threshold));
            let Some(build) = self.prepare(sizes)? else {
                return Ok(());
            };
            threshold = threshold.min(cap);
            members = Some(build);
        }
        if spent > threshold {
            return self.complete(members.expect("member pass completed"));
        }
        self.mode = Mode::Lazy {
            spent,
            threshold,
            first,
            members,
        };
        Ok(())
    }

    fn probe(&mut self, head: OpId, target: Row, target_reads: usize) -> Result<bool> {
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        self.query.count(|w| w.probes += 1);
        let row = self.query.row(head)?;
        self.charge(1 + target_reads, head, row)?;
        if let Mode::Ready(map) = &self.mode {
            return Ok(map.contains(target));
        }
        if row.chain == target.chain {
            return Ok(row.pos >= target.pos);
        }
        let found = trie::get_with(row.root, target.chain, |id| {
            // A further fetch would exceed the threshold. If the build
            // cannot finish, resume at this very node.
            self.charge(1, head, row)?;
            if matches!(self.mode, Mode::Ready(_)) {
                return Ok(None);
            }
            self.query.node(id).map(Some)
        })?;
        Ok(match &self.mode {
            Mode::Ready(map) => map.contains(target),
            _ => found.is_some_and(|pos| pos >= target.pos),
        })
    }

    /// Inclusive membership, or None for a non-admitted target.
    pub fn contains(&mut self, id: OpId) -> Result<Option<bool>> {
        self.counted(id, &mut 0)
    }

    pub(in crate::store) fn counted(&mut self, id: OpId, probes: &mut u64) -> Result<Option<bool>> {
        let Some(target) = self.query.target(id)? else {
            return Ok(None);
        };
        if self.members.contains(&id) {
            return Ok(Some(true));
        }
        self.lookup(target, probes).map(Some)
    }

    pub(in crate::store) fn replay(&mut self, id: OpId) -> Result<bool> {
        self.contains(id)?
            .ok_or(StoreError::StoreCorrupt("replay candidate"))
    }

    pub(in crate::store) fn view(&mut self, id: OpId, probes: &mut u64) -> Result<bool> {
        let target = self
            .query
            .target(id)?
            .ok_or(StoreError::StoreCorrupt("view candidate"))?;
        self.lookup(target, probes)
    }

    fn lookup(&mut self, target: Row, probes: &mut u64) -> Result<bool> {
        if let Mode::Ready(map) = &self.mode {
            *probes += 1;
            return Ok(map.contains(target));
        }
        for (i, &head) in self.members.iter().enumerate() {
            *probes += 1;
            if self.probe(head, target, usize::from(i == 0))? {
                return Ok(true);
            }
            if let Mode::Ready(map) = &self.mode {
                return Ok(map.contains(target));
            }
        }
        Ok(false)
    }

    // A control prunes by height. At its old comparison limit, attempt
    // completion once before handing over to the original history walk.
    pub(in crate::store) fn control(
        &mut self,
        id: OpId,
        higher: impl Iterator<Item = OpId>,
        probes: &mut usize,
    ) -> Result<Option<bool>> {
        let target = self
            .query
            .target(id)?
            .ok_or(StoreError::StoreCorrupt("missing base dependency"))?;
        if let Mode::Ready(map) = &self.mode {
            return Ok(Some(map.contains(target)));
        }
        for (i, head) in higher.enumerate() {
            if *probes == 0 {
                self.eager()?;
                return Ok(match &self.mode {
                    Mode::Ready(map) => Some(map.contains(target)),
                    _ => None,
                });
            }
            *probes -= 1;
            if self.probe(head, target, usize::from(i == 0))? {
                return Ok(Some(true));
            }
            if let Mode::Ready(map) = &self.mode {
                return Ok(Some(map.contains(target)));
            }
        }
        Ok(Some(false))
    }
}
