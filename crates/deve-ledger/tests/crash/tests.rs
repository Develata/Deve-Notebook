use super::cases::{self, FINAL, Scenario, scenario};
use super::oracle::{self, Candidate};
use super::protocol::{Barrier, Process};
use crate::persistent::{Directory, NO_TIME};
use crate::support::repo;
use deve_ledger::store::{CrashCut, Limits, Store, StoreError, with_repair_observer};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

pub fn copy_store(source: &Path) -> Directory {
    let directory = Directory::new();
    fs::copy(source.join(FINAL), directory.0.join(FINAL)).unwrap();
    if source.join("ledger.sums").try_exists().unwrap() {
        fs::copy(source.join("ledger.sums"), directory.0.join("ledger.sums")).unwrap();
    }
    directory
}

fn stop(process: &mut Process, barrier: &str) -> Barrier {
    process.stop_at(&format!("barrier {barrier}"));
    let reached = process.progress.barriers.last().unwrap().clone();
    assert_eq!(reached.name, barrier);
    reached
}

fn kill(case: &str, process: &mut Process, barrier: &Barrier) {
    let signal = process.kill();
    eprintln!(
        "kill {case} {} {:?} step={:?} transaction={:?} prefix={:?} inflight={:?} signal={signal}",
        barrier.name,
        barrier.cut,
        barrier.step,
        barrier.transaction,
        process.progress.committed,
        process.progress.inflight,
    );
}

fn is_backend(barrier: &Barrier) -> bool {
    matches!(
        barrier.name.split('.').next().unwrap(),
        "write" | "header_with_magic" | "header_without_magic" | "sync_data" | "set_len"
    )
}

fn select_barriers(trace: &[Barrier], sites: &[&str]) -> Vec<Barrier> {
    let mut selected = Vec::new();
    for &site in sites {
        let (site, selection) = site.split_once('@').unwrap_or((site, "all"));
        let hits: Vec<_> = trace
            .iter()
            .filter(|barrier| barrier.name.rsplit_once('.').unwrap().0 == site)
            .cloned()
            .collect();
        assert!(
            !hits.is_empty(),
            "unreached barrier {site}; trace: {trace:?}"
        );
        match selection {
            "first" => selected.push(hits[0].clone()),
            "middle" => {
                assert!(hits.len() >= 2, "no halfway barrier {site}: {hits:?}");
                selected.push(hits[hits.len() / 2 - usize::from(hits.len() == 2)].clone());
            }
            "pages" => {
                assert!(hits.len() >= 3, "no middle barrier {site}: {hits:?}");
                for i in [0, hits.len() / 2, hits.len() - 1] {
                    selected.push(hits[i].clone());
                }
            }
            "all" => selected.extend(hits),
            _ => panic!("bad selector {selection}"),
        }
    }
    selected
}

fn check_case(name: &str, sites: &[&str], inside_commit: bool, absent: &[&str]) {
    let scenario = scenario(name, "");
    let baseline = Directory::new();
    oracle::prepare(&scenario, &baseline.0);
    let discovery = copy_store(&baseline.0);
    let mut trace = Process::start(name, "", &discovery.0, "*", false);
    trace.wait_clean();
    let tested_step = Some(scenario.steps.len() - 1);
    let at_step: Vec<_> = trace
        .progress
        .barriers
        .iter()
        .filter(|barrier| barrier.step == tested_step)
        .cloned()
        .collect();
    for &site in absent {
        assert!(
            at_step
                .iter()
                .all(|barrier| !barrier.name.starts_with(site)),
            "{name} unexpectedly reached {site}"
        );
    }
    let mut selected = select_barriers(&at_step, sites);
    if inside_commit {
        let backend: Vec<_> = at_step
            .iter()
            .filter(|barrier| is_backend(barrier) && barrier.cut != CrashCut::BeforeCommit)
            .cloned()
            .collect();
        assert!(
            backend.iter().any(|b| b.cut == CrashCut::DuringCommit),
            "{name} before publication"
        );
        assert!(
            backend.iter().any(|b| b.cut == CrashCut::Published),
            "{name} after publication"
        );
        selected.extend(backend);
    }
    if name == "peer" {
        // Cover even pre-commit I/O and text installation in this mixed slice.
        selected = at_step;
    }
    let p = Candidate::new(&scenario, vec![]);
    let pt = (!trace.progress.committed.is_empty())
        .then(|| Candidate::new(&scenario, trace.progress.committed.clone()));
    if name == "folder" {
        let after = pt.as_ref().unwrap();
        for name in ["folder", "folder_kept", "folder_kept_bytes"] {
            assert!(!p.tables.contains_key(name));
            assert_eq!(after.tables[name].len(), 1);
        }
        assert_eq!(after.tables["ops"].len(), p.tables["ops"].len() + 2);
        // A partial projection beside a complete op prefix must match neither cut.
        let mut mixed = oracle::inspect(&baseline.0);
        let choices = oracle::allowed(&p, Some(after), CrashCut::DuringCommit);
        assert!(oracle::matching(&mixed, &choices).is_some());
        mixed
            .tables
            .insert("folder".into(), after.tables["folder"].clone());
        assert!(oracle::matching(&mixed, &choices).is_none());
        mixed.tables = after.tables.clone();
        assert!(oracle::matching(&mixed, &choices).is_some());
        mixed.tables.remove("folder_kept_bytes");
        assert!(oracle::matching(&mixed, &choices).is_none());
    }
    if name == "rebuild" {
        assert_ne!(
            p.tables["reach_R_op"],
            pt.as_ref().unwrap().tables["reach_R_op"],
            "rebuild must change the replay-index rows"
        );
    }
    if name != "queued" {
        eprintln!(
            "write set {name}: {:?}",
            pt.as_ref()
                .map_or_else(Vec::new, |pt| oracle::write_set(&p, pt))
        );
    }
    let mut ops_pages = [BTreeSet::new(), BTreeSet::new()];
    for target in selected {
        let directory = copy_store(&baseline.0);
        // For the atomicity negative control, arm publication by its
        // semantic class. The smaller first half may take fewer I/O calls.
        let publication = name == "committed"
            && target.name.starts_with("sync_data.after.")
            && target.cut == CrashCut::Published;
        let plan = if publication {
            "published-sync"
        } else {
            &target.name
        };
        let mut process = Process::start(name, "", &directory.0, plan, false);
        let reached = if publication {
            process.stop_at("barrier");
            let reached = process.progress.barriers.last().unwrap().clone();
            assert!(reached.name.starts_with("sync_data.after."));
            assert_eq!(reached.cut, CrashCut::Published);
            assert_eq!(reached.step, target.step);
            assert_eq!(reached.transaction, target.transaction);
            reached
        } else {
            let reached = stop(&mut process, &target.name);
            assert_eq!(reached, target, "{name}");
            reached
        };
        kill(name, &mut process, &reached);
        for (site, ordinals) in ["ops_page.before.", "ops_page.after."]
            .into_iter()
            .zip(&mut ops_pages)
        {
            if let Some(ordinal) = reached.name.strip_prefix(site) {
                ordinals.insert(ordinal.parse::<usize>().unwrap());
            }
        }
        if name == "queued" {
            let [first] = process.progress.committed.as_slice() else {
                panic!(
                    "first queued slice did not commit: {:?}",
                    process.progress.committed
                );
            };
            assert!(matches!(
                first.input,
                super::protocol::Input::Frames(0, 1..=256)
            ));
            oracle::verify_prefix(&scenario, &directory.0, &process.progress, reached.cut);
            continue;
        }
        let actual = oracle::inspect(&directory.0);
        let prefix = &process.progress.committed;
        let inflight = process.progress.inflight.as_ref();
        let expected = trace.progress.committed.as_slice();
        let p = if prefix.is_empty() {
            &p
        } else {
            assert_eq!(prefix, expected);
            pt.as_ref().unwrap()
        };
        if let Some(inflight) = inflight {
            assert!(prefix.is_empty());
            assert_eq!(expected, std::slice::from_ref(inflight));
        }
        let extra = inflight.and(pt.as_ref());
        let candidate = oracle::select(&actual, &oracle::allowed(p, extra, reached.cut));
        oracle::verify(&scenario, &directory.0, &process.progress, candidate);
    }
    if name == "waiting-committed" {
        let [before, after] = ops_pages;
        assert!(before.len() >= 3, "replacement page kills: {before:?}");
        assert_eq!(before, after, "replacement page kills on both sides");
        eprintln!("{name} replacement page kills: before={before:?} after={after:?}");
    }
}

const COMMIT: &[&str] = &["commit.before", "commit.after"];
const COMMON: &[&str] = &[
    "savepoint.after",
    "terminal_lookup.after",
    "record.after",
    "commit.before",
    "commit.after",
];

#[test]
fn crash_create() {
    let directory = Directory::new();
    let mut trace = Process::start("create", "", &directory.0, "*", false);
    trace.wait_clean();
    let mut sites = select_barriers(
        &trace.progress.barriers,
        &[
            "temp_create.before",
            "temp_create.after",
            "lock_probe.before@first",
            "lock_probe.after@first",
            "header_without_magic.before",
            "header_without_magic.after",
            "header_with_magic.before@first",
            "header_with_magic.after@first",
            "commit.before",
            "commit.after",
            "temp_close.before",
            "temp_close.after",
            "sums_remove.after@first",
            "sums_removal_sync.after@first",
            "link.before",
            "link.after",
            "unlink.after",
            "create_directory_sync.after",
        ],
    );
    sites.extend(
        trace
            .progress
            .barriers
            .iter()
            .filter(|b| is_backend(b) && b.cut != CrashCut::BeforeCommit)
            .cloned(),
    );
    let initial = oracle::inspect(&directory.0);
    let recreate = |path: &Path| {
        cases::reset_generations();
        Store::create(
            path,
            &crate::harness::descriptor(),
            repo("R1"),
            cases::options(initial.limits),
            NO_TIME,
        )
        .unwrap()
        .close()
        .unwrap();
    };
    let retry_control = Directory::new();
    recreate(&retry_control.0);
    let retried = oracle::inspect(&retry_control.0);
    let generation = |inspection: &deve_ledger::store::StoreInspection| {
        inspection.tables["counters"]
            .iter()
            .find(|(key, _)| key == b"generation")
            .unwrap()
            .1
            .clone()
    };
    assert_ne!(generation(&initial), generation(&retried));
    for barrier in sites {
        let directory = Directory::new();
        // A previous ledger may have been removed without its table.
        let stale = directory.0.join("ledger.sums");
        fs::copy(retry_control.0.join("ledger.sums"), &stale).unwrap();
        let mut child = Process::start("create", "", &directory.0, &barrier.name, false);
        let reached = stop(&mut child, &barrier.name);
        assert_eq!(reached, barrier);
        kill("create", &mut child, &reached);
        let published = matches!(
            barrier.name.as_str(),
            "link.after.1" | "unlink.after.1" | "create_directory_sync.after.1"
        );
        let file = directory.0.join(FINAL);
        assert_eq!(file.exists(), published);
        if published {
            assert!(!stale.exists());
            assert_eq!(oracle::inspect(&directory.0), initial);
            cases::open(&directory.0, initial.limits).close().unwrap();
        } else {
            assert_missing(&directory.0);
        }
        recreate(&directory.0);
        let expected = if published { &initial } else { &retried };
        assert_eq!(&oracle::inspect(&directory.0), expected);
        assert_no_temps(&directory.0);
    }
}

fn assert_no_temps(path: &Path) {
    for entry in fs::read_dir(path).unwrap() {
        let entry = entry.unwrap();
        assert!(
            !entry.file_name().to_string_lossy().ends_with(".tmp"),
            "leftover temporary store: {:?}",
            entry.path()
        );
    }
}

fn assert_missing(path: &Path) {
    assert!(matches!(
        Store::open(path, repo("R1"), cases::options(Limits::default()), NO_TIME),
        Err(StoreError::StoreMissing)
    ));
}

#[test]
fn crash_open_racing_init() {
    let directory = Directory::new();
    assert_missing(&directory.0);

    // Both processes are live while init holds the publication lock.
    let mut init = Process::start("create", "", &directory.0, "link.before.1", false);
    let init_barrier = stop(&mut init, "link.before.1");
    let mut open = Process::start(
        "open-missing",
        "",
        &directory.0,
        "publication_lock.before.1",
        false,
    );
    stop(&mut open, "publication_lock.before.1");
    open.ack();
    kill("init-before-link", &mut init, &init_barrier);
    open.wait_clean();

    let baseline = Directory::new();
    cases::create(&baseline.0, Limits::default())
        .close()
        .unwrap();
    let expected = oracle::inspect(&baseline.0);
    for target in [
        "open_directory_sync.before.1",
        "open_directory_sync.after.1",
        "redb_open.before.1",
        "redb_open.after.1",
        "open_tree.install.1",
    ] {
        let directory = Directory::new();
        let mut init = Process::start("create", "", &directory.0, "link.after.1", false);
        let init_barrier = stop(&mut init, "link.after.1");
        let plan = format!("publication_lock.before.1,{target}");
        let mut open = Process::start("open", "", &directory.0, &plan, false);
        stop(&mut open, "publication_lock.before.1");
        open.ack();
        kill("init-after-link", &mut init, &init_barrier);
        let barrier = stop(&mut open, target);
        kill("open-racing-init", &mut open, &barrier);
        assert_eq!(oracle::inspect(&directory.0), expected);
        cases::create(&directory.0, expected.limits)
            .close()
            .unwrap();
        assert_no_temps(&directory.0);
    }
}

/// Two creators of one directory: the second waits while the first holds the
/// publication lock, and then finds the first one's store held.
#[test]
fn crash_create_racing_create() {
    let directory = Directory::new();
    let holds = "open_tree.install.1";
    let plan = format!("link.before.1,{holds}");
    let mut first = Process::start("create", "", &directory.0, &plan, false);
    stop(&mut first, "link.before.1");
    let lock = "publication_lock.before.1";
    let mut second = Process::start("create-held", "", &directory.0, lock, false);
    stop(&mut second, lock);
    second.ack();
    // Long enough for a second creator that did not wait to get ahead. The
    // test passes without it; only its failure needs it.
    std::thread::sleep(std::time::Duration::from_millis(500));
    first.ack();
    stop(&mut first, holds);
    second.wait_clean();
    first.ack();
    first.wait_clean();
    assert_no_temps(&directory.0);
    let baseline = Directory::new();
    cases::create(&baseline.0, Limits::default())
        .close()
        .unwrap();
    assert_eq!(oracle::inspect(&directory.0), oracle::inspect(&baseline.0));
}

#[test]
fn crash_open_zero_and_held_lock() {
    let directory = Directory::new();
    fs::File::create(directory.0.join(FINAL)).unwrap();
    let open = || {
        Store::open(
            &directory.0,
            repo("R1"),
            cases::options(Limits::default()),
            NO_TIME,
        )
    };
    assert!(matches!(open(), Err(StoreError::StoreCorrupt(_))));
    assert_eq!(fs::metadata(directory.0.join(FINAL)).unwrap().len(), 0);
    let baseline = Directory::new();
    let store = cases::create(&baseline.0, Limits::default());
    assert!(matches!(
        Store::open(
            &baseline.0,
            repo("R1"),
            cases::options(Limits::default()),
            NO_TIME
        ),
        Err(StoreError::StoreLocked)
    ));
    store.close().unwrap();
}

#[test]
fn crash_folder_ops_and_local_rows() {
    check_case("folder", COMMIT, true, &[]);
}

#[test]
fn crash_peer() {
    check_case(
        "peer",
        &[
            "apply.after",
            "fixpoint.after",
            "commit.before",
            "commit.after",
        ],
        true,
        &[],
    );
}

#[test]
fn crash_delivery() {
    check_case(
        "delivery",
        &[
            "apply.after",
            "fixpoint.after",
            "commit.before",
            "commit.after",
        ],
        true,
        &[],
    );
}

#[test]
fn crash_queued_between_transactions() {
    check_case("queued", &["queued_slice.between@first"], false, &[]);
}

#[test]
fn crash_raise() {
    check_case(
        "raise",
        &["fixpoint.after@middle", "commit.before", "commit.after"],
        true,
        &[],
    );
}

#[test]
fn crash_rebuild() {
    check_case(
        "rebuild",
        &[
            "derived_drop.after",
            "reproject.after@middle",
            "rebuild_claims.after",
            "rebuild_generation.after",
            "commit.before",
            "commit.after",
        ],
        true,
        &[],
    );
}

#[test]
fn derived_offline_recovery_kill_preserves_old_tables() {
    let name = "recover-derived";
    let scenario = scenario(name, "");
    let baseline = Directory::new();
    oracle::prepare(&scenario, &baseline.0);
    let pristine = oracle::inspect(&baseline.0);
    let mut store = cases::open(&baseline.0, scenario.limits);
    let tables = ["heights", "history_order", "intents"];
    for table in tables {
        store.test_replace_derived(table, b"old", b"wrong").unwrap();
    }
    store.close().unwrap();
    let old = oracle::inspect(&baseline.0);

    let repaired = copy_store(&baseline.0);
    let mut trace = Process::start(name, "", &repaired.0, "*", false);
    trace.wait_clean();
    assert_eq!(trace.progress.committed.len(), 1);
    let rebuilt = oracle::inspect(&repaired.0);
    for table in tables {
        assert_ne!(old.tables[table], rebuilt.tables[table]);
        assert_eq!(rebuilt.tables[table], pristine.tables[table]);
    }
    cases::open(&repaired.0, scenario.limits).close().unwrap();

    let before_commit = select_barriers(
        &trace.progress.barriers,
        &[
            "derived_drop.after",
            "reproject.after@middle",
            "rebuild_generation.after",
            "commit.before",
        ],
    );
    for target in before_commit {
        assert_eq!(target.cut, CrashCut::BeforeCommit);
        let directory = copy_store(&baseline.0);
        let mut process = Process::start(name, "", &directory.0, &target.name, false);
        let reached = stop(&mut process, &target.name);
        assert_eq!(reached, target);
        kill(name, &mut process, &reached);
        let after = oracle::inspect(&directory.0);
        let changed: Vec<_> = old
            .tables
            .iter()
            .filter_map(|(name, rows)| (after.tables.get(name) != Some(rows)).then_some(name))
            .collect();
        assert!(
            changed.is_empty(),
            "partial rebuild at {}: {changed:?}",
            target.name
        );
        assert_eq!(after, old);
    }
}

#[test]
fn crash_settle_committed() {
    check_case(
        "committed",
        &[COMMON, &["trial_apply.after", "delivery_row.after"]].concat(),
        true,
        &["restore.", "claim_ops.", "rejected_seen."],
    );
}

#[test]
fn crash_settle_rejected() {
    check_case(
        "rejected",
        &[
            COMMON,
            &[
                "trial_apply.after",
                "restore.before",
                "restore.after",
                "rejected_seen.after",
            ],
        ]
        .concat(),
        true,
        &["delivery_row.", "claim_ops."],
    );
}

#[test]
fn crash_settle_waiting() {
    check_case(
        "waiting",
        &[
            COMMON,
            &[
                "trial_apply.after",
                "restore.before",
                "restore.after",
                "claim_ops.after",
            ],
        ]
        .concat(),
        true,
        &["delivery_row.", "rejected_seen."],
    );
}

#[test]
fn crash_settle_waiting_to_committed() {
    check_case(
        "waiting-committed",
        &[
            COMMON,
            &[
                "old_claim_ops.after",
                "old_pages.after",
                "ops_page.before",
                "ops_page.after",
            ],
        ]
        .concat(),
        true,
        &["restore.", "rejected_seen."],
    );
}

#[test]
fn crash_settle_waiting_to_rejected() {
    check_case(
        "waiting-rejected",
        &[
            COMMON,
            &[
                "restore.before",
                "restore.after",
                "old_claim_ops.after",
                "old_pages.after",
                "rejected_seen.after",
            ],
        ]
        .concat(),
        true,
        &["ops_page.", "claim_page.", "detail_page.", "delivery_row."],
    );
}

#[test]
fn crash_settle_all_duplicate() {
    check_case(
        "duplicate",
        COMMON,
        true,
        &[
            "apply.",
            "trial_apply.",
            "restore.",
            "delivery_row.",
            "claim_ops.",
            "rejected_seen.",
        ],
    );
}

#[test]
fn crash_settle_terminal_resend() {
    check_case(
        "terminal",
        &["terminal_lookup.after"],
        false,
        &[
            "record.",
            "commit.",
            "trial_apply.",
            "restore.",
            "delivery_row.",
        ],
    );
}

#[test]
fn crash_signed_entry_pages() {
    check_case(
        "signed-pages",
        &["ops_page.before@pages", "ops_page.after@pages"],
        true,
        &[],
    );
}

#[test]
fn crash_test_record_pages() {
    check_case(
        "record-pages",
        &[
            COMMIT,
            &[
                "ops_page.before@pages",
                "ops_page.after@pages",
                "detail_page.before@pages",
                "detail_page.after@pages",
            ],
        ]
        .concat(),
        true,
        &[],
    );
}

#[test]
fn crash_waiting_claim_pages() {
    check_case(
        "claim-pages",
        &[
            "claim_page.before@pages",
            "claim_page.after@pages",
            "claim_ops.after",
        ],
        true,
        &[],
    );
}

#[test]
fn crash_load_open_tree() {
    check_case(
        "load-open",
        &[
            "tree_row.before@pages",
            "replay_index.before",
            "open_tree.install",
        ],
        false,
        &[],
    );
}

#[test]
fn crash_load_judge_text() {
    check_case(
        "load-judge",
        &[
            "text_row.before@pages",
            "replay_index.before",
            "judge_text.install",
        ],
        false,
        &[],
    );
}

#[test]
fn crash_load_read_text() {
    check_case(
        "load-read",
        &[
            "text_row.before@pages",
            "replay_index.before",
            "read_text.install",
        ],
        false,
        &[],
    );
}

#[test]
fn crash_load_restore_tree() {
    check_case(
        "load-restore",
        &[
            "tree_row.before@pages",
            "replay_index.before",
            "restore_tree.install",
        ],
        false,
        &[],
    );
}

fn repair_open(path: &Path, scenario: &Scenario) -> (Store, Vec<f64>) {
    let progress = Rc::new(RefCell::new(vec![]));
    let callback = Rc::clone(&progress);
    let elapsed = Instant::now();
    let store = with_repair_observer(
        move |session| callback.borrow_mut().push(session.progress()),
        || cases::open(path, scenario.limits),
    );
    let progress = Rc::try_unwrap(progress).unwrap().into_inner();
    eprintln!(
        "Store::open to handle {:?}, repair callback {progress:?}",
        elapsed.elapsed()
    );
    (store, progress)
}

#[test]
fn crash_backend_counts_unarmed_io() {
    let directory = Directory::new();
    let fixture = scenario("committed", "");
    oracle::prepare(&fixture, &directory.0);
    let mut store = cases::open(&directory.0, fixture.limits);
    let before = store.storage_io();
    assert!(before.reads > 0 && before.read_bytes > 0);
    let cases::Work::Request(key, frames) = &fixture.steps[1].work else {
        unreachable!("committed request fixture");
    };
    let frames = cases::refs(frames);
    store
        .settle_signed_entry(
            *key,
            repo("R1"),
            crate::digest_entry(repo("R1"), &frames),
            &frames,
            NO_TIME,
        )
        .unwrap();
    let after = store.storage_io();
    assert!(after.writes > before.writes && after.written_bytes > before.written_bytes);
    assert!(after.syncs > before.syncs);
    store.close().unwrap();
}

#[test]
fn crash_checksum_publication() {
    let fixture = scenario("repair", "");
    let baseline = Directory::new();
    oracle::prepare(&fixture, &baseline.0);
    let old = fs::read(baseline.0.join("ledger.sums")).unwrap();
    for (where_, table, temp, committed) in [
        ("read", true, false, false),
        ("remove", false, false, false),
        ("removal_sync", false, false, false),
        ("ledger_sync", false, false, true),
        ("create", false, true, true),
        ("body", false, true, true),
        ("file_sync", false, true, true),
        ("rename", true, false, true),
        ("publish", true, false, true),
    ] {
        let dir = copy_store(&baseline.0);
        let label = format!("sums_{where_}.after.1");
        let mut child = Process::start("repair", "", &dir.0, &label, false);
        let barrier = stop(&mut child, &label);
        kill("checksum", &mut child, &barrier);
        assert_eq!(child.progress.committed.len(), usize::from(committed));
        let sums = dir.0.join("ledger.sums");
        assert_eq!(sums.is_file(), table);
        assert_eq!(dir.0.join(".ledger.sums.tmp").is_file(), temp);
        if table {
            assert_eq!(fs::read(&sums).unwrap() != old, committed);
        }
        let expected = Candidate::new(&fixture, child.progress.committed.clone());
        let (store, repair) = repair_open(&dir.0, &fixture);
        assert_eq!(repair.is_empty(), table);
        assert!(!sums.exists());
        assert_no_temps(&dir.0);
        oracle::assert_tables(&store, &expected.tables);
        store.close().unwrap();
        assert!(sums.is_file());
    }
}

#[test]
fn crash_repair_modes() {
    let name = "repair";
    let scenario = scenario(name, "");
    let baseline = Directory::new();
    oracle::prepare(&scenario, &baseline.0);
    let closed = copy_store(&baseline.0);
    let mut child = Process::start(name, "", &closed.0, "-", false);
    child.wait_clean();
    assert_eq!(child.progress.committed.len(), 1);
    let expected = Candidate::new(&scenario, child.progress.committed.clone());
    for quick in [false, true] {
        let directory = copy_store(&baseline.0);
        let mut child = Process::start(name, "", &directory.0, "commit.after.1", quick);
        let barrier = stop(&mut child, "commit.after.1");
        assert_eq!(barrier.cut, CrashCut::Published);
        assert_eq!(child.progress.committed.len(), 1);
        kill(
            if quick { "quick-repair" } else { "full-repair" },
            &mut child,
            &barrier,
        );
        let (store, callback) = repair_open(&directory.0, &scenario);
        // A kill left no table. D119 verifies the whole file even when the
        // previous transaction recorded allocator state for quick repair.
        assert_eq!(callback.first(), Some(&0.0));
        assert!(callback.contains(&0.6));
        oracle::assert_tables(&store, &expected.tables);
        store.close().unwrap();
    }
    let (store, callback) = repair_open(&closed.0, &scenario);
    assert!(callback.is_empty(), "normal close repair callback");
    oracle::assert_tables(&store, &expected.tables);
    store.close().unwrap();
}

fn atomic_settlement() -> (Directory, Candidate, Candidate) {
    use super::protocol::{Content, Input};
    let fixture = scenario("committed", "");
    let baseline = Directory::new();
    oracle::prepare(&fixture, &baseline.0);
    let p = Candidate::new(&fixture, vec![]);
    let pt = Candidate::new(
        &fixture,
        vec![Content {
            step: 1,
            input: Input::Request(cases::request(1).bytes()),
            time: Some(100),
        }],
    );
    assert_ne!(p.tables, pt.tables);
    (baseline, p, pt)
}

#[test]
fn crash_oracle_rejects_split_commit() {
    let (baseline, p, pt) = atomic_settlement();
    let closed = copy_store(&baseline.0);
    let mut whole = Process::start("split-control", "", &closed.0, "-", false);
    whole.wait_clean();
    assert_eq!(whole.progress.committed.len(), 2);
    assert_eq!(
        oracle::inspect(&closed.0).tables,
        pt.tables,
        "both legal halves"
    );

    let directory = copy_store(&baseline.0);
    let mut child = Process::start("split-control", "", &directory.0, "commit.after.1", false);
    let barrier = stop(&mut child, "commit.after.1");
    kill("split-control", &mut child, &barrier);
    assert_eq!(child.progress.committed.len(), 1);
    let actual = oracle::inspect(&directory.0);
    let store = cases::open(&directory.0, actual.limits);
    oracle::assert_tables(&store, &actual.tables);
    store.close().unwrap();
    assert_eq!(
        actual.tables["dag_log"], pt.tables["dag_log"],
        "complete ledger half"
    );
    assert_eq!(
        actual.tables["delivery"], pt.tables["delivery"],
        "complete delivery row"
    );
    assert_eq!(
        actual.tables["requests"], p.tables["requests"],
        "receipt half missing"
    );
    assert!(
        oracle::matching(
            &actual,
            &oracle::allowed(&p, Some(&pt), CrashCut::DuringCommit)
        )
        .is_none(),
        "split settlement matched a one-transaction candidate"
    );
}

#[test]
fn crash_oracle_rejects_per_table_match() {
    let (baseline, p, pt) = atomic_settlement();
    let mut mixed = oracle::inspect(&baseline.0);
    mixed
        .tables
        .insert("request_chunks".into(), pt.tables["request_chunks"].clone());
    assert_ne!(p.tables["request_chunks"], pt.tables["request_chunks"]);
    assert_ne!(p.tables["requests"], pt.tables["requests"]);
    assert!(
        oracle::matching(
            &mixed,
            &oracle::allowed(&p, Some(&pt), CrashCut::DuringCommit)
        )
        .is_none(),
        "per-table selection accepted pages without their record"
    );
}

#[test]
fn crash_oracle_requires_published_commit() {
    let (baseline, p, pt) = atomic_settlement();
    let old = oracle::inspect(&baseline.0);
    assert!(
        oracle::matching(
            &old,
            &oracle::allowed(&p, Some(&pt), CrashCut::DuringCommit)
        )
        .is_some()
    );
    assert!(
        oracle::matching(&old, &oracle::allowed(&p, Some(&pt), CrashCut::Published)).is_none(),
        "published cut accepted the unextended prefix"
    );
}
