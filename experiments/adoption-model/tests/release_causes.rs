//! What the release tiers found in C1ru, each cause by hand in one history.
//! None of them is closed by a rule. The study states them as limits, or as
//! what a client must do.

use adoption_model::candidates::{decline, redo, restore, undo, undo_adoption};
use adoption_model::closing::{Clears, frees, unapproved, unapproved_by};
use adoption_model::commands::{D, E, P, Q, adopt, merge_in_full, undo_agent};
use adoption_model::interference::alarms;
use adoption_model::judge::Reject;
use adoption_model::op::{Adopts, CharId, Dag, Ix, Kind, MAIN, Piece, Receipt, Set};
use adoption_model::properties::{Property, check_all, shows_unseen};
use adoption_model::review::Design;
use adoption_model::rights::Caps;
use adoption_model::scenarios::{
    B, DOC, Setting, Splice, delete, insert, propose, proposed, reading,
};
use adoption_model::trace::{Deps, Draft, Ids, Purpose, Role, Trace};

const DESIGN: Design = Design::C1Guarded;
const ONE: usize = 1;

/// `ab`, and one insert of `12` on the proposal. The insert is op 1.
fn twelve() -> (Trace, Set) {
    let setting = Setting::new(DESIGN, Deps::Full, Ids::Rising);
    let (t, ops) = proposed(setting, "ab", vec![insert(2, "12")]);
    assert_eq!(ops, [ONE]);
    let known = t.h.all();
    (t, known)
}

/// `1` of the agent's `12`.
fn first() -> Piece {
    Piece { op: ONE, k: 0 }
}

/// The agent deletes its `1` in an intent of its own.
fn delete_first(t: &mut Trace, known: Set) -> Ix {
    let part = vec![vec![Splice::One(delete(2, 1))]];
    propose(t, DESIGN, known, (B, DOC), part).expect("a delete")[0]
}

/// The agent is undone, `Q` restores `1` under the undo, and `P` adopts the
/// decline of it beside that. Nothing shows, and no dispute is reported. The
/// redo shows `1`, and then the dispute is.
#[test]
fn a_dispute_under_an_undo_is_reported_by_the_redo() {
    let (mut t, known) = twelve();
    let declined = known | decline(&mut t, DESIGN, Q, known, B, &[first()]).unwrap();
    let by_q = declined | adopt(&mut t, DESIGN, Q, declined, B, &[]).unwrap();
    let undone = undo_agent(&mut t, D, by_q).unwrap();
    let by_q = by_q | undone;
    let by_q = by_q | restore(&mut t, DESIGN, Q, by_q, B, &[first()], false).unwrap();
    let by_p = declined | adopt(&mut t, DESIGN, P, declined, B, &[]).unwrap();
    let all = by_q | by_p;
    assert_eq!(reading(&t, all), "ab");
    assert!(!t.review(DESIGN).disputed(first(), all));
    let all = all | redo(&mut t, D, all, undone).unwrap();
    assert_eq!(reading(&t, all), "ab12");
    assert!(t.review(DESIGN).disputed(first(), all));
}

/// While the agent is undone, `P` adopts a decline that `Q` left on the
/// proposal. `MAIN` cannot show `P` what it does. After the redo `1` is gone,
/// and only the decline's author says why.
#[test]
fn a_decline_adopted_under_an_undo_shows_at_the_redo() {
    let (mut t, known) = twelve();
    let declined = known | decline(&mut t, DESIGN, Q, known, B, &[first()]).unwrap();
    let by_p = known | adopt(&mut t, DESIGN, P, known, B, &[]).unwrap();
    assert_eq!(reading(&t, by_p), "ab12");
    let undone = undo_agent(&mut t, D, by_p).unwrap();
    let known = by_p | undone | declined;
    let known = known | adopt(&mut t, DESIGN, P, known, B, &[]).unwrap();
    assert_eq!(reading(&t, known), "ab");
    let known = known | redo(&mut t, D, known, undone).unwrap();
    assert_eq!(reading(&t, known), "ab2");
    assert!(!t.review(DESIGN).disputed(first(), known));
    assert!(check_all(&mut t, DESIGN).contains_key(&Property::P6Dispute));
}

/// `1` is deleted by the agent and declined by `P`, who had not seen the
/// delete. `Q` merges in full: signs a receipt for the delete, and cancels the
/// decline on `MAIN`. `1` never shows, and `D` may not bring it back. Had `Q`
/// cancelled the decline first, `1` would have shown between the two ops, for
/// no one, and `D` might bring it back with an undo right.
#[test]
fn the_receipt_comes_before_a_restore() {
    let (mut t, known) = twelve();
    let by_p = known | adopt(&mut t, DESIGN, P, known, B, &[first()]).unwrap();
    let is_decline = |i: &Ix| matches!(t.h.op(*i).kind, Kind::Decline { .. });
    let decline = by_p.iter().find(is_decline).unwrap();
    let gone = delete_first(&mut t, known);
    let known = by_p.with(gone);
    let mark = t.mark();

    let merged = known | merge_in_full(&mut t, DESIGN, Q, known, B).unwrap();
    assert_eq!(reading(&t, merged), "ab2");
    let back = undo(&mut t, D, merged, Set::one(gone));
    assert_eq!(back, Err(Reject::Unauthorized));

    t.roll_back(mark);
    let mut w = t.begin(Q, known, Purpose::Other);
    let targets = Set::one(decline);
    let revert = Draft::new(MAIN, DOC, Role::Control, Kind::Revert { targets });
    let revert = t.write(&mut w, revert).unwrap();
    assert_eq!(reading(&t, known.with(revert)), "ab12");
    let receipt = Kind::Receipt(Receipt {
        source: B,
        adopts: Adopts::Frontier(Set::one(gone)),
        generated: Vec::new(),
    });
    let receipt = Draft::new(MAIN, Dag::Repo, Role::Control, receipt);
    let merged = known.with(revert).with(t.write(&mut w, receipt).unwrap());
    assert_eq!(reading(&t, merged), "ab2");
    let back = undo(&mut t, D, merged, Set::one(gone)).unwrap();
    assert_eq!(reading(&t, merged | back), "ab12");
    let back = back.iter().next().unwrap();
    assert_eq!(shows_unseen(&t, DESIGN, back).len(), 1);
}

/// `1` is deleted by the agent and declined by `Q`. `P` cancels the decline
/// and `D` undoes the delete, neither knowing of the other. Each leaves `1`
/// hidden, both together show it, and neither detector reports that.
#[test]
fn two_cancellations_side_by_side_show_what_neither_did() {
    let (mut t, known) = twelve();
    let gone = delete_first(&mut t, known);
    let known = known.with(gone);
    let known = known | adopt(&mut t, DESIGN, Q, known, B, &[first()]).unwrap();
    assert_eq!(reading(&t, known), "ab2");
    let by_p = restore(&mut t, DESIGN, P, known, B, &[first()], false).unwrap();
    let by_d = undo(&mut t, D, known, Set::one(gone)).unwrap();
    assert_eq!(reading(&t, known | by_p), "ab2");
    assert_eq!(reading(&t, known | by_d), "ab2");
    let all = known | by_p | by_d;
    assert_eq!(reading(&t, all), "ab12");
    assert_eq!(
        unapproved(&t.review(DESIGN), all),
        [CharId { op: ONE, k: 0 }]
    );
    assert!(by_d.iter().all(|o| frees(&t.h, o)));
    let review = t.review(DESIGN);
    let approving = review.approving(all);
    assert!(approving.iter().all(|z| alarms(&review, z, all).is_empty()));
}

/// "Undo the agent" writes one `Undo` per intent. A peer that has the first
/// of two redoes what it sees. The rest of the undo then stands alone.
#[test]
fn half_an_undo_of_the_agent_can_be_redone() {
    let (mut t, known) = twelve();
    let late = vec![vec![Splice::One(insert(0, "3"))]];
    let late = propose(&mut t, DESIGN, known, (B, DOC), late).unwrap()[0];
    let known = known.with(late);
    let known = known | adopt(&mut t, DESIGN, Q, known, B, &[]).unwrap();
    assert_eq!(reading(&t, known), "3ab12");
    let undone = undo_agent(&mut t, D, known).unwrap();
    assert_eq!(reading(&t, known | undone), "ab");
    let half = Set::one(undone.iter().next().unwrap());
    let again = redo(&mut t, P, known | half, half).unwrap();
    assert_eq!(reading(&t, known | undone | again), "ab12");
}

/// `Q` restores `1` on `MAIN`, and knows that `P` declined it too, on the
/// proposal. `P`'s receipt then brings that decline to `MAIN`. It is not
/// concurrent with the restore, but new there: `Q` gets a report.
#[test]
fn a_known_decline_that_reaches_main_later_is_reported() {
    let (mut t, known) = twelve();
    let by_q = known | adopt(&mut t, DESIGN, Q, known, B, &[first()]).unwrap();
    let by_p = known | decline(&mut t, DESIGN, P, known, B, &[first()]).unwrap();
    let restored = restore(&mut t, DESIGN, Q, by_q | by_p, B, &[first()], true).unwrap();
    let shown = by_q | by_p | restored;
    assert_eq!(reading(&t, shown), "ab12");
    let all = shown | adopt(&mut t, DESIGN, P, by_p, B, &[]).unwrap();
    assert_eq!(reading(&t, all), "ab2");
    let review = t.review(DESIGN);
    let on_main = restored.filter(|i| t.h.op(i).branch == MAIN);
    let restore = on_main.iter().next().unwrap();
    assert!(!alarms(&review, restore, all).is_empty());
}

/// Whoever uncovers `1` by redoing the insert of `12` wants `2` back too.
#[test]
fn a_redo_that_uncovers_wants_all_it_brings_back() {
    let (mut t, known) = twelve();
    let known = known.with(delete_first(&mut t, known));
    let known = known | adopt(&mut t, DESIGN, Q, known, B, &[]).unwrap();
    let undone = undo_agent(&mut t, D, known).unwrap();
    let known = known | undone;
    let of_insert = |u: Ix| t.h.covers(u).has(ONE);
    let of_insert = undone.filter(of_insert);
    let known = known | redo(&mut t, P, known, of_insert).unwrap();
    assert_eq!(reading(&t, known), "ab12");
    assert!(check_all(&mut t, DESIGN).is_empty());
}

// ---- What the uncover rule does not stop ----

/// The agent writes `12` and deletes `1`. Both are adopted.
fn adopted(deps: Deps) -> (Trace, Set, Ix) {
    adopted_in(DESIGN, deps)
}

fn adopted_in(design: Design, deps: Deps) -> (Trace, Set, Ix) {
    let setting = Setting::new(design, deps, Ids::Rising);
    let (mut t, _) = proposed(setting, "ab", vec![insert(2, "12")]);
    let known = t.h.all();
    let gone = delete_first(&mut t, known);
    let known = known.with(gone);
    let known = known | adopt(&mut t, design, Q, known, B, &[]).unwrap();
    assert_eq!(reading(&t, known), "ab2");
    (t, known, gone)
}

/// `D` holds an undo right and no `ADOPT`. It undoes the agent, and redoes
/// the first undo in an op that does not name the second. Neither op shows
/// `1` at its past, both together do. Every rule that reads the past of one
/// op, and lets an undo right undo the agent and take that back, admits this.
/// A peer that has only the first undo writes the same redo in good faith.
/// The version tells it.
#[test]
fn an_undo_right_alone_can_fork_past_the_rule() {
    for deps in [Deps::Full, Deps::Minimal] {
        let (mut t, known, _) = adopted(deps);
        let undone = undo_agent(&mut t, D, known).unwrap();
        let of_insert = undone.filter(|u| t.h.covers(u).has(ONE));
        let in_a_row = redo(&mut t, D, known | undone, of_insert);
        assert_eq!(in_a_row, Err(Reject::Unauthorized));
        let beside = redo(&mut t, D, known | of_insert, of_insert).unwrap();
        assert_eq!(reading(&t, known | of_insert | beside), "ab2");
        let all = known | undone | beside;
        assert_eq!(reading(&t, all), "ab12");
        let first = CharId { op: ONE, k: 0 };
        assert_eq!(unapproved(&t.review(DESIGN), all), [first]);
        assert_eq!(unapproved(&t.review(DESIGN), known), []);
        assert!(!beside.iter().any(|o| frees(&t.h, o)));
        assert!(!undone.iter().any(|o| frees(&t.h, o)));
    }
}

/// In C1r nothing refuses an undo that shows text for the first time, and it
/// needs no `ADOPT`. So the report asks what its signer held.
#[test]
fn whoever_holds_adopt_signs_for_what_an_undo_shows() {
    for (who, is_reported) in [(D, true), (P, false)] {
        let (mut t, known, gone) = adopted_in(Design::C1Ranges, Deps::Full);
        let undone = undo(&mut t, who, known, Set::one(gone)).unwrap();
        assert!(undone.iter().all(|u| !t.h.needs(u).covers(Caps::ADOPT)));
        let known = known | undone;
        assert_eq!(reading(&t, known), "ab12");
        let review = t.review(Design::C1Ranges);
        assert_eq!(!unapproved(&review, known).is_empty(), is_reported);
        let by_needs = unapproved_by(&review, known, Clears::NeededAndAbout);
        assert!(!by_needs.is_empty());
    }
}

/// An approval of something else does not clear the report, also when its
/// signer has the text on `MAIN`, and also when it is for the same proposal.
/// Whoever holds `ADOPT` signs for the text by an undo and a redo.
#[test]
fn an_unrelated_approval_does_not_clear_the_report() {
    for design in [Design::C1Ranges, Design::C1Guarded] {
        let (mut t, known, _) = adopted_in(design, Deps::Full);
        let undone = undo_agent(&mut t, D, known).unwrap();
        let of_insert = undone.filter(|u| t.h.covers(u).has(ONE));
        let beside = redo(&mut t, D, known | of_insert, of_insert).unwrap();
        let known = known | undone | beside;
        let first = [CharId { op: ONE, k: 0 }];
        assert_eq!(unapproved(&t.review(design), known), first);

        let more = vec![vec![Splice::One(insert(0, "3"))]];
        let more = propose(&mut t, design, known, (B, DOC), more).unwrap();
        let known = known | more.iter().copied().collect();
        let known = known | adopt(&mut t, design, P, known, B, &[]).unwrap();
        assert_eq!(reading(&t, known), "3ab12");
        let review = t.review(design);
        assert_eq!(unapproved(&review, known), first);
        for wording in [Clears::Needed, Clears::NeededAndAdopts] {
            assert_eq!(unapproved_by(&review, known, wording), []);
        }

        let known = known | undo(&mut t, P, known, Set::one(ONE)).unwrap();
        let hidden = known.filter(|u| t.h.op(u).author == P && t.h.covers(u).has(ONE));
        let known = known | redo(&mut t, P, known, hidden).unwrap();
        assert_eq!(reading(&t, known), "3ab12");
        assert_eq!(unapproved(&t.review(design), known), []);
    }
}

/// `E` signs a `Delete` whose parents leave out the agent's delete. So it
/// names `1`, which `MAIN` never showed. The rule asks what `MAIN` showed at
/// the past of that op, so it does not count, and undoing both deletes in a
/// row is still refused.
#[test]
fn a_delete_of_hidden_text_does_not_count_as_shown() {
    for deps in [Deps::Full, Deps::Minimal] {
        let (mut t, known, gone) = adopted(deps);
        let mut w = t.begin(E, known, Purpose::Other);
        let mut draft = Draft::new(MAIN, DOC, Role::Person, delete(2, 1));
        draft.parents = Some(Set::one(ONE));
        let own = t.write(&mut w, draft).unwrap();
        assert_eq!(t.h.targets(own), [CharId { op: ONE, k: 0 }]);
        let known = known.with(own);
        let known = known | undo(&mut t, D, known, Set::one(gone)).unwrap();
        assert_eq!(reading(&t, known), "ab2");
        let back = undo(&mut t, E, known, Set::one(own));
        assert_eq!(back, Err(Reject::Unauthorized));
        // Side by side with the other undo it passes, and is reported.
        let before = known.filter(|i| t.h.op(i).author != D);
        let beside = undo(&mut t, E, before, Set::one(own)).unwrap();
        assert_eq!(reading(&t, known | beside), "ab12");
        let first = [CharId { op: ONE, k: 0 }];
        assert_eq!(unapproved(&t.review(DESIGN), known | beside), first);
    }
}

/// The other wording of the rule, `frees`, stops one of two cancellations
/// side by side. It also refuses to undo an adoption in which the agent
/// replaced a part while a reviewer declined it, where nothing would show.
#[test]
fn the_other_wording_refuses_a_harmless_undo() {
    let (mut t, known) = twelve();
    let declined = known | adopt(&mut t, DESIGN, Q, known, B, &[first()]).unwrap();
    let replace = vec![vec![Splice::Replace(2, 1, "3")]];
    let part = propose(&mut t, DESIGN, known, (B, DOC), replace).unwrap();
    let known = declined | part.iter().copied().collect();
    let receipt = adopt(&mut t, DESIGN, Q, known, B, &[]).unwrap();
    let known = known | receipt;
    assert_eq!(reading(&t, known), "ab32");
    let receipt = receipt.iter().last().unwrap();
    let undone = undo_adoption(&mut t, D, known, receipt).unwrap();
    assert_eq!(reading(&t, known | undone), "ab2");
    assert!(undone.iter().any(|o| frees(&t.h, o)));
}
