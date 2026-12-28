use epoch_model::{
    Kind::*,
    delivery::{Reply, State::*},
    epoch::{Fault, Rule, eligible},
    scenario::Trace,
    *,
};

fn grant(signer: u8) -> Op {
    Op::new(Grant(signer, true), 0)
}

fn write(g: Id, k: Kind, parents: Set) -> Op {
    Op::new(k, parents).by(1 + g as u8, 1).under(g).with(bit(g))
}

fn revoke(g: Id) -> Op {
    Op::new(Revoke(g), bit(g))
}

fn two() -> Trace {
    let mut t = Trace::new(Rule::Main);
    t.push(grant(1));
    t.push(grant(2));
    t
}

#[test]
fn only_admitted_revocations_count_and_only_for_their_grant() {
    let mut t = two();
    t.push(grant(1)); // a second grant of the very same key
    let x = t.push(write(0, Ins(0, "x"), 0));
    t.push(write(2, Ins(0, "y"), 0).by(1, 1));
    assert_eq!(
        t.offer(revoke(0).signed(2)),
        Reply::New(Rejected(Error::Unauthorized))
    );
    assert_eq!(
        t.offer(Op::new(Revoke(x), bit(x))),
        Reply::New(Rejected(Error::Structure))
    );
    assert_eq!(t.offer(Op::new(Barrier, 0)), Reply::UnknownRules);
    let missing = t.log.len();
    t.log.push(grant(3));
    let r = Op::new(Revoke(0), bit(0) | bit(missing));
    assert_eq!(t.offer(r), Reply::New(Parked));
    assert_eq!(t.replica.read().unwrap().main.string(), "xy");
    assert_eq!(
        t.replica.receive(missing, grant(3).into()),
        Reply::New(Applied)
    );
    t.compare();
    assert_eq!(t.replica.read().unwrap().main.string(), "y");
    assert_eq!(t.replica.with(|s| s == Late), bit(x));
    assert_eq!(
        t.replica.receive(x, t.log[x].into()),
        Reply::Duplicate(Late)
    );
    assert_eq!(
        t.offer(write(0, Ins(0, "!"), bit(x)).with(bit(missing + 1))),
        Reply::New(Rejected(Error::Unauthorized))
    );
    assert!(!t.replica.compact(0));
    t.compare();
}

#[test]
fn four_wrong_classifiers() {
    let mut t = two();
    let x = t.push(write(0, Ins(0, "x"), 0));
    let y = t.push(write(0, Ins(1, "y"), bit(x)));
    t.push(revoke(0));
    // An auth edge to y brings both back without using either as a text parent.
    t.push(write(1, Ins(0, "a"), 0).with(bit(1) | bit(y)));
    assert_eq!(t.offer(write(0, Ins(0, "z"), 0)), Reply::New(Late));
    t.compare();
    let want = judge::eligible(&t.log, t.replica.valid(), 0, Rule::Main);
    assert_eq!(want, 0b11_1111);
    for (fault, wrong) in [
        (Fault::NoPasts, want & !(bit(x) | bit(y))),
        (Fault::ApplyLate, want | bit(6)),
        (Fault::RevocationsOnly, bit(0) | bit(4)),
    ] {
        let got = eligible(t.h(), 0, Rule::Main, fault);
        assert_eq!(got, wrong);
        assert_ne!(got, want);
    }
    // Mutant: freeze each ID's classification at its first admission.
    // With the same log, deliver z before or after the revocation.
    let mut frozen = vec![];
    for order in [[0, 1, 2, 3, 4, 5, 6], [0, 1, 2, 3, 6, 5, 4]] {
        let mut a = two();
        a.log = t.log.clone();
        let mut first = a.main();
        for &i in &order[2..] {
            if a.replica.receive(i, t.log[i].into()) == Reply::New(Applied) {
                first |= bit(i);
            }
            a.compare();
        }
        assert_eq!(a.main(), want);
        frozen.push(first);
    }
    assert_eq!(frozen, [want, want | bit(6)]);
}

#[test]
fn seen_is_not_signed_and_an_empty_anchor_can_restore_more_than_it_names() {
    let mut t = two();
    let x = t.push(write(0, Ins(0, "x"), 0));
    assert_eq!(t.replica.read().unwrap().main.string(), "x");
    // The owner saw x. The governance cut contains no text.
    t.push(revoke(0));
    assert_eq!(t.replica.read().unwrap().main.string(), "");
    assert_eq!(t.replica.fetch(x).unwrap().op, t.log[x]);
    let a = t.push(write(1, Anchor(0, None), 0).with(bit(1) | bit(x)));
    let obs = t.replica.read().unwrap();
    assert_eq!(obs.main.string(), "x");
    assert_eq!(obs.anchors[&a].string(), "");
    t.push(revoke(1));
    assert_eq!(t.replica.read().unwrap().late, bit(x) | bit(a));
    // Valid under B5, unlike the narrower root program in sync.
    t.push(grant(3).with(bit(x)));
    assert_eq!(t.replica.read().unwrap().main.string(), "x");
    t.compare();
}

#[test]
fn a_dependency_cannot_select_a_range_or_adopt_a_proposal() {
    let mut t = two();
    let x = t.push(write(0, Ins(0, "xy"), 0));
    let p = t.push(write(0, Ins(2, "p"), bit(x)).proposal());
    t.push(revoke(0));
    let a = t.push(
        write(1, Anchor(bit(p), None), 0)
            .with(bit(1) | bit(p))
            .proposal(),
    );
    // A proposal-only witness suffices to restore MAIN text, but the
    // proposal content itself is still outside the MAIN branch view.
    let obs = t.replica.read().unwrap();
    assert_eq!(obs.late, 0);
    assert_eq!(obs.main.string(), "xy");
    assert_eq!(obs.anchors[&a].string(), "xyp");
    t.compare();
}

#[test]
fn second_missing_revocation_defeats_a_single_grant_cutoff() {
    let mut a = two();
    a.push(grant(3)); // only continuing writer
    a.push(revoke(0));
    let second = a.log.len();
    a.log.push(revoke(1)); // issued, withheld from a
    let mut observer = a.clone();
    observer.replica.receive(second, a.log[second].into());
    // Both compromised grants sign on old bases after the cutoff.
    let x = a.log.len();
    assert_eq!(a.offer(write(0, Ins(0, "x"), 0)), Reply::New(Late));
    let y = a.push(write(1, Ins(1, "y"), bit(x)));
    assert_eq!(a.replica.read().unwrap().main.string(), "xy");
    assert_eq!(observer.offer(a.log[x]), Reply::New(Late));
    assert_eq!(observer.offer(a.log[y]), Reply::New(Late));
    // A has the first revocation, and only uses its own Main.
    let z = write(2, Ins(2, "z"), bit(y));
    assert_eq!(z.deps() & !a.main(), 0);
    a.push(z);
    observer.push(z);
    assert_eq!(observer.replica.read().unwrap().main.string(), "xyz");
    a.replica.receive(second, a.log[second].into());
    assert_eq!(a.main(), observer.main());
    a.compare();
    observer.compare();
}

#[test]
fn delayed_live_edit_versus_a_seal_covering_the_writer() {
    let mut t = two();
    let x = t.push(write(0, Ins(0, "x"), 0));
    let a = t.push(write(1, Ins(1, "a"), bit(x))); // made while away
    let r = t.push(revoke(0));
    let mut peer = two();
    peer.log = t.log.clone();
    for i in [r, x, a] {
        peer.replica.receive(i, t.log[i].into());
        peer.compare();
        assert_eq!(peer.main() & bit(x) != 0, i == a);
    }
    // C2 with a narrow cut would also exclude a. Such a vote breaks
    // the continuing writer's floor. A cut covering a covers x too.
    let narrow = bit(0) | bit(1) | bit(r);
    let wide = t.h().all;
    assert_eq!(eligible(t.h(), narrow, Rule::Ledger, Fault::None), narrow);
    assert_eq!(eligible(t.h(), wide, Rule::Ledger, Fault::None), wide);
}

#[test]
fn late_controls_and_their_revival_are_not_a_filter_on_final_pixels() {
    let mut t = two();
    let i = t.push(write(1, Ins(0, "ab"), 0));
    let u = t.push(write(0, Undo(2, 1), bit(i)));
    assert_eq!(t.replica.read().unwrap().main.string(), "");
    t.push(revoke(0));
    assert_eq!(t.replica.read().unwrap().main.string(), "ab");
    let v = t.push(write(1, Revert(bit(u)), bit(u)));
    let obs = t.replica.read().unwrap();
    assert_eq!(obs.late, 0);
    assert_eq!(obs.main.controls[&v].1, bit(i));
    let redo = t.log.len();
    assert_eq!(t.offer(write(0, Revert(bit(v)), bit(v))), Reply::New(Late));
    assert_eq!(t.replica.read().unwrap().main.string(), "ab");
    t.push(write(1, Anchor(bit(redo), None), 0).with(bit(1) | bit(redo)));
    let obs = t.replica.read().unwrap();
    assert_eq!(obs.main.undone[&i], bit(u));
    assert_eq!(obs.main.string(), "");
    t.compare();
}

#[test]
fn mixed_intent_undo_keeps_its_exact_replay_past() {
    let mut t = two();
    let x = t.push(write(0, Ins(0, "x"), 0));
    let y = t.push(write(0, Ins(0, "y"), 0));
    let u = t.push(write(1, Undo(1, 1), bit(x)));
    t.push(revoke(0));
    assert_eq!(t.replica.read().unwrap().late, bit(y));
    // A second witness deletes y on its own base. The undo of x
    // cannot now extend to the rest of the same intent.
    let d = t.push(write(1, Del(0, 1), bit(y)));
    assert_eq!(t.h().rows[&d].targets, [(y, 0)]);
    t.push(write(1, Undo(2, 1), bit(d)));
    let v = t.replica.read().unwrap().main;
    assert_eq!(v.controls[&u].1, bit(x));
    assert_eq!(v.string(), "y");
    t.compare();
}

#[test]
fn promotion_restores_creation_and_heights_through_undone_moves() {
    let mut t = two();
    let c = t.push(write(0, Move(None, ROOT, "c"), 0));
    let u = t.push(write(0, Undo(1, 1), bit(c)).tree());
    let m = t.push(write(0, Move(Some(c), ROOT, "m"), bit(u)));
    t.push(revoke(0));
    assert!(t.replica.read().unwrap().main.tree.is_empty());
    let n = t.push(write(1, Move(Some(c), ROOT, "n"), bit(c)));
    assert_eq!(t.replica.read().unwrap().main.tree[&c].1, "n");
    t.push(write(1, Anchor(bit(m), None), 0).with(bit(1) | bit(m)));
    assert_eq!((t.h().rows[&m].height, t.h().rows[&n].height), (3, 2));
    let v = t.replica.read().unwrap().main;
    assert_eq!(v.undone[&c], bit(u));
    assert_eq!(v.tree[&c].1, "m");
    // Recomputing height after contracting the unseen controls ties m
    // with n and wrongly lets the higher ID win.
    let mut wrong = t.h().clone();
    wrong.rows.get_mut(&m).unwrap().height = 2;
    assert_eq!(wrong.view(t.main()).tree[&c].1, "n");
    t.compare();
}

#[test]
fn an_empty_horizon_does_not_guarantee_a_representable_undo() {
    // A text Undo of one intent at the exact base of concurrent inserts.
    // The writer's grant is in their past. No extra auth edge is needed.
    let bytes = |heads: usize| 141 + 32 + 32 + 32 * heads + 32 + 16;
    assert!(bytes(32_760) <= 1 << 20);
    assert!(bytes(32_761) > 1 << 20);
}
