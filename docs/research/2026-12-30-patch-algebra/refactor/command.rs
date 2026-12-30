//! Query the real writer before Core can reduce its result to the selected base.
use deve_core::Engine;
use deve_ledger::{
    public_key,
    store::{
        CommandReads, CommandSettlement, DeviceSignError, FramePlan, Prepared, RequestStatus,
        StoreError, codec::RequestKey,
    },
};
use deve_model::{BranchId, Frontier, Op, Target, code::Code};

// The successful probe ends with an unrecorded result. No signing plan exists.
enum NoFrames {}
impl FramePlan for NoFrames {
    fn frame_count(&self) -> usize {
        match *self {}
    }
    fn body(&self, _: usize) -> Result<Op, StoreError> {
        match *self {}
    }
    fn sign(&mut self, _: usize, _: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        match *self {}
    }
}

pub(super) fn heads(
    e: &mut Engine,
    target: Target,
    branch: BranchId,
    probes: usize,
) -> Result<Frontier, StoreError> {
    let store = e.test_store();
    let key = RequestKey {
        creating_key: public_key(&[3; 32]),
        request_id: [251; 16],
    };
    let digest = [251; 32];
    let mut got = None;
    let mut expected = store.command_reads();
    expected.heads += 1;
    expected.membership += probes as u64;
    let result = store.settle_command(key, store.repo(), digest, &|| Some(1000), |cut| {
        let answer = cut.heads(target, branch);
        assert_eq!(
            cut.reads(),
            CommandReads {
                heads: 1,
                membership: probes as u64,
                ..Default::default()
            }
        );
        got = Some(answer?);
        // Use the ledger's ordinary unrecorded route as a rollback sentinel.
        Ok(Prepared::<NoFrames>::Unrecorded(Code::ClockUnavailable))
    });
    assert_eq!(store.command_reads(), expected);
    assert!(matches!(
        result?,
        CommandSettlement::Unrecorded(Code::ClockUnavailable)
    ));
    assert_eq!(store.request_status(key, digest)?, RequestStatus::Unknown);
    Ok(got.expect("the writer must enter preparation"))
}
