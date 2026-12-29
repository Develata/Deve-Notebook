//! P8(a): each command passes with its row of DESIGN.md §4, and with no set
//! of capabilities that does not cover the row.
//!
//! The judge accepts a command iff what its author holds on each branch
//! covers what each of its ops needs there. So it is enough to compare the
//! needs with the row, for each of the 32 sets of capabilities.

use adoption_model::candidates::{decline, redo, restore, undo, undo_adoption, withdraw};
use adoption_model::commands::{A2, AGENT, D, P, Q, R, adopt, merge_in_full, undo_agent};
use adoption_model::judge::Reject;
use adoption_model::op::{Actor, Branch, CharId, Ix, Kind, MAIN, Piece, Set};
use adoption_model::review::{Design, Status};
use adoption_model::rights::Caps;
use adoption_model::scenarios::{
    B, DOC, Edit, Setting, Splice, delete, insert, propose, reading, roles, spike_4, write,
};
use adoption_model::trace::{Deps, Draft, Ids, Purpose, Role, Trace};

const TEXT: Caps = Caps::TEXT;
const OWN: Caps = Caps::UNDO_OWN;
const ANY: Caps = Caps::UNDO_ANY;
const ADOPT: Caps = Caps::ADOPT;

fn append(t: &mut Trace, who: Actor, branch: Branch, kind: Kind) -> Ix {
    let mut w = t.begin(who, t.h.all(), Purpose::Other);
    let role = match kind {
        Kind::Insert { .. } if who == AGENT => Role::Agent,
        Kind::Insert { .. } => Role::Person,
        Kind::Decline { .. } | Kind::Delete { .. } => Role::Review,
        _ => Role::Control,
    };
    t.write(&mut w, Draft::new(branch, DOC, role, kind))
        .expect("valid step")
}

fn cancel(i: Ix) -> Kind {
    Kind::Revert {
        targets: Set::one(i),
    }
}

fn decline_x(x: Ix) -> Kind {
    Kind::Decline {
        pieces: vec![Piece { op: x, k: 0 }],
    }
}

fn take(t: &mut Trace, who: Actor, source: Branch) -> Result<Set, Reject> {
    adopt(t, Design::C1Ranges, who, t.h.all(), source, &[])
}

#[test]
fn a_proposal_delete_of_main_text_is_not_a_hand_correction() {
    let mut t = Trace::new(roles, Deps::Full, Ids::Rising);
    append(&mut t, P, MAIN, insert(0, "x"));
    let deletion = append(&mut t, AGENT, B, delete(0, 1));
    take(&mut t, R, B).unwrap();
    let key = t.h.op(deletion).key();
    let u = append(&mut t, D, MAIN, Kind::Undo { key });
    assert_eq!(t.h.needs(u), ANY);
    assert_eq!(reading(&t, t.h.all()), "x");
}

#[test]
fn same_proposal_can_take_back_an_adopted_refusal() {
    let mut t = Trace::new(roles, Deps::Full, Ids::Rising);
    let x = append(&mut t, AGENT, B, insert(0, "x"));
    let piece = Piece { op: x, k: 0 };
    let status = |t: &Trace| t.review(Design::C1Ranges).status(piece, t.h.all());
    let d = append(&mut t, P, B, decline_x(x));
    take(&mut t, P, B).unwrap();
    let rv = append(&mut t, A2, B, cancel(d));
    needs(&t, "cancel on source", Set::one(rv), &[(B, ANY)]);
    let live = |branch| {
        t.review(Design::C1Ranges)
            .live_declines(piece, t.h.view(t.h.all(), branch))
    };
    assert_eq!(live(MAIN), Set::one(d));
    assert_eq!(live(B), Set::EMPTY);
    assert_eq!(status(&t), Status::Declined(vec![P]));
    assert_eq!(reading(&t, t.h.all()), "");

    // Take must renew the refusal. R cannot sign that extra Decline.
    let mut kept = t.clone();
    assert_eq!(take(&mut kept, R, B), Err(Reject::Unauthorized));
    take(&mut kept, Q, B).unwrap();
    assert_eq!(status(&kept), Status::Declined(vec![Q]));
    assert_eq!(reading(&kept, kept.h.all()), "");

    // Merge needs only the receipt since rv already cancels d on B.
    let known = t.h.all();
    let second = merge_in_full(&mut t, Design::C1Ranges, R, known, B).unwrap();
    assert_eq!(second, t.h.receipts(second));
    assert_eq!(t.h.len(), 5);
    needs(&t, "same source", second, &[(MAIN, ADOPT)]);
    assert_eq!(status(&t), Status::Adopted);
    assert_eq!(reading(&t, t.h.all()), "x");
}

#[test]
fn receipts_count_foreign_controls_even_without_foreign_undo_covers() {
    // A decline on B is already on MAIN. A second proposal cancels it.
    // Or an Undo on MAIN covers just B's insert and B cancels that Undo.
    for source in [Branch(2), B] {
        let mut t = Trace::new(roles, Deps::Full, Ids::Rising);
        let x = append(&mut t, AGENT, B, insert(0, "x"));
        let target = if source == B {
            take(&mut t, R, B).unwrap();
            let key = t.h.op(x).key();
            append(&mut t, D, MAIN, Kind::Undo { key })
        } else {
            let d = append(&mut t, Q, B, decline_x(x));
            take(&mut t, R, B).unwrap();
            d
        };
        let r = append(&mut t, A2, source, cancel(target));
        assert_eq!(
            t.h.reach(r),
            if source == B { Set::one(x) } else { Set::EMPTY }
        );
        assert_eq!(reading(&t, t.h.all()), "");
        assert_eq!(take(&mut t, R, source), Err(Reject::Unauthorized));
        let receipt = take(&mut t, P, source).unwrap();
        needs(
            &t,
            "cross-branch receipt",
            receipt,
            &[(MAIN, ADOPT.and(ANY))],
        );
        assert_eq!(reading(&t, t.h.all()), "x");
        assert_eq!(t.h.len(), 5);
    }

    // The first crossing costs P only OWN. Q's further, same-branch
    // cancellation raises the receipt level, even after the first adoption.
    let mut t = Trace::new(roles, Deps::Full, Ids::Rising);
    let x = append(&mut t, P, B, insert(0, "x"));
    take(&mut t, R, B).unwrap();
    let key = t.h.op(x).key();
    let u = append(&mut t, P, MAIN, Kind::Undo { key });
    let r = append(&mut t, P, B, cancel(u));
    let first = take(&mut t, P, B).unwrap();
    needs(&t, "return to source", first, &[(MAIN, ADOPT.and(OWN))]);
    append(&mut t, Q, B, cancel(r));
    let next = take(&mut t, P, B).unwrap();
    needs(&t, "indirect crossing", next, &[(MAIN, ADOPT.and(ANY))]);
}

#[test]
fn approval_follows_controls_instead_of_the_signers_grant() {
    // The last step of each chain cancels a MAIN control. D has ANY but no ADOPT.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Case {
        Decline,
        Revert,
        Edit,
        Ordinary,
    }
    use Case::*;
    for refusal in [Decline, Revert, Edit, Ordinary] {
        let mut t = Trace::new(roles, Deps::Full, Ids::Rising);
        let guarded = refusal != Ordinary;
        let x = if guarded {
            append(&mut t, AGENT, B, insert(0, "x"))
        } else {
            append(&mut t, P, MAIN, insert(0, "x"))
        };
        let key = t.h.op(x).key();
        let (previous, before, after, count) = match refusal {
            Decline => {
                let d = append(&mut t, Q, B, decline_x(x));
                let a = append(&mut t, Q, B, cancel(d));
                take(&mut t, R, B).unwrap();
                (append(&mut t, P, MAIN, cancel(a)), "", "x", 6)
            }
            Revert => {
                let u = append(&mut t, AGENT, B, Kind::Undo { key });
                let s = append(&mut t, AGENT, B, cancel(u));
                let q = append(&mut t, Q, B, cancel(s));
                take(&mut t, R, B).unwrap();
                let b1 = append(&mut t, P, MAIN, cancel(q));
                let b2 = append(&mut t, P, MAIN, cancel(b1));
                let piece = Piece { op: s, k: 0 };
                assert_eq!(
                    t.review(Design::C1Ranges).status(piece, t.h.all()),
                    Status::Declined(vec![Q])
                );
                (b2, "", "x", 8)
            }
            Edit => {
                let d = append(&mut t, Q, B, delete(0, 1));
                take(&mut t, R, B).unwrap();
                let key = t.h.op(d).key();
                let u = append(&mut t, P, MAIN, Kind::Undo { key });
                assert_eq!(t.h.needs(u), ANY.and(ADOPT));
                (append(&mut t, P, MAIN, cancel(u)), "", "x", 6)
            }
            Ordinary => {
                let u = append(&mut t, P, MAIN, Kind::Undo { key });
                assert_eq!(t.h.needs(u), OWN);
                (append(&mut t, P, MAIN, cancel(u)), "x", "", 4)
            }
        };
        let known = t.h.all();
        assert_eq!(reading(&t, known), before);
        let expected = if guarded { ANY.and(ADOPT) } else { OWN };
        assert_eq!(t.h.needs(previous), expected, "{refusal:?}");
        if guarded {
            assert_eq!(
                redo(&mut t, D, known, Set::one(previous)),
                Err(Reject::Unauthorized),
                "{refusal:?}"
            );
        }
        let last = append(&mut t, P, MAIN, cancel(previous));
        assert_eq!(t.h.needs(last), expected, "{refusal:?}");
        assert_eq!(t.h.len(), count);
        let all = t.h.all();
        assert_eq!(reading(&t, all), after);
        let review = t.review(Design::C1Ranges);
        assert_eq!(review.approving(all).has(last), guarded);
        if guarded {
            // Undoing a hand deletion changes visibility, not the Insert's
            // activity. Clearing a warning need not make P its approver.
            let piece = Piece { op: x, k: 0 };
            assert_eq!(review.releases(last, piece), refusal != Edit);
            assert_eq!(
                review.approvers(piece, all).who.contains(&P),
                refusal != Edit
            );
            let y = append(&mut t, P, MAIN, insert(0, "y"));
            let key = t.h.op(y).key();
            let plain = append(&mut t, P, MAIN, Kind::Undo { key });
            assert_eq!(t.h.needs(plain), OWN);
            let targets = Set::one(plain).with(last);
            let mixed = append(&mut t, P, MAIN, Kind::Revert { targets });
            assert_eq!(t.h.needs(mixed), ANY.and(ADOPT));
        }
    }
}

/// Exactly the sets that cover `row` are enough for `ops`, on each branch.
#[track_caller]
fn needs(t: &Trace, what: &str, ops: Set, row: &[(Branch, Caps)]) {
    assert!(!ops.is_empty(), "{what} writes nothing");
    for branch in [MAIN, B] {
        let there = ops.filter(|i| t.h.op(i).branch == branch);
        let on_branch = row.iter().filter(|(b, _)| *b == branch);
        let row = on_branch.fold(Caps::NONE, |all, (_, caps)| all.and(*caps));
        for held in (0..32).map(Caps) {
            let is_enough = there.iter().all(|i| held.covers(t.h.needs(i)));
            let needs: Vec<Caps> = there.iter().map(|i| t.h.needs(i)).collect();
            assert_eq!(
                is_enough,
                held.covers(row),
                "{what} on {branch:?} with {held:?}: {needs:?}, not {row:?}"
            );
        }
    }
}

/// `ab`, and two inserts of the agent on the proposal, one per part.
fn proposal(design: Design) -> (Trace, Set) {
    let setting = Setting::new(design, Deps::Full, Ids::Rising);
    let scene = spike_4(setting, Edit::End).expect("spike 4");
    // Only its base is wanted here.
    let mut t = scene.t;
    let base = t.h.all().filter(|i| t.role(i) == Role::Base);
    let parts = [insert(2, "1"), insert(3, "2")].map(|k| vec![Splice::One(k)]);
    let ops = propose(&mut t, design, base, (B, DOC), parts.to_vec()).expect("a proposal");
    (t, base | ops.into_iter().collect())
}

fn part(t: &Trace, known: Set, k: usize) -> Vec<Piece> {
    let agents = known.filter(|i| t.h.op(i).author == AGENT);
    let op = agents.iter().nth(k).expect("two ops");
    vec![Piece { op, k: 0 }]
}

#[test]
fn each_command_needs_its_row() {
    for design in Design::CANDIDATES {
        let (mut t, proposed) = proposal(design);
        let agents = proposed.filter(|i| t.h.op(i).author == AGENT);
        needs(&t, "propose", agents, &[(B, TEXT)]);

        let withdrawn = withdraw(&mut t, AGENT, proposed, B).expect("a withdrawal");
        needs(&t, "withdraw", withdrawn, &[(B, OWN)]);

        let edited = write(
            &mut t,
            P,
            proposed,
            MAIN,
            DOC,
            Role::Person,
            vec![insert(0, "m")],
        );
        let edited: Set = edited.expect("an edit").into_iter().collect();
        needs(&t, "a person's edit", edited, &[(MAIN, TEXT)]);

        let refuse = part(&t, proposed, 1);
        let own_undo = match design {
            Design::C2 => OWN,
            _ => ANY,
        };
        let mut known = proposed;
        if design != Design::C3 {
            let declined = decline(&mut t, design, Q, proposed, B, &refuse).expect("a decline");
            let row = match design {
                Design::C2 => TEXT,
                _ => ANY,
            };
            needs(&t, "decline", declined, &[(B, row)]);
            known |= declined;
            for (who, own, level) in [(Q, true, own_undo), (P, false, ANY)] {
                let back = restore(&mut t, design, who, known, B, &refuse, own).expect("a restore");
                needs(&t, "restore on the proposal", back, &[(B, level)]);
            }
            let merged = merge_in_full(&mut t, design, Q, known, B).expect("a merge");
            needs(&t, "merge in full", merged, &[(B, own_undo), (MAIN, ADOPT)]);
        }
        let refused = [&refuse[..], &[]][usize::from(design != Design::C3)];
        let adopted = adopt(&mut t, design, Q, known, B, refused).expect("an adoption");
        needs(&t, "adopt", adopted, &[(MAIN, ADOPT)]);
        known |= adopted;

        for (who, own, level) in [(Q, true, own_undo), (P, false, ANY)] {
            let level = [level, Caps::NONE][usize::from(design == Design::C3)];
            let back = restore(&mut t, design, who, known, B, &refuse, own).expect("a restore");
            needs(&t, "restore on MAIN", back, &[(MAIN, ADOPT.and(level))]);
        }

        let undone = undo_agent(&mut t, D, known).expect("an undo");
        needs(&t, "undo the agent", undone, &[(MAIN, ANY)]);
        let again = redo(&mut t, D, known | undone, undone).expect("a redo");
        needs(&t, "redo", again, &[(MAIN, ANY)]);

        // The C2 adoption brought a decline edit. An Undo covering it is guarded.
        let last = adopted.iter().last().expect("a receipt");
        let by_device = undo_adoption(&mut t, D, known, last);
        if design == Design::C2 {
            assert_eq!(by_device, Err(Reject::Unauthorized));
            let undone = undo_adoption(&mut t, P, known, last).expect("an undo");
            needs(&t, "undo an adoption", undone, &[(MAIN, ADOPT.and(ANY))]);
        } else {
            let undone = by_device.expect("an undo");
            needs(&t, "undo an adoption", undone, &[(MAIN, ANY)]);
        }

        // Not in §4: in C3 the copies are the adopter's own ops.
        let undone = undo_adoption(&mut t, Q, known, last).expect("an undo");
        let level = match design {
            Design::C2 => ADOPT.and(ANY),
            Design::C3 => OWN,
            _ => ANY,
        };
        needs(&t, "undo one's own adoption", undone, &[(MAIN, level)]);
    }
}

/// A wish finer than an intent (C4) or an op (C1): edits, which need `EDIT`.
#[test]
fn a_finer_decline_needs_edit_rights() {
    for (design, row) in [
        (Design::C1, TEXT),
        (Design::C1Ranges, ANY),
        (Design::C1Guarded, ANY),
        (Design::C2, TEXT),
        (Design::C4, TEXT),
    ] {
        let (mut t, proposed) = proposal(design);
        let kinds = vec![vec![Splice::One(insert(4, "34"))]];
        let ops = propose(&mut t, design, proposed, (B, DOC), kinds).expect("a proposal");
        let known = proposed | ops.iter().copied().collect();
        let half = [Piece { op: ops[0], k: 1 }];
        let declined = decline(&mut t, design, Q, known, B, &half).expect("a decline");
        needs(&t, "a finer decline", declined, &[(B, row)]);
    }
}

/// `E` of §4: the proposal holds an `Undo` of a person's op on `MAIN`.
#[test]
fn adopting_an_undo_of_a_persons_edit_needs_undo_any() {
    for design in Design::CANDIDATES {
        let (mut t, proposed) = proposal(design);
        let edited = write(
            &mut t,
            P,
            proposed,
            MAIN,
            DOC,
            Role::Person,
            vec![insert(0, "m")],
        );
        let edited = edited.expect("an edit")[0];
        let known = proposed.with(edited);
        let key = t.h.op(edited).key();
        let mut w = t.begin(A2, known, Purpose::Other);
        let draft = Draft::new(B, DOC, Role::Agent, Kind::Undo { key });
        let undo_of_p = t.write(&mut w, draft).expect("an undo on the proposal");
        let adopted = adopt(&mut t, design, Q, known.with(undo_of_p), B, &[]);
        let adopted = adopted.expect("an adoption");
        needs(&t, "adopt", adopted, &[(MAIN, ADOPT.and(ANY))]);
    }
}

/// An actor with an undo right alone undoes and redoes, and restores nothing.
#[test]
fn the_undo_right_alone_undoes() {
    for design in Design::CANDIDATES {
        let (mut t, proposed) = proposal(design);
        let refuse = part(&t, proposed, 1);
        let adopted = adopt(&mut t, design, Q, proposed, B, &refuse).expect("an adoption");
        let known = proposed | adopted;
        let kept = part(&t, proposed, 0)[0].op;
        let on_main = t.h.view(known, MAIN);
        let source_or_copy =
            on_main.filter(|i| i == kept || t.h.op(i).link.is_some_and(|l| l.source == kept));
        assert!(undo(&mut t, D, known, source_or_copy).is_ok());
        let restored = restore(&mut t, design, D, known, B, &refuse, false);
        assert_eq!(restored, Err(Reject::Unauthorized), "{design:?}");
    }
}

/// The uncover rule (`closing::uncovered`): the agent writes `1` and deletes
/// it, `Q` adopts both. Bringing `1` back takes `ADOPT`, by whichever op, and
/// whoever has it is then an approver of `1`. After that the undo right is
/// enough again.
#[test]
fn deleted_proposal_text_comes_back_with_adopt_only() {
    let design = Design::C1Guarded;
    let (mut t, proposed) = proposal(design);
    let first = part(&t, proposed, 0)[0];
    let gone = vec![vec![Splice::One(delete(2, 1))]];
    let gone = propose(&mut t, design, proposed, (B, DOC), gone).expect("a delete")[0];
    let known = proposed.with(gone);
    let known = known | adopt(&mut t, design, Q, known, B, &[]).expect("a receipt");
    let shows = |t: &Trace, v| t.h.main(v).text[&DOC].contains(&CharId { op: first.op, k: 0 });
    assert!(!shows(&t, known));

    // By an `Undo` of the delete.
    let refused = undo(&mut t, D, known, Set::one(gone));
    assert_eq!(refused, Err(Reject::Unauthorized));
    let by_p = undo(&mut t, P, known, Set::one(gone)).expect("P holds ADOPT");
    needs(
        &t,
        "undo the agent's delete",
        by_p,
        &[(MAIN, ADOPT.and(ANY))],
    );
    assert!(shows(&t, known | by_p));
    let review = t.review(design);
    // `Q` approved the insert, and the delete with it. `P` approved the text.
    assert_eq!(review.approvers(first, known | by_p).who, [P, Q]);

    // By a `Revert`, after both intents are undone, which `D` may do.
    let without = undo(&mut t, D, known, Set::one(first.op)).expect("an undo");
    let both = known | without;
    let both = both | undo(&mut t, D, both, Set::one(gone)).expect("an undo");
    assert!(!shows(&t, both));
    let refused = redo(&mut t, D, both, without);
    assert_eq!(refused, Err(Reject::Unauthorized));

    // `D` hides what `P` brought back, and may show it again.
    let known = known | by_p;
    let hidden = undo(&mut t, D, known, Set::one(first.op)).expect("an undo");
    let known = known | hidden;
    let again = redo(&mut t, D, known, hidden).expect("an approver showed it");
    needs(&t, "redo", again, &[(MAIN, ANY)]);
    assert!(shows(&t, known | again));
}

/// A later receipt extends the frontier. Its signer approves what it adds,
/// and not what was on `MAIN` before (DESIGN.md §5.1).
#[test]
fn a_later_receipt_approves_only_what_it_adds() {
    for design in Design::CANDIDATES {
        let (mut t, proposed) = proposal(design);
        let first = part(&t, proposed, 0)[0];
        let adopted = proposed | adopt(&mut t, design, Q, proposed, B, &[]).expect("a receipt");
        let late = vec![vec![Splice::One(insert(4, "3"))]];
        let late = propose(&mut t, design, adopted, (B, DOC), late).expect("a late op");
        let known = adopted | late.iter().copied().collect();
        let known = known | adopt(&mut t, design, P, known, B, &[]).expect("a receipt");
        let review = t.review(design);
        let who = |p: Piece| Vec::from_iter(review.approvers(p, known).who);
        assert_eq!(who(first), [Q], "{design:?}");
        assert_eq!(who(Piece { op: late[0], k: 0 }), [P], "{design:?}");
    }
}
