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
    code::Code,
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

/// The most ops that one `doc.edit` plans (D137).
const OPS: usize = 10_000;

/// One insert more than that, on the base of the edit that then commits:
/// refused whole, before any signature.
fn over_limit(h: &mut Host, b: OpId) -> Result<Value> {
    let input = EditInput::Splices(vec![splice(1, 0, "z"); OPS + 1]);
    let (r, report) = h.command(h.edit(b, false, input))?;
    ensure!(
        matches!(&r.state, ReceiptState::Rejected { code, .. } if code == Code::TooManyChanges.name())
            && r.op_count == 0
            && report.counts().signatures == 0,
        "{:?}",
        r.state
    );
    Ok(json!({"splices":OPS + 1,"command":report.value(),"receipt":pages(h,&r)?}))
}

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

// Pages split arbitrary fields. Keep only the current page and the small
// record being decoded. Drop the exhausted page before requesting another.
fn check_missing(h: &Host, r: &Receipt, count: usize, base: OpId, tip: OpId) -> Result<()> {
    let size = codec::DETAIL_PAGE_BYTES as u64;
    let pages = (0..r.detail_bytes.div_ceil(size)).map(|number| {
        let PageAnswer::Page(bytes) =
            h.e.request_detail(r.key, r.digest, r.fingerprint, Section::Detail, number)?
        else {
            bail!("missing detail page {number}")
        };
        ensure!(bytes.len() as u64 == (r.detail_bytes - number * size).min(size));
        Ok(bytes)
    });
    if let Some(inline) = &r.inline_detail {
        ensure!(inline.len() as u64 == r.detail_bytes);
        return check_ranges(inline.as_slice(), count, h.doc, base, tip);
    }
    let stream = DetailPages {
        pages,
        page: Default::default(),
    };
    check_ranges(stream, count, h.doc, base, tip)
}

struct DetailPages<I> {
    pages: I,
    page: std::io::Cursor<Vec<u8>>,
}

impl<I: Iterator<Item = Result<Vec<u8>>>> std::io::Read for DetailPages<I> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.page.position() == self.page.get_ref().len() as u64 {
            drop(std::mem::take(&mut self.page));
            let Some(bytes) = self.pages.next() else {
                return Ok(0);
            };
            self.page = std::io::Cursor::new(bytes.map_err(std::io::Error::other)?);
        }
        self.page.read(buf)
    }
}

// S1's decode_detail expects a complete value. Frame each fixed-size hunk
// as a one-hunk Ranges value so the ledger still checks canonical encoding.
fn check_ranges(
    mut input: impl std::io::Read,
    count: usize,
    doc: DocId,
    base: OpId,
    tip: OpId,
) -> Result<()> {
    // Document, four singleton frontiers and Ranges tag. No surviving
    // segments. Each gap hunk has four Char anchors and one missing run.
    const HEADER: usize = 32 + 4 * (8 + 32) + 1;
    const HUNK: usize = 21 + 4 * 37 + 3 * 8 + 40;
    let mut record = [0u8; HEADER + 16 + HUNK];
    input.read_exact(&mut record[..HEADER])?;
    let mut n = [0; 8];
    input.read_exact(&mut n)?;
    ensure!(u64::from_be_bytes(n) == count as u64, "wrong splice count");
    for i in 0..count {
        let mut index = [0; 4];
        input.read_exact(&mut index)?;
        input.read_exact(&mut n)?;
        ensure!(
            u32::from_be_bytes(index) as usize == i && n == [0; 8],
            "unexpected splice {i}"
        );
    }
    input.read_exact(&mut n)?;
    ensure!(u64::from_be_bytes(n) == count as u64, "wrong hunk count");

    // Zero splices, one hunk. The original header and hunk bytes are unchanged.
    record[HEADER + 8..HEADER + 16].copy_from_slice(&1u64.to_be_bytes());
    let anchor = |offset| codec::Anchor::Char(CharId { op: base, offset });
    let deleted = codec::Missing {
        run: codec::Run {
            op: base,
            offset: 1,
            len: 1,
        },
        left: anchor(0),
        right: anchor(2),
    };
    for i in 0..count {
        input.read_exact(&mut record[HEADER + 16..])?;
        let Detail::BaseConflict(c) = codec::decode_detail(0x10, &record)? else {
            bail!("expected BaseConflict")
        };
        ensure!(
            c.doc == doc
                && c.base == [base]
                && c.current == [tip]
                && c.text_heads == [tip]
                && c.tree_heads == [OpId(doc.0)],
            "wrong conflict IDs"
        );
        let codec::Conflict::Ranges { hunks, .. } = c.conflict else {
            bail!("expected range hunks")
        };
        let [item] = hunks.as_slice() else {
            bail!("expected one hunk")
        };
        ensure!(
            item.range.splice_index as usize == i
                && item.missing == [deleted]
                && item.left == deleted.left
                && item.right == deleted.right
                && item.range.reason == codec::RangeReason::GapBroken
                && (item.range.lo, item.range.hi, item.splice_lo, item.splice_hi) == (1, 1, 1, 1)
                && item.intruding.is_empty()
                && item.candidate_starts.is_empty(),
            "repeated_missing hunk {i}: wrong index or missing ID"
        );
    }
    ensure!(input.read(&mut [0])? == 0, "trailing detail");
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
                    case.size(OPS, 1025)
                }
                _ => unreachable!(),
            };
            let tip = s.head.unwrap();
            let mut h = s.open(case, None)?;
            let sub = h.e.subscribe(MAIN, Scope::Document(h.doc))?;
            h.read(MAIN, &At::Tip)?;
            // First: after the commit its base would meet a conflict instead.
            let over = committed.then(|| over_limit(&mut h, b)).transpose()?;
            let cmd = h.edit(b, false, EditInput::Splices(vec![splice(1, 0, "z"); count]));
            let (r, report) = h.command(cmd)?;
            let receipt = pages(&h, &r)?;
            let mut result = json!({"splices":count,"command":report.value(),"receipt":receipt});
            if committed {
                ensure!(
                    r.state == ReceiptState::Committed && r.op_count == count as u64,
                    "{:?}",
                    r.state
                );
                let event = sub.try_recv()?;
                ensure!(
                    !event.reset
                        && event.admissions.len() == count
                        && report.counts().signatures == count as u64
                );
                result["over_limit"] = over.unwrap_or_default();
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
                    check_missing(&h, &r, count, b, tip)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_id_across_pages_is_checked_even_in_the_last_hunk() {
        let (doc, base, tip) = (NodeId([1; 32]), OpId([2; 32]), OpId([3; 32]));
        let anchor = |offset| codec::Anchor::Char(CharId { op: base, offset });
        let detail = |last_id| {
            Detail::BaseConflict(codec::BaseConflict {
                doc,
                base: vec![base],
                current: vec![tip],
                text_heads: vec![tip],
                tree_heads: vec![OpId(doc.0)],
                conflict: codec::Conflict::Ranges {
                    splices: (0..3)
                        .map(|index| codec::Splice {
                            index,
                            surviving: vec![],
                        })
                        .collect(),
                    hunks: (0..3)
                        .map(|i| codec::Hunk {
                            range: codec::Overlap {
                                splice_index: i,
                                lo: 1,
                                hi: 1,
                                reason: codec::RangeReason::GapBroken,
                            },
                            splice_lo: 1,
                            splice_hi: 1,
                            left: anchor(0),
                            right: anchor(2),
                            intruding: vec![],
                            candidate_starts: vec![],
                            missing: vec![codec::Missing {
                                run: codec::Run {
                                    op: if i == 2 { last_id } else { base },
                                    offset: 1,
                                    len: 1,
                                },
                                left: anchor(0),
                                right: anchor(2),
                            }],
                        })
                        .collect(),
                },
            })
        };
        let check = |bytes: &[u8]| {
            let pages = bytes.chunks(17).map(|chunk| Ok(chunk.to_vec()));
            check_ranges(
                DetailPages {
                    pages,
                    page: Default::default(),
                },
                3,
                doc,
                base,
                tip,
            )
        };
        let (_, mut bytes) = codec::encode_detail(&detail(base)).unwrap();
        check(&bytes).unwrap();
        check_ranges(bytes.as_slice(), 3, doc, base, tip).unwrap();
        assert!(check(&bytes[..bytes.len() - 1]).is_err());
        bytes.push(0);
        assert!(check(&bytes).is_err());
        let (_, wrong) = codec::encode_detail(&detail(tip)).unwrap();
        assert!(check(&wrong).unwrap_err().to_string().contains("hunk 2"));
    }
}
