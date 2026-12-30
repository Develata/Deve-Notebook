use super::{child::Child, restarts::prepared, *};

#[test]
fn moving_the_root_rebinds_only_the_marked_directory() {
    let f = prepared();
    let host = root(&f);
    scan(&f);
    let state = command(&f, "status");
    assert!(state.contains("notes"), "{state}");
    assert!(done(ask(&f, &["repo", "status"], &[])).contains("folder:"));
    let moved = f.base.path().join("moved");
    fs::rename(notes(&f), &moved).unwrap();
    failure(&f, &["folder", "scan"], &[], "FolderHalted");
    assert!(done(ask(&f, &["repo", "status"], &[])).contains("halted"));
    let wrong = f.base.path().join("another");
    fs::create_dir(&wrong).unwrap();
    let (code, _, _) = common::cli::said(ask(&f, &["folder", "move"], &[wrong.to_str().unwrap()]));
    assert_eq!(code, 1);
    assert_eq!(fs::read_dir(wrong).unwrap().count(), 0);
    done(ask(&f, &["folder", "move"], &[moved.to_str().unwrap()]));
    scan(&f);
    edit(&f, "/a.md", 10, 0, "moved");
    scan(&f);
    stop(host);
    let host = root(&f);
    scan(&f);
    assert!(status(&f).contains("moved"));
    assert_eq!(
        fs::read_to_string(moved.join("a.md")).unwrap(),
        "begin\nend\nmoved"
    );
    assert_eq!(text(&f, "/a.md"), "begin\nend\nmoved");
    assert!(!notes(&f).exists());
    stop(host);
}

#[test]
fn folder_restored_store() {
    use common::writes::{create_left, entries};
    for answer in ["resume", "restore"] {
        let f = prepared();
        let host = root(&f);
        scan(&f);
        stop(host);
        let backup = f.backup();
        let host = root(&f);
        edit(&f, "/a.md", 10, 0, "in a later copy\n");
        scan(&f);
        stop(host);
        f.restore(&backup);
        let extra = notes(&f).join(".deve/old/unknown");
        fs::write(&extra, []).unwrap();
        let host = root(&f);
        failure(&f, &["folder", "scan"], &[], "FolderRestored");
        let details = status(&f);
        assert!(
            details.contains("FolderRestored")
                && details.contains("1 changed, 0 with known text, 0 missing"),
            "{details}"
        );
        assert!(done(ask(&f, &["repo", "status"], &[])).contains("halted"));
        let key = create_left(&f, 55, "forgotten", Some(100));
        let open = entries(&f);
        let mut bare = ask(&f, &["folder", answer], &["--json"]);
        common::cli::at_terminal(&mut bare, None);
        let (exit, out, _) = common::cli::said(bare);
        assert_eq!(exit, 1, "{out}");
        assert!(
            out.contains("NeedsConfirmation") && out.contains(&key),
            "{out}"
        );
        let ((code, _, _), shown) = common::cli::asked(ask(&f, &["folder", answer], &[]), "no\n");
        assert_eq!(code, 1);
        assert_eq!(shown.matches(&key).count(), 1, "{shown}");
        assert_eq!(entries(&f), open);
        assert_eq!(
            fs::read_to_string(notes(&f).join("a.md")).unwrap(),
            "begin\nend\nin a later copy\n"
        );
        stop(host);
        let host = root(&f);
        let (code, shown, err) = common::cli::said(ask(&f, &["folder", answer], &["--yes"]));
        assert_eq!(code, 0, "{shown} {err}");
        assert!(shown.contains(&key), "{shown}");
        assert_eq!(entries(&f), open);
        stop(host);
        // The acknowledged answer survives a stop before the next scan.
        let host = root(&f);
        let out = request(&f, true).output(Instant::now() + std::time::Duration::from_secs(125));
        assert!(out.status.success(), "{out:?}");
        let copy = |cmd: &[&str], args: &[&str]| {
            let (exit, out, err) = common::cli::said(ask(&f, cmd, args));
            assert_eq!(exit, 0, "{err}");
            out
        };
        let wanted = if answer == "resume" {
            "begin\nend\nin a later copy\n"
        } else {
            "begin\nend\n"
        };
        assert_eq!(copy(&["checkout"], &["--path", "/a.md"]), wanted);
        assert_eq!(fs::read_to_string(notes(&f).join("a.md")).unwrap(), wanted);
        let proposals = copy(&["folder", "candidates"], &[]);
        if answer == "restore" {
            let branch = proposals.split_whitespace().next().unwrap();
            let shown = copy(&["folder", "candidates", "show"], &[branch]);
            assert!(shown.contains("in a later copy"), "{shown}");
        } else {
            assert!(proposals.is_empty(), "{proposals}");
        }
        assert!(extra.is_file());
        assert!(copy(&["folder", "kept"], &[]).contains("old:"));
        assert_eq!(entries(&f), open);
        stop(host);
    }
}

#[test]
fn folder_one_host() {
    // The copies share the process of their device, or a copied device
    // directory gives the second one a process of its own.
    for shared in [true, false] {
        let f = prepared();
        let host = root(&f);
        scan(&f);
        stop(host);
        let mut other = Fixture::empty();
        other.store = other.base.path().join("copy");
        common::writes::copy_store(&f.store, &other.store);
        if shared {
            other.device = f.device.clone();
            other.run = f.run.clone();
        } else {
            other.device = other.base.path().join("device-copy");
            common::writes::copy_store(&f.device, &other.device);
        }
        let host = root(&f);
        scan(&f);
        let second = (!shared).then(|| root(&other));
        failure(&other, &["folder", "scan"], &[], "FolderInUse");
        assert!(status(&other).contains("FolderInUse"));
        edit(&f, "/a.md", 0, 0, "first\n");
        scan(&f);
        both(&f, "a.md", "first\nbegin\nend\n");
        second.into_iter().chain([host]).for_each(stop);
        let second = root(&other);
        failure(&other, &["folder", "scan"], &[], "FolderRestored");
        assert_eq!(text(&other, "/a.md"), "begin\nend\n");
        assert_eq!(
            fs::read_to_string(notes(&f).join("a.md")).unwrap(),
            "first\nbegin\nend\n"
        );
        stop(second);
    }
}

#[test]
fn folder_restore() {
    let f = prepared();
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "begin\nend\n");
    stop(host);
    fs::write(notes(&f).join(".deve/run"), "fe".repeat(16)).unwrap();
    let host = root(&f);
    failure(&f, &["folder", "scan"], &[], "FolderRestored");
    fs::remove_file(notes(&f).join("a.md")).unwrap();
    done(ask(&f, &["folder", "restore"], &[]));
    stop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "begin\nend\n");
    authors(&f, "/a.md", 1, 0);
    stop(host);
}

#[test]
fn folder_halted() {
    for count in [2, 20] {
        let f = with_editor();
        let host = root(&f);
        for i in 0..count {
            create(&f, &format!("/{i}.md"));
        }
        stop(host);
        fs::create_dir(notes(&f)).unwrap();
        bind(&f, &notes(&f));
        let mut child = Child::start(&f, "miss");
        scan(&f);
        child.tick(601_000);
        child.hear("scan 601000");
        if count == 20 {
            for i in 0..10 {
                fs::remove_file(notes(&f).join(format!("{i}.md"))).unwrap();
                // Two scans, separated by a controlled ten seconds.
                let check = request(&f, true);
                child.hear(&format!("scan {}", 601_000 + i * 11_000));
                let now = 601_000 + (i + 1) * 11_000;
                child.tick(now);
                child.hear(&format!("scan {now}"));
                complete(check);
            }
            fs::remove_file(notes(&f).join("10.md")).unwrap();
        } else {
            for i in 0..count {
                fs::remove_file(notes(&f).join(format!("{i}.md"))).unwrap();
            }
        }
        failure(&f, &["folder", "scan"], &[], "FolderHalted");
        assert!(status(&f).contains("FolderHalted"));
        drop(child);
        let worker = Child::start(&f, "fast");
        // Keep the wall time within the recovery window.
        done(ask(&f, &["folder", "restore"], &[]));
        scan(&f);
        drop(worker);
        let host = root(&f);
        scan(&f);
        for i in 0..count {
            both(&f, &format!("{i}.md"), "");
        }
        stop(host);
    }
}
