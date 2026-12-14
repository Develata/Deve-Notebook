use super::plan::Planned;
use super::writer::RunEvidence;
use crate::spike2::corpus::SetupMeta;
use crate::spike2::worker::RawRun;
use crate::stats::percentiles;
use serde_json::{Value, json};

pub(super) fn summarize(
    raw: &RawRun,
    meta: &SetupMeta,
    plan: &[Planned],
    run: &RunEvidence,
) -> Value {
    let end = raw.end_ns;
    let warm = raw.warm_end_ns;
    let window_ns = end.saturating_sub(warm);
    let in_window = |ns| ns >= warm && ns < end;
    let offered = plan.iter().filter(|r| in_window(r.scheduled_ns)).count();
    let completed = run
        .requests
        .iter()
        .filter(|r| in_window(r.viewer_ns))
        .count();
    let window_requests: Vec<_> = run
        .requests
        .iter()
        .filter(|r| in_window(r.scheduled_ns))
        .collect();
    let ops: Vec<_> = window_requests.iter().map(|r| r.ops.len() as u64).collect();
    let total_ops: u64 = ops.iter().sum();

    // Sweep the full open-loop backlog, including requests that have not
    // reached a queue yet. A completion at the same time as another
    // scheduled offer creates no artificial peak.
    let mut timeline: Vec<_> = plan.iter().map(|r| (r.scheduled_ns, 1i64)).collect();
    timeline.extend(run.requests.iter().map(|r| (r.viewer_ns, -1)));
    timeline.sort_unstable_by_key(|e| e.0);
    let mut backlog = 0;
    let mut peak = 0;
    let mut at_warm_end = 0;
    let mut at_end = 0;
    for events in timeline.chunk_by(|l, r| l.0 == r.0) {
        backlog += events.iter().map(|e| e.1).sum::<i64>();
        peak = peak.max(backlog);
        if events[0].0 < warm {
            at_warm_end = backlog;
        }
        if events[0].0 < end {
            at_end = backlog;
        }
    }
    let last_request = run.requests.iter().map(|r| r.viewer_ns).max();
    let last_import = raw.stream.iter().map(|s| s.completed_ns).max();

    let slices: Vec<_> = raw
        .writer
        .batches
        .iter()
        .filter_map(|b| Some((b, b.import?, b.slice_timing.as_ref()?)))
        .collect();
    let imports: Vec<_> = meta.imports.iter().enumerate().map(|(k, sec)| {
        let stream = raw.stream.iter().find(|s| s.k == k);
        let writer = raw.writer.imports.iter().find(|i| i.k == k);
        let duration = stream.map(|s| s.completed_ns.saturating_sub(s.start_ns));
        let committed = writer.map_or(0, |w| w.admitted);
        json!({
            "name": sec.name, "offered_frames": stream.map(|s| s.frames), "admitted_frames": committed,
            "wall_ns": duration, "frames_per_second": duration.and_then(|ns| rate(committed, ns)),
        })
    }).collect();
    let import_wall_ns: u64 = raw
        .stream
        .iter()
        .map(|s| s.completed_ns.saturating_sub(s.start_ns))
        .sum();
    let admitted: u64 = raw.writer.imports.iter().map(|w| w.admitted).sum();

    json!({
        "requests": {
            "window_ns": window_ns,
            "planned_offers_in_window": offered, "offered_per_second": rate(offered as u64, window_ns),
            "viewer_completions_in_window": completed, "completed_per_second": rate(completed as u64, window_ns),
            "completed_from_window_offers_including_drain": window_requests.len(),
            "completed_whole_run": run.requests.len(),
            "retries_whole_run": 0, "retry_policy": "one attempt per signed entry",
            "waiting_whole_run": run.waiting_requests,
            "ops_from_completed_window_offers": total_ops,
            "mean_ops_per_completed_window_offer": ( !ops.is_empty() ).then(|| total_ops as f64 / ops.len() as f64),
            "ops_per_request_distribution": distribution(ops),
        },
        "backlog": {
            "definition": "scheduled request offers minus viewer completions; boundaries are exclusive",
            "at_warmup_end": at_warm_end, "at_window_end": at_end, "peak_whole_run": peak,
            "uncompleted_whole_run": backlog,
            "writer_queues_high_water": raw.queues_hwm,
        },
        "drain": {
            "last_viewer_completion_ns": last_request, "last_import_completion_ns": last_import,
            "request_past_window_ns": last_request.map(|ns| ns.saturating_sub(end)),
            "import_past_window_ns": last_import.map(|ns| ns.saturating_sub(end)),
            "all_completed_past_window_ns": (backlog == 0 && raw.stream.len() == meta.imports.len())
                .then(|| last_request.into_iter().chain(last_import).max().unwrap_or(end).saturating_sub(end)),
        },
        "imports": {
            "admitted_frames": admitted, "active_wall_ns": import_wall_ns,
            "frames_per_second_active": rate(admitted, import_wall_ns),
            "frames_per_second_over_window": rate(admitted, window_ns),
            "per_import": imports,
            "slice_count": slices.len(),
            "slices_cut_with_frames_left": slices.iter().filter(|(b, _, t)| (b.ops as usize) < t.offered_frames).count(),
            "frames_per_slice": distribution(slices.iter().map(|(b, _, _)| u64::from(b.ops)).collect()),
            "bytes_per_slice": distribution(slices.iter().map(|(b, _, _)| u64::from(b.bytes)).collect()),
            "slice_writer_time": percentiles(&slices.iter().map(|(_, _, t)| t.writer_ns).collect::<Vec<_>>()),
            "slice_inside_cut": percentiles(&slices.iter().map(|(_, _, t)| t.cut_ns).collect::<Vec<_>>()),
            "slice_finalize": percentiles(&slices.iter().map(|(_, _, t)| t.finalize_ns).collect::<Vec<_>>()),
            "slice_commit": percentiles(&slices.iter().filter_map(|(b, _, _)| b.import_commit_ns()).collect::<Vec<_>>()),
            "slice_remaining_writer_time": percentiles(&slices.iter().map(|(_, _, t)| {
                t.writer_ns.saturating_sub(t.cut_ns + t.finalize_ns + t.commit_ns)
            }).collect::<Vec<_>>()),
            "slices": slices.iter().map(|(b, k, t)| json!({
                "import": k, "start_ns": b.start_ns, "frames": b.ops, "bytes": b.bytes,
                "offered_frames": t.offered_frames, "writer_ns": t.writer_ns, "cut_ns": t.cut_ns,
                "finalize_ns": t.finalize_ns, "commit_ns": b.import_commit_ns(),
                "commit_returned_ns": t.commit_returned_ns,
            })).collect::<Vec<_>>(),
        },
    })
}

fn rate(n: u64, ns: u64) -> Option<f64> {
    (ns > 0).then(|| n as f64 * 1e9 / ns as f64)
}

/// The same nearest ranks as the time groups, with count/size units.
pub(super) fn distribution(samples: Vec<u64>) -> Value {
    percentiles(&samples).map_or(Value::Null, |p| {
        json!({
            "count": p.count, "p50": p.p50_ns, "p95": p.p95_ns, "p99": p.p99_ns,
            "max": p.max_ns, "sum": p.sum_ns,
        })
    })
}
