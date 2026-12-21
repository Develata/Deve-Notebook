//! `history.list`, `anchor.list` and the two alias reads.
use super::*;
use crate::host::token::AliasPage;
use deve_core::{AliasFragment, AliasPosition, AnchorRow, HistoryFilter, HistoryFragment};

impl Reads {
    pub(super) fn history_list(
        &mut self,
        engine: &mut Engine,
        call: &wire::HistoryList,
        shrink: u32,
    ) -> Result<Reply<'static>, Failure> {
        let filter = call.filter.as_ref();
        let filter = HistoryFilter {
            author: filter.and_then(|f| f.author),
            intent: filter.and_then(|f| f.intent),
        };
        let query = Query::new("history.list")
            .fixed(&call.branch.0)
            .fixed(&call.doc.0)
            .optional(filter.author.as_ref().map(|a| &a.0[..]))
            .optional(filter.intent.as_ref().map(|i| &i.0[..]))
            .finish();
        let begin = self.begin(&call.at, call.page.as_ref(), PageShape::History, query)?;
        let start = self.start(engine, Some(call.branch), &begin, op_position)?;
        let page = engine
            .history_list_page(
                call.branch,
                start,
                call.doc,
                filter,
                limit(self.units.history, shrink),
            )
            .map_err(|e| self.refusal(e))?;
        let held = self.issue_held(begin.held(), page.version, &[])?;
        let next = match page.next {
            None => None,
            Some(position) => Some(self.op_token(held, query, position)?),
        };
        let rows = page
            .items
            .into_iter()
            .map(history_row)
            .collect::<Result<_, _>>()?;
        Ok(Reply::HistoryList(wire::HistoryListResult {
            version: self.wire_version(held),
            rows,
            next,
        }))
    }

    pub(super) fn anchor_list(
        &mut self,
        engine: &mut Engine,
        branch: m::BranchId,
        at: &wire::At,
        name: Option<&str>,
        page: Option<&Token>,
        shrink: u32,
    ) -> Result<Reply<'static>, Failure> {
        let mut query = Query::new("anchor.list").fixed(&branch.0);
        query = match name {
            None => query.fixed(&[0]),
            Some(name) => query
                .fixed(&[1])
                .fixed(&(name.len() as u64).to_be_bytes())
                .fixed(name.as_bytes()),
        };
        let query = query.finish();
        let begin = self.begin(at, page, PageShape::Anchor, query)?;
        let start = self.start(engine, None, &begin, |p| match p {
            PagePosition::Anchor(height, op) => Some((*height, *op)),
            _ => None,
        })?;
        let page = engine
            .anchor_list_page(branch, start, name, limit(self.units.anchors, shrink))
            .map_err(|e| self.refusal(e))?;
        let held = self.issue_held(begin.held(), page.version, &[])?;
        // The refs of one answer are held together: a page ends before the row
        // whose frontier would not fit beside the others.
        let mut pins = vec![held.fref];
        let mut anchors = Vec::with_capacity(page.items.len());
        let mut next = page.next;
        for row in page.items {
            let AnchorRow {
                position,
                id,
                anchor,
            } = row;
            let ids: Box<[OpId]> = anchor.frontier.iter().copied().collect();
            match self.versions.register_pinned(ids, &pins) {
                Ok(frontier) => {
                    pins.push(frontier.fref);
                    anchors.push(wire::AnchorRow {
                        id,
                        name: anchor.name.into(),
                        message: anchor.message.into(),
                        frontier: self.wire_version(frontier),
                    });
                }
                Err(VersionError::TooWide) if !anchors.is_empty() => {
                    next = Some(position);
                    break;
                }
                Err(e) => return Err(e.into()),
            }
        }
        let next = match next {
            None => None,
            Some((height, op)) => {
                Some(self.next_token(held, query, PagePosition::Anchor(height, op))?)
            }
        };
        Ok(Reply::AnchorList(wire::AnchorListResult {
            version: self.wire_version(held),
            anchors,
            next,
        }))
    }

    pub(super) fn alias_list(
        &mut self,
        engine: &mut Engine,
        call: &wire::BranchAliasList,
        shrink: u32,
    ) -> Result<Reply<'static>, Failure> {
        // Its own checks: the token, then the table, then the position.
        let token = match &call.page {
            None => None,
            Some(token) => Some(AliasPage::decode(&token.0).map_err(|_| token_error())?),
        };
        let table;
        let start = match &token {
            None => Start::At(&()),
            Some(token) => {
                table = token.table;
                let row = usize::try_from(token.row).map_err(|_| token_error())?;
                let offset = token.offset as usize;
                Start::Continue(&table, AliasPosition { row, offset })
            }
        };
        let page = engine
            .branch_alias_list_page(start, limit(self.units.aliases, shrink))
            .map_err(|e| self.refusal(e))?;
        let next = match page.next {
            None => None,
            Some(AliasPosition { row, offset }) => Some(wire::Bytes(
                AliasPage {
                    table: *page.version,
                    row: row as u64,
                    offset: to_u32(offset)?,
                }
                .encode(),
            )),
        };
        let aliases = page
            .items
            .into_iter()
            .map(|a: AliasFragment| wire::AliasRow {
                branch: a.branch,
                name: a.name.into(),
                more: !a.last,
            })
            .collect();
        Ok(Reply::BranchAliasList(wire::BranchAliasListResult {
            aliases,
            next,
        }))
    }

    pub(super) fn alias_resolve(
        &mut self,
        engine: &mut Engine,
        name: &str,
    ) -> Result<Reply<'static>, Failure> {
        let branch = engine
            .branch_alias_resolve(name)
            .map_err(|e| self.refusal(e))?;
        Ok(Reply::BranchAliasResolve(wire::BranchAliasResolveResult {
            branch,
        }))
    }
}

fn history_row(
    fragment: HistoryFragment<OpPosition>,
) -> Result<wire::HistoryRow<'static>, Failure> {
    let HistoryFragment {
        position,
        received_ms_local,
        op,
        last,
    } = fragment;
    let payload = match op.payload {
        m::Payload::Insert { pos, text } => wire::HistoryPayload::Insert(wire::InsertPayload {
            pos,
            text: text.into(),
        }),
        m::Payload::Delete { pos, len } => {
            wire::HistoryPayload::Delete(wire::DeletePayload { pos, len })
        }
        m::Payload::Undo { target } => wire::HistoryPayload::Undo(wire::UndoPayload {
            target_author: target.author,
            target_intent: target.intent,
        }),
        m::Payload::Revert { targets } => wire::HistoryPayload::Revert(wire::RevertPayload {
            targets: targets.into_iter().collect(),
        }),
        _ => return Err(StoreError::StoreCorrupt("a history row of no text op").into()),
    };
    Ok(wire::HistoryRow {
        op_id: position.key.1,
        branch: op.branch,
        author: op.author,
        signer: op.signer,
        grant: op
            .grant
            .ok_or(StoreError::StoreCorrupt("a document op without a grant"))?,
        intent: op.intent,
        received_ms_local,
        parents: op.parents,
        auth_deps: op.auth_deps,
        payload,
        more: !last,
    })
}
