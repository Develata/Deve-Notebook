//! Disjoint timings per command. Percentiles themselves are not additive.
use super::load::{
    D_MAX, W_MAX,
    record::{PHASES, Row},
};
use crate::{
    spike2::{shared::Class, writer::group},
    stats,
};
use anyhow::{Context, Result, ensure};
use deve_core::Point::{self, *};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const CLASSES: [Class; 6] = [
    Class::Keystroke,
    Class::AgentBlock,
    Class::AgentEdit,
    Class::LongBranch,
    Class::Undo,
    Class::Redo,
];

fn distribution(s: &mut Vec<u64>, values: impl Iterator<Item = u64>) -> Value {
    s.clear();
    s.extend(values);
    let Some(stats) = stats::summarize(s) else {
        return Value::Null;
    };
    let mut v = json!(stats);
    v["maximum_at_percentiles"] = json!(
        [50, 95, 99]
            .into_iter()
            .filter(|&p| (p * stats.count).div_ceil(100) == stats.count)
            .collect::<Vec<_>>()
    );
    v
}

fn index(id: Point) -> usize {
    PHASES.iter().position(|&p| p == id).unwrap()
}
fn phase(r: &Row, id: Point) -> u64 {
    r.phases[index(id)]
}
fn parts(r: &Row) -> Result<[u64; 7]> {
    let sign = phase(r, SignBegin);
    let trial = phase(r, TrialBegin)
        .checked_sub(sign)
        .context("sign outside trial")?;
    let mut parts = [
        r.replay_ns,
        r.diff_ns,
        phase(r, AuthorizationBegin),
        sign,
        trial,
        phase(r, CommitBegin),
        0,
    ];
    parts[6] = r
        .command
        .checked_sub(parts.iter().sum())
        .context("overlapping command phases")?;
    Ok(parts)
}

fn timings<'a>(s: &mut Vec<u64>, rows: impl Iterator<Item = &'a Row> + Clone) -> Result<Value> {
    let count = rows.clone().count();
    if count == 0 {
        return Ok(json!({"count":0}));
    }
    let mut v = json!({"count":count,
        "scheduled_to_return":distribution(s,rows.clone().map(|r|r.returned)),
        "writer_queue":distribution(s,rows.clone().map(|r|r.queue)),
        "command":distribution(s,rows.clone().map(|r|r.command))});
    let first = rows.clone().next().unwrap();
    for r in rows.clone() {
        parts(r)?;
    }
    for (i, label) in [
        "OlderVersion",
        "Diff",
        "Authorization",
        "Sign",
        "Trial",
        "Commit",
        "Rest",
    ]
    .iter()
    .enumerate()
    {
        let reached = rows.clone().filter(|r| match i {
            0 => r.stale && !matches!(r.class, Class::Undo | Class::Redo),
            1 => r.whole,
            2..=5 => {
                r.reached
                    & (1 << index([AuthorizationBegin, SignBegin, TrialBegin, CommitBegin][i - 2]))
                    != 0
            }
            _ => true,
        });
        let times = distribution(s, reached.map(|r| parts(r).unwrap()[i]));
        if !times.is_null() {
            v["phases"][*label] = times;
        }
    }
    if first.whole {
        v["client_draft"] = distribution(s, rows.map(|r| r.build_ns));
        v["diff_scope"] = json!(
            "Whole-document trim, slide and replay. Search is measured by the diff scenario."
        );
    }
    Ok(v)
}

/// Every command of the run from its schedule to its return, in five parts
/// that add up for each command.
pub(super) fn lag(entries: &[Vec<Row>], s: &mut Vec<u64>) -> Result<Value> {
    let mut v = json!({"scope":"Whole run, refusals included. Per command the five parts add up to scheduled_to_return, percentiles do not.",
        "scheduled_to_woken":"The generator was late: its wait for the time, or a send before this one that blocked.",
        "woken_to_sent":"The draft, and a wait for its own control to resolve.",
        "sent_to_writer":"A send blocked on a full channel, the channel and the queue.",
        "writer_prepare":"The base, the request and a rebased draft.",
        "engine_command":"Engine::command."});
    for class in CLASSES {
        let rows: Vec<_> = entries
            .iter()
            .flatten()
            .filter(|r| r.class == class)
            .map(|r| {
                let before = r.woke + r.sent + r.queue + r.command;
                let prepare = r.returned.checked_sub(before).context("overlapping lag")?;
                Ok([r.woke, r.sent, r.queue, prepare, r.command, r.returned])
            })
            .collect::<Result<_>>()?;
        let mut out = json!({"count":rows.len()});
        for (i, part) in [
            "scheduled_to_woken",
            "woken_to_sent",
            "sent_to_writer",
            "writer_prepare",
            "engine_command",
            "scheduled_to_return",
        ]
        .into_iter()
        .enumerate()
        {
            out[part] = distribution(s, rows.iter().map(|r| r[i]));
        }
        v["classes"][group(class)] = out;
    }
    Ok(v)
}

fn counts<'a>(rows: impl Iterator<Item = &'a Row> + Clone) -> Value {
    let mut reasons = json!({});
    for reason in rows.clone().filter_map(|r| r.refusal.as_deref()) {
        reasons[reason] = json!(reasons[reason].as_u64().unwrap_or(0) + 1);
    }
    json!({"offered":rows.clone().count(),"committed":rows.clone().filter(|r|r.refusal.is_none()).count(),
        "refused":rows.clone().filter(|r|r.refusal.is_some()).count(),"reasons":reasons,
        "rebased":rows.clone().filter(|r|r.rebased).count(),"stale":rows.clone().filter(|r|r.stale).count(),
        "send_estimate_unavailable":rows.clone().filter(|r|r.rebased).count(),
        "send_estimate":rows.clone().filter(|r|r.guessed).count(),
        "stale_only_at_dispatch":rows.clone().filter(|r|r.stale && !r.guessed).count(),
        "stale_only_at_send":rows.filter(|r|!r.stale && r.guessed).count()})
}

pub(super) fn summarize(
    entries: &[Vec<Row>],
    warm: u64,
    s: &mut Vec<u64>,
    v: &mut Value,
    nv1: bool,
) -> Result<()> {
    let all = || entries.iter().flatten();
    let mut latency = json!({});
    let mut pointers = json!({});
    let mut samples = 0;
    v["refusals"] = json!({});
    for class in CLASSES {
        let label = group(class);
        let by_class = || all().filter(|r| r.class == class);
        let blocks = matches!(class, Class::AgentBlock | Class::LongBranch);
        if blocks {
            ensure!(
                by_class().filter(|r| r.whole).count() == by_class().count() / 2,
                "wrong block split"
            );
            v["counts"]["whole_run"][&label] = counts(by_class());
            v["counts"]["window"][&label] = counts(by_class().filter(|r| r.scheduled >= warm));
        }
        for whole in [false, true] {
            if whole && !blocks {
                continue;
            }
            let name = if blocks {
                format!("{label}_{}", if whole { "whole" } else { "splices" })
            } else {
                label.clone()
            };
            let rows = || by_class().filter(|r| r.whole == whole);
            let window = || rows().filter(|r| r.scheduled >= warm);
            v["counts"]["whole_run"][&name] = counts(rows());
            v["counts"]["window"][&name] = counts(window());
            let reasons: BTreeSet<_> = rows().filter_map(|r| r.refusal.as_deref()).collect();
            for reason in reasons {
                let refused = || rows().filter(|r| r.refusal.as_deref() == Some(reason));
                v["refusals"][&name][reason] = timings(s, refused())?;
                let stale = refused().filter(|r| r.stale && r.scheduled >= warm);
                if stale.clone().next().is_some() {
                    latency[&name]["refused"][reason] = timings(s, stale)?;
                    pointers[&name]["refused"][reason] =
                        json!(format!("/latency/stale/{name}/refused/{reason}/phases"));
                }
            }
            let commits = window().filter(|r| r.stale && r.refusal.is_none());
            let n = commits.clone().count();
            samples += n;
            latency[&name]["committed"] = timings(s, commits)?;
            if n > 0 {
                pointers[&name]["committed"] =
                    json!(format!("/latency/stale/{name}/committed/phases"));
            }
        }
    }
    v["counts"]["whole_run"]["total"] = counts(all());
    v["counts"]["window"]["total"] = counts(all().filter(|r| r.scheduled >= warm));
    v["stale_commands"] = v["counts"]["whole_run"]["total"]["stale"].clone();
    v["staleness"] = json!(
        "Edit older version at dispatch: the list from C's replica, excluding current-head cache misses. Controls use document heads without it. Heads can advance in the queue, a pending own receipt can become current, and rebased requests have no send estimate."
    );
    v["diff"] = json!({"trace":"Engine Point trace shows trim, slide and replay without middles or search. The scalar length delta is below D_max, ruling out precheck.","d_max":D_MAX,"w_max":W_MAX,"stop_reasons":{"one-sided":all().filter(|r|r.whole && r.diff_ns > 0).count()},
        "scope":"All whole inserts stop after trim before either limit. No result depends on these limits. Diff times trim, slide and replay, excluding search.",
        "client_draft":distribution(s,all().filter(|r|r.whole).map(|r|r.build_ns)),
        "clock":"Client draft construction precedes the offer. A queued rebase rebuilds before the engine call. Scheduled latency includes client delay. Command time excludes it."});
    if nv1 {
        v["samples"] = json!(samples);
        v["phase_timings"] = pointers;
        v["latency"]["stale"] = latency;
        v["phase_scope"] = json!(
            "OlderVersion is diff_since and diff_since_named alone; B is no longer replayed (D93). Trial excludes Sign. Rest includes lookup, comparison, preparation, preflight, receipt, publication and other unmarked time. Commit includes durable refusal receipts. Sums add per command, percentiles do not."
        );
    }
    Ok(())
}

// Read the large artifact in the launcher, outside worker peak accounting.
pub(super) fn baseline(out: &mut Value, c: &Value) -> Result<()> {
    let path = "docs/research/2026-12-14-p2d-spike2.json";
    let data = std::fs::read(super::run::workspace().join(path))?;
    let hash = crate::b3::sha256::hex(&data);
    ensure!(
        hash == "76d280f1ef33a13c38da5edd9985c28890872692d491e5b96812a176adaff0d1",
        "P2d artifact digest"
    );
    let p: Value = serde_json::from_slice(&data)?;
    out["inputs_sha256"][path] = json!(hash);
    let mut baseline = json!({"artifact":path,"source_sha":p["build"]["git_commit"],
        "comparison":"Compare all committed window offers through viewer update, pooling encodings and ages. P2d did not isolate stale calls or end at command return. Smoke has a shorter synthetic load.",
        "differences":"P2d accepted every signed op. Here Engine authorizes and signs under testkit, builds whole edits or splices, may refuse and rebase, and has a separate view budget. Receipt waits, event delivery and peer slice timing also differ."});
    for class in CLASSES {
        let name = group(class);
        for span in ["whole_run", "window"] {
            let n = &p["keystroke_counts"]["ops_by_class"][&name][span];
            baseline["requests"][span][&name] = json!({"p2d":{"offered":n,"committed":n,"refused":0},"engine":c["counts"][span][&name]});
        }
        if matches!(
            class,
            Class::AgentBlock | Class::AgentEdit | Class::LongBranch
        ) {
            baseline["groups"][&name] = p["groups"][&name].clone();
            baseline["engine_viewer"][&name] = c["latency"][&name].clone();
        }
    }
    let t = &c["counts"]["whole_run"]["total"];
    baseline["load_difference"] = json!(format!(
        "P2d committed all 29941 requests. This run committed {} of {}. Refusals reduced the committed load by {} requests relative to accepting every offer.",
        t["committed"], t["offered"], t["refused"]
    ));
    out["baseline"] = baseline;
    Ok(())
}
