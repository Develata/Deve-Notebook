//! Which rules of `closing.rs` stop the ops that P8(b) reports, and what
//! else they stop.
//!
//! An op is *unseen* iff P8(b) fails on it. A rule *closes* the gap within
//! the bounds iff it asks `ADOPT` for every unseen op, and it is *exact* iff
//! it asks for no other.

use adoption_model::closing::{redoes, redoes_more, uncovers_place, uncovers_text};
use adoption_model::judge::History;
use adoption_model::op::{Dag, Ix, Set};
use adoption_model::properties::shows_unseen;
use adoption_model::review::Design;
use adoption_model::rights::Caps;
use adoption_model::search::{Budget, SEEDS, Search, Seed, Step};
use adoption_model::story::story;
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
};

type Rule = fn(&History, Ix) -> bool;

const RULES: [(&str, Rule); 4] = [
    ("uncovers text", uncovers_text),
    ("uncovers a place", uncovers_place),
    ("redoes", redoes),
    ("redoes more", redoes_more),
];

/// Ops that need no `ADOPT` today: how many are unseen, and per rule how
/// many it stops. With an example of an unseen op that no rule stops.
#[derive(Default, Debug)]
struct Count {
    ops: usize,
    unseen: usize,
    /// Per command: unseen ops that no rule stops.
    missed: BTreeMap<&'static str, (usize, String)>,
    /// Per rule and command: stopped ops that are unseen, and that are not.
    stopped: BTreeMap<(&'static str, &'static str), [usize; 2]>,
}

fn count(design: Design, seed: &Seed, budget: Budget, n: usize) -> Count {
    let mut found = Count::default();
    let mut t = seed.trace(design, Deps::Full, Ids::Scripted);
    let held: [Set; 2] = [t.h.all(); 2];
    let mut visit = |t: &mut Trace, steps: &[Step]| {
        let last = steps.last().expect("a step");
        let name = last.command.name();
        for o in last
            .new
            .filter(|o| !t.h.needs(o).covers(Caps::ADOPT))
            .iter()
        {
            let unseen = shows_unseen(t, design, o);
            found.ops += 1;
            found.unseen += usize::from(unseen);
            for (rule, stops) in RULES {
                if stops(&t.h, o) {
                    let count = found.stopped.entry((rule, name)).or_default();
                    count[usize::from(!unseen)] += 1;
                }
            }
            if unseen && RULES.iter().all(|(_, stops)| !stops(&t.h, o)) {
                let example = || (0, format!("{o} in {:#?}", story(t)));
                found.missed.entry(name).or_insert_with(example).0 += 1;
            }
        }
    };
    let mut search = Search {
        design,
        dag: seed.dag,
        cap: 10_000_000,
        histories: 0,
        refused: BTreeMap::new(),
        visit: &mut visit,
    };
    search.reduced(&mut t, &mut Vec::new(), held, budget, n);
    println!("{design:?}, {}, n = {n}: {found:#?}", seed.name);
    found
}

/// Adoptions, with everything that an undo right alone can do afterwards.
const UNDOS: Budget = Budget {
    agent: 1,
    decline: 1,
    adopt: 1,
    undo: 1,
    undo_one: 1,
    redo: 1,
    restore: 1,
    ..NOTHING
};

/// Decline, adopt, undo the agent, restore, redo.
const REDO: Budget = Budget {
    agent: 0,
    undo_one: 0,
    ..UNDOS
};

/// Unseen ops that `rule` stops, and other ops that it stops, in `command`
/// or in every command.
fn stopped(found: &Count, rule: &str, command: Option<&str>) -> [usize; 2] {
    let of_rule = |((r, c), _): &(&(&str, &str), &[usize; 2])| {
        *r == rule && command.is_none_or(|command| command == *c)
    };
    let counts = found.stopped.iter().filter(of_rule);
    counts.fold([0, 0], |[a, b], (_, [x, y])| [a + x, b + y])
}

/// In a text, an undo right alone shows unseen content by undoing the
/// agent's own delete, and `uncovers_text` stops exactly that.
#[test]
fn a_rule_for_undos_is_exact_on_text() {
    for design in Design::CANDIDATES {
        for seed in SEEDS.iter().filter(|s| s.dag != Dag::Tree) {
            let found = count(design, seed, UNDOS, 3);
            assert!(found.missed.is_empty(), "{:#?}", found.missed);
            let stops = stopped(&found, "uncovers text", None);
            assert_eq!(stops, [found.unseen, 0], "{design:?}, {}", seed.name);
            // Only a delete of the whole base leaves the agent nothing of
            // its own to delete later.
            assert_eq!(found.unseen == 0, seed.name == "one delete of two parts");
        }
    }
}

/// The other gap: the agent is undone, a declined part is restored under the
/// undo, and the redo shows it. In C3 the restore is a new copy, which the
/// undo does not cover, so the restore itself shows the part.
#[test]
fn a_rule_for_redos_closes_the_gap_on_text() {
    for design in Design::CANDIDATES {
        let found = count(design, &SEEDS[0], REDO, 5);
        assert!(found.missed.is_empty(), "{:#?}", found.missed);
        assert_eq!(found.unseen == 0, design == Design::C3);
        let [unseen, others] = stopped(&found, "redoes more", None);
        assert_eq!(unseen, found.unseen);
        let [_, every_other_redo] = stopped(&found, "redoes", None);
        assert!(others < every_other_redo / 10);
    }
}

/// In a tree, no rule here works. `uncovers_place` also refuses the first
/// `Undo` of "undo the agent", because the agent's other intents still
/// stand. And it misses a move that was skipped as a cycle and takes effect
/// when another node's move is undone.
#[test]
fn no_rule_works_on_trees() {
    for design in Design::CANDIDATES.into_iter().filter(|d| *d != Design::C3) {
        for seed in SEEDS.iter().filter(|s| s.dag == Dag::Tree) {
            let found = count(design, seed, UNDOS, 3);
            assert!(found.missed.contains_key("undo agent"));
            let [_, refused] = stopped(&found, "uncovers a place", Some("undo agent"));
            assert!(refused > 0);
        }
    }
}
