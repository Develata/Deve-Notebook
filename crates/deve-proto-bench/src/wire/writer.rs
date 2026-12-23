//! Run B (`ipc_writer_latency`, NV2): one request near the limit, settled in
//! one write transaction, with a small command every 50 ms beside it and a new
//! connection every second.

use super::{
    artifact::{self, Prepared},
    beside::{self, Sample, committed, latencies, send_parts},
    client::{self, Target},
    load::bounded,
};
use crate::{args::Args, spike2::production::plan::request_id};
use anyhow::{Context, Result, ensure};
use deve_model::{
    BranchId, DocId, IntentId, NodeId,
    request::{Command, CommandBase, EditInput, RequestV1, Splice},
};
use deve_protocol::parts::UploadPlan;
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// The ops of a request: P5's largest edit that commits, its inserts four
/// characters long so that the request is about 16 MB, just under the limit.
const OPS: u32 = 1_000_000;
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

/// One large request and what ran beside it.
struct Request {
    bytes: usize,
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
    let ops = args.num("ops", OPS)?;
    let runs = args.num("runs", RUNS)?;
    let cadence = args.num("cadence-ms", CADENCE)?;
    ensure!(ops > 0 && runs > 0, "a run sends at least one request");
    ensure!(cadence > 0, "a cadence is at least 1 ms");
    let prepared = Prepared::new(args, corpus, work)?;
    let as_planned =
        (ops, runs, cadence) == (OPS, RUNS, CADENCE) && artifact::planned_corpus(&prepared.setup);
    let scale = artifact::scale(smoke, as_planned);
    let seed = prepared.seed;
    let docs: Vec<DocId> = prepared.setup.cold.iter().map(|&id| NodeId(id)).collect();
    ensure!(
        runs as usize <= docs.len() / 2,
        "each request and the commands need a cold document of their own"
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
            .and_then(|()| request(&target, seed, number, ops, cadence, doc, small));
        match sent {
            Ok(done) => requests.push(done),
            Err(e) => failed = Some(format!("request {number}: {e:#}")),
        }
        if failed.is_some() || requests.last().is_some_and(|r| r.refused.is_some()) {
            break;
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
        && requests.len() == runs as usize
        && requests.iter().all(|r| r.refused.is_none() && r.measured());
    let each: Vec<Value> = requests
        .iter()
        .map(|r| {
            let ns = |from: Instant, to: Instant| to.saturating_duration_since(from).as_nanos();
            json!({
                "ops": ops,
                "bytes": r.bytes,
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
            "ops_each": ops,
            "request": "doc.edit of four-character inserts at one position, in parts, \
                        each on a cold document of its own",
            "commands": "one-character doc.edit on another document, one in flight, \
                         each naming the version the one before made",
            "cadence_ms": cadence,
            "probe_ms": PROBE.as_millis() as u64,
        },
        "latency": {
            "settling": pooled(|r, s| r.settling(s)),
            "sending": pooled(|r, s| r.sending(s)),
            "before": pooled(Request::before),
            "after": pooled(Request::after),
            "new_connection": latencies(&probes, |_| true),
        },
        "requests": each,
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

fn request(
    target: &Target,
    seed: u64,
    number: u32,
    ops: u32,
    cadence: u64,
    doc: DocId,
    small: DocId,
) -> Result<Request> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let mut host = client::connect(target).await?;
        let base = bounded(client::heads(&mut host, doc)).await?;
        let id = request_id(seed, LARGE, number);
        let splices = vec![
            Splice {
                pos: 0,
                len: 0,
                text: "aaaa",
            };
            ops as usize
        ];
        let edit = Command::DocEdit {
            doc,
            base: CommandBase {
                branch: BranchId::MAIN,
                base: base.iter().copied().collect(),
                intent: IntentId(id),
            },
            merge: false,
            input: EditInput::Splices(splices),
        };
        let request = RequestV1::command(target.repo, host.author, edit)?;
        let digest = request.digest();
        let plan = UploadPlan::write(host.host_key, id, &request)
            .context("the request is over the host's limit")?;
        let bytes = request.encode();
        drop(request);

        // A command's id has the run's number in it, so that no two requests
        // of a run share one.
        let index = SMALL + u16::try_from(number)?;
        let cadence = Duration::from_millis(cadence);
        let commands = beside::commands(target.clone(), small, seed, index, cadence);
        let probes = beside::probes(target.clone(), PROBE);
        tokio::time::sleep(LEAD).await;

        let begin = Instant::now();
        let sent = send_parts(&mut host, id, digest, &bytes);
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
                let upload = host.client.upload(&plan);
                match tokio::time::timeout(beside::HOLD, upload).await {
                    Ok(Ok(response)) => match committed(response, digest) {
                        Ok(Ok(done)) if done.count == u64::from(ops) => None,
                        Ok(Ok(done)) => Some(format!("{} of {ops} ops", done.count)),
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
            bytes: bytes.len(),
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
