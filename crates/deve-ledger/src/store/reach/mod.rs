//! Chain prefix maps for S1. The operation's own position supersedes a
//! possibly stale entry for its chain in the trie.

mod disk;
#[cfg(feature = "store-metrics")]
pub(super) mod measurement;
#[cfg(test)]
mod tests;
mod trie;

#[cfg(feature = "store-metrics")]
pub(super) use disk::measure_index_op;
pub(super) use disk::{Index, Query, admit, reset};

use super::{Result, StoreError};
use std::cmp::Reverse;
use std::collections::HashMap;
use trie::{Id, Link, Merge, Nodes, WriteNodes};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Row {
    chain: u64,
    pos: u64,
    root: Option<Id>,
    leaf: Option<Id>,
}

trait IndexRows: WriteNodes {
    fn row(&self, id: Self::Op) -> Result<Row>;
    fn chain_len(&self, chain: u64) -> Result<u64>;
    fn new_chain(&mut self) -> Result<u64>;
    fn put_row(&mut self, id: Self::Op, row: Row) -> Result<()>;
    fn put_len(&mut self, chain: u64, len: u64) -> Result<()>;
}

#[derive(Clone, Copy)]
struct Dependency<O> {
    id: O,
    // Only an own-DAG parent supplies a sequence number.
    seq: Option<u64>,
}

#[derive(Clone, Copy)]
enum Choice {
    Policy,
    #[cfg(test)]
    Forced(Option<usize>),
    #[cfg(test)]
    AnyTail(Row),
    #[cfg(test)]
    KeepBase,
    #[cfg(test)]
    SkipEqualRegions,
}

fn policy<S: IndexRows>(rows: &S, deps: &[(Dependency<S::Op>, Row)]) -> Result<Option<usize>> {
    let mut best = None;
    for (i, (dep, row)) in deps.iter().enumerate() {
        let Some(seq) = dep.seq else { continue };
        if row.pos.checked_add(1) == Some(rows.chain_len(row.chain)?) {
            let key = (trie::size(rows, row.root)?, Reverse(seq));
            if best.is_none_or(|(old, _)| key > old) {
                best = Some((key, i));
            }
        }
    }
    Ok(best.map(|(_, i)| i))
}

fn push<S: IndexRows>(
    rows: &mut S,
    id: S::Op,
    deps: impl IntoIterator<Item = Dependency<S::Op>>,
    choice: Choice,
) -> Result<Row> {
    let deps = deps
        .into_iter()
        .map(|dep| Ok((dep, rows.row(dep.id)?)))
        .collect::<Result<Vec<_>>>()?;
    let base = match choice {
        Choice::Policy => policy(rows, &deps)?,
        #[cfg(test)]
        Choice::KeepBase | Choice::SkipEqualRegions => policy(rows, &deps)?,
        #[cfg(test)]
        Choice::Forced(parent) => {
            if let Some(i) = parent {
                let row = deps[i].1;
                assert_eq!(row.pos + 1, rows.chain_len(row.chain)?);
            }
            parent
        }
        #[cfg(test)]
        Choice::AnyTail(_) => None,
    };
    let parent = base.map(|i| deps[i].1);
    #[cfg(test)]
    let parent = match choice {
        Choice::AnyTail(row) => Some(Row { root: None, ..row }),
        _ => parent,
    };
    let (chain, pos, mut root) = match parent {
        Some(row) => (row.chain, advance(row.pos)?, row.root.map(Link::Stored)),
        None => (rows.new_chain()?, 0, None),
    };
    let mut merge = Merge::new();
    #[cfg(test)]
    {
        merge.skip_equal_regions = matches!(choice, Choice::SkipEqualRegions);
    }
    for (i, (dep, row)) in deps.into_iter().enumerate() {
        if Some(i) == base {
            continue;
        }
        #[cfg(test)]
        if base.is_some() && matches!(choice, Choice::KeepBase) {
            break;
        }
        if let Some(id) = row.root {
            root = Some(merge.union(rows, root, Link::Stored(id))?);
        }
        let leaf = row
            .leaf
            .map_or_else(|| merge.leaf(row.chain, row.pos, dep.id), Link::Stored);
        root = Some(merge.union(rows, root, leaf)?);
    }
    let row = Row {
        chain,
        pos,
        root: root.map(|link| merge.persist(rows, link)).transpose()?,
        leaf: None,
    };
    rows.put_len(chain, advance(pos)?)?;
    rows.put_row(id, row)?;
    Ok(row)
}

fn advance(n: u64) -> Result<u64> {
    n.checked_add(1).ok_or(StoreError::CounterOverflow)
}

fn lookup(nodes: &impl Nodes, row: Row, chain: u64) -> Result<Option<u64>> {
    if row.chain == chain {
        Ok(Some(row.pos))
    } else {
        trie::get(nodes, row.root, chain)
    }
}

fn covers(nodes: &impl Nodes, row: Row, chain: u64, pos: u64) -> Result<bool> {
    Ok(lookup(nodes, row, chain)?.is_some_and(|found| found >= pos))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Check {
    Literal,
    Scan,
}

fn antichain_choice(nodes: &impl Nodes, members: &[Row]) -> Result<Check> {
    let n = members.len() as u64;
    let literal = n.saturating_mul(n.saturating_sub(1));
    Ok(if entries(nodes, members)? < literal {
        Check::Scan
    } else {
        Check::Literal
    })
}

fn antichain(
    nodes: &impl Nodes,
    members: &[Row],
    check: Check,
    mut tick: impl FnMut(),
    #[cfg(test)] skip_same_chain: bool,
) -> Result<bool> {
    match check {
        Check::Literal => {
            for (i, a) in members.iter().enumerate() {
                for (j, b) in members.iter().enumerate() {
                    if i != j {
                        tick();
                        if covers(nodes, *b, a.chain, a.pos)? {
                            return Ok(false);
                        }
                    }
                }
            }
        }
        Check::Scan => {
            let mut frontier = HashMap::with_capacity(members.len());
            for row in members {
                let same_chain = frontier.insert(row.chain, row.pos).is_some();
                #[cfg(test)]
                if skip_same_chain {
                    continue;
                }
                if same_chain {
                    return Ok(false);
                }
            }
            for row in members {
                if trie::any_entry(nodes, row.root, &mut |chain, pos| {
                    tick();
                    chain != row.chain && frontier.get(&chain).is_some_and(|&p| pos >= p)
                })? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

fn entries(nodes: &impl Nodes, members: &[Row]) -> Result<u64> {
    let mut entries = 0u64;
    for member in members {
        entries = entries.saturating_add(trie::size(nodes, member.root)?);
    }
    Ok(entries)
}

/// Which of the distinct members no other member covers, by one visit to each
/// member's index entries. A chain's highest member covers its others.
fn maxima(nodes: &impl Nodes, members: &[Row], mut tick: impl FnMut()) -> Result<Vec<bool>> {
    let mut highest = HashMap::with_capacity(members.len());
    for row in members {
        let (top, _) = highest.entry(row.chain).or_insert((row.pos, false));
        *top = row.pos.max(*top);
    }
    for row in members {
        trie::any_entry(nodes, row.root, &mut |chain, pos| {
            tick();
            if chain != row.chain
                && let Some((top, covered)) = highest.get_mut(&chain)
            {
                *covered |= pos >= *top;
            }
            false
        })?;
    }
    Ok(members
        .iter()
        .map(|row| highest[&row.chain] == (row.pos, false))
        .collect())
}

fn first_revocation(prior: Option<u64>, pos: u64) -> u64 {
    prior.map_or(pos, |first| first.min(pos))
}
