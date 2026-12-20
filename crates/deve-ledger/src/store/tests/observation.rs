//! Unit-test-only witnesses. Do not put extra probes on the benchmark path.
use super::*;
use std::cell::Cell;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Work {
    admission_reads: usize,
    intents: usize,
    index_ops: usize,
    grants: usize,
}

thread_local! {
    static WORK: Cell<Work> = Cell::default();
    static HOOK_CALLS: Cell<Option<usize>> = const { Cell::new(None) };
}

pub(in crate::store) fn put(tab: Tab) {
    let mut work = WORK.get();
    match tab {
        Tab::Intents => work.intents += 1,
        Tab::ReachLOp | Tab::ReachROp => work.index_ops += 1,
        Tab::Grants => work.grants += 1,
        _ => return,
    }
    WORK.set(work);
}

pub(in crate::store) fn admission_read() {
    let mut work = WORK.get();
    work.admission_reads += 1;
    WORK.set(work);
}

// Only the unarmed hook's own dynamic extent must be allocation-free.
// The command, redb and callbacks can all legitimately allocate.
pub(in crate::store) fn check_allocations() -> Option<impl Drop> {
    struct Check(allocations::Counts);
    impl Drop for Check {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                let after = allocations::snapshot();
                assert_eq!(
                    after.allocations, self.0.allocations,
                    "unarmed hook allocated"
                );
                assert_eq!(after.frees, self.0.frees, "unarmed hook freed memory");
            }
        }
    }
    HOOK_CALLS.set(Some(HOOK_CALLS.get()? + 1));
    Some(Check(allocations::snapshot()))
}

struct GrantPlan(Op);

impl FramePlan for GrantPlan {
    fn frame_count(&self) -> usize {
        1
    }
    fn body(&self, _: usize) -> Result<Op> {
        Ok(self.0.clone())
    }
    fn sign(&mut self, _: usize, body: &[u8]) -> std::result::Result<[u8; 64], DeviceSignError> {
        Ok(sign_op(&[1; 32], body))
    }
}

fn prepare_command() -> impl FnOnce() {
    let directory = Directory::new();
    let root_key = public_key(&[1; 32]);
    let descriptor = Descriptor {
        root_key,
        nonce: [0; 16],
    };
    let repo = repo_id(&root_key, &descriptor.nonce);
    let clock = &|| Some(1);
    let mut store =
        Store::create(&directory.0, &descriptor, repo, Options::default(), clock).unwrap();
    let parent = grant_body(repo, root_key, 1);
    let wire = encode_frame(&parent, &sign_op(&[1; 32], &parent));
    assert_eq!(
        store.deliver(&wire, clock).unwrap(),
        Response::New(State::Admitted)
    );
    let mut op = crate::decode_body(&grant_body(repo, root_key, 2))
        .unwrap()
        .op;
    op.parents = [crate::op_id(&parent)].into();
    let key = codec::RequestKey {
        creating_key: root_key,
        request_id: [1; 16],
    };
    move || {
        WORK.take();
        let answer = store
            .settle_command(key, repo, [2; 32], clock, |_| {
                Ok(Prepared::Plan {
                    plan: GrantPlan(op),
                    detail: codec::Detail::None.into(),
                })
            })
            .unwrap();
        assert!(
            matches!(
                answer,
                CommandSettlement::Settled {
                    commit: Some(_),
                    ..
                }
            ),
            "{answer:?}"
        );
        store.close().unwrap();
        drop(directory);
    }
}

#[test]
fn unarmed_command_hooks_do_not_allocate() {
    let command = prepare_command();
    HOOK_CALLS.set(Some(0));
    let (_, counts) = with_hook_counts(command);
    let checks = HOOK_CALLS.take().unwrap();
    assert!(counts.barriers > 0 && counts.boundaries > 0);
    assert!(checks >= (counts.barriers + counts.boundaries) as usize);
}

#[test]
fn unarmed_counter_and_replay_calls_do_not_allocate() {
    use super::super::{crash, testkit, testkit::profile};
    let id = deve_model::OpId([0; 32]);
    let before = allocations::snapshot();
    let (_, counts) = with_hook_counts(|| {
        let _phase = Point::ViewReplayBegin.enter();
        crash::row(Target::Tree);
        testkit::load_frame();
        testkit::kernel_replay();
        testkit::trusted_replay();
        testkit::kernel_load_counters(Default::default());
        testkit::stored_row_predicate();
        testkit::dependency_frame(id);
        testkit::judgment_kernel(Default::default(), Default::default());
        testkit::chunk_access();
        assert!(!testkit::counting_judgment());
        profile::decode(|| ());
        profile::materialize(None, || ());
        profile::query(|| {
            testkit::replay_past_read(id, id, QueryWork::default());
            ((), QueryWork::default())
        });
        #[cfg(feature = "store-metrics")]
        profile::log_range(|| ());
    });
    assert_eq!(allocations::snapshot().allocations, before.allocations);
    assert_eq!(counts.boundaries, 2);
    assert_eq!(
        counts.profile_log_range,
        u64::from(cfg!(feature = "store-metrics"))
    );
    assert_eq!(counts.profile_active, 3 + counts.profile_log_range);
}

#[test]
fn preflight_and_index_enclose_only_their_store_work() {
    use Point::*;
    // The grant's intent is projected immediately before reach::admit,
    // and its grant row is projected immediately afterwards.
    with_point_observer(
        |point, _| match point {
            CommandPreflightBegin => {
                WORK.take();
            }
            CommandPreflightEnd => assert_eq!(WORK.take().admission_reads, 1),
            IndexAdmissionBegin => assert_eq!(WORK.take().intents, 1),
            IndexAdmissionEnd => assert_eq!(
                WORK.take(),
                Work {
                    index_ops: 2,
                    ..Work::default()
                }
            ),
            _ => {}
        },
        prepare_command(),
    );
    assert_eq!(WORK.take().grants, 1);
}
