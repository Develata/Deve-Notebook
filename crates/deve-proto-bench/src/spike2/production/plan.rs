use super::writer::RequestEvidence;
use crate::spike2::corpus::SetupMeta;
use crate::spike2::harness::RunParams;
use crate::spike2::ids::device;
use crate::spike2::load::{PersonEv, PersonSchedule, agent_plan, person_plan};
use crate::spike2::shared::Class;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub(super) fn request_id(seed: u64, client: u16, seq: u32) -> [u8; 16] {
    let mut id = [0; 16];
    id[..2].copy_from_slice(b"S2");
    id[2..10].copy_from_slice(&seed.to_be_bytes());
    id[10..12].copy_from_slice(&client.to_be_bytes());
    id[12..].copy_from_slice(&seq.to_be_bytes());
    id
}

#[derive(Debug, Serialize)]
pub(super) struct Planned {
    pub client: u16,
    pub seq: u32,
    pub class: Class,
    pub scheduled_ns: u64,
    pub signer: [u8; 32],
    pub id: [u8; 16],
}

pub(super) fn planned(meta: &SetupMeta, p: &RunParams) -> Vec<Planned> {
    let seed = meta.params.seed;
    let warm = Duration::from_secs_f64(p.warmup_secs);
    let end = warm + Duration::from_secs_f64(p.minutes * 60.0);
    let schedule = PersonSchedule {
        n_hot: meta.hot.len(),
        end,
        burst_keys: p.burst_keys,
        undo_p: p.undo_p,
        redo_p: p.redo_p,
    };
    let mut out = Vec::new();
    for (i, c) in meta.people.iter().chain(&meta.agents).enumerate() {
        let signer = device(seed, &c.label).key.0;
        let events: Vec<_> = if i < meta.people.len() {
            person_plan(seed, i, &schedule)
                .into_iter()
                .filter_map(|(at, ev)| {
                    let class = match ev {
                        PersonEv::Key { .. } => Class::Keystroke,
                        PersonEv::Undo { .. } => Class::Undo,
                        PersonEv::Redo { .. } => Class::Redo,
                        PersonEv::Sync | PersonEv::Burst { .. } => return None,
                    };
                    Some((at, class))
                })
                .collect()
        } else {
            agent_plan(
                seed,
                i - meta.people.len(),
                meta.agents.len(),
                warm,
                end,
                Duration::from_secs_f64(p.long_branch_every_s.max(0.001)),
            )
            .into_iter()
            .map(|(at, ev)| (at, ev.class()))
            .collect()
        };
        let client = i as u16;
        out.extend(events.into_iter().enumerate().map(|(j, (at, class))| {
            let seq = j as u32 + 1;
            Planned {
                client,
                seq,
                class,
                signer,
                scheduled_ns: at.as_nanos() as u64,
                id: request_id(seed, client, seq),
            }
        }));
    }
    out
}

pub(in crate::spike2) fn plan_digest(
    meta: &SetupMeta,
    p: &RunParams,
) -> anyhow::Result<(String, usize)> {
    let plan = planned(meta, p);
    let sha = crate::b3::sha256::hex(&serde_json::to_vec(&plan)?);
    Ok((sha, plan.len()))
}

pub(in crate::spike2) fn check_requests(
    meta: &SetupMeta,
    p: &RunParams,
    records: &[RequestEvidence],
    plan: &(String, usize),
) -> anyhow::Result<Vec<String>> {
    let expected = planned(meta, p);
    let mut errors = Vec::new();
    if crate::b3::sha256::hex(&serde_json::to_vec(&expected)?) != plan.0 || expected.len() != plan.1
    {
        errors.push("independent request plan differs from launch commitment".into());
    }
    let mut by_id: BTreeMap<_, _> = expected.iter().map(|e| (e.id, e)).collect();
    let mut ops = BTreeSet::new();
    for actual in records {
        let Some(e) = by_id.remove(&actual.key) else {
            errors.push(format!(
                "extra or repeated request {}:{}",
                actual.client, actual.seq
            ));
            continue;
        };
        if (
            actual.client,
            actual.seq,
            actual.class,
            actual.scheduled_ns,
            actual.signer,
        ) != (e.client, e.seq, e.class, e.scheduled_ns, e.signer)
            || actual.returned_ns < e.scheduled_ns
            || actual.viewer_ns < actual.returned_ns
            || actual.ops.is_empty()
            || !actual.ops.iter().all(|id| ops.insert(*id))
        {
            errors.push(format!(
                "misattributed or incomplete request {}:{}",
                e.client, e.seq
            ));
        }
    }
    errors.extend(
        by_id
            .into_values()
            .map(|e| format!("missing request {}:{} {:?}", e.client, e.seq, e.class)),
    );
    Ok(errors)
}
