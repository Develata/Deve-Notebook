//! Which rules of `closing.rs` stop the ops that P8(b) reports, and what
//! else they stop.
//!
//! The rules are asked about ops that need no `ADOPT` today, so the designs
//! here are those without the uncover rule. An op is *unseen* iff P8(b) fails
//! on it and no approver signed for the content in another way. A rule is
//! *exact* within the bounds iff it names the unseen ops and no other.

use adoption_model::closing::{
    frees_a_skipped_move, shows_unapproved, uncovers, uncovers_a_place, undoes_a_delete,
};
use adoption_model::commands::{E, P};
use adoption_model::judge::History;
use adoption_model::op::{Dag, Ix, Set};
use adoption_model::properties::{ASKED, BETWEEN, SHOWN, shows_unseen};
use adoption_model::review::Design;
use adoption_model::rights::Caps;
use adoption_model::search::{Budget, EVERYTHING, FREED, SEEDS, Search, Seed, Step};
use adoption_model::trace::{Deps, Ids, Trace};
use std::collections::BTreeMap;

const NOTHING: Budget = Budget {
    agent: 0,
    withdraw: 0,
    person: 0,
    undo: 0,
    decline: 0,
    adopt: 0,
    restore: 0,
    undo_one: 0,
    redo: 0,
    redo_one: 0,
    undo_own: 0,
    decline_control: 0,
};

/// One adoption, with everything that an undo right alone can do afterwards.
const ONE_ADOPTION: Budget = Budget {
    agent: 1,
    decline: 1,
    adopt: 1,
    undo: 1,
    undo_one: 1,
    redo: 1,
    restore: 1,
    ..NOTHING
};

/// The undos of the agent's intents one by one, and a redo of one of them.
const ONE_BY_ONE: Budget = Budget {
    agent: 1,
    adopt: 1,
    undo_one: 2,
    redo_one: 1,
    ..NOTHING
};

/// Two adoptions, and declines restored between them.
const TWO_ADOPTIONS: Budget = Budget {
    agent: 1,
    decline: 1,
    adopt: 2,
    restore: 1,
    undo_one: 1,
    ..NOTHING
};

/// Decline, adopt, undo the agent, restore, redo.
const RESTORE_UNDER_UNDO: Budget = Budget {
    decline: 1,
    adopt: 1,
    undo: 1,
    restore: 1,
    redo: 1,
    ..NOTHING
};

fn without_the_rule() -> impl Iterator<Item = Design> {
    let has_it = |d: &Design| *d == Design::C1Guarded;
    Design::CANDIDATES.into_iter().filter(move |d| !has_it(d))
}

type Rule = fn(&History, Ix) -> bool;

/// Ops that need no `ADOPT`, by what P8(b) says of them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Unseen,
    /// Restored by an approver under an undo.
    Asked,
    /// Shown between two ops of an approver's command.
    Between,
    /// `MAIN` had shown it before.
    Shown,
    Fine,
}

fn kind(t: &Trace, design: Design, o: Ix) -> Kind {
    let causes = shows_unseen(t, design, o);
    let other = |c: &String| [ASKED, BETWEEN, SHOWN].iter().any(|end| c.ends_with(end));
    match causes.first() {
        None => Kind::Fine,
        _ if !causes.iter().all(other) => Kind::Unseen,
        Some(c) if c.ends_with(ASKED) => Kind::Asked,
        Some(c) if c.ends_with(BETWEEN) => Kind::Between,
        Some(_) => Kind::Shown,
    }
}

/// Per command: the ops of each kind, and those of them that the rule names.
#[derive(Default, Debug)]
struct Count(BTreeMap<(&'static str, String), [usize; 2]>);

impl Count {
    /// Named and not named by the rule, over the commands that `of` picks.
    fn of(&self, kind: Kind, of: impl Fn(&str) -> bool) -> [usize; 2] {
        let kind = format!("{kind:?}");
        let counts = self.0.iter().filter(|((c, k), _)| *k == kind && of(c));
        counts.fold([0, 0], |[a, b], (_, [x, y])| [a + x, b + y])
    }

    fn all(&self, kind: Kind) -> [usize; 2] {
        self.of(kind, |_| true)
    }
}

fn count(design: Design, seed: &Seed, budget: Budget, n: usize, rule: Rule) -> Count {
    let mut found = Count::default();
    let mut t = seed.trace(design, Deps::Full, Ids::Scripted);
    let held: [Set; 2] = [t.h.all(); 2];
    let mut visit = |t: &mut Trace, steps: &[Step]| {
        let last = steps.last().expect("a step");
        let plain = last.new.filter(|o| !t.h.needs(o).covers(Caps::ADOPT));
        for o in plain.iter() {
            let key = (last.command.name(), format!("{:?}", kind(t, design, o)));
            let is_named = rule(&t.h, o);
            found.0.entry(key).or_default()[usize::from(!is_named)] += 1;
        }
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
    search.reduced(&mut t, &mut Vec::new(), held, budget, n);
    println!("{design:?}, {}, n = {n}: {found:?}", seed.name);
    found
}

fn is_exact(found: &Count) {
    let [_, missed] = found.all(Kind::Unseen);
    let others = [Kind::Asked, Kind::Between, Kind::Shown, Kind::Fine];
    let others = others.map(|k| found.all(k)[0]);
    assert_eq!((missed, others), (0, [0; 4]), "{found:?}");
}

/// The uncover rule, on every text seed and every design without it.
#[test]
fn the_uncover_rule_is_exact_on_text() {
    for design in without_the_rule() {
        for seed in SEEDS.iter().filter(|s| s.dag != Dag::Tree) {
            let found = count(design, seed, ONE_ADOPTION, 3, uncovers);
            is_exact(&found);
            // Only a delete of the whole base leaves the agent nothing of
            // its own to delete later. In C3 the copy of the insert comes
            // before the copy of the delete, so the approver's own command
            // showed the text in between, and the rule names nothing.
            let gap = if design == Design::C3 {
                found.all(Kind::Between)[1]
            } else {
                found.all(Kind::Unseen)[0]
            };
            assert_eq!(gap == 0, seed.name == "one delete of two parts");
        }
    }
    for budget in [ONE_BY_ONE, TWO_ADOPTIONS] {
        let found = count(Design::C1Ranges, &SEEDS[0], budget, 5, uncovers);
        is_exact(&found);
        assert!(found.all(Kind::Unseen)[0] > 0);
    }
}

/// The rule in its first wording speaks of `Undo` only. Whoever undoes the
/// insert, then the delete, and cancels the first undo, passes it. And it
/// stops the undo of a delete although the text was adopted before without
/// it.
#[test]
fn a_rule_for_undos_alone_is_not_exact() {
    let found = count(Design::C1Ranges, &SEEDS[0], ONE_BY_ONE, 5, undoes_a_delete);
    let [named, missed] = found.of(Kind::Unseen, |c| c == "redo one undo");
    assert!(named == 0 && missed > 0, "{found:?}");
    let found = count(
        Design::C1Ranges,
        &SEEDS[0],
        TWO_ADOPTIONS,
        4,
        undoes_a_delete,
    );
    assert_eq!(found.all(Kind::Unseen)[1], 0);
    assert!(found.all(Kind::Fine)[0] > 0, "{found:?}");
}

/// `MAIN` shows `1` although no op showed it (`FREED`). Whoever edits there
/// may take back their own edits, and undo what they see. Asked only what ops
/// with `ADOPT` showed, the rule refused the undo of one's own `Delete` of
/// `1`.
#[test]
fn nobody_is_kept_from_undoing_their_own_edit() {
    let runs = [
        (Design::C1Ranges, Deps::Full, 3),
        (Design::C1Guarded, Deps::Full, 3),
        (Design::C1Guarded, Deps::Minimal, 2),
    ];
    for (design, deps, n) in runs {
        let mut t = FREED.trace(design, deps, Ids::Scripted);
        let held: [Set; 2] = [t.h.all(); 2];
        let mut own = [0, 0];
        let mut visit = |t: &mut Trace, steps: &[Step]| {
            let last = steps.last().expect("a step");
            if last.command.name() == "undo own edit" {
                for o in last.new.iter() {
                    assert_ne!(kind(t, design, o), Kind::Unseen);
                    own[usize::from(kind(t, design, o) == Kind::Shown)] += 1;
                }
            }
        };
        let mut search = Search {
            design,
            dag: FREED.dag,
            editor: E,
            cap: 1_000_000,
            histories: 0,
            refused: BTreeMap::new(),
            visit: &mut visit,
        };
        let budget = Budget {
            undo_own: 1,
            ..EVERYTHING
        };
        search.reduced(&mut t, &mut Vec::new(), held, budget, n);
        let refused = search.refused.keys().map(|(command, _)| *command);
        assert!(refused.clone().all(|c| c != "undo own edit"), "{design:?}");
        println!(
            "{design:?}, {deps:?}: {} histories, {own:?}",
            search.histories
        );
        assert!(own[1] > 0);
    }
}

/// The other gap: the agent is undone, a declined part is restored under the
/// undo, and the redo shows it. An approver signed that restore in every such
/// history, so in C1 the uncover rule leaves it alone. (In C2 the decline is
/// a `Delete` and the restore undoes it, so there the rule does name it.)
/// Without the deletes in its first condition the rule stops these redos
/// too, and here nothing else. In C3 the restore is a new copy, which the undo does not cover, so
/// it shows the part itself.
#[test]
fn what_a_redo_shows_was_asked_for() {
    for design in without_the_rule() {
        let count = |rule| count(design, &SEEDS[0], RESTORE_UNDER_UNDO, 5, rule);
        let shorter = count(shows_unapproved);
        assert_eq!(shorter.all(Kind::Unseen), [0, 0]);
        let [named, missed] = shorter.all(Kind::Asked);
        assert_eq!((named == 0, missed), (design == Design::C3, 0));
        assert_eq!(shorter.all(Kind::Fine)[0], 0);
        if matches!(design, Design::C1 | Design::C1Ranges) {
            let found = count(uncovers);
            is_exact(&found);
            let [named, missed] = found.all(Kind::Asked);
            assert!(named == 0 && missed > 0, "{found:?}");
        }
    }
    let found = count(
        Design::C1Ranges,
        &SEEDS[0],
        TWO_ADOPTIONS,
        5,
        shows_unapproved,
    );
    is_exact(&found);
}

/// The uncover rule for places misses what no later move of the node hides:
/// a move that closed a cycle and takes effect when another node's move is
/// undone. That already happens in "undo the agent", whose first `Undo` an
/// undo right must be able to sign.
#[test]
fn the_rule_for_places_does_not_close_the_gap() {
    for design in without_the_rule().filter(|d| *d != Design::C3) {
        for seed in SEEDS.iter().filter(|s| s.dag == Dag::Tree) {
            let count = |rule| count(design, seed, ONE_ADOPTION, 3, rule);
            let places = count(uncovers_a_place);
            let [named, missed] = places.all(Kind::Unseen);
            assert!(named > 0 && missed > 0);
            let [named, missed] = places.of(Kind::Unseen, |c| c == "undo agent");
            assert!(named == 0 && missed > 0);
            let either = count(|h, o| uncovers_a_place(h, o) || frees_a_skipped_move(h, o));
            assert_eq!(either.all(Kind::Unseen)[1], 0);
        }
    }
}
