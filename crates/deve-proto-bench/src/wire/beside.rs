//! What runs beside a large request: a small command at a fixed cadence on a
//! connection of its own, and, for run B, a new connection every second. A
//! refused or late one of either is a result, not a failure of the run.

use super::client::{self, Connected, Target};
use crate::{spike2::production::plan::request_id, stats::percentiles};
use anyhow::{Context, Result, anyhow, bail, ensure};
use deve_model::{
    BranchId, DocId, IntentId, OpId,
    json::Encode,
    request::{Command, CommandBase, EditInput, RequestForm, RequestV1, Splice},
    wire::*,
};
use deve_protocol::client::Response;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// A hang guard on a call that may wait for a settlement: a small command
/// does, for all of it, and that wait is what is measured.
pub(super) const HOLD: Duration = Duration::from_secs(1800);
/// No thread here sends more than this, however its run ends.
const MOST: u32 = 200_000;

/// One small command or one new connection.
#[derive(Clone)]
pub(super) struct Sample {
    pub scheduled: Instant,
    pub sent: Instant,
    pub answered: Instant,
    /// Why it did not succeed.
    pub refused: Option<String>,
}

/// A thread that sends until it is told when to end.
pub(super) struct Beside {
    until: Arc<OnceLock<Instant>>,
    thread: JoinHandle<Result<Stopped>>,
}

/// What a sender saw, and why it stopped before it was told to, if it did: a
/// run whose sender did has not measured what it was to.
pub(super) struct Stopped {
    pub samples: Vec<Sample>,
    pub gave_up: Option<String>,
}

impl Beside {
    /// Sends everything scheduled before `until` and gives what it saw.
    pub fn stop(self, until: Instant) -> Result<Stopped> {
        let _ = self.until.set(until);
        match self.thread.join() {
            Ok(stopped) => stopped,
            Err(_) => bail!("a thread of the run panicked"),
        }
    }
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

/// The scheduled times of a run: one a `period`, from now until `until` is set
/// and passed. A late sender is not rescheduled, so its latency from the
/// schedule holds the wait.
async fn next(start: Instant, period: Duration, k: u32, until: &OnceLock<Instant>) -> bool {
    let at = start + period * k;
    tokio::time::sleep_until(at.into()).await;
    until.get().is_none_or(|&end| at < end)
}

impl Stopped {
    fn told(samples: Vec<Sample>) -> Self {
        Self {
            samples,
            gave_up: None,
        }
    }

    fn early(samples: Vec<Sample>, why: &anyhow::Error) -> Self {
        Self {
            samples,
            gave_up: Some(format!("{why:#}")),
        }
    }
}

/// A connection, and the version `doc` is at.
async fn attach(target: &Target, doc: DocId) -> Result<(Connected, Vec<OpId>)> {
    let mut host = client::connect(target).await?;
    let heads = tokio::time::timeout(HOLD, client::heads(&mut host, doc));
    let base = heads.await.context("no answer to stream.open")??;
    Ok((host, base))
}

/// One-character inserts at the start of `doc`, one in flight, one a
/// `period`. Each names the version the one before made, so none is stale.
pub(super) fn commands(
    target: Target,
    doc: DocId,
    seed: u64,
    index: u16,
    period: Duration,
) -> Beside {
    let until = Arc::new(OnceLock::new());
    let end = Arc::clone(&until);
    let thread = thread::spawn(move || {
        runtime()?.block_on(async move {
            let (mut host, mut base) = match attach(&target, doc).await {
                Ok(attached) => attached,
                Err(e) => return Ok(Stopped::early(Vec::new(), &e)),
            };
            let mut samples = Vec::new();
            let start = Instant::now();
            for k in 0..MOST {
                if !next(start, period, k, &end).await {
                    return Ok(Stopped::told(samples));
                }
                let id = request_id(seed, index, k);
                let sent = Instant::now();
                let call = insert(&mut host, &target, doc, &base, id);
                let outcome = tokio::time::timeout(HOLD, call).await;
                let answered = Instant::now();
                let mut lost = false;
                let refused = match outcome {
                    Ok(Ok(Ok(done))) => {
                        base = done.ops;
                        None
                    }
                    Ok(Ok(Err(code))) => Some(code),
                    Ok(Err(e)) => {
                        lost = true;
                        Some(format!("{e:#}"))
                    }
                    Err(_) => {
                        lost = true;
                        Some("no answer".into())
                    }
                };
                samples.push(Sample {
                    scheduled: start + period * k,
                    sent,
                    answered,
                    refused,
                });
                // The connection is gone: the next command needs a new one,
                // and the version the host is at now.
                if lost {
                    match attach(&target, doc).await {
                        Ok(next) => (host, base) = next,
                        Err(e) => return Ok(Stopped::early(samples, &e)),
                    }
                }
            }
            let bound = anyhow!("past the bound of {MOST}");
            Ok(Stopped::early(samples, &bound))
        })
    });
    Beside { until, thread }
}

/// One connection a `period`: `hello`, then dropped.
pub(super) fn probes(target: Target, period: Duration) -> Beside {
    let until = Arc::new(OnceLock::new());
    let end = Arc::clone(&until);
    let thread = thread::spawn(move || {
        runtime()?.block_on(async move {
            let mut samples = Vec::new();
            let start = Instant::now();
            for k in 0..MOST {
                if !next(start, period, k, &end).await {
                    return Ok(Stopped::told(samples));
                }
                let sent = Instant::now();
                let taken = tokio::time::timeout(HOLD, client::hello(&target)).await;
                let refused = match taken {
                    Ok(Ok(_)) => None,
                    Ok(Err(e)) => Some(format!("{e:#}")),
                    Err(_) => Some("no answer".into()),
                };
                samples.push(Sample {
                    scheduled: start + period * k,
                    sent,
                    answered: Instant::now(),
                    refused,
                });
            }
            let bound = anyhow!("past the bound of {MOST}");
            Ok(Stopped::early(samples, &bound))
        })
    });
    Beside { until, thread }
}

async fn insert(
    host: &mut Connected,
    target: &Target,
    doc: DocId,
    base: &[OpId],
    id: RequestId,
) -> Result<Result<Committed, String>> {
    let edit = Command::DocEdit {
        doc,
        base: CommandBase {
            branch: BranchId::MAIN,
            base: base.iter().copied().collect(),
            intent: IntentId(id),
        },
        merge: false,
        input: EditInput::Splices(vec![Splice {
            pos: 0,
            len: 0,
            text: "b",
        }]),
    };
    let request = RequestV1::command(target.repo, host.author, edit)?;
    let digest = request.digest();
    let RequestForm::Command(command) = request.form else {
        bail!("a command");
    };
    let call = Call::Command(CommandCall {
        creating_key: host.host_key,
        request_id: id,
        digest,
        repo: target.repo,
        method_version: 1,
        command,
    });
    let response = host.client.call(&call).await?;
    let done = committed(response, digest)?;
    if let Ok(done) = &done {
        ensure!(done.count == 1, "a keystroke committed {} ops", done.count);
    }
    Ok(done)
}

/// What a command committed: how many ops, and the first page of them, which
/// is all of a small command's.
pub(super) struct Committed {
    pub count: u64,
    pub ops: Vec<OpId>,
}

/// What a command committed, or why it did not.
pub(super) fn committed(
    response: Response<'_>,
    digest: Digest,
) -> Result<Result<Committed, String>> {
    Ok(match response {
        Response::Result(Reply::Command(answer) | Reply::WriteFinish(answer)) => {
            match answer.outcome {
                WriteOutcome::Receipt(r) => {
                    ensure!(r.digest == digest, "a receipt of another request");
                    match r.state {
                        ReceiptState::Committed => {
                            ensure!(r.ops.iter().all(|o| o.new), "an op that was there");
                            Ok(Committed {
                                count: r.op_count,
                                ops: r.ops.iter().map(|o| o.op).collect(),
                            })
                        }
                        ReceiptState::Rejected(rejection) => Err(rejection.code.name().to_string()),
                    }
                }
                WriteOutcome::Waiting(w) => Err(format!("waiting for {}", w.count)),
            }
        }
        Response::Result(_) => bail!("a command answered with another method's reply"),
        Response::Error(e) => Err(format!("{:?}", e.code())),
    })
}

/// `write.begin` and every part of `bytes`: the upload's id, and how many
/// parts there were.
pub(super) async fn send_parts(
    host: &mut Connected,
    id: RequestId,
    digest: Digest,
    bytes: &[u8],
) -> Result<(u32, u32)> {
    let width = host.limits.part_bytes as usize;
    let count = u32::try_from(bytes.len().div_ceil(width))?;
    let begin = Call::WriteBegin(WriteBegin {
        creating_key: host.host_key,
        request_id: id,
        digest,
        total_bytes: bytes.len() as u64,
        part_count: count,
    });
    let upload = match host.client.call(&begin).await? {
        Response::Result(Reply::WriteBegin(u)) => u.upload_id,
        other => bail!("write.begin: {other:?}"),
    };
    for (index, chunk) in (0..).zip(bytes.chunks(width)) {
        let encoded = deve_model::wire::Bytes(chunk.to_vec()).to_json();
        let part = Call::WritePart(WritePart {
            creating_key: host.host_key,
            request_id: id,
            digest,
            upload_id: upload,
            index,
            data: PartData::new(&encoded[1..encoded.len() - 1]),
        });
        match host.client.call(&part).await? {
            Response::Result(Reply::WritePart(_)) => {}
            other => bail!("write.part: {other:?}"),
        }
    }
    Ok((upload, count))
}

/// The latencies of the samples `keep` takes: of those that succeeded, and
/// the refusals by their reason.
pub(super) fn latencies(samples: &[Sample], keep: impl Fn(&Sample) -> bool) -> Value {
    let mut refused: BTreeMap<&str, u64> = BTreeMap::new();
    let mut from_scheduled = Vec::new();
    let mut from_sent = Vec::new();
    let mut count = 0u64;
    let mut longest = 0;
    for sample in samples.iter().filter(|s| keep(s)) {
        count += 1;
        let waited = sample.answered.saturating_duration_since(sample.scheduled);
        longest = longest.max(waited.as_nanos() as u64);
        match &sample.refused {
            Some(why) => *refused.entry(why).or_default() += 1,
            None => {
                let since = |at| sample.answered.saturating_duration_since(at).as_nanos() as u64;
                from_scheduled.push(since(sample.scheduled));
                from_sent.push(since(sample.sent));
            }
        }
    }
    json!({
        "sent": count,
        "refused": refused,
        // Of every one, the refused and the unanswered too.
        "longest_ns": longest,
        "from_scheduled_ns": percentiles(&from_scheduled),
        "from_sent_ns": percentiles(&from_sent),
    })
}
