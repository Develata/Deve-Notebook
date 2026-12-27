//! Bind through the same executable that made the notebook. Stop and
//! reopen the host even after a refused command.
use super::*;
use common::cli::{asked, at_terminal, result};

fn path(dir: &Path) -> &str {
    dir.to_str().unwrap()
}

pub(super) fn attach(f: &Fixture, dir: &Path) -> String {
    let message = done(ask(f, &["folder", "attach"], &[path(dir), "--yes"]));
    assert!(
        message.contains("/.deve") && message.contains(".stignore"),
        "{message}"
    );
    message
}

#[test]
fn first_scan_timeout_keeps_the_attachment_receipt() {
    let f = with_editor();
    let dir = notes(&f);
    fs::create_dir(&dir).unwrap();
    let host = super::child::Child::start(&f, "miss");
    // Stop the worker after its attach reply and before the first scan.
    fs::write(f.base.path().join("NameLimit"), "resume").unwrap();
    let client = Running::spawn(ask(
        &f,
        &["folder", "attach"],
        &[path(&dir), "--yes", "--deadline-ms", "5000", "--json"],
    ));
    host.hear("NameLimit");
    let out = client.output(Instant::now() + WAIT);
    let receipt: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["outcome"], "done", "{receipt}");
    assert!(out.status.success());
    assert_eq!(receipt["notices"]["first_scan"], "DeadlineExceeded");
    let id = receipt["result"]["id"].as_str().unwrap();
    drop(host);
    let host = root(&f);
    scan(&f);
    assert!(status(&f).contains(id));
    stop(host);
}

#[test]
fn preview_counts_names_before_consent_and_leaves_both_sides_alone() {
    let f = with_editor();
    let dir = notes(&f);
    fs::create_dir(&dir).unwrap();
    let host = root(&f);
    for name in ["same.md", "diff.md", "out.md"] {
        let place = format!("/{name}");
        create(&f, &place);
        edit(&f, &place, 0, 0, name);
    }
    for (name, bytes) in [
        ("same.md", "same.md"),
        ("diff.md", "other"),
        ("new.md", "incoming"),
        ("skip.md", "ignored"),
        ("a.txt", "not a document"),
        (".hidden.md", "hidden"),
        (".deveignore", "skip.md"),
    ] {
        fs::write(dir.join(name), bytes).unwrap();
    }
    let cmd = || ask(&f, &["folder", "attach"], &[path(&dir)]);
    let ((code, _, err), prompt) = asked(cmd(), "no\n");
    assert_eq!(code, 1, "{err}");
    assert!(
        prompt.contains("2 incoming") && prompt.contains("2 outgoing"),
        "{prompt}"
    );
    assert_eq!(prompt.matches("Type yes").count(), 1);
    let mut bare = cmd();
    at_terminal(&mut bare, None);
    let (exit, _, err) = said(bare);
    assert_eq!(exit, 1);
    assert!(
        err.contains("NeedsConfirmation") && err.contains("2 incoming"),
        "{err}"
    );
    failure(
        &f,
        &["folder", "attach"],
        &[path(&dir)],
        "NeedsConfirmation",
    );
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 7);
    assert_eq!(text(&f, "/diff.md"), "diff.md");
    failure(&f, &["folder", "status"], &[], "NoFolder");
    stop(host);
    let host = root(&f);
    let ((code, out, err), prompt) = asked(cmd(), "yes\n");
    assert_eq!(code, 0, "{err}");
    assert_eq!(prompt.matches("Type yes").count(), 1);
    assert!(
        out.contains("2 incoming") && out.contains("2 outgoing"),
        "{out}"
    );
    scan(&f);
    both(&f, "same.md", "same.md");
    authors(&f, "/same.md", 1, 0);
    both(&f, "out.md", "out.md");
    both(&f, "new.md", "incoming");
    let contents = fs::read_dir(&dir)
        .unwrap()
        .map(Result::unwrap)
        .filter(|e| e.file_type().unwrap().is_file())
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .collect::<Vec<_>>();
    assert!(contents.contains(&"other".to_owned()) && contents.contains(&"diff.md".to_owned()));
    assert_eq!(fs::read_to_string(dir.join("skip.md")).unwrap(), "ignored");
    failure(
        &f,
        &["folder", "attach"],
        &[path(&dir), "--yes"],
        "FolderAlreadyAttached",
    );
    stop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "new.md", "incoming");
    authors(&f, "/new.md", 0, 1);
    stop(host);
}

#[test]
fn folder_other_folder() {
    let f = with_editor();
    let dir = notes(&f);
    let next = f.base.path().join("export");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&next).unwrap();
    let host = root(&f);
    for n in 0..5 {
        let place = format!("/{n}.md");
        create(&f, &place);
        edit(&f, &place, 0, 0, &format!("d{n}"));
    }
    let first = attach(&f, &dir);
    assert!(first.contains("5 outgoing"), "{first}");
    // An immediate detach after the initial export is a supported
    // way to take a copy. No scan request in between.
    for n in 0..5 {
        both(&f, &format!("{n}.md"), &format!("d{n}"));
    }
    fs::write(dir.join("0.md"), "d0 outside").unwrap();
    scan(&f);
    let id = status(&f)
        .lines()
        .next()
        .unwrap()
        .strip_prefix("folder: ")
        .unwrap()
        .to_owned();
    failure(
        &f,
        &["folder", "forget"],
        &[&id, "--yes"],
        "FolderAlreadyAttached",
    );
    let detached = result(ask(&f, &["folder", "detach"], &[]));
    assert_eq!(detached["id"], id);
    failure(&f, &["folder", "detach"], &[], "NoFolder");
    failure(&f, &["folder", "scan"], &[], "NoFolder");
    assert!(done(ask(&f, &["repo", "status"], &[])).contains("folder: none"));
    stop(host);
    fs::write(dir.join("1.md"), "d1 during").unwrap();
    let host = root(&f);
    let start = result(ask(&f, &["folder", "attach"], &[path(&next), "--yes"]));
    assert_ne!(start["id"], id);
    assert_eq!(start["outgoing"], "5");
    done(ask(&f, &["folder", "detach"], &[]));
    for n in 0..5 {
        let name = format!("{n}.md");
        let want = if n == 0 {
            "d0 outside".into()
        } else {
            format!("d{n}")
        };
        assert_eq!(fs::read_to_string(next.join(&name)).unwrap(), want);
        assert_eq!(text(&f, &format!("/{name}")), want);
    }
    attach(&f, &dir);
    scan(&f);
    assert!(status(&f).contains(&id));
    both(&f, "0.md", "d0 outside");
    both(&f, "1.md", "d1 during");
    authors(&f, "/0.md", 1, 1);
    authors(&f, "/1.md", 1, 1);
    stop(host);
    let host = root(&f);
    scan(&f);
    for n in 0..5 {
        authors(&f, &format!("/{n}.md"), 1, usize::from(n < 2));
    }
    stop(host);
}

#[cfg(feature = "owner")]
#[test]
fn init_attaches_its_editor_and_undo_keeps_the_save() {
    use common::{
        host::run_within,
        owner::{LONG, founded},
    };
    deve();
    run_within(LONG, async {
        let (f, created) = founded().await;
        let own = created["person"].as_str().unwrap();
        let outside = created["external_editor"].as_str().unwrap();
        assert_ne!(own, outside);
        fs::create_dir(notes(&f)).unwrap();
        let host = root(&f);
        attach(&f, &notes(&f));
        assert!(status(&f).contains(&format!("author: {outside}")));
        create(&f, "/two.md");
        edit(&f, "/two.md", 0, 0, "mine");
        scan(&f);
        fs::write(notes(&f).join("two.md"), "mine + yours").unwrap();
        scan(&f);
        let history = past(&f, "/two.md");
        let intent = history
            .split_once(&format!("author {own} intent "))
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap();
        assert!(
            history.contains(&format!("author {outside} intent ")),
            "{history}"
        );
        stop(host);
        let host = root(&f);
        commits(&f, &["undo"], &[intent]);
        scan(&f);
        both(&f, "two.md", " + yours");
        stop(host);
        let host = root(&f);
        both(&f, "two.md", " + yours");
        assert!(past(&f, "/two.md").contains(outside));
        stop(host);
    });
}

#[test]
fn attach_names_the_required_grant_without_a_terminal() {
    let f = Fixture::initialized();
    fs::create_dir(notes(&f)).unwrap();
    let host = root(&f);
    let mut cmd = ask(&f, &["folder", "attach"], &[path(&notes(&f)), "--yes"]);
    at_terminal(&mut cmd, None);
    let (exit, _, error) = said(cmd);
    assert_eq!(exit, 1, "{error}");
    for word in [
        "FolderAuthorMissing",
        "deve grant",
        "--root",
        "--device",
        &common_key(&f),
        "--author new:external_editor",
        "--caps text,tree",
        "--label",
    ] {
        assert!(error.contains(word), "{error}");
    }
    assert_eq!(fs::read_dir(notes(&f)).unwrap().count(), 0);
    stop(host);
    let host = root(&f);
    failure(
        &f,
        &["folder", "attach"],
        &[path(&notes(&f)), "--yes"],
        "FolderAuthorMissing",
    );
    failure(&f, &["folder", "status"], &[], "NoFolder");
    stop(host);
}

#[cfg(feature = "owner")]
#[test]
fn a_server_without_root_code_gives_a_usable_editor_grant() {
    use common::{host::server_binary, owner};

    // The test process can sign. Neither the server nor its attach
    // client has the root commands or their dependencies.
    let target = tempfile::tempdir_in(deve().parent().unwrap()).unwrap();
    let server = server_binary(target.path());
    let f = Fixture::initialized();
    common::cli::configure(&f, &f.store, &f.repo.0);
    let dir = notes(&f);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("server.md"), "outside").unwrap();
    let attach = || {
        let cmd = ask(&f, &["folder", "attach"], &[path(&dir), "--yes"]);
        let mut command = std::process::Command::new(&server);
        command
            .env_clear()
            .current_dir(f.base.path())
            .args(cmd.get_args());
        command
    };
    let host = ready(&f, &server);
    let ((exit, out, err), shown) = owner::converse(attach(), |question| {
        question
            .ends_with("Root file path (empty to stop): ")
            .then(|| "\n".into())
    });
    assert_eq!((exit, out.as_str(), shown.as_str()), (1, "", ""), "{err}");
    assert!(err.contains("FolderAuthorMissing"), "{err}");
    let grant = err
        .lines()
        .find_map(|line| {
            line.split_once("deve grant --root FILE ")
                .map(|(_, args)| args)
        })
        .unwrap_or_else(|| panic!("{err}"));
    assert_eq!(
        grant,
        format!(
            "--device {} --author new:external_editor --caps text,tree --label folder-editor",
            common_key(&f)
        )
    );
    assert!(!dir.join(".deve").exists());
    stop(host);

    let host = ready(&f, &server);
    failure(&f, &["folder", "status"], &[], "NoFolder");
    // The owner supplies the root file at the placeholder. Follow
    // the displayed arguments exactly, without invoking a shell.
    owner::seal_root(&f);
    let signed = owner::signs(
        &f,
        &["grant"],
        &grant.split_whitespace().collect::<Vec<_>>(),
    );
    assert_eq!(signed.exit, 0, "{signed:?}");
    done(attach());
    both(&f, "server.md", "outside");
    let editor = status(&f)
        .lines()
        .find_map(|l| l.strip_prefix("author: "))
        .unwrap()
        .to_owned();
    assert!(past(&f, "/server.md").contains(&format!("author {editor} intent ")));
    stop(host);
    let host = ready(&f, &server);
    scan(&f);
    both(&f, "server.md", "outside");
    assert!(status(&f).contains(&format!("author: {editor}")));
    stop(host);
}

fn common_key(f: &Fixture) -> String {
    f.key().0.iter().map(|n| format!("{n:02x}")).collect()
}

#[test]
fn a_stranger_or_an_ordinary_deve_directory_is_never_adopted() {
    let source = with_editor();
    fs::create_dir(notes(&source)).unwrap();
    let host = root(&source);
    attach(&source, &notes(&source));
    done(ask(&source, &["folder", "detach"], &[]));
    stop(host);
    let f = with_editor();
    let host = root(&f);
    let dir = notes(&f);
    fs::create_dir(&dir).unwrap();
    let meta = dir.join(".deve");
    fs::create_dir(&meta).unwrap();
    fs::create_dir(meta.join("run")).unwrap();
    let original = fs::read(notes(&source).join(".deve/folder.json")).unwrap();
    let refused = || {
        failure(
            &f,
            &["folder", "attach"],
            &[path(&dir), "--yes"],
            "FolderBoundElsewhere",
        );
        assert!(meta.join("run").is_dir());
        assert!(!meta.join("new").exists());
        assert!(!meta.join("lock").exists());
    };
    refused();
    assert_eq!(fs::read_dir(&meta).unwrap().count(), 1);
    fs::write(meta.join("folder.json"), &original).unwrap();
    refused();
    assert_eq!(fs::read_dir(&meta).unwrap().count(), 2);
    assert_eq!(fs::read(meta.join("folder.json")).unwrap(), original);
    stop(host);
    let host = root(&f);
    failure(&f, &["folder", "status"], &[], "NoFolder");
    refused();
    stop(host);
}

#[test]
fn the_second_handle_must_not_take_the_exclusive_lock() {
    let f = with_editor();
    let dir = notes(&f);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("document.md"), "personal").unwrap();
    let worker = super::child::Child::start(&f, "fast");
    worker.arm(&f, "LockLost", true);
    let (exit, _, err) = said(ask(&f, &["folder", "attach"], &[path(&dir), "--yes"]));
    assert_eq!(exit, 1, "{err}");
    assert!(
        err.contains("FolderUnsupported") && err.contains("second lock"),
        "{err}"
    );
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    assert_eq!(fs::read(dir.join("document.md")).unwrap(), b"personal");
    drop(worker);
    let host = root(&f);
    failure(&f, &["folder", "status"], &[], "NoFolder");
    attach(&f, &dir);
    both(&f, "document.md", "personal");
    stop(host);
}

#[test]
fn binding_is_visible_when_attach_has_committed_but_not_replied() {
    let f = with_editor();
    let dir = notes(&f);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("outside.md"), "saved").unwrap();
    let worker = super::child::Child::start(&f, "fast");
    worker.arm(&f, "Binding", false);
    let cmd = Running::spawn(ask(&f, &["folder", "attach"], &[path(&dir), "--yes"]));
    worker.hear("Binding");
    let marker: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join(".deve/folder.json")).unwrap()).unwrap();
    let id = marker["folder"].as_str().unwrap();
    let seen = said(ask(&f, &["folder", "status"], &[]));
    let forget = said(ask(&f, &["folder", "forget"], &[id, "--yes"]));
    assert!(
        forget.0 == 1 && forget.2.contains("FolderAlreadyAttached"),
        "{forget:?}"
    );
    drop(cmd);
    drop(worker);
    let host = root(&f);
    scan(&f);
    both(&f, "outside.md", "saved");
    assert!(status(&f).contains(id));
    stop(host);
    assert_eq!(seen.0, 0, "{seen:?}");
    assert!(
        seen.1.contains(id) && !seen.1.contains("NoFolder"),
        "{seen:?}"
    );
}

#[test]
fn interrupted_initial_attachment_is_repeatable() {
    for step in [
        "Marker",
        "AttachLock",
        "Trials",
        "InitialRun",
        "Install",
        "BeforeBinding",
        "Binding",
    ] {
        eprintln!("interrupt {step}");
        let f = with_editor();
        let dir = notes(&f);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("outside.md"), "please keep").unwrap();
        let worker = super::child::Child::start(&f, "fast");
        worker.arm(&f, step, false);
        let cmd = Running::spawn(ask(&f, &["folder", "attach"], &[path(&dir), "--yes"]));
        worker.hear(step);
        drop(cmd);
        drop(worker);
        assert_eq!(fs::read(dir.join("outside.md")).unwrap(), b"please keep");
        if dir.join(".deve").exists() {
            assert!(dir.join(".deve/folder.json").is_file());
            assert!(dir.join(".deve/run").is_file());
        }
        let host = root(&f);
        if step == "Binding" {
            failure(
                &f,
                &["folder", "attach"],
                &[path(&dir), "--yes"],
                "FolderAlreadyAttached",
            );
            scan(&f);
        } else {
            failure(&f, &["folder", "status"], &[], "NoFolder");
            attach(&f, &dir);
        }
        both(&f, "outside.md", "please keep");
        authors(&f, "/outside.md", 0, 1);
        stop(host);
    }
}

#[cfg(feature = "owner")]
#[test]
fn a_saved_confirmation_cannot_accept_a_different_scan() {
    let f = with_editor();
    let dir = notes(&f);
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("outside.md"), "first").unwrap();
    let host = root(&f);
    let cmd = ask(&f, &["folder", "attach"], &[path(&dir)]);
    let file = dir.join("outside.md");
    let ((exit, _, err), prompt) = common::owner::converse(cmd, move |s| {
        if s.ends_with("Type yes to go on: ") {
            fs::write(&file, "later").unwrap();
            Some("yes\n".into())
        } else {
            None
        }
    });
    assert_eq!(exit, 1, "{prompt} {err}");
    assert!(
        err.contains("NeedsConfirmation") && err.contains("changed"),
        "{err}"
    );
    assert!(!dir.join(".deve").exists());
    assert_eq!(fs::read(dir.join("outside.md")).unwrap(), b"later");
    stop(host);
    let host = root(&f);
    failure(&f, &["folder", "status"], &[], "NoFolder");
    attach(&f, &dir);
    both(&f, "outside.md", "later");
    stop(host);
}

#[cfg(feature = "owner")]
#[test]
fn an_older_store_asks_once_and_reuses_the_same_editor_after_revocation() {
    use common::{
        host::run_within,
        owner::{self, LONG, PASS, asks, converse, script},
    };
    deve();
    run_within(LONG, async {
        let f = Fixture::initialized();
        owner::seal_root(&f);
        common::cli::configure(&f, &f.store, &f.repo.0);
        let dir = notes(&f);
        fs::create_dir(&dir).unwrap();
        let host = root(&f);
        let original = owner::live(&f, f.key()).await;
        let attach = || ask(&f, &["folder", "attach"], &[path(&dir), "--yes"]);
        let root_path = owner::root_path(&f);
        let ask_root = (
            "Root file path (empty to stop): ",
            path(&root_path).to_string(),
        );
        let no = ("Type yes to go on: ", "no".into());
        let yes = ("Type yes to go on: ", "yes".into());
        let ((code, _, err), shown) = converse(attach(), script([ask_root.clone(), no]));
        assert_eq!(code, 1, "{err} {shown}");
        assert!(
            err.contains("NeedsConfirmation") && shown.contains("external_editor"),
            "{err} {shown}"
        );
        assert_eq!(owner::live(&f, f.key()).await, original);
        assert!(!dir.join(".deve").exists());
        let ((code, out, err), shown) = converse(
            attach(),
            script([ask_root, yes, (asks::OLD, PASS.to_owned())]),
        );
        assert_eq!(code, 0, "{out} {err} {shown}");
        assert_eq!(shown.matches("Passphrase of").count(), 1);
        assert_eq!(shown.matches("Type yes").count(), 1);
        assert!(
            shown.contains("text, tree")
                && !shown.contains("undo_own")
                && shown.contains("every proposal branch"),
            "{shown}"
        );
        let mut current = owner::live(&f, f.key()).await;
        current.retain(|op| !original.contains(op));
        assert_eq!(current.len(), 1);
        let state = status(&f);
        let actor = state
            .lines()
            .find_map(|s| s.strip_prefix("author: "))
            .unwrap()
            .to_owned();
        create(&f, "/a.md");
        edit(&f, "/a.md", 0, 0, "by person");
        scan(&f);
        let revoked = owner::signs(&f, &["revoke", "grant"], &[&owner::id(current[0])]);
        assert_eq!(revoked.exit, 0, "{revoked:?}");
        fs::write(dir.join("a.md"), "by person and editor").unwrap();
        scan(&f);
        assert!(status(&f).contains("FolderAuthorMissing"));
        assert_eq!(text(&f, "/a.md"), "by person");
        done(ask(&f, &["folder", "detach"], &[]));
        stop(host);
        let host = root(&f);
        let mut unavailable = attach();
        at_terminal(&mut unavailable, None);
        let (code, _, err) = said(unavailable);
        let target = format!("{actor}:external_editor");
        assert_eq!(code, 1, "{err}");
        assert!(err.contains(&target), "{err}");
        let grant = owner::signs(
            &f,
            &["grant"],
            &[
                "--device",
                &common_key(&f),
                "--author",
                &target,
                "--caps",
                "text,tree",
                "--label",
                "folder-editor",
            ],
        );
        assert_eq!(grant.exit, 0, "{grant:?}");
        done(attach());
        both(&f, "a.md", "by person and editor");
        let history = past(&f, "/a.md");
        assert!(
            history.contains(&"03".repeat(32)) && history.contains(&actor),
            "{history}"
        );
        stop(host);
        let host = root(&f);
        scan(&f);
        both(&f, "a.md", "by person and editor");
        assert_eq!(past(&f, "/a.md"), history);
        stop(host);
    });
}
