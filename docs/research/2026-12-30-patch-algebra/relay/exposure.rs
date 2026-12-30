#![forbid(unsafe_code)]
//! Realize a hypergraph of joint first shows in the existing bounded study.
#[allow(dead_code, reason = "Existing study API for grouped decisions")]
#[path = "../../../../experiments/adoption-model/tests/grouped/mod.rs"]
mod grouped;
#[allow(
    dead_code,
    reason = "Original kernel comparators for the bounded study"
)]
#[path = "../../../../experiments/adoption-model/tests/kernels/mod.rs"]
mod kernels;

use adoption_model::commands::{AGENT, P};
use adoption_model::op::{Branch, CharId, Dag, Set};
use adoption_model::rights::Caps;
use adoption_model::scenarios::{delete, insert};
use grouped::{Refusal, Study, key, replay::Replica};
use std::collections::BTreeSet;

const DOC: Dag = Dag::Text(None);
const OWN: Caps = Caps::UNDO_OWN;

#[derive(Default, Debug)]
struct Counts {
    families: usize,
    edges: usize,
    cuts: usize,
    pending: usize,
    hidden: usize,
}

fn vertices(n: u32, set: u32) -> impl Iterator<Item = u32> {
    (0..n).filter(move |&i| set & (1 << i) != 0)
}

fn build(n: u32, edges: &[u32], counts: &mut Counts) {
    let mut s = Study::new();
    let root = s.tip();
    let full = (1 << n) - 1;
    let chars = "字".repeat(edges.len());
    let put = s
        .write(
            root.fork(Branch(1)),
            key(AGENT, 0),
            Caps::TEXT,
            vec![(DOC, insert(0, &chars))],
        )
        .unwrap();
    let mut source = put;
    let target = |i| key(AGENT, i + 1);
    for (k, &e) in edges.iter().enumerate() {
        assert!(e.count_ones() >= 2);
        for i in vertices(n, e) {
            // One independent deletion per incidence, sharing the vertex's key.
            let d = s
                .write(put, target(i), Caps::TEXT, vec![(DOC, delete(k, 1))])
                .unwrap();
            source.data |= d.data;
            source.known |= d.known;
        }
    }
    let base = s.join(root, source, key(P, 1), Caps::ADOPT).unwrap();
    assert!(s.h.visible(base.data, DOC).is_empty());
    assert!(s.pending(base.known).is_empty());
    let mut paths = Vec::new();
    let mut elevated = s.clone();
    let mut approvals = Vec::new();
    for i in 0..n {
        let one = s
            .write(base, key(AGENT, 20 + i), OWN, s.undo(base, &[target(i)]))
            .unwrap();
        let event = *s.events.last().unwrap();
        assert_eq!(event.before, base.known);
        assert!(s.first_show(event).is_empty());
        assert!(s.pending(one.known).is_empty());
        assert_eq!(s.h.needs(event.parts.iter().next().unwrap()), OWN);
        paths.push(one.known - base.known);
        // Even an ADOPT grant on each separate invisible result does not clear it.
        let approved = elevated
            .write(
                base,
                key(AGENT, 20 + i),
                OWN.and(Caps::ADOPT),
                elevated.undo(base, &[target(i)]),
            )
            .unwrap();
        approvals.push(approved.known - base.known);
    }
    let mut minima = Vec::new();
    for mask in 0..=full {
        let expected: BTreeSet<_> = edges
            .iter()
            .enumerate()
            .filter(|(_, e)| **e & !mask == 0)
            .map(|(k, _)| CharId { op: 0, k })
            .collect();
        let extra = vertices(n, mask).fold(Set::EMPTY, |v, i| v | paths[i as usize]);
        let joined = s.main(base.known | extra);
        let visible: BTreeSet<_> = s.h.visible(joined.data, DOC).into_iter().collect();
        assert_eq!(visible, expected);
        assert_eq!(s.pending(joined.known), expected);
        let also = vertices(n, mask).fold(base.known, |v, i| v | approvals[i as usize]);
        assert_eq!(elevated.pending(also), expected);
        Replica::verify(&s, joined.data);
        if !expected.is_empty() {
            counts.pending += 1;
            if !minima.iter().any(|&z| z & !mask == 0) {
                minima.push(mask);
            }
        }
        if mask != 0 {
            let keys: Vec<_> = vertices(n, mask).map(target).collect();
            let rows = s.undo(base, &keys);
            let mut batch = s.clone();
            let attempt = batch.write(base, key(AGENT, 40), OWN, rows.clone());
            if expected.is_empty() {
                let ok = attempt.unwrap();
                assert!(batch.pending(ok.known).is_empty());
                assert!(batch.h.visible(ok.data, DOC).is_empty());
                Replica::verify(&batch, ok.data);
            } else {
                assert_eq!(attempt, Err(Refusal::FirstShow));
                assert_eq!(batch.h.len(), s.h.len());
                let cleared = batch
                    .write(base, key(AGENT, 40), OWN.and(Caps::ADOPT), rows)
                    .unwrap();
                assert_eq!(batch.first_show(*batch.events.last().unwrap()), expected);
                assert!(batch.pending(cleared.known).is_empty());
                Replica::verify(&batch, cleared.data);
            }
        }
        counts.cuts += 1;
    }
    assert_eq!(minima, edges);
    // Current display may become clean even when one delivery prefix wasn't.
    let all = s.tip();
    assert!(!s.pending(all.known).is_empty());
    let hidden = s
        .write(all, key(AGENT, 41), OWN, s.undo(all, &[key(AGENT, 0)]))
        .unwrap();
    assert!(s.pending(hidden.known).is_empty());
    assert!(s.h.visible(hidden.data, DOC).is_empty());
    Replica::verify(&s, hidden.data);
    counts.hidden += 1;
    counts.edges += edges.len();
    counts.families += 1;
}

fn main() {
    let mut total = Counts::default();
    for n in 2..=4 {
        let full = (1u32 << n) - 1;
        let options: Vec<_> = (1..=full).filter(|x| x.count_ones() >= 2).collect();
        let before = total.families;
        for mask in 1..(1 << options.len()) {
            let edges: Vec<_> = vertices(options.len() as u32, mask)
                .map(|i| options[i as usize])
                .collect();
            if edges.iter().fold(0, |s, &e| s | e) != full
                || edges
                    .iter()
                    .any(|&x| edges.iter().any(|&y| x != y && x & !y == 0))
            {
                continue;
            }
            build(n, &edges, &mut total);
        }
        println!(
            "width {n}: {} full-support antichains",
            total.families - before
        );
    }
    assert_eq!(
        (total.families, total.edges, total.cuts, total.pending),
        (93, 284, 1436, 618)
    );
    println!("through width four {total:?}");
    let triple: Vec<_> = (1u32..32).filter(|x| x.count_ones() == 3).collect();
    build(5, &triple, &mut total);
    build(8, &[255], &mut total);
    assert_eq!(
        (
            total.families,
            total.edges,
            total.cuts,
            total.pending,
            total.hidden
        ),
        (95, 295, 1724, 635, 95)
    );
    println!("including all triples at five and a single eight-way show {total:?}");
}
