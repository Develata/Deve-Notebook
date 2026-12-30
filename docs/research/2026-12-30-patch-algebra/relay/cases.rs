use super::{Graph, Policy, signed::*};
use Action::*;
use Policy::*;

const ALICE: u8 = 11;
const BOB: u8 = 12;

pub fn increment(rule: Policy) {
    let mut g = Graph::new(rule);
    let pin_a = g.open(&[]);
    let pin_b = g.open(&[]);
    let agent = g.key(pin_a, ALICE, TEXT | OWN);
    let weak = g.key(pin_b, BOB, STAGE);
    let own = g.key(pin_b, BOB, STAGE | OWN);
    let strong = g.key(pin_b, BOB, STAGE | ANY);
    let separate = g.key(pin_b, BOB, ANY);
    let same = g.key(pin_b, ALICE, STAGE | OWN);
    let main = g.key(MAIN, BOB, ADOPT);
    let x = g.write(agent, &[pin_a], Put('仍'));
    let t = g.take(weak, &[pin_b], &[x]);
    let u = g.write(agent, &[x], Undo(x));
    g.expect(t, "仍");
    assert!(!g.nodes[&u].controls().next().unwrap().crossed);
    // No pooling. Both actors use the same device.
    g.deny(separate, &[t], &[u]);
    if rule == CrossOnly {
        let j = g.take(weak, &[t], &[u]);
        g.expect(j, "");
    } else {
        g.deny(weak, &[t], &[u]);
        g.deny(own, &[t], &[u]);
    }
    let k = g.take(same, &[t], &[u]);
    g.expect(k, "");
    let b = g.take(strong, &[t], &[u]);
    g.expect(b, "");
    if rule == EveryControl {
        g.deny(weak, &[b], &[u]);
    } else {
        let j = g.take(weak, &[b], &[u]);
        g.expect(j, "");
    }
    let r = g.take(main, &[], &[b]);
    g.expect(r, "");
    let mut edited = g.request(strong, &[t], &[u], &[], Import);
    edited.signature[0] ^= 1;
    g.reject(edited, "signature");
    let Entry::Step(mut mismatch) = g.request(strong, &[t], &[u], &[], Import).entry else {
        unreachable!()
    };
    g.reject(Packet::sign(8, Entry::Step(mismatch.clone())), "binding");
    mismatch.actor = ALICE;
    g.reject(Packet::sign(7, Entry::Step(mismatch)), "binding");
    let revoke = g.add(Packet::sign(0, Entry::Revoke(strong))).unwrap();
    g.reject(g.request(strong, &[t], &[u], &[revoke], Import), "revoked");
    let j = g.take(strong, &[t], &[u]);
    g.expect(j, "");
    let evidence = g
        .add(g.request(weak, &[pin_b], &[x], &[revoke, u], Import))
        .unwrap();
    g.expect(evidence, "仍");
    g.reject(g.request(strong, &[evidence], &[u], &[], Import), "revoked");
    g.check("increment");
}

pub fn prefix() {
    let mut g = Graph::new(FreshControl);
    let pin_a = g.open(&[]);
    let pin_b = g.open(&[]);
    let bob = g.key(pin_a, BOB, TEXT | OWN);
    let alice = g.key(pin_a, ALICE, TEXT | OWN);
    let weak = g.key(pin_b, ALICE, STAGE | OWN);
    let strong = g.key(pin_b, ALICE, STAGE | ANY);
    let bare = g.key(pin_b, ALICE, STAGE);
    let x = g.write(bob, &[pin_a], Put('仍'));
    let y = g.write(alice, &[x], Put('然'));
    let u = g.write(bob, &[y], Undo(x));
    let v = g.write(alice, &[u], Undo(y));
    let both = g.take(bare, &[pin_b], &[y]);
    g.expect(both, "然仍");
    let one = g.take(strong, &[both], &[u]);
    g.expect(one, "然");
    assert_eq!(g.frontier(&Set::from([v])), Set::from([u, v]));
    g.deny(weak, &[both], &[v]);
    let now = g.take(weak, &[one], &[v]);
    g.expect(now, "");
    g.deny(bare, &[one], &[v]);
    let w = g.write(alice, &[v], Revert(v));
    assert_eq!(g.frontier(&Set::from([w])), Set::from([u, w]));
    let restored = g.take(weak, &[now], &[w]);
    g.expect(restored, "然");
    let z = g.write(bob, &[w], Revert(u));
    assert_eq!(g.frontier(&Set::from([z])), Set::from([w, z]));
    g.deny(weak, &[restored], &[z]);
    let last = g.take(strong, &[restored], &[z]);
    assert_eq!(g.view(last), g.view(both));
    g.check("two authors");
}

// Tightness: two individually necessary checks on each of eight independent chains.
// Each distinguishing destination is itself signed. No arbitrary subset oracle.
pub fn width() {
    let mut g = Graph::new(FreshControl);
    let pin_a = g.open(&[]);
    let pin_b = g.open(&[]);
    let bob = g.key(pin_a, BOB, TEXT | OWN);
    let alice = g.key(pin_a, ALICE, TEXT | OWN);
    let bare = g.key(pin_b, ALICE, STAGE);
    let weak = g.key(pin_b, ALICE, STAGE | OWN);
    let strong = g.key(pin_b, ALICE, STAGE | ANY);
    let mut vis = Vec::new();
    let mut first = Vec::new();
    let mut heads = Vec::new();
    for _ in 0..8 {
        let x = g.write(bob, &[pin_a], Put('仍'));
        let y = g.write(alice, &[x], Put('然'));
        vis.push(y);
        let u = g.write(bob, &[y], Undo(x));
        first.push(u);
        heads.push(g.write(alice, &[u], Undo(y)));
    }
    let all: Set = heads.iter().copied().collect();
    let full = g.frontier(&all);
    assert_eq!(full, first.iter().chain(&heads).copied().collect());
    for i in 0..8 {
        for (base, omit, insufficient, enough, length) in [
            (vis[i], first[i], weak, strong, 2),
            (first[i], heads[i], bare, weak, 1),
        ] {
            let mut old = heads.clone();
            old[i] = base;
            let t = g.take(strong, &[pin_b], &old);
            assert_eq!(g.view(t).len(), length);
            g.deny(insufficient, &[t], &heads);
            let mut wrong: Set = full.difference(&g.nodes[&t].data).copied().collect();
            assert!(wrong.remove(&omit));
            assert_eq!(
                g.level(ALICE, &wrong, false),
                if length == 2 { OWN } else { 0 }
            );
            let ok = g.take(enough, &[t], &heads);
            g.expect(ok, "");
        }
    }
    g.check("width=8 necessary=16");
}

pub fn diamond(rule: Policy) {
    let mut g = Graph::new(rule);
    let author = g.key(MAIN, ALICE, TEXT | OWN);
    let m = g.write(author, &[], Put('仍'));
    let pin_a = g.open(&[m]);
    let pin_b = g.open(&[m]);
    let pin_c = g.open(&[m]);
    let pin_d = g.open(&[m]);
    let a = g.key(pin_a, ALICE, OWN);
    let b = g.key(pin_b, ALICE, STAGE | OWN);
    let c = g.key(pin_c, ALICE, STAGE | OWN);
    let d = g.key(pin_d, BOB, STAGE | ANY);
    let weak = g.key(MAIN, BOB, ADOPT | OWN);
    let high = g.key(MAIN, BOB, ADOPT | ANY);
    let low = g.key(MAIN, ALICE, ADOPT | OWN);
    let u = g.write(a, &[pin_a], Undo(m));
    let left = g.take(b, &[pin_b], &[u]);
    let right = g.take(c, &[pin_c], &[u]);
    let v = g.write(b, &[left], Revert(u));
    let w = g.write(c, &[right], Revert(u));
    g.expect(left, "");
    g.expect(right, "");
    let bc = g.take(b, &[v], &[w]);
    let cb = g.take(c, &[w], &[v]);
    let x = g.take(d, &[pin_d], &[bc]);
    let y = g.take(d, &[pin_d], &[cb]);
    let xy = g.take(d, &[x], &[cb]);
    let yx = g.take(d, &[y], &[bc]);
    for h in [bc, cb, x, y, xy, yx] {
        let mut scope = g.nodes[&h].carry.clone();
        scope.retain(|i| g.nodes[i].has_control());
        assert_eq!(scope, Set::from([u, v, w]));
        assert_eq!(g.level(BOB, &scope, true), ANY);
        assert_eq!(g.level(ALICE, &scope, true), OWN);
        g.expect(h, "仍");
        assert_eq!(g.view(h)[0].id.op, m);
    }
    let back = g.take(b, &[bc], &[cb]);
    g.expect(back, "仍");
    g.reject(g.request(high, &[], &[xy], &[], Import), "main gap");
    g.reject(g.request(author, &[x], &[], &[], Put('错')), "foreign base");
    g.reject(g.request(high, &[m], &[xy, x], &[], Import), "redundant");
    g.reject(g.request(high, &[m], &[bc, cb], &[], Import), "mixed");
    g.reject(g.request(d, &[x], &[y], &[], Import), "source line");
    g.reject(g.request(high, &[m], &[], &[v], Revert(v)), "outside");
    g.deny(weak, &[m], &[xy]);
    let r = g.take(low, &[m], &[x, y]);
    let s = g.take(high, &[m], &[xy]);
    assert_eq!(g.view(r), g.view(s));
    g.reject(g.request(author, &[r], &[], &[], Revert(v)), "rights");
    g.reject(g.request(low, &[r], &[], &[], Revert(r)), "target kind");
    let one = g.write(low, &[r], Revert(v));
    g.expect(one, "仍");
    let both = g.write(low, &[one], Revert(w));
    g.expect(both, "");
    let undo_one = g.write(low, &[both], Revert(one));
    g.expect(undo_one, "仍");
    g.deny(weak, &[s], &[xy]);
    g.check("diamond");
}

pub fn returning() {
    let mut g = Graph::new(FreshControl);
    let main = g.key(MAIN, ALICE, TEXT | ADOPT | OWN);
    let weak = g.key(MAIN, BOB, ADOPT);
    let high = g.key(MAIN, BOB, ADOPT | ANY);
    let m = g.write(main, &[], Put('仍'));
    let pin_a = g.open(&[m]);
    let pin_b = g.open(&[m]);
    let a = g.key(pin_a, ALICE, OWN | TEXT);
    let b = g.key(pin_b, ALICE, STAGE | TEXT | OWN);

    let u = g.write(a, &[pin_a], Undo(m));
    let first = g.take(b, &[pin_b], &[u]);
    let r = g.take(main, &[m], &[first]);
    let restored = g.write(main, &[r], Revert(u));
    g.expect(restored, "仍");
    g.deny(weak, &[restored], &[first]);
    let repeated = g.take(high, &[restored], &[first]);
    g.expect(repeated, "仍");
    let pin_c = g.open(&[r]);
    let c = g.key(pin_c, BOB, STAGE | ANY);
    let advance = g.take(b, &[pin_b], &[r]);
    let y = g.write(b, &[advance], Put('乙'));
    assert!(g.nodes[&y].carry.contains(&u));
    g.deny(weak, &[r], &[y]);
    let approved = g.take(high, &[r], &[y]);
    g.expect(approved, "乙");

    // The old A snapshot did not see u. B already carried it at r.
    let old = g.write(a, &[pin_a], Put('甲'));
    let direct = g.take(c, &[pin_c], &[old]);
    assert!(!g.nodes[&direct].carry.contains(&u));
    let ok = g.take(weak, &[r], &[direct]);
    let via = g.take(b, &[advance], &[old]);
    let indirect = g.take(c, &[pin_c], &[via]);
    assert!(g.nodes[&indirect].carry.contains(&u));
    g.deny(weak, &[r], &[indirect]);
    let approved = g.take(high, &[r], &[indirect]);
    g.expect(ok, "甲");
    assert_eq!(g.view(ok), g.view(approved));
    g.reject(g.request(high, &[r], &[direct], &[ok], Import), "review");
    g.check("returning");
}
