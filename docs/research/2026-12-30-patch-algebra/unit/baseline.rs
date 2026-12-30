//! Ask the unmodified engine for both command receipts and all eight observable cuts.
use crate::{fixture::*, signed::*};
use deve_core::{At, Engine};
use deve_model::{NodeId, OpId, Target};

pub(super) fn check(e: &mut Engine, nodes: [NodeId; 4], base: [OpId; 3], at: At, bits: u8) {
    let [d, other, a, b] = nodes;
    page(
        e,
        d,
        at.clone(),
        if bits & 1 == 0 { "仍" } else { "" },
        base[0],
    );
    page(
        e,
        other,
        at.clone(),
        if bits & 2 == 0 { "乙" } else { "" },
        base[1],
    );
    parents(e, at, a, b, bits & 4 != 0);
}

pub(super) fn run() -> Vec<u8> {
    let name = "overlap";
    let (mut e, nodes, past) = pair(name);
    let [p, _, _] = past;
    let x = submit(&mut e, 5, undo(base(114, [p]), 101));
    assert_eq!(x.op_count, 1);
    check(&mut e, nodes, past, At::Tip, 1);
    let all = submit(&mut e, 6, undo(base(114, past), 101));
    assert_ne!(x.key, all.key);
    assert_ne!(x.digest, all.digest);
    assert_eq!(all.op_count, 3);
    let [d, other, _, _] = nodes;
    let heads = [Target::Doc(d), Target::Doc(other), Target::Tree].map(|target| {
        all.inline_ops
            .iter()
            .map(|op| op.id)
            .find(|&id| read(&e, id).target == target)
            .unwrap()
    });
    assert_eq!(heads[0], x.inline_ops[0].id);
    assert!(x.inline_ops[0].new);
    assert_eq!(
        all.inline_ops
            .iter()
            .filter(|r| !r.new)
            .map(|r| r.id)
            .collect::<Vec<_>>(),
        [heads[0]]
    );
    let size: usize = heads
        .iter()
        .map(|&id| {
            e.test_reader()
                .at_cut(|c| c.original(id, <[u8]>::len))
                .unwrap()
                .unwrap()
        })
        .sum();
    let mut e = reopen(e, name);
    for bits in 0..8 {
        let mut cut = past;
        for (j, id) in cut.iter_mut().enumerate() {
            if bits & (1 << j) != 0 {
                *id = heads[j];
            }
        }
        check(&mut e, nodes, past, At::Frontier(cut.into()), bits);
    }
    let redo = submit(&mut e, 7, redo(base(115, heads), &[x.inline_ops[0].id]));
    assert_eq!(redo.op_count, 1);
    let mut e = reopen(e, name);
    check(&mut e, nodes, past, At::Tip, 6);
    check(&mut e, nodes, past, At::Frontier(heads.into()), 7);
    println!(
        "v1 narrow+whole: same left ID, after cancelling it mask=6, three frames {size} bytes"
    );
    let seed = read(&e, p);
    // Fixed public dictionary for the three scopes, including the previously skipped move.
    let mut dictionary = b"\0\0unit/base/1".to_vec();
    dictionary.extend(seed.repo.0);
    dictionary.extend(seed.branch.0);
    dictionary.extend(seed.author.0);
    dictionary.extend(seed.signer.0);
    dictionary.extend(seed.grant.unwrap().0);
    dictionary.extend(seed.intent.0);
    for head in past {
        dictionary.extend(head.0);
    }
    e.close().unwrap();
    dictionary
}
