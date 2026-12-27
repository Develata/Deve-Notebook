//! Snapshots are taken only with a stopped host. Unclaimed objects
//! in old/ may be the last copy. A rollback cannot identify their owner.
use super::{
    child::Child,
    restarts::{STEPS, prepared, trial},
    *,
};

const SAVE: &str = "outside\nbegin\nend\n";
const CURRENT: &str = "begin\nend\napp\n";
const MERGED: &str = "outside\nbegin\nend\napp\n";

fn different_run(f: &Fixture, absent: bool) {
    let key = notes(f).join(".deve/run");
    if absent {
        fs::remove_file(key).unwrap();
    } else {
        let mut bytes = fs::read(&key).unwrap();
        bytes[0] = if bytes[0] == b'a' { b'b' } else { b'a' };
        fs::write(key, bytes).unwrap();
    }
}

fn assert_answer(f: &Fixture, choice: &str, current: &str, merged: &str) {
    let want = if choice == "restore" { current } else { merged };
    both(f, "a.md", want);
    let drafts = command(f, "candidates");
    if choice == "restore" {
        assert_eq!(drafts.lines().count(), 1, "{drafts}");
        assert!(drafts.contains("Restored"), "{drafts}");
        let id = drafts.split_whitespace().next().unwrap();
        let diff = done(ask(f, &["folder", "candidates", "show"], &[id]));
        assert!(diff.contains("outside"), "{diff}");
    } else {
        assert!(drafts.is_empty(), "{drafts}");
    }
}

#[test]
fn a_committed_answer_survives_a_kill_even_if_the_number_was_missing() {
    for choice in ["restore", "resume"] {
        for absent in [true, false] {
            eprintln!("whole-folder {choice} absent={absent}");
            let f = prepared();
            let host = Child::start(&f, "fast");
            scan(&f);
            drop(host);
            different_run(&f, absent);
            fs::write(notes(&f).join("a.md"), SAVE).unwrap();
            let host = Child::start(&f, "fast");
            failure(&f, &["folder", "scan"], &[], "FolderRestored");
            host.arm(&f, "Answer", false);
            let pending = Running::spawn(ask(&f, &["folder", choice], &["--yes"]));
            host.hear("Answer");
            drop(pending);
            drop(host);
            let host = Child::start(&f, "fast");
            scan(&f);
            assert_answer(&f, choice, "begin\nend\n", SAVE);
            drop(host);
            let host = root(&f);
            scan(&f);
            assert_answer(&f, choice, "begin\nend\n", SAVE);
            authors(&f, "/a.md", 1, usize::from(choice == "resume"));
            stop(host);
        }
    }
}

#[test]
fn only_the_current_store_can_proceed_after_an_interrupted_handover() {
    for step in ["RunPrepared", "RunSwitched", "RunClosed"] {
        eprintln!("number {step}");
        let f = prepared();
        let host = Child::start(&f, "fast");
        scan(&f);
        drop(host);
        let mut copy = Fixture::empty();
        copy.device = f.device.clone();
        copy.store = copy.base.path().join("copy");
        common::writes::copy_store(&f.store, &copy.store);
        fs::write(f.base.path().join(step), "stop").unwrap();
        let first = Child::start(&f, "fast");
        first.hear(step);
        let waiting = root(&copy);
        failure(&copy, &["folder", "scan"], &[], "FolderInUse");
        stop(waiting);
        drop(first);
        let (winner, stale) = if step == "RunPrepared" {
            (&copy, &f)
        } else {
            (&f, &copy)
        };
        let first = root(winner);
        edit(winner, "/a.md", 0, 0, "winner ");
        scan(winner);
        assert_eq!(text(winner, "/a.md"), "winner begin\nend\n");
        assert_eq!(
            fs::read(notes(&f).join("a.md")).unwrap(),
            b"winner begin\nend\n"
        );
        stop(first);
        let second = root(stale);
        failure(stale, &["folder", "scan"], &[], "FolderRestored");
        assert_eq!(text(stale, "/a.md"), "begin\nend\n");
        assert_eq!(
            fs::read(notes(&f).join("a.md")).unwrap(),
            b"winner begin\nend\n"
        );
        stop(second);
    }
}

#[test]
fn a_rollback_to_each_publish_step_preserves_known_and_unowned_saves() {
    for (i, step) in STEPS.into_iter().enumerate() {
        eprintln!("restoring {step}");
        let f = prepared();
        // The content is at P before Swap and at the displaced inode
        // afterwards. The staged file must never count as an edit.
        let early = matches!(step, "Look" | "Stage" | "Open");
        trial(&f, step, (!early).then_some(SAVE), false);
        let file = notes(&f).join("a.md");
        if early {
            fs::write(&file, SAVE).unwrap();
        }
        // A killed writer need not have left the checksum file
        // of a clean shutdown. Copy exactly the files it did leave.
        let snapshot = f.base.path().join("snapshot");
        common::writes::copy_store(&f.store, &snapshot);
        let before = fs::read(&file).unwrap();
        let unknown = notes(&f).join(".deve/old/empty");
        fs::write(&unknown, []).unwrap();
        // Show an actual newer store to the CLI, restore only the
        // closed snapshot. The folder run no longer agrees with it.
        different_run(&f, i % 2 == 0);
        let host = Child::start(&f, "fast");
        failure(&f, &["folder", "scan"], &[], "FolderRestored");
        edit(&f, "/a.md", 0, 0, "after backup ");
        assert_eq!(fs::read(&file).unwrap(), before);
        drop(host);
        fs::rename(&f.store, f.base.path().join("later")).unwrap();
        fs::rename(&snapshot, &f.store).unwrap();
        let host = Child::start(&f, "fast");
        failure(&f, &["folder", "scan"], &[], "FolderRestored");
        assert_eq!(fs::read(&file).unwrap(), before);
        assert_eq!(text(&f, "/a.md"), CURRENT);
        host.arm(&f, "AfterNames", false);
        done(ask(&f, &["folder", "restore"], &["--yes"]));
        host.hear("AfterNames");
        drop(host);
        let host = Child::start(&f, "fast");
        scan(&f);
        assert_answer(&f, "restore", CURRENT, MERGED);
        drop(host);
        let host = root(&f);
        scan(&f);
        assert_answer(&f, "restore", CURRENT, MERGED);
        assert!(command(&f, "kept").contains("old:"));
        assert_eq!(fs::read(&unknown).unwrap(), b"");
        authors(&f, "/a.md", 2, 0);
        stop(host);
    }
}

#[test]
fn old_placements_return_on_either_answer_without_importing_the_same_text_twice() {
    for choice in ["restore", "resume"] {
        let f = prepared();
        let host = Child::start(&f, "fast");
        let original = resolve(&f, "/a.md");
        let returned = create(&f, "/b.md");
        create(&f, "/c.md");
        edit(&f, "/b.md", 0, 0, "second");
        scan(&f);
        let root_path = notes(&f);
        let shelf = f.base.path().join("shelf");
        fs::rename(root_path.join("b.md"), &shelf).unwrap();
        scan(&f);
        let trash = done(ask(&f, &["tree", "list"], &["--trash"]));
        assert!(trash.contains("b.md"), "{trash}");
        commits(
            &f,
            &["tree", "rename"],
            &["--path", "/a.md", "--name", "now.md"],
        );
        scan(&f);
        both(&f, "now.md", "begin\nend\n");
        drop(host);

        fs::rename(root_path.join("now.md"), root_path.join("a.md")).unwrap();
        fs::rename(&shelf, root_path.join("b.md")).unwrap();
        fs::write(root_path.join("added.md"), "unknown").unwrap();
        different_run(&f, false);
        let host = Child::start(&f, "fast");
        failure(&f, &["folder", "scan"], &[], "FolderRestored");
        assert_eq!(resolve(&f, "/now.md"), original);
        done(ask(&f, &["folder", choice], &["--yes"]));
        scan(&f);
        drop(host);
        let host = root(&f);
        scan(&f);
        assert_eq!(resolve(&f, "/a.md"), original);
        assert_eq!(resolve(&f, "/b.md"), returned);
        both(&f, "a.md", "begin\nend\n");
        both(&f, "b.md", "second");
        both(&f, "added.md", "unknown");
        authors(&f, "/a.md", 1, 0);
        authors(&f, "/b.md", 1, 0);
        authors(&f, "/added.md", 0, 1);
        assert!(!root_path.join("now.md").exists());
        stop(host);
    }
}

#[test]
fn a_restored_directory_with_a_different_inode_requires_an_explicit_rebind() {
    let f = prepared();
    let host = root(&f);
    scan(&f);
    stop(host);
    let dir = notes(&f);
    let old = f.base.path().join("old-root");
    fs::rename(&dir, &old).unwrap();
    fs::create_dir(&dir).unwrap();
    fs::rename(old.join(".deve"), dir.join(".deve")).unwrap();
    fs::write(dir.join("a.md"), SAVE).unwrap();
    let host = root(&f);
    failure(&f, &["folder", "scan"], &[], "FolderHalted");
    done(ask(&f, &["folder", "move"], &[dir.to_str().unwrap()]));
    failure(&f, &["folder", "scan"], &[], "FolderRestored");
    assert_eq!(fs::read(dir.join("a.md")).unwrap(), SAVE.as_bytes());
    done(ask(&f, &["folder", "restore"], &["--yes"]));
    scan(&f);
    assert_answer(&f, "restore", "begin\nend\n", SAVE);
    stop(host);
    let host = root(&f);
    scan(&f);
    assert_answer(&f, "restore", "begin\nend\n", SAVE);
    assert_eq!(fs::read(old.join("a.md")).unwrap(), b"begin\nend\n");
    stop(host);
}
