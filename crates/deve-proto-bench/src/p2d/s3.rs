//! D44 over P1's exact adversarial graph inputs, in their original order.

use super::{distribution, ns, required};
use crate::args::Args;
use crate::p1::{
    index::{Choice, Index, Policy},
    input::{self, Input, Spike2},
};
use crate::spike2::corpus::{sha256_bytes, sha256_file};
use anyhow::{Context, Result, ensure};
use deve_ledger::store::MemoryIndex;
use serde_json::{Value, json};
use std::time::Instant;

fn measure(input: Input, recorded: &Value) -> Result<Value> {
    let mut bytes = Vec::with_capacity(input.nodes.len() * 24);
    for node in &input.nodes {
        for deps in [&node.parents, &node.auth] {
            bytes.extend_from_slice(&(deps.len() as u32).to_le_bytes());
            for dep in deps {
                bytes.extend_from_slice(&dep.to_le_bytes());
            }
        }
    }
    let digest = sha256_bytes(&bytes)?;
    drop(bytes);
    let mut product = [MemoryIndex::default(), MemoryIndex::default()];
    let mut p1 = std::array::from_fn::<_, 2, _>(|_| Index::with_policy(Policy::OwnDagOnly));
    let [mut leaves, mut size, mut old_size] =
        std::array::from_fn(|_| Vec::with_capacity(input.nodes.len()));
    let mut nodes = [0; 2];
    let mut p1_allocated = [0; 2];
    super::note_uptime(&input.name);
    let start = Instant::now();
    for (i, node) in input.nodes.iter().enumerate() {
        let deps = node.deps();
        let mut totals = [0; 3];
        for (j, auth) in [node.auth.as_slice(), &[]].into_iter().enumerate() {
            let [chain, pos, leaf, branch] = product[j].append(&node.parents, auth)?;
            let cost = p1[j].push(
                if j == 0 { &deps } else { &node.parents },
                node.parents.len(),
                Choice::Policy,
            );
            ensure!(
                [chain, pos, leaf, branch]
                    == [p1[j].chain[i], p1[j].pos[i], cost.leaves, cost.branches].map(u64::from),
                "{} op {i} index {j}: port differs from P1",
                input.name
            );
            totals[0] += leaf;
            totals[1] += 32 + 24 * leaf + 36 * branch;
            totals[2] += cost.s_bytes();
            nodes[j] += leaf + branch;
            p1_allocated[j] += u64::from(cost.allocated);
        }
        leaves.push(totals[0]);
        size.push(totals[1]);
        old_size.push(totals[2]);
    }
    let elapsed = ns(start.elapsed());
    eprintln!("[S3] {}", input.name);
    let count = input.nodes.len() as u64;
    let chain_counts = product.each_ref().map(MemoryIndex::chains);
    let leaves = distribution(&leaves);
    let size = distribution(&size);
    let old_size = distribution(&old_size);
    let expected = recorded
        .as_array()
        .context("P1 recorded inputs")?
        .iter()
        .find(|v| v["input"] == input.name && v["policy"] == "OwnDagOnly")
        .context("P1 own-DAG result")?;
    let close = |got: &Value, old: &Value| -> bool {
        got.as_f64()
            .zip(old.as_f64())
            .is_some_and(|(a, b)| (a - b).abs() <= 0.000501)
    };
    ensure!(
        expected["ops"] == count
            && [json!(chain_counts[0]), json!(chain_counts[1])]
                == [
                    expected["ledger"]["chains"].clone(),
                    expected["replay"]["chains"].clone()
                ]
            && [json!(p1_allocated[0]), json!(p1_allocated[1])]
                == [
                    expected["ledger"]["series"]["nodes_allocated"].clone(),
                    expected["replay"]["series"]["nodes_allocated"].clone()
                ]
            && expected["sum"]["s_rows"]["max"] == leaves["max"]
            && expected["sum"]["s_bytes"]["max"] == old_size["max"]
            && close(&leaves["mean"], &expected["sum"]["s_rows"]["mean"])
            && close(&old_size["mean"], &expected["sum"]["s_bytes"]["mean"]),
        "{} differs from recorded P1 counts",
        input.name
    );
    let within = leaves["sum"].as_u64().unwrap() <= 4 * count
        && size["sum"].as_u64().unwrap() <= 256 * count;
    Ok(json!({
        "input":input.name, "graph_sha256":digest, "ops":count, "d44_leaves":leaves, "d44_bytes":size,
        "chains_l_r":chain_counts, "new_nodes_l_r":nodes, "p1_allocator_nodes_l_r":p1_allocated, "p1_bytes":old_size, "d44_pass":within,
        "per_op_match_reexecuted_p1_in_this_binary":true,
        "aggregate_match_recorded_p1_json":true, "elapsed_ns":elapsed
    }))
}

pub(super) fn run(args: &Args) -> Result<Value> {
    let db = required(args, "db")?;
    let setup = required(args, "setup")?;
    let p1 = required(args, "p1-record")?;
    let recorded: Value = serde_json::from_reader(std::fs::File::open(p1)?)?;
    let spike = Spike2::read(db, setup)?;
    let interleaved = spike.interleaved(0x5eed_0001)?;
    drop(spike);
    let mut measurements = Vec::new();
    for input in [
        input::i1_anchors as fn(&Input) -> Result<Input>,
        |i| input::i2_periodic(i, 10_000),
        input::i3_concurrent,
        |i| input::i4_cross_doc(i, 10, 0x5eed_0004),
    ] {
        measurements.push(measure(input(&interleaved)?, &recorded["inputs"])?);
    }
    drop(interleaved);
    measurements.push(measure(
        input::i5_governance_chain(100_000)?,
        &recorded["inputs"],
    )?);
    for size in [8, 64, 512, 4096, 10_000] {
        measurements.push(measure(input::i6_anchor(size, 3)?, &recorded["inputs"])?);
    }
    Ok(json!({
        "label":"verified", "cache":"in-memory indexes, source reads retain OS cache",
        "sources":{"spike2_sha256":sha256_file(db)?, "setup_sha256":sha256_file(setup)?, "p1_record_sha256":sha256_file(p1)?},
        "graph_encoding":"for each op in order: parents count then IDs, auth count then IDs, all u32 LE",
        "samples":measurements
    }))
}
