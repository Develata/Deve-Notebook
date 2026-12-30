//! Two small models of the same fallible v1 selection, independent of receipt,
//! branch admission, transaction and delivery-cache policies.
use deve_ledger::store::{Reader, StoreError};
use deve_model::{Frontier, OpId};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Plan {
    KeepCollectors,
    OneBuffer,
}
use Plan::*;

// A. Build the result here. Callers supply names and a query, never a sink.
// The two monomorphizations use owned standard containers. Even the prefix
// before a failed probe stays private and is dropped by the error return.
fn screen<H, P, M, E>(
    proposals: impl Fn() -> P,
    main: impl FnOnce() -> Result<M, E>,
    mut covers: impl FnMut(OpId, OpId) -> Result<bool, E>,
) -> Result<Frontier, E>
where
    H: FromIterator<OpId> + Extend<OpId> + IntoIterator<Item = OpId>,
    P: Iterator<Item = OpId>,
    M: Iterator<Item = OpId>,
{
    let mut heads = H::from_iter(proposals());
    'next: for m in main()? {
        for q in proposals() {
            if covers(q, m)? {
                continue 'next;
            }
        }
        heads.extend([m]);
    }
    Ok(heads.into_iter().collect())
}

// B. The input prefix remains the *only* source of proposals.
fn packed<E>(
    mut ids: Vec<OpId>,
    main: impl Iterator<Item = OpId>,
    mut covers: impl FnMut(OpId, OpId) -> Result<bool, E>,
) -> Result<Frontier, E> {
    let a = ids.len();
    'next: for m in main {
        for &q in &ids[..a] {
            if covers(q, m)? {
                continue 'next;
            }
        }
        ids.push(m);
    }
    Ok(ids.into_iter().collect())
}

impl Plan {
    // Model the two suffix reads, in their original order. The owner of the
    // second read can fail before any probe.
    pub(super) fn rows<E>(
        self,
        own: Vec<[u8; 32]>,
        main: impl FnOnce() -> Result<Vec<[u8; 32]>, E>,
        covers: impl FnMut(OpId, OpId) -> Result<bool, E>,
    ) -> Result<Frontier, E> {
        match self {
            KeepCollectors => screen::<BTreeSet<OpId>, _, _, _>(
                || own.iter().copied().map(OpId),
                || Ok(main()?.into_iter().map(OpId)),
                covers,
            ),
            OneBuffer => packed(
                own.into_iter().map(OpId).collect(),
                main()?.into_iter().map(OpId),
                covers,
            ),
        }
    }

    pub(super) fn sets<E>(
        self,
        own: &Frontier,
        main: &Frontier,
        covers: impl FnMut(OpId, OpId) -> Result<bool, E>,
    ) -> Result<Frontier, E> {
        let proposals = || own.iter().copied();
        match self {
            KeepCollectors => {
                screen::<Vec<OpId>, _, _, _>(proposals, || Ok(main.iter().copied()), covers)
            }
            OneBuffer => packed(proposals().collect(), main.iter().copied(), covers),
        }
    }
}

// Match disk::Rows::suffixes: the range length is not known beforehand.
pub(super) fn suffixes(heads: &Frontier) -> Vec<[u8; 32]> {
    let mut names = Vec::new();
    for id in heads.iter() {
        names.push(id.0);
    }
    names
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Adapter {
    Rows(Plan),
    Sets(Plan),
}
use Adapter::*;

pub(super) const ADAPTERS: [Adapter; 4] = [
    Rows(KeepCollectors),
    Sets(KeepCollectors),
    Rows(OneBuffer),
    Sets(OneBuffer),
];

impl Adapter {
    fn select<E>(
        self,
        own: &Frontier,
        main: &Frontier,
        covers: impl FnMut(OpId, OpId) -> Result<bool, E>,
    ) -> Result<Frontier, E> {
        match self {
            Rows(p) => p.rows(suffixes(own), || Ok(suffixes(main)), covers),
            Sets(p) => p.sets(own, main, covers),
        }
    }

    // The raw sets are supplied by the signed input fixture, never by the
    // observed visible result. Public covers_r also checks admission.
    pub(super) fn read(
        self,
        rd: &Reader,
        own: &Frontier,
        main: &Frontier,
    ) -> Result<Frontier, StoreError> {
        rd.at_cut(|cut| {
            self.select(own, main, |q, m| {
                cut.covers_r(q, m)?
                    .ok_or(StoreError::StoreCorrupt("missing study head"))
            })
        })
    }
}

// fail == trace.len() is the successful path. Every other run must return
// the injected pair unchanged and cannot issue any following probe.
fn check_trace(
    own: &Frontier,
    main: &Frontier,
    expected: &Frontier,
    trace: &[((OpId, OpId), bool)],
) {
    for adapter in ADAPTERS {
        for fail in 0..=trace.len() {
            let mut visits = 0;
            let result = adapter.select(own, main, |p, id| {
                assert!(
                    visits <= fail && visits < trace.len(),
                    "unexpected probe at {visits} for {adapter:?}"
                );
                let (pair, answer) = trace[visits];
                assert_eq!((p, id), pair);
                visits += 1;
                if visits - 1 == fail {
                    Err(pair)
                } else {
                    Ok(answer)
                }
            });
            if let Some(&(pair, _)) = trace.get(fail) {
                assert_eq!(result, Err(pair));
                assert_eq!(visits, fail + 1);
            } else {
                assert_eq!(result.as_ref(), Ok(expected));
                assert_eq!(visits, trace.len());
            }
        }
    }
}

#[test]
fn every_probe_can_fail() {
    let mut total = 0;
    // All proposals first, all MAIN first, and both alternating orders.
    for (first_q, first_m, stride) in [(1, 11, 1), (11, 1, 1), (1, 2, 2), (2, 1, 2)] {
        let mut tables = 0;
        let mut faults = 0;
        for a in 0..=3 {
            for b in 0..=3 {
                let q: Vec<_> = (0..a)
                    .map(|i| OpId::from_u64(first_q + stride * i))
                    .collect();
                let m: Vec<_> = (0..b)
                    .map(|i| OpId::from_u64(first_m + stride * i))
                    .collect();
                let own = q.iter().copied().collect();
                let main = m.iter().copied().collect();
                for mask in 0..1_u16 << (a * b) {
                    tables += 1;
                    let mut trace = Vec::new();
                    let mut want = q.clone();
                    for (j, &id) in m.iter().enumerate() {
                        let hit = (0..q.len()).find(|&i| mask & (1 << (j * q.len() + i)) != 0);
                        if hit.is_none() {
                            want.push(id);
                        }
                        let n = hit.map_or(q.len(), |i| i + 1);
                        trace.extend(
                            q[..n]
                                .iter()
                                .enumerate()
                                .map(|(i, &p)| ((p, id), Some(i) == hit)),
                        );
                    }
                    let expected: Frontier = want.into_iter().collect();
                    faults += trace.len();
                    check_trace(&own, &main, &expected, &trace);
                }
            }
        }
        total += faults * ADAPTERS.len();
        assert_eq!((tables, faults), (689, 3302));
    }
    for plan in [KeepCollectors, OneBuffer] {
        assert_eq!(
            plan.rows(vec![[1; 32]], || Err("main"), |_, _| panic!()),
            Err("main")
        );
    }
    assert_eq!(total, 52_832);
    println!("4 ID layouts x 689 tables, {total} injected probe failures");
}
