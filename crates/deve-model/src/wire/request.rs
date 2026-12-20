//! Request pages and Frontier registration.

use super::*;

object! { FrontierBegin {
    digest: Digest,
    total_bytes: u64,
    part_count: u32,
} }

object! { FrontierPart<'a> {
    upload_id: u32,
    index: u32,
    data: PartData<'a>,
} }

object! { FrontierFinish {
    upload_id: u32,
} }

object! { FrontierFinishResult {
    version: Version,
} }

object! { FrontierAbort {
    upload_id: u32,
} }

object! { RequestStatus {
    request_id: RequestId,
    digest: Digest,
} }

object! { RequestStatusResult {
    outcome: StatusOutcome,
} }

variants! { StatusOutcome {
    Receipt(Box<Receipt>) => "receipt",
    Waiting => "waiting",
    Unknown => "unknown",
    RequestConflict => "RequestConflict",
} }

object! { RequestDetail {
    request_id: RequestId,
    digest: Digest,
    fingerprint: Digest,
    section: u8 => section,
    page: u64,
} }

object! { RequestDetailResult {
    content: DetailPage,
} }

variants! { DetailPage {
    Ops(Vec<OpEntry>; |r, o| decode::list(r, o, 1, 1024)) => "ops",
    Detail(Bytes) => "detail",
} }

object! { RequestMissing {
    request_id: RequestId,
    digest: Digest,
    judgment: Judgment,
    page: u32,
} }

object! { RequestMissingResult {
    missing: Vec<OpId> => |r, o| decode::set(r, o, 1, 1024),
} }

fn section(raw: Raw<'_>, options: Options) -> Result<u8> {
    match u8::decode(raw, options)? {
        n @ (1 | 2) => Ok(n),
        _ => Err(ParamRule::Value.into()),
    }
}
