//! Run D (Q7): resident memory of the host with idle connections
//! (`ipc_buffer_idle_measurement`), and with `--latency-out` the small
//! commands' latency while another connection sends 16 MiB
//! (`ipc_buffer_latency_measurement`). The host has one buffer profile (D102).

use super::{
    artifact::{self, Prepared},
    beside::{self, latencies, send_parts},
    client::{self, Target},
    load::bounded,
    process::Host,
};
use crate::{args::Args, spike2::production::plan::request_id};
use anyhow::{Context, Result, bail, ensure};
use deve_model::wire::*;
use deve_protocol::{client::Response, limits::HostLimits};
use serde_json::{Value, json};
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// How long a connection sits before the host's memory is read.
const SETTLE: Duration = Duration::from_secs(2);
/// How long the transfers go on.
const TRANSFER_SECS: f64 = 60.;
/// No run sends more transfers than this.
const MOST: u32 = 20_000;
const CADENCE: Duration = Duration::from_millis(50);
const LEAD: Duration = Duration::from_secs(2);
const TAIL: Duration = Duration::from_secs(1);
/// Indexes of request ids that no client of a load has.
const BULK: u16 = 300;
const SMALL: u16 = 301;

pub(super) fn run(args: &Args, corpus: &Path, work: &Path, out: &Path) -> Result<()> {
    let smoke = args.switch("smoke");
    // The driver is built from the host's commit, so this is the host's limit.
    let limit = HostLimits::default().connections;
    let connections = args.num("connections", limit)?;
    let settle = Duration::from_millis(args.num("settle-ms", SETTLE.as_millis() as u64)?);
    let secs = args.num("transfer-secs", TRANSFER_SECS)?;
    ensure!(connections > 0, "a run holds at least one connection");
    let latency_out = args.get("latency-out").map(Path::new);
    let as_planned = connections == limit && settle == SETTLE;
    let prepared = Prepared::new(args, corpus, work)?;
    let head = |scenario: &str, as_planned: bool| {
        let as_planned = as_planned && artifact::planned_corpus(&prepared.setup);
        prepared.header(scenario, artifact::scale(smoke, as_planned), corpus)
    };
    let mut idle_head = head("idle", as_planned)?;
    let mut latency_head = latency_out
        .map(|_| head("transfer", as_planned && secs == TRANSFER_SECS))
        .transpose()?;
    let small = prepared.quiet_doc()?;

    let (mut host, target) = prepared.spawn()?;
    let cpus = artifact::allowed_cpus(&host.pid().to_string());
    for head in std::iter::once(&mut idle_head).chain(latency_head.as_mut()) {
        head["placement"]["host_cpus"] = json!(cpus);
    }
    let limits = HostLimits::default();
    let profiles = json!([{
        "name": "shipped",
        "read_buffer_bytes": limits.read_buffer_bytes,
        "write_buffer_bytes": 0,
        "max_write_buffer_bytes": limits.write_buffer_bytes(),
    }]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (readings, one_more) = runtime.block_on(held(&target, &mut host, connections, settle))?;
    let (first, last) = (readings[0], readings[readings.len() - 1]);
    let mut idle = json!({
        "workload": {
            "connections": "each has said hello and then sends nothing",
            "settle_ms": settle.as_millis() as u64,
        },
        "profiles": profiles,
        "connections": connections,
        "idle_memory": {
            "resident_bytes_by_connections": readings,
            "per_connection_bytes":
                (last as i64 - first as i64) / i64::from(connections),
            // What the host does with one more: taken, or why not.
            "one_more": &one_more,
        },
        "samples": readings.len(),
    });

    let measured = latency_out.map(|_| -> Result<(Value, bool)> {
        let commands = beside::commands(target.clone(), small, prepared.seed, SMALL, CADENCE);
        thread::sleep(LEAD);
        let mut windows = Vec::new();
        let sent = runtime.block_on(transfers(&target, prepared.seed, secs, &mut windows));
        let beside::Stopped { samples, gave_up } = commands.stop(Instant::now() + TAIL)?;
        let (size, failed) = match sent {
            Ok(size) => (Some(size), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let during = |s: &beside::Sample| {
            windows
                .iter()
                .any(|&(from, to)| s.scheduled < to && s.answered > from)
        };
        let ok = failed.is_none()
            && gave_up.is_none()
            && samples.iter().any(|s| s.refused.is_none() && during(s));
        let fields = json!({
            "workload": {
                "transfers": "write.begin, every part and write.abort, one after another",
                "for_secs": secs,
                "commands": "one-character doc.edit on a cold document, one in flight, \
                             each naming the version the one before made",
                "cadence_ms": CADENCE.as_millis() as u64,
            },
            "profiles": profiles,
            "transfer_size": size,
            "transfers": windows.len(),
            "small_command_p99": latencies(&samples, during),
            "outside_transfers": latencies(&samples, |s| !during(s)),
            "samples": samples.len(),
            "failed": failed,
            "gave_up": gave_up,
        });
        Ok((fields, ok))
    });
    // Both artifacts say how the host ended.
    let stopped = host.stop();
    // At the host's limit one more is refused, and it is always answered.
    let held_ok = stopped.is_ok()
        && one_more != "no answer"
        && (connections != limit || one_more.starts_with("refused"));
    idle["exit_code"] = json!(u8::from(!held_ok));
    artifact::write(out, idle_head, idle)?;
    let mut latency_ok = true;
    if let Some(((out, head), measured)) = latency_out.zip(latency_head).zip(measured) {
        let (mut fields, ok) = measured?;
        latency_ok = ok && stopped.is_ok();
        fields["exit_code"] = json!(u8::from(!latency_ok));
        artifact::write(out, head, fields)?;
    }
    stopped?;
    ensure!(
        held_ok,
        "one connection more than {connections}: {one_more}"
    );
    ensure!(
        latency_ok,
        "no full measurement beside the transfers: see the artifact"
    );
    Ok(())
}

/// The host's resident memory with no connection, then after each one more,
/// and what it says to one past `connections`.
async fn held(
    target: &Target,
    host: &mut Host,
    connections: u32,
    settle: Duration,
) -> Result<(Vec<u64>, String)> {
    let resident = |host: &Host| {
        host.memory()
            .map(|m| m.resident)
            .context("the host's memory is not readable")
    };
    // The first connection a host ever takes is not the idle cost of one: it
    // is made and closed before the first reading.
    drop(client::connect(target).await?);
    tokio::time::sleep(settle).await;
    let mut readings = vec![resident(host)?];
    let mut open = Vec::new();
    for _ in 0..connections {
        open.push(client::connect(target).await?);
        tokio::time::sleep(settle).await;
        host.running()?;
        readings.push(resident(host)?);
    }
    let one_more = match tokio::time::timeout(beside::HOLD, client::hello(target)).await {
        Ok(Ok(_)) => "taken".into(),
        Ok(Err(e)) => format!("refused: {e:#}"),
        Err(_) => "no answer".into(),
    };
    Ok((readings, one_more))
}

/// Sends the largest request's parts and gives them up, again and again for
/// `secs`. Gives the size of one, and notes when each was in flight.
async fn transfers(
    target: &Target,
    seed: u64,
    secs: f64,
    windows: &mut Vec<(Instant, Instant)>,
) -> Result<u32> {
    let mut host = client::connect(target).await?;
    let size = host.limits.request_bytes;
    let bytes = vec![0; size as usize];
    let digest = [0; 32];
    let end = Instant::now() + Duration::from_secs_f64(secs);
    for number in 0..MOST {
        let id = request_id(seed, BULK, number);
        let begin = Instant::now();
        let (upload_id, _) = bounded(send_parts(&mut host, id, digest, &bytes)).await?;
        windows.push((begin, Instant::now()));
        let abort = Call::WriteAbort(WriteAbort {
            upload_id,
            creating_key: host.host_key,
            request_id: id,
            digest,
        });
        let abort = host.client.call(&abort);
        let aborted = tokio::time::timeout(beside::HOLD, abort).await;
        if let Response::Error(e) = aborted.context("no answer to write.abort")?? {
            bail!("write.abort: {e:?}");
        }
        if Instant::now() >= end {
            break;
        }
    }
    Ok(size)
}
