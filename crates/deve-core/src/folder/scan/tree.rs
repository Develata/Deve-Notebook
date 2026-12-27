//! Only places whose ancestor chain leads to ROOT are active. Preserve
//! the distinction between a hidden place and a deletion in the app.
use super::*;
use deve_model::OpId;

pub(in crate::folder) struct Node {
    pub kind: NodeKind,
    pub at: Place,
}

pub(in crate::folder) struct Tree {
    pub heads: Frontier,
    pub nodes: BTreeMap<NodeId, Node>,
    pub live: BTreeSet<NodeId>,
    pub hidden: BTreeSet<NodeId>,
}

impl Tree {
    pub fn load(reader: &store::Reader) -> store::Result<Self> {
        let (heads, nodes) = reader.at_cut(|cut| {
            let heads = cut.heads(Target::Tree, BranchId::MAIN)?;
            let (view, _) = cut
                .tree_view(&heads, BranchId::MAIN)?
                .ok_or(store::StoreError::StoreCorrupt("unreadable current tree"))?;
            let mut nodes = BTreeMap::new();
            for (id, value) in view.iter() {
                if id.is_reserved() {
                    continue;
                }
                let kind = cut
                    .header(OpId(id.0))?
                    .and_then(|header| header.creates)
                    .ok_or(store::StoreError::StoreCorrupt("untyped tree node"))?;
                nodes.insert(
                    id,
                    Node {
                        kind,
                        at: Place {
                            parent: value.parent,
                            name: value.name.clone(),
                        },
                    },
                );
            }
            Ok((heads, nodes))
        })?;
        let mut children: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for (&id, node) in &nodes {
            children.entry(node.at.parent).or_default().push(id);
        }
        let mut live = BTreeSet::new();
        let mut hidden = BTreeSet::new();
        let mut next = vec![NodeId::ROOT];
        while let Some(id) = next.pop() {
            for &child in children.get(&id).into_iter().flatten() {
                if hidden.contains(&id) || nodes[&child].at.name.starts_with('.') {
                    hidden.insert(child);
                } else {
                    live.insert(child);
                }
                next.push(child);
            }
        }
        Ok(Self {
            heads,
            nodes,
            live,
            hidden,
        })
    }

    pub fn place(&self, node: NodeId) -> Option<&Place> {
        self.live.contains(&node).then(|| &self.nodes[&node].at)
    }

    pub fn children(&self) -> BTreeMap<NodeId, Vec<NodeId>> {
        let mut children: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for &id in &self.live {
            children
                .entry(self.nodes[&id].at.parent)
                .or_default()
                .push(id);
        }
        children
    }
}
