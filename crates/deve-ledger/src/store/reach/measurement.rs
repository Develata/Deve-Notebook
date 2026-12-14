//! In-memory adapter for replaying P1's dense graph through the product index.

use super::trie::{Node, Nodes, WriteNodes};
use super::{Choice, Dependency, Id, IndexRows, Row, push};
use crate::store::Result;

/// Production reachability index with dense input IDs in admission order.
#[derive(Default)]
pub struct MemoryIndex {
    ops: Vec<Row>,
    chains: Vec<u64>,
    nodes: Vec<Node>,
    leaves: u64,
}

impl MemoryIndex {
    /// Appends an op and returns its chain, position, newly stored leaves and branches.
    pub fn append(&mut self, parents: &[u32], auth: &[u32]) -> Result<[u64; 4]> {
        let id = self.ops.len() as u32;
        let leaves = self.leaves;
        let nodes = self.nodes.len() as u64;
        // Dense global admission order restricts to sequence order within
        // each DAG, which suffices for the product's parent tie-break.
        let deps = parents
            .iter()
            .map(|&id| Dependency {
                id,
                seq: Some(id.into()),
            })
            .chain(auth.iter().map(|&id| Dependency { id, seq: None }));
        let row = push(self, id, deps, Choice::Policy)?;
        let leaves = self.leaves - leaves;
        Ok([
            row.chain,
            row.pos,
            leaves,
            self.nodes.len() as u64 - nodes - leaves,
        ])
    }

    /// Number of chains allocated in this index.
    pub fn chains(&self) -> usize {
        self.chains.len()
    }
}

impl Nodes for MemoryIndex {
    fn node(&self, id: Id) -> Result<Node> {
        Ok(self.nodes[id as usize])
    }
}

impl WriteNodes for MemoryIndex {
    type Op = u32;

    fn allocate(&mut self, node: Node) -> Result<Id> {
        let id = self.nodes.len() as Id;
        self.nodes.push(node);
        self.leaves += u64::from(matches!(node, Node::Leaf { .. }));
        Ok(id)
    }

    fn remember_leaf(&mut self, op: u32, id: Id) -> Result<()> {
        assert!(self.ops[op as usize].leaf.replace(id).is_none());
        Ok(())
    }
}

impl IndexRows for MemoryIndex {
    fn row(&self, id: u32) -> Result<Row> {
        Ok(self.ops[id as usize])
    }

    fn chain_len(&self, chain: u64) -> Result<u64> {
        Ok(self.chains[chain as usize])
    }

    fn new_chain(&mut self) -> Result<u64> {
        let id = self.chains.len() as u64;
        self.chains.push(0);
        Ok(id)
    }

    fn put_row(&mut self, id: u32, row: Row) -> Result<()> {
        assert_eq!(id as usize, self.ops.len());
        self.ops.push(row);
        Ok(())
    }

    fn put_len(&mut self, chain: u64, len: u64) -> Result<()> {
        self.chains[chain as usize] = len;
        Ok(())
    }
}
