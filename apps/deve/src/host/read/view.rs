//! `view.get` and `view.checkout`: the tree and documents at one version.
use super::*;
use deve_core::{Scope as CoreScope, ViewScope, WidePart, WidePosition, WideScope};
use deve_model::NodeId;
use std::collections::BTreeSet;

/// The two methods differ in what a document's part carries, and in name.
#[derive(Clone, Copy)]
pub(super) enum Snapshot {
    Get,
    Checkout,
}

impl Reads {
    pub(super) fn view(
        &mut self,
        engine: &mut Engine,
        method: Snapshot,
        (branch, at, scope, page): (m::BranchId, &wire::At, &wire::Scope, Option<&Token>),
        shrink: u32,
    ) -> Result<Reply<'static>, Failure> {
        let mut query = Query::new(match method {
            Snapshot::Get => "view.get",
            Snapshot::Checkout => "view.checkout",
        })
        .fixed(&branch.0);
        let docs: BTreeSet<NodeId>;
        let scope: ViewScope<'_> = match scope {
            wire::Scope::Tree => {
                query = query.fixed(&[0]);
                CoreScope::Tree.into()
            }
            wire::Scope::Doc(doc) => {
                query = query.fixed(&[1]).fixed(&doc.0);
                CoreScope::Document(*doc).into()
            }
            wire::Scope::Docs(ids) => {
                query = query.fixed(&[2]).fixed(&(ids.len() as u64).to_be_bytes());
                for id in ids {
                    query = query.fixed(&id.0);
                }
                docs = ids.iter().copied().collect();
                WideScope::Docs(&docs).into()
            }
            wire::Scope::Repository => {
                query = query.fixed(&[3]);
                WideScope::Repository.into()
            }
        };
        let query = query.finish();
        let begin = self.begin(at, page, PageShape::View, query)?;
        let start = self.start(engine, Some(branch), &begin, |p| match p {
            PagePosition::ViewTree(next) => Some(WidePosition::Tree { next: *next }),
            PagePosition::ViewDoc(doc, offset) => Some(WidePosition::Doc {
                doc: *doc,
                offset: *offset as usize,
            }),
            _ => None,
        })?;
        let page = engine
            .view_get_page(branch, start, scope, limit(self.units.view, shrink))
            .map_err(|e| self.refusal(e))?;
        let held = self.issue_held(begin.held(), page.version, &[])?;
        let next = match page.next {
            None => None,
            Some(WidePosition::Tree { next }) => {
                Some(self.next_token(held, query, PagePosition::ViewTree(next))?)
            }
            Some(WidePosition::Doc { doc, offset }) => {
                Some(self.next_token(held, query, PagePosition::ViewDoc(doc, to_u32(offset)?))?)
            }
        };
        let version = self.wire_version(held);
        Ok(match method {
            Snapshot::Get => Reply::ViewGet(wire::ViewGetResult {
                version,
                parts: page.items.into_iter().map(view_part).collect(),
                next,
            }),
            Snapshot::Checkout => Reply::ViewCheckout(wire::ViewCheckoutResult {
                version,
                parts: page.items.into_iter().map(export_part).collect(),
                next,
            }),
        })
    }
}

fn view_part(part: WidePart) -> wire::ViewPart<'static> {
    match part {
        WidePart::Tree(nodes) => wire::ViewPart::Tree(nodes.into_iter().map(node_row).collect()),
        WidePart::Doc { doc, content } => wire::ViewPart::Doc(wire::DocPart {
            doc,
            text: content.text.into(),
            runs: content
                .runs
                .into_iter()
                .map(|r| wire::Run {
                    op: r.op,
                    offset: r.offset,
                    len: r.len,
                    author: r.author,
                })
                .collect(),
        }),
    }
}

fn export_part(part: WidePart) -> wire::ExportPart<'static> {
    match part {
        WidePart::Tree(nodes) => wire::ExportPart::Tree(nodes.into_iter().map(node_row).collect()),
        WidePart::Doc { doc, content } => wire::ExportPart::Doc(wire::ExportDoc {
            doc,
            text: content.text.into(),
        }),
    }
}
