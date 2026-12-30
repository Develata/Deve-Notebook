//! Counterexamples from the internal review. Every edit uses a signed original.
use super::{Graph, signed::*};
use Action::*;
use Policy::*;

const ALICE: u8 = 11;
const BOB: u8 = 12;

pub fn run() {
    baseline(Restart);
    baseline(FreshControl);
    evidence();
    first_cover();
    later_return();
}

fn baseline(rule: Policy) {
    let mut g = Graph::new(rule);
    let a = g.open(&[]);
    let b = g.open(&[]);
    let edit = g.key(a, ALICE, TEXT | OWN);
    let weak = g.key(b, BOB, STAGE);
    let text = g.key(b, BOB, TEXT);
    let strong = g.key(b, BOB, STAGE | ANY);
    let approve = g.key(MAIN, BOB, ADOPT);
    let x = g.write(edit, &[a], Put('仍'));
    let t = g.take(weak, &[b], &[x]);
    let u = g.write(edit, &[x], Undo(x));
    let r = g.take(approve, &[], &[u]);
    g.expect(t, "仍");
    g.expect(r, "");
    let request = g.request(text, &[r], &[], &[], Put('乙'));
    if rule == Restart {
        let y = g.add(request).unwrap();
        let z = g.write(text, &[t, y], Put('丙'));
        g.expect(z, "丙乙");
    } else {
        g.reject(request, "foreign base");
        g.reject(g.request(text, &[], &[], &[], Put('乙')), "foreign base");
        g.deny(text, &[t], &[r]);
        g.deny(weak, &[t], &[r]);
        let q = g.take(strong, &[b], &[r]);
        g.expect(q, "");
        let together = g.take(weak, &[t, q], &[u]);
        g.expect(together, "");
        let z = g.write(text, &[t, q], Put('丙'));
        g.expect(z, "丙");
        let from_t: Set = g.nodes[&z]
            .data
            .difference(&g.nodes[&t].data)
            .copied()
            .collect();
        assert_eq!(g.level(BOB, &from_t, false), ANY);
        // A change of rule cannot import packets from the permissive trial.
        let Entry::Step(mut wrong) = g.request(text, &[t], &[], &[], Put('乙')).entry else {
            unreachable!()
        };
        wrong.rule = Restart;
        g.reject(Packet::sign(7, Entry::Step(wrong)), "rules");
        // A new fork may start at an arbitrary off-line cut with a different identity.
        let fresh = g.open(&[t]);
        g.reject(
            g.request(text, &[fresh], &[], &[], Put('乙')),
            "foreign base",
        );
        g.expect(fresh, "仍");
    }
    g.check("new base");
}

fn evidence() {
    let mut g = Graph::new(FreshControl);
    let owner = g.key(MAIN, ALICE, TEXT);
    let weak = g.key(MAIN, BOB, ADOPT);
    let m = g.write(owner, &[], Put('仍'));
    let pin = g.open(&[m]);
    let a = g.key(pin, ALICE, TEXT | OWN);
    let u = g.write(a, &[pin], Undo(m));
    let old = g.add(g.request(a, &[pin], &[], &[u], Put('甲'))).unwrap();
    let legacy = g.old_slice(old);
    assert_eq!(legacy, Set::from([old, u]));
    assert_eq!(g.level(BOB, &legacy, true), ANY);
    assert!(!g.nodes[&old].data.contains(&u));
    let r = g.take(weak, &[m], &[old]);
    g.expect(r, "甲仍");
    g.deny(weak, &[m], &[old, u]);
    let high = g.key(MAIN, BOB, ADOPT | ANY);
    let other = g.take(high, &[m], &[old, u]);
    g.expect(other, "甲");
    // Filtering a previously compressed all-control frontier loses u.
    let joint = g.write(a, &[u, old], Undo(old));
    assert_eq!(g.frontier(&Set::from([joint])), Set::from([joint]));
    assert!(!g.nodes[&joint].controls().next().unwrap().crossed);
    assert!(g.nodes[&joint].carry.contains(&u));
    g.deny(weak, &[m], &[joint]);
    g.check("different membership");
}

fn first_cover() {
    let mut g = Graph::new(FreshControl);
    let a = g.open(&[]);
    let b = g.open(&[]);
    let agent = g.key(a, ALICE, TEXT | OWN);
    let yes = g.key(b, ALICE, STAGE | OWN);
    let weak = g.key(b, BOB, STAGE);
    let x = g.write(agent, &[a], Put('仍'));
    let u = g.write(agent, &[x], Undo(x));
    let v = g.write(agent, &[u], Put('甲'));
    let w = g.write(agent, &[u], Put('乙'));
    let one = g.take(yes, &[b], &[v]);
    let both = g.take(weak, &[one], &[w]);
    g.deny(weak, &[b], &[w]);
    let other = g.take(yes, &[b], &[w]);
    let reverse = g.take(yes, &[other], &[v]);
    let grouped = g.take(yes, &[b], &[w, v]);
    assert_eq!(g.view(both), g.view(reverse));
    assert_eq!(g.view(both), g.view(grouped));
    g.check("first cover");
}

// Same current MAIN text and approval level. Query the prior B after that approval.
fn later_return() {
    let mut g = Graph::new(FreshControl);
    let main = g.key(MAIN, ALICE, TEXT | OWN | ADOPT);
    let weak = g.key(MAIN, BOB, ADOPT);
    let high = g.key(MAIN, BOB, ADOPT | ANY);
    let m = g.write(main, &[], Put('仍'));
    let a = g.open(&[m]);
    let f = g.open(&[m]);
    let b = g.open(&[m]);
    let c = g.open(&[m]);
    let undo = g.key(a, ALICE, OWN);
    let edit = g.key(f, ALICE, TEXT);
    let bk = g.key(b, ALICE, STAGE | OWN);
    let ck = g.key(c, ALICE, STAGE | OWN);
    let u = g.write(undo, &[a], Undo(m));
    let y = g.write(edit, &[f], Put('甲'));
    let mut final_views = Vec::new();
    for (left, right) in [(u, y), (y, u)] {
        let via = g.take(bk, &[b], &[left]);
        let direct = g.take(ck, &[c], &[right]);
        let all = g.take(ck, &[direct], &[via]);
        assert_eq!(g.level(ALICE, &g.nodes[&all].carry, true), OWN);
        let r = g.take(main, &[m], &[all]);
        g.expect(r, "甲");
        let returned = g.take(bk, &[b], &[r]);
        let level = g.level(BOB, &g.nodes[&returned].carry, true);
        let again = if left == u {
            assert_eq!(level, ANY);
            g.deny(weak, &[r], &[returned]);
            g.take(high, &[r], &[returned])
        } else {
            assert_eq!(level, 0);
            g.take(weak, &[r], &[returned])
        };
        final_views.push(g.view(again));
    }
    assert_eq!(final_views[0], final_views[1]);
    g.check("delayed distinction");
}
