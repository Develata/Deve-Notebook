//! Every candidate is derived by an independent ledger/settlement replay.
//! Raw controls also pin redb table bytes after those model assertions pass.

use crate::cases::{self, FINAL, Scenario, Step, Work, refs};
use crate::harness::ledger;
use crate::model::{Model, Rows};
use crate::persistent::{
    Directory, NO_TIME, compare_derived, compare_ledger, dag_branch, delivery_value, fingerprint,
    heads, table_value, versioned,
};
use crate::protocol::{Content, Input, Progress};
use crate::support::repo;
use deve_ledger::store::codec::{Outcome, RequestKey};
use deve_ledger::store::{
    CrashCut, Limits, RequestStatus, Settlement, Store, StoreInspection, inspect_store_copy,
};
use deve_ledger::{Ledger, State, op_id, parse_frame};
use deve_model::{BranchId, Op, OpId};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const REQUEST_TABLES: [&str; 4] = ["requests", "request_chunks", "rejected_seen", "claim_ops"];
const PRIMARY_TABLES: [&str; 8] = [
    "meta",
    "ops",
    "dag_log",
    "pending_frames",
    "requests",
    "request_chunks",
    "rejected_seen",
    "aliases",
];
pub type Tables = BTreeMap<String, Rows>;

fn limits(options: Limits) -> [u64; 3] {
    [options.events, options.chars, options.parent_links]
}

pub fn inspect(path: &Path) -> StoreInspection {
    let copy = Directory::new();
    let destination = copy.0.join(FINAL);
    fs::copy(path.join(FINAL), &destination).unwrap();
    inspect_store_copy(&destination, repo("R1")).unwrap()
}

fn snapshot(store: &Store, names: &Tables) -> Tables {
    let read = store.test_read().unwrap();
    names
        .keys()
        .map(|name| (name.clone(), read.table_rows(name).unwrap()))
        .collect()
}

pub fn assert_tables(store: &Store, tables: &Tables) {
    assert!(
        snapshot(store, tables) == *tables,
        "reopen changed observed tables"
    );
}

fn compare_requests(store: &Store, model: &Model) {
    let view = store.test_read().unwrap();
    for (name, expected) in REQUEST_TABLES.into_iter().zip(model.request_rows()) {
        assert_eq!(view.table_rows(name).unwrap(), expected, "{name}");
    }
}

fn ancestry(reference: &Ledger, op: &Op, replay: bool) -> BTreeSet<OpId> {
    let mut todo: Vec<_> = op.parents.iter().copied().collect();
    if !replay {
        todo.extend(op.auth_deps.iter().copied());
    }
    let mut seen = BTreeSet::new();
    while let Some(id) = todo.pop() {
        if reference.state(&id) != Some(State::Admitted) || !seen.insert(id) {
            continue;
        }
        let parent = reference.op(&id).unwrap();
        todo.extend(parent.parents.iter().copied());
        if !replay {
            todo.extend(parent.auth_deps.iter().copied());
        }
    }
    seen
}

fn compare_index(store: &Store, model: &Model) {
    let read = store.test_read().unwrap();
    let reference = &model.ledger;
    let ids: Vec<_> = reference.ops().map(|(id, _)| id).collect();
    // Small histories test the full Cartesian product. Large paging
    // fixtures exercise every op against its complete past and a fixed
    // spread of unrelated IDs, as well as comparing the raw index tables.
    for (id, state) in reference.ops() {
        if state != State::Admitted {
            continue;
        }
        let op = reference.op(&id).unwrap();
        for replay in [false, true] {
            let past = ancestry(reference, op, replay);
            let stride = (ids.len() / 8).max(1);
            let candidates = ids.iter().step_by(if ids.len() <= 32 { 1 } else { stride });
            for &other in past.iter().chain(candidates) {
                assert_eq!(
                    read.test_membership(id, op, other, replay).unwrap(),
                    past.contains(&other),
                    "membership {id:?} → {other:?}, replay={replay}",
                );
            }
        }
    }
}

fn compare_semantics(store: &Store, model: &Model) {
    let branches = model
        .ledger
        .ops()
        .map(|(id, _)| model.ledger.op(&id).unwrap().branch)
        .chain([BranchId::MAIN])
        .collect();
    compare_ledger(store, &model.ledger, &branches, &model.received);
    compare_derived(store, &model.ledger);
    compare_requests(store, model);
    compare_index(store, model);
}

fn new_model(store: &Store, initial: Limits) -> Model {
    let mut ledger = ledger(&[1]);
    if initial != Limits::default() {
        let [events, chars, links] = limits(initial);
        assert_eq!(events, chars);
        assert_eq!(events, links);
        ledger.set_capacity_limit(events as usize);
    }
    Model::new(ledger, store, cases::options(initial).delivery)
}

fn batch(model: &mut Model, store: &mut Store, wires: &[&[u8]], time: Option<u64>) {
    let expected = model.batch(wires, time);
    assert_eq!(store.deliver_batch(wires, &|| time).unwrap(), expected);
}

fn settle(
    model: &mut Model,
    store: &mut Store,
    key: RequestKey,
    frames: &[&[u8]],
    time: Option<u64>,
) -> Settlement {
    let pin = repo("R1");
    let want = model.settle(key, pin, frames, time);
    let reply = store
        .settle_signed_entry(key, pin, crate::digest_entry(pin, frames), frames, &|| time)
        .unwrap();
    assert_eq!(reply, want);
    reply
}

fn setup(scenario: &Scenario, path: &Path) -> (Store, Model) {
    let mut store = cases::create(path, scenario.limits);
    let mut model = new_model(&store, scenario.limits);
    for Step { work, time } in &scenario.setup {
        match work {
            Work::Batch(frames) => batch(&mut model, &mut store, &refs(frames), *time),
            Work::Request(key, frames) => {
                settle(&mut model, &mut store, *key, &refs(frames), *time);
            }
            _ => unreachable!("fixture setup"),
        }
    }
    (store, model)
}

pub fn prepare(scenario: &Scenario, path: &Path) {
    let (store, model) = setup(scenario, path);
    compare_semantics(&store, &model);
    model.delivery.compare(&store);
    store.close().unwrap();
}

fn raise(
    model: &mut Model,
    store: Store,
    path: &Path,
    old: Limits,
    new: Limits,
    time: Option<u64>,
) -> Store {
    model.delivery.compare(&store);
    let mut rows = store.table_rows("delivery").unwrap();
    let mut counters = store.table_rows("counters").unwrap();
    let next = table_value(&store, "counters", b"next_commit");
    let next = u64::from_be_bytes(next[1..].try_into().unwrap());
    let previous: [u8; 32] = rows.last().unwrap().1[2..34].try_into().unwrap();
    let before = model.ledger.clone();
    assert!(
        limits(new)
            .into_iter()
            .zip(limits(old))
            .all(|(new, old)| new > old)
    );
    model.ledger.set_capacity_limit(new.events as usize);
    model.ledger.raise_limits();
    let admissions = &model.ledger.admissions()[before.admissions().len()..];
    assert!(admissions.len() >= 2);
    let ids = admissions.iter().map(|&(_, id)| id);
    let fp = fingerprint(previous, next, ids.clone());
    let touched = admissions
        .iter()
        .map(|&(target, id)| dag_branch(target, model.ledger.op(&id).unwrap().branch))
        .collect();
    rows.push((
        next.to_be_bytes().to_vec(),
        delivery_value(fp, time, ids, &heads(&before), &touched),
    ));
    store.close().unwrap();
    let store = Store::open(path, repo("R1"), cases::options(new), &|| time).unwrap();
    assert_eq!(
        store.table_rows("delivery").unwrap(),
        rows,
        "raise delivery"
    );
    counters.retain(|(key, _)| !key.starts_with(b"reach_"));
    counters
        .iter_mut()
        .find(|(key, _)| key == b"next_commit")
        .unwrap()
        .1 = versioned(&(next + 1).to_be_bytes());
    let actual: Vec<_> = store
        .table_rows("counters")
        .unwrap()
        .into_iter()
        .filter(|(key, _)| !key.starts_with(b"reach_"))
        .collect();
    assert_eq!(actual, counters, "raise counters");
    store
}

fn control(scenario: &Scenario, prefix: &[Content]) -> (Directory, Store, Model, Limits) {
    cases::reset_generations();
    let dir = Directory::new();
    let (store, mut model) = setup(scenario, &dir.0);
    store.close().unwrap();
    let mut store = cases::open(&dir.0, scenario.limits);
    let mut active = scenario.limits;
    let mut raised = false;
    let mut generation = 0x27;
    for Content { step, input, time } in prefix {
        let step = &scenario.steps[*step];
        assert_eq!(*time, step.time, "transaction clock");
        match (&step.work, input) {
            (Work::Open(new), Input::Raise(limits)) => {
                assert_eq!(new, limits);
                store = raise(&mut model, store, &dir.0, active, *new, *time);
                active = *new;
                raised = true;
            }
            (Work::Peer(frames, cap), Input::Frames(0, end)) => {
                assert_eq!(*end, frames.len());
                let mut reference = model.ledger.clone();
                let kept: Vec<_> = refs(frames)
                    .into_iter()
                    .filter(|f| crate::persistent::peer_offer(&mut reference, f, *cap).is_some())
                    .collect();
                assert!(!kept.is_empty());
                batch(&mut model, &mut store, &kept, *time);
            }
            (Work::Batch(frames) | Work::Queued(frames), Input::Frames(start, end)) => {
                assert!(
                    *end > *start && *end <= frames.len(),
                    "actual transaction frame range"
                );
                batch(&mut model, &mut store, &refs(&frames[*start..*end]), *time);
            }
            (Work::Folder(ops), Input::Folder) => {
                let frames = crate::folder::wires(ops);
                model.batch(&refs(&frames), *time);
                crate::folder::run(&mut store, ops, &|| *time);
                store.test_audit_primary().unwrap();
            }
            (Work::Request(key, frames), Input::Request(raw)) => {
                assert_eq!(&key.bytes(), raw);
                settle(&mut model, &mut store, *key, &refs(frames), *time);
            }
            (Work::Record(key, record), Input::Record(raw)) => {
                assert_eq!(&key.bytes(), raw);
                assert_eq!(record.received, *time);
                model.records.insert(*raw, record.as_ref().clone());
                store.write_test_record(*key, record).unwrap();
            }
            (Work::Rebuild, Input::Rebuild) => {
                let before: Vec<_> = PRIMARY_TABLES
                    .map(|name| store.table_rows(name).unwrap())
                    .into();
                store.rebuild_derived().unwrap();
                let after = PRIMARY_TABLES.map(|name| store.table_rows(name).unwrap());
                assert_eq!(before, after, "rebuild kept primary bytes");
                assert_eq!(
                    table_value(&store, "counters", b"generation"),
                    versioned(&[generation; 16])
                );
                generation += 1;
                model.delivery.rebuilt(&store);
            }
            (Work::Create, Input::Meta) => {}
            _ => panic!("unplanned content {input:?}"),
        }
    }
    compare_semantics(&store, &model);
    if !raised {
        model.delivery.compare(&store);
    }
    (dir, store, model, active)
}

pub struct Candidate {
    pub tables: Tables,
    pub limits: Limits,
    prefix: Vec<Content>,
    resends: RefCell<BTreeMap<usize, Resend>>,
}

impl Candidate {
    pub fn new(scenario: &Scenario, prefix: Vec<Content>) -> Self {
        let (dir, store, _, limits) = control(scenario, &prefix);
        store.close().unwrap();
        let actual = inspect(&dir.0);
        assert_eq!(actual.limits, limits);
        Self {
            tables: actual.tables,
            limits,
            prefix,
            resends: RefCell::default(),
        }
    }
}

pub fn write_set(p: &Candidate, pt: &Candidate) -> Vec<String> {
    p.tables
        .keys()
        .chain(pt.tables.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|name| p.tables.get(*name) != pt.tables.get(*name))
        .cloned()
        .collect()
}

pub fn allowed<'a>(
    p: &'a Candidate,
    pt: Option<&'a Candidate>,
    cut: CrashCut,
) -> Vec<&'a Candidate> {
    match (cut, pt) {
        (CrashCut::BeforeCommit, _) | (_, None) => vec![p],
        (CrashCut::DuringCommit, Some(pt)) => vec![p, pt],
        (CrashCut::Published, Some(pt)) => vec![pt],
    }
}

pub fn matching<'a>(
    actual: &StoreInspection,
    candidates: &[&'a Candidate],
) -> Option<&'a Candidate> {
    // Duplicate transactions can give two descriptions of the same state.
    candidates
        .iter()
        .copied()
        .find(|candidate| actual.limits == candidate.limits && actual.tables == candidate.tables)
}

pub fn select<'a>(actual: &StoreInspection, candidates: &[&'a Candidate]) -> &'a Candidate {
    matching(actual, candidates).unwrap_or_else(|| {
        let differences: Vec<_> = candidates
            .iter()
            .map(|candidate| {
                let names: BTreeSet<_> = actual
                    .tables
                    .keys()
                    .chain(candidate.tables.keys())
                    .collect();
                let mismatches: Vec<_> = names
                    .into_iter()
                    .filter(|&name| actual.tables.get(name) != candidate.tables.get(name))
                    .collect();
                (candidate.prefix.len(), candidate.limits, mismatches)
            })
            .collect();
        panic!("no whole transaction candidate: {differences:?}");
    })
}

pub fn verify(scenario: &Scenario, path: &Path, progress: &Progress, candidate: &Candidate) {
    let mut store = cases::open(path, candidate.limits);
    assert_tables(&store, &candidate.tables);
    if let Some(step) = progress.step
        && let Work::Request(key, frames) = &scenario.steps[step].work
    {
        let pin = repo("R1");
        let frames = refs(frames);
        let digest = crate::digest_entry(pin, &frames);
        match store.request_status(*key, digest).unwrap() {
            RequestStatus::Receipt(receipt) => {
                assert_eq!(
                    store
                        .settle_signed_entry(*key, pin, digest, &frames, NO_TIME)
                        .unwrap(),
                    Settlement::Receipt(receipt)
                );
                assert_tables(&store, &candidate.tables);
            }
            RequestStatus::RequestConflict => {
                assert_eq!(
                    store
                        .settle_signed_entry(*key, pin, digest, &frames, NO_TIME)
                        .unwrap(),
                    Settlement::RequestConflict
                );
                assert_tables(&store, &candidate.tables);
            }
            status => {
                let mut resends = candidate.resends.borrow_mut();
                let resend = resends
                    .entry(step)
                    .or_insert_with(|| Resend::new(scenario, candidate, *key, &frames, &status));
                for (dependency, expected) in &resend.dependencies {
                    assert_eq!(
                        store.deliver_batch(&[dependency], &|| Some(700)).unwrap(),
                        *expected
                    );
                }
                assert_eq!(
                    store
                        .settle_signed_entry(*key, pin, digest, &frames, &|| Some(701))
                        .unwrap(),
                    resend.answer
                );
                assert_tables(&store, &resend.tables);
                if let Settlement::Receipt(receipt) = &resend.answer {
                    assert_eq!(
                        store
                            .settle_signed_entry(*key, pin, digest, &frames, NO_TIME)
                            .unwrap(),
                        Settlement::Receipt(receipt.clone())
                    );
                    assert_tables(&store, &resend.tables);
                }
            }
        }
    }
    store.close().unwrap();
}

struct Resend {
    dependencies: Vec<(Vec<u8>, Vec<deve_ledger::Response>)>,
    answer: Settlement,
    tables: Tables,
}

impl Resend {
    fn new(
        scenario: &Scenario,
        candidate: &Candidate,
        key: RequestKey,
        frames: &[&[u8]],
        status: &RequestStatus,
    ) -> Self {
        let (_dir, mut store, mut model, _) = control(scenario, &candidate.prefix);
        let pin = repo("R1");
        let mut dependencies = Vec::new();
        if let RequestStatus::Waiting = status {
            assert!(matches!(
                model.records[&key.bytes()].outcome,
                Outcome::Waiting { .. }
            ));
            // Preview with a separate model. Its output is only the missing set;
            // the real retry below still starts from the durable model and clock.
            let mut preview = Model::new(
                model.ledger.clone(),
                &store,
                cases::options(candidate.limits).delivery,
            );
            preview.records.clone_from(&model.records);
            preview.rejected.clone_from(&model.rejected);
            if let Settlement::Waiting { missing } = preview.settle(key, pin, frames, None) {
                let lookup: BTreeMap<_, _> = scenario
                    .dependencies
                    .iter()
                    .filter_map(|wire| Some((op_id(parse_frame(wire).ok()?.body), wire.as_slice())))
                    .collect();
                for id in missing {
                    let wire = lookup
                        .get(&id)
                        .unwrap_or_else(|| panic!("fixture omitted dependency {id:?}"));
                    let expected = model.batch(&[*wire], Some(700));
                    assert_eq!(
                        store.deliver_batch(&[*wire], &|| Some(700)).unwrap(),
                        expected
                    );
                    dependencies.push((wire.to_vec(), expected));
                }
            }
        }
        let answer = settle(&mut model, &mut store, key, frames, Some(701));
        if matches!(status, RequestStatus::Waiting) && scenario.steps.len() <= 2 {
            assert!(
                matches!(answer, Settlement::Receipt(_)),
                "deterministic claim did not resolve: {answer:?}"
            );
            assert!(
                store
                    .table_rows("claim_ops")
                    .unwrap()
                    .iter()
                    .all(|(raw, _)| {
                        raw[..32] != key.creating_key.0 || raw[64..] != key.request_id
                    })
            );
        }
        compare_semantics(&store, &model);
        model.delivery.compare(&store);
        let tables = snapshot(&store, &candidate.tables);
        store.close().unwrap();
        Self {
            dependencies,
            answer,
            tables,
        }
    }
}

pub fn verify_prefix(scenario: &Scenario, path: &Path, progress: &Progress, cut: CrashCut) {
    let actual = inspect(path);
    let p = Candidate::new(scenario, progress.committed.clone());
    let pt = progress
        .inflight
        .as_ref()
        .filter(|_| cut != CrashCut::BeforeCommit)
        .map(|t| {
            Candidate::new(
                scenario,
                progress.committed.iter().chain([t]).cloned().collect(),
            )
        });
    let candidate = select(&actual, &allowed(&p, pt.as_ref(), cut));
    verify(scenario, path, progress, candidate);
}
