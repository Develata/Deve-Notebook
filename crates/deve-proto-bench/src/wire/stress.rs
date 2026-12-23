//! The step at the end of run A (D103): with the load's caches warm, every
//! connection sends a message of the limit at once, a `doc.edit` inserting
//! about that much into a document of its own, and then each reads the
//! document's snapshot. Recorded apart from the load's peak: how the host
//! interleaves them decides what it holds, so it is one sample.

use super::{
    beside::committed,
    client::{self, Connected, Target},
    load::bounded,
    process::Host,
};
use crate::spike2::production::plan::request_id;
use anyhow::{Context, Result, ensure};
use deve_model::{
    BranchId, DocId, IntentId, OpId,
    request::{Command, CommandBase, EditInput, RequestForm, RequestV1, Splice},
    wire::*,
};
use serde_json::{Value, json};
use std::{sync::Barrier, thread, time::Duration};

/// How often the host's memory is read meanwhile.
const PERIOD: Duration = Duration::from_millis(10);
/// What a message of the limit holds beside its text.
const ENVELOPE: u32 = 4096;
/// Indexes of request ids that no client of a load has.
const STRESS: u16 = 400;

/// What one connection got.
struct Sent {
    text_bytes: usize,
    ops: usize,
    /// Why its edit or its read did not succeed.
    refused: Option<String>,
}

/// Runs the step on `docs`, one a connection, and gives its record and
/// whether every edit committed and was read back.
pub(super) fn run(
    target: &Target,
    host: &mut Host,
    docs: &[DocId],
    seed: u64,
) -> Result<(Value, bool)> {
    let before = host.memory().context("the host's memory is not readable")?;
    let mut peak = before;
    let mut readings = 0u64;
    let barriers = (Barrier::new(docs.len()), Barrier::new(docs.len()));
    // Made before any thread starts: one that failed before a barrier would
    // leave the others at it.
    let runtimes = docs
        .iter()
        .map(|_| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    let sent: Vec<Result<Sent>> = thread::scope(|scope| {
        let threads: Vec<_> = (0..)
            .zip(docs)
            .zip(runtimes)
            .map(|((number, &doc), runtime)| {
                let barriers = &barriers;
                scope.spawn(move || one(&runtime, target, doc, seed, number, barriers))
            })
            .collect();
        while threads.iter().any(|t| !t.is_finished()) {
            if let Some(memory) = host.memory() {
                peak.resident = peak.resident.max(memory.resident);
                peak.high_water = peak.high_water.max(memory.high_water);
                readings += 1;
            }
            thread::sleep(PERIOD);
        }
        threads
            .into_iter()
            .map(|t| t.join().expect("a thread of the step"))
            .collect()
    });
    host.running()?;
    let sent: Vec<Sent> = sent.into_iter().collect::<Result<_>>()?;
    let refused: Vec<&String> = sent.iter().filter_map(|s| s.refused.as_ref()).collect();
    let ok = refused.is_empty();
    let record = json!({
        "connections": docs.len(),
        "text_bytes": sent.iter().map(|s| s.text_bytes).max(),
        // A body holds at most 1 MiB, so a longer insert is a chain (D50).
        "ops_each": sent.iter().map(|s| s.ops).min(),
        "read": sent.iter().filter(|s| s.refused.is_none()).count(),
        "refused": refused,
        "host_resident_before": before.resident,
        "host_resident_peak": peak.resident,
        "host_high_water_before": before.high_water,
        "host_high_water_after": peak.high_water,
        "readings": readings,
        "period_ms": PERIOD.as_millis() as u64,
    });
    Ok((record, ok))
}

/// One connection's part. Every one passes both barriers, whatever happens to
/// it, so that none waits for one that gave up.
fn one(
    runtime: &tokio::runtime::Runtime,
    target: &Target,
    doc: DocId,
    seed: u64,
    number: u16,
    barriers: &(Barrier, Barrier),
) -> Result<Sent> {
    let ready = runtime.block_on(async {
        let mut host = client::connect(target).await?;
        let base = bounded(client::heads(&mut host, doc)).await?;
        anyhow::Ok((host, base))
    });
    // Built before the barrier, so that the messages go at the same instant.
    let text = ready.as_ref().ok().map_or_else(String::new, |(host, _)| {
        "s".repeat(host.limits.message_bytes.saturating_sub(ENVELOPE) as usize)
    });
    let built = ready.and_then(|(host, base)| {
        let id = request_id(seed, STRESS + number, 0);
        let (call, digest) = edit(&host, target, doc, &base, id, &text)?;
        Ok((host, call, digest))
    });
    barriers.0.wait();
    let written = built.and_then(|(mut host, call, digest)| {
        let sent = async { committed(host.client.call(&call).await?, digest) };
        let done = runtime.block_on(bounded(sent))?;
        Ok((host, done))
    });
    barriers.1.wait();
    let (mut host, done) = written?;
    let mut sent = Sent {
        text_bytes: text.len(),
        ops: 0,
        refused: None,
    };
    match done {
        Err(why) => sent.refused = Some(why),
        Ok(done) => {
            sent.ops = done.count as usize;
            let heads = runtime.block_on(bounded(client::heads(&mut host, doc)))?;
            if !done.ops.iter().any(|op| heads.contains(op)) {
                sent.refused = Some("the snapshot is not at the edit".into());
            }
        }
    }
    Ok(sent)
}

/// The edit of the limit, `text` at the start of `doc`, and its digest.
fn edit<'a>(
    host: &Connected,
    target: &Target,
    doc: DocId,
    base: &[OpId],
    id: RequestId,
    text: &'a str,
) -> Result<(Call<'a>, Digest)> {
    ensure!(!text.is_empty(), "no room for a text");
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
            text,
        }]),
    };
    let request = RequestV1::command(target.repo, host.author, edit)?;
    let digest = request.digest();
    let RequestForm::Command(command) = request.form else {
        anyhow::bail!("a command");
    };
    let call = Call::Command(CommandCall {
        creating_key: host.host_key,
        request_id: id,
        digest,
        repo: target.repo,
        method_version: 1,
        command,
    });
    Ok((call, digest))
}
