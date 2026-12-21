//! redb adapter for the two indexes, with transaction-local merge drafts.

use super::super::bytes::{self, Reader};
use super::super::disk::{Key, Rows, Tab, Value, WriteRows};
use super::super::{Result, StoreError};
use super::trie::{self, Id, Node, Nodes, WriteNodes};
use super::{Check, Choice, Dependency, IndexRows, Row, advance, covers, first_revocation, push};
use crate::State;
use deve_model::{Frontier, Op, OpId, Payload};
use redb::ReadableTable;
#[cfg(any(feature = "testkit", feature = "store-metrics"))]
use {super::super::QueryWork, std::cell::Cell};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::store) enum Index {
    L,
    R,
}

impl Index {
    #[cfg(feature = "store-metrics")]
    pub(in crate::store) fn has_allocation_counter(self, key: &[u8]) -> bool {
        let (node, chain) = self.counters();
        key == node || key == chain
    }

    #[cfg(feature = "store-metrics")]
    pub(in crate::store) fn allocation(
        self,
        rows: &super::super::disk::ReadRows,
    ) -> Result<[u64; 6]> {
        use redb::ReadableTableMetadata;

        let (op, node, chain) = self.tables();
        let (next_node, next_chain) = self.counters();
        let mut lengths = 0u64;
        for entry in rows[chain].iter()? {
            let (_, value) = entry?;
            lengths = lengths
                .checked_add(number(value.value())?)
                .ok_or(StoreError::CounterOverflow)?;
        }
        Ok([
            rows[op].len()?,
            rows[chain].len()?,
            rows[node].len()?,
            lengths,
            number(rows.required(Tab::Counters, next_chain)?.value())?,
            number(rows.required(Tab::Counters, next_node)?.value())?,
        ])
    }

    fn tables(self) -> (Tab, Tab, Tab) {
        match self {
            Self::L => (Tab::ReachLOp, Tab::ReachLNode, Tab::ReachLChain),
            Self::R => (Tab::ReachROp, Tab::ReachRNode, Tab::ReachRChain),
        }
    }

    fn counters(self) -> (&'static [u8], &'static [u8]) {
        match self {
            Self::L => (b"reach_L_next_node", b"reach_L_next_chain"),
            Self::R => (b"reach_R_next_node", b"reach_R_next_chain"),
        }
    }

    fn deps(self, op: &Op) -> impl Iterator<Item = &OpId> {
        op.parents.iter().chain(
            (self == Self::L)
                .then(|| op.auth_deps.iter())
                .into_iter()
                .flatten(),
        )
    }
}

fn number(value: &[u8]) -> Result<u64> {
    Ok(u64::from_be_bytes(bytes::fixed(bytes::payload(value)?)?))
}

fn put_number(rows: &mut WriteRows<'_>, tab: Tab, key: &[u8], number: u64) -> Result<()> {
    let mut value = [1; 9];
    value[1..].copy_from_slice(&number.to_be_bytes());
    rows.put(tab, key, &value)
}

pub(in crate::store) fn reset(rows: &mut WriteRows<'_>) -> Result<()> {
    for index in [Index::L, Index::R] {
        let (node, chain) = index.counters();
        put_number(rows, Tab::Counters, node, 0)?;
        put_number(rows, Tab::Counters, chain, 0)?;
    }
    Ok(())
}

fn read_op<T: ReadableTable<Key, Value>>(rows: &Rows<T>, tab: Tab, id: OpId) -> Result<Row> {
    let value = rows.required(tab, &id.0)?;
    let mut r = Reader::versioned(value.value())?;
    let row = Row {
        chain: r.u64()?,
        pos: r.u64()?,
        root: r.option(Reader::u64)?,
        leaf: r.option(Reader::u64)?,
    };
    r.finish()?;
    Ok(row)
}

fn read_node<T: ReadableTable<Key, Value>>(rows: &Rows<T>, tab: Tab, id: Id) -> Result<Node> {
    let value = rows.required(tab, &id.to_be_bytes())?;
    let mut r = Reader::versioned(value.value())?;
    let node = match r.u8()? {
        1 => Node::Leaf {
            key: r.u64()?,
            pos: r.u64()?,
        },
        2 => {
            let prefix = r.u64()?;
            let bit = r.u8()?;
            let left = r.u64()?;
            let right = r.u64()?;
            let size = r.u64()?;
            if bit >= 64
                || trie::prefix(prefix, bit) != prefix
                || left >= id
                || right >= id
                || left == right
                || size < 2
            {
                return Err(StoreError::StoreCorrupt(tab.name()));
            }
            Node::Branch {
                prefix,
                bit,
                left,
                right,
                size,
            }
        }
        _ => return Err(StoreError::StoreCorrupt(tab.name())),
    };
    r.finish()?;
    Ok(node)
}

struct Writer<'a, 'db> {
    rows: &'a mut WriteRows<'db>,
    index: Index,
    // Read lazily and flush once per op, only if it stores any nodes.
    next_node: Option<Id>,
}

impl Nodes for Writer<'_, '_> {
    fn node(&self, id: Id) -> Result<Node> {
        read_node(self.rows, self.index.tables().1, id)
    }
}

impl WriteNodes for Writer<'_, '_> {
    type Op = OpId;

    fn allocate(&mut self, node: Node) -> Result<Id> {
        let id = match self.next_node {
            Some(id) => id,
            None => number(
                self.rows
                    .required(Tab::Counters, self.index.counters().0)?
                    .value(),
            )?,
        };
        self.next_node = Some(advance(id)?);
        let mut w = bytes::writer(35);
        match node {
            Node::Leaf { key, pos } => {
                w.u8(1);
                w.u64(key);
                w.u64(pos);
            }
            Node::Branch {
                prefix,
                bit,
                left,
                right,
                size,
            } => {
                w.u8(2);
                w.u64(prefix);
                w.u8(bit);
                w.u64(left);
                w.u64(right);
                w.u64(size);
            }
        }
        self.rows
            .put(self.index.tables().1, &id.to_be_bytes(), &w.finish())?;
        #[cfg(feature = "testkit")]
        crate::store::crash::count_hook(|c| c.trie_nodes += 1);
        Ok(id)
    }

    fn remember_leaf(&mut self, op: OpId, id: Id) -> Result<()> {
        let mut row = self.row(op)?;
        row.leaf = Some(id);
        self.put_row(op, row)
    }
}

impl IndexRows for Writer<'_, '_> {
    fn row(&self, id: OpId) -> Result<Row> {
        read_op(self.rows, self.index.tables().0, id)
    }

    fn chain_len(&self, chain: u64) -> Result<u64> {
        number(
            self.rows
                .required(self.index.tables().2, &chain.to_be_bytes())?
                .value(),
        )
    }

    fn new_chain(&mut self) -> Result<u64> {
        let key = self.index.counters().1;
        let next = number(self.rows.required(Tab::Counters, key)?.value())?;
        put_number(self.rows, Tab::Counters, key, advance(next)?)?;
        Ok(next)
    }

    fn put_row(&mut self, id: OpId, row: Row) -> Result<()> {
        let mut w = bytes::writer(35);
        w.u64(row.chain);
        w.u64(row.pos);
        bytes::put_time(&mut w, row.root);
        bytes::put_time(&mut w, row.leaf);
        self.rows.put(self.index.tables().0, &id.0, &w.finish())
    }

    fn put_len(&mut self, chain: u64, len: u64) -> Result<()> {
        put_number(self.rows, self.index.tables().2, &chain.to_be_bytes(), len)
    }
}

pub(in crate::store) fn admit(rows: &mut WriteRows<'_>, id: OpId, op: &Op) -> Result<()> {
    let parents = op
        .parents
        .iter()
        .map(|&id| {
            let seq = rows
                .record(&id)?
                .and_then(|r| r.seq)
                .ok_or(StoreError::StoreCorrupt("reach parent sequence"))?;
            Ok(Dependency { id, seq: Some(seq) })
        })
        .collect::<Result<Vec<_>>>()?;
    for index in [Index::L, Index::R] {
        let auth = (index == Index::L)
            .then(|| op.auth_deps.iter())
            .into_iter()
            .flatten()
            .map(|&id| Dependency { id, seq: None });
        let mut writer = Writer {
            rows,
            index,
            next_node: None,
        };
        let row = push(
            &mut writer,
            id,
            parents.iter().copied().chain(auth),
            Choice::Policy,
        )?;
        if let Some(next) = writer.next_node {
            put_number(rows, Tab::Counters, index.counters().0, next)?;
        }
        if index == Index::L
            && let Payload::Revocation(revocation) = &op.payload
        {
            let mut key = [0; 40];
            key[..32].copy_from_slice(&revocation.grant.0);
            key[32..].copy_from_slice(&row.chain.to_be_bytes());
            let prior = rows[Tab::ReachLRevoke]
                .get(key.as_slice())?
                .map(|v| number(v.value()))
                .transpose()?;
            let first = first_revocation(prior, row.pos);
            if prior != Some(first) {
                put_number(rows, Tab::ReachLRevoke, &key, first)?;
            }
        }
    }
    Ok(())
}

// Nodes are allocated in postorder from the final root. Older subtrees are
// closed. The root's separate leaf memo can be populated by a later op.
// The per-op cost does not attribute reach_L_revoke rows. The reporter
// includes that table in the final logical-byte sum and fails reconciliation
// if it contains any rows.
#[cfg(feature = "store-metrics")]
pub(in crate::store) fn measure_index_op(
    rows: &super::super::disk::ReadRows,
    index: Index,
    id: OpId,
    next: &mut u64,
) -> Result<[u64; 3]> {
    fn visit(
        rows: &super::super::disk::ReadRows,
        table: Tab,
        id: u64,
        next: &mut u64,
        counts: &mut [u64; 2],
    ) -> Result<()> {
        if id < *next {
            return Ok(());
        }
        let node = read_node(rows, table, id)?;
        let k = match node {
            Node::Leaf { .. } => 0,
            Node::Branch { left, right, .. } => {
                visit(rows, table, left, next, counts)?;
                visit(rows, table, right, next, counts)?;
                1
            }
        };
        if id != *next {
            return Err(StoreError::StoreCorrupt("reach measurement order"));
        }
        *next = advance(id)?;
        counts[k] += 1;
        Ok(())
    }
    let (op_table, nodes, _) = index.tables();
    let row = read_op(rows, op_table, id)?;
    let mut counts = [0; 2];
    if let Some(root) = row.root {
        visit(rows, nodes, root, next, &mut counts)?;
    }
    let [leaves, branches] = counts;
    let logical = 51
        + 8 * u64::from(row.root.is_some())
        + 34 * leaves
        + 43 * branches
        + 17 * u64::from(row.pos == 0);
    Ok([leaves, branches, logical])
}

/// A single probe uses this adapter. Only its own row and node fetches
/// contribute to the index-read counters.
pub(in crate::store) struct Query<'a, T> {
    pub(super) rows: &'a Rows<T>,
    index: Index,
    #[cfg(any(feature = "testkit", feature = "store-metrics"))]
    work: Option<Cell<QueryWork>>,
}

impl<T: ReadableTable<Key, Value>> Nodes for Query<'_, T> {
    fn node(&self, id: Id) -> Result<Node> {
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        self.count(|w| w.node_rows += 1);
        #[cfg(feature = "testkit")]
        crate::store::crash::count_hook(|c| c.reach_nodes += 1);
        read_node(self.rows, self.index.tables().1, id)
    }
}

impl<'a, T: ReadableTable<Key, Value>> Query<'a, T> {
    pub(in crate::store) fn new(rows: &'a Rows<T>, index: Index) -> Self {
        Self {
            rows,
            index,
            #[cfg(any(feature = "testkit", feature = "store-metrics"))]
            work: None,
        }
    }

    #[cfg(any(feature = "testkit", feature = "store-metrics"))]
    pub(in crate::store) fn measured(mut self) -> Self {
        self.work = Some(Cell::default());
        self
    }

    #[cfg(any(feature = "testkit", feature = "store-metrics"))]
    pub(in crate::store) fn work(&self) -> QueryWork {
        self.work
            .as_ref()
            .map_or_else(QueryWork::default, Cell::get)
    }

    #[cfg(any(feature = "testkit", feature = "store-metrics"))]
    pub(super) fn count(&self, f: impl FnOnce(&mut QueryWork)) {
        if let Some(work) = &self.work {
            let mut w = work.get();
            f(&mut w);
            work.set(w);
        }
    }

    pub(super) fn row(&self, id: OpId) -> Result<Row> {
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        self.count(|w| w.op_rows += 1);
        #[cfg(feature = "testkit")]
        crate::store::crash::count_hook(|c| c.reach_rows += 1);
        read_op(self.rows, self.index.tables().0, id)
    }

    pub(in crate::store) fn member(&self, op: &Op, target: OpId) -> Result<bool> {
        let Some(row) = self.target(target)? else {
            return Ok(false);
        };
        if op.parents.contains(&target)
            || (self.index == Index::L && op.auth_deps.contains(&target))
        {
            return Ok(true);
        }
        self.below_dependencies(op, row.chain, row.pos)
    }

    /// For a known positive non-direct query, does its proof require a trie hit?
    #[cfg(feature = "store-metrics")]
    pub(in crate::store) fn metrics_requires_trie_hit(
        &self,
        op: &Op,
        target: OpId,
    ) -> Result<bool> {
        let row = self.row(target)?;
        for &dep in self.index.deps(op) {
            let dep = self.row(dep)?;
            if dep.chain == row.chain && dep.pos >= row.pos {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn target(&self, target: OpId) -> Result<Option<Row>> {
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        self.count(|w| w.primary_states += 1);
        if self
            .rows
            .record(&target)?
            .is_some_and(|r| r.state == State::Admitted)
        {
            return self.row(target).map(Some);
        }
        Ok(None)
    }

    #[cfg(feature = "testkit")]
    pub(super) fn take_work(&self) -> QueryWork {
        self.work
            .as_ref()
            .map_or_else(QueryWork::default, Cell::take)
    }

    // Strict replay membership from 7a45b8a46.
    #[cfg(feature = "testkit")]
    pub(in crate::store) fn pre_d78_replay(&self, op: &Op, target: OpId) -> Result<bool> {
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        self.count(|w| w.primary_states += 1);
        if !self
            .rows
            .record(&target)?
            .is_some_and(|r| r.state == State::Admitted)
        {
            return Err(StoreError::StoreCorrupt("replay candidate"));
        }
        let row = self.row(target)?;
        if op.parents.contains(&target)
            || (self.index == Index::L && op.auth_deps.contains(&target))
        {
            return Ok(true);
        }
        self.below_dependencies(op, row.chain, row.pos)
    }

    fn below_dependencies(&self, op: &Op, chain: u64, pos: u64) -> Result<bool> {
        for &dep in self.index.deps(op) {
            #[cfg(any(feature = "testkit", feature = "store-metrics"))]
            self.count(|w| w.probes += 1);
            if covers(self, self.row(dep)?, chain, pos)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in crate::store) fn revoked(&self, op: &Op, grant: OpId) -> Result<bool> {
        debug_assert_eq!(self.index, Index::L);
        let mut first = [0; 40];
        first[..32].copy_from_slice(&grant.0);
        let mut last = first;
        last[32..].fill(255);
        for entry in self.rows[Tab::ReachLRevoke].range(first.as_slice()..=last.as_slice())? {
            let (key, value) = entry?;
            #[cfg(any(feature = "testkit", feature = "store-metrics"))]
            self.count(|w| w.revocation_rows += 1);
            let key = bytes::fixed::<40>(key.value())?;
            let chain = u64::from_be_bytes(bytes::fixed(&key[32..])?);
            if self.below_dependencies(op, chain, number(value.value())?)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in crate::store) fn antichain(
        &self,
        frontier: &Frontier,
        force: Option<Check>,
    ) -> Result<bool> {
        debug_assert_eq!(self.index, Index::L);
        let members = frontier
            .iter()
            .map(|&id| self.row(id))
            .collect::<Result<Vec<_>>>()?;
        let check = match force {
            Some(check) => check,
            None => super::antichain_choice(self, &members)?,
        };
        #[cfg(any(feature = "testkit", feature = "store-metrics"))]
        self.count(|w| w.scan = Some(check == Check::Scan));
        super::antichain(
            self,
            &members,
            check,
            || {
                #[cfg(any(feature = "testkit", feature = "store-metrics"))]
                self.count(|w| match check {
                    Check::Scan => w.scan_entries += 1,
                    Check::Literal => w.literal_lookups += 1,
                });
            },
            #[cfg(test)]
            false,
        )
    }

    /// Both IDs come from admitted head rows on distinct branches.
    pub(in crate::store) fn head_covers(&self, head: OpId, ancestor: OpId) -> Result<bool> {
        let target = self.row(ancestor)?;
        covers(self, self.row(head)?, target.chain, target.pos)
    }
}
