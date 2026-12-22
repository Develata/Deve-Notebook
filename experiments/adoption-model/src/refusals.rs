//! Does `Decline` need to name control ops? A reviewer can refuse the agent's
//! `Undo` or `Revert` by a v1 `Revert` on the proposal. This compares the two
//! forms over a search: the format as it is now, and the one it had before
//! (`Fault::DeclinesOfControlOps`).

use crate::commands::{AGENT, P};
use crate::judge::Fault;
use crate::op::{MAIN, Set};
use crate::properties::causes_new;
use crate::review::Design;
use crate::scenarios::B;
use crate::search::{Budget, EVERYTHING, SEEDS, Search, Seed, Step};
use crate::trace::{Deps, Ids, Trace};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

pub const FORMS: [Option<Fault>; 2] = [None, Some(Fault::DeclinesOfControlOps)];

/// Everything that the two forms must agree on, at every version that the
/// last command made possible: what `MAIN` and the proposal show, the undo
/// state, the rights that each op needs, status, approvers and disputes of
/// every piece of the agent, and the failures with their causes.
fn digest(t: &mut Trace, design: Design, steps: &[Step]) -> u64 {
    let mut hash = DefaultHasher::new();
    let new = steps.last().expect("a step").new;
    format!("{steps:?}").hash(&mut hash);
    for v in t.versions().into_iter().filter(|v| v.meets(new)) {
        for branch in [MAIN, B] {
            let view = t.h.view(v, branch);
            format!("{:?}{:?}", t.h.shown(view), t.h.state(view)).hash(&mut hash);
        }
        let review = t.review(design);
        for i in v.filter(|i| t.h.op(i).author == AGENT).iter() {
            for p in review.pieces(i) {
                let facts = (review.status(p, v), review.approvers(p, v));
                format!("{facts:?}{}", review.disputed(p, v)).hash(&mut hash);
            }
        }
    }
    for i in new.iter() {
        t.h.needs(i).0.hash(&mut hash);
    }
    for (property, cause) in causes_new(t, design, new).into_keys() {
        (property.name(), cause).hash(&mut hash);
    }
    hash.finish()
}

/// What a comparison looked at. It leaves out the histories in which a *merge
/// in full* comes after the refusal of a control op.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Count {
    /// Histories compared, and of them those that refuse a control op.
    pub compared: usize,
    pub refusing: usize,
    /// Left out.
    pub merging: usize,
}

/// The digests of the histories without a *merge in full* after a refusal, in
/// the order of the search.
fn histories(design: Design, seed: &Seed, n: usize, fault: Option<Fault>) -> (Vec<u64>, Count) {
    let mut t = seed.trace(design, Deps::Full, Ids::Scripted);
    t.h.swap_fault(fault);
    let held: [Set; 2] = [t.h.all(); 2];
    let (mut found, mut count) = (Vec::new(), Count::default());
    let mut visit = |t: &mut Trace, steps: &[Step]| {
        let mut names = steps.iter().map(|s| s.command.name());
        let is_refusing = names.any(|name| name == "decline a control op");
        let is_merging = is_refusing && names.any(|name| name == "merge");
        if is_merging {
            count.merging += 1;
            return;
        }
        count.compared += 1;
        count.refusing += usize::from(is_refusing);
        found.push(digest(t, design, steps));
    };
    let mut search = Search {
        design,
        dag: seed.dag,
        editor: P,
        cap: 1_000_000,
        histories: 0,
        refused: BTreeMap::new(),
        visit: &mut visit,
    };
    let budget = Budget {
        person: 0,
        decline_control: 2,
        ..EVERYTHING
    };
    search.reduced(&mut t, &mut Vec::new(), held, budget, n);
    (found, count)
}

/// Panics unless both forms agree.
pub fn compare(design: Design, seed: &Seed, n: usize) -> Count {
    let [(now, count), (before, _)] = FORMS.map(|fault| histories(design, seed, n, fault));
    assert!(now == before, "{design:?}, {}, n = {n}", seed.name);
    count
}

/// Every seed at `n = 3` in C1r and C1ru, and one at `n = 4` in C1ru.
pub fn runs() -> impl Iterator<Item = (Design, &'static Seed, usize)> {
    let designs = [Design::C1Ranges, Design::C1Guarded];
    let small = designs
        .into_iter()
        .flat_map(|d| SEEDS.iter().map(move |s| (d, s, 3)));
    small.chain([(Design::C1Guarded, &SEEDS[1], 4)])
}

/// `results/control-refusals.md`.
pub fn text() -> String {
    let mut out = HEAD.to_owned();
    let mut sum = Count::default();
    for (design, seed, n) in runs() {
        let c = compare(design, seed, n);
        out += &format!(
            "| {} | {} | {n} | {} | {} | {} |\n",
            design.name(),
            seed.name,
            c.compared,
            c.refusing,
            c.merging
        );
        sum.compared += c.compared;
        sum.refusing += c.refusing;
        sum.merging += c.merging;
    }
    out += &format!(
        "| | **sum** | | {} | {} | {} |\n",
        sum.compared, sum.refusing, sum.merging
    );
    out
}

const HEAD: &str = "\
# Refusing a control op: `Decline` against v1 `Revert`

Generated by `cargo run --release --bin report -- refusals`. It fails if the two forms differ in a history that it compares.

**What is compared,** at every version: what `MAIN` and the proposal show, the undo state, the rights that each op needs, status, approvers and disputes of every piece of the agent, and the failures with their causes. **Left out:** histories in which a *merge in full* comes after the refusal. There the forms differ (DESIGN.md §8, `tests/control_refusals.rs`).

| Design | Seed | `n` | Histories that agree | of these, with a refused control op | Left out |
|---|---|---:|---:|---:|---:|
";
