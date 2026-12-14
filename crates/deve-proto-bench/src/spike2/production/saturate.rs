use super::{DB_NAME, calibrate, clock, options, read_setup};
use crate::args::Args;
use crate::spike2::ids::Repo;
use crate::stats::percentiles;
use anyhow::{Context, Result, ensure};
use deve_ledger::store::{ReceiptState, Settlement, Store, codec::RequestKey};
use deve_model::{IntentId, NodeId, Payload, request::RequestV1};
use std::path::Path;
use std::time::{Duration, Instant};

pub(in crate::spike2) fn cmd(args: &Args) -> Result<()> {
    let source = crate::p2d::source_identity()?;
    let input = Path::new(args.get("setup-dir").context("--setup-dir required")?);
    let output = Path::new(
        args.get("work-dir")
            .context("--work-dir required (new directory)")?,
    );
    let seconds: usize = args.num("seconds", 20)?;
    let prepared: u32 = args.num("prepared", 25_000)?;
    ensure!(
        (1..=600).contains(&seconds) && (2..=200_000).contains(&prepared),
        "use 1–600 seconds and 2–200000 pre-signed requests"
    );
    let db = input.join(DB_NAME);
    let setup = read_setup(&db)?;
    super::check_inputs(&db, &setup)?;
    std::fs::create_dir(output)?;
    std::fs::copy(db, output.join(DB_NAME))?;

    let repo = Repo::from_seed(setup.meta.params.seed);
    let writer = calibrate::agent(&setup.meta)?;
    let budget = args.num("replica-budget", crate::spike2::LEDGER_RUN_REPLICA_BUDGET)?;
    let mut store = Store::open(output, repo.id, options(budget), &clock)?;
    let mv = calibrate::new_document(&mut store, &repo, &writer, "m4-saturation.md")?;
    let doc = NodeId(mv.id.0);
    let mut tip = None;
    let requests = (0..prepared)
        .map(|i| {
            let mut id = [0; 16];
            id[12..].copy_from_slice(&i.to_be_bytes());
            let signed = writer.text(
                &repo,
                doc,
                IntentId(id),
                tip.into_iter().collect(),
                Payload::Insert {
                    pos: i,
                    text: "x".into(),
                },
            );
            tip = Some(signed.id);
            let digest = RequestV1::signed_entry(repo.id, &[&signed.frame])?.digest();
            let key = RequestKey {
                creating_key: writer.device.key,
                request_id: id,
            };
            Ok((key, signed, digest))
        })
        .collect::<Result<Vec<_>>>()?;
    let fingerprints: Vec<_> = requests
        .iter()
        .flat_map(|(key, _, digest)| key.request_id.into_iter().chain(*digest))
        .collect();
    let input_digest = crate::b3::sha256::hex(&fingerprints);
    drop(fingerprints);
    let mut txn_rate = vec![0; seconds];
    let mut sync_rate = vec![0; seconds];
    let mut latency = Vec::with_capacity(requests.len());
    let mut syncs = store.storage_io().syncs;
    let sync_before = syncs;
    crate::p2d::note_uptime("M4 single-writer saturation");
    let start = Instant::now();
    let deadline = start + Duration::from_secs(seconds as u64);
    for (key, signed, digest) in &requests {
        let before = Instant::now();
        if before >= deadline {
            break;
        }
        let answer = store.settle_signed_entry(*key, repo.id, *digest, &[&signed.frame], &clock)?;
        let returned = Instant::now();
        let Settlement::Receipt(receipt) = answer else {
            anyhow::bail!("saturating writer did not receive a receipt: {answer:?}");
        };
        ensure!(
            receipt.state == ReceiptState::Committed
                && receipt.inline_ops.len() == 1
                && receipt.inline_ops[0].new
                && receipt.inline_ops[0].id == signed.id,
            "wrong saturation receipt"
        );
        latency.push((returned - before).as_nanos() as u64);
        let next_syncs = store.storage_io().syncs;
        let second = (returned - start).as_secs() as usize;
        if second < seconds {
            txn_rate[second] += 1;
            sync_rate[second] += next_syncs - syncs;
        }
        syncs = next_syncs;
    }
    let elapsed = start.elapsed();
    ensure!(
        latency.len() < requests.len() && Instant::now() >= deadline,
        "pre-signed stream exhausted before establishing saturation; raise --prepared"
    );
    ensure!(syncs > sync_before, "no backend syncs observed");
    let observed = store
        .metrics_reader()
        .text(doc)?
        .context("saturation document")?;
    ensure!(
        observed.len() == latency.len() && observed.bytes().all(|b| b == b'x'),
        "saturation replay mismatch"
    );
    store.close()?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "schema": "deve-proto-bench/spike2-saturation/v1",
            "platform": [std::env::consts::OS, std::env::consts::ARCH],
            "profile":env!("DEVE_P2D_PROFILE"), "toolchain":env!("DEVE_P2D_RUSTC"),
            "source":source,
            "setup_frames_sha256": setup.audit["setup"]["frames_sha256"], "replica_budget_bytes": budget,
        "prepared_request_ids_and_digests_sha256": input_digest,
            "cache": "cold store open; redb and OS page caches left in place",
            "prepared": prepared, "seconds": seconds, "elapsed_ns_including_final_transaction": elapsed.as_nanos() as u64,
            "transactions": latency.len(), "backend_data_sync_calls": syncs - sync_before,
            "transaction_latency": percentiles(&latency),
            "transactions_per_second": super::throughput::distribution(txn_rate),
            "fsyncs_per_second": super::throughput::distribution(sync_rate),
            "rate_buckets": "one-second bins by transaction return, with backend sync calls assigned to the same bin; the transaction crossing the end is in totals only",
            "single_writer": "pre-signed one-scalar insert in each Immediate signed-entry transaction; continuous submissions without other load or viewers",
        }))?
    );
    Ok(())
}
