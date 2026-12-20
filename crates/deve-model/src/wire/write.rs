//! Write outcomes, entries and multipart uploads.

use super::*;

object! { WriteAnswer {
    outcome: WriteOutcome,
    next_base: Option<NextBase>,
} }

variants! { WriteOutcome {
    Receipt(Box<Receipt>) => "receipt",
    Waiting(Waiting) => "waiting",
} }

object! { Waiting {
    count: u32,
    judgment: Judgment,
} }

variants! { NextBase {
    Version(Version) => "version",
    Unavailable(Unavailable) => "unavailable",
} }

object! { Unavailable {
    count: u64,
} }

object! { Receipt {
    repo: RepoId,
    creating_key: SignerKey,
    request_id: RequestId,
    digest: Digest,
    state: ReceiptState,
    op_count: u64,
    detail_tag: u16,
    detail_bytes: u64,
    fingerprint: Digest,
    ops: Vec<OpEntry> => |r, o| decode::list(r, o, 0, 1024),
    detail: Option<Bytes>,
} }

variants! { ReceiptState {
    Committed => "committed",
    Rejected(Rejection) => "rejected",
} }

object! { Rejection {
    code: Code => recorded,
    failing: Option<FailingOp>,
} }

object! { FailingOp {
    index: u32,
    op: Option<OpId>,
} }

object! { OpEntry {
    op: OpId,
    new: bool,
} }

object! { EntrySubmit {
    creating_key: SignerKey,
    request_id: RequestId,
    digest: Digest,
    repo: RepoId,
    frames: Frames,
} }

object! { Upload {
    upload_id: u32,
    received: u32,
} }

object! { Received {
    received: u32,
} }

object! { WriteBegin {
    creating_key: SignerKey,
    request_id: RequestId,
    digest: Digest,
    total_bytes: u64,
    part_count: u32,
} }

object! { WritePart<'a> {
    upload_id: u32,
    creating_key: SignerKey,
    request_id: RequestId,
    digest: Digest,
    index: u32,
    data: PartData<'a>,
} }

object! { WriteFinish {
    upload_id: u32,
    creating_key: SignerKey,
    request_id: RequestId,
    digest: Digest,
} }

object! { WriteAbort {
    upload_id: u32,
    creating_key: SignerKey,
    request_id: RequestId,
    digest: Digest,
} }

use crate::request::{
    COMMAND_FORM, CommandV1, DecodeError, FieldError, Reader, RequestForm, RequestV1,
    SIGNED_ENTRY_FORM,
};

fn recorded(raw: Raw<'_>, options: Options) -> Result<Code> {
    Code::from_recorded_name(&Text::decode(raw, options)?).ok_or_else(|| ParamRule::Value.into())
}

/// Nonempty signed entry. All frames share one allocation, including repeated or empty frames.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frames {
    data: Vec<u8>,
    lengths: Vec<u32>,
}

impl Frames {
    /// Pack ordered occurrences for a client request.
    pub fn new<'a>(
        frames: impl IntoIterator<Item = &'a [u8]>,
    ) -> std::result::Result<Self, crate::request::RequestError> {
        use crate::request::RequestError;
        let mut data = Vec::new();
        let mut lengths = Vec::new();
        for f in frames {
            lengths.push(u32::try_from(f.len()).map_err(|_| RequestError::Length)?);
            data.extend_from_slice(f);
        }
        if lengths.is_empty() {
            return Err(RequestError::Empty);
        }
        u32::try_from(lengths.len()).map_err(|_| RequestError::Length)?;
        Ok(Self { data, lengths })
    }
    /// The frame slices in request order, for RequestV1::signed_entry.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &[u8]> {
        let mut rest = self.data.as_slice();
        self.lengths.iter().map(move |&n| {
            let (frame, tail) = rest.split_at(n as usize);
            rest = tail;
            frame
        })
    }
}

impl Decode<'_> for Frames {
    fn decode(raw: Raw<'_>, _: Options) -> Result<Self> {
        let items = decode::elements(raw, 1, usize::MAX)?;
        let mut lengths = Vec::with_capacity(items.len());
        let mut data = Vec::new();
        for (i, item) in items.into_iter().enumerate() {
            let start = data.len();
            crate::json::parse::text(item)
                .and_then(|s| decode::append_base64(s.as_bytes(), &mut data))
                .map_err(|e| e.index(i))?;
            lengths.push((data.len() - start) as u32);
        }
        Ok(Self { data, lengths })
    }
}
impl Encode for Frames {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        encode::array(out, self.iter().map(encode::Base64))
    }
}

/// Decode write.finish before digest comparison. The caller provides only
/// the list of borrowed frame slices. No frame or command text is copied.
pub fn decode_assembled<'a, 'b: 'a>(
    bytes: &'b [u8],
    whole: bool,
    frames: &'a mut Vec<&'b [u8]>,
) -> std::result::Result<RequestV1<'a>, Error<'static>> {
    frames.clear();
    let mut r = Reader(bytes);
    let repo = r.header().map_err(binary_error)?;
    match r.array().map_err(binary_error)? {
        [COMMAND_FORM] => {
            let command = CommandV1::decode_body(r).map_err(binary_error)?;
            if let Err(e) = command.command().fields(whole) {
                use crate::code::InvalidParamsReason::*;
                let field = match e {
                    FieldError::InvalidParams(ReservedNode) => "node",
                    FieldError::InvalidParams(MessageTooLong) => "message",
                    FieldError::InvalidParams(InvalidName) | FieldError::AliasReserved => "name",
                    FieldError::SplicesOutOfOrder(_) | FieldError::Unsupported => "input",
                };
                return Err(command::bound(e)
                    .field(field)
                    .field("request")
                    .render("request"));
            }
            Ok(RequestV1 {
                repo,
                form: RequestForm::Command(command),
            })
        }
        [SIGNED_ENTRY_FORM] => {
            let count = r.count(4).map_err(binary_error)?;
            if count == 0 {
                return Err(binary_error(DecodeError::Length));
            }
            frames.reserve(count);
            for _ in 0..count {
                let len = r.count(1).map_err(binary_error)?;
                frames.push(r.take(len).map_err(binary_error)?);
            }
            if !r.0.is_empty() {
                return Err(binary_error(DecodeError::TrailingBytes));
            }
            RequestV1::signed_entry(repo, frames).map_err(|_| binary_error(DecodeError::Length))
        }
        [_] => Err(invalid("request.form", ParamRule::Variant)),
    }
}

fn invalid(field: &'static str, rule: ParamRule) -> Error<'static> {
    Error::InvalidParams(InvalidParamsDetail {
        field: field.into(),
        rule,
    })
}

fn binary_error(error: DecodeError) -> Error<'static> {
    use DecodeError::*;
    match error {
        RequestVersion(_) => invalid("request.version", ParamRule::Value),
        MethodVersion(_) => invalid("request.method_version", ParamRule::Value),
        UnknownMethod => Error::MethodNotFound(Empty {}),
        InvalidTag { field, .. } => invalid(
            match field {
                "option" => "request.expected",
                "edit input" => "request.input",
                "merge" => "request.merge",
                _ => "request.form",
            },
            ParamRule::Variant,
        ),
        Length => invalid("request", ParamRule::Length),
        Utf8 => invalid("request", ParamRule::Utf8),
        SetOrder => invalid("request", ParamRule::Order),
        TrailingBytes => invalid("request", ParamRule::Trailing),
    }
}
