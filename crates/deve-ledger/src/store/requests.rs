//! Request records, their bounded reads, and the derived claim index.

#[cfg(feature = "testkit")]
use super::Point;
use super::bytes;
use super::codec::ReceiptState;
use super::codec::{
    self, CommandDetail, DETAIL_PAGE_BYTES, EncodedRecord, Failing, Form, Header, HeaderOutcome,
    OPS_PER_PAGE, ReceiptOp, RequestKey, Section, TerminalHeader,
};
use super::disk::{Key, Tab, Value, WriteRows};
use super::{Result, Store, StoreError};
use deve_model::{OpId, RepoId, SignerKey};
use redb::{AccessGuard, ReadableDatabase, ReadableTable};
use sha2::{Digest, Sha256};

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
            request_status(&txn, self.repo, key, digest)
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
            request_page(&txn, key, digest, fingerprint, section, number)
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

    /// Exercise the streamed terminal writer with a frozen codec vector,
    /// independently of the frame plan and trial.
    #[cfg(feature = "testkit")]
    pub fn write_test_streamed_record(
        &mut self,
        key: RequestKey,
        record: &codec::RequestRecord,
        stream: Option<&CommandDetail<'_>>,
    ) -> Result<()> {
        self.active_write()?;
        let result = (|| {
            let txn = super::immediate(&self.db)?;
            let mut rows = WriteRows::write(&txn)?;
            if lookup(&rows[Tab::Requests], key)?.is_some() {
                return Err(StoreError::StoreCorrupt("test streamed key already used"));
            }
            let (state, ops, detail) = match &record.outcome {
                codec::Outcome::Committed { ops, detail } => {
                    (StreamedState::Committed, ops.as_slice(), detail)
                }
                codec::Outcome::Rejected {
                    code,
                    failing,
                    detail,
                } => (
                    StreamedState::Rejected {
                        code,
                        failing: *failing,
                    },
                    &[][..],
                    detail,
                ),
                codec::Outcome::Waiting { .. } => {
                    return Err(StoreError::StoreCorrupt("streamed waiting record"));
                }
            };
            let materialized;
            let detail = match stream {
                Some(detail) => detail,
                None => {
                    materialized = CommandDetail::Value(detail.clone());
                    &materialized
                }
            };
            write_streamed_command(
                &mut rows,
                key,
                StreamedCommand {
                    digest: record.digest,
                    received: record.received,
                    form: record.form,
                    state,
                    detail,
                },
                ops.iter().copied(),
                &mut self.settlement_fault,
            )?;
            drop(rows);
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
    #[cfg(feature = "testkit")]
    super::crash::count_hook(|counts| counts.request_lookups += 1);
    requests
        .get(key.bytes().as_slice())?
        .map(|value| codec::read_header(value.value()))
        .transpose()
}

fn detail_is_inline(detail_bytes: u64) -> bool {
    detail_bytes <= DETAIL_PAGE_BYTES as u64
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
    let inline_detail = if detail_is_inline(terminal.detail_bytes) {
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
        super::crash::barrier(Point::OldClaimOpsAfter);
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
        super::crash::barrier(Point::OldPagesAfter);
    }

    #[cfg(feature = "testkit")]
    fault.check(super::SettlementFault::RequestsInsert)?;
    rows.put(Tab::Requests, &prefix, &encoded.value)?;
    for page in &encoded.pages {
        #[cfg(feature = "testkit")]
        let (before, after) = match page.section {
            Section::Ops => (Point::OpsPageBefore, Point::OpsPageAfter),
            Section::Detail => (Point::DetailPageBefore, Point::DetailPageAfter),
            Section::Claim => (Point::ClaimPageBefore, Point::ClaimPageAfter),
        };
        #[cfg(feature = "testkit")]
        super::crash::barrier(before);
        rows.put(
            Tab::Chunks,
            &key.chunk_key(page.section, page.number),
            &page.value,
        )?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(after);
    }
    let header = codec::read_header(&encoded.value)?;
    if let HeaderOutcome::Waiting { op_count } = header.outcome {
        let (_, chunks, index) = rows.claim_tables();
        visit_claim(chunks, key, op_count, |row| {
            index.insert(row.as_slice(), &[][..])?;
            Ok(())
        })?;
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::ClaimOpsAfter);
    }
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::RecordAfter);
    Ok(header)
}

pub(super) enum StreamedState<'a> {
    Committed,
    Rejected {
        code: &'a str,
        failing: Option<Failing>,
    },
}

pub(super) struct StreamedCommand<'a> {
    pub(super) digest: [u8; 32],
    pub(super) received: Option<u64>,
    pub(super) form: Form,
    pub(super) state: StreamedState<'a>,
    pub(super) detail: &'a CommandDetail<'a>,
}

/// This request key has no prior row after the writer's 4a/4b checks.
pub(super) fn write_streamed_command(
    rows: &mut WriteRows<'_>,
    key: RequestKey,
    command: StreamedCommand<'_>,
    ops: impl ExactSizeIterator<Item = ReceiptOp>,
    #[cfg(feature = "testkit")] fault: &mut super::testkit::Fault,
) -> Result<Header> {
    let mut detail_len = 0u64;
    let (detail_tag, detail_items) = command.detail.emit(&mut |bytes| {
        detail_len = detail_len
            .checked_add(bytes.len() as u64)
            .ok_or(StoreError::CounterOverflow)?;
        Ok(())
    })?;
    let mut header = bytes::writer(96);
    header.bytes(&command.digest);
    header.u8(command.form as u8);
    match command.state {
        StreamedState::Committed => codec::commit_header(&mut header, ops.len() as u64),
        StreamedState::Rejected { code, failing } => {
            if ops.len() != 0 {
                return Err(StoreError::StoreCorrupt("refusal with op pages"));
            }
            codec::rejection_header(&mut header, command.form, code, failing)?;
        }
    }
    header.u16(detail_tag);
    header.u64(detail_len);
    let mut hash = Sha256::new();
    hash.update(codec::TAG_RECEIPT);
    hash.update(header.as_slice());

    let mut pages = PageWriter::new(rows, key, Section::Ops, OPS_PER_PAGE * 33, &mut hash);
    for op in ops {
        pages.append(&op.id.0)?;
        pages.append(&[u8::from(op.new)])?;
    }
    pages.flush()?;
    drop(pages);
    let mut pages = PageWriter::new(rows, key, Section::Detail, DETAIL_PAGE_BYTES, &mut hash);
    let (emitted_tag, emitted_items) = command.detail.emit(&mut |bytes| pages.append(bytes))?;
    if emitted_tag != detail_tag || emitted_items != detail_items || pages.total != detail_len {
        return Err(StoreError::StoreCorrupt(
            "streamed detail changed between passes",
        ));
    }
    pages.flush()?;
    header.bytes(&hash.finalize());
    bytes::put_time(&mut header, command.received);
    #[cfg(feature = "testkit")]
    fault.check(super::SettlementFault::RequestsInsert)?;
    rows.put(Tab::Requests, &key.bytes(), header.as_slice())?;
    #[cfg(feature = "testkit")]
    super::crash::barrier(Point::RecordAfter);
    codec::read_header(header.as_slice())
}

struct PageWriter<'a, 'txn> {
    rows: &'a mut WriteRows<'txn>,
    key: RequestKey,
    section: Section,
    capacity: usize,
    hash: &'a mut Sha256,
    buffer: Vec<u8>,
    number: u64,
    total: u64,
}

impl<'a, 'txn> PageWriter<'a, 'txn> {
    fn new(
        rows: &'a mut WriteRows<'txn>,
        key: RequestKey,
        section: Section,
        payload_bytes: usize,
        hash: &'a mut Sha256,
    ) -> Self {
        Self {
            rows,
            key,
            section,
            capacity: 1 + payload_bytes,
            hash,
            buffer: Vec::new(),
            number: 0,
            total: 0,
        }
    }

    fn append(&mut self, mut bytes: &[u8]) -> Result<()> {
        self.total = self
            .total
            .checked_add(bytes.len() as u64)
            .ok_or(StoreError::CounterOverflow)?;
        while !bytes.is_empty() {
            if self.buffer.is_empty() {
                self.buffer.reserve_exact(self.capacity);
                self.buffer.push(bytes::VERSION);
            }
            let take = bytes.len().min(self.capacity - self.buffer.len());
            self.buffer.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.buffer.len() == self.capacity {
                self.flush()?;
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        #[cfg(feature = "testkit")]
        let (before, after) = if self.section == Section::Ops {
            (Point::OpsPageBefore, Point::OpsPageAfter)
        } else {
            (Point::DetailPageBefore, Point::DetailPageAfter)
        };
        #[cfg(feature = "testkit")]
        super::crash::barrier(before);
        self.rows.put(
            Tab::Chunks,
            &self.key.chunk_key(self.section, self.number),
            &self.buffer,
        )?;
        self.hash.update(&self.buffer[1..]);
        #[cfg(feature = "testkit")]
        super::crash::barrier(after);
        self.number += 1;
        self.buffer.clear();
        Ok(())
    }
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

fn request_status(
    txn: &redb::ReadTransaction,
    repo: RepoId,
    key: RequestKey,
    digest: [u8; 32],
) -> Result<RequestStatus> {
    let requests = Tab::Requests.open(txn)?;
    let Some(header) = lookup(&requests, key)? else {
        return Ok(RequestStatus::Unknown);
    };
    if header.digest != digest {
        return Ok(RequestStatus::RequestConflict);
    }
    match header.outcome {
        HeaderOutcome::Waiting { .. } => Ok(RequestStatus::Waiting),
        HeaderOutcome::Terminal(terminal) => {
            let chunks = Tab::Chunks.open(txn)?;
            Ok(RequestStatus::Receipt(receipt(
                repo, key, digest, terminal, &chunks,
            )?))
        }
    }
}

enum PageScope {
    All,
    OmittedFromReceipt,
}

fn request_page(
    txn: &redb::ReadTransaction,
    key: RequestKey,
    digest: [u8; 32],
    fingerprint: [u8; 32],
    section: Section,
    number: u64,
) -> Result<PageAnswer> {
    read_page(
        txn,
        key,
        digest,
        fingerprint,
        section,
        number,
        PageScope::All,
    )
}

fn read_page(
    txn: &redb::ReadTransaction,
    key: RequestKey,
    digest: [u8; 32],
    fingerprint: [u8; 32],
    section: Section,
    number: u64,
    scope: PageScope,
) -> Result<PageAnswer> {
    let requests = Tab::Requests.open(txn)?;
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
    let chunks = Tab::Chunks.open(txn)?;
    let value = chunk(&chunks, key, section, number)?;
    let payload = section.page_payload(value.value(), len)?;
    if section == Section::Ops && payload.chunks_exact(33).any(|entry| entry[32] > 1) {
        return Err(StoreError::StoreCorrupt("flag"));
    }
    // Validate even inline chunks before masking them, preserving corruption errors.
    if matches!(scope, PageScope::OmittedFromReceipt)
        && ((section == Section::Ops && number == 0)
            || (section == Section::Detail && detail_is_inline(terminal.detail_bytes)))
    {
        return Ok(PageAnswer::NoSuchPage);
    }
    Ok(PageAnswer::Page(payload.to_vec()))
}

impl super::Reader {
    /// Looks up a claim or receipt at one committed snapshot.
    pub fn request_status(&self, key: RequestKey, digest: [u8; 32]) -> Result<RequestStatus> {
        self.read_txn(|txn| request_status(txn, self.repo, key, digest))
    }

    /// Loads one page from the receipt identified by its proof.
    pub fn request_page(
        &self,
        key: RequestKey,
        digest: [u8; 32],
        fingerprint: [u8; 32],
        section: Section,
        number: u64,
    ) -> Result<PageAnswer> {
        self.read_txn(|txn| request_page(txn, key, digest, fingerprint, section, number))
    }

    /// Reads a page omitted from the receipt summary, checking its proof at the same cut.
    pub fn request_detail_page(
        &self,
        key: RequestKey,
        digest: [u8; 32],
        fingerprint: [u8; 32],
        section: Section,
        number: u64,
    ) -> Result<PageAnswer> {
        self.read_txn(|txn| {
            read_page(
                txn,
                key,
                digest,
                fingerprint,
                section,
                number,
                PageScope::OmittedFromReceipt,
            )
        })
    }
}

// Negative control for the disk boundary. Only this test opens a separate
// copy with bare redb. Both readers use exactly the product lookup above.
#[cfg(all(test, feature = "testkit"))]
#[test]
fn bare_redb_returns_a_false_request_conflict() {
    use super::{Descriptor, ErrorClass, Options, tests::Directory};
    use std::fs;

    let dir = Directory::new();
    let descriptor = Descriptor {
        root_key: crate::public_key(&[1; 32]),
        nonce: [2; 16],
    };
    let repo = crate::repo_id(&descriptor.root_key, &descriptor.nonce);
    let key = RequestKey {
        creating_key: descriptor.root_key,
        request_id: [3; 16],
    };
    let record = codec::RequestRecord {
        digest: [4; 32],
        received: None,
        form: Form::Command,
        outcome: codec::Outcome::Committed {
            ops: vec![],
            detail: codec::Detail::AlreadyAchieved,
        },
    };
    let mut store = Store::create(&dir.0, &descriptor, repo, Options::default(), &|| None).unwrap();
    store.write_test_record(key, &record).unwrap();
    let expected = store.request_status(key, record.digest).unwrap();
    assert!(matches!(expected, RequestStatus::Receipt(_)));
    store.close().unwrap();

    let path = dir.0.join("ledger.redb");
    let mut bytes = fs::read(&path).unwrap();
    let at = bytes
        .windows(record.digest.len())
        .position(|b| b == record.digest)
        .unwrap();
    bytes[at] ^= 1;
    let copy = dir.0.join("bare.redb");
    fs::write(&copy, &bytes).unwrap();
    let db = redb::Database::open(copy).unwrap();
    assert_eq!(
        request_status(&db.begin_read().unwrap(), repo, key, record.digest).unwrap(),
        RequestStatus::RequestConflict
    );
    db.close().unwrap();
    fs::write(&path, bytes).unwrap();
    let answer = Store::open(&dir.0, repo, Options::default(), &|| None)
        .and_then(|s| s.request_status(key, record.digest));
    assert_eq!(answer.unwrap_err().class(), ErrorClass::Corrupt);
}
