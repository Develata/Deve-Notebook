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
