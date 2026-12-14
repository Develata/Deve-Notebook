//! Request records, their bounded reads, and the derived claim index.

use super::bytes;
use super::codec::ReceiptState;
use super::codec::{
    self, DETAIL_PAGE_BYTES, EncodedRecord, Header, HeaderOutcome, ReceiptOp, RequestKey, Section,
    TerminalHeader,
};
use super::disk::{Key, Tab, Value, WriteRows};
use super::{Result, Store, StoreError};
use deve_model::{OpId, RepoId, SignerKey};
use redb::{AccessGuard, ReadableDatabase, ReadableTable};

/// A terminal receipt with the portions that fit inline.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receipt {
    /// Pinned repository.
    pub repo: RepoId,
    /// Creating key and request identifier.
    pub key: RequestKey,
    /// Original request digest.
    pub digest: [u8; 32],
    /// Recorded terminal decision.
    pub state: ReceiptState,
    /// Number of op occurrences (zero when rejected).
    pub op_count: u64,
    /// Codec tag of the detail.
    pub detail_tag: u16,
    /// Total length of the unversioned detail.
    pub detail_bytes: u64,
    /// Stored content fingerprint for page lookups.
    pub fingerprint: [u8; 32],
    /// The first page of ops, in frame or build order.
    pub inline_ops: Vec<ReceiptOp>,
    /// Whole unversioned detail when at most 64 KiB, including empty detail.
    pub inline_detail: Option<Vec<u8>>,
}

/// The status of one request key and digest.
#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "One reply at a time, with no extra receipt allocation"
)]
pub enum RequestStatus {
    /// No record for this key and identifier.
    Unknown,
    /// The key holds a record with a different digest.
    RequestConflict,
    /// A live claim, to be rejudged on resend.
    Waiting,
    /// The recorded terminal receipt.
    Receipt(Receipt),
}

/// Answer to a receipt page read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PageAnswer {
    /// No record for this key and identifier.
    Unknown,
    /// The key holds a record with a different digest.
    RequestConflict,
    /// The record is a live claim.
    Waiting,
    /// The terminal receipt has a different fingerprint.
    ReceiptChanged,
    /// The requested page does not exist in a served section.
    NoSuchPage,
    /// Unversioned page payload.
    Page(Vec<u8>),
}

impl Store {
    /// Looks up a claim or receipt, reading only the inline pages of a receipt.
    pub fn request_status(&self, key: RequestKey, digest: [u8; 32]) -> Result<RequestStatus> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let requests = Tab::Requests.open(&txn)?;
            let Some(header) = lookup(&requests, key)? else {
                return Ok(RequestStatus::Unknown);
            };
            if header.digest != digest {
                return Ok(RequestStatus::RequestConflict);
            }
            match header.outcome {
                HeaderOutcome::Waiting { .. } => Ok(RequestStatus::Waiting),
                HeaderOutcome::Terminal(terminal) => {
                    let chunks = Tab::Chunks.open(&txn)?;
                    Ok(RequestStatus::Receipt(receipt(
                        self.repo, key, digest, terminal, &chunks,
                    )?))
                }
            }
        })
    }

    /// Reads one section 1 or 2 page, bound to its receipt's fingerprint.
    pub fn request_page(
        &self,
        key: RequestKey,
        digest: [u8; 32],
        fingerprint: [u8; 32],
        section: Section,
        number: u64,
    ) -> Result<PageAnswer> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let requests = Tab::Requests.open(&txn)?;
            let Some(header) = lookup(&requests, key)? else {
                return Ok(PageAnswer::Unknown);
            };
            if header.digest != digest {
                return Ok(PageAnswer::RequestConflict);
            }
            let HeaderOutcome::Terminal(terminal) = header.outcome else {
                return Ok(PageAnswer::Waiting);
            };
            if terminal.fingerprint != fingerprint {
                return Ok(PageAnswer::ReceiptChanged);
            }
            let count = match section {
                Section::Ops => terminal.op_count,
                Section::Detail => terminal.detail_bytes,
                Section::Claim => return Ok(PageAnswer::NoSuchPage),
            };
            let Some(len) = section.page_len(count, number) else {
                return Ok(PageAnswer::NoSuchPage);
            };
            let chunks = Tab::Chunks.open(&txn)?;
            let value = chunk(&chunks, key, section, number)?;
            let payload = section.page_payload(value.value(), len)?;
            if section == Section::Ops && payload.chunks_exact(33).any(|entry| entry[32] > 1) {
                return Err(StoreError::StoreCorrupt("flag"));
            }
            Ok(PageAnswer::Page(payload.to_vec()))
        })
    }

    /// Instruments a standalone successful write through the shared record writer.
    #[cfg(feature = "store-metrics")]
    pub fn metrics_write_record(
        &mut self,
        key: RequestKey,
        record: &codec::RequestRecord,
        mut stage: impl FnMut(&'static str),
    ) -> Result<[usize; 3]> {
        self.active_write()?;
        let encoded = codec::encode_with(record, &mut stage)?;
        let counts = [
            encoded.value.len(),
            encoded.pages.iter().map(|p| p.value.len()).sum(),
            encoded.pages.len(),
        ];
        let txn = super::immediate(&self.db)?;
        write_record(
            &mut WriteRows::write(&txn)?,
            key,
            &encoded,
            #[cfg(feature = "testkit")]
            &mut Default::default(),
        )?;
        stage("pages_inserted");
        let result = super::commit(txn);
        stage("committed");
        self.write_exit(result.is_err());
        result.map(|()| counts)
    }

    /// Standalone test write through the settlement record writer.
    #[cfg(feature = "testkit")]
    pub fn write_test_record(
        &mut self,
        key: RequestKey,
        record: &codec::RequestRecord,
    ) -> Result<()> {
        self.active_write()?;
        let encoded = codec::encode(record)?;
        let result = (|| {
            #[cfg(feature = "testkit")]
            super::crash::begin();
            let txn = super::immediate(&self.db)?;
            write_record(
                &mut WriteRows::write(&txn)?,
                key,
                &encoded,
                &mut self.settlement_fault,
            )?;
            #[cfg(feature = "testkit")]
            super::crash::content(super::CrashContent::Record(key), &|| record.received);
            super::commit(txn)
        })();
        self.write_exit(result.is_err());
        result
    }
}

pub(super) fn lookup(
    requests: &impl ReadableTable<Key, Value>,
    key: RequestKey,
) -> Result<Option<Header>> {
    requests
        .get(key.bytes().as_slice())?
        .map(|value| codec::read_header(value.value()))
        .transpose()
}

pub(super) fn receipt(
    repo: RepoId,
    key: RequestKey,
    digest: [u8; 32],
    terminal: TerminalHeader,
    chunks: &impl ReadableTable<Key, Value>,
) -> Result<Receipt> {
    let inline_ops = inline_page(
        chunks,
        key,
        Section::Ops,
        terminal.op_count,
        codec::read_ops_page,
    )?;
    let inline_detail = if terminal.detail_bytes <= DETAIL_PAGE_BYTES as u64 {
        Some(inline_page(
            chunks,
            key,
            Section::Detail,
            terminal.detail_bytes,
            |p| Ok(p.to_vec()),
        )?)
    } else {
        None
    };
    Ok(Receipt {
        repo,
        key,
        digest,
        state: terminal.state,
        op_count: terminal.op_count,
        detail_tag: terminal.detail_tag,
        detail_bytes: terminal.detail_bytes,
        fingerprint: terminal.fingerprint,
        inline_ops,
        inline_detail,
    })
}

fn inline_page<T: Default>(
    chunks: &impl ReadableTable<Key, Value>,
    key: RequestKey,
    section: Section,
    count: u64,
    read: impl FnOnce(&[u8]) -> Result<T>,
) -> Result<T> {
    let Some(len) = section.page_len(count, 0) else {
        return Ok(T::default());
    };
    let value = chunk(chunks, key, section, 0)?;
    read(section.page_payload(value.value(), len)?)
}

fn chunk<'a>(
    chunks: &'a impl ReadableTable<Key, Value>,
    key: RequestKey,
    section: Section,
    number: u64,
) -> Result<AccessGuard<'a, Value>> {
    #[cfg(feature = "testkit")]
    super::testkit::chunk_access();
    chunks
        .get(key.chunk_key(section, number).as_slice())?
        .ok_or(StoreError::StoreCorrupt("missing request page"))
}

pub(super) fn write_record(
    rows: &mut WriteRows<'_>,
    key: RequestKey,
    encoded: &EncodedRecord,
    #[cfg(feature = "testkit")] fault: &mut super::testkit::Fault,
) -> Result<Header> {
    let (requests, chunks, index) = rows.claim_tables();
    if let Some(Header {
        outcome: HeaderOutcome::Waiting { op_count },
        ..
    }) = lookup(requests, key)?
    {
        visit_claim(chunks, key, op_count, |row| {
            index.remove(row.as_slice())?;
            Ok(())
        })?;
        #[cfg(feature = "testkit")]
        super::crash::barrier("old_claim_ops", "after");
    }
    let prefix = key.bytes();
    #[cfg(feature = "testkit")]
    let mut removed_page = false;
    for suffix in rows.suffixes::<9>(Tab::Chunks, &prefix)? {
        let mut chunk_key = [0; 57];
        chunk_key[..48].copy_from_slice(&prefix);
        chunk_key[48..].copy_from_slice(&suffix);
        rows.remove(Tab::Chunks, &chunk_key)?;
        #[cfg(feature = "testkit")]
        {
            removed_page = true;
        }
    }
    #[cfg(feature = "testkit")]
    if removed_page {
        super::crash::barrier("old_pages", "after");
    }

    #[cfg(feature = "testkit")]
    fault.check(super::SettlementFault::RequestsInsert)?;
    rows.put(Tab::Requests, &prefix, &encoded.value)?;
    for page in &encoded.pages {
        #[cfg(feature = "testkit")]
        let site = match page.section {
            Section::Ops => "ops_page",
            Section::Detail => "detail_page",
            Section::Claim => "claim_page",
        };
        #[cfg(feature = "testkit")]
        super::crash::barrier(site, "before");
        rows.put(
            Tab::Chunks,
            &key.chunk_key(page.section, page.number),
            &page.value,
        )?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(site, "after");
    }
    let header = codec::read_header(&encoded.value)?;
    if let HeaderOutcome::Waiting { op_count } = header.outcome {
        let (_, chunks, index) = rows.claim_tables();
        visit_claim(chunks, key, op_count, |row| {
            index.insert(row.as_slice(), &[][..])?;
            Ok(())
        })?;
        #[cfg(feature = "testkit")]
        super::crash::barrier("claim_ops", "after");
    }
    #[cfg(feature = "testkit")]
    super::crash::barrier("record", "after");
    Ok(header)
}

pub(super) fn rebuild_claims(rows: &mut WriteRows<'_>) -> Result<()> {
    let (requests, chunks, index) = rows.claim_tables();
    for entry in requests.iter()? {
        let (key, value) = entry?;
        #[cfg(feature = "store-metrics")]
        super::metrics_rebuild::count(3);
        let raw = bytes::fixed::<48>(key.value())?;
        let key = RequestKey {
            creating_key: SignerKey(bytes::fixed(&raw[..32])?),
            request_id: bytes::fixed(&raw[32..])?,
        };
        if let HeaderOutcome::Waiting { op_count } = codec::read_header(value.value())?.outcome {
            visit_claim(chunks, key, op_count, |row| {
                index.insert(row.as_slice(), &[][..])?;
                Ok(())
            })?;
        }
    }
    Ok(())
}

fn visit_claim(
    chunks: &impl ReadableTable<Key, Value>,
    key: RequestKey,
    count: u64,
    mut visit: impl FnMut([u8; 80]) -> Result<()>,
) -> Result<()> {
    let mut previous = None;
    let section = Section::Claim;
    for number in 0..section.page_count(count) {
        let len = section
            .page_len(count, number)
            .ok_or(StoreError::StoreCorrupt("claim page"))?;
        let value = chunk(chunks, key, section, number)?;
        #[cfg(feature = "store-metrics")]
        super::metrics_rebuild::count(4);
        let ids = section.page_payload(value.value(), len)?;
        for &id in ids.as_chunks::<32>().0 {
            if previous.is_some_and(|p| p >= id) {
                return Err(StoreError::StoreCorrupt("claim order"));
            }
            previous = Some(id);
            let mut row = [0; 80];
            row[..32].copy_from_slice(&key.creating_key.0);
            row[32..64].copy_from_slice(&id);
            row[64..].copy_from_slice(&key.request_id);
            visit(row)?;
        }
    }
    Ok(())
}

pub(super) fn claimed(rows: &WriteRows<'_>, key: RequestKey, id: OpId) -> Result<bool> {
    let prefix = key.rejected_seen_key(id);
    let first = rows[Tab::ClaimOps]
        .range(prefix.as_slice()..)?
        .next()
        .transpose()?;
    Ok(first.is_some_and(|(entry, _)| entry.value().starts_with(&prefix)))
}
