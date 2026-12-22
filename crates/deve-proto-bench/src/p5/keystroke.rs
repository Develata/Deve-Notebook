//! D41 latency groups, also used for the P2d comparison.
use super::load::{
    Outcomes,
    record::{PHASES, Row},
};
use crate::spike2::{corpus::SetupMeta, shared::Class};
use anyhow::{Context, Result};
use deve_core::Point::SavepointAfter;
use serde_json::{Value, json};

pub(super) fn summarize(
    entries: &[Vec<Row>],
    warm: u64,
    meta: &SetupMeta,
    out: &Outcomes,
    imports: &mut [u64],
    scratch: &mut Vec<u64>,
) -> Result<Value> {
    let rows = || entries.iter().flatten().filter(|r| r.refusal.is_none());
    let mut latency = json!({});

    let mut group = |name: &str, include: &dyn Fn(&Row) -> bool| {
        scratch.clear();
        scratch.extend(rows().filter(|r| include(r)).map(|r| r.latency));
        latency[name] = json!(crate::stats::summarize(scratch));
    };
    let key = |r: &Row| r.class == Class::Keystroke && r.scheduled >= warm;
    group("keystroke", &key);
    group("keystroke_warmup", &|r| {
        r.class == Class::Keystroke && r.scheduled < warm
    });
    group("keystroke_during_import", &|r| {
        key(r)
            && out
                .stream
                .iter()
                .any(|s| (s.start_ns..=s.completed_ns).contains(&r.scheduled))
    });
    for (i, d) in meta.hot.iter().enumerate() {
        group(&format!("keystroke_doc:{}", d.label), &|r| {
            key(r) && r.hot == i
        });
    }
    for (label, long) in [("long", true), ("short", false)] {
        group(&format!("keystroke_{label}_history"), &|r| {
            key(r) && meta.hot[r.hot].label.starts_with("trace:") == long
        });
    }
    for class in [
        Class::Undo,
        Class::Redo,
        Class::AgentBlock,
        Class::AgentEdit,
        Class::LongBranch,
    ] {
        group(&crate::spike2::writer::group(class), &|r| {
            r.scheduled >= warm && r.class == class
        });
    }
    group("control", &|r| {
        r.scheduled >= warm && matches!(r.class, Class::Undo | Class::Redo)
    });
    for (label, hit) in [("cold_load", false), ("cold_open_lru_hit", true)] {
        scratch.clear();
        scratch.extend(
            out.cold
                .iter()
                .filter(|r| r.lru_hit == hit && r.scheduled_ns >= warm)
                .map(|r| r.latency_ns),
        );
        latency[label] = json!(crate::stats::summarize(scratch));
    }
    latency["import_op_whole_run"] = json!(crate::stats::summarize(imports));
    let samples = latency["keystroke"]["count"]
        .as_u64()
        .context("no window keystrokes")?;
    let mut times = |get: &dyn Fn(&Row) -> u64| {
        scratch.clear();
        scratch.extend(rows().filter(|r| key(r)).map(get));
        json!(crate::stats::summarize(scratch))
    };
    let mut phase_timings = json!({});
    for (i, id) in PHASES.into_iter().enumerate() {
        let name = if id == SavepointAfter {
            "BuildAndLookup".to_string()
        } else {
            format!("{id:?}").trim_end_matches("Begin").to_string()
        };
        phase_timings[name] = times(&|r| r.phases[i]);
    }
    latency["keystroke_writer_queue"] = times(&|r| r.queue);
    latency["keystroke_command"] = times(&|r| r.command);
    latency["keystroke_return"] = times(&|r| r.returned);
    latency["keystroke_after_return"] = times(&|r| r.viewer);

    Ok(json!({"latency":latency,"samples":samples,"phase_timings":phase_timings}))
}
