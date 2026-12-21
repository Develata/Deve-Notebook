//! Pure translation of the engine and ledger answers to deve.v1.
#[cfg(test)]
mod tests;
use deve_core::{CommandAnswer, CommandError, DeviceSignError, FieldError};
use deve_ledger::store::{self, CommandSettlement, PageAnswer, Settlement, StoreError, codec};
use deve_model::{
    OpId, RepoId,
    code::{Code, InvalidParamsReason},
    request::{self, Command},
    wire::*,
};

pub(super) fn invalid(field: &'static str, rule: ParamRule) -> Error<'static> {
    Error::InvalidParams(InvalidParamsDetail {
        field: field.into(),
        rule,
    })
}

fn field_error(error: FieldError, cmd: &Command<'_>) -> Error<'static> {
    use InvalidParamsReason::*;
    match error {
        FieldError::InvalidParams(Some(reason)) => {
            let field = match reason {
                ReservedNode => "node",
                InvalidName => "name",
                MessageTooLong => "message",
            };
            invalid(field, ParamRule::Field(reason))
        }
        FieldError::InvalidParams(None) => invalid("input.whole", ParamRule::Unsupported),
        FieldError::AliasReserved => Error::AliasReserved(Empty {}),
        FieldError::SplicesOutOfOrder => {
            // Core reports the class only. Recover the index with the model's check.
            let Err(request::FieldError::SplicesOutOfOrder(index)) = cmd.fields(false) else {
                unreachable!("model and engine agree on splice order")
            };
            Error::SplicesOutOfOrder(SpliceIndex {
                index: index as u32,
            })
        }
    }
}

pub(super) fn command(
    answer: Result<CommandAnswer, CommandError>,
    cmd: &Command<'_>,
) -> store::Result<Result<Settlement, Error<'static>>> {
    use CommandSettlement::*;
    Ok(match answer {
        Err(CommandError::Store(e)) => return Err(e),
        Err(CommandError::SignedEntry) => unreachable!("decoded a command"),
        Err(CommandError::BuilderDefect(_)) => Err(Error::BuilderDefect(Empty {})),
        Ok(CommandAnswer::FieldError(e)) => Err(field_error(e, cmd)),
        Ok(CommandAnswer::Settled(s)) => match s {
            Settled { settlement, .. } => Ok(settlement),
            Unrecorded(code) => Err(match code {
                Code::CommandNeedsHostSession => Error::CommandNeedsHostSession(Empty {}),
                Code::AuthorNotBound => Error::AuthorNotBound(Empty {}),
                Code::ClockUnavailable => Error::ClockUnavailable(Empty {}),
                _ => unreachable!("ledger restricts unrecorded command codes"),
            }),
            SignerFailed(e) => Err(match e {
                DeviceSignError::SignRefused => Error::SignRefused(Empty {}),
                DeviceSignError::DeviceKeyUnavailable => Error::DeviceKeyUnavailable(Empty {}),
            }),
        },
    })
}

pub(super) fn receipt(r: store::Receipt) -> store::Result<Receipt> {
    let state = match r.state {
        codec::ReceiptState::Committed => ReceiptState::Committed,
        codec::ReceiptState::Rejected { code, failing } => ReceiptState::Rejected(Rejection {
            code: Code::from_recorded_name(&code)
                .ok_or(StoreError::StoreCorrupt("receipt rejection code"))?,
            failing: failing.map(|f| FailingOp {
                index: f.index,
                op: f.op,
            }),
        }),
    };
    Ok(Receipt {
        repo: r.repo,
        creating_key: r.key.creating_key,
        request_id: r.key.request_id,
        digest: r.digest,
        state,
        op_count: r.op_count,
        detail_tag: r.detail_tag,
        detail_bytes: r.detail_bytes,
        fingerprint: r.fingerprint,
        ops: r
            .inline_ops
            .into_iter()
            .map(|op| OpEntry {
                op: op.id,
                new: op.new,
            })
            .collect(),
        detail: r.inline_detail.map(Bytes),
    })
}

pub(super) fn status(status: store::RequestStatus) -> store::Result<RequestStatusResult> {
    use store::RequestStatus::*;
    let outcome = match status {
        Unknown => StatusOutcome::Unknown,
        Waiting => StatusOutcome::Waiting,
        RequestConflict => StatusOutcome::RequestConflict,
        Receipt(r) => StatusOutcome::Receipt(Box::new(receipt(r)?)),
    };
    Ok(RequestStatusResult { outcome })
}

pub(super) fn detail(
    page: PageAnswer,
    section: codec::Section,
) -> Result<RequestDetailResult, Error<'static>> {
    use codec::Section;
    let bytes = match page {
        PageAnswer::RequestConflict => return Err(Error::RequestConflict(Empty {})),
        PageAnswer::Unknown | PageAnswer::Waiting | PageAnswer::ReceiptChanged => {
            return Err(Error::PageCursorInvalidReceiptChanged(Empty {}));
        }
        PageAnswer::NoSuchPage => return Err(invalid("page", ParamRule::NoSuchPage)),
        PageAnswer::Page(bytes) => bytes,
    };
    let corrupt = Error::StoreCorrupt(FatalDetail { outcome: None });
    let content = match section {
        Section::Ops => {
            let (entries, tail) = bytes.as_chunks::<33>();
            if !tail.is_empty() || !(1..=codec::OPS_PER_PAGE).contains(&entries.len()) {
                return Err(corrupt);
            }
            let mut ops = Vec::with_capacity(entries.len());
            for &[id @ .., flag] in entries {
                let new = match flag {
                    0 => false,
                    1 => true,
                    _ => return Err(corrupt),
                };
                ops.push(OpEntry { op: OpId(id), new });
            }
            DetailPage::Ops(ops)
        }
        Section::Detail if (1..=codec::DETAIL_PAGE_BYTES).contains(&bytes.len()) => {
            DetailPage::Detail(Bytes(bytes))
        }
        Section::Detail | Section::Claim => return Err(corrupt),
    };
    Ok(RequestDetailResult { content })
}

pub(super) fn terminal(
    s: Settlement,
    repo: RepoId,
    next_base: Option<NextBase>,
) -> store::Result<Result<WriteAnswer, Error<'static>>> {
    Ok(match s {
        Settlement::Receipt(r) => Ok(WriteAnswer {
            outcome: WriteOutcome::Receipt(Box::new(receipt(r)?)),
            next_base,
        }),
        Settlement::RepositoryMismatch => Err(Error::RepositoryMismatch(HostRepo { repo })),
        Settlement::RequestConflict => Err(Error::RequestConflict(Empty {})),
        Settlement::NotInitialized => Err(Error::NotInitialized(Empty {})),
        Settlement::InitLedgerNotEmpty => Err(Error::InitLedgerNotEmpty(Empty {})),
        Settlement::EmptySignedEntry => Err(invalid("frames", ParamRule::Length)),
        Settlement::Waiting { .. } => unreachable!("waiting needs a live judgment"),
    })
}
