use super::{distribution, ns, required};
use crate::alloc_count as heap;
use crate::args::Args;
use crate::spike2::corpus::{parse_hex32, sha256_bytes};
use crate::spike2::ids::Repo;
use crate::spike2::store::hex;
use anyhow::{Context, Result, ensure};
use deve_ledger::store::codec::{
    Anchor, BaseConflict, Conflict, Detail, Form, Hunk, Missing, Outcome, Overlap, Position,
    RangeReason, RequestKey, RequestRecord, Run, Section, Splice, TreePositions,
};
use deve_ledger::store::{Options, PageAnswer, RequestStatus, Settlement, Store};
use deve_model::{NodeId, OpId, request::RequestV1};
use serde_json::{Value, json};
use std::time::Instant;

fn numbered(n: usize) -> [u8; 32] {
    let mut id = [0; 32];
    id[..8].copy_from_slice(&(n as u64).to_be_bytes());
    id
}

fn detail(kind: &str, n: usize) -> Detail {
    if kind == "TreePositions" {
        return Detail::TreePositions(
            (0..n)
                .map(|i| TreePositions {
                    node: NodeId(numbered(i)),
                    base: Some(Position {
                        parent: NodeId::ROOT,
                        name: "a".repeat(250),
                    }),
                    current: Some(Position {
                        parent: NodeId::ROOT,
                        name: "b".repeat(250),
                    }),
                })
                .collect(),
        );
    }
    let hunks = (0..n as u32)
        .map(|i| Hunk {
            range: Overlap {
                splice_index: i,
                lo: i,
                hi: i + 1,
                reason: RangeReason::RunBroken,
            },
            splice_lo: i,
            splice_hi: i + 1,
            left: Anchor::Start,
            right: Anchor::End,
            intruding: Vec::new(),
            missing: vec![Missing {
                run: Run {
                    op: OpId(numbered(i as usize)),
                    offset: 0,
                    len: 1,
                },
                left: Anchor::Start,
                right: Anchor::End,
            }],
            candidate_starts: Vec::new(),
        })
        .collect();
    Detail::BaseConflict(BaseConflict {
        doc: NodeId(numbered(1)),
        base: vec![OpId(numbered(2))],
        current: vec![OpId(numbered(3))],
        text_heads: vec![OpId(numbered(3))],
        tree_heads: vec![OpId(numbered(4))],
        conflict: Conflict::Ranges {
            splices: (0..n as u32)
                .map(|index| Splice {
                    index,
                    surviving: Vec::new(),
                })
                .collect(),
            hunks,
        },
    })
}

pub(super) fn m1(args: &Args) -> Result<Value> {
    let work = required(args, "work-dir")?;
    std::fs::create_dir(work)?;
    let mut shapes = Vec::new();
    for shape in ["TreePositions", "BaseConflict"] {
        let mut child = std::process::Command::new(std::env::current_exe()?);
        child
            .args(["p2d-m1-shape", "--shape", shape, "--work-dir"])
            .arg(work.join(shape));
        if let Some(store) = args.get("store-dir") {
            child.args(["--store-dir", store]);
        }
        if let Some(validity) = args.get("run-validity") {
            child.args(["--run-validity", validity]);
        }
        let output = child.stderr(std::process::Stdio::inherit()).output()?;
        ensure!(
            output.status.success(),
            "M1 shape {shape} exited {}",
            output.status
        );
        shapes.push(serde_json::from_slice::<Value>(&output.stdout)?);
    }
    Ok(json!({"label":"verified","shapes":shapes,"cgroup_end":super::resident()}))
}

fn non_file_cgroup() -> u64 {
    super::cgroup_file("memory.stat").map_or(0, |stat| {
        stat.lines()
            .filter_map(|line| {
                let (key, value) = line.split_once(' ')?;
                if matches!(key, "anon" | "kernel" | "shmem") {
                    value.parse::<u64>().ok()
                } else {
                    None
                }
            })
            .sum()
    })
}

pub(super) fn m1_shape(args: &Args) -> Result<Value> {
    let work = required(args, "work-dir")?;
    let (mut store, repo, store_sha) = if args.get("store-dir").is_some() {
        let cut = super::store_cut::Cut::read(args)?;
        cut.copy(work)?;
        let store = Store::open(work, cut.repo.id, Options::default(), &|| None)?;
        (store, cut.repo, Some(cut.sha))
    } else {
        std::fs::create_dir(work)?;
        let repo = Repo::from_seed(182);
        let store = Store::create(work, &repo.descriptor, repo.id, Options::default(), &|| {
            None
        })?;
        (store, repo, None)
    };
    let cap = super::cgroup_value("memory.max")
        .unwrap_or(768_000_000)
        .min(768_000_000);
    let mut samples = Vec::new();
    let shape = args.get("shape").context("--shape required")?;
    let start = match shape {
        "TreePositions" => 256,
        "BaseConflict" => 1024,
        _ => anyhow::bail!("unknown M1 shape {shape}"),
    };
    let mut n = start;
    loop {
        super::note_uptime(shape);
        let start = Instant::now();
        let mut phases = Vec::with_capacity(6);
        let mut stage = |name| {
            phases.push((
                name,
                ns(start.elapsed()),
                heap::live_bytes(),
                heap::peak_bytes(),
            ));
            heap::reset_peak();
        };
        heap::reset_peak();
        stage("before_build");
        let record = RequestRecord {
            digest: numbered(n),
            form: Form::Command,
            received: None,
            outcome: Outcome::Rejected {
                code: if shape == "TreePositions" {
                    "NameExists"
                } else {
                    "BaseConflict"
                }
                .into(),
                failing: None,
                detail: detail(shape, n),
            },
        };
        stage("built");
        let key = RequestKey {
            creating_key: repo.root_key(),
            request_id: [0; 16],
        };
        let [header, paged, pages] = store.metrics_write_record(key, &record, stage)?;
        let peak = phases.iter().map(|phase| phase.3).max().unwrap();
        drop(record);
        let RequestStatus::Receipt(receipt) = store.request_status(key, numbered(n))? else {
            anyhow::bail!("missing M1 receipt");
        };
        ensure!(receipt.detail_bytes > 65_536 && receipt.detail_bytes as usize + pages == paged);
        for page in [0, pages - 1] {
            ensure!(matches!(
                store.request_page(
                    key,
                    numbered(n),
                    receipt.fingerprint,
                    Section::Detail,
                    page as u64
                )?,
                PageAnswer::Page(_)
            ));
        }
        let rss = super::resident();
        samples.push(json!({
            "shape":shape, "items":n, "receipt_content_digest":hex(&receipt.fingerprint),
            "header_bytes":header, "detail_bytes":receipt.detail_bytes,
            "paged_bytes_including_versions":paged, "pages":pages,
            "phases":phases, "memory":rss
        }));
        eprintln!(
            "[M1] {shape} items={n} detail={} peak={peak} pages={pages}",
            receipt.detail_bytes
        );
        // Approach the line with 10% growth, and reserve headroom for
        // allocator slack, the backend cache and cgroup-accounted memory.
        let resident = rss["resident_bytes"].as_u64().unwrap_or(0) as usize;
        let estimate = peak.max(resident).max(non_file_cgroup() as usize);
        if estimate as u64 >= cap * 85 / 100 {
            break;
        }
        n += if (estimate as u64) < cap / 3 {
            n / 2
        } else {
            n / 10
        };
        if n == 0 || n > 16_000_000 {
            anyhow::bail!("M1 growth escaped its safety estimate");
        }
    }
    store.close()?;
    let elapsed: Vec<_> = samples
        .iter()
        .map(|v| v["phases"][5][1].as_u64().unwrap())
        .collect();
    let summary = json!({"shape":shape, "elapsed_ns":distribution(&elapsed)});
    Ok(json!({
        "label":"verified", "store_sha256":store_sha,
        "cache":if store_sha.is_some() {"fresh open on Spike 2 copy per shape, same handle for growth, OS page cache retained"} else {"new store per shape, same handle for growth, OS page cache retained"},
        "memory_limit_bytes":cap, "phase_fields":["name","elapsed_ns","heap_live_bytes","previous_stage_heap_peak_bytes"],
        "samples":samples, "summary":summary, "run_peak_heap_bytes":heap::run_peak_bytes(), "memory_end":super::resident()
    }))
}

pub(super) fn m3(args: &Args) -> Result<Value> {
    let path = required(args, "work-dir")?;
    let vectors = required(args, "vectors")?;
    super::note_uptime("M3 case");
    heap::reset_peak();
    let whole = Instant::now();
    let v: Value = serde_json::from_reader(std::fs::File::open(vectors)?)?;
    let g = &v["ops"]["g1"];
    let body = unhex(g["body"].as_str().context("g1 body")?)?;
    let sig = unhex(g["signature"].as_str().context("g1 signature")?)?
        .try_into()
        .ok()
        .context("g1 signature length")?;
    let frame = deve_ledger::encode_frame(&body, &sig);
    let id = deve_ledger::op_id(&body);
    let descriptor = deve_ledger::Descriptor {
        root_key: deve_ledger::public_key(&[1; 32]),
        nonce: [0; 16],
    };
    let pin = deve_ledger::repo_id(&descriptor.root_key, &descriptor.nonce);
    ensure!(id.0 == parse_hex32(g["op_id"].as_str().context("g1 op_id")?)?);
    std::fs::create_dir(path)?;
    let mut store = Store::create(path, &descriptor, pin, Options::default(), &|| None)?;
    let copies = vec![frame.as_slice(); 45_000];
    let digest = RequestV1::signed_entry(pin, &copies)
        .context("request")?
        .digest();
    let key = RequestKey {
        creating_key: descriptor.root_key,
        request_id: [1; 16],
    };
    let start = Instant::now();
    let output = store.settle_signed_entry(key, pin, digest, &copies, &|| None)?;
    let settlement_ns = ns(start.elapsed());
    let Settlement::Receipt(receipt) = output else {
        anyhow::bail!("M3 receipt")
    };
    ensure!(
        receipt.state == deve_ledger::store::ReceiptState::Committed
            && receipt.op_count == 45_000
            && receipt.inline_ops.len() == 1024
    );
    let mut new = 0;
    let mut total = 0;
    let pages = (receipt.op_count as usize).div_ceil(1024);
    for i in 0..pages {
        let PageAnswer::Page(bytes) =
            store.request_page(key, digest, receipt.fingerprint, Section::Ops, i as u64)?
        else {
            anyhow::bail!("missing page {i}");
        };
        if i == 0 {
            ensure!(
                receipt
                    .inline_ops
                    .iter()
                    .zip(bytes.chunks_exact(33))
                    .all(|(op, b)| op.id.0 == b[..32] && u8::from(op.new) == b[32])
            );
        }
        for b in bytes.chunks_exact(33) {
            ensure!(b[..32] == id.0 && b[32] == u8::from(total == 0));
            new += u64::from(b[32]);
            total += 33;
        }
    }
    ensure!((new, total, pages) == (1, 1_485_000, 44));
    ensure!(
        store.request_page(key, digest, receipt.fingerprint, Section::Ops, 44)?
            == PageAnswer::NoSuchPage
    );
    store.close()?;
    let mut store = Store::open(path, pin, Options::default(), &|| None)?;
    ensure!(store.request_status(key, digest)? == RequestStatus::Receipt(receipt.clone()));
    ensure!(
        store.settle_signed_entry(key, pin, digest, &copies, &|| Some(20))?
            == Settlement::Receipt(receipt)
    );
    store.close()?;
    Ok(json!({
        "label":"verified", "cache":"fresh store, followed by a reopen, OS cache retained",
        "input":"P2e g1, 45,000 identical signed frames", "g1_frame_sha256":sha256_bytes(&frame)?,
        "request_digest":hex(&digest), "settlement_ns":distribution(&[settlement_ns]), "whole_ns":distribution(&[ns(whole.elapsed())]),
        "new":new, "duplicates":44_999, "ops_bytes":total, "ops_pages":pages,
        "peak_heap_bytes":heap::peak_bytes(), "run_peak_heap_bytes":heap::run_peak_bytes(), "memory":super::resident()
    }))
}

fn unhex(value: &str) -> Result<Vec<u8>> {
    ensure!(value.len().is_multiple_of(2), "hex length");
    (0..value.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&value[i..i + 2], 16)?))
        .collect()
}
