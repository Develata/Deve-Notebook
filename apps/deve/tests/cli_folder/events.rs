use super::{child::Child, restarts::prepared, *};

fn no_event(mode: &str, period: u64) {
    let f = prepared();
    // Begin with a settled record. A watch hint cannot shorten the
    // interval in either of the two tests.
    let host = root(&f);
    scan(&f);
    stop(host);

    let mut worker = Child::start(&f, mode);
    ordinary_scan(&f);
    let shown = status(&f);
    assert_eq!(shown.contains("WatcherFailed"), mode == "fail", "{shown}");
    fs::write(notes(&f).join("a.md"), "from file").unwrap();
    assert_eq!(text(&f, "/a.md"), "begin\nend\n");
    worker.tick(period);
    worker.hear(&format!("scan {period}"));
    assert_eq!(text(&f, "/a.md"), "begin\nend\n");
    worker.tick(period + 2_000);
    worker.hear(&format!("scan {}", period + 2_000));
    assert_eq!(text(&f, "/a.md"), "from file");
    if mode == "fail" {
        edit(&f, "/a.md", 9, 0, "+edit");
        assert_eq!(text(&f, "/a.md"), "from file+edit");
    }
    drop(worker);
    let host = root(&f);
    scan(&f);
    if mode == "fail" {
        both(&f, "a.md", "from file+edit");
    } else {
        both(&f, "a.md", "from file");
    }
    authors(&f, "/a.md", 1 + usize::from(mode == "fail"), 1);
    stop(host);
}

#[test]
fn lost_batch_requests_a_scan_before_the_periodic_deadline() {
    let f = prepared();
    let mut worker = Child::start(&f, "miss");
    ordinary_scan(&f);
    worker.tick(1);
    fs::write(notes(&f).join("a.md"), "begin\nnew\nend\n").unwrap();
    fs::write(f.base.path().join("overflow"), "").unwrap();
    worker.hear("scan 1");
    worker.tick(2_001);
    worker.hear("scan 2001");
    assert_eq!(text(&f, "/a.md"), "begin\nnew\nend\n");
    authors(&f, "/a.md", 1, 1);
}

#[test]
fn folder_missed_event() {
    no_event("miss", 300_000);
}

#[test]
fn folder_watcher_failed() {
    no_event("fail", 30_000);
}

#[test]
fn real_event_updates_an_idle_host_without_a_scan_request() {
    let f = prepared();
    let host = root(&f);
    scan(&f);
    assert!(status(&f).contains("watcher: true"));
    // The CLI can finish 256 checkouts before the quiet interval ends.
    // Subscribe before the save. WAIT is shorter than a periodic scan.
    common::async_test_within(WAIT, async {
        use deve_model::{NodeId, wire::Scope};
        let mut peer = super::ipc::connect(&f).await;
        let docs = common::writes::listing(&mut peer, NodeId::ROOT).await;
        assert_eq!(docs.len(), 1);
        let mut reader = common::streams::Follower::open(peer, Scope::Doc(docs[0].2)).await;
        assert_eq!(reader.held.string(), "begin\nend\n");
        fs::write(notes(&f).join("a.md"), "file was saved").unwrap();
        reader.commit().await;
        assert_eq!(reader.held.string(), "file was saved");
    });
    both(&f, "a.md", "file was saved");
    stop(host);
    let host = root(&f);
    scan(&f);
    authors(&f, "/a.md", 1, 1);
    stop(host);
}

#[test]
fn folder_write_fails() {
    let f = prepared();
    let host = root(&f);
    scan(&f);
    let path = notes(&f).join(".deve/new");
    common::mode(&path, 0o500);
    let id = resolve(&f, "/a.md");
    edit(&f, "/a.md", 10, 0, "still here\n");
    let _ = common::cli::said(ask(&f, &["folder", "scan"], &[]));
    let shown = status(&f);
    let reason = format!("FolderIo (OS {}) since ", libc::EACCES);
    assert!(
        shown
            .lines()
            .any(|p| p.contains(&id) && p.contains(&reason)),
        "{shown}"
    );
    assert_eq!(text(&f, "/a.md"), "begin\nend\nstill here\n");
    assert_eq!(
        fs::read_to_string(notes(&f).join("a.md")).unwrap(),
        "begin\nend\n"
    );
    stop(host);
    let host = root(&f);
    let _ = common::cli::said(ask(&f, &["folder", "scan"], &[]));
    assert!(status(&f).contains("FolderIo"));
    assert_eq!(text(&f, "/a.md"), "begin\nend\nstill here\n");
    common::mode(&path, 0o700);
    scan(&f);
    both(&f, "a.md", "begin\nend\nstill here\n");
    assert!(!status(&f).contains("FolderIo"));
    stop(host);
}

#[test]
fn folder_blocked_document() {
    let f = folder();
    let host = root(&f);
    let blocked = create(&f, "/blocked.md");
    let bytes = create(&f, "/raw.md");
    create(&f, "/good.md");
    scan(&f);
    let dir = notes(&f);
    let path = dir.join("blocked.md");
    let other = f.base.path().join("somebody-else");
    fs::write(&other, "untouched").unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&other, &path).unwrap();
    fs::write(dir.join("raw.md"), [0xff]).unwrap();
    edit(&f, "/blocked.md", 0, 0, "blocked");
    edit(&f, "/raw.md", 0, 0, "raw");
    edit(&f, "/good.md", 0, 0, "good");
    scan(&f);
    stop(host);
    let host = root(&f);
    edit(&f, "/good.md", 4, 0, " again");
    scan(&f);
    both(&f, "good.md", "good again");
    let shown = status(&f);
    for fact in [&blocked, &bytes, "PathBlocked", "NotUtf8"] {
        assert!(shown.contains(fact), "{shown}");
    }
    assert!(path.is_symlink());
    assert_eq!(fs::read_to_string(other).unwrap(), "untouched");
    assert_eq!(fs::read(dir.join("raw.md")).unwrap(), [0xff]);
    stop(host);
}

#[test]
fn a_blocked_device_does_not_block_a_receipt_or_status() {
    let f = prepared();
    let host = Child::start(&f, "fast");
    scan(&f);
    host.arm(&f, "Look", false);
    edit(&f, "/a.md", 0, 0, "one ");
    host.hear("Look");
    assert!(status(&f).contains("scanning: true"));
    edit(&f, "/a.md", 0, 0, "two ");
    assert_eq!(text(&f, "/a.md"), "two one begin\nend\n");
    drop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "two one begin\nend\n");
    stop(host);
}

#[test]
fn detached_workers_exit_after_a_preview_a_review_and_a_real_detach() {
    let f = prepared();
    let dir = notes(&f);
    let host = Child::start(&f, "lifetime");
    host.hear("worker started");
    scan(&f);
    command(&f, "detach");
    host.hear("worker exited");
    fs::write(dir.join("a.md"), "changed while away").unwrap();
    failure(
        &f,
        &["folder", "attach"],
        &[dir.to_str().unwrap()],
        "NeedsConfirmation",
    );
    host.hear("worker started");
    host.hear("worker exited");
    assert_eq!(text(&f, "/a.md"), "begin\nend\n");
    assert!(command(&f, "candidates").is_empty());
    host.hear("worker started");
    host.hear("worker exited");
    super::attach::attach(&f, &dir);
    host.hear("worker started");
    both(&f, "a.md", "changed while away");
    command(&f, "detach");
    host.hear("worker exited");
    host.terminate();
    let host = root(&f);
    failure(&f, &["folder", "status"], &[], "NoFolder");
    assert_eq!(text(&f, "/a.md"), "changed while away");
    authors(&f, "/a.md", 1, 1);
    stop(host);
}

#[test]
fn folder_host_stays() {
    let unbound = with_editor();
    let ordinary = Child::start(&unbound, "expire");
    ordinary.hear("expired");
    drop(ordinary);

    let f = prepared();
    let host = root(&f);
    scan(&f);
    stop(host);
    let mut host = Child::start(&f, "idle");
    host.hear("past-idle");
    host.hear("scan 0");
    fs::write(notes(&f).join("a.md"), "from an editor").unwrap();
    host.tick(601_000);
    host.hear("scan 601000");
    host.tick(603_000);
    host.hear("scan 603000");
    // There has been no client since this spawned host began.
    assert_eq!(text(&f, "/a.md"), "from an editor");
    drop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "from an editor");
    authors(&f, "/a.md", 1, 1);
    stop(host);
}
#[test]
fn draining_a_worker_blocked_at_open_preserves_a_later_confirmation() {
    let f = prepared();
    let host = Child::start(&f, "fast");
    scan(&f);
    host.arm(&f, "Open", false);
    edit(&f, "/a.md", 0, 0, "one ");
    host.hear("Open");
    edit(&f, "/a.md", 0, 0, "two ");
    assert_eq!(text(&f, "/a.md"), "two one begin\nend\n");
    host.terminate();
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "two one begin\nend\n");
    authors(&f, "/a.md", 3, 0);
    stop(host);
}

#[test]
fn an_expired_editor_cannot_import_but_clean_files_still_follow_the_notebook() {
    // It counts at the test binding's cut of 2 ms, and has expired
    // at product startup. The person's own grant has no expiry.
    let f = with_editor_lease(2);
    let host = root(&f);
    for path in ["/a.md", "/b.md"] {
        create(&f, path);
        edit(&f, path, 0, 0, path);
    }
    stop(host);
    let dir = notes(&f);
    fs::create_dir(&dir).unwrap();
    bind(&f, &dir);
    let host = root(&f);
    let _ = said(ask(&f, &["folder", "scan"], &[]));
    assert!(status(&f).contains("FolderAuthorMissing"));
    both(&f, "a.md", "/a.md");
    both(&f, "b.md", "/b.md");
    stop(host);
    fs::write(dir.join("a.md"), "external").unwrap();
    fs::write(dir.join("new.md"), "new text").unwrap();
    let child = Child::start(&f, "fast");
    edit(&f, "/a.md", 5, 0, " app");
    edit(&f, "/b.md", 5, 0, " app");
    let _ = said(ask(&f, &["folder", "scan"], &[]));
    assert!(status(&f).contains("FolderAuthorMissing"));
    assert_eq!(fs::read(dir.join("a.md")).unwrap(), b"external");
    both(&f, "b.md", "/b.md app");
    assert_eq!(text(&f, "/a.md"), "/a.md app");
    failure(
        &f,
        &["tree", "resolve"],
        &["--path", "/new.md"],
        "PathNotFound",
    );
    drop(child);
    let host = root(&f);
    let _ = said(ask(&f, &["folder", "scan"], &[]));
    assert_eq!(fs::read(dir.join("a.md")).unwrap(), b"external");
    assert_eq!(fs::read(dir.join("new.md")).unwrap(), b"new text");
    authors(&f, "/a.md", 2, 0);
    both(&f, "b.md", "/b.md app");
    stop(host);
}

#[test]
fn an_in_place_writer_does_not_prevent_a_different_file_from_following_main() {
    let f = prepared();
    let host = root(&f);
    create(&f, "/b.md");
    scan(&f);
    stop(host);
    let mut worker = Child::after(&f, "miss", 30_000);
    worker.hear("scan 0");
    let busy = f.base.path().join("busy");
    fs::write(&busy, []).unwrap();
    edit(&f, "/b.md", 0, 0, "safe");
    let pending = request(&f, true);
    worker.hear("scan 0");
    worker.tick(2_000);
    worker.hear("scan 2000");
    both(&f, "b.md", "safe");
    assert_eq!(text(&f, "/a.md"), "begin\nend\n");
    fs::remove_file(busy).unwrap();
    let saved = fs::read_to_string(notes(&f).join("a.md")).unwrap();
    assert!(saved.starts_with("begin\nend\nxx"));
    worker.tick(5_000);
    worker.hear("scan 5000");
    complete(pending);
    drop(worker);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", &saved);
    both(&f, "b.md", "safe");
    authors(&f, "/a.md", 1, 1);
    stop(host);
}

#[test]
fn a_directory_fault_reports_the_system_code_and_retries_the_exact_directory() {
    let f = prepared();
    let host = root(&f);
    scan(&f);
    let dir = notes(&f);
    common::mode(&dir, 0o500);
    let made = commits(&f, &["dir", "create"], &["--path", "/sub"]);
    let id = made["detail"]["node"].as_str().unwrap();
    scan(&f);
    let shown = status(&f);
    common::mode(&dir, 0o700);
    let reason = format!("FolderIo (OS {}) since ", libc::EACCES);
    assert!(
        shown.lines().any(|p| p.contains(id) && p.contains(&reason)),
        "{shown}"
    );
    scan(&f);
    assert!(dir.join("sub").is_dir());
    stop(host);
    let host = root(&f);
    scan(&f);
    assert_eq!(resolve(&f, "/sub"), id);
    assert!(!status(&f).contains("FolderIo"));
    stop(host);
}

#[test]
fn without_a_wall_clock_only_an_unlimited_editor_grant_can_take_in_a_save() {
    for term in [0, 2] {
        let f = with_editor_lease(term);
        let host = root(&f);
        create(&f, "/a.md");
        edit(&f, "/a.md", 0, 0, "original");
        stop(host);
        fs::create_dir(notes(&f)).unwrap();
        bind(&f, &notes(&f));
        let host = Child::start(&f, "noclock");
        scan(&f);
        both(&f, "a.md", "original");
        let file = notes(&f).join("a.md");
        fs::write(&file, "file").unwrap();
        scan(&f);
        assert_eq!(fs::read(&file).unwrap(), b"file");
        let shown = status(&f);
        assert_eq!(shown.contains("ClockUnavailable"), term > 0, "{shown}");
        assert_eq!(
            text(&f, "/a.md"),
            if term == 0 { "file" } else { "original" }
        );
        drop(host);
        let host = root(&f);
        scan(&f);
        authors(&f, "/a.md", 1, usize::from(term == 0));
        assert_eq!(fs::read(file).unwrap(), b"file");
        stop(host);
    }
}

#[test]
fn a_changing_new_file_waits_while_a_stable_import_and_an_edit_finish() {
    let f = folder();
    let host = root(&f);
    create(&f, "/b.md");
    scan(&f);
    stop(host);
    let mut worker = Child::after(&f, "miss", 30_000);
    worker.hear("scan 0");
    let busy = f.base.path().join("busy");
    fs::write(notes(&f).join("a.md"), "busy").unwrap();
    fs::write(notes(&f).join("c.md"), "quiet").unwrap();
    fs::write(&busy, []).unwrap();
    edit(&f, "/b.md", 0, 0, "safe");
    let pending = request(&f, true);
    worker.hear("scan 0");
    worker.tick(2_000);
    worker.hear("scan 2000");
    both(&f, "b.md", "safe");
    both(&f, "c.md", "quiet");
    let (exit, out, err) = said(ask(&f, &["tree", "resolve"], &["--path", "/a.md"]));
    assert_eq!(exit, 1, "unstable name already admitted: {out} {err}");
    assert!(err.contains("PathNotFound"), "{err}");
    fs::remove_file(busy).unwrap();
    let saved = fs::read_to_string(notes(&f).join("a.md")).unwrap();
    assert!(saved.starts_with("busyxx"));
    worker.tick(5_000);
    worker.hear("scan 5000");
    // If an intervening commit prompted the first quiet look
    // early, the scan may finish before the last tick.
    worker.tick(7_000);
    complete(pending);
    drop(worker);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", &saved);
    both(&f, "b.md", "safe");
    both(&f, "c.md", "quiet");
    authors(&f, "/a.md", 0, 1);
    authors(&f, "/b.md", 1, 0);
    authors(&f, "/c.md", 0, 1);
    stop(host);
}

#[test]
fn unreadable_markers_retry_without_a_choice_and_block_the_pending_publish() {
    for relative in [".deve/folder.json", ".deve/run"] {
        let f = prepared();
        let host = root(&f);
        scan(&f);
        stop(host);
        let mut child = Child::after(&f, "miss", 30_000);
        child.hear("scan 0");
        let marker = notes(&f).join(relative);
        let before = fs::read(&marker).unwrap();
        common::mode(&marker, 0);
        edit(&f, "/a.md", 0, 0, "change ");
        failure(&f, &["folder", "scan"], &[], "FolderIo");
        child.tick(3_000);
        child.hear("scan 3000");
        let report = status(&f);
        let summary = done(ask(&f, &["repo", "status"], &[]));
        let state = common::cli::result(ask(&f, &["folder", "status"], &[]));
        assert_eq!(text(&f, "/a.md"), "change begin\nend\n");
        assert_eq!(fs::read(notes(&f).join("a.md")).unwrap(), b"begin\nend\n");
        common::mode(&marker, 0o600);
        assert!(
            report.contains(&format!("FolderIo (OS {})", libc::EACCES)),
            "{relative}: {report}"
        );
        assert!(
            summary.contains(&format!("FolderIo (OS {})", libc::EACCES)),
            "{relative}: {summary}"
        );
        assert!(!report.contains("FolderHalted") && !report.contains("FolderRestored"));
        assert_eq!(state["system"], libc::EACCES, "{state}");
        child.tick(4_000);
        child.hear("scan 4000");
        both(&f, "a.md", "change begin\nend\n");
        assert!(!status(&f).contains("FolderIo"));
        assert_eq!(fs::read(&marker).unwrap(), before);
        drop(child);
        let host = root(&f);
        ordinary_scan(&f);
        both(&f, "a.md", "change begin\nend\n");
        authors(&f, "/a.md", 2, 0);
        stop(host);
    }
}

#[test]
fn unknown_staging_names_survive_restart_and_do_not_block_a_publish() {
    let f = prepared();
    let host = root(&f);
    scan(&f);
    stop(host);
    let staging = notes(&f).join(".deve/new");
    let extra = staging.join("extra");
    fs::create_dir(&extra).unwrap();
    fs::write(extra.join("memo.md"), b"file of unknown origin").unwrap();
    fs::write(staging.join("stray"), b"unrecognised file").unwrap();
    let stray_link = staging.join("link");
    std::os::unix::fs::symlink(&extra, &stray_link).unwrap();
    let stage = staging.join("33221100332211003322110033221100");
    fs::write(&stage, b"incomplete").unwrap();
    let host = root(&f);
    edit(&f, "/a.md", 0, 0, "change ");
    scan(&f);
    both(&f, "a.md", "change begin\nend\n");
    assert!(!stage.try_exists().unwrap());
    stop(host);
    let host = root(&f);
    ordinary_scan(&f);
    both(&f, "a.md", "change begin\nend\n");
    assert_eq!(
        fs::read(extra.join("memo.md")).unwrap(),
        b"file of unknown origin"
    );
    assert_eq!(
        fs::read(staging.join("stray")).unwrap(),
        b"unrecognised file"
    );
    assert_eq!(fs::read_link(stray_link).unwrap(), extra);
    assert!(!status(&f).contains("FolderIo"));
    authors(&f, "/a.md", 2, 0);
    stop(host);
}
