//! Complete envelope membership, with distinct references for later redo.
//! The selector's output is explicit. No UI stack or grouping of keystrokes here.
use super::{Graph, signed::*};
use Action::*;

fn group(g: &Graph, grant: Id, dest: Id, actions: &[Action]) -> Packet {
    let p = g.request(grant, &[dest], &[], &[], Import);
    let Entry::Step(mut t) = p.entry else {
        unreachable!()
    };
    t.actions = actions.to_vec();
    Packet::sign(p.signer, Entry::Step(t))
}

pub fn run() {
    let mut g = Graph::new(Policy::FreshControl);
    let alice = 11;
    let agent = 12;
    let author = g.key(MAIN, alice, TEXT | OWN | ADOPT);
    let strong = g.key(MAIN, alice, ANY | ADOPT);
    let m = g.write(author, &[], Put('立'));
    let a = g.open(&[m]);
    let bob = g.key(a, agent, TEXT);
    let own = g.key(a, alice, TEXT | OWN);
    let all = g.key(a, alice, ANY);
    let y = g.write(bob, &[a], Put('成'));
    let last = g.write(own, &[y], Put('不'));
    g.expect(last, "不成立");
    let ordinary = g.write(own, &[last], Undo(last));
    let directed = g.write(all, &[last], Undo(y));
    g.expect(ordinary, "成立");
    g.expect(directed, "不立");
    let redo = g.write(all, &[directed], Revert(directed));
    assert_eq!(g.view(redo), g.view(last));

    // The first item is allowed. A failure on the second commits neither.
    let plan = [Undo(m), Undo(y)];
    g.reject(group(&g, own, last, &plan), "rights");
    g.reject(group(&g, all, last, &[Undo(m), Undo(m)]), "duplicate");
    g.reject(group(&g, all, last, &[Undo(m), Import]), "shape");
    g.reject(group(&g, all, last, &[]), "shape");
    let envelope = g.add(group(&g, all, last, &plan)).unwrap();
    let left = slot(envelope, 0);
    let right = slot(envelope, 1);
    g.expect(envelope, "不");
    assert_eq!(g.nodes[&envelope].items.len(), 2);
    let scope = &g.nodes[&envelope].carry;
    assert_eq!(g.level(alice, scope, false), ANY);
    assert_eq!(g.level(alice, scope, true), OWN);
    assert_eq!(g.frontier(&Set::from([envelope])), Set::from([envelope]));
    assert!(!g.nodes.contains_key(&left) && !g.nodes.contains_key(&right));

    let b = g.open(&[last]);
    let low = g.key(b, alice, STAGE | OWN);
    let high = g.key(b, alice, STAGE | ANY);
    g.deny(low, &[b], &[envelope]);
    g.reject(g.request(high, &[b], &[left], &[], Import), "missing");
    let taken = g.take(high, &[b], &[envelope]);
    g.expect(taken, "不");
    let r = g.take(author, &[m], &[taken]);
    g.expect(r, "不");

    g.reject(
        g.request(low, &[taken], &[], &[], Revert(envelope)),
        "target kind",
    );
    g.reject(g.request(low, &[taken], &[], &[], Revert(right)), "rights");
    let partial = g.write(low, &[taken], Revert(left));
    g.expect(partial, "不立");
    let final_b = g.write(high, &[partial], Revert(right));
    assert_eq!(g.view(last), g.view(final_b));
    let partial_main = g.take(author, &[r], &[partial]);
    g.expect(partial_main, "不立");
    g.deny(author, &[partial_main], &[final_b]);
    let full = g.take(strong, &[partial_main], &[final_b]);
    assert_eq!(g.view(last), g.view(full));

    let both = [Revert(left), Revert(right)];
    g.reject(group(&g, low, taken, &both), "rights");
    let once = g.add(group(&g, high, taken, &both)).unwrap();
    assert_eq!(g.view(last), g.view(once));
    let only_again = g.write(low, &[once], Revert(slot(once, 0)));
    g.expect(only_again, "不成");
    g.expect(r, "不");
    g.expect(envelope, "不");
    g.check("atomic + fork");
}
