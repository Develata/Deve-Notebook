//! One durable folder transaction with two ops and records in three
//! tables. The parent's oracle also feeds the frames to its plain ledger.
use super::{harness::frame, support::Signed};
use deve_ledger::store::{self, Clock, DeviceSignError, FramePlan, Store, folder::*};
use deve_model::{ActorId, NodeId, Op};

struct Plan<'a>(&'a [Signed]);

impl FramePlan for Plan<'_> {
    fn frame_count(&self) -> usize {
        self.0.len()
    }

    fn body(&self, index: usize) -> store::Result<Op> {
        Ok(self.0[index].op.clone())
    }

    fn sign(&mut self, index: usize, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        let row = &self.0[index];
        assert_eq!(body, row.body);
        Ok(row.signature)
    }
}

pub fn run(store: &mut Store, frames: &[Signed], clock: Clock<'_>) {
    let outcome = store
        .write_folder(clock, |_, _, changes| {
            let doc = NodeId([0x24; 32]);
            changes.set(
                [7; 16],
                &Folder {
                    attached: true,
                    path: b"/notes".to_vec(),
                    root: FileId {
                        inode: 1,
                        birth: None,
                    },
                    strategy: Strategy::Exchange,
                    can_ask: true,
                    identity: true,
                    author: ActorId([0xa5; 32]),
                    halt: None,
                    answer: Answer::None,
                    run: [8; 16],
                    next: None,
                },
            )?;
            let bytes = b"save in a killed host";
            changes.set((doc, Fingerprint::of(bytes).hash), &Kept(bytes.to_vec()))?;
            Ok(Write::Entry {
                plan: Plan(frames),
                frame_budget: u64::MAX,
                value: (),
            })
        })
        .unwrap();
    let Outcome::Done((), Some(commit)) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(commit.admissions.len(), frames.len());
    for (admitted, signed) in commit.admissions.iter().zip(frames) {
        assert_eq!(admitted.id, signed.id);
    }
}

pub fn wires(ops: &[Signed]) -> Vec<Vec<u8>> {
    ops.iter().map(frame).collect()
}
