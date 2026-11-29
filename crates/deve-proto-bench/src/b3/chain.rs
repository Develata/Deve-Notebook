//! Measurement 1: a `Revert` chain with a typed edit between links.
//!
//! **Construction** (`revert_chain_cost` in `deve-crdt`'s
//! `tests/text_egwalker.rs`, interleaved case). Author A types `x` (op 1,
//! intent `(A, 1)`). Link 1 is `c₁ = Undo((A, 1))` with parent `{x}`. For
//! `j = 2..=L`, author B types `y` at position 0 (op `2j - 1`, its own
//! intent), then link `j` is `cⱼ = Revert([cⱼ₋₁])` (op `2j`), whose parent
//! is that edit: each control op is based on the current frontier. `L`
//! counts the control ops, so a chain of length `L` has `L - 1` edits.
//!
//! **Why it costs Θ(L³)** (kernel module docs, "Complexity", "`Revert`
//! chains"; U2 review, finding 4). Each link leaves a single head, so its
//! internal state is retained; the edit after it is a fast-path primary op
//! (its parent is the whole graph), which drops the retained state. Link
//! `j` therefore finds no state and rebuilds. Its reach is `{x}`, so its
//! `low` is 0 and the only admissible base is the empty version: the
//! rebuild replays the whole history so far (`Θ(j)` events), and replaying
//! link `i` toggles every earlier link (`Θ(i)` edges). That is `Θ(j²)`
//! edges for link `j`, `Θ(L²)` replayed events and `Θ(L³)` edges in all.
//! The measurement asserts the path: every edit has a `fast_path` delta of
//! 1 and every link a `rebuilds` delta of 1.
//!
//! **Parity** (spec §2): `cⱼ` is effective iff no effective `Revert` lists
//! it; only `cⱼ₊₁` lists it, so `c_L` is effective and effectiveness
//! alternates down the chain: `cⱼ` is effective iff `L - j` is even. `x` is
//! undone iff `c₁` is effective, that is iff `L` is odd; an even `L` leaves
//! it redone. The `y`s all go to position 0, ahead of `x`, so the final
//! text is `y` repeated `L - 1` times, followed by `x` iff `L` is even.

use super::{StatsDelta, loglog_slope, median, timed_apply};
use crate::stats::{Percentiles, percentiles};
use anyhow::{Context, Result, ensure};
use deve_crdt::text::{EgWalkerText, TextReplica, to_string};
use deve_crdt::{ControlState, UndoneOp};
use deve_model::{ActorId, Frontier, IntentId, IntentKey, OpId, TextEvent, TextOp};
use serde::{Deserialize, Serialize};

/// Author of `x` and of the control ops.
pub const AUTHOR_A: ActorId = ActorId::from_u64(1);
/// Author of the typed edits.
pub const AUTHOR_B: ActorId = ActorId::from_u64(2);
/// The intent `x` belongs to.
pub const X_INTENT: IntentId = IntentId::from_u64(1);
/// Intents of the control ops are `CONTROL_INTENT_BASE + op`, apart from
/// every primary op's.
const CONTROL_INTENT_BASE: u64 = 1 << 40;

/// The op ID of `x`.
pub fn x_id() -> OpId {
    OpId::from_u64(1)
}

/// The op ID of link `j` (`1 ≤ j ≤ L`).
pub fn link_id(j: u32) -> OpId {
    OpId::from_u64(2 * u64::from(j))
}

/// What an event of the chain is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// `x`, the typed character the chain undoes and redoes.
    Target,
    /// A typed edit between two links.
    Edit,
    /// Link 1, the `Undo`.
    Undo,
    /// Links 2 and later, each a `Revert` of the previous link.
    Revert,
}

fn event(id: u64, author: ActorId, intent: IntentId, parent: Option<u64>, op: TextOp) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author,
        intent,
        text_parents: parent.map_or_else(Frontier::root, |p| Frontier::from([OpId::from_u64(p)])),
        auth_deps: Frontier::root(),
        op,
    }
}

/// The chain of length `l ≥ 1`, in application order (module docs).
pub fn events(l: u32) -> Vec<(Role, TextEvent)> {
    assert!(l >= 1, "a chain has at least its Undo");
    let target = IntentKey {
        author: AUTHOR_A,
        intent: X_INTENT,
    };
    let ctl = |id: u64| IntentId::from_u64(CONTROL_INTENT_BASE + id);
    let mut out = vec![
        (
            Role::Target,
            event(
                1,
                AUTHOR_A,
                X_INTENT,
                None,
                TextOp::Insert {
                    pos: 0,
                    text: "x".to_string(),
                },
            ),
        ),
        (
            Role::Undo,
            event(2, AUTHOR_A, ctl(2), Some(1), TextOp::Undo { target }),
        ),
    ];
    for j in 2..=u64::from(l) {
        let (edit, link) = (2 * j - 1, 2 * j);
        out.push((
            Role::Edit,
            event(
                edit,
                AUTHOR_B,
                IntentId::from_u64(edit),
                Some(edit - 1),
                TextOp::Insert {
                    pos: 0,
                    text: "y".to_string(),
                },
            ),
        ));
        out.push((
            Role::Revert,
            event(
                link,
                AUTHOR_A,
                ctl(link),
                Some(edit),
                TextOp::Revert {
                    targets: vec![OpId::from_u64(link - 2)],
                },
            ),
        ));
    }
    out
}

/// The expected outputs after a chain of length `l` (module docs,
/// "Parity"): the text, `undone()`, and `control()` sorted by ID.
pub fn expected(l: u32) -> (String, Vec<UndoneOp>, Vec<ControlState>) {
    let mut text = "y".repeat(l as usize - 1);
    let undone = if !l.is_multiple_of(2) {
        vec![UndoneOp {
            op: x_id(),
            covered_by: vec![link_id(1)],
        }]
    } else {
        text.push('x');
        Vec::new()
    };
    let control = (1..=l)
        .map(|j| ControlState {
            id: link_id(j),
            author: AUTHOR_A,
            effective_on: if (l - j).is_multiple_of(2) {
                vec![x_id()]
            } else {
                Vec::new()
            },
        })
        .collect();
    (text, undone, control)
}

/// Checks a replica that applied [`events`]`(l)` against [`expected`].
pub fn check_parity<R: TextReplica>(r: &R, l: u32) -> Result<()> {
    let (text, undone, control) = expected(l);
    let got_text = to_string(&r.visible());
    ensure!(
        got_text == text,
        "L = {l}: text {got_text:?}, expected {text:?}"
    );
    let got_undone = r.undone();
    ensure!(got_undone == undone, "L = {l}: undone {got_undone:?}");
    let mut got_control = r.control();
    got_control.sort_by_key(|c| c.id);
    ensure!(got_control == control, "L = {l}: control {got_control:?}");
    Ok(())
}

/// The deterministic counters of one link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkStats {
    /// The link's number, `1..=L`.
    pub j: u32,
    /// `undo` for link 1, `revert` after.
    pub role: Role,
    /// Stats delta of its apply.
    pub stats: StatsDelta,
}

/// One chain length.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChainLength {
    /// `L`, the number of control ops.
    pub l: u32,
    /// `link_ns[rep][j - 1]`: the apply time of link `j` in each fresh
    /// replay.
    pub link_ns: Vec<Vec<u64>>,
    /// `edit_ns[rep][j - 2]`: the apply time of the edit before link `j`.
    pub edit_ns: Vec<Vec<u64>>,
    /// Sum of `link_ns[rep]`, per rep.
    pub total_link_ns: Vec<u64>,
    /// Lower median of `total_link_ns`: the statistic the fit uses.
    pub total_link_ns_median: u64,
    /// Percentiles of every link sample of every rep.
    pub link_summary: Percentiles,
    /// Per link; identical in every rep (asserted).
    pub links: Vec<LinkStats>,
    /// Sum of `links[..].stats`.
    pub chain_stats: StatsDelta,
    /// The final text.
    pub final_text: String,
    /// Whether `x` is visible at the end (iff `L` is even).
    pub x_visible: bool,
}

/// Fitted log-log exponents over the chain lengths.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChainFit {
    /// What is fitted against what.
    pub method: String,
    /// The expectation from the B3 review.
    pub expected: String,
    /// Exponent of `total_link_ns_median` against `L`, all lengths.
    pub time_exponent_all: Option<f64>,
    /// The same over the lengths `L ≥ 32` only (the asymptotic end).
    pub time_exponent_l_ge_32: Option<f64>,
    /// Exponent of the chain's `control_edges` against `L`.
    pub control_edges_exponent: Option<f64>,
    /// Exponent of the chain's `replayed` against `L`.
    pub replayed_exponent: Option<f64>,
}

/// Measurement 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChainMeasurement {
    /// The construction, in words.
    pub construction: String,
    /// What is asserted on every run.
    pub assertions: Vec<String>,
    /// Fresh replays per length.
    pub reps: usize,
    /// One entry per length.
    pub runs: Vec<ChainLength>,
    /// The fits.
    pub fit: ChainFit,
}

/// One fresh replay of a chain.
struct Rep {
    link_ns: Vec<u64>,
    edit_ns: Vec<u64>,
    links: Vec<LinkStats>,
    final_text: String,
}

/// One fresh replay of the chain of length `l`: link and edit times, and
/// the per-link stats. Checks the path (module docs) and the parity.
fn replay_once(l: u32) -> Result<Rep> {
    let evs = events(l);
    let mut r = EgWalkerText::new();
    let (mut link_ns, mut edit_ns, mut links) = (Vec::new(), Vec::new(), Vec::new());
    let mut j = 0;
    for (role, e) in &evs {
        let (ns, d) = timed_apply(&mut r, e).with_context(|| format!("L = {l}: {role:?}"))?;
        match role {
            Role::Target => {}
            Role::Edit => {
                ensure!(
                    d.fast_path == 1 && d.rebuilds == 0,
                    "L = {l}: the edit before link {} did not take the fast path: {d:?}",
                    j + 1
                );
                edit_ns.push(ns);
            }
            Role::Undo | Role::Revert => {
                j += 1;
                ensure!(
                    d.rebuilds == 1 && d.replayed >= 1,
                    "L = {l}: link {j} did not rebuild: {d:?}"
                );
                link_ns.push(ns);
                links.push(LinkStats {
                    j,
                    role: *role,
                    stats: d,
                });
            }
        }
    }
    check_parity(&r, l)?;
    Ok(Rep {
        link_ns,
        edit_ns,
        links,
        final_text: to_string(&r.visible()),
    })
}

/// Measures every length in `lengths`, `reps ≥ 1` fresh replays each.
pub fn measure(lengths: &[u32], reps: usize) -> Result<ChainMeasurement> {
    ensure!(reps >= 1, "at least one rep");
    let mut runs = Vec::with_capacity(lengths.len());
    for &l in lengths {
        let mut all = Vec::with_capacity(reps);
        for _ in 0..reps {
            all.push(replay_once(l)?);
        }
        let links = all[0].links.clone();
        ensure!(
            all.iter().all(|a| a.links == links),
            "L = {l}: the stats differ between reps"
        );
        let final_text = all[0].final_text.clone();
        let mut chain_stats = StatsDelta::default();
        for s in &links {
            chain_stats.add(&s.stats);
        }
        let link_ns: Vec<Vec<u64>> = all.iter().map(|a| a.link_ns.clone()).collect();
        let edit_ns: Vec<Vec<u64>> = all.iter().map(|a| a.edit_ns.clone()).collect();
        let total_link_ns: Vec<u64> = link_ns.iter().map(|v| v.iter().sum()).collect();
        let flat: Vec<u64> = link_ns.iter().flatten().copied().collect();
        runs.push(ChainLength {
            l,
            total_link_ns_median: median(&total_link_ns).context("no reps")?,
            link_summary: percentiles(&flat).context("no links")?,
            link_ns,
            edit_ns,
            total_link_ns,
            links,
            chain_stats,
            x_visible: final_text.ends_with('x'),
            final_text,
        });
    }
    let pts = |f: &dyn Fn(&ChainLength) -> u64, min_l: u32| -> Vec<(f64, f64)> {
        runs.iter()
            .filter(|r| r.l >= min_l)
            .map(|r| (f64::from(r.l), f(r) as f64))
            .collect()
    };
    let fit = ChainFit {
        method: "least-squares slope of ln(y) against ln(L); y = total_link_ns_median (lower median over reps of the summed link apply times), chain_stats.control_edges, chain_stats.replayed".to_string(),
        expected: "B3 U2 review, finding 4: Θ(L²) replayed events and Θ(L³) control edges, so Θ(L³) time asymptotically".to_string(),
        time_exponent_all: loglog_slope(&pts(&|r| r.total_link_ns_median, 0)),
        time_exponent_l_ge_32: loglog_slope(&pts(&|r| r.total_link_ns_median, 32)),
        control_edges_exponent: loglog_slope(&pts(&|r| r.chain_stats.control_edges, 0)),
        replayed_exponent: loglog_slope(&pts(&|r| r.chain_stats.replayed, 0)),
    };
    Ok(ChainMeasurement {
        construction: "x by A (intent (A,1)); c1 = Undo((A,1)) on {x}; for j = 2..=L: B inserts y at 0 on the head, then cj = Revert([c(j-1)]) on that edit. L counts the control ops.".to_string(),
        assertions: vec![
            "every edit: fast_path delta 1, rebuilds 0".to_string(),
            "every link: rebuilds delta 1, replayed >= 1".to_string(),
            "per-link stats identical across reps".to_string(),
            "final text = y^(L-1) followed by x iff L even; undone() and control() as spec §2 gives (cj effective iff L-j even)".to_string(),
        ],
        reps,
        runs,
        fit,
    })
}
