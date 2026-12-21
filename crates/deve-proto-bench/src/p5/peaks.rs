use super::{
    charge,
    fixture::*,
    run::{Case, Report, measure},
};
use anyhow::{Context, Result, bail, ensure};
use deve_core::{At, Scope, TextChange, ViewDelta};
use deve_ledger::store::{
    PageAnswer, Receipt, ReceiptState,
    codec::{self, Detail, Section},
};
use deve_model::{
    request::{Command, EditInput},
    *,
};
use serde_json::{Value, json};

pub(super) const CASES: [&str; 8] = [
    "base_conflict",
    "tree_positions",
    "refused_splices",
    "committed_inserts",
    "repeated_missing",
    "delete",
    "grants",
    "tree_restore",
];

fn pages(h: &Host, r: &Receipt) -> Result<Value> {
    let mut total = 0;
    let mut timings = Report::default();
    for (section, size, per_page) in [
        (
            Section::Ops,
            r.op_count * 33,
            codec::OPS_PER_PAGE as u64 * 33,
        ),
        (
            Section::Detail,
            r.detail_bytes,
            codec::DETAIL_PAGE_BYTES as u64,
        ),
    ] {
        for number in 0..size.div_ceil(per_page) {
            total += 1;
            if number == 0 && (section == Section::Ops || r.inline_detail.is_some()) {
                continue;
            }
            let (answer, time) = measure(|| {
                h.e.request_detail(r.key, r.digest, r.fingerprint, section, number)
            });
            timings.merge(&time);
            let PageAnswer::Page(bytes) = answer? else {
                bail!("missing {section:?} page {number}")
            };
            ensure!(bytes.len() as u64 == (size - number * per_page).min(per_page));
        }
    }
    Ok(
        json!({"pages":total,"op_count":r.op_count,"detail_bytes":r.detail_bytes,"detail_tag":r.detail_tag,
        "state":format!("{:?}",r.state),"reads":timings.value()}),
    )
}

// Reassemble only after the timed page reads so retaining a validation
// buffer cannot inflate their window peaks.
fn check_missing(h: &Host, r: &Receipt, count: usize, base: OpId) -> Result<()> {
    let mut pages = Vec::new();
    let bytes = if let Some(inline) = &r.inline_detail {
        inline.as_slice()
    } else {
        pages.reserve_exact(usize::try_from(r.detail_bytes)?);
        for number in 0..r.detail_bytes.div_ceil(codec::DETAIL_PAGE_BYTES as u64) {
            let PageAnswer::Page(bytes) =
                h.e.request_detail(r.key, r.digest, r.fingerprint, Section::Detail, number)?
            else {
                bail!("missing detail page {number}")
            };
            pages.extend_from_slice(&bytes);
        }
        &pages
    };
    ensure!(bytes.len() as u64 == r.detail_bytes, "incomplete detail");
    let Detail::BaseConflict(c) = codec::decode_detail(r.detail_tag, bytes)? else {
        bail!("expected BaseConflict")
    };
    let codec::Conflict::Ranges { hunks, .. } = c.conflict else {
        bail!("expected range hunks")
    };
    let deleted = codec::Run {
        op: base,
        offset: 1,
        len: 1,
    };
    ensure!(
        hunks.len() == count
            && hunks.iter().all(|item| item.missing.len() == 1
                && item.missing[0].run == deleted
                && item.missing == hunks[0].missing),
        "expected {count} hunks sharing the deleted ID"
    );
    Ok(())
}

pub(super) fn run(case: Case) -> Result<Value> {
    let mut s = Setup::new(case, false)?;
    let n = case.size(1_000_000, 1025);
    match case.name {
        "tree_restore" => {
            let size = case.size(100_000, 10);
            s.nodes(size, false)?;
            let head = s.tree;
            let mut h = s.open(case, None)?;
            let mut result = charge::rollback(&mut h, head)?;
            result["nodes"] = json!(size);
            Ok(result)
        }
        "tree_positions" => {
            let size = case.size(100_000, 8);
            s.nodes(size, true)?;
            let head = s.tree;
            let mut h = s.open(case, None)?;
            let (r, report) = h.command(Command::DocCreate {
                parent: NodeId::ROOT,
                base: base(head, 1),
                name: "doc",
            })?;
            ensure!(matches!(r.state, ReceiptState::Rejected { .. }) && r.detail_tag == 0x12);
            Ok(json!({"positions":size,"command":report.value(),"receipt":pages(&h,&r)?}))
        }
        "delete" => delete(case, s),
        "grants" => {
            let size = case.size(10_000, 5);
            s.grants(size)?;
            let b = s.history(1)?;
            let mut h = s.open(case, None)?;
            let cmd = h.edit(b, false, EditInput::Splices(vec![splice(1, 0, "b")]));
            let (r, report) = h.command(cmd)?;
            let reads = h.e.test_command_reads();
            ensure!(
                r.state == ReceiptState::Committed && reads.grant_candidates == size as u64,
                "{:?}, {reads:?}",
                r.state
            );
            Ok(
                json!({"grant_candidates":reads.grant_candidates,"command":report.value(),"receipt":pages(&h,&r)?}),
            )
        }
        _ => {
            let b = s.string("abc")?;
            let size = case.size(100_000, 6);
            let committed = case.name == "committed_inserts";
            let count = match case.name {
                "repeated_missing" => {
                    s.text(Payload::Delete { pos: 1, len: 1 })?;
                    case.size(100_000, 1025)
                }
                "base_conflict" => {
                    for i in 0..size {
                        s.text(ins(1 + i, "X"))?;
                    }
                    1
                }
                "refused_splices" => {
                    s.text(ins(1, "x"))?;
                    n
                }
                "committed_inserts" => {
                    s.text(ins(3, "!"))?;
                    n
                }
                _ => unreachable!(),
            };
            let tip = s.head.unwrap();
            let mut h = s.open(case, None)?;
            let sub = h.e.subscribe(MAIN, Scope::Document(h.doc))?;
            h.read(MAIN, &At::Tip)?;
            let cmd = h.edit(b, false, EditInput::Splices(vec![splice(1, 0, "z"); count]));
            let (r, report) = h.command(cmd)?;
            let receipt = pages(&h, &r)?;
            let mut result = json!({"splices":count,"command":report.value(),"receipt":receipt});
            if committed {
                ensure!(
                    r.state == ReceiptState::Committed && r.op_count == n as u64,
                    "{:?}",
                    r.state
                );
                let event = sub.try_recv()?;
                ensure!(
                    !event.reset
                        && event.admissions.len() == n
                        && report.counts().signatures == n as u64
                );
                result["event_admissions"] = json!(event.admissions.len());
                result["preflight_peak_growth_bytes"] =
                    result["command"]["phases"]["CommandPreflight"]["peak_growth_bytes"].clone();
                result["preflight_transient_including_op_id_set_bytes"] =
                    result["command"]["phases"]["CommandPreflight"]["peak_over_end_bytes"].clone();
                let reader = h.e.test_reader();
                let (answers, queries) = measure(|| {
                    reader.at_cut(|cut| {
                        Ok([
                            cut.covers_l(tip, b)?,
                            cut.covers_r(tip, b)?,
                            cut.covers_l(b, b)?,
                            cut.covers_r(b, b)?,
                        ])
                    })
                });
                ensure!(answers? == [Some(true); 4]);
                // checked_covers checks both IDs, deduplicating the reflexive case.
                result["public_reach"] = json!({"queries":4,"timing":queries.value(),"inferred_extra_record_reads":6,
                    "measured_record_reads":null,"command_membership_probes":h.e.test_command_reads().membership});
            } else {
                ensure!(matches!(r.state, ReceiptState::Rejected { .. }) && r.detail_tag == 0x10);
                if case.name == "repeated_missing" {
                    check_missing(&h, &r, count, b)?;
                    result["missing_repetitions"] = json!(count);
                    result["missing_source"] = json!(if r.inline_detail.is_some() {
                        "inline"
                    } else {
                        "paged"
                    });
                }
            }
            Ok(result)
        }
    }
}

fn delete(case: Case, mut s: Setup) -> Result<Value> {
    let n = case.size(12 << 20, 64);
    let b = s.string(&"x".repeat(n))?;
    let mut h = s.open(case, None)?;
    let sub = h.e.subscribe(MAIN, Scope::Document(h.doc))?;
    h.read(MAIN, &At::Tip)?;
    let cmd = h.edit(b, false, EditInput::Splices(vec![splice(0, n, "")]));
    let Command::DocEdit { ref base, .. } = cmd else {
        unreachable!()
    };
    let target_intent = base.intent;
    let mut data = json!({"bytes":n});
    let mut command = cmd;
    for stage in ["delete", "undo", "redo"] {
        let (r, report) = h.command(command)?;
        ensure!(
            r.state == ReceiptState::Committed && r.op_count == 1,
            "{stage}: {:?}",
            r.state
        );
        let id = r.inline_ops[0].id;
        let event = sub.try_recv()?;
        let ViewDelta::Text(edits) = &event.views[0].delta else {
            bail!("no text event")
        };
        let length = edits
            .iter()
            .map(|change| match change {
                TextChange::Insert { text, .. } if stage == "undo" => text.len(),
                TextChange::Delete { len, .. } if stage != "undo" => *len as usize,
                _ => 0,
            })
            .sum::<usize>();
        ensure!(length == n);
        let changed = if stage == "delete" {
            None
        } else {
            let detail = codec::decode_detail(
                r.detail_tag,
                r.inline_detail.as_deref().context("no flags")?,
            )?;
            ensure!(detail == Detail::VisibleChanged(vec![(Target::Doc(h.doc), true)]));
            Some(true)
        };
        data[stage] = json!({"command":report.value(),"event_chars":length,"visible_changed":changed,"receipt":pages(&h,&r)?});
        command = if stage == "delete" {
            Command::UndoIntent {
                base: super::fixture::base(id, 8),
                target_author: h.writer.author,
                target_intent,
            }
        } else {
            Command::RedoOps {
                base: super::fixture::base(id, 9),
                targets: [id].into(),
            }
        };
    }
    let reader = h.e.test_reader();
    let (cold, report) = measure(|| {
        reader.at_cut(|cut| cut.text_view(h.doc, &cut.heads(Target::Doc(h.doc), MAIN)?, MAIN))
    });
    let (view, work) = cold?.context("cold view")?;
    ensure!(view.visible_runs().next().is_none() && work.fed > 0);
    data["cold"] = json!({"rows":work.fed,"load":report.value()});
    Ok(data)
}
