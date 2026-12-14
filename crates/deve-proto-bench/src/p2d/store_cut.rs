//! Measurements on independent copies of a completed production Spike 2 cut.
use super::{distribution, note_uptime, ns, required};
use crate::alloc_count as heap;
use crate::args::Args;
use crate::spike2::corpus::{SetupMeta, parse_hex32, sha256_file};
use crate::spike2::ids::Repo;
use anyhow::{Context, Result, ensure};
use deve_ledger::store::{AnswerDigest, MembershipSample, OpenProfile, Options, Store};
use deve_model::{BranchId, NodeId, Target};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

pub(super) const DB: &str = "ledger.redb";

pub(super) struct Cut {
    pub directory: PathBuf,
    pub meta: SetupMeta,
    pub repo: Repo,
    pub sha: String,
}

impl Cut {
    pub fn read(args: &Args) -> Result<Self> {
        let directory = required(args, "store-dir")?.to_owned();
        let sha = sha256_file(&directory.join(DB))?;
        let setup: Value =
            serde_json::from_reader(std::fs::File::open(directory.join("ledger-setup.json"))?)?;
        let meta: SetupMeta = serde_json::from_value(setup["meta"].clone())?;
        let repo = Repo::from_seed(meta.params.seed);
        Ok(Self {
            directory,
            meta,
            repo,
            sha,
        })
    }

    pub fn copy(&self, path: &Path) -> Result<()> {
        std::fs::create_dir(path)?;
        std::fs::copy(self.directory.join(DB), path.join(DB))?;
        Ok(())
    }
}

const CACHE: &str = "new redb handle on a disposable copy; OS page cache retained";

pub(super) fn m5(args: &Args) -> Result<Value> {
    let cut = Cut::read(args)?;
    let work = required(args, "work-dir")?;
    cut.copy(work)?;
    let store = Store::open(work, cut.repo.id, Options::default(), &|| None)?;
    let reader = store.metrics_reader();
    let mut results = Vec::new();
    let (mut all_judging, mut all_visible) = (Vec::new(), Vec::new());
    for doc in &cut.meta.hot {
        let id = NodeId(parse_hex32(&doc.doc)?);
        note_uptime(&format!("M5 cold replica, {}", doc.label));
        let (mut judging, mut visible) = (Vec::new(), Vec::new());
        for _ in 0..20 {
            let (replica, loaded, materialized) =
                reader.load_judging(id)?.context("hot document missing")?;
            ensure!(replica.totals()[0] > 0);
            judging.push(ns(loaded));
            visible.push(ns(materialized));
        }
        results.push(json!({"doc":doc.doc, "name":doc.label, "judging_ns":distribution(&judging), "visible_ns":distribution(&visible)}));
        all_judging.extend(judging);
        all_visible.extend(visible);
    }
    store.close()?;
    Ok(
        json!({"label":"verified", "store_sha256":cut.sha, "cache":"cold judging replicas, shared redb cache, OS cache retained",
        "docs":results, "judging_ns":distribution(&all_judging), "visible_ns":distribution(&all_visible),
        "memory":super::resident(), "run_peak_heap_bytes":heap::run_peak_bytes()}),
    )
}

pub(super) fn hold(args: &Args) -> Result<()> {
    let path = required(args, "work-dir")?;
    let seed = args.num("seed", 182)?;
    let quick = args.num("quick", false)?;
    let repo = Repo::from_seed(seed);
    let mut store = Store::open(path, repo.id, Options::default(), &|| None)?;
    store.metrics_checkpoint(quick)?;
    println!("checkpoint");
    std::io::stdout().flush()?;
    // The parent kills this process with the handle and its lock still live.
    std::io::copy(&mut std::io::stdin(), &mut std::io::sink())?;
    store.close()?;
    Ok(())
}

pub(super) fn k6(args: &Args) -> Result<Value> {
    let cut = Cut::read(args)?;
    let work = required(args, "work-dir")?;
    std::fs::create_dir(work)?;
    let mut results = Vec::new();
    for (name, quick) in [("full", false), ("quick", true)] {
        let path = work.join(name);
        cut.copy(&path)?;
        let mut child = Command::new(std::env::current_exe()?)
            .arg("p2d-k6-hold")
            .arg("--work-dir")
            .arg(&path)
            .args([
                "--quick",
                &quick.to_string(),
                "--seed",
                &cut.meta.params.seed.to_string(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut line = String::new();
        let read =
            BufReader::new(child.stdout.take().context("child stdout")?).read_line(&mut line);
        let killed = child.kill();
        let status = child.wait()?;
        ensure!(
            read? > 0 && line.trim() == "checkpoint" && killed.is_ok() && !status.success(),
            "K6 checkpoint/kill failed: {line:?} {status}"
        );
        #[cfg(unix)]
        ensure!(std::os::unix::process::ExitStatusExt::signal(&status) == Some(9));
        for clean in [false, true] {
            let header = super::redb_header::read(&path.join(DB))?;
            ensure!(
                header.recovery_required != clean,
                "unexpected redb recovery flag"
            );
            if !clean {
                ensure!(
                    header.two_phase_commit == quick,
                    "unexpected redb quick-repair flag"
                );
            }
            note_uptime(if clean {
                "K6 clean open"
            } else {
                "K6 killed handle open"
            });
            let (store, p) = Store::metrics_open(&path, cut.repo.id, Options::default(), &|| None)?;
            let check = store.heads(Target::Tree, BranchId::MAIN)?;
            ensure!(!check.is_empty(), "store unusable");
            ensure!(
                (p.repair_callbacks > 0) == (!quick && !clean),
                "unexpected K6 repair mode"
            );
            results.push(json!({
                "repair_mode":name, "clean":clean, "kill_status":status.to_string(),
                "redb_recovery_required":header.recovery_required, "redb_two_phase_commit":header.two_phase_commit,
                "profile":open_profile(&p), "tree_heads":check.len(),
            }));
            store.close()?;
        }
    }
    Ok(
        json!({"label":"verified","store_sha256":cut.sha,"cache":CACHE,"samples":results,
        "quick_repair_source":"K6 enables quick repair through metrics_checkpoint. Production store transactions never call set_quick_repair.",
        "memory":super::resident(), "run_peak_heap_bytes":heap::run_peak_bytes()}),
    )
}

fn open_profile(p: &OpenProfile) -> Value {
    let other = p
        .total
        .saturating_sub(p.lock + p.redb + p.primary + p.tree + p.scans);
    json!({"total_ns":distribution(&[ns(p.total)]), "lock_ns":ns(p.lock), "redb_ns":ns(p.redb),
        "primary_ns":ns(p.primary), "i4_frame_count_ns":ns(p.frame_count),
        "i4_rows":{"ops":p.primary_counts[0],"dag_log":p.primary_counts[1],"pending":p.primary_counts[2]},
        "tree_ns":ns(p.tree),
        "holds_and_delivery_ns":ns(p.scans), "other_ns":ns(other), "full_repair_callbacks":p.repair_callbacks})
}

pub(super) fn m8(args: &Args) -> Result<Value> {
    let cut = Cut::read(args)?;
    let work = required(args, "work-dir")?;
    cut.copy(work)?;
    let mut store = Store::open(work, cut.repo.id, Options::default(), &|| None)?;
    let samples = store.metrics_membership_samples()?;
    let (transitive_l, transitive_r, concurrent_l) =
        samples.iter().fold((0, 0, 0), |(l, r, c), sample| {
            (
                l + sample.transitive_l,
                r + sample.transitive_r,
                c + sample.concurrent_l,
            )
        });
    ensure!(
        transitive_l > 0 && transitive_r > 0 && concurrent_l > 0,
        "M8 missing membership coverage"
    );
    let control = samples
        .iter()
        .find(|sample| sample.transitive_l > 0)
        .unwrap();
    let target = control.candidates[0];
    let before = store.metrics_answer_digest(&samples)?;
    note_uptime("M8 rebuild");
    let start = Instant::now();
    heap::reset_peak();
    let work_counts = store.metrics_rebuild()?;
    let elapsed = ns(start.elapsed());
    let peak = heap::peak_bytes();
    ensure!(
        work_counts[0] > 0 && work_counts[1] > 0 && work_counts[2] > 0 && work_counts[5] > 0,
        "M8 empty rebuild counters"
    );
    let after = store.metrics_answer_digest(&samples)?;
    store.metrics_corrupt_l_chain(target)?;
    let corrupted = store.metrics_answer_digest(&samples)?;
    ensure!(
        after != corrupted
            && after.membership != corrupted.membership
            && after.stable == corrupted.stable
            && after.counters == corrupted.counters,
        "M8 one-row negative control did not change membership alone"
    );
    store.close()?;
    Ok(
        json!({"label":if before == after {"verified"} else {"unverified"},
        "rebuild_execution_label":"verified","store_sha256":cut.sha,"cache":CACHE,
        "wall_ns":distribution(&[elapsed]), "peak_heap_bytes":peak, "run_peak_heap_bytes":heap::run_peak_bytes(),
        "primary_read_calls":{"projection_frames":work_counts[0],"ops":work_counts[1],
            "requests":work_counts[3],"claim_pages":work_counts[4],"tree_log":work_counts[5]},
        "index_put_calls":work_counts[2],
        "answers":{"match":before == after,"before":answer_components(&before),"after":answer_components(&after)},
        "membership_sample":{"stride":MembershipSample::STRIDE,"candidates_per_op_target":MembershipSample::K,
            "ops":samples.len(),"candidate_pairs":samples.iter().map(|s| s.candidates.len()).sum::<usize>(),
            "transitive_l":transitive_l,"transitive_r":transitive_r,"concurrent_l":concurrent_l},
        "negative_control":{"label":"verified","table":"reach_L_op","op":crate::spike2::store::hex(&control.op.0),
            "changed_row":crate::spike2::store::hex(&target.0),"chain_set_to":u64::MAX,
            "digest_after_corruption":answer_components(&corrupted)},
        "memory":super::resident()}),
    )
}

fn answer_components(digest: &AnswerDigest) -> Value {
    use crate::spike2::store::hex;
    let rows: serde_json::Map<_, _> = digest
        .counter_rows
        .iter()
        .map(|(key, value)| (String::from_utf8_lossy(key).into_owned(), json!(hex(value))))
        .collect();
    json!({"combined_sha256":hex(&digest.combined),"stable_sha256":hex(&digest.stable),
        "counters_sha256":hex(&digest.counters),"counter_rows_encoded_hex":rows,
        "membership_sha256":hex(&digest.membership)})
}
