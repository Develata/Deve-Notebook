//! `tree.list` and `tree.resolve`.
use super::*;
use deve_core::{Resolution, check_components};
use deve_model::NodeId;

impl Reads {
    pub(super) fn tree_list(
        &mut self,
        engine: &mut Engine,
        call: &wire::TreeList,
        shrink: u32,
    ) -> Result<Reply<'static>, Failure> {
        let query = Query::new("tree.list")
            .fixed(&call.branch.0)
            .fixed(&call.parent.0)
            .finish();
        let begin = self.begin(&call.at, call.page.as_ref(), PageShape::TreeList, query)?;
        let start = self.start(engine, Some(call.branch), &begin, |p| match p {
            PagePosition::TreeList(name, id) => Some((name.clone(), *id)),
            _ => None,
        })?;
        let page = engine
            .tree_list_page(
                call.branch,
                start,
                call.parent,
                limit(self.units.nodes, shrink),
            )
            .map_err(|e| self.refusal(e))?;
        let held = self.issue_held(begin.held(), page.version, &[])?;
        let next = match page.next {
            None => None,
            Some((name, id)) => {
                Some(self.next_token(held, query, PagePosition::TreeList(name, id))?)
            }
        };
        let nodes = page
            .items
            .into_iter()
            .map(|node| wire::Node {
                id: node.id,
                parent: node.parent,
                name: node.name.into(),
                kind: node.kind,
            })
            .collect();
        Ok(Reply::TreeList(wire::TreeListResult {
            version: self.wire_version(held),
            nodes,
            next,
        }))
    }

    pub(super) fn tree_resolve(
        &mut self,
        engine: &mut Engine,
        call: &wire::TreeResolve,
        shrink: u32,
    ) -> Result<Reply<'static>, Failure> {
        // Step 1: the path is judged before any version is named.
        check_components(call.components.iter()).map_err(|e| self.refusal(e))?;
        let (root, tag) = match call.root {
            wire::TreeRoot::Root => (NodeId::ROOT, 0),
            wire::TreeRoot::Trash => (NodeId::TRASH, 1),
        };
        let mut query = Query::new("tree.resolve")
            .fixed(&call.branch.0)
            .fixed(&[tag])
            .fixed(&(call.components.len() as u64).to_be_bytes());
        for name in call.components.iter() {
            query = query
                .fixed(&(name.len() as u32).to_be_bytes())
                .fixed(name.as_bytes());
        }
        let query = query.finish();
        let begin = self.begin(&call.at, call.page.as_ref(), PageShape::TreeResolve, query)?;
        let start = self.start(engine, Some(call.branch), &begin, |p| match p {
            PagePosition::TreeResolve(component, id) => Some((*component as usize, *id)),
            _ => None,
        })?;
        // The compact list stays as it came; the slice of names lives for this call.
        let names: Vec<&str> = call.components.iter().collect();
        let page = engine
            .tree_resolve_page(
                call.branch,
                start,
                root,
                &names,
                limit(self.units.nodes, shrink),
            )
            .map_err(|e| self.refusal(e))?;
        drop(names);
        let held = self.issue_held(begin.held(), page.version, &[])?;
        match page.items {
            Resolution::Found(id, kind) => Ok(Reply::TreeResolve(wire::TreeResolveResult {
                version: self.wire_version(held),
                id,
                kind,
            })),
            // An ambiguity is an answer of its own: an error that carries the page.
            Resolution::AmbiguousPath {
                parent,
                component,
                name,
                candidates,
            } => {
                let next = match page.next {
                    None => None,
                    Some((at, id)) => {
                        let position = PagePosition::TreeResolve(to_u32(at)?, id);
                        Some(self.next_token(held, query, position)?)
                    }
                };
                let detail = wire::AmbiguousDetail {
                    branch: call.branch,
                    version: self.wire_version(held),
                    parent,
                    component: to_u32(component)?,
                    name: name.into(),
                    candidates: candidates
                        .into_iter()
                        .map(|(id, kind)| wire::Candidate { id, kind })
                        .collect(),
                    next,
                };
                Err(Error::AmbiguousPath(Box::new(detail)).into())
            }
        }
    }
}
