//! Ledger-ordered reads and host-local aliases.
use super::fields::Place;
use super::*;
use deve_model::alias_fingerprint;
use std::ops::Bound::{Excluded, Included, Unbounded};

type Key = (u64, OpId);

/// First unsent element of a history or governance row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OpPosition {
    /// Actual (height, ID) from this DAG's history index.
    pub key: (u64, OpId),
    /// 0 parents, 1 auth_deps, 2 text/targets/authors, 3 listed proposals.
    pub field: u8,
    /// Zero-based element or scalar offset. Row start always uses (0, 0).
    pub offset: usize,
}

impl OpPosition {
    fn row(key: Key) -> Self {
        Self {
            key,
            field: 0,
            offset: 0,
        }
    }
}

/// A grant or revocation fragment, including repeated unsliced fields.
#[derive(Debug, Eq, PartialEq)]
pub struct GrantFragment {
    /// Start of this fragment. The op ID is position.key.1.
    pub position: OpPosition,
    /// Sliced envelope and payload.
    pub op: Op,
    /// Whether this fragment completes the row.
    pub last: bool,
}

enum Listing<'a> {
    History(BranchId, DocId, HistoryFilter),
    Anchors(BranchId, Option<&'a str>),
    Grants(Option<SignerKey>),
}

impl Listing<'_> {
    fn target(&self) -> Target {
        match self {
            Self::History(_, doc, _) => Target::Doc(*doc),
            _ => Target::Repository,
        }
    }

    fn matches(&self, cut: &ReadCut<'_>, op: &Op) -> deve_ledger::store::Result<bool> {
        Ok(op.target == self.target()
            && match (self, &op.payload) {
                (
                    Self::History(branch, _, filter),
                    Payload::Insert { .. }
                    | Payload::Delete { .. }
                    | Payload::Undo { .. }
                    | Payload::Revert { .. },
                ) => deve_ledger::visible(op, *branch) && filter.matches(op),
                (Self::Anchors(branch, name), Payload::Anchor(anchor)) => {
                    op.branch == *branch && name.is_none_or(|n| n == anchor.name)
                }
                (Self::Grants(key), Payload::Grant(g)) => key.is_none_or(|k| k == g.grantee),
                (Self::Grants(None), Payload::Revocation(_)) => true,
                (Self::Grants(Some(key)), Payload::Revocation(r)) => {
                    matches!(version::op(cut, r.grant)?.payload, Payload::Grant(g) if g.grantee == *key)
                }
                _ => false,
            })
    }
}

// visit_history takes an exclusive bound. The lexicographic predecessor
// includes exactly the requested key, even at a height transition.
fn predecessor((height, OpId(mut bytes)): Key) -> Option<Key> {
    for byte in bytes.iter_mut().rev() {
        let (previous, borrow) = byte.overflowing_sub(1);
        *byte = previous;
        if !borrow {
            return Some((height, OpId(bytes)));
        }
    }
    Some((height.checked_sub(1)?, OpId(bytes)))
}

struct Scan<'a> {
    listing: Listing<'a>,
    lower: Bound<OpPosition>,
    units: Units,
    limit: NonZeroUsize,
}

impl Scan<'_> {
    fn read<T>(
        self,
        cut: &ReadCut<'_>,
        version: &Frontier,
        mut emit: impl FnMut(OpPosition, Op, bool) -> deve_ledger::store::Result<T>,
    ) -> Result<(Vec<T>, Option<OpPosition>), ReadError> {
        let (after, mut required) = match self.lower {
            Included(p) => (predecessor(p.key), Some(p)),
            Excluded(p) => (Some(p.key), None),
            Unbounded => (None, None),
        };
        let mut membership = cut.frontier_l(version);
        let mut items = Vec::new();
        let mut next = None;
        let mut left = self.limit.get();
        cut.visit_history(self.listing.target(), after, |height, id| {
            let key = (height, id);
            // Never probe a client-supplied ID as an admitted op. A missing,
            // skipped or malformed first row leaves required set.
            if required.is_some_and(|p| p.key != key) {
                return Ok(false);
            }
            if membership.contains(id)? != Some(true) {
                return Ok(required.is_none());
            }
            let mut op = version::op(cut, id)?;
            if !self.listing.matches(cut, &op)? {
                return Ok(required.is_none());
            }
            let position = required.unwrap_or_else(|| OpPosition::row(key));
            if left == 0 {
                next = Some(position);
                return Ok(false);
            }
            let start = Place {
                field: position.field,
                offset: position.offset,
            };
            let Some(rest) = fields::operation(&mut op, start, self.units, &mut left) else {
                return Ok(false);
            };
            required = None;
            next = rest.map(|p| OpPosition {
                key,
                field: p.field,
                offset: p.offset,
            });
            items.push(emit(position, op, next.is_none())?);
            Ok(next.is_none())
        })?;
        if required.is_some() {
            return Err(ReadError::PageCursorInvalid);
        }
        Ok((items, next))
    }
}

type HistoryPage<'v> = WirePage<'v, Vec<HistoryFragment<OpPosition>>, OpPosition>;
type GovernancePage<'v> = WirePage<'v, Vec<GrantFragment>, OpPosition>;

impl Engine {
    /// Lists text history. Local units count only payload elements or whole rows.
    pub fn history_list(
        &self,
        branch: BranchId,
        at: &At,
        doc: DocId,
        filter: HistoryFilter,
        cursor: Option<&PageCursor<HistoryPosition>>,
        limit: NonZeroUsize,
    ) -> Result<Page<Vec<HistoryFragment>, HistoryPosition>, ReadError> {
        let query = Query::History(branch, doc, filter);
        let input = Input::local(at, cursor, &query, |p| {
            Included(OpPosition {
                key: p.key,
                field: if p.offset == 0 { 0 } else { 2 },
                offset: p.offset,
            })
        })?;
        let result = self.history(branch, input, doc, filter, Units::Local, limit)?;
        let local = |p: OpPosition| HistoryPosition {
            key: p.key,
            offset: p.offset,
        };
        let items = result
            .items
            .into_iter()
            .map(|r| HistoryFragment {
                position: local(r.position),
                op: r.op,
                received_ms_local: r.received_ms_local,
                last: r.last,
            })
            .collect();
        Ok(page(
            result.version.into_owned(),
            query,
            items,
            result.next.map(local),
        ))
    }

    /// Lists text history, slicing dependencies before the payload.
    pub fn history_list_page<'v>(
        &self,
        branch: BranchId,
        start: Start<'v, OpPosition>,
        doc: DocId,
        filter: HistoryFilter,
        limit: NonZeroUsize,
    ) -> Result<HistoryPage<'v>, ReadError> {
        self.history(branch, start.into(), doc, filter, Units::Wire, limit)
    }

    fn history<'v>(
        &self,
        branch: BranchId,
        input: Input<'v, OpPosition>,
        doc: DocId,
        filter: HistoryFilter,
        units: Units,
        limit: NonZeroUsize,
    ) -> Result<HistoryPage<'v>, ReadError> {
        with_cut(&self.reader, |cut| {
            let (version, lower) = input.resolve(&cut, Some(branch), |at| {
                version::branch_version(&cut, at, branch, Some(doc), false).map(Cow::Owned)
            })?;
            let scan = Scan {
                listing: Listing::History(branch, doc, filter),
                lower,
                units,
                limit,
            };
            let (items, next) = scan.read(&cut, &version, |position, op, last| {
                Ok(HistoryFragment {
                    position,
                    received_ms_local: cut.received(position.key.1)?,
                    op,
                    last,
                })
            })?;
            Ok(WirePage {
                version,
                items,
                next,
            })
        })
    }

    /// Lists anchors at a repository cut, filtered by branch and name.
    pub fn anchor_list(
        &self,
        branch: BranchId,
        at: &At,
        name: Option<&str>,
        cursor: Option<&PageCursor<Key>>,
        limit: NonZeroUsize,
    ) -> Result<Page<Vec<AnchorRow>, Key>, ReadError> {
        let query = Query::Anchors(branch, name.map(str::to_owned));
        let input = Input::local(at, cursor, &query, |&key| Excluded(key))?;
        let result = self.anchors(branch, input, name, limit)?;
        let next = result
            .next
            .map(|_| result.items.last().expect("nonempty page").position);
        Ok(page(result.version.into_owned(), query, result.items, next))
    }

    /// Lists up to 64 anchors, starting at the exact next ledger key.
    pub fn anchor_list_page<'v>(
        &self,
        branch: BranchId,
        start: Start<'v, Key>,
        name: Option<&str>,
        limit: NonZeroUsize,
    ) -> Result<WirePage<'v, Vec<AnchorRow>, Key>, ReadError> {
        self.anchors(
            branch,
            start.into(),
            name,
            limit.min(NonZeroUsize::new(64).unwrap()),
        )
    }

    fn anchors<'v>(
        &self,
        branch: BranchId,
        input: Input<'v, Key>,
        name: Option<&str>,
        limit: NonZeroUsize,
    ) -> Result<WirePage<'v, Vec<AnchorRow>, Key>, ReadError> {
        with_cut(&self.reader, |cut| {
            let (version, lower) = input.resolve(&cut, None, |at| {
                version::repository_version(&cut, at, false)
            })?;
            let scan = Scan {
                listing: Listing::Anchors(branch, name),
                lower: lower.map(OpPosition::row),
                units: Units::Local,
                limit,
            };
            let (items, next) = scan.read(&cut, &version, |p, op, _| {
                let Payload::Anchor(anchor) = op.payload else {
                    unreachable!("anchor filter")
                };
                Ok(AnchorRow {
                    position: p.key,
                    id: p.key.1,
                    anchor,
                })
            })?;
            Ok(WirePage {
                version,
                items,
                next: next.map(|p| p.key),
            })
        })
    }

    /// Lists whole governance rows, with the original governance heads.
    pub fn identity_grants(
        &self,
        at: &At,
        grantee: Option<SignerKey>,
        cursor: Option<&PageCursor<Key>>,
        limit: NonZeroUsize,
    ) -> Result<GrantsPage, ReadError> {
        let (input, saved) = match cursor {
            Some(c) => {
                let Query::Grants(key, heads) = &c.query else {
                    return Err(ReadError::PageCursorInvalid);
                };
                if *key != grantee {
                    return Err(ReadError::PageCursorInvalid);
                }
                (
                    Input::Fixed(&c.version, Excluded(OpPosition::row(c.position))),
                    Some(heads),
                )
            }
            None => (Input::First(at), None),
        };
        let (result, governance) = self.grants(input, grantee, saved, Units::Local, limit)?;
        let next = result.next.map(|_| PageCursor {
            version: result.version.as_ref().clone(),
            query: Query::Grants(grantee, governance.clone()),
            position: result.items.last().expect("nonempty page").position.key,
        });
        let items = result
            .items
            .into_iter()
            .map(|r| GrantRow {
                id: r.position.key.1,
                op: r.op,
            })
            .collect();
        Ok((
            Page {
                version: result.version.into_owned(),
                items,
                next,
            },
            governance,
        ))
    }

    /// Lists governance fragments and the governance heads of the fixed version.
    pub fn identity_grants_page<'v>(
        &self,
        start: Start<'v, OpPosition>,
        grantee: Option<SignerKey>,
        limit: NonZeroUsize,
    ) -> Result<(GovernancePage<'v>, Frontier), ReadError> {
        self.grants(start.into(), grantee, None, Units::Wire, limit)
    }

    fn grants<'v>(
        &self,
        input: Input<'v, OpPosition>,
        grantee: Option<SignerKey>,
        saved: Option<&Frontier>,
        units: Units,
        limit: NonZeroUsize,
    ) -> Result<(GovernancePage<'v>, Frontier), ReadError> {
        with_cut(&self.reader, |cut| {
            let tip = matches!(input, Input::First(At::Tip));
            let (version, lower) =
                input.resolve(&cut, None, |at| version::repository_version(&cut, at, true))?;
            let scan = Scan {
                listing: Listing::Grants(grantee),
                lower,
                units,
                limit,
            };
            let (items, next) = scan.read(&cut, &version, |position, op, last| {
                Ok(GrantFragment { position, op, last })
            })?;
            let governance = match saved {
                Some(heads) => heads.clone(),
                None if tip => version.as_ref().clone(),
                None => version::repository_heads(&cut, Some(&version), true)?,
            };
            Ok((
                WirePage {
                    version,
                    items,
                    next,
                },
                governance,
            ))
        })
    }
}

/// A row in the fingerprinted alias table and the next name scalar.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AliasPosition {
    /// Zero-based index including implicit main.
    pub row: usize,
    /// Zero-based scalar offset in this name.
    pub offset: usize,
}

/// Use Start::At(&()) for the first page. Continue borrows the table fingerprint.
pub type AliasStart<'v> = Start<'v, AliasPosition, [u8; 32], ()>;
/// The version is the fingerprint needed with any position from this page.
pub type AliasWirePage<'v> = WirePage<'v, Vec<AliasFragment>, AliasPosition, [u8; 32]>;

/// A contiguous slice of an alias binding.
#[derive(Debug, Eq, PartialEq)]
pub struct AliasFragment {
    /// Start of this fragment within the page's table fingerprint.
    pub position: AliasPosition,
    /// Branch bound to the complete name.
    pub branch: BranchId,
    /// Name scalars in this fragment.
    pub name: String,
    /// Whether this fragment completes the name.
    pub last: bool,
}

impl Engine {
    /// Lists whole aliases in bare UTF-8 key order.
    pub fn branch_alias_list(
        &self,
        cursor: Option<&AliasCursor>,
        limit: NonZeroUsize,
    ) -> Result<AliasPage, ReadError> {
        let start = cursor.map_or(Start::At(&()), |c| {
            Start::Continue(
                &c.fingerprint,
                AliasPosition {
                    row: c.position,
                    offset: 0,
                },
            )
        });
        let result = self.aliases(start, Units::Local, limit)?;
        let next = result.next.map(|p| AliasCursor {
            fingerprint: *result.version,
            position: p.row,
        });
        Ok((
            result
                .items
                .into_iter()
                .map(|r| (r.name, r.branch))
                .collect(),
            next,
        ))
    }

    /// Lists name fragments, checking the table before the row and scalar offset.
    pub fn branch_alias_list_page<'v>(
        &self,
        start: AliasStart<'v>,
        limit: NonZeroUsize,
    ) -> Result<AliasWirePage<'v>, ReadError> {
        self.aliases(start, Units::Wire, limit)
    }

    fn aliases<'v>(
        &self,
        start: AliasStart<'v>,
        units: Units,
        limit: NonZeroUsize,
    ) -> Result<AliasWirePage<'v>, ReadError> {
        with_cut(&self.reader, |cut| {
            let mut rows = Vec::new();
            cut.visit_aliases(|name, branch| {
                if name == "main" {
                    check_main_alias(branch)?;
                } else {
                    rows.push((name.to_owned(), branch));
                }
                Ok(true)
            })?;
            let main = rows.partition_point(|(name, _)| name.as_str() < "main");
            rows.insert(main, ("main".to_owned(), BranchId::MAIN));
            let fingerprint = alias_fingerprint(rows.iter().map(|(name, id)| (name.as_str(), *id)))
                .ok_or(StoreError::StoreCorrupt("invalid alias table"))?;
            let (version, pos) = match start {
                Start::At(()) => (Cow::Owned(fingerprint), AliasPosition::default()),
                Start::Continue(f, _) if *f != fingerprint => {
                    return Err(ReadError::AliasesChanged);
                }
                Start::Continue(f, pos) => (Cow::Borrowed(f), pos),
            };
            if pos.row >= rows.len() {
                return Err(ReadError::PageCursorInvalid);
            }
            let mut items = Vec::new();
            let mut next = None;
            let mut left = limit.get();
            let mut offset = pos.offset;
            for (row, (mut name, branch)) in rows.into_iter().enumerate().skip(pos.row) {
                let position = AliasPosition { row, offset };
                if left == 0 {
                    next = Some(position);
                    break;
                }
                let rest = fields::alias(&mut name, offset, units, &mut left)
                    .ok_or(ReadError::PageCursorInvalid)?;
                items.push(AliasFragment {
                    position,
                    branch,
                    name,
                    last: rest.is_none(),
                });
                if let Some(offset) = rest {
                    next = Some(AliasPosition { row, offset });
                    break;
                }
                offset = 0;
            }
            Ok(WirePage {
                version,
                items,
                next,
            })
        })
    }
}
