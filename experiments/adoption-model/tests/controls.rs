//! The negative controls: r1 and r2 must fail as recorded
//! (`docs/research/2026-11-23-b5-r1-codex-review.md`,
//! `docs/research/2026-11-24-b5-r2-codex-review.md`, `docs/work/adoption.md`).
//! If one does not, the model is wrong.
//!
//! The list of failing properties is exact. A failure that no review
//! recorded is listed with its cause.

mod kernels;

use adoption_model::commands::{AGENT, D, P, Q, adopt, merge_in_full};
use adoption_model::judge::Reject;
use adoption_model::op::{Actor, Adopts, Branch, Dag, Kind, MAIN, Node, Receipt, Set};
use adoption_model::properties::Property::{self, *};
use adoption_model::properties::{check, check_all};
use adoption_model::review::{Design, Piece, Status};
use adoption_model::rights::Caps;
use adoption_model::scenarios::*;
use adoption_model::trace::{Deps, Draft, Ids, Purpose, Role, Trace};
use deve_crdt::text::{EgWalkerText, TextReplica};
use deve_crdt::tree::{MoveTree, TreeReplica};
use kernels::{same_text, same_tree, text_event, tree_event};
use std::collections::{BTreeMap, BTreeSet};

/// The most ops that one history may deliver to the kernels.
const DELIVERIES: usize = 200_000;

/// Exactly the properties `expected` fail, at some version, and `MAIN`
/// equals the kernels in every delivery order.
#[track_caller]
fn fails(name: &str, t: &mut Trace, setting: Setting, expected: &[&[Property]]) {
    let delivered = every_delivery_agrees(t);
    let versions = t.versions().len();
    println!("{name}, {setting:?}: {versions} versions, {delivered} deliveries");
    let found = check_all(t, setting.design);
    let failing: BTreeSet<Property> = found.keys().copied().collect();
    let expected: BTreeSet<Property> = expected.iter().copied().flatten().copied().collect();
    assert_eq!(failing, expected, "{name}, {setting:?}: {found:#?}");
}

/// What minimal dependencies add for r1. Its receipt does not name the
/// `MAIN` heads that the reviewer read, so a peer can have the receipt
/// without the person's edit that it was signed over. The same holds for
/// r2, but no recorded history shows it.
fn if_minimal(setting: Setting, found: &'static [Property]) -> &'static [Property] {
    match setting.deps {
        Deps::Full => &[],
        Deps::Minimal => found,
    }
}

// ---- P1(b): convergence, against the v1 kernels ----

#[derive(Clone, Default)]
struct Replica {
    arrived: Set,
    /// What `MAIN` shows, applied to one kernel per graph.
    text: BTreeMap<Dag, EgWalkerText>,
    tree: MoveTree,
}

/// In every causal delivery order: after each op, the kernels that got the
/// ops as `MAIN` came to show them equal the definition at that version.
fn every_delivery_agrees(t: &Trace) -> usize {
    let mut budget = DELIVERIES;
    deliver(t, &Replica::default(), &mut budget);
    DELIVERIES - budget
}

fn deliver(t: &Trace, at: &Replica, budget: &mut usize) {
    let h = &t.h;
    let ready = |&i: &usize| !at.arrived.has(i) && h.past(i).within(at.arrived);
    for i in h.all().iter().filter(ready) {
        *budget = budget.checked_sub(1).expect("too many delivery orders");
        let mut next = at.clone();
        next.arrived = at.arrived.with(i);
        let view = h.view(next.arrived, MAIN);
        for o in (view - h.view(at.arrived, MAIN)).iter() {
            match h.op(o).dag {
                Dag::Tree => {
                    let event = tree_event(h, h.op(o));
                    next.tree.apply(&event).expect("a replayable view");
                }
                dag => {
                    let event = text_event(h, h.op(o));
                    let doc = next.text.entry(dag).or_default();
                    doc.apply(&event).expect("a replayable view");
                }
            }
        }
        for (&dag, doc) in &next.text {
            same_text(h, h.in_dag(view, dag), dag, doc);
        }
        same_tree(h, h.in_dag(view, Dag::Tree), &next.tree);
        deliver(t, &next, budget);
    }
}

// ---- r1 (`bd9c99359`) ----

/// The r1 column of r2's walk, and "undoing the agent leaves its text".
#[test]
fn r1_leaves_the_agents_text_and_orders_by_chance() {
    for s in Setting::all(Design::R1) {
        let mut scene = spike_4(s, Edit::End).expect("r1 can run spike 4");
        let by_chance = match s.ids {
            Ids::Rising => "ab1123",
            Ids::Falling => "ab2311",
        };
        assert_eq!(scene.texts, ["ab22", "ab23", by_chance, "ab23"], "{s:?}");
        let (order, unseen): (&[Property], &[Property]) = match s.ids {
            Ids::Rising => (&[], &[P7Signed]),
            // Here `11` comes right after the character that the person
            // changed, so the unseen edit also breaks the adopted text.
            Ids::Falling => (&[P9ProposalOrder], &[P7Signed, P7Interference]),
        };
        let expected = [
            &[P4Base, P4Later][..],
            order,
            // r1 review, item 14: a peer can get the generated op before
            // the receipt that says where it comes from.
            &[P8Unseen],
            if_minimal(s, unseen),
        ];
        fails("spike 4", &mut scene.t, s, &expected);
    }
}

/// r1 blocker 6: the source of a rewrite can be adopted again later.
#[test]
fn r1_shows_a_part_and_its_rewrite() {
    for s in Setting::all(Design::R1) {
        let mut scene = r1_mixed(s).expect("the receipts are valid");
        let both = match s.ids {
            Ids::Rising => "hello big world there",
            Ids::Falling => "hello big there world",
        };
        // Undoing the agent does not reach the rewrite.
        let texts = ["hello big there", both, "hello there"];
        assert_eq!(scene.texts, texts, "{s:?}");
        let expected = [P2Once, P4Base, P4Later, P8Unseen];
        fails("mixed", &mut scene.t, s, &[&expected]);
    }
}

// ---- r2 (`ffba41f8a`) ----

/// r2 passes spike 4 on one device. It fails at one kind of version only:
/// a peer has the decline and not its receipt (item 5).
#[test]
fn r2_passes_spike_4_except_at_a_sync_prefix() {
    for s in Setting::all(Design::R2) {
        // "A person's edit at a paragraph start": the 3 ends up before the
        // restored paragraph.
        let walks = [
            (Edit::End, ["ab22", "ab23", "ab1123", "ab3"]),
            (Edit::Start, ["ab22", "ab32", "ab3112", "ab3"]),
        ];
        for (edit, texts) in walks {
            let mut scene = spike_4(s, edit).expect("r2 can run spike 4");
            assert_eq!(scene.texts, texts, "{s:?}");
            fails("spike 4", &mut scene.t, s, &[&[P6Merge]]);
            let t = &mut scene.t;
            for v in t.versions() {
                let declined = v.iter().any(|i| t.role(i) == Role::Review);
                let prefix = declined && t.h.receipts(v).is_empty();
                let failed = !check(t, s.design, v).is_empty();
                assert_eq!(failed, prefix, "at {v:?}, {s:?}");
            }
        }
    }
}

/// The original author and the approver are distinguishable in spike 4.
#[test]
fn r2_keeps_authors_and_approvers_apart() {
    for s in Setting::all(Design::R2) {
        let scene = spike_4(s, Edit::End).expect("r2 can run spike 4");
        let t = &scene.t;
        // Before the last step, which is the undo.
        let v = t.h.all() - t.undos_of_agent()[0].1;
        let chars = t.h.visible(t.h.view(v, MAIN), DOC);
        let authors: Vec<Actor> = chars.iter().map(|&c| t.h.author(c)).collect();
        assert_eq!(authors[2..], [AGENT, AGENT, AGENT, P]);
        let review = t.review(s.design);
        for c in chars.iter().filter(|c| t.h.author(**c) == AGENT) {
            let p = Piece { op: c.op, k: c.k };
            assert_eq!(review.approvers(p, v).who, [P]);
        }
    }
}

/// Item 3: the agent's insert depends on its own delete. The person keeps
/// the deleted character only by typing it again, so it has a new identity,
/// and undoing the agent brings the old one back beside it.
#[test]
fn r2_retypes_a_character_that_should_have_stayed() {
    for s in Setting::all(Design::R2) {
        let mut scene = delete_dependent(s).expect("valid ops");
        assert_eq!(scene.texts, ["aXb", "abb"], "{s:?}");
        let t = &scene.t;
        let end = t.h.visible(t.h.view(t.h.all(), MAIN), DOC);
        let retyped = end.iter().filter(|c| t.h.author(**c) == P).count();
        assert_eq!(retyped, 1, "one b has a new identity and a new author");
        // P5 and P6(b) have the same cause: the delete is refused, no edit
        // on the proposal can stop it, and its refuser counts as approver.
        let expected = [P2Once, P4Base, P5Approver, P6Dispute];
        fails("item 3", &mut scene.t, s, &[&expected]);
    }
}

/// Item 4: after a pure reuse, merging in full has no valid first step.
#[test]
fn r2_cannot_merge_in_full_after_a_pure_reuse() {
    for s in Setting::all(Design::R2) {
        let mut scene = pure_reuse(s).expect("valid ops");
        assert_eq!(scene.texts, ["ab1122"]);
        let known = scene.t.h.all();
        let merge = merge_in_full(&mut scene.t, s.design, P, known, B);
        assert_eq!(merge, Err(Reject::EmptyUndo), "{s:?}");
        fails("item 4", &mut scene.t, s, &[&[P6Merge]]);
    }
}

/// Item 5: a peer without the receipt adopts the decline for good.
#[test]
fn r2_makes_a_decline_permanent_at_a_sync_prefix() {
    for s in Setting::all(Design::R2) {
        let mut scene = decline_without_receipt(s).expect("valid ops");
        assert_eq!(scene.texts, ["ab22", "ab22"], "{s:?}");
        let expected = [P6Merge, P6Dispute];
        fails("item 5", &mut scene.t, s, &[&expected]);
    }
}

/// Item 8: two reviewers keep one part each, and `MAIN` keeps none.
#[test]
fn r2_hides_both_choices() {
    for s in Setting::all(Design::R2) {
        let mut scene = opposite_choices(s).expect("valid ops");
        assert_eq!(scene.texts, ["X", "Y", ""], "{s:?}");
        // P6(c) is item 5 again. P7(b) has the cause of P6(b): what each
        // reviewer approved is gone, and r2 has no detector to say so.
        let expected = [P6Dispute, P6Merge, P7Interference];
        fails("item 8", &mut scene.t, s, &[&expected]);
    }
}

/// Item 9: the move that declines a move wins over a person's move.
#[test]
fn r2_overrides_a_persons_move() {
    for s in Setting::all(Design::R2) {
        let (mut scene, at) = declined_move(s).expect("valid ops");
        let tree = scene.t.h.main(scene.t.h.all()).tree;
        assert_eq!(tree[&at.k].parent, at.q, "the wanted move acts");
        assert_eq!(tree[&at.n].parent, at.p, "not at {:?}", at.r);
        // P6(c) is item 5 again.
        fails("item 9", &mut scene.t, s, &[&[P3Move, P6Merge]]);
    }
}

/// "Closure forbids reusing `x2` alone": `x2` is written on top of `x1`.
#[test]
fn a_listed_set_must_be_closed() {
    for s in Setting::all(Design::R2) {
        let (mut t, x) = proposed(s, "ab", vec![insert(2, "11"), insert(4, "22")]);
        let body = Receipt {
            source: B,
            adopts: Adopts::Listed(Set::one(x[1])),
            generated: Vec::new(),
        };
        let known = t.h.all();
        let kinds = vec![Kind::Receipt(body)];
        let alone = write(&mut t, P, known, MAIN, Dag::Repo, Role::Control, kinds);
        assert_eq!(alone, Err(Reject::NotClosed), "{s:?}");
    }
}

/// A listed set adopts what it lists, and not what the listed ops depend on
/// in another graph.
#[test]
fn a_listed_set_adopts_nothing_else() {
    let s = Setting::all(Design::R2)[0];
    assert_eq!(s.deps, Deps::Full);
    let (mut t, x) = proposed(s, "ab", vec![insert(2, "11")]);
    let known = t.h.all();
    let kinds = vec![place(None, Node::Root, "n")];
    let m = write(&mut t, AGENT, known, B, Dag::Tree, Role::Agent, kinds).expect("a move");
    assert!(t.h.past(m[0]).has(x[0]));
    let body = Receipt {
        source: B,
        adopts: Adopts::Listed(Set::one(m[0])),
        generated: Vec::new(),
    };
    let known = t.h.all();
    let kinds = vec![Kind::Receipt(body)];
    write(&mut t, P, known, MAIN, Dag::Repo, Role::Control, kinds).expect("a closed set");
    assert_eq!(reading(&t, t.h.all()), "ab");
    assert_eq!(t.h.main(t.h.all()).tree.len(), 1);
}

// ---- r2 item 13: rights ----

/// `Q` holds only `ADOPT`, `UNDO_OWN` and `TEXT`, all on `MAIN`.
fn weak_reviewer(who: Actor, branch: Branch) -> Caps {
    match (who, branch) {
        (Q, MAIN) => Caps::ADOPT.and(Caps::UNDO_OWN).and(Caps::TEXT),
        (Q, _) => Caps::NONE,
        _ => Caps::ALL,
    }
}

#[test]
fn r2_needs_edit_rights_on_the_proposal_to_adopt_a_part() {
    let mut t = Trace::new(weak_reviewer, Deps::Full, Ids::Rising);
    let kinds = vec![insert(0, "X"), insert(1, "Y")];
    let x = write(&mut t, AGENT, Set::EMPTY, B, DOC, Role::Agent, kinds).expect("a proposal");
    let known = t.h.all();
    let refuse = whole(&t, Design::R2, x[1]);
    let part = adopt(&mut t, Design::R2, Q, known, B, &refuse);
    assert_eq!(part, Err(Reject::Unauthorized));
    assert!(adopt(&mut t, Design::R2, Q, known, B, &[]).is_ok());
}

/// The agent signs, on the proposal, an undo of what `Q` wrote on `MAIN`.
/// `Q` could undo it with `UNDO_OWN`, but adopting it needs `UNDO_ANY`.
#[test]
fn r2_needs_undo_any_to_adopt_someone_elses_undo() {
    let mut t = Trace::new(weak_reviewer, Deps::Full, Ids::Rising);
    let kinds = vec![insert(0, "X")];
    let x = write(&mut t, Q, Set::EMPTY, MAIN, DOC, Role::Person, kinds).expect("an edit");
    let key = t.h.op(x[0]).key();
    let known = t.h.all();
    let mut w = t.begin(AGENT, known, Purpose::Other);
    let undo = Draft::new(B, DOC, Role::Agent, Kind::Undo { key });
    t.write(&mut w, undo)
        .expect("the agent may undo on its proposal");
    let known = t.h.all();
    let refused = adopt(&mut t, Design::R2, Q, known, B, &[]);
    assert_eq!(refused, Err(Reject::Unauthorized));
    assert!(adopt(&mut t, Design::R2, D, known, B, &[]).is_ok());
}

/// The status is read from signed facts, before and after the receipt.
#[test]
fn r2_status_follows_the_receipt() {
    let s = Setting::all(Design::R2)[0];
    let scene = spike_4(s, Edit::End).expect("r2 can run spike 4");
    let t = &scene.t;
    let review = t.review(s.design);
    let declined = whole(t, s.design, 1)[0];
    let prefix = Set::first(4);
    assert_eq!(review.status(declined, prefix), Status::Pending);
    let adopted = review.status(declined, prefix.with(4));
    assert_eq!(adopted, Status::Declined(vec![P]));
    assert_eq!(review.status(declined, t.h.all()), Status::Adopted);
}
