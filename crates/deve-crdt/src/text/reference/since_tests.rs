//! `EgWalkerText::diff_since` and `diff_since_named` (D93) against three
//! oracles: this module's order restricted to the characters visible in
//! `B` or `C`, a cold trusted replay at `B`, and the same call forced to
//! the empty prefix. Each check runs on three builds of the replica.

use super::*;
use crate::testkit::{
    Rng, TextHistoryConfig, TextUndoConfig, random_delivery_order, text_undo_history,
};
use crate::text::{DiffRun, EgWalkerText, TextReplica};
use crate::{LogCorrupt, ReplayPast};
use deve_model::{ActorId, IntentId, TextOp};
use serde_json::Value;

struct Exact(BTreeSet<OpId>);

impl ReplayPast for Exact {
    fn contains(&mut self, _: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
        Ok(self.0.contains(&candidate))
    }
}

/// One character of the merged order: its identity (`None` where the list
/// does not name it), whether it is visible in `B`, and in `C`.
type Row = (Option<CharId>, bool, bool);

fn ids(runs: impl Iterator<Item = (OpId, u32, u32)>) -> Vec<CharId> {
    runs.flat_map(|(op, o, n)| (o..o + n).map(move |offset| CharId { op, offset }))
        .collect()
}

/// The list's characters, with `C`'s visible characters standing in for
/// `Same` and `New`.
fn expand(list: &[DiffRun], c: &[CharId]) -> Vec<Row> {
    let mut at = 0;
    let mut out = Vec::new();
    for r in list {
        match *r {
            DiffRun::Same { len } | DiffRun::New { len } => {
                assert!(len > 0, "an empty run: {list:?}");
                let b = matches!(r, DiffRun::Same { .. });
                for _ in 0..len {
                    out.push((Some(*c.get(at).expect("a run past C")), b, true));
                    at += 1;
                }
            }
            DiffRun::Lost { first, len } => {
                assert!(len > 0, "an empty run: {list:?}");
                out.extend((0..len).map(|i| {
                    let id = first.map(|f| CharId {
                        op: f.op,
                        offset: f.offset + i,
                    });
                    (id, true, false)
                }));
            }
        }
    }
    assert_eq!(at, c.len(), "the list stops short of C: {list:?}");
    out
}

/// The list's own shape: neighbouring `Same` runs, `New` runs and nameless
/// `Lost` runs are joined, and so are named `Lost` runs that continue.
fn joined(list: &[DiffRun]) -> bool {
    list.windows(2).all(|w| match (w[0], w[1]) {
        (DiffRun::Same { .. }, DiffRun::Same { .. })
        | (DiffRun::New { .. }, DiffRun::New { .. })
        | (DiffRun::Lost { first: None, .. }, DiffRun::Lost { first: None, .. }) => false,
        (
            DiffRun::Lost {
                first: Some(a),
                len,
            },
            DiffRun::Lost { first: Some(b), .. },
        ) => a.op != b.op || a.offset + len != b.offset,
        _ => true,
    })
}

/// The merged order at `heads`, from this module alone.
fn want(reference: &ReferenceText, heads: &Frontier) -> Vec<(CharId, bool, bool)> {
    let (vb, vc) = (reference.version(heads), reference.everything());
    let (ub, uc) = (reference.undo_view(&vb), reference.undo_view(&vc));
    reference
        .order
        .iter()
        .map(|&id| {
            (
                id,
                vb.contains(&id.op) && ub.is_visible(id),
                uc.is_visible(id),
            )
        })
        .filter(|r| r.1 || r.2)
        .collect()
}

/// Whether `got` is `want` with the names `named` asks for.
fn matches(got: &[Row], want: &[(CharId, bool, bool)], named: impl Fn(CharId) -> bool) -> bool {
    got.len() == want.len()
        && got.iter().zip(want).all(|(g, w)| {
            let lost = w.1 && !w.2;
            (g.1, g.2) == (w.1, w.2)
                && if lost && !named(w.0) {
                    g.0.is_none()
                } else {
                    g.0 == Some(w.0)
                }
        })
}

/// `B`'s text from a named list and `C`'s replica, as a command builds it.
fn b_text(list: &[DiffRun], r: &EgWalkerText) -> String {
    let c = r.visible();
    let (mut at, mut text) = (0, String::new());
    for run in list {
        match *run {
            DiffRun::Same { len } => {
                text.extend(c[at..at + len as usize].iter().map(|v| v.value));
                at += len as usize;
            }
            DiffRun::New { len } => at += len as usize,
            DiffRun::Lost { first, len } => {
                let f = first.expect("a named list");
                text.extend(r.text_of(f.op, f.offset, len).expect("a lost run").1);
            }
        }
    }
    text
}

#[derive(Default, Debug)]
struct Tally {
    versions: u64,
    /// `B` neither empty nor `C`.
    proper: u64,
    non_antichain: u64,
    /// The unnamed form's base is above the empty prefix.
    late: u64,
    /// The named form's base is below the unnamed form's.
    lowered: u64,
    /// A nameless `Lost` run.
    nameless: u64,
    /// A nameless `Lost` run beside a named one.
    nameless_beside_named: u64,
    /// A nameless `Lost` run over characters of several inserts.
    nameless_over_inserts: u64,
    /// A slot with characters lost and new.
    lost_and_new: u64,
    /// Negative controls: the unnamed form without the undo check, and the
    /// named form without the bound from deletes, wrong or failing.
    no_undo_check: u64,
    no_delete_bound: u64,
}

/// Every check of one version `heads` on every replica.
fn check_base(
    reference: &ReferenceText,
    replicas: &[&EgWalkerText],
    applied: &[&TextEvent],
    heads: &Frontier,
    t: &mut Tally,
    label: &dyn std::fmt::Debug,
) {
    let want = want(reference, heads);
    let vb = reference.version(heads);
    // The cold trusted replay at B, in delivery order.
    let mut cold = EgWalkerText::new();
    for e in applied.iter().filter(|e| vb.contains(&e.id)) {
        cold.apply_admitted(e, &mut Exact(reference.version(&e.text_parents)))
            .unwrap();
    }
    let cold_ids = ids(cold.visible_runs());
    let want_b: Vec<_> = want.iter().filter(|r| r.1).map(|r| r.0).collect();
    assert_eq!(
        cold_ids, want_b,
        "{label:?}: cold replay against the reference"
    );
    let cold_text = crate::text::to_string(&cold.visible());
    t.versions += 1;
    t.proper += u64::from(!vb.is_empty() && vb.len() != reference.everything().len());
    t.non_antichain += u64::from(heads.iter().any(|x| {
        heads
            .iter()
            .any(|y| x != y && reference.version(&[*y].into()).contains(x))
    }));
    for (n, r) in replicas.iter().enumerate() {
        let c = ids(r.visible_runs());
        assert_eq!(r.visible_len() as usize, c.len());
        let at = |e: &str| format!("{label:?} replica {n} {e} B {heads:?}");
        // The named form: every name, and B's characters and text.
        let named = r
            .diff_since_named(heads)
            .unwrap_or_else(|e| panic!("{}: {e:?}", at("named")));
        let got = expand(&named, &c);
        assert!(matches(&got, &want, |_| true), "{} {named:?}", at("named"));
        assert!(joined(&named), "{} {named:?}", at("named"));
        let b_ids: Vec<_> = got.iter().filter(|g| g.1).map(|g| g.0.unwrap()).collect();
        assert_eq!(b_ids, cold_ids, "{}", at("named B"));
        assert_eq!(b_text(&named, r), cold_text, "{}", at("named B text"));
        // The unnamed form: names exactly at or after its base.
        let base = r.since_base(heads, false).unwrap();
        let k = r.since_prefix_len(base.pos);
        let unnamed = r.diff_since(heads).unwrap();
        let older = |id: CharId| r.since_index(&id.op).unwrap() < k;
        let got_u = expand(&unnamed, &c);
        assert!(
            matches(&got_u, &want, |id| !older(id)),
            "{} {unnamed:?}",
            at("unnamed")
        );
        assert!(joined(&unnamed), "{} {unnamed:?}", at("unnamed"));
        // Forced to the empty prefix: everything named, for both forms.
        for form in [false, true] {
            let forced = r.since_walk(heads, &base.heads, 0, form).unwrap();
            assert_eq!(expand(&forced, &c), got, "{}", at("forced empty"));
        }
        if n == 0 {
            let kn = r.since_prefix_len(r.since_base(heads, true).unwrap().pos);
            assert!(kn <= k);
            t.late += u64::from(k > 0);
            t.lowered += u64::from(kn < k);
            let none = |run: &DiffRun| matches!(run, DiffRun::Lost { first: None, .. });
            let some = |run: &DiffRun| matches!(run, DiffRun::Lost { first: Some(_), .. });
            t.nameless += u64::from(unnamed.iter().any(none));
            t.nameless_beside_named += u64::from(
                unnamed
                    .windows(2)
                    .any(|w| (none(&w[0]) && some(&w[1])) || (some(&w[0]) && none(&w[1]))),
            );
            let mut pos = 0usize;
            for run in &unnamed {
                let len = match *run {
                    DiffRun::Same { len } | DiffRun::Lost { len, .. } | DiffRun::New { len } => {
                        len as usize
                    }
                };
                t.nameless_over_inserts += u64::from(
                    none(run)
                        && want[pos..pos + len]
                            .windows(2)
                            .any(|w| w[0].0.op != w[1].0.op),
                );
                pos += len;
            }
            t.lost_and_new += u64::from(named.windows(2).any(|w| {
                matches!(
                    (w[0], w[1]),
                    (DiffRun::Lost { .. }, DiffRun::New { .. })
                        | (DiffRun::New { .. }, DiffRun::Lost { .. })
                )
            }));
            // Negative controls, through the same walk from a wrong base.
            let latest = r.since_latest(&base.heads);
            let right = |list: Result<Vec<DiffRun>, LogCorrupt>, named: bool| {
                list.is_ok_and(|list| {
                    matches(&expand(&list, &c), &want, |id| {
                        named || r.since_index(&id.op).unwrap() >= r.since_prefix_len(latest)
                    })
                })
            };
            if !r.since_passes(latest) {
                let list = r.since_walk(heads, &base.heads, latest, false);
                t.no_undo_check += u64::from(!right(list, false));
            }
            if kn < k {
                let list = r.since_walk(heads, &base.heads, base.pos, true);
                t.no_delete_bound += u64::from(!right(list, true));
            }
        }
    }
}

/// Versions to compare: empty, `C`, one delivery behind, `C` without one
/// middle op and its future, and random sets of one, two and four heads,
/// which need not be antichains.
fn bases(reference: &ReferenceText, applied: &[&TextEvent], rng: &mut Rng) -> Vec<Frontier> {
    let pick = |rng: &mut Rng| applied[rng.below(applied.len() as u64) as usize].id;
    let maxima = |set: &BTreeSet<OpId>| -> Frontier {
        let mut below = BTreeSet::new();
        for e in applied.iter().filter(|e| set.contains(&e.id)) {
            below.extend(e.text_parents.iter().copied());
        }
        set.iter().filter(|x| !below.contains(x)).copied().collect()
    };
    let all = reference.everything();
    let mut out = vec![Frontier::root(), maxima(&all)];
    let mut behind = all.clone();
    behind.remove(&applied.last().unwrap().id);
    out.push(maxima(&behind));
    let x = pick(rng);
    let rest: BTreeSet<OpId> = applied
        .iter()
        .map(|e| e.id)
        .filter(|&y| !reference.version(&[y].into()).contains(&x))
        .collect();
    out.push(maxima(&rest));
    out.push([pick(rng)].into());
    out.push([pick(rng), pick(rng)].into());
    out.push([pick(rng), pick(rng), pick(rng), pick(rng)].into());
    out
}

fn random_config(rng: &mut Rng) -> TextUndoConfig {
    TextUndoConfig {
        text: TextHistoryConfig {
            replicas: 1 + rng.below(4) as usize,
            steps: 8 + rng.below(34) as usize,
            max_insert: 1 + rng.below(5) as usize,
            max_delete: 1 + rng.below(5) as usize,
            merge_percent: [10, 30, 50, 70, 90][rng.below(5) as usize],
            delete_percent: [20, 35, 50][rng.below(3) as usize],
            ..TextHistoryConfig::default()
        },
        control_percent: [0, 5, 15, 35][rng.below(4) as usize],
        ..TextUndoConfig::default()
    }
}

/// The replica builds every check runs on, and one more that is never
/// asked, to show that asking changes nothing.
struct Builds {
    small: EgWalkerText,
    admitted: EgWalkerText,
    plain: EgWalkerText,
    untouched: EgWalkerText,
}

impl Builds {
    fn new() -> Self {
        Self {
            small: EgWalkerText::with_node_capacity(true, 3),
            admitted: EgWalkerText::new(),
            plain: EgWalkerText::without_optimizations(),
            untouched: EgWalkerText::with_node_capacity(true, 3),
        }
    }

    fn apply(&mut self, e: &TextEvent, past: BTreeSet<OpId>) {
        self.small.apply(e).unwrap();
        self.admitted.apply_admitted(e, &mut Exact(past)).unwrap();
        self.plain.apply(e).unwrap();
        self.untouched.apply(e).unwrap();
    }

    fn asked(&self) -> [&EgWalkerText; 3] {
        [&self.small, &self.admitted, &self.plain]
    }

    fn unchanged(&self) {
        let (a, b) = (&self.small, &self.untouched);
        assert_eq!(a.visible(), b.visible());
        assert_eq!(a.undone(), b.undone());
        assert_eq!(a.control(), b.control());
    }
}

fn run(seeds: std::ops::Range<u64>) -> Tally {
    let mut t = Tally::default();
    for seed in seeds {
        let mut rng = Rng::new(seed * 7919 + 1);
        let config = random_config(&mut rng);
        let events = text_undo_history(&mut rng, &config);
        if events.is_empty() {
            continue;
        }
        let order = random_delivery_order(&events, &mut rng);
        let mut reference = ReferenceText::default();
        let mut builds = Builds::new();
        let mut applied: Vec<&TextEvent> = Vec::new();
        for (step, &i) in order.iter().enumerate() {
            let e = &events[i];
            let past = reference.version(&e.text_parents);
            reference.apply(e).unwrap();
            builds.apply(e, past);
            applied.push(e);
            if step + 1 != order.len() && rng.below(6) != 0 {
                continue;
            }
            for h in bases(&reference, &applied, &mut rng) {
                check_base(
                    &reference,
                    &builds.asked(),
                    &applied,
                    &h,
                    &mut t,
                    &(seed, step),
                );
            }
        }
        builds.unchanged();
    }
    t
}

fn assert_covered(t: &Tally) {
    eprintln!("{t:#?}");
    for (name, n) in [
        ("proper", t.proper),
        ("non_antichain", t.non_antichain),
        ("late", t.late),
        ("lowered", t.lowered),
        ("nameless", t.nameless),
        ("nameless_beside_named", t.nameless_beside_named),
        ("nameless_over_inserts", t.nameless_over_inserts),
        ("lost_and_new", t.lost_and_new),
        ("no_undo_check", t.no_undo_check),
        ("no_delete_bound", t.no_delete_bound),
    ] {
        assert!(n > 0, "no case for {name}: {t:?}");
    }
}

#[test]
fn since_random_histories() {
    assert_covered(&run(1..121));
}

#[test]
#[ignore = "heavy: 3,000 random histories; run in release"]
fn since_random_histories_heavy() {
    assert_covered(&run(1000..4000));
}

/// Kinds, lengths and order from every critical prefix inside `B` that
/// passes (B2), on every build, with a name exactly at or after that
/// prefix; a prefix that fails (B2) gives a wrong list or an error.
fn every_admissible_base(seeds: std::ops::Range<u64>) {
    // Pairs of a version and an admissible base; versions with more than
    // two; bases failing (B2); those wrong or failing.
    let (mut pairs, mut many, mut failing, mut caught) = (0u64, 0u64, 0u64, 0u64);
    for seed in seeds {
        let mut rng = Rng::new(seed * 104_729 + 5);
        let config = random_config(&mut rng);
        let events = text_undo_history(&mut rng, &config);
        if events.is_empty() {
            continue;
        }
        let order = random_delivery_order(&events, &mut rng);
        let mut reference = ReferenceText::default();
        let mut builds = Builds::new();
        let mut applied: Vec<&TextEvent> = Vec::new();
        for (step, &i) in order.iter().enumerate() {
            let e = &events[i];
            let past = reference.version(&e.text_parents);
            reference.apply(e).unwrap();
            builds.apply(e, past);
            applied.push(e);
            if step + 1 != order.len() && rng.below(8) != 0 {
                continue;
            }
            for h in bases(&reference, &applied, &mut rng) {
                let want = want(&reference, &h);
                for r in builds.asked() {
                    let c = ids(r.visible_runs());
                    let base = r.since_base(&h, false).unwrap();
                    let latest = r.since_latest(&base.heads);
                    let mut admissible = 0;
                    for pos in 0..=latest {
                        let k = r.since_prefix_len(pos);
                        let named = |id: CharId| r.since_index(&id.op).unwrap() >= k;
                        let list = r.since_walk(&h, &base.heads, pos, false);
                        if r.since_passes(pos) {
                            let list = list.unwrap();
                            assert!(
                                matches(&expand(&list, &c), &want, named),
                                "{seed} {step} k {k} B {h:?} {list:?}"
                            );
                            admissible += 1;
                        } else {
                            failing += 1;
                            caught += u64::from(
                                !list.is_ok_and(|list| matches(&expand(&list, &c), &want, named)),
                            );
                        }
                    }
                    assert!(base.pos <= latest && r.since_passes(base.pos));
                    pairs += admissible;
                    many += u64::from(admissible > 2);
                }
            }
        }
        builds.unchanged();
    }
    eprintln!("every: pairs {pairs}, many {many}, failing {failing}, caught {caught}");
    assert!(pairs > 0 && many > 0 && caught > 0);
}

#[test]
fn since_every_admissible_base() {
    every_admissible_base(1..61);
}

#[test]
#[ignore = "heavy: 1,500 random histories from every base; run in release"]
fn since_every_admissible_base_heavy() {
    every_admissible_base(1000..2500);
}

fn ev(id: u64, parents: &[u64], op: TextOp) -> TextEvent {
    TextEvent {
        id: OpId::from_u64(id),
        author: ActorId::from_u64(1),
        intent: IntentId::from_u64(id),
        text_parents: parents.iter().copied().map(OpId::from_u64).collect(),
        auth_deps: Frontier::root(),
        op,
    }
}

fn insert(id: u64, parents: &[u64], pos: u32, text: &str) -> TextEvent {
    ev(
        id,
        parents,
        TextOp::Insert {
            pos,
            text: text.into(),
        },
    )
}

fn delete(id: u64, parents: &[u64], pos: u32, len: u32) -> TextEvent {
    ev(id, parents, TextOp::Delete { pos, len })
}

fn undo(id: u64, parents: &[u64], target: u64) -> TextEvent {
    ev(
        id,
        parents,
        TextOp::Undo {
            target: IntentKey {
                author: ActorId::from_u64(1),
                intent: IntentId::from_u64(target),
            },
        },
    )
}

fn redo(id: u64, parent: u64, target: u64) -> TextEvent {
    ev(
        id,
        &[parent],
        TextOp::Revert {
            targets: vec![OpId::from_u64(target)],
        },
    )
}

fn heads(ids: &[u64]) -> Frontier {
    ids.iter().copied().map(OpId::from_u64).collect()
}

/// Applies `events` in order to the reference and every build, then runs
/// every check at each version of `bases`.
fn history(events: &[TextEvent], versions: &[&[u64]]) -> Builds {
    let mut reference = ReferenceText::default();
    let mut builds = Builds::new();
    for e in events {
        let past = reference.version(&e.text_parents);
        reference.apply(e).unwrap();
        builds.apply(e, past);
    }
    let applied: Vec<&TextEvent> = events.iter().collect();
    let mut t = Tally::default();
    for v in versions {
        check_base(&reference, &builds.asked(), &applied, &heads(v), &mut t, v);
    }
    builds.unchanged();
    builds
}

fn chain(n: u64) -> Vec<TextEvent> {
    (1..=n)
        .map(|i| {
            let parents: Vec<u64> = if i == 1 { vec![] } else { vec![i - 1] };
            insert(i, &parents, (i - 1) as u32, "x")
        })
        .collect()
}

/// A critical base late in the history, and undo and redo of an insert
/// and of a delete: every prefix of two delivery orders, from every base
/// `bases` picks, on every build.
#[test]
fn since_late_critical_base() {
    let events = [
        insert(1, &[], 0, "abc"),
        delete(2, &[1], 1, 1),
        insert(3, &[2], 1, "X"),
        insert(4, &[2], 2, "Y"),
        undo(5, &[3, 4], 2),
        redo(6, 5, 5),
        undo(7, &[6], 3),
        redo(8, 7, 7),
        insert(9, &[8], 0, "Z"),
    ];
    let mut probe = EgWalkerText::new();
    for e in &events[..4] {
        probe.apply(e).unwrap();
    }
    assert_eq!(probe.internal_base(), Some(2));
    let mut t = Tally::default();
    let mut rng = Rng::new(17);
    for order in [[0, 1, 2, 3, 4, 5, 6, 7, 8], [0, 1, 3, 2, 4, 5, 6, 7, 8]] {
        let mut reference = ReferenceText::default();
        let mut builds = Builds::new();
        let mut applied: Vec<&TextEvent> = Vec::new();
        for (step, i) in order.into_iter().enumerate() {
            let e = &events[i];
            let past = reference.version(&e.text_parents);
            reference.apply(e).unwrap();
            builds.apply(e, past);
            applied.push(e);
            for h in bases(&reference, &applied, &mut rng) {
                let label = (order, step);
                check_base(&reference, &builds.asked(), &applied, &h, &mut t, &label);
            }
        }
        builds.unchanged();
    }
    assert!(t.late > 0 && t.lost_and_new > 0, "{t:?}");
}

/// The list follows runs, not characters (D70): between two visible
/// characters, `n - 2` deleted since `B` and a new one in their middle
/// list as three runs, whatever `n`.
#[test]
fn since_lists_runs_not_characters() {
    for n in [9, 1_000_001] {
        let mut replica = EgWalkerText::new();
        replica
            .apply(&insert(1, &[], 0, &"a".repeat(n as usize)))
            .unwrap();
        replica.apply(&insert(2, &[1], n / 2, "X")).unwrap();
        replica.apply(&delete(3, &[1], 1, n - 2)).unwrap();
        let lost = |offset, len| DiffRun::Lost {
            first: Some(CharId {
                op: OpId::from_u64(1),
                offset,
            }),
            len,
        };
        let want = [
            DiffRun::Same { len: 1 },
            lost(1, n / 2 - 1),
            DiffRun::New { len: 1 },
            lost(n / 2, n - 1 - n / 2),
            DiffRun::Same { len: 1 },
        ];
        let b = heads(&[1]);
        assert_eq!(replica.diff_since_named(&b).unwrap(), want, "{n}");
        let list = replica.diff_since(&b).unwrap();
        assert_eq!(list.len(), want.len(), "{n}: {list:?}");
    }
}

/// The histories the README lists, each checked by every oracle.
#[test]
fn since_histories() {
    // B = C, and B empty.
    let b = history(&[insert(1, &[], 0, "abc")], &[&[1], &[]]);
    assert_eq!(
        b.small.diff_since(&heads(&[1])).unwrap(),
        [DiffRun::Same { len: 3 }]
    );
    assert_eq!(
        b.small.diff_since(&heads(&[])).unwrap(),
        [DiffRun::New { len: 3 }]
    );
    // Two deletes of one character, one in B and one in C \ B.
    history(
        &[
            insert(1, &[], 0, "abc"),
            delete(2, &[1], 1, 1),
            delete(3, &[1], 1, 1),
        ],
        &[&[1, 2], &[1, 3], &[1], &[2, 3]],
    );
    // An undo, a redo and a revert in B and in C \ B.
    history(
        &[
            insert(1, &[], 0, "abc"),
            delete(2, &[1], 1, 1),
            undo(3, &[2], 2),
            insert(4, &[3], 0, "x"),
            undo(5, &[4], 4),
            ev(
                6,
                &[5],
                TextOp::Revert {
                    targets: vec![OpId::from_u64(5)],
                },
            ),
            insert(7, &[6], 0, "q"),
        ],
        // `[6]` holds the revert in B, the others leave it in C \ B.
        &[&[2], &[3], &[4], &[5], &[6], &[1], &[2, 4]],
    );
    // `C` without one middle op, and heads that are not reduced.
    history(
        &[
            insert(1, &[], 0, "ab"),
            insert(2, &[1], 1, "x"),
            insert(3, &[1], 2, "y"),
            delete(4, &[2, 3], 0, 2),
            insert(5, &[4], 0, "z"),
        ],
        &[&[1, 3], &[1, 2, 3], &[2, 3, 5], &[1, 4]],
    );
    // A B that never was a server state: the client types on its own op
    // while the server merges the other client's edits.
    history(
        &[
            insert(1, &[], 0, "abcd"),
            insert(2, &[1], 0, "h"),
            insert(3, &[1], 4, "a"),
            insert(4, &[2, 3], 0, "h"),
            insert(5, &[3], 5, "a"),
        ],
        &[&[3], &[5], &[1, 5]],
    );
    // A delete of a character older than the latest critical prefix.
    let mut events = chain(40);
    events.push(delete(41, &[40], 10, 1));
    events.push(insert(42, &[41], 0, "y"));
    history(&events, &[&[40], &[41], &[39]]);
}

/// `w` counts, not times (D68): deleting one old character makes the named
/// form start from that character's insert, the unnamed form from the
/// latest critical prefix.
#[test]
fn since_counts_one_old_delete() {
    let n = 2000;
    let mut events = chain(n);
    events.push(delete(n + 1, &[n], 1000, 1));
    let b = history(&events, &[&[n]]);
    let h = heads(&[n]);
    for r in b.asked() {
        let w =
            |named| r.since_applied() - r.since_prefix_len(r.since_base(&h, named).unwrap().pos);
        assert_eq!((w(false), w(true)), (1, 1001));
        let lost = |first| DiffRun::Lost { first, len: 1 };
        let same = |len| DiffRun::Same { len };
        assert_eq!(
            r.diff_since(&h).unwrap(),
            [same(1000), lost(None), same(999)]
        );
        let named = Some(CharId {
            op: OpId::from_u64(1001),
            offset: 0,
        });
        assert_eq!(
            r.diff_since_named(&h).unwrap(),
            [same(1000), lost(named), same(999)]
        );
    }
    // One appended op: one event for both forms.
    let mut events = chain(n);
    events.push(insert(n + 1, &[n], n as u32, "y"));
    let b = history(&events, &[&[n]]);
    for named in [false, true] {
        let r = &b.small;
        let pos = r.since_base(&heads(&[n]), named).unwrap().pos;
        assert_eq!(r.since_applied() - r.since_prefix_len(pos), 1);
    }
}

#[test]
fn since_unknown_head_names_it() {
    let mut r = EgWalkerText::new();
    r.apply(&insert(1, &[], 0, "ab")).unwrap();
    let h = heads(&[1, 9]);
    for e in [r.diff_since(&h), r.diff_since_named(&h)] {
        let e = e.unwrap_err();
        assert_eq!(
            (e.event, e.reason),
            (OpId::from_u64(9), "text since: head not applied")
        );
    }
    assert_eq!(
        EgWalkerText::new().diff_since(&Frontier::root()).unwrap(),
        []
    );
}

#[test]
// Reversed ranges are among the inputs under test.
#[allow(clippy::reversed_empty_ranges)]
fn visible_runs_in_ranges() {
    let mut r = EgWalkerText::with_node_capacity(true, 3);
    r.apply(&insert(1, &[], 0, "abcdef")).unwrap();
    r.apply(&insert(2, &[1], 3, "XY")).unwrap();
    r.apply(&delete(3, &[2], 1, 1)).unwrap();
    r.apply(&insert(4, &[3], 0, "zz")).unwrap();
    let all: Vec<_> = r.visible_runs().collect();
    let len = r.visible_len();
    assert_eq!(len, 9);
    assert_eq!(r.visible_runs_in(0..len).collect::<Vec<_>>(), all);
    for range in [0..u32::MAX, u32::MAX..u32::MAX, u32::MAX..0] {
        let want = if range.start == 0 {
            all.clone()
        } else {
            vec![]
        };
        assert_eq!(
            r.visible_runs_in(range.clone()).collect::<Vec<_>>(),
            want,
            "{range:?}"
        );
    }
    let empty = EgWalkerText::with_node_capacity(true, 3);
    assert_eq!(empty.visible_len(), 0);
    for range in [
        0..0,
        0..1,
        1..0,
        0..u32::MAX,
        u32::MAX..u32::MAX,
        u32::MAX..0,
    ] {
        assert_eq!(empty.visible_runs_in(range.clone()).count(), 0, "{range:?}");
    }
    let c = ids(r.visible_runs());
    for lo in 0..=len + 1 {
        for hi in 0..=len + 1 {
            let got = ids(r.visible_runs_in(lo..hi));
            let (a, b) = (lo.min(len) as usize, hi.min(len) as usize);
            assert_eq!(got, c[a.min(b)..b], "{lo}..{hi}");
        }
    }
}

fn fixture_id(vectors: &Value, label: &str) -> OpId {
    let hex = vectors["fixtures"][format!("p5 item6: op {label}")]
        .as_str()
        .unwrap();
    assert_eq!(hex.len(), 64);
    OpId(std::array::from_fn(|i| {
        u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()
    }))
}

/// The six vectors of owner item 6, X2 included: the list's order and
/// visibility are each vector's full order without the characters hidden
/// in both versions.
#[test]
fn since_owner_item6_vectors() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../../../docs/research/2026-12-15-p5-vectors/vectors_item6.json"
    ))
    .unwrap();
    let mut n = 0;
    for case in vectors["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let (base_text, mut events) = match name {
            "I6-1-X2" => (
                "abcde",
                vec![delete(4, &[1], 2, 1), insert(2, &[1], 2, "X")],
            ),
            "I6-2-C0" => ("abcde", vec![delete(4, &[1], 2, 1)]),
            "I6-3-mirror" => (
                "abcde",
                vec![delete(4, &[1], 2, 1), insert(2, &[1], 3, "X")],
            ),
            "I6-4-undo-restored-aX" => (
                "aXb",
                vec![
                    delete(4, &[1], 1, 1),
                    delete(5, &[1], 2, 1),
                    undo(6, &[4, 5], 4),
                ],
            ),
            "I6-5-two-splices-one-slot" => (
                "abcdef",
                vec![
                    delete(4, &[1], 3, 2),
                    delete(5, &[4], 1, 2),
                    insert(2, &[1], 4, "X"),
                    insert(3, &[1], 3, "Y"),
                ],
            ),
            "I6-6-hunks-sharing-anchors" => {
                ("abc", vec![delete(4, &[1], 1, 1), insert(2, &[1], 2, "X")])
            }
            _ => panic!("unexpected item 6 vector {name}"),
        };
        events.insert(0, insert(1, &[], 0, base_text));
        let t = fixture_id(&vectors, &format!("t (Insert '{base_text}')"));
        let x = fixture_id(
            &vectors,
            if name == "I6-1-X2" {
                "x (Insert 'X' between b and c)"
            } else {
                "x (Insert 'X')"
            },
        );
        let y = fixture_id(&vectors, "y (Insert 'Y')");
        let replace_id = |id| match id {
            id if id == OpId::from_u64(1) => t,
            id if id == OpId::from_u64(2) => x,
            id if id == OpId::from_u64(3) => y,
            id => id,
        };
        for e in &mut events {
            e.id = replace_id(e.id);
            e.text_parents = e.text_parents.iter().copied().map(replace_id).collect();
        }
        let mut replica = EgWalkerText::new();
        for event in &events {
            replica.apply(event).unwrap();
        }
        assert_eq!(
            crate::text::to_string(&replica.visible()),
            case["C"].as_str().unwrap(),
            "{name}"
        );
        // Case 4's base already lacks X: its head is the delete.
        let h: Frontier = if name.starts_with("I6-4") {
            [OpId::from_u64(4)].into()
        } else {
            [t].into()
        };
        let c = ids(replica.visible_runs());
        let want: Vec<(CharId, bool, bool)> = case["full_order"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                let op = match e[0].as_str().unwrap() {
                    "t" => t,
                    "x" => x,
                    _ => y,
                };
                let offset = u32::try_from(e[1].as_u64().unwrap()).unwrap();
                (
                    CharId { op, offset },
                    e[3].as_bool().unwrap(),
                    e[4].as_bool().unwrap(),
                )
            })
            .filter(|r| r.1 || r.2)
            .collect();
        let named = replica.diff_since_named(&h).unwrap();
        assert!(
            matches(&expand(&named, &c), &want, |_| true),
            "{name} {named:?}"
        );
        let unnamed = replica.diff_since(&h).unwrap();
        let k = replica.since_prefix_len(replica.since_base(&h, false).unwrap().pos);
        let older = |id: CharId| replica.since_index(&id.op).unwrap() < k;
        assert!(
            matches(&expand(&unnamed, &c), &want, |id| !older(id)),
            "{name} {unnamed:?}"
        );
        n += 1;
    }
    assert_eq!(n, 6);
}

/// Vector I6-5: a `New` inside a run that `B` holds whole splits the list's
/// `Lost`, so a caller that writes a detail joins neighbours again.
#[test]
fn since_split_lost_run() {
    let events = [
        insert(1, &[], 0, "abcdef"),
        delete(4, &[1], 3, 2),
        delete(5, &[4], 1, 2),
        insert(2, &[1], 4, "X"),
        insert(3, &[1], 3, "Y"),
    ];
    let b = history(&events, &[&[1]]);
    let lost = |offset, len| DiffRun::Lost {
        first: Some(CharId {
            op: OpId::from_u64(1),
            offset,
        }),
        len,
    };
    let list = b.small.diff_since_named(&heads(&[1])).unwrap();
    assert_eq!(
        list,
        [
            DiffRun::Same { len: 1 },
            lost(1, 2),
            DiffRun::New { len: 1 },
            lost(3, 1),
            DiffRun::New { len: 1 },
            lost(4, 1),
            DiffRun::Same { len: 1 },
        ]
    );
}
