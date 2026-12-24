use super::{DB_NAME, clock, options, read_setup};
use crate::alloc_count;
use crate::args::Args;
use crate::spike2::corpus::{SetupMeta, client, parse_hex32, sha256_file};
use crate::spike2::frames::{ChunkReader, FrameWriter};
use crate::spike2::ids::{Repo, Writer, intent};
use crate::spike2::rng::Rng;
use crate::stats::{Percentiles, percentiles};
use anyhow::{Context, Result, ensure};
use deve_ledger::store::{JudgingReplica, Store};
use deve_ledger::{Response, State};
use deve_model::{BranchId, IntentKey, NodeId, NodeKind, NodeRef, OpId, Payload, Target, TreeMove};
use serde::Serialize;
use std::path::Path;

const COLD_SAMPLES: usize = 20;
const CONTROL_ROUNDS: u64 = 2048;
const FIT_SHAPE: [u64; 4] = [95, 4, 35, 4096];
const PLACEHOLDER: [u64; 4] = [600, 8, 32, 4096];
/// The store's charge at P2d: bytes for each event, inserted scalar and
/// parent link, and a fixed part. The store charges the heap itself now
/// (D106); this repeats P2d's record.
const P2D: [u64; 4] = [108, 5, 40, 4644];

#[derive(Serialize)]
struct Sample {
    cut: String,
    label: String,
    doc: String,
    source: &'static str,
    events: u64,
    chars: u64,
    parent_links: u64,
    heap_bytes: u64,
    cold_heap_max_bytes: u64,
    resident_heap_bytes: Option<u64>,
    heap_bytes_per_op: f64,
    placeholder_charge: u64,
    /// By [`P2D`], as the store charged then.
    store_charge: u64,
    store_charge_over_heap: f64,
    cold_to_judging: Percentiles,
    cold_to_visible: Percentiles,
}

fn estimate([a, b, c, d]: [u64; 4], [events, chars, links]: [u64; 3]) -> u64 {
    a * events + b * chars + c * links + d
}

pub(in crate::spike2) fn cmd(args: &Args) -> Result<()> {
    let source = crate::p2d::source_identity()?;
    let input = Path::new(args.get("setup-dir").context("--setup-dir required")?);
    let output = Path::new(
        args.get("work-dir")
            .context("--work-dir required (new directory)")?,
    );
    let db = input.join(DB_NAME);
    let frames = input.join("imports.frames");
    let setup = read_setup(&db)?;
    super::check_inputs(&db, &setup)?;
    ensure!(
        setup.meta.hot.len() == 8 && setup.meta.imports.len() == 5,
        "calibration requires the full spike 2 corpus"
    );
    let imports_sha = sha256_file(&frames)?;
    ensure!(
        imports_sha == setup.meta.frames_sha256,
        "import digest differs"
    );
    std::fs::create_dir(output)?;
    std::fs::copy(&db, output.join(DB_NAME))?;
    let repo = Repo::from_seed(setup.meta.params.seed);
    let mut store = Store::open(output, repo.id, options(u64::MAX), &clock)?;
    let mut samples = Vec::new();
    let mut to_judging = Vec::new();
    let mut to_visible = Vec::new();
    for cut in ["after_setup", "after_imports"] {
        if cut == "after_imports" {
            for sec in &setup.meta.imports {
                let mut reader = ChunkReader::open(&frames, sec.offset, sec.len, 256)?;
                let mut count = 0;
                while let Some(batch) = reader.next_chunk()? {
                    for batch in super::setup::batches(&batch, Vec::len) {
                        let refs: Vec<_> = batch.iter().map(Vec::as_slice).collect();
                        deliver(&mut store, &refs)?;
                        count += refs.len() as u64;
                    }
                }
                ensure!(
                    count == sec.frames,
                    "incomplete calibration import {}",
                    sec.name
                );
            }
        }
        for (label, doc) in setup.meta.hot.iter().map(|d| (&d.label, &d.doc)).chain(
            setup
                .meta
                .imports
                .iter()
                .filter(|_| cut == "after_imports")
                .map(|d| (&d.name, &d.doc)),
        ) {
            eprintln!("[calibrate] {cut} {label}");
            samples.push(sample(
                &mut store,
                cut,
                label,
                doc,
                &mut to_judging,
                &mut to_visible,
            )?);
        }
    }
    let (control_doc, control_sha) = control(&mut store, &repo, &setup.meta, output)?;
    eprintln!("[calibrate] control-heavy");
    samples.push(sample(
        &mut store,
        "control",
        "insert/undo/redo/revert/redo",
        &control_doc,
        &mut to_judging,
        &mut to_visible,
    )?);
    store.close()?;
    let (heap, base) = samples
        .iter()
        .map(|s| {
            (
                u128::from(s.heap_bytes),
                u128::from(estimate(FIT_SHAPE, [s.events, s.chars, s.parent_links])),
            )
        })
        .reduce(|(h, b), (g, c)| if g * b > h * c { (g, c) } else { (h, b) })
        .context("calibration inputs")?;
    let fitted = FIT_SHAPE.map(|x| (u128::from(x) * heap).div_ceil(base) as u64);
    let ratios: Vec<_> = samples
        .iter()
        .map(|s| estimate(fitted, [s.events, s.chars, s.parent_links]) as f64 / s.heap_bytes as f64)
        .collect();
    let largest = ratios.iter().copied().fold(0.0, f64::max);
    let report = serde_json::json!({
        "schema": "deve-proto-bench/spike2-calibration/v1",
        "platform": [std::env::consts::OS, std::env::consts::ARCH],
        "profile":env!("DEVE_P2D_PROFILE"), "toolchain":env!("DEVE_P2D_RUSTC"),
        "source":source,
        "seed": setup.meta.params.seed,
        "setup": setup.audit["setup"],
        "import_frames_sha256": imports_sha,
        "control_frames_sha256": control_sha,
        "control_rounds": CONTROL_ROUNDS,
        "cache": "cold judging replica, shared redb cache, OS page cache left in place",
        "cold_to_judging": percentiles(&to_judging),
        "cold_to_visible": percentiles(&to_visible),
        "placeholder_coefficients": PLACEHOLDER,
        "store_coefficients": P2D,
        "fit": {
            "shape": FIT_SHAPE, "largest_heap_over_shape_charge": heap as f64 / base as f64,
            "coefficients_rounded_up": fitted, "charge_over_heap_by_input": ratios,
            "largest_charge_over_heap": largest,
        },
        "inputs": samples,
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    ensure!(
        largest <= 2.0,
        "largest fitted charge/heap is {largest:.3}, above the 2x calibration limit"
    );
    ensure!(
        samples
            .iter()
            .all(|s| s.store_charge >= s.heap_bytes && s.store_charge <= 2 * s.heap_bytes),
        "store coefficients do not bound each calibration replica within 2x"
    );
    Ok(())
}

fn sample(
    store: &mut Store,
    cut: &str,
    label: &str,
    doc: &str,
    all_judging: &mut Vec<u64>,
    all_visible: &mut Vec<u64>,
) -> Result<Sample> {
    let id = NodeId(parse_hex32(doc)?);
    let reader = store.metrics_reader();
    let mut judging = Vec::with_capacity(COLD_SAMPLES);
    let mut visible = Vec::with_capacity(COLD_SAMPLES);
    let mut heap = None;
    for _ in 0..COLD_SAMPLES {
        let (replica, loaded, materialized) = reader
            .load_judging(id)?
            .context("nonempty calibration document")?;
        let reading = measure_drop(replica)?;
        if let Some((totals, _)) = heap {
            ensure!(totals == reading.0, "cold load changed history");
        }
        // A map's internal placement may vary between replays. Keep the largest
        // released heap seen on this input.
        if heap.is_none_or(|(_, bytes)| bytes < reading.1) {
            heap = Some(reading);
        }
        judging.push(loaded.as_nanos().try_into()?);
        visible.push(materialized.as_nanos().try_into()?);
    }
    let (totals, cold_heap_max_bytes) = heap.context("cold samples")?;
    let resident_heap_bytes = if let Some(warm) = store.metrics_take_replica(id)? {
        let reading = measure_drop(warm)?;
        ensure!(reading.0 == totals, "warm and cold totals disagree");
        Some(reading.1)
    } else {
        None
    };
    let bytes = cold_heap_max_bytes.max(resident_heap_bytes.unwrap_or(0));
    let source = if resident_heap_bytes.is_some() {
        "max(cold replay, incrementally built resident)"
    } else {
        "cold replay"
    };
    all_judging.extend(&judging);
    all_visible.extend(&visible);
    let [events, chars, parent_links] = totals;
    let charge = estimate(P2D, totals);
    Ok(Sample {
        cut: cut.into(),
        label: label.into(),
        doc: doc.into(),
        source,
        events,
        chars,
        parent_links,
        heap_bytes: bytes,
        cold_heap_max_bytes,
        resident_heap_bytes,
        heap_bytes_per_op: bytes as f64 / events as f64,
        placeholder_charge: estimate(PLACEHOLDER, totals),
        store_charge: charge,
        store_charge_over_heap: charge as f64 / bytes as f64,
        cold_to_judging: percentiles(&judging).expect("nonempty"),
        cold_to_visible: percentiles(&visible).expect("nonempty"),
    })
}

fn measure_drop(replica: JudgingReplica) -> Result<([u64; 3], u64)> {
    let totals = replica.totals();
    // No transaction, iterator, output or cache operation shares this window.
    let before = alloc_count::live_bytes();
    drop(replica);
    let freed = before
        .checked_sub(alloc_count::live_bytes())
        .context("heap grew during drop")?;
    ensure!(freed > 0, "replica freed no heap");
    Ok((totals, freed as u64))
}

pub(super) fn agent(meta: &SetupMeta) -> Result<Writer> {
    let who = meta.agents.first().context("setup has no agent")?;
    Ok(client(
        meta.params.seed,
        &who.label,
        OpId(parse_hex32(&who.grant)?),
    ))
}

pub(super) fn new_document(
    store: &mut Store,
    repo: &Repo,
    writer: &Writer,
    name: &str,
) -> Result<crate::spike2::ids::Signed> {
    let mv = writer.op(
        repo,
        Target::Tree,
        deve_model::IntentId([0; 16]),
        store
            .heads(Target::Tree, BranchId::MAIN)?
            .into_iter()
            .collect(),
        [writer.grant].into_iter().collect(),
        Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: NodeId::ROOT,
            name: name.into(),
        }),
    );
    deliver(store, &[&mv.frame])?;
    Ok(mv)
}

fn deliver(store: &mut Store, frames: &[&[u8]]) -> Result<()> {
    let answers = store.deliver_batch(frames, &clock)?;
    ensure!(
        answers.len() == frames.len(),
        "incomplete measurement batch"
    );
    for (i, answer) in answers.into_iter().enumerate() {
        ensure!(
            answer == Response::New(State::Admitted),
            "measurement frame {i}: {answer}"
        );
    }
    Ok(())
}

fn control(
    store: &mut Store,
    repo: &Repo,
    meta: &SetupMeta,
    dir: &Path,
) -> Result<(String, String)> {
    let writer = agent(meta)?;
    let mv = new_document(store, repo, &writer, "m5-control-heavy.md")?;
    let doc = NodeId(mv.id.0);
    let path = dir.join("control.frames");
    let mut journal = FrameWriter::create(&path)?;
    journal.push(&mv.frame)?;
    let mut rng = Rng::derive(meta.params.seed, "M5-control");
    let mut tip = None;
    for _ in 0..CONTROL_ROUNDS {
        let edit = intent(&mut rng);
        let mut batch = Vec::with_capacity(5);
        for i in 0..5 {
            let payload = match i {
                0 => Payload::Insert {
                    pos: 0,
                    text: "x".into(),
                },
                1 => Payload::Undo {
                    target: IntentKey {
                        author: writer.author,
                        intent: edit,
                    },
                },
                _ => Payload::Revert {
                    targets: vec![tip.context("control parent")?],
                },
            };
            let signed = writer.text(
                repo,
                doc,
                if i == 0 { edit } else { intent(&mut rng) },
                tip.into_iter().collect(),
                payload,
            );
            tip = Some(signed.id);
            journal.push(&signed.frame)?;
            batch.push(signed.frame);
        }
        deliver(store, &batch.iter().map(Vec::as_slice).collect::<Vec<_>>())?;
    }
    journal.finish()?;
    Ok((crate::spike2::store::hex(&doc.0), sha256_file(&path)?))
}
