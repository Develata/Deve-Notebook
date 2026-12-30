//! Fixed inputs to the existing Study. No changes to the judge or replay kernels.
use crate::grouped::{Pin, Refusal, Study, key, replay::Replica};
use crate::summary::{Facts, Record, all_versions};
use adoption_model::commands::{AGENT, P, Q};
use adoption_model::op::{Actor, Branch, Dag, Ix, Kind, Piece, Set};
use adoption_model::rights::Caps;
use adoption_model::scenarios::insert;
use std::collections::BTreeSet;

const DOC: Dag = Dag::Text(None);
const ADOPT: Caps = Caps::ADOPT;
const ANY: Caps = Caps::UNDO_ANY;
const OWN: Caps = Caps::UNDO_OWN;
const BOTH: Caps = ANY.and(ADOPT);
const SOURCE: Branch = Branch(1);

fn new_key(s: &Study, who: Actor) -> adoption_model::op::Key {
    key(who, s.h.len() as u32 + 1)
}

fn put(s: &mut Study, at: Pin, actor: Actor, k: Kind) -> Pin {
    s.write(at, new_key(s, actor), Caps::ALL, vec![(DOC, k)])
        .unwrap()
}

fn refuse(s: &mut Study, at: Pin, actor: Actor, p: Piece) -> Pin {
    put(s, at, actor, Kind::Decline { pieces: vec![p] })
}

fn take(s: &mut Study, dest: Pin, source: Pin, who: Actor, grant: Caps) -> Pin {
    s.join(dest, source, new_key(s, who), grant).unwrap()
}

fn flip(s: &mut Study, at: Pin, i: Ix, who: Actor, grant: Caps) -> Pin {
    s.write(at, new_key(s, who), grant, s.cancel(Set::one(i)))
        .unwrap()
}

fn event(s: &Study) -> Ix {
    s.events.last().unwrap().parts.iter().next().unwrap()
}

fn text(s: &Study, at: Pin) -> String {
    s.h.string(&s.h.visible(at.data, DOC))
}

fn row(s: &Study, p: Piece, v: Pin) -> Record {
    Facts::new(s, p).scan(s, v.known)
}

fn setup(word: &str) -> (Study, Pin, Pin, Piece) {
    let mut s = Study::new();
    let root = s.tip();
    let source = put(&mut s, root.fork(SOURCE), AGENT, insert(0, word));
    (s, root, source, Piece { op: 0, k: 0 })
}

fn duplicate() {
    let (mut s, root, source, x) = setup("仍");
    let a = take(&mut s, root, source, P, ADOPT);
    let b = take(&mut s, root, source, Q, ADOPT);
    let combined = s.main(a.known | b.known);
    assert_eq!(a.data, b.data);
    assert_eq!(combined.data, source.data);
    assert_eq!(text(&s, combined), "仍");
    let first = row(&s, x, a);
    let second = row(&s, x, b);
    assert_eq!(first.join(first), first);
    assert_eq!(first.join(second), second.join(first));
    assert_eq!(
        first.join(second).attribution(true),
        (Set::one(1).with(2), false)
    );
    for (left, right) in [(a, b), (b, a)] {
        let z = (right.known - left.known).iter().next().unwrap();
        assert_eq!(s.h.adopted(z) - left.data, Set::EMPTY);
        assert_eq!(s.review().newly_adopted(z), Set::one(0));
    }
    // Undo-adoption uses original primary keys. It never removes a receipt.
    let undo = s.undo(a, &[s.h.op(0).key()]);
    let hidden = s.write(a, new_key(&s, P), ANY, undo).unwrap();
    let both = s.main(hidden.known | b.known);
    assert_eq!(text(&s, both), "");
    assert_eq!(s.h.receipts(both.known).len(), 2);
    assert_eq!(
        row(&s, x, both).attribution(s.review().acts(x, both.known)),
        (Set::EMPTY, false)
    );
    let w = event(&s);
    let shown = flip(&mut s, both, w, P, ANY);
    assert_eq!(text(&s, shown), "仍");
    assert_eq!(row(&s, x, shown).eligible, Set::one(1).with(2));
    for pin in [a, b, combined, hidden, both, shown] {
        Replica::verify(&s, pin.data);
    }
    println!(
        "shared primary, two approvals, key undo + redo {:?}",
        all_versions(&s, &[x])
    );
}

// z[0..n] are independent approvals of the same insert by ONE actor.
// A receipt of the refusal has only the indicated earlier approvals in its past.
// The last approval sees all of them, restores the insert and dominates every vote.
fn lower_bound(n: u32, mask: u32) -> Set {
    let (mut s, root, source, x) = setup("仍");
    let k = take(&mut s, root, source, P, ADOPT);
    let mut known = k.known;
    let mut all = k.known;
    let mut independent = Set::EMPTY;
    let mut removed = Set::EMPTY;
    for j in 0..n {
        let t = take(&mut s, root, source, P, ADOPT);
        all |= t.known;
        let z = event(&s);
        independent = independent.with(z);
        if mask & (1 << j) != 0 {
            known |= t.known;
            removed = removed.with(z);
        }
    }
    let d = refuse(&mut s, source, Q, x);
    let decline = event(&s);
    let base = s.main(known);
    let r = take(&mut s, base, d, Q, ADOPT);
    let joined = s.main(all | r.known);
    for weak in [ANY, OWN.and(ADOPT)] {
        let try_restore = s.write(joined, new_key(&s, P), weak, s.cancel(Set::one(decline)));
        assert_eq!(try_restore, Err(Refusal::Rights));
    }
    let z = flip(&mut s, joined, decline, P, BOTH);
    let last = event(&s);
    assert_eq!(text(&s, z), "仍");
    assert!(!s.disputed(x, z.known));
    let by_actor = s.review().approvers(x, z.known);
    assert_eq!(by_actor.who, [P]);
    assert!(!by_actor.joint);
    let answer = row(&s, x, z);
    assert_eq!(answer.deciding, Set::one(last));
    assert_eq!(answer.releasing, independent.with(1).with(last));
    assert_eq!(answer.eligible, (independent - removed).with(last));
    let stale = row(&s, x, s.main(all));
    assert_eq!(answer.join(stale), answer);
    assert_ne!(answer.eligible | stale.eligible, answer.eligible);
    if removed != independent {
        assert_ne!(answer.releasing & answer.deciding, answer.eligible);
    }
    if n == 3 && mask == 3 {
        println!("stale branch {:?}", all_versions(&s, &[x]));
    }
    answer.eligible & independent
}

fn checked_take(s: &mut Study, dest: Pin, source: Pin, who: Actor) -> Pin {
    let before = s.tip();
    for weak in [ADOPT, ADOPT.and(OWN), ANY] {
        assert_eq!(
            s.join(dest, source, new_key(s, who), weak),
            Err(Refusal::Rights)
        );
        assert_eq!(s.tip(), before);
    }
    take(s, dest, source, who, BOTH)
}

// Two independent refusals can cover the same scalar, or different scalars.
// The moves back to MAIN are separate, checked receipts on concurrent cuts.
fn branches(same: bool, prior_keep: bool) {
    let (mut s, root, source, x) = setup("仍然");
    let y = Piece { k: 1, ..x };
    let first = refuse(&mut s, source, P, x);
    let second = refuse(&mut s, first, Q, if same { x } else { y });
    let first_main = if prior_keep {
        take(&mut s, root, source, P, ADOPT)
    } else {
        root
    };
    let base = take(&mut s, first_main, second, Q, ADOPT);
    let initial = 3;
    assert_eq!(row(&s, x, base).releasing, Set::one(initial));
    if prior_keep {
        assert_eq!(row(&s, x, first_main).eligible, Set::one(initial));
        assert!(row(&s, x, base).eligible.is_empty());
    }
    let left = flip(&mut s, base.fork(Branch(2)), 1, P, ANY);
    let u = event(&s);
    let right = flip(&mut s, base.fork(Branch(3)), 2, Q, ANY);
    let v = event(&s);
    assert_eq!(
        s.join(root, left, new_key(&s, P), BOTH),
        Err(Refusal::WrongSource)
    );
    assert_eq!(s.tip().data, base.data);
    let a = checked_take(&mut s, base, left, P);
    let ra = event(&s);
    let b = checked_take(&mut s, base, right, Q);
    let rb = event(&s);
    let both = s.main(a.known | b.known);
    assert_eq!(text(&s, base), if same { "然" } else { "" });
    assert_eq!(text(&s, a), if same { "然" } else { "仍" });
    assert_eq!(text(&s, b), "然");
    assert_eq!(text(&s, both), "仍然");
    let before = row(&s, x, both);
    assert_eq!(before, row(&s, x, a).join(row(&s, x, b)));
    assert!(s.disputed(x, both.known));
    assert_eq!(s.disputed(y, both.known), !same);
    let expected = if same {
        (Set::one(initial).with(ra).with(rb), true)
    } else {
        (Set::one(ra), false)
    };
    assert_eq!(before.attribution(true), expected);
    if same {
        for one in [a, b] {
            assert!(!s.review().acts(x, one.known));
            assert!(!s.disputed(x, one.known));
        }
    }
    // Settling the dispute and causing the release need not name the same approval.
    let other = put(&mut s, both.fork(Branch(4)), AGENT, insert(2, "。"));
    let settled = take(&mut s, both, other, Q, ADOPT);
    assert!(!s.disputed(x, settled.known));
    assert_eq!(row(&s, x, settled).attribution(true), expected);
    assert_eq!(row(&s, x, settled).deciding, Set::one(event(&s)));
    // A source-only cancellation is private until a fresh approval. The old
    // crossing remains in scope even though the source has cancelled it.
    let change = flip(&mut s, left, u, P, ANY);
    let redo = event(&s);
    assert_eq!(text(&s, s.tip()), "仍然。");
    let imported = checked_take(&mut s, settled, change, P);
    let receipt = event(&s);
    assert_eq!(s.h.adopted(receipt), Set::one(u).with(redo));
    assert_eq!(s.review().newly_adopted(receipt), Set::one(redo));
    assert_eq!(text(&s, imported), "然。");
    assert!(s.h.state(imported.data).effective.has(v));
    assert_eq!(text(&s, both), "仍然");
    // On the next import only a primary is new. The grant must still cover
    // all old crossings. Both u and the now effective redo are old.
    let plain = put(&mut s, change, P, insert(0, "甲"));
    let added = event(&s);
    let more = checked_take(&mut s, imported, plain, P);
    assert_eq!(s.review().newly_adopted(event(&s)), Set::one(added));
    assert_eq!(s.h.needs(event(&s)), BOTH);
    assert!(text(&s, more).contains('甲'));
    let pieces = [x, y, Piece { op: u, k: 0 }, Piece { op: v, k: 0 }];
    println!(
        "forked refusals same={same}, prior={prior_keep} {:?}",
        all_versions(&s, &pieces)
    );
}

// Each fork hides both original keys in one event, then re-enables one.
// The approved local pictures have disjoint visible sets. Unioning the
// pictures would predict both visible, but each still has a live blocker.
fn partial() {
    let (mut s, root, left, x) = setup("仍");
    let source = put(&mut s, left, AGENT, insert(1, "然"));
    let y = Piece {
        op: event(&s),
        k: 0,
    };
    let base = take(&mut s, root, source, P, ADOPT);
    let keys = [s.h.op(x.op).key(), s.h.op(y.op).key()];
    let mut versions = Vec::new();
    let mut remaining = Set::EMPTY;
    for (j, who) in [P, Q].into_iter().enumerate() {
        let fork = base.fork(Branch(2 + j as u8));
        let hidden = s
            .write(fork, new_key(&s, who), ANY, s.undo(fork, &keys))
            .unwrap();
        let pair = hidden.data - base.data;
        assert_eq!(pair.len(), 2);
        let pick = s.slots(pair, keys[j]);
        let slot = pick.iter().next().unwrap();
        assert!(!s.whole(base.known.with(slot)));
        remaining |= pair - pick;
        let restored = flip(&mut s, hidden, slot, who, ANY);
        let accepted = checked_take(&mut s, base, restored, who);
        assert_eq!(text(&s, accepted), ["仍", "然"][j]);
        versions.push(accepted);
    }
    let both = s.main(versions[0].known | versions[1].known);
    assert_eq!(text(&s, both), "");
    assert_eq!(s.h.state(both.data).undone, source.data);
    for p in [x, y] {
        assert!(!s.review().acts(p, both.known));
        assert_eq!(
            s.review().status(p, both.known),
            adoption_model::review::Status::Adopted
        );
    }
    let restore = s.cancel(remaining);
    assert_eq!(restore.len(), 2);
    assert_eq!(
        s.write(both, new_key(&s, P), ANY, restore.clone()),
        Err(Refusal::Rights)
    );
    let restored = s.write(both, new_key(&s, P), BOTH, restore).unwrap();
    assert_eq!(text(&s, restored), "仍然");
    let last = event(&s);
    for p in [x, y] {
        assert_eq!(row(&s, p, restored).deciding, Set::one(last));
        assert!(row(&s, p, restored).eligible.has(last));
    }
    for v in [base, versions[0], versions[1], both, restored] {
        Replica::verify(&s, v.data);
    }
    println!("two partial redos {:?}", all_versions(&s, &[x, y]));
}

// Two receipts can name the SAME cancellation, or two separately issued
// cancellations with identical target and effect. Cancelling u separates them.
fn same_target(shared: bool) {
    let (mut s, root, source, x) = setup("仍");
    let denied = refuse(&mut s, source, P, x);
    let d = event(&s);
    let base = take(&mut s, root, denied, P, ADOPT);
    let left = flip(&mut s, base.fork(Branch(2)), d, P, ANY);
    let u = event(&s);
    let right = if shared {
        left
    } else {
        flip(&mut s, base.fork(Branch(3)), d, P, ANY)
    };
    let v = event(&s);
    assert_eq!(u == v, shared);
    let a = checked_take(&mut s, base, left, P);
    let ra = event(&s);
    let b = checked_take(&mut s, base, right, Q);
    let rb = event(&s);
    let both = s.main(a.known | b.known);
    let approvals = Set::one(ra).with(rb);
    assert_eq!(row(&s, x, both).eligible, approvals);
    assert_eq!(text(&s, both), "仍");
    assert_eq!(both.data - base.data, Set::one(u).with(v));
    let undo_receipt = s.cancel(Set::one(ra));
    assert_eq!(
        s.write(both, new_key(&s, P), BOTH, undo_receipt),
        Err(Refusal::BadBatch)
    );
    let after = flip(&mut s, both, u, P, BOTH);
    assert_eq!(text(&s, after), if shared { "" } else { "仍" });
    let active = s.review().acts(x, after.known);
    assert_eq!(active, !shared);
    let live = s.h.state(after.data).effective;
    assert!(!live.has(u));
    assert_eq!(live.has(v), !shared);
    assert_eq!(live.has(d), shared);
    let (sources, joint) = row(&s, x, after).attribution(active);
    assert_eq!(sources, if shared { Set::EMPTY } else { approvals });
    assert!(!joint);
    println!(
        "same target shared={shared} {:?}",
        all_versions(&s, &[x, Piece { op: u, k: 0 }])
    );
}

// A refusal depends on the proposal, NOT on a concurrent approval already
// present at this receiver. Clearing the receiver's candidates loses a name.
fn late_refusal() {
    let (mut s, root, source, x) = setup("仍");
    let keep = take(&mut s, root, source, P, ADOPT);
    let k = event(&s);
    let rejected = refuse(&mut s, source, Q, x);
    let d = event(&s);
    let refuse = take(&mut s, root, rejected, Q, ADOPT);
    let r = event(&s);
    let merged = s.main(keep.known | refuse.known);
    assert!(!s.h.past(r).has(k));
    assert!(s.disputed(x, merged.known));
    let pending = row(&s, x, merged);
    assert_eq!(pending.deciding, Set::one(k).with(r));
    assert_eq!(pending.eligible, Set::one(k));
    assert!(!s.review().acts(x, merged.known));
    assert_eq!(pending.attribution(false).0, Set::EMPTY);
    let after = flip(&mut s, merged, d, Q, BOTH);
    let z = event(&s);
    let settled = row(&s, x, after);
    assert_eq!(text(&s, after), "仍");
    assert!(!s.disputed(x, after.known));
    assert_eq!(settled.deciding, Set::one(z));
    assert_eq!(settled.attribution(true), (Set::one(k).with(z), false));
    println!("late refusal {:?}", all_versions(&s, &[x]));
}

pub fn run() {
    late_refusal();
    duplicate();
    same_target(true);
    same_target(false);
    branches(true, false);
    branches(true, true);
    branches(false, false);
    partial();
    for n in 0..=8 {
        let labels: BTreeSet<_> = (0..1 << n).map(|mask| lower_bound(n, mask)).collect();
        assert_eq!(labels.len(), 1 << n);
    }
    println!("lower bound: 511 histories, 256 distinct projected answers at width eight");
}
