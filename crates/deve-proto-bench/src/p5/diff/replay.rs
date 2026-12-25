//! P5 diff inputs. B1 distinguishes an exact endContent check from A2's
//! ordering-specific timing stream. Never select a policy by trying replays.
use super::super::run::{Report, measure};
use super::{Case, pairs};
use crate::{
    b3::sha256,
    convert::{IdScheme, convert_with},
    p2d::distribution,
    spike2::harness::TRACE_PINS,
    trace::TraceFile,
};
use anyhow::{Context, Result, ensure};
use deve_core::diff::{DiffLimits, StopReason, diff_v1};
use deve_crdt::text::{EgWalkerText, TextReplica};
use serde_json::{Value, json};
use std::path::Path;

const NAMES: [&str; 8] = [
    "A1.json",
    "A2.json",
    "C1.json",
    "C2.json",
    "S1.json",
    "S2.json",
    "S3.json",
    "automerge-paper.json",
];
const A2_FILE: &str = "d81efb97c3316c0b8d9555f26be2fcbe57e70f36b2e5fd38256e636a747bfba0";
// Each nonempty intent contributes 32 raw bytes, even if its text did not
// change. See 2-p5.md for the independent, unoptimized derivation.
const A2_IMAGES: &str = "a3f42e4e7cd30c553a7e2718cbb2810a9fc2081324c3677e1443361bd226a879";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Basis {
    Exact,
    A2Timing,
    Prefix,
}

impl Basis {
    fn full(name: &str, hash: &str) -> Result<Self> {
        if name == "A2.json" {
            ensure!(hash == A2_FILE, "unreviewed A2 timing input");
            Ok(Self::A2Timing)
        } else {
            Ok(Self::Exact)
        }
    }

    fn scheme(self) -> IdScheme {
        match self {
            Self::A2Timing => IdScheme::AgentAsc,
            _ => IdScheme::Trace,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::A2Timing => "timing-only",
            Self::Exact => "end-content",
            Self::Prefix => "fixture-prefix",
        }
    }
}

/// A digest over the full input trajectory prevents a different set of
/// intermediate diffs from passing with the same final mismatch count.
fn check_a2(events: usize, snapshots: usize, edits: usize, images: &str) -> Result<()> {
    ensure!(
        (events, snapshots, edits) == (31_912, 3_210, 3_182) && images == A2_IMAGES,
        "A2 timing replay changed: {events} events, {snapshots} snapshots, {edits} edits, {images}"
    );
    Ok(())
}

fn check_end(basis: Basis, name: &str, actual: &str, expected: &str) -> Result<Value> {
    Ok(match basis {
        Basis::Prefix => json!({"end_content_match":null}),
        Basis::Exact => {
            ensure!(actual == expected, "trace replay mismatch: {name}");
            json!({"end_content_match":true})
        }
        Basis::A2Timing => {
            ensure!(
                actual.chars().count() == expected.chars().count(),
                "A2 length changed"
            );
            let positions: Vec<_> = actual
                .chars()
                .zip(expected.chars())
                .enumerate()
                .filter_map(|(i, (a, b))| (a != b).then_some(i))
                .take(131)
                .collect();
            ensure!(
                positions.len() == 130 && positions[0] == 27_800 && positions[129] == 155_137,
                "A2 endContent discrepancy changed"
            );
            json!({"end_content_match":false,"differing_positions":positions.len(),
                "first_diff_index":positions.first(),"last_diff_index":positions.last()})
        }
    })
}

/// The pinned files and their digests, by name. Git ignores the files, so a
/// fresh worktree has none.
fn pinned() -> Result<Vec<(&'static str, &'static str)>> {
    let mut pins: Vec<_> = TRACE_PINS
        .lines()
        .filter_map(|line| line.split_once("  traces/"))
        .map(|(hash, name)| (name, hash))
        .collect();
    pins.sort_unstable();
    ensure!(
        pins.iter().map(|p| p.0).eq(NAMES),
        "missing, duplicated or unknown trace pin"
    );
    Ok(pins)
}

fn read_trace(dir: &Path, name: &str, hash: &str) -> Result<Vec<u8>> {
    let path = dir.join(name);
    let bytes = std::fs::read(&path)
        .with_context(|| format!("no trace {}: see --traces in the README", path.display()))?;
    ensure!(
        sha256::hex(&bytes) == hash,
        "{} is not the pinned trace",
        path.display()
    );
    Ok(bytes)
}

/// Fails unless every pinned trace is there. The fallback share the owner reads
/// is over all of them, so a full run never replays fewer.
pub(in crate::p5) fn check_traces(dir: &Path) -> Result<()> {
    for (name, hash) in pinned()? {
        Basis::full(name, hash)?;
        read_trace(dir, name, hash)?;
    }
    Ok(())
}

#[derive(Default)]
struct Pair {
    timing: Report,
    distances: Vec<u64>,
    fallbacks: usize,
    matched_fallbacks: usize,
}

impl Pair {
    fn observe(&mut self, (d, w): (u32, u64), basis: Basis, prev: &str, next: &str) -> Result<()> {
        let (answer, report) = measure(|| diff_v1(prev, next, DiffLimits::for_tests(d, w)));
        self.timing.merge(&report);
        let trace = answer?.trace;
        match trace.reason {
            StopReason::WMax | StopReason::DMax | StopReason::Precheck => {
                self.fallbacks += 1;
                self.matched_fallbacks += usize::from(basis == Basis::Exact);
            }
            _ => {
                self.distances.push(u64::from(trace.d.unwrap_or_else(|| {
                    prev.chars().count().abs_diff(next.chars().count()) as u32
                })))
            }
        }
        Ok(())
    }

    fn row(&self, (d, w): (u32, u64), edits: usize, matched: usize) -> Result<Value> {
        ensure!(
            edits > 0 && self.distances.len() + self.fallbacks == edits,
            "trace edit coverage"
        );
        let matched_share = (matched > 0).then(|| self.matched_fallbacks as f64 / matched as f64);
        Ok(
            json!({"D_max":d,"W_max":w,"edits":edits,"timing":self.timing.value(),
                "fallbacks":self.fallbacks,"fallback_share":self.fallbacks as f64 / edits as f64,
                "D":distribution(&self.distances),
                "matched":{"edits":matched,"fallbacks":self.matched_fallbacks,"fallback_share":matched_share}
            }),
        )
    }
}

fn replay(
    name: &str,
    basis: Basis,
    data: &[u8],
    grid: &[(u32, u64)],
    stats: &mut [Pair],
) -> Result<(usize, Value)> {
    let mut trace = TraceFile::parse(std::str::from_utf8(data)?)?;
    if basis == Basis::Prefix {
        trace.txns.truncate(3);
    }
    let scheme = basis.scheme();
    let events = convert_with(&trace, scheme)?.events;
    let mut replica = EgWalkerText::new();
    let mut prev = String::new();
    let mut images = if basis == Basis::A2Timing {
        Vec::with_capacity(trace.txns.len() * 32)
    } else {
        Vec::new()
    };
    let (mut snapshots, mut edits) = (0, 0);
    let mut iter = events.iter().peekable();
    while let Some(event) = iter.next() {
        replica.apply(event)?;
        if iter.peek().is_some_and(|e| e.intent == event.intent) {
            continue;
        }
        let mut next = String::with_capacity(prev.len());
        for (id, offset, len) in replica.visible_runs() {
            next.extend(replica.text_of(id, offset, len).context("trace run")?.1);
        }
        snapshots += 1;
        if basis == Basis::A2Timing {
            images.extend_from_slice(&sha256::digest(next.as_bytes()));
        }
        if prev != next {
            for (&limits, pair) in grid.iter().zip(stats.iter_mut()) {
                pair.observe(limits, basis, &prev, &next)?;
            }
            edits += 1;
        }
        prev = next;
    }
    ensure!(edits > 0, "no changes in {name}");
    let mut result = check_end(basis, name, &prev, &trace.end_content)?;
    result["basis"] = json!(basis.label());
    result["id_scheme"] = json!(scheme.name());
    result["events"] = json!(events.len());
    result["snapshots"] = json!(snapshots);
    result["edits"] = json!(edits);
    if basis == Basis::A2Timing {
        let digest = sha256::hex(&images);
        check_a2(events.len(), snapshots, edits, &digest)?;
        result["transaction_images_sha256"] = json!(digest);
    }
    Ok((edits, result))
}

pub(super) fn run(case: Case) -> Result<Value> {
    const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/sequential.json");
    let files = if case.smoke {
        vec![("sequential.json", "")]
    } else {
        pinned()?
    };
    let mut inputs = json!({});
    let mut replays = json!({});
    let grid = pairs(case.limits, case.smoke);
    let mut stats: Vec<_> = grid.iter().map(|_| Pair::default()).collect();
    let (mut edits, mut matched) = (0, 0);
    for (name, hash) in files {
        let (basis, bytes) = if case.smoke {
            (Basis::Prefix, FIXTURE.to_vec())
        } else {
            (
                Basis::full(name, hash)?,
                read_trace(case.traces, name, hash)?,
            )
        };
        inputs[name] = json!(sha256::hex(&bytes));
        let (count, report) = replay(name, basis, &bytes, &grid, &mut stats)
            .with_context(|| format!("diff replay {name}"))?;
        replays[name] = report;
        edits += count;
        if basis == Basis::Exact {
            matched += count;
        }
    }
    let rows = grid
        .iter()
        .zip(stats)
        .map(|(&limits, s)| s.row(limits, edits, matched))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"inputs_sha256":inputs,"pairs":rows,"replays":replays}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_pinned_a2_uses_agent_order() {
        let pins = pinned().unwrap();
        for (name, hash) in pins {
            let basis = Basis::full(name, hash).unwrap();
            if name == "A2.json" {
                assert_eq!(basis.scheme(), IdScheme::AgentAsc);
            } else {
                assert_eq!(basis, Basis::Exact);
                assert_eq!(basis.scheme(), IdScheme::Trace);
            }
        }
        assert!(Basis::full("A2.json", "other").is_err());
        assert_eq!(Basis::full("A1.json", A2_FILE).unwrap(), Basis::Exact);
    }

    #[test]
    fn a_timing_discrepancy_cannot_pass_an_exact_check() {
        let x = "x".repeat(227_352);
        let mut y = x.clone();
        y.replace_range(27_800..27_929, &"y".repeat(129));
        y.replace_range(155_137..155_138, "y");
        let exact = |text: &str| check_end(Basis::Exact, "A1.json", text, &x);
        let a2 = |text: &str| check_end(Basis::A2Timing, "A2.json", text, &x);
        assert_eq!(exact(&x).unwrap()["end_content_match"], true);
        assert!(exact(&y).is_err());
        assert_eq!(
            a2(&y).unwrap(),
            json!({"end_content_match":false,"differing_positions":130,
            "first_diff_index":27_800,"last_diff_index":155_137})
        );
        assert!(a2(&x).is_err());
        assert!(a2(&format!("{y}z")).is_err());
        y.replace_range(27_800..27_801, "x");
        assert!(a2(&y).is_err());
        y.replace_range(27_799..27_800, "y");
        assert!(a2(&y).is_err(), "same count, wrong first differing scalar");
        assert!(check_a2(31_912, 3_210, 3_182, A2_IMAGES).is_ok());
        for (n, s, c, digest) in [
            (31_911, 3_210, 3_182, A2_IMAGES),
            (31_912, 3_209, 3_182, A2_IMAGES),
            (31_912, 3_210, 3_181, A2_IMAGES),
            (31_912, 3_210, 3_182, &sha256::hex(b"different path")),
        ] {
            assert!(check_a2(n, s, c, digest).is_err());
        }
    }

    #[test]
    fn all_edits_and_exact_replays_have_separate_denominators() -> Result<()> {
        let mut p = Pair::default();
        let limits = (16, 100);
        let large = "x".repeat(50);
        for basis in [Basis::Exact, Basis::A2Timing] {
            p.observe(limits, basis, "y", &large)?;
        }
        p.observe(limits, Basis::Exact, "x", "xx")?;
        let row = p.row(limits, 3, 2)?;
        assert_eq!(row["fallbacks"], 2);
        assert_eq!(row["fallback_share"], 2.0 / 3.0);
        assert_eq!(
            row["matched"],
            json!({"edits":2,"fallbacks":1,"fallback_share":0.5})
        );
        assert!(p.row(limits, 4, 2).is_err());
        Ok(())
    }
}
