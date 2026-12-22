//! One failing history for each check that the controls r1 and r2 never
//! trip. The history is fine under the real rules, and exactly the named
//! property fails under a wrong rule (`Fault`) or after a wrong command.

use adoption_model::cases::CASES;
use adoption_model::commands::{AGENT, P, Q, adopt, merge_in_full};
use adoption_model::judge::{Fault, History};
use adoption_model::op::{Adopts, Branch, Dag, Ix, Kind, MAIN, Node, Receipt, Set};
use adoption_model::properties::Property::{self, *};
use adoption_model::properties::check_all;
use adoption_model::review::Design;
use adoption_model::scenarios::*;
use adoption_model::trace::{Deps, Draft, Ids, Purpose, Role, Trace, Want};

fn trace(fault: Option<Fault>) -> Trace {
    let h = fault.map_or_else(|| History::new(roles), |f| History::new(roles).broken(f));
    Trace::over(h, Deps::Full, Ids::Rising)
}

/// Under `fault`, `history` fails `expected` and, apart from that, only what
/// r2 fails by itself.
#[track_caller]
fn trips(fault: Fault, expected: &[Property], history: impl Fn(&mut Trace)) {
    let failing = |fault| {
        let mut t = trace(fault);
        history(&mut t);
        check_all(&mut t, Design::R2)
    };
    let sound = failing(None);
    // r2's items 4 and 5.
    assert!(
        sound.keys().all(|p| *p == P6Merge),
        "{sound:#?} under the real rules"
    );
    let broken = failing(Some(fault));
    let new: Vec<Property> = broken
        .keys()
        .filter(|p| !sound.contains_key(p))
        .copied()
        .collect();
    assert_eq!(new, expected, "{broken:#?}");
}

/// Writes one op with everything known.
fn one(t: &mut Trace, who: u32, branch: Branch, dag: Dag, role: Role, kind: Kind) -> Ix {
    let known = t.h.all();
    let who = adoption_model::op::Actor(who);
    write(t, who, known, branch, dag, role, vec![kind]).expect("a valid op")[0]
}

/// A receipt that adopts the closure of `frontier`, signed by `Q` at
/// `known`, who keeps everything.
fn frontier_receipt(t: &mut Trace, known: Set, source: Branch, frontier: Set) {
    let body = Receipt {
        source,
        adopts: Adopts::Frontier(frontier),
        generated: Vec::new(),
    };
    let mut w = t.begin(Q, known, Purpose::Other);
    let mut draft = Draft::new(MAIN, Dag::Repo, Role::Control, Kind::Receipt(body));
    let seen = known.filter(|i| t.h.op(i).branch == source);
    let pieces = seen.iter().flat_map(|i| whole(t, Design::R2, i));
    draft.choice = pieces.map(|p| (p, Want::Keep)).collect();
    t.write(&mut w, draft).expect("a valid receipt");
}

/// P1(a): the document's creating move is reached through `auth_deps` only.
#[test]
fn a_view_without_a_creating_move_fails_p1a() {
    // `n` is kept by the reviewer and not adopted, hence P6(b).
    trips(Fault::ClosureOverParents, &[P1Closed, P6Dispute], |t| {
        let n = one(
            t,
            AGENT.0,
            B,
            Dag::Tree,
            Role::Agent,
            place(None, Node::Root, "n"),
        );
        let doc = Dag::Text(Some(n));
        let x = one(t, AGENT.0, B, doc, Role::Agent, insert(0, "1"));
        frontier_receipt(t, t.h.all(), B, Set::one(x));
    });
}

/// P1(c): `X` at 0 and `Y` at 2 are concurrent. Replayed by timestamp, `Y`
/// lands before `b` with `X` and after it without.
#[test]
fn an_order_by_timestamp_fails_p1c() {
    trips(Fault::OrderByTimestamp, &[P1Order], |t| {
        write(
            t,
            Q,
            Set::EMPTY,
            MAIN,
            DOC,
            Role::Base,
            vec![insert(0, "ab")],
        )
        .expect("the base");
        t.seal_base();
        let base = t.h.all();
        write(t, P, base, MAIN, DOC, Role::Person, vec![insert(0, "X")]).expect("an edit");
        write(t, Q, base, MAIN, DOC, Role::Person, vec![insert(2, "Y")]).expect("an edit");
    });
}

/// P3, insert: the agent deletes `b`. A person has typed `X` at the end of
/// the same text. Read there, the agent's position is another character.
#[test]
fn positions_in_the_receivers_text_fail_p3_insert() {
    let history = |t: &mut Trace| {
        write(
            t,
            Q,
            Set::EMPTY,
            MAIN,
            DOC,
            Role::Base,
            vec![insert(0, "ab")],
        )
        .expect("the base");
        t.seal_base();
        let base = t.h.all();
        write(t, P, base, MAIN, DOC, Role::Person, vec![insert(0, "X")]).expect("an edit");
        let x = write(t, AGENT, base, B, DOC, Role::Agent, vec![delete(0, 1)]).expect("a delete");
        frontier_receipt(t, base | Set::one(x[0]), B, Set::one(x[0]));
    };
    let mut t = trace(None);
    history(&mut t);
    assert_eq!(reading(&t, t.h.all()), "Xb");
    let mut t = trace(Some(Fault::ReceiverPositions));
    history(&mut t);
    assert_eq!(reading(&t, t.h.all()), "ab");
    let failed = check_all(&mut t, Design::R2);
    assert!(failed.contains_key(&P3Insert), "{failed:#?}");
}

/// P3, delete: `1` is on `MAIN`, and a person deletes it. Concurrently a
/// restore types it again instead of cancelling a decline.
#[test]
fn a_restore_that_retypes_fails_p3_delete() {
    let mut t = trace(None);
    write(
        &mut t,
        Q,
        Set::EMPTY,
        MAIN,
        DOC,
        Role::Base,
        vec![insert(0, "ab")],
    )
    .expect("the base");
    t.seal_base();
    let x = one(&mut t, AGENT.0, B, DOC, Role::Agent, insert(2, "1"));
    let known = t.h.all();
    adopt(&mut t, Design::R2, Q, known, B, &[]).expect("a receipt");
    let both = t.h.all();
    assert_eq!(reading(&t, both), "ab1");
    write(&mut t, P, both, MAIN, DOC, Role::Person, vec![delete(2, 1)]).expect("an edit");
    assert!(!check_all(&mut t, Design::R2).contains_key(&P3Delete));
    let mut w = t.begin(Q, both, Purpose::Other);
    let mut again = Draft::new(MAIN, DOC, Role::Agent, insert(3, "1"));
    again.labels = t.h.chars(x).collect();
    t.write(&mut w, again).expect("a valid insert");
    assert_eq!(reading(&t, t.h.all()), "ab1");
    let failed = check_all(&mut t, Design::R2);
    assert!(failed.contains_key(&P3Delete), "{failed:#?}");
}

/// P5, approver: `P` declines the first paragraph, and `Q` restores it by a
/// merge in full. The person who refused it must not be shown as its
/// approver.
#[test]
fn the_receipts_author_as_approver_fails_p5() {
    let history = |t: &mut Trace| {
        let base = vec![insert(0, "ab")];
        write(t, Q, Set::EMPTY, MAIN, DOC, Role::Base, base).expect("the base");
        t.seal_base();
        let kinds = vec![insert(2, "11"), insert(4, "22")];
        let known = t.h.all();
        let x = write(t, AGENT, known, B, DOC, Role::Agent, kinds).expect("a proposal");
        let refuse = whole(t, Design::R2, x[0]);
        let known = t.h.all();
        adopt(t, Design::R2, P, known, B, &refuse).expect("a receipt");
        let known = t.h.all();
        merge_in_full(t, Design::R2, Q, known, B).expect("a merge");
    };
    let failing = |fault| {
        let mut t = trace(fault);
        history(&mut t);
        check_all(&mut t, Design::R2)
    };
    // P6(c) is r2's own failure at the sync prefix.
    assert_eq!(failing(None).into_keys().collect::<Vec<_>>(), [P6Merge]);
    let failed = failing(Some(Fault::ReceiptAuthorApproves));
    assert_eq!(
        failed.into_keys().collect::<Vec<_>>(),
        [P5Approver, P6Merge]
    );
}

/// P5, branch: an op of `B` has an op of the proposal `C` in its past,
/// through `auth_deps`. A receipt for `B` must not adopt it.
#[test]
fn a_receipt_without_the_branch_filter_fails_p5() {
    trips(Fault::NoBranchFilter, &[P5Approver], |t| {
        let c = Branch(2);
        one(
            t,
            AGENT.0,
            c,
            Dag::Tree,
            Role::Agent,
            place(None, Node::Root, "n"),
        );
        let x = one(t, AGENT.0, B, DOC, Role::Agent, insert(0, "1"));
        frontier_receipt(t, t.h.all(), B, Set::one(x));
    });
}

/// P6(a): a receipt adopts the first op, and the agent writes another. If
/// the first receipt closes the proposal, the late op stays pending for
/// ever.
#[test]
fn a_closing_receipt_fails_p6a() {
    let history = |t: &mut Trace| {
        one(t, AGENT.0, B, DOC, Role::Agent, insert(0, "1"));
        let known = t.h.all();
        adopt(t, Design::R2, Q, known, B, &[]).expect("a receipt");
        one(t, AGENT.0, B, DOC, Role::Agent, insert(1, "2"));
    };
    let mut t = trace(None);
    history(&mut t);
    assert!(!check_all(&mut t, Design::R2).contains_key(&P6Adopt));
    let mut t = trace(Some(Fault::ClosingReceipts));
    history(&mut t);
    let failed = check_all(&mut t, Design::R2);
    assert!(failed.contains_key(&P6Adopt), "{failed:#?}");
}

// ---- The detectors, and the rules that only candidates have ----

/// In the scenario `name`, `property` holds for `designs`, and fails for
/// each of them under `fault`.
#[track_caller]
fn trips_candidates(fault: Fault, name: &str, property: Property, designs: &[Design]) {
    let case = CASES.iter().find(|c| c.name == name).expect("a scenario");
    for &design in designs {
        for ids in [Ids::Rising, Ids::Falling] {
            let failing = |fault| {
                let setting = Setting {
                    fault,
                    ..Setting::new(design, Deps::Minimal, ids)
                };
                check_all(&mut (case.run)(setting).t, design)
            };
            let sound = failing(None);
            assert!(!sound.contains_key(&property), "{design:?}: {sound:#?}");
            let broken = failing(Some(fault));
            assert!(broken.contains_key(&property), "{design:?}: {broken:#?}");
        }
    }
}

/// P7(b): the detector must ask whether a replaced word is still in one
/// piece (`dogr`).
#[test]
fn a_detector_of_visible_runs_only_fails_p7b() {
    let name = "an edit inside a replaced word";
    let designs = &Design::CANDIDATES;
    trips_candidates(Fault::RunsMayScatter, name, P7Interference, designs);
}

/// P6(b): two reviewers refuse different parts, and nothing says so.
#[test]
fn a_detector_that_ignores_refusals_fails_p6b() {
    let name = "r2 item 8: opposite choices";
    let designs = &Design::CANDIDATES;
    trips_candidates(Fault::RefusalsIgnored, name, P6Dispute, designs);
}

/// P7(a): a receipt must name the `MAIN` heads that its signer read.
#[test]
fn a_receipt_without_the_reviewed_heads_fails_p7a() {
    let name = "an edit, then an adoption";
    let designs = [Design::C1, Design::C1Ranges, Design::C2, Design::C4];
    trips_candidates(Fault::HeadsUnnamed, name, P7Signed, &designs);
}

/// P4(b), C3: an undo must reach the copies that it did not know of.
#[test]
fn an_undo_that_stays_in_its_past_fails_p4b() {
    let name = "two adoptions, undone where one is known";
    let fault = Fault::UndoStaysInItsPast;
    trips_candidates(fault, name, P4Later, &[Design::C3]);
}

/// P8(b): `D` holds undo rights only, and restores a declined part.
#[test]
fn a_restore_with_undo_rights_only_fails_p8b() {
    let name = "D restores without ADOPT";
    let designs = [Design::C1, Design::C1Ranges, Design::C2, Design::C4];
    trips_candidates(Fault::RestoreWithoutAdopt, name, P8Unseen, &designs);
}
