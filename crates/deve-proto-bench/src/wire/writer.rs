//! Run B (`ipc_writer_latency`, NV2): one request at the limit, settled in
//! one write transaction, with a small command every 50 ms beside it and a new
//! connection every second. Then, alone, the first plan above the ops that one
//! `doc.edit` plans (D137): a control of its refusal, in no latency.

use super::{
    artifact::{self, Prepared},
    beside::{self, Sample, committed, latencies, send_parts},
    client::{self, Target},
    load::bounded,
};
use crate::{
    args::Args,
    spike2::{production::plan::request_id, store::hex},
};
use anyhow::{Context, Result, bail, ensure};
use deve_model::{
    ActorId, BranchId, DocId, IntentId, NodeId, OpId, RepoId, SignerKey,
    code::Code,
    json::Encode,
    request::{Command, CommandBase, EditInput, RequestV1, Splice},
    wire::*,
};
use deve_protocol::{client::Response, parts::UploadPlan};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// The ops of a request: the most that one `doc.edit` plans (D137).
const OPS: usize = 10_000;
/// What a request encodes to: the limit itself, so that it takes every part.
const BYTES: usize = 16 << 20;
/// How many such requests a run sends, each on a document of its own.
const RUNS: u32 = 3;
/// Milliseconds between two small commands. A command that takes longer leaves
/// a backlog, and a run ends only once it is sent.
const CADENCE: u64 = 50;
const PROBE: Duration = Duration::from_secs(1);
/// The small commands alone before a request begins, and after its answer.
const LEAD: Duration = Duration::from_secs(2);
const TAIL: Duration = Duration::from_secs(1);
/// Indexes of request ids that no client of a load has.
const LARGE: u16 = 200;
const SMALL: u16 = 201;

/// A large request as it is sent.
struct Large {
    plan: UploadPlan,
    bytes: Vec<u8>,
    digest: Digest,
    text_bytes: usize,
}

/// A `doc.edit` of `ops` inserts at the start of `doc`, one op each, that
/// encodes to exactly [`BYTES`]: the inserts share what the other fields leave,
/// the first ones a byte more.
fn large_edit(
    repo: RepoId,
    author: ActorId,
    host_key: SignerKey,
    doc: DocId,
    base: &[OpId],
    id: RequestId,
    ops: usize,
) -> Result<Large> {
    fn request<'a>(
        repo: RepoId,
        author: ActorId,
        doc: DocId,
        base: &[OpId],
        id: RequestId,
        texts: impl Iterator<Item = &'a str>,
    ) -> Result<RequestV1<'a>> {
        let splices = texts.map(|text| Splice {
            pos: 0,
            len: 0,
            text,
        });
        let edit = Command::DocEdit {
            doc,
            base: CommandBase {
                branch: BranchId::MAIN,
                base: base.iter().copied().collect(),
                intent: IntentId(id),
            },
            merge: false,
            input: EditInput::Splices(splices.collect()),
        };
        Ok(RequestV1::command(repo, author, edit)?)
    }
    // Only the text has a width of its own, so one byte each measures the rest.
    let probe = request(repo, author, doc, base, id, std::iter::repeat_n("a", ops))?;
    let text_bytes = BYTES - (probe.encoded_len() as usize - ops);
    let short = "a".repeat(text_bytes / ops);
    let long = "a".repeat(text_bytes / ops + 1);
    let longer = text_bytes % ops;
    let texts = (0..ops).map(|i| if i < longer { &*long } else { &*short });
    let request = request(repo, author, doc, base, id, texts)?;
    ensure!(
        request.encoded_len() == BYTES as u64,
        "the request is {} bytes",
        request.encoded_len()
    );
    let plan = UploadPlan::write(host_key, id, &request);
    Ok(Large {
        plan: plan.context("the request is over the host's limit")?,
        bytes: request.encode(),
        digest: request.digest(),
        text_bytes,
    })
}

/// One large request and what ran beside it.
struct Request {
    bytes: usize,
    text_bytes: usize,
    /// How many heads its base names.
    heads: usize,
    digest: Digest,
    parts: u32,
    begin: Instant,
    /// The host has every part: what follows is the settlement.
    held: Instant,
    answered: Instant,
    refused: Option<String>,
    commands: Vec<Sample>,
    probes: Vec<Sample>,
    /// Why a sender beside it stopped early.
    gave_up: Vec<String>,
}

impl Request {
    /// The commands due or in flight while the host settled the request: one
    /// held back by the one before it waited for that too.
    fn settling(&self, s: &Sample) -> bool {
        s.scheduled < self.answered && s.answered > self.held
    }

    /// Those due or in flight while the parts were sent.
    fn sending(&self, s: &Sample) -> bool {
        !self.settling(s) && s.scheduled < self.held && s.answered > self.begin
    }

    /// Those answered before the request began: the baseline.
    fn before(&self, s: &Sample) -> bool {
        s.answered <= self.begin
    }

    /// Those due once the request was answered. What it had held back goes out
    /// ahead of them, so they are no baseline.
    fn after(&self, s: &Sample) -> bool {
        s.scheduled >= self.answered
    }

    /// Whether the request has what the run is for: both senders to their end,
    /// and a command committed both before it and while it settled.
    fn measured(&self) -> bool {
        let one = |of: fn(&Self, &Sample) -> bool| {
            let mut commands = self.commands.iter();
            commands.any(|s| s.refused.is_none() && of(self, s))
        };
        self.gave_up.is_empty() && one(Self::before) && one(Self::settling)
    }
}

pub(super) fn run(args: &Args, corpus: &Path, work: &Path, out: &Path) -> Result<()> {
    let smoke = args.switch("smoke");
    let runs = args.num("runs", RUNS)?;
    let cadence = args.num("cadence-ms", CADENCE)?;
    ensure!(runs > 0, "a run sends at least one request");
    ensure!(cadence > 0, "a cadence is at least 1 ms");
    let prepared = Prepared::new(args, corpus, work)?;
    let as_planned =
        (runs, cadence) == (RUNS, CADENCE) && artifact::planned_corpus(&prepared.setup);
    let scale = artifact::scale(smoke, as_planned);
    let seed = prepared.seed;
    let docs: Vec<DocId> = prepared.setup.cold.iter().map(|&id| NodeId(id)).collect();
    ensure!(
        (runs as usize) < docs.len() / 2,
        "each request, the control and the commands need a cold document of their own"
    );
    let small = prepared.quiet_doc()?;
    let mut head = prepared.header("writer", scale, corpus)?;
    let (mut host, target) = prepared.spawn()?;
    head["placement"]["host_cpus"] = json!(artifact::allowed_cpus(&host.pid().to_string()));
    let mut requests = Vec::new();
    let mut failed = None;
    for (number, &doc) in (0..runs).zip(&docs) {
        let sent = host
            .running()
            .and_then(|()| request(&target, seed, number, cadence, doc, small));
        match sent {
            Ok(done) => requests.push(done),
            Err(e) => failed = Some(format!("request {number}: {e:#}")),
        }
        if failed.is_some() || requests.last().is_some_and(|r| r.refused.is_some()) {
            break;
        }
    }
    // Alone, after every sender has stopped.
    let mut limit_control = Value::Null;
    if failed.is_none() {
        let seen = host
            .running()
            .and_then(|()| over_limit(&target, seed, runs, docs[runs as usize]));
        match seen {
            Ok(seen) => limit_control = seen,
            Err(e) => failed = Some(format!("over the limit: {e:#}")),
        }
    }
    let stopped = host.stop();

    let all = |of: fn(&Request) -> &Vec<Sample>| requests.iter().flat_map(of).count();
    // One command's samples are pooled over the requests, each sorted by the
    // request it ran beside.
    let pooled = |keep: fn(&Request, &Sample) -> bool| {
        let samples: Vec<Sample> = requests
            .iter()
            .flat_map(|r| r.commands.iter().filter(|s| keep(r, s)))
            .cloned()
            .collect();
        latencies(&samples, |_| true)
    };
    let probes: Vec<Sample> = requests
        .iter()
        .flat_map(|r| r.probes.iter().cloned())
        .collect();
    let ok = stopped.is_ok()
        && failed.is_none()
        && requests.len() == runs as usize
        && requests.iter().all(|r| r.refused.is_none() && r.measured());
    let each: Vec<Value> = requests
        .iter()
        .map(|r| {
            let ns = |from: Instant, to: Instant| to.saturating_duration_since(from).as_nanos();
            json!({
                "ops": OPS,
                "bytes": r.bytes,
                "text_bytes": r.text_bytes,
                "heads": r.heads,
                "digest": hex(&r.digest),
                "parts": r.parts,
                "parts_ns": ns(r.begin, r.held) as u64,
                // The whole of the settlement, as its sender saw it.
                "finish_ns": ns(r.held, r.answered) as u64,
                "refused": r.refused,
                "gave_up": r.gave_up,
            })
        })
        .collect();
    let fields = json!({
        "workload": {
            "requests": runs,
            "ops_each": OPS,
            "request": "doc.edit of inserts at one position, exactly 16 MiB encoded, \
                        in parts, each on a cold document of its own",
            "commands": "one-character doc.edit on another document, one in flight, \
                         each naming the version the one before made",
            "cadence_ms": cadence,
            "probe_ms": PROBE.as_millis() as u64,
            "limit_control": "one insert more at the same size, alone, after the requests",
        },
        "latency": {
            "settling": pooled(|r, s| r.settling(s)),
            "sending": pooled(|r, s| r.sending(s)),
            "before": pooled(Request::before),
            "after": pooled(Request::after),
            "new_connection": latencies(&probes, |_| true),
        },
        "requests": each,
        "limit_control": limit_control,
        "failed": failed,
        "samples": all(|r| &r.commands),
        "exit_code": u8::from(!ok),
    });
    artifact::write(out, head, fields)?;
    ensure!(
        ok,
        "the run did not measure what it is for: see {}",
        out.display()
    );
    Ok(())
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

fn request(
    target: &Target,
    seed: u64,
    number: u32,
    cadence: u64,
    doc: DocId,
    small: DocId,
) -> Result<Request> {
    runtime()?.block_on(async {
        let mut host = client::connect(target).await?;
        let base = bounded(client::heads(&mut host, doc)).await?;
        let id = request_id(seed, LARGE, number);
        let (author, host_key) = (host.author, host.host_key);
        let large = large_edit(target.repo, author, host_key, doc, &base, id, OPS)?;

        // A command's id has the run's number in it, so that no two requests
        // of a run share one.
        let index = SMALL + u16::try_from(number)?;
        let cadence = Duration::from_millis(cadence);
        let commands = beside::commands(target.clone(), small, seed, index, cadence);
        let probes = beside::probes(target.clone(), PROBE);
        tokio::time::sleep(LEAD).await;

        let begin = Instant::now();
        let sent = send_parts(&mut host, id, large.digest, &large.bytes);
        let sent = tokio::time::timeout(beside::HOLD, sent).await;
        // With every part held, what follows is `write.begin`'s count and then
        // `write.finish`.
        let held = Instant::now();
        let parts = match &sent {
            Ok(Ok((_, parts))) => *parts,
            _ => 0,
        };
        let refused = match sent {
            Ok(Ok(_)) => {
                let upload = host.client.upload(&large.plan);
                match tokio::time::timeout(beside::HOLD, upload).await {
                    Ok(Ok(response)) => match committed(response, large.digest) {
                        Ok(Ok(done)) if done.count == OPS as u64 => None,
                        Ok(Ok(done)) => Some(format!("{} of {OPS} ops", done.count)),
                        Ok(Err(why)) => Some(why),
                        Err(e) => Some(format!("{e:#}")),
                    },
                    Ok(Err(e)) => Some(e.to_string()),
                    Err(_) => Some("no answer".into()),
                }
            }
            Ok(Err(e)) => Some(format!("{e:#}")),
            Err(_) => Some("no answer".into()),
        };
        let answered = Instant::now();

        let until = Instant::now() + TAIL;
        let commands = commands.stop(until)?;
        let probes = probes.stop(until)?;
        let gave_up = [commands.gave_up, probes.gave_up]
            .into_iter()
            .flatten()
            .collect();
        Ok(Request {
            bytes: large.bytes.len(),
            text_bytes: large.text_bytes,
            heads: base.len(),
            digest: large.digest,
            parts,
            begin,
            held,
            answered,
            refused,
            commands: commands.samples,
            probes: probes.samples,
            gave_up,
        })
    })
}

/// The first plan above the limit, at the same size: refused whole, with a
/// receipt that `request.status` gives again, and no op.
fn over_limit(target: &Target, seed: u64, number: u32, doc: DocId) -> Result<Value> {
    runtime()?.block_on(async {
        let mut host = client::connect(target).await?;
        let before = bounded(client::heads(&mut host, doc)).await?;
        let id = request_id(seed, LARGE, number);
        let (author, host_key) = (host.author, host.host_key);
        let large = large_edit(target.repo, author, host_key, doc, &before, id, OPS + 1)?;
        let sent = send_parts(&mut host, id, large.digest, &large.bytes);
        let (_, parts) = tokio::time::timeout(beside::HOLD, sent)
            .await
            .context("no answer to the parts")??;
        let upload = host.client.upload(&large.plan);
        let response = tokio::time::timeout(beside::HOLD, upload)
            .await
            .context("no answer to write.finish")??;
        let answer = match response {
            Response::Result(Reply::Command(answer) | Reply::WriteFinish(answer)) => answer,
            other => bail!("write.finish: {other:?}"),
        };
        let WriteOutcome::Receipt(receipt) = answer.outcome else {
            bail!("write.finish gave no receipt");
        };
        let ReceiptState::Rejected(rejection) = &receipt.state else {
            bail!("committed {} ops", receipt.op_count);
        };
        let code = rejection.code;
        ensure!(code == Code::TooManyChanges, "refused with {}", code.name());
        ensure!(
            receipt.digest == large.digest && receipt.op_count == 0 && receipt.ops.is_empty(),
            "the receipt names ops or another request"
        );
        let first = receipt.to_json();
        let status = Call::RequestStatus(RequestStatus {
            request_id: id,
            digest: large.digest,
        });
        let again = tokio::time::timeout(beside::HOLD, host.client.call(&status))
            .await
            .context("no answer to request.status")??;
        let Response::Result(Reply::RequestStatus(RequestStatusResult {
            outcome: StatusOutcome::Receipt(again),
        })) = again
        else {
            bail!("request.status: {again:?}");
        };
        ensure!(
            again.to_json() == first,
            "request.status gave another receipt"
        );
        let after = bounded(client::heads(&mut host, doc)).await?;
        ensure!(after == before, "the document's heads moved");
        Ok(json!({
            "ops": OPS + 1,
            "bytes": large.bytes.len(),
            "parts": parts,
            "code": code.name(),
            "op_count": 0,
            "status": "the same receipt",
            "heads_unchanged": true,
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::request::{RequestForm, request_digest};

    /// The shape's arithmetic on encoded bytes, with six heads as the cold
    /// documents of A's store had.
    #[test]
    fn a_large_edit_is_exactly_the_limit() {
        let heads: Vec<OpId> = (1..=6).map(|i| OpId([i; 32])).collect();
        for (ops, text) in [(OPS, 16_656_869), (OPS + 1, 16_656_857)] {
            let large = large_edit(
                RepoId([2; 32]),
                ActorId([3; 32]),
                SignerKey([4; 32]),
                NodeId([5; 32]),
                &heads,
                [6; 16],
                ops,
            )
            .unwrap();
            assert_eq!(large.text_bytes, text);
            assert_eq!(large.bytes.len(), 347 + 12 * ops + text);
            assert_eq!(large.bytes.len(), 16_777_216);
            assert_eq!(request_digest(&large.bytes), large.digest);
            let decoded = RequestV1::decode_command(&large.bytes).unwrap();
            let RequestForm::Command(command) = decoded.form else {
                panic!("a command");
            };
            let Command::DocEdit {
                input: EditInput::Splices(splices),
                ..
            } = command.command()
            else {
                panic!("a doc.edit of splices");
            };
            assert_eq!(splices.len(), ops);
            assert!(splices.iter().all(|s| s.pos == 0 && s.len == 0));
            assert_eq!(splices.iter().map(|s| s.text.len()).sum::<usize>(), text);
        }
    }
}
