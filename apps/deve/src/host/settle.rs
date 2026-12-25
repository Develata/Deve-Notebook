//! Decode one owned request at the writer's turn and resolve its answer.
use super::{
    log::{Event, Log},
    missing::Missing,
    read::Reads,
    receipt,
};
use deve_core::{Engine, ReadError, Session};
use deve_ledger::store::{
    self, Clock, PageAnswer, Settlement, StoreError,
    codec::{OPS_PER_PAGE, ReceiptState, RequestKey, Section},
};
use deve_model::{
    OpId, RepoId,
    request::{Command, RequestForm, RequestV1, request_digest},
    wire::{self, *},
};
use std::time::Duration;

type Answer = store::Result<Result<WriteAnswer, Error<'static>>>;

/// A settlement whose anchor checks take longer than this is logged (S1 §11).
const ANCHOR_REPORT: Duration = Duration::from_secs(2);

pub(super) struct Writer<'a> {
    pub engine: &'a mut Engine,
    pub missing: &'a mut Missing,
    pub reads: &'a mut Reads,
    pub clock: Clock<'a>,
    pub session: &'a Session,
    pub log: Option<&'a Log>,
}

impl Writer<'_> {
    /// Call it straight after a settlement: the time is the last one's.
    fn report_anchor_checks(&self, request: RequestId) {
        if let Some(log) = self.log
            && let Some(total) = self.engine.anchor_check_time()
            && total > ANCHOR_REPORT
        {
            log.event(Event::AnchorCheck { request, total });
        }
    }

    pub fn write(
        &mut self,
        key: RequestKey,
        pin: RepoId,
        digest: Digest,
        method: Method,
        bytes: &[u8],
    ) -> Answer {
        debug_assert_eq!(key.creating_key, self.session.key());
        match method {
            Method::Command(_) => {
                let Ok(request) = RequestV1::decode_command(bytes) else {
                    return Ok(Err(receipt::invalid("request", ParamRule::Value)));
                };
                self.command(key, &request)
            }
            Method::EntrySubmit => self.assembled(key, pin, digest, bytes, false),
            Method::WriteFinish => self.assembled(key, pin, digest, bytes, true),
            _ => unreachable!("a write has a settling method"),
        }
    }

    // Single entries passed step 3 on arrival. At finish, strict decoding comes first.
    fn assembled(
        &mut self,
        key: RequestKey,
        pin: RepoId,
        digest: Digest,
        bytes: &[u8],
        verify_digest: bool,
    ) -> Answer {
        let mut frames = Vec::new();
        // The session decoder takes the same answer from the engine at start (G10).
        let request =
            match wire::decode_assembled(bytes, self.engine.accepts_whole_text(), &mut frames) {
                Ok(request) => request,
                Err(e) => return Ok(Err(e)),
            };
        if verify_digest {
            let computed = request_digest(bytes);
            if digest != computed {
                return Ok(Err(Error::DigestMismatch(ComputedDigest { computed })));
            }
        }
        if request.repo != pin {
            return Ok(Err(Error::RepositoryMismatch(HostRepo { repo: pin })));
        }
        if let RequestForm::Command(_) = request.form {
            return self.command(key, &request);
        }
        let settlement = self
            .engine
            .settle_entry(key, pin, digest, &frames, self.clock)?;
        self.report_anchor_checks(key.request_id);
        if let Settlement::Waiting { missing } = settlement {
            let waiting = self.missing.remember(key, digest, missing)?;
            return Ok(Ok(WriteAnswer {
                outcome: WriteOutcome::Waiting(waiting),
                next_base: None,
            }));
        }
        self.terminal(key, pin, settlement, None)
    }

    fn command(&mut self, key: RequestKey, request: &RequestV1<'_>) -> Answer {
        let RequestForm::Command(c) = &request.form else {
            unreachable!("command request")
        };
        let cmd = c.command();
        let result = self.engine.command(self.session, key.request_id, request);
        let settlement = match receipt::command(result)? {
            Ok(s) => s,
            Err(e) => return Ok(Err(e)),
        };
        self.report_anchor_checks(key.request_id);
        self.terminal(key, request.repo, settlement, Some(cmd))
    }

    fn terminal(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        settlement: Settlement,
        command: Option<&Command<'_>>,
    ) -> Answer {
        let mut base = None;
        if let Settlement::Receipt(r) = &settlement {
            self.missing.remove(key);
            if let Some(cmd) = command
                && r.state == ReceiptState::Committed
                && !matches!(
                    cmd,
                    Command::BranchAliasPut { .. } | Command::BranchAliasRemove { .. }
                )
            {
                #[cfg(feature = "testkit")]
                super::engine::faults::ANSWER.with(super::engine::faults::fire)?;
                base = Some(next_base(self.engine, self.reads, cmd, r)?);
            }
        }
        receipt::terminal(settlement, repo, base)
    }
}

pub(super) fn next_base(
    engine: &Engine,
    reads: &mut Reads,
    cmd: &Command<'_>,
    r: &store::Receipt,
) -> store::Result<NextBase> {
    let mut ops: Vec<_> = r.inline_ops.iter().map(|op| op.id).collect();
    for number in 1..r.op_count.div_ceil(OPS_PER_PAGE as u64) {
        let PageAnswer::Page(bytes) =
            engine.request_detail(r.key, r.digest, r.fingerprint, Section::Ops, number)?
        else {
            return Err(StoreError::StoreCorrupt("missing committed op page"));
        };
        // Section 1 has validated 33-byte entries (OpId followed by the new flag).
        ops.extend(
            bytes
                .chunks_exact(33)
                .map(|entry| OpId(entry[..32].try_into().unwrap())),
        );
    }
    let frontier = match engine.next_base(cmd, ops) {
        Ok(Some(f)) => f,
        Err(ReadError::Store(e)) => return Err(e),
        _ => {
            return Err(StoreError::StoreCorrupt(
                "unresolvable committed command base",
            ));
        }
    };
    let count = frontier.len() as u64;
    Ok(match reads.next_base(frontier)? {
        Some(version) => NextBase::Version(version),
        None => NextBase::Unavailable(Unavailable { count }),
    })
}
