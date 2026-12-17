use super::*;
use deve_ledger::store::{FramePlan, Prepared, StoreError};

#[path = "../../src/command/graph.rs"]
mod graph;

// The raw settlement seam supplies a real writer cut. This probe never
// returns a plan to the store.
struct Probe;
impl FramePlan for Probe {
    fn frame_count(&self) -> usize {
        unreachable!()
    }
    fn body(&self, _: usize) -> deve_ledger::store::Result<Op> {
        unreachable!()
    }
    fn sign(&mut self, _: usize, _: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        unreachable!()
    }
}

#[test]
fn covers_through_built_ops() {
    let db = Db::host();
    let mut e = db.engine();
    let answer = e
        .settle_command(req("K", 1), repo("R1"), [1; 32], CLOCK, |cut| {
            let mut graph = graph::Graph::default();
            let mut op = world().get("t0").op.clone();
            let g = id(&fixture("gH"));
            op.signer = key("K");
            op.grant = Some(g);
            let c = world().id("c0");
            let g1 = world().id("g1");
            let witnesses = [g1, c, g].into();
            op.auth_deps = graph.auth_deps(&cut, &op.parents, &witnesses)?;
            assert_eq!(op.auth_deps, [c, g].into());
            let first = graph.build(&cut, &op, true)?.unwrap();
            op.parents = [first].into();
            op.auth_deps = graph.auth_deps(&cut, &op.parents, &witnesses)?;
            assert!(op.auth_deps.is_empty());
            let second = graph.build(&cut, &op, true)?.unwrap();
            assert_eq!(cut.header(second)?, None);
            for id in [second, first, g, g1, c] {
                assert!(graph.covers_l(&cut, second, id)?);
            }
            assert!(!graph.covers_l(&cut, second, world().id("m1"))?);
            Ok(Prepared::<Probe>::Unrecorded(Code::ClockUnavailable))
        })
        .unwrap();
    assert_eq!(
        answer,
        CommandSettlement::Unrecorded(Code::ClockUnavailable)
    );
}

#[test]
fn g9_and_missing_dependency_precede_signing() {
    let db = Db::host();
    let mut e = db.engine();
    let answer = e.settle_command::<Probe>(req("K", 2), repo("R1"), [2; 32], CLOCK, |cut| {
        let mut graph = graph::Graph::default();
        let mut op = world().get("m1").op.clone();
        op.parents = (1..=32768).map(OpId::from_u64).collect();
        assert_eq!(
            graph.build(&cut, &op, false)?.unwrap_err(),
            Detail::BaseNotRepresentable {
                dag: Target::Tree,
                exact_parent_count: 32768,
                required_bytes: encode(&op).len() as u64,
                limit: 1 << 20,
            }
        );
        op.parents = [OpId::from_u64(123)].into();
        graph.build(&cut, &op, false)?.unwrap();
        panic!("missing dependency accepted")
    });
    assert!(matches!(answer, Err(StoreError::StoreCorrupt(_))));
    assert!(matches!(e.repo_status(), Err(StoreError::StoreStopped)));
    let e = db.reopen(e);
    assert_eq!(
        e.request_status(req("K", 2), [2; 32]).unwrap(),
        RequestStatus::Unknown
    );
}
