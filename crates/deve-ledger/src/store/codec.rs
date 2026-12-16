//! The S1 §3 record codec, including the errata after D52. Record and
//! page keys carry the request's namespace; the fingerprint binds content.

mod detail;
mod streamed;
pub use detail::*;
pub use streamed::*;

use super::bytes::{self, Reader};
use super::{Result, StoreError};
use crate::wire::Writer;
use deve_model::{OpId, SignerKey};
use sha2::{Digest, Sha256};

/// Page length in operation entries in sections 1 and 3.
pub const OPS_PER_PAGE: usize = 1024;
/// Page length in unversioned detail bytes.
pub const DETAIL_PAGE_BYTES: usize = 65_536;
/// Domain tag for terminal receipts (S2 §1.4).
pub const TAG_RECEIPT: &[u8] = b"deve-notebook.receipt\0";

/// The primary key of a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RequestKey {
    /// Creator's namespace.
    pub creating_key: SignerKey,
    /// Request identifier within that namespace.
    pub request_id: [u8; 16],
}

impl RequestKey {
    /// The raw key in `requests`.
    pub fn bytes(self) -> [u8; 48] {
        let mut out = [0; 48];
        out[..32].copy_from_slice(&self.creating_key.0);
        out[32..].copy_from_slice(&self.request_id);
        out
    }

    /// The raw key in `request_chunks`.
    pub fn chunk_key(self, section: Section, page: u64) -> [u8; 57] {
        let mut out = [0; 57];
        out[..48].copy_from_slice(&self.bytes());
        out[48] = section as u8;
        out[49..].copy_from_slice(&page.to_be_bytes());
        out
    }

    /// The raw key for an op in `rejected_seen`.
    pub fn rejected_seen_key(self, id: OpId) -> [u8; 64] {
        super::disk::pair(&self.creating_key.0, &id.0)
    }

    /// The raw `rejected_seen` value recording this request.
    pub fn rejected_seen_value(self) -> [u8; 17] {
        let mut out = [bytes::VERSION; 17];
        out[1..].copy_from_slice(&self.request_id);
        out
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
/// The page's content and key discriminator.
pub enum Section {
    /// Ordered committed op entries with their flags.
    Ops = 1,
    /// The encoded typed detail.
    Detail = 2,
    /// Sorted IDs of the waiting claim.
    Claim = 3,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// A versioned value in `request_chunks` with its section and page number.
pub struct Page {
    /// Content section.
    pub section: Section,
    /// Zero-based page within the section.
    pub number: u64,
    /// Stored value, including its record version.
    pub value: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
/// The form of the original request.
pub enum Form {
    /// A host-built command.
    Command = 1,
    /// An ordered list of signed frames.
    SignedEntry = 2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// One occurrence of an op in a committed request.
pub struct ReceiptOp {
    /// The frame's ID.
    pub id: OpId,
    /// Whether the frame produced B5's New response.
    pub new: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// The first failing frame or built op.
pub struct Failing {
    /// Zero-based frame or build-order position.
    pub index: u32,
    /// The ID when the frame passed framing.
    pub op: Option<OpId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// A terminal receipt or a waiting claim.
pub enum Outcome {
    /// The request committed.
    Committed {
        /// Op occurrences in frame or build order.
        ops: Vec<ReceiptOp>,
        /// The commit's result.
        detail: Detail,
    },
    /// The request was refused.
    Rejected {
        /// Stable rejection code, including a sub-code if present.
        code: String,
        /// The frame or built op that failed, if any.
        failing: Option<Failing>,
        /// The conflict or other refusal detail.
        detail: Detail,
    },
    /// The signed entry is waiting on dependencies.
    Waiting {
        /// IDs of the claim's frames, stored as a set.
        ops: Vec<OpId>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// The request record's contents before encoding.
pub struct RequestRecord {
    /// Content digest of the original request.
    pub digest: [u8; 32],
    /// Form of the original request.
    pub form: Form,
    /// Judgment at the latest write.
    pub outcome: Outcome,
    /// Local time of the latest write in Unix milliseconds.
    pub received: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// The bytes written by settlement in one transaction.
pub struct EncodedRecord {
    /// Versioned `requests` value.
    pub value: Vec<u8>,
    /// Ordered, versioned `request_chunks` values.
    pub pages: Vec<Page>,
    /// Computed content fingerprint of a terminal receipt.
    pub fingerprint: Option<[u8; 32]>,
}

fn bad(field: &'static str) -> StoreError {
    StoreError::StoreCorrupt(field)
}

/// Encodes the header and the numbered, versioned pages in section order.
/// It canonicalizes the claim's set and the detail's ordered fields.
pub fn encode(record: &RequestRecord) -> Result<EncodedRecord> {
    encode_with(
        record,
        #[cfg(feature = "store-metrics")]
        |_| {},
    )
}

pub(super) fn encode_with(
    record: &RequestRecord,
    #[cfg(feature = "store-metrics")] mut stage: impl FnMut(&'static str),
) -> Result<EncodedRecord> {
    let mut header = bytes::writer(96);
    header.bytes(&record.digest);
    header.u8(record.form as u8);
    let mut pages = Vec::new();
    let detail = match &record.outcome {
        Outcome::Committed { ops, detail } => {
            commit_header(&mut header, ops.len() as u64);
            append_ops(&mut pages, Section::Ops, ops, 33, |w, op| {
                w.bytes(&op.id.0);
                w.u8(u8::from(op.new));
            });
            Some(detail)
        }
        Outcome::Rejected {
            code,
            failing,
            detail,
        } => {
            rejection_header(&mut header, record.form, code, *failing)?;
            Some(detail)
        }
        Outcome::Waiting { ops } => {
            if record.form != Form::SignedEntry {
                return Err(bad("command waiting claim"));
            }
            let mut ids = ops.clone();
            ids.sort_unstable();
            ids.dedup();
            header.u8(3);
            header.u64(ids.len() as u64);
            append_ops(&mut pages, Section::Claim, &ids, 32, |w, id| w.bytes(&id.0));
            None
        }
    };
    let fingerprint = if let Some(detail) = detail {
        let (tag, content) = encode_detail(detail)?;
        #[cfg(feature = "store-metrics")]
        stage("detail_encoded");
        header.u16(tag);
        header.u64(content.len() as u64);
        for (number, payload) in content.chunks(DETAIL_PAGE_BYTES).enumerate() {
            pages.push(Page {
                section: Section::Detail,
                number: number as u64,
                value: bytes::value(payload),
            });
        }
        #[cfg(feature = "store-metrics")]
        stage("detail_paged");
        let hash = receipt_fingerprint(header.as_slice(), &pages)?;
        header.bytes(&hash);
        Some(hash)
    } else {
        None
    };
    bytes::put_time(&mut header, record.received);
    Ok(EncodedRecord {
        value: header.finish(),
        pages,
        fingerprint,
    })
}

pub(super) fn commit_header(header: &mut Writer, count: u64) {
    header.u8(1);
    header.u64(count);
}

pub(super) fn rejection_header(
    header: &mut Writer,
    form: Form,
    code: &str,
    failing: Option<Failing>,
) -> Result<()> {
    check_rejection(form, code, failing)?;
    header.u8(2);
    header.str(code);
    header.u8(u8::from(failing.is_some()));
    if let Some(failing) = failing {
        header.u32(failing.index);
        header.option(failing.op.as_ref().map(|id| &id.0));
    }
    Ok(())
}

fn check_rejection(form: Form, code: &str, failing: Option<Failing>) -> Result<()> {
    if code.is_empty()
        || u32::try_from(code.len()).is_err()
        || code == "held"
        || ["new:", "duplicate:", "rejected:", "copy-refused:"]
            .iter()
            .any(|p| code.starts_with(p))
    {
        return Err(bad("rejection code"));
    }
    if form == Form::Command && failing.is_some_and(|f| f.op.is_none()) {
        return Err(bad("built op has no OpId"));
    }
    Ok(())
}

fn append_ops<T>(
    pages: &mut Vec<Page>,
    section: Section,
    values: &[T],
    width: usize,
    write: impl Fn(&mut Writer, &T),
) {
    for (number, chunk) in values.chunks(OPS_PER_PAGE).enumerate() {
        let mut page = bytes::writer(1 + chunk.len() * width);
        for item in chunk {
            write(&mut page, item);
        }
        pages.push(Page {
            section,
            number: number as u64,
            value: page.finish(),
        });
    }
}

/// Hashes the header up to the fingerprint, then versionless page
/// payloads from sections 1 and 2 in page order.
pub fn receipt_fingerprint(header_prefix: &[u8], pages: &[Page]) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    hash.update(TAG_RECEIPT);
    hash.update(header_prefix);
    let mut cursor = (Section::Ops as u8, 0);
    for page in pages {
        let section = page.section as u8;
        if section == Section::Claim as u8 || section < cursor.0 {
            return Err(bad("receipt page order"));
        }
        if section != cursor.0 {
            cursor = (section, 0);
        }
        if page.number != cursor.1 {
            return Err(bad("receipt page number"));
        }
        hash.update(bytes::payload(&page.value)?);
        cursor.1 += 1;
    }
    Ok(hash.finalize().into())
}

/// The state of a terminal receipt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReceiptState {
    /// The request committed.
    Committed,
    /// The request was refused.
    Rejected {
        /// The recorded stable code.
        code: String,
        /// The first failing frame or built op, when present.
        failing: Option<Failing>,
    },
}

pub(super) struct Header {
    pub(super) digest: [u8; 32],
    pub(super) form: Form,
    pub(super) outcome: HeaderOutcome,
    pub(super) received: Option<u64>,
}

pub(super) enum HeaderOutcome {
    Terminal(TerminalHeader),
    Waiting { op_count: u64 },
}

pub(super) struct TerminalHeader {
    pub(super) state: ReceiptState,
    pub(super) op_count: u64,
    pub(super) detail_tag: u16,
    pub(super) detail_bytes: u64,
    pub(super) fingerprint: [u8; 32],
}

pub(super) fn read_header(value: &[u8]) -> Result<Header> {
    let mut r = Reader::versioned(value)?;
    let digest = r.array()?;
    let form = match r.u8()? {
        1 => Form::Command,
        2 => Form::SignedEntry,
        _ => return Err(bad("request form")),
    };
    let (state, op_count) = match r.u8()? {
        1 => (ReceiptState::Committed, r.u64()?),
        2 => {
            let code = r.str()?.to_owned();
            let failing = r.option(|r| {
                Ok(Failing {
                    index: r.u32()?,
                    op: r.option(|r| Ok(OpId(r.array()?)))?,
                })
            })?;
            check_rejection(form, &code, failing)?;
            (ReceiptState::Rejected { code, failing }, 0)
        }
        3 if form == Form::SignedEntry => {
            let op_count = r.u64()?;
            let received = r.option(Reader::u64)?;
            r.finish()?;
            return Ok(Header {
                digest,
                form,
                outcome: HeaderOutcome::Waiting { op_count },
                received,
            });
        }
        _ => return Err(bad("request state")),
    };
    let outcome = HeaderOutcome::Terminal(TerminalHeader {
        state,
        op_count,
        detail_tag: r.u16()?,
        detail_bytes: r.u64()?,
        fingerprint: r.array()?,
    });
    let received = r.option(Reader::u64)?;
    r.finish()?;
    Ok(Header {
        digest,
        form,
        outcome,
        received,
    })
}

impl Section {
    fn layout(self) -> (usize, usize) {
        match self {
            Self::Ops => (OPS_PER_PAGE, 33),
            Self::Detail => (DETAIL_PAGE_BYTES, 1),
            Self::Claim => (OPS_PER_PAGE, 32),
        }
    }

    pub(super) fn page_count(self, count: u64) -> u64 {
        count.div_ceil(self.layout().0 as u64)
    }

    pub(super) fn page_len(self, count: u64, number: u64) -> Option<usize> {
        let (capacity, width) = self.layout();
        let remaining = count.checked_sub(number.checked_mul(capacity as u64)?)?;
        (remaining != 0).then(|| remaining.min(capacity as u64) as usize * width)
    }

    pub(super) fn page_payload(self, value: &[u8], len: usize) -> Result<&[u8]> {
        let payload = bytes::payload(value)?;
        if payload.len() != len {
            return Err(bad("request page layout"));
        }
        Ok(payload)
    }
}

fn read_op(r: &mut Reader<'_>) -> Result<ReceiptOp> {
    Ok(ReceiptOp {
        id: OpId(r.array()?),
        new: r.flag()?,
    })
}

pub(super) fn read_ops_page(payload: &[u8]) -> Result<Vec<ReceiptOp>> {
    let mut r = Reader::new(payload);
    let ops = (0..payload.len() / Section::Ops.layout().1)
        .map(|_| read_op(&mut r))
        .collect::<Result<_>>()?;
    r.finish()?;
    Ok(ops)
}

/// Decodes one record and its pages, checking exact page boundaries,
/// canonical detail and the stored receipt fingerprint.
pub fn decode(value: &[u8], all_pages: &[Page]) -> Result<RequestRecord> {
    let Header {
        digest,
        form,
        outcome,
        received,
    } = read_header(value)?;
    let mut pages = Pages(all_pages);
    let outcome = match outcome {
        HeaderOutcome::Terminal(terminal) => {
            let ops = pages.read(Section::Ops, terminal.op_count, read_op)?;
            let mut content = Vec::new();
            pages.visit(Section::Detail, terminal.detail_bytes, |payload| {
                content.extend_from_slice(payload);
                Ok(())
            })?;
            let detail = decode_detail(terminal.detail_tag, &content)?;
            let offset = value.len() - 32 - if received.is_some() { 9 } else { 1 };
            if receipt_fingerprint(&value[..offset], all_pages)? != terminal.fingerprint {
                return Err(bad("receipt fingerprint"));
            }
            match terminal.state {
                ReceiptState::Committed => Outcome::Committed { ops, detail },
                ReceiptState::Rejected { code, failing } => Outcome::Rejected {
                    code,
                    failing,
                    detail,
                },
            }
        }
        HeaderOutcome::Waiting { op_count } => {
            let ops = pages.read(Section::Claim, op_count, |r| Ok(OpId(r.array()?)))?;
            if !ops.windows(2).all(|w| w[0] < w[1]) {
                return Err(bad("claim order"));
            }
            Outcome::Waiting { ops }
        }
    };
    if !pages.0.is_empty() {
        return Err(bad("extra request pages"));
    }
    Ok(RequestRecord {
        digest,
        form,
        outcome,
        received,
    })
}

struct Pages<'a>(&'a [Page]);

impl Pages<'_> {
    fn visit(
        &mut self,
        section: Section,
        count: u64,
        mut read: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let len = section.page_count(count);
        if len > self.0.len() as u64 {
            return Err(bad("missing request pages"));
        }
        for number in 0..len {
            let (page, tail) = self
                .0
                .split_first()
                .ok_or_else(|| bad("missing request page"))?;
            if page.section != section || page.number != number {
                return Err(bad("request page layout"));
            }
            let width = section
                .page_len(count, number)
                .ok_or_else(|| bad("request page layout"))?;
            read(section.page_payload(&page.value, width)?)?;
            self.0 = tail;
        }
        Ok(())
    }

    fn read<T>(
        &mut self,
        section: Section,
        count: u64,
        read: impl Fn(&mut Reader<'_>) -> Result<T>,
    ) -> Result<Vec<T>> {
        let width = section.layout().1;
        let mut output = Vec::new();
        self.visit(section, count, |payload| {
            let mut r = Reader::new(payload);
            for _ in 0..payload.len() / width {
                output.push(read(&mut r)?);
            }
            r.finish()
        })?;
        Ok(output)
    }
}
