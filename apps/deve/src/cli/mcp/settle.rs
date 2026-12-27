//! Recovery is local to one tool call. Once a candidate is sent, even a
//! lost signing refusal must be returned before a later call can try n+1.
use super::*;
use deve_model::{
    IntentId,
    request::{Command, RequestForm, RequestV1},
    wire::{NextBase, ReceiptState, RequestId},
};
use deve_protocol::{client::Failure, limits::HostLimits, parts::UploadPlan};
use session::Heard;
use sha2::{Digest, Sha256};

struct Request<'a> {
    key: SignerKey,
    intent: IntentId,
    zero: RequestV1<'a>,
    actual: RequestV1<'a>,
    digest: wire::Digest,
}

fn first(hash: Sha256, request: &RequestV1<'_>) -> [u8; 16] {
    let mut hash = hash;
    request.emit(|bytes| hash.update(bytes));
    hash.finalize()[..16].try_into().unwrap()
}

impl<'a> Request<'a> {
    fn new(key: SignerKey, zero: RequestV1<'a>) -> Result<Self> {
        if zero.encoded_len() > u64::from(HostLimits::default().wire.request_bytes) {
            return Err(Fault::new("RequestTooLarge"));
        }
        let intent = IntentId(first(
            Sha256::new()
                .chain_update(b"deve-notebook.mcp-intent\0")
                .chain_update(key.0),
            &zero,
        ));
        let RequestForm::Command(c) = &zero.form else {
            unreachable!()
        };
        let mut cmd = c.command().clone();
        match &mut cmd {
            Command::DocCreate { base, .. }
            | Command::DirCreate { base, .. }
            | Command::TreeRename { base, .. }
            | Command::TreeMove { base, .. }
            | Command::TreeDelete { base, .. }
            | Command::DocEdit { base, .. }
            | Command::UndoIntent { base, .. } => base.intent = intent,
            _ => unreachable!("not an MCP command"),
        }
        let actual =
            RequestV1::command(zero.repo, c.author(), cmd).expect("only the intent changed");
        let digest = actual.digest();
        Ok(Self {
            key,
            intent,
            zero,
            actual,
            digest,
        })
    }

    fn id(&self, n: u32) -> RequestId {
        first(
            Sha256::new()
                .chain_update(b"deve-notebook.mcp-request\0")
                .chain_update(n.to_be_bytes()),
            &self.zero,
        )
    }

    async fn send(&self, client: &mut Client, id: RequestId) -> Result<Heard> {
        let RequestForm::Command(command) = &self.actual.form else {
            unreachable!()
        };
        // The host checks a recorded request before judging the current
        // author. A revocation must not hide an earlier commit on replay.
        let call = Call::Command(wire::CommandCall {
            creating_key: self.key,
            request_id: id,
            digest: self.digest,
            repo: self.actual.repo,
            method_version: 1,
            command: command.clone(),
        });
        let response = match client.call(&call).await {
            Err(Failure::Size) => {
                let plan = UploadPlan::write(self.key, id, &self.actual)
                    .ok_or_else(|| Fault::new("RequestTooLarge"))?;
                client.upload(&plan).await?
            }
            result => result?,
        };
        answer(response)
    }
}

fn answer(response: Response<'_>) -> Result<Heard> {
    session::heard(response).map_err(|r| CallError::Refused(r).into())
}

fn signing(receipt: &wire::Receipt) -> bool {
    matches!(&receipt.state,ReceiptState::Rejected(reason) if reason.code.name().starts_with("SigningRefused:"))
}

fn committed(heard: &Heard) -> bool {
    matches!(heard, Heard::Receipt(r, _) if r.state == ReceiptState::Committed)
}

struct Attempt {
    n: u32,
    sent: bool,
    /// The host said that this request is committed.
    committed: bool,
    id: RequestId,
}

impl Attempt {
    fn unsettled(&self) -> Fault {
        Fault(
            json!({"code":"unsettled","request_id":hex(&self.id),"message":"Repeat the identical call under the same key and author."}),
        )
    }

    fn interrupted(&self, failure: Fault) -> Fault {
        if !self.sent {
            return failure;
        }
        if failure.code() == "StoreCorrupt" {
            let mut stop = failure;
            stop.0["request_id"] = json!(hex(&self.id));
            stop.0["unsettled"] = json!(true);
            stop.0["message"] = json!(
                "Write outcome unknown. Stop and tell the owner. Check the store and its backup."
            );
            return stop;
        }
        let mut open = self.unsettled();
        open.0["cause"] = json!(failure.code());
        if let Some(message) = failure.0.get("message") {
            open.0["message"] = json!(format!(
                "Write outcome unknown. {}",
                message.as_str().unwrap_or_default()
            ));
        }
        open
    }

    async fn run(
        &mut self,
        server: &mut Server,
        request: &Request<'_>,
        until: Instant,
    ) -> Result<Value> {
        let client = server.host.connect(until).await?;
        for n in self.n..32 {
            self.n = n;
            self.id = request.id(n);
            let status = Call::RequestStatus(wire::RequestStatus {
                request_id: self.id,
                digest: request.digest,
            });
            let status = answer(client.call(&status).await?)?;
            self.committed |= committed(&status);
            let response = match status {
                Heard::Receipt(r, _) if signing(&r) && !self.sent && n < 31 => continue,
                Heard::Receipt(r, _) if r.state != ReceiptState::Committed => {
                    Heard::Receipt(r, None)
                }
                // Status lacks next_base. Replay also a known commit for its full answer.
                Heard::Receipt(..) | Heard::Unknown | Heard::Waiting(_) => {
                    if Instant::now() >= until {
                        return Err(self.unsettled());
                    }
                    self.sent = true;
                    request.send(client, self.id).await?
                }
                other => other,
            };
            self.committed |= committed(&response);
            return match response {
                Heard::Receipt(receipt, next) => {
                    outcome(
                        client,
                        &mut server.cache,
                        server.branch,
                        request.intent,
                        *receipt,
                        next,
                    )
                    .await
                }
                Heard::Conflict => Err(Fault::new("RequestConflict")),
                Heard::Waiting(_) => Err(self.unsettled()),
                _ => unreachable!("not a wire outcome"),
            };
        }
        unreachable!("the last candidate never advances")
    }
}

pub(super) async fn write(
    server: &mut Server,
    change: &tools::Change,
    until: Instant,
) -> Result<Value> {
    let repo = server.host.place.repo;
    let mut retries = 0;
    let mut corrupt = false;
    let request = loop {
        let prepare = async {
            let client = server.host.connect(until).await?;
            // After a revocation the host names no author, but still has the receipts.
            server.author = client.author().or(server.author);
            let zero = writes::prepare(
                repo,
                server.author,
                client,
                &mut server.cache,
                server.branch,
                change,
                until,
            )
            .await?;
            Request::new(server.host.key.expect("bound"), zero)
        };
        match timeout_at(until, prepare)
            .await
            .map_err(|_| Fault::new("DeadlineExceeded"))?
        {
            Ok(request) => break request,
            Err(e)
                if !corrupt
                    && retries < 3
                    && matches!(
                        e.code(),
                        "ConnectionLost"
                            | "StoreCorrupt"
                            | "StoreIo"
                            | "StoreStopped"
                            | "CounterOverflow"
                    ) =>
            {
                corrupt = e.code() == "StoreCorrupt";
                retries += 1;
                server.host.client = None;
            }
            Err(e) => return Err(e),
        }
    };
    let mut attempt = Attempt {
        n: 0,
        sent: false,
        committed: false,
        id: request.id(0),
    };
    for retry in retries..=3 {
        let recovering = attempt.sent;
        let failure = match timeout_at(until, attempt.run(server, &request, until)).await {
            Ok(Ok(answer)) => return Ok(answer),
            Ok(Err(e)) => e,
            Err(_) => return Err(attempt.unsettled()),
        };
        match failure.code() {
            "StoreCorrupt" if !corrupt && retry < 3 => corrupt = true,
            "ConnectionLost"
            | "CounterOverflow"
            | "StoreIo"
            | "StoreStopped"
            | "HostDied"
            | "HostStartTimeout"
            | "PageCursorInvalid:ReceiptChanged" => {
                if corrupt {
                    return Err(attempt.interrupted(Fault::new("StoreCorrupt")));
                }
            }
            "ClockUnavailable" => return Err(attempt.unsettled()),
            "StoreCorrupt" => return Err(attempt.interrupted(failure)),
            _ if (recovering || attempt.committed) && failure.0.get("request_id").is_none() => {
                return Err(attempt.interrupted(failure));
            }
            _ => return Err(failure),
        }
        server.host.client = None;
    }
    Err(attempt.unsettled())
}

async fn detail(
    client: &mut Client,
    receipt: &mut wire::Receipt,
) -> Result<deve_ledger::store::codec::Detail> {
    let bytes = match receipt.detail.take() {
        Some(bytes) => bytes.0,
        None => {
            const WIDTH: u64 = deve_ledger::store::codec::DETAIL_PAGE_BYTES as u64;
            let mut bytes = Vec::new();
            for page in 0..receipt.detail_bytes.div_ceil(WIDTH) {
                let call = Call::RequestDetail(wire::RequestDetail {
                    request_id: receipt.request_id,
                    digest: receipt.digest,
                    fingerprint: receipt.fingerprint,
                    section: 2,
                    page,
                });
                match client.call(&call).await? {
                    Response::Result(Reply::RequestDetail(wire::RequestDetailResult {
                        content: wire::DetailPage::Detail(data),
                    })) => {
                        if data.0.len() as u64 != (receipt.detail_bytes - page * WIDTH).min(WIDTH) {
                            return Err(Fault::new("UnexpectedResponse"));
                        }
                        bytes.extend(data.0);
                    }
                    other => return Err(session::unexpected(other).into()),
                }
            }
            bytes
        }
    };
    deve_ledger::store::codec::decode_detail(receipt.detail_tag, &bytes)
        .map_err(|_| Fault::new("UnexpectedResponse"))
}

async fn outcome(
    client: &mut Client,
    cache: &mut reads::Cache,
    branch: BranchId,
    intent: IntentId,
    mut receipt: wire::Receipt,
    next: Option<NextBase>,
) -> Result<Value> {
    use deve_ledger::store::codec::{Conflict, Detail};
    let detail = match &receipt.state {
        ReceiptState::Rejected(r) if !r.code.name().starts_with("BaseConflict:") => Detail::None,
        _ => detail(client, &mut receipt).await?,
    };
    let mut result = match &receipt.state {
        ReceiptState::Committed => json!({"intent":spelled(&intent)}),
        ReceiptState::Rejected(reason) => Fault::new(reason.code.name()).0,
    };
    result["request_id"] = json!(hex(&receipt.request_id));
    match detail {
        Detail::Created(id) => result["id"] = json!(spelled(&id)),
        Detail::AlreadyAchieved => result["already_achieved"] = json!(true),
        Detail::VisibleChanged(_) => {
            let encoded = super::super::detail::json(&detail).unwrap();
            let mut data: Value = serde_json::from_str(&encoded.0).unwrap();
            result["visible_changed"] = data["visible_changed"].take();
        }
        Detail::BaseConflict(conflict) => {
            result["version"] = json!(cache.name(&conflict.current.into_iter().collect())?);
            match conflict.conflict {
                Conflict::MovedToTrash(node) => result["moved_to_trash"] = json!(spelled(&node)),
                Conflict::Ranges { hunks, .. } => {
                    let text = cache
                        .text(
                            client,
                            branch,
                            conflict.doc,
                            &conflict.base.into_iter().collect(),
                        )
                        .await
                        .ok();
                    // Bound both the JSON tree and its second, text encoding.
                    const MAX_HUNKS: usize = 2048;
                    let mut snippets = Vec::with_capacity(hunks.len().min(MAX_HUNKS));
                    if hunks.len() > MAX_HUNKS {
                        result["total_hunks"] = json!(hunks.len());
                    }
                    let mut chars = text.as_deref().unwrap_or_default().chars();
                    let mut pos = 0;
                    for hunk in hunks.into_iter().take(MAX_HUNKS) {
                        let range = hunk.range;
                        let mut item = json!({"reason":super::super::detail::reason(range.reason),"range":[range.lo,range.hi]});
                        let Some(text) = &text else {
                            snippets.push(item);
                            continue;
                        };
                        if range.lo < pos {
                            chars = text.chars();
                            pos = 0;
                        }
                        if pos < range.lo {
                            chars.nth((range.lo - pos - 1) as usize);
                        }
                        pos = range.lo;
                        let snippet: String = chars
                            .clone()
                            .take((range.hi - range.lo).min(200) as usize)
                            .collect();
                        item["text"] = json!(snippet);
                        snippets.push(item);
                    }
                    result["hunks"] = Value::Array(snippets);
                }
            }
        }
        _ => {}
    }
    if let ReceiptState::Rejected(_) = receipt.state {
        return Err(Fault(result));
    }
    match next {
        Some(NextBase::Unavailable(v)) => result["unavailable"] = json!({"count":v.count}),
        None => (),
        Some(NextBase::Version(v)) => {
            // A receipt stays a commit even if the adapter cannot retain its next base.
            let heads = session::heads(client, &v).await.ok();
            match heads.and_then(|heads| cache.name(&heads).ok()) {
                Some(name) => result["version"] = json!(name),
                None => result["unavailable"] = json!({"count":v.count}),
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{ActorId, OpId, RepoId, request::CommandBase};
    #[test]
    fn frozen_ids_use_the_zero_intent_request() {
        let zero = RequestV1::command(
            RepoId([1; 32]),
            ActorId([2; 32]),
            Command::TreeDelete {
                node: NodeId([3; 32]),
                base: CommandBase {
                    branch: BranchId([4; 16]),
                    base: [OpId([5; 32])].into(),
                    intent: IntentId([0; 16]),
                },
            },
        )
        .unwrap();
        let request = Request::new(SignerKey([6; 32]), zero.clone()).unwrap();
        assert_eq!(hex(&request.intent.0), "9ea1e44509960d68a57c025db4eb1f71");
        for (n, id) in [
            (0, "8860748156a920d05aff4430c2d2bb6d"),
            (1, "4446ba52cf911191ee2076a0e7fbb43a"),
            (31, "ea2b03da1c591663b31598585253d133"),
        ] {
            assert_eq!(hex(&request.id(n)), id);
        }
        let other = Request::new(SignerKey([7; 32]), zero).unwrap();
        assert_ne!(request.intent, other.intent);
        assert_eq!(request.id(0), other.id(0));
        assert_ne!(request.digest, other.digest);
    }
}
