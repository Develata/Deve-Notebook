use crate::spike2::store::hex;
use anyhow::{Result, ensure};
use deve_ledger::store::Counters;
use serde_json::{Value, json};

pub(crate) fn violations(c: &Counters) -> [u64; 8] {
    [
        c.stage_reruns,
        c.walk_visits,
        c.stored_row_predicates,
        c.kernel_replay,
        c.kernel_past_walk_steps,
        c.kernel_judgments,
        c.judgment_kernel_walk_steps,
        c.judgment_kernel_oracle_steps,
    ]
}

pub(crate) fn a3(c: &Counters, rows: u64, hits: u64) -> Result<()> {
    ensure!(violations(c) == [0; 8], "A3 violation: {:?}", violations(c));
    ensure!(
        (c.replica_load_frames, c.trusted_replay, c.hot_hits) == (rows, rows, hits),
        "replica counts {:?}, expected rows {rows} hits {hits}",
        counters(c)
    );
    ensure!(c.judgments.iter().all(|j| j.dependency_frames.len() <= 1
        && j.dependency_frames.iter().all(|id| j.grant == Some(*id))));
    Ok(())
}

pub(crate) fn counters(c: &Counters) -> Value {
    json!({
        "stage_reruns":c.stage_reruns,"walk_visits":c.walk_visits,
        "stored_row_predicates":c.stored_row_predicates,"kernel_replay":c.kernel_replay,
        "kernel_judgments_in_load":c.kernel_judgments,"kernel_past_walk_steps_in_load":c.kernel_past_walk_steps,
        "judgment_kernel_walk_steps":c.judgment_kernel_walk_steps,"judgment_kernel_oracle_steps":c.judgment_kernel_oracle_steps,
        "judgment_kernel_questions":c.judgment_kernel_questions,"judgment_kernel_index_reads":c.judgment_kernel_index_reads,
        "question_work":c.kernel_questions.iter().map(|q| json!({
            "event":hex(&q.event.0),"candidate":hex(&q.candidate.0),"index_op_rows":q.work.op_rows,"index_node_rows":q.work.node_rows,
        })).collect::<Vec<_>>(),
        "rows_scanned":c.replica_load_frames,"trusted_replay":c.trusted_replay,"hot_hits":c.hot_hits,
        "judged":c.judgments.iter().map(|j| json!({
            "op":hex(&j.op.0),"grant":j.grant.map(|id| hex(&id.0)),
            "dependency_frames":j.dependency_frames.iter().map(|id| hex(&id.0)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "replay_past_questions":c.replay_past_questions,"replay_past_index_reads":c.replay_past_index_reads,"wake_ups":c.wake_ups
    })
}
