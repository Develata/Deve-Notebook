//! Atomic controls in the study, including their review boundary. No
//! change to the production protocol or to the previous study's judge.

#[path = "grouped/fork_cases.rs"]
mod fork_cases;
mod grouped;
mod kernels;
#[path = "grouped/review_cases.rs"]
mod review_cases;
#[path = "grouped/start_cases.rs"]
mod start_cases;

use adoption_model::commands::{AGENT, P, Q};
use adoption_model::judge::Reject;
use adoption_model::op::{Branch, Dag, Key, Kind, MAIN, Piece, Set};
use adoption_model::rights::Caps;
use adoption_model::scenarios::{delete, insert};
use grouped::replay::Replica;
use grouped::{Pin, Refusal, Study, key};

const DOC: Dag = Dag::Text(None);
const B: Branch = Branch(1);
const OWN: Caps = Caps::UNDO_OWN;
const ANY: Caps = Caps::UNDO_ANY;
const ADOPT: Caps = Caps::ADOPT;
const ALL: Caps = Caps::ALL;

fn one(s: &mut Study, at: Pin, who: Key, kind: Kind) -> Pin {
    s.write(at, who, ALL, vec![(DOC, kind)]).unwrap()
}

fn string(s: &Study, at: Pin) -> String {
    s.h.string(&s.h.visible(at.data, DOC))
}

fn only(set: Set) -> usize {
    assert_eq!(set.len(), 1);
    set.iter().next().unwrap()
}

/// All deletes read the same proposal insert. Distinct keys of the
/// same author keep the D176 hand-correction rule out of this example.
fn deleted(n: u32) -> (Study, Pin, Vec<Key>) {
    let mut s = Study::new();
    let origin = s.tip();
    let x = one(&mut s, origin.fork(B), key(AGENT, 0), insert(0, "字"));
    let mut pin = x;
    let mut keys = vec![];
    for j in 1..=n {
        keys.push(key(AGENT, j));
        let d = one(&mut s, x, key(AGENT, j), delete(0, 1));
        pin.data |= d.data;
        pin.known |= d.known;
    }
    let main = s.join(origin, pin, key(P, 0), ADOPT).unwrap();
    assert_eq!(string(&s, main), "");
    (s, main, keys)
}

#[test]
fn no_partial_write_for_a_malformed_target_or_a_broken_cut() {
    let (mut s, base, keys) = deleted(2);
    let mut rows = s.undo(base, &keys);
    rows.push((
        DOC,
        Kind::Revert {
            targets: Set::one(0),
        },
    ));
    assert_eq!(
        s.write(base, key(P, 1), ALL, rows),
        Err(Refusal::Judge(Reject::InvalidRevert))
    );
    assert_eq!(s.tip(), base);
    let u = s.write(base, key(P, 2), ALL, s.undo(base, &keys)).unwrap();
    let i = only(s.slots(u.data - base.data, keys[0]));
    let half = Pin {
        data: base.data.with(i),
        known: base.known.with(i),
        line: MAIN,
    };
    assert_eq!(
        s.write(half, key(P, 3), ALL, s.cancel(Set::one(i))),
        Err(Refusal::BrokenCut)
    );
    assert_eq!(s.tip(), u);
}

#[test]
fn all_partial_redos_over_two_docs_and_a_previously_skipped_move() {
    use adoption_model::op::Node;
    let mut s = Study::new();
    s.documents = Set::one(2);
    let mut at = s.tip();
    let create = |name: &str| Kind::Move {
        child: None,
        parent: Node::Root,
        name: name.into(),
    };
    for name in ["A", "B", "notes"] {
        at = s
            .write(at, key(Q, 0), ALL, vec![(Dag::Tree, create(name))])
            .unwrap();
    }
    let (a, b) = (Node::Of(0), Node::Of(1));
    let doc = Dag::Text(Some(2));
    let agent = key(AGENT, 1);
    let human = key(P, 1);
    let place = |child, parent, name: &str| Kind::Move {
        child: Some(child),
        parent,
        name: name.into(),
    };
    for (who, dag, kind) in [
        (agent, DOC, insert(0, "仍")),
        (agent, doc, insert(0, "🧪")),
        (agent, Dag::Tree, place(a, b, "A")),
        (human, DOC, insert(1, "成立")),
        (human, doc, insert(1, "附录")),
        (human, Dag::Tree, place(b, a, "B")),
    ] {
        at = s.write(at, who, ALL, vec![(dag, kind)]).unwrap();
    }
    let original = s.h.shown(at.data);
    assert_eq!(original.tree[&a].parent, b);
    assert_eq!(original.tree[&b].parent, Node::Root);
    let u = s
        .write(at, key(P, 2), ANY, s.undo(at, &[agent, human]))
        .unwrap();
    let slots = u.data - at.data;
    assert_eq!(slots.len(), 6);
    // Individual DAGs can be locally closed even if the selected user
    // version omits an earlier complete step in a different DAG.
    let incomplete = s.h.in_dag(at.data, DOC);
    assert!(s.whole(incomplete));
    assert_eq!(s.h.replay_closure(incomplete), incomplete);
    assert!(!s.closed_data(incomplete));
    assert_eq!(s.slots(slots, agent).len(), 3);
    assert_eq!(s.slots(slots, human).len(), 3);
    let mut live = Replica::default();
    assert!(live.publish(&s, at.data, true));
    for subset in 1..63 {
        let fragment = slots.filter(|i| (1 << (i - at.data.len())) & subset != 0);
        assert!(!live.publish(&s, at.data | fragment, false));
        live.check(&s, at.data);
    }
    assert!(live.publish(&s, u.data, false));
    assert_eq!(string(&s, u), "");
    assert!(s.h.visible(u.data, doc).is_empty());

    // All 64 subsets for the explicit history action. The two shortcut
    // choices each name the three slots of one complete user step.
    for subset in 0..64 {
        let mut t = s.clone();
        let chosen = slots.filter(|i| (1 << (i - at.data.len())) & subset != 0);
        let pin = if chosen.is_empty() {
            u
        } else {
            t.write(u, key(P, 3), ANY, t.cancel(chosen)).unwrap()
        };
        let mut current = live.clone();
        assert!(current.publish(&t, pin.data, true));
        Replica::verify(&t, pin.data);
        if chosen == t.slots(slots, human) {
            assert_eq!(string(&t, pin), "成立");
            assert_eq!(t.h.string(&t.h.visible(pin.data, doc)), "附录");
            assert_eq!(t.h.tree(pin.data)[&b].parent, a, "cycle no longer present");
            assert_eq!(t.h.placed_by(pin.data, b), Some(8));
        }
        let rest = slots - chosen;
        let end = if rest.is_empty() {
            pin
        } else {
            t.write(pin, key(P, 4), ANY, t.cancel(rest)).unwrap()
        };
        assert!(current.publish(&t, end.data, false));
        assert_eq!(t.h.shown(end.data), original);
        assert_eq!(t.h.state(end.data).undone, Set::EMPTY);
    }
}

#[test]
fn one_named_redo_is_not_all_the_controls_of_one_intent() {
    let mut s = Study::new();
    let empty = s.tip();
    let k = key(AGENT, 0);
    let base = one(&mut s, empty, k, insert(0, "x"));
    let u = s.write(base, key(P, 1), ANY, s.undo(base, &[k])).unwrap();
    let v = s.write(base, key(Q, 1), ANY, s.undo(base, &[k])).unwrap();
    let both = s.main(u.known | v.known);
    let mine = s.slots(u.data - base.data, k);
    let one_left = s.write(both, key(P, 2), ANY, s.cancel(mine)).unwrap();
    assert_eq!(string(&s, one_left), "");
    assert_eq!(
        s.h.state(one_left.data).effective & both.data,
        v.data - base.data
    );
    Replica::verify(&s, one_left.data);
}

#[test]
fn d96_partial_adoption_preserves_original_identities_on_group_redo() {
    let mut s = Study::new();
    let origin = s.tip();
    let base = one(&mut s, origin, key(P, 0), insert(0, "ab"));
    let agent = key(AGENT, 1);
    let human = key(P, 1);
    let proposal = one(&mut s, base.fork(B), agent, insert(2, "1122"));
    let pieces = vec![Piece { op: 1, k: 0 }, Piece { op: 1, k: 1 }];
    let declined = one(&mut s, proposal, key(Q, 2), Kind::Decline { pieces });
    let partial = s.join(base, declined, key(P, 2), ADOPT).unwrap();
    assert_eq!(string(&s, partial), "ab22");
    let del = one(&mut s, partial, human, delete(2, 1));
    let change = one(&mut s, del, human, insert(2, "3"));
    assert_eq!(string(&s, change), "ab32");
    let refusal = declined.data - proposal.data;
    let merged = s
        .write(change, key(P, 3), ANY.and(ADOPT), s.cancel(refusal))
        .unwrap();
    assert_eq!(string(&s, merged), "ab3112");
    let group = s
        .write(merged, key(P, 4), ANY, s.undo(merged, &[agent, human]))
        .unwrap();
    let slots = group.data - merged.data;
    assert_eq!(string(&s, group), "ab");
    let keep = s
        .write(group, key(P, 5), OWN, s.cancel(s.slots(slots, human)))
        .unwrap();
    assert_eq!(string(&s, keep), "ab3");
    assert_eq!(
        s.h.visible(keep.data, DOC).last().unwrap().op,
        only(change.data - del.data)
    );
    let all = s
        .write(keep, key(P, 6), ANY, s.cancel(s.slots(slots, agent)))
        .unwrap();
    assert_eq!(s.h.shown(merged.data), s.h.shown(all.data));
    // Decline of two offsets cannot be fed to either unmodified v1 kernel.
}

#[test]
fn last_free_slot_is_not_a_license_to_publish_half_a_group() {
    let mut s = Study::new();
    let empty = s.tip();
    let x = key(P, 0);
    let y = key(P, 1);
    let base = one(&mut s, empty, x, insert(0, "x"));
    let mut pin = one(&mut s, base, y, insert(1, "y"));
    for i in 2..63 {
        pin = s.write(pin, key(P, i), OWN, s.undo(pin, &[x])).unwrap();
    }
    assert_eq!(
        s.write(pin, key(P, 63), OWN, s.undo(pin, &[x, y])),
        Err(Refusal::Full)
    );
    assert_eq!(s.tip(), pin);
    assert_eq!(string(&s, pin), "y");
    let end = s.write(pin, key(P, 64), OWN, s.undo(pin, &[y])).unwrap();
    assert_eq!(string(&s, end), "");
    Replica::verify(&s, end.data);
}
