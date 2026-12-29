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

// A. The caller owns the result. Its partial collection never escapes on Err.
fn screen<P: Iterator<Item = OpId>, E>(
    proposals: impl Fn() -> P,
    main: impl Iterator<Item = OpId>,
    mut covers: impl FnMut(OpId, OpId) -> Result<bool, E>,
    mut keep: impl FnMut(OpId),
) -> Result<(), E> {
    'next: for m in main {
        for q in proposals() {
            if covers(q, m)? {
                continue 'next;
            }
        }
        keep(m);
    }
    Ok(())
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
    // second read remains outside screen so that it may fail before any probe.
    pub(super) fn rows<E>(
        self,
        own: Vec<[u8; 32]>,
        main: impl FnOnce() -> Result<Vec<[u8; 32]>, E>,
        covers: impl FnMut(OpId, OpId) -> Result<bool, E>,
    ) -> Result<Frontier, E> {
        match self {
            KeepCollectors => {
                let proposals = || own.iter().copied().map(OpId);
                let mut heads: BTreeSet<_> = proposals().collect();
                screen(proposals, main()?.into_iter().map(OpId), covers, |m| {
                    heads.insert(m);
                })?;
                Ok(heads.into_iter().collect())
            }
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
        let mut heads: Vec<_> = proposals().collect();
        let main = main.iter().copied();
        match self {
            KeepCollectors => {
                screen(proposals, main, covers, |m| heads.push(m))?;
                Ok(heads.into_iter().collect())
            }
            OneBuffer => packed(heads, main, covers),
        }
    }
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
            Rows(p) => {
                let bytes = |heads: &Frontier| heads.iter().map(|id| id.0).collect();
                p.rows(bytes(own), || Ok(bytes(main)), covers)
            }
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

#[test]
fn every_probe_can_fail() {
    let mut tables = 0;
    let mut faults = 0;
    for a in 0..=3 {
        for b in 0..=3 {
            let q: Vec<_> = (0..a).map(|i| OpId::from_u64(1 + i)).collect();
            let m: Vec<_> = (0..b).map(|i| OpId::from_u64(11 + i)).collect();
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
                for adapter in ADAPTERS {
                    for fail in 0..=trace.len() {
                        let mut visits = 0;
                        let covers = |p, id| {
                            let &(pair, answer) = trace.get(visits).unwrap_or_else(|| {
                                panic!("unexpected probe at a={a}, b={b}, mask={mask}, {adapter:?}")
                            });
                            assert_eq!((p, id), pair);
                            visits += 1;
                            if visits == fail + 1 {
                                Err(pair)
                            } else {
                                Ok(answer)
                            }
                        };
                        let result = adapter.select(&own, &main, covers);
                        if let Some(&(pair, _)) = trace.get(fail) {
                            assert_eq!(result, Err(pair));
                            assert_eq!(visits, fail + 1);
                        } else {
                            assert_eq!(result.as_ref(), Ok(&expected));
                            assert_eq!(visits, trace.len());
                        }
                    }
                }
            }
        }
    }
    for plan in [KeepCollectors, OneBuffer] {
        assert_eq!(
            plan.rows(vec![[1; 32]], || Err("main"), |_, _| panic!()),
            Err("main")
        );
    }
    assert_eq!((tables, faults), (689, 3302));
    println!("{tables} tables, {faults} probe failures for each of 2 plans x 2 inputs");
}
