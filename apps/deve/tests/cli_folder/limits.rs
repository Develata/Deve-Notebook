use super::invalid::{copies, export};
use super::{child::Child, restarts::prepared, *};

fn run_limit(kind: &str, code: &str, before: &str, after: &str) {
    let f = folder();
    let host = Child::start(&f, "fast");
    let id = create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, before);
    create(&f, "/other.md");
    scan(&f);
    let past_before = past(&f, "/a.md");
    let injected = f.base.path().join(kind);
    if kind != "Breaks" {
        fs::write(&injected, "limit").unwrap();
    }
    let path = notes(&f).join("a.md");
    fs::write(&path, after).unwrap();
    scan(&f);
    let shown = status(&f);
    assert!(
        shown
            .lines()
            .any(|line| line.contains(&id) && line.contains(code)),
        "{shown}"
    );
    assert_eq!(past(&f, "/a.md"), past_before);
    assert_eq!(text(&f, "/a.md"), before);
    assert_eq!(fs::read(&path).unwrap(), after.as_bytes());
    edit(&f, "/other.md", 0, 0, "the other document");
    scan(&f);
    both(&f, "other.md", "the other document");
    drop(host);
    let host = root(&f);
    scan(&f);
    assert!(status(&f).contains(code));
    assert_eq!(fs::read(&path).unwrap(), after.as_bytes());
    let saved = copies(&f);
    assert_eq!(saved.len(), 1);
    assert_eq!(export(&f, &saved[0], "copy"), after.as_bytes());
    edit(&f, "/a.md", 0, 0, "app ");
    scan(&f);
    assert_eq!(text(&f, "/a.md"), format!("app {before}"));
    assert_eq!(fs::read(&path).unwrap(), after.as_bytes());
    stop(host);
}

#[test]
fn folder_too_many_changes() {
    run_limit("Ops", "TooManyChanges", "one", "one more");
    run_limit("Capacity", "CapacityExceeded", "two", "new content");
    // The real break budget, independent of op count. A search of
    // twenty per complete gap and twenty-one for the final gap.
    let (cr, lf) = ("\r".repeat(10), "\n".repeat(10));
    let before = format!("first{}", format!("{cr}{lf}Z").repeat(5000));
    let after = format!(
        "first{}{}{cr}Z",
        format!("{lf}{cr}Z").repeat(4999),
        "\n".repeat(11)
    );
    run_limit("Breaks", "TooManyChanges", &before, &after);
}

#[test]
fn a_base_too_wide_for_an_op_preserves_the_whole_save() {
    run_limit("Body", "BaseNotRepresentable", "a\nb\n", "a\r\nb\r\n");
}

#[test]
fn an_oversize_file_prevents_even_a_requested_replacement() {
    use deve_ledger::store::folder::Fingerprint;
    let f = prepared();
    let host = Child::start(&f, "fast");
    scan(&f);
    let id = resolve(&f, "/a.md");
    let file = notes(&f).join("a.md");
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    let bytes = || Fingerprint::stream(fs::File::open(&file).unwrap()).unwrap();
    let saved = bytes();
    let check = || {
        let state = status(&f);
        assert!(
            state
                .lines()
                .any(|s| s.contains(&id) && s.contains("FileTooLarge")),
            "{state}"
        );
        assert_eq!(bytes(), saved);
        assert!(copies(&f).is_empty());
        assert!(command(&f, "candidates").is_empty());
    };
    scan(&f);
    check();
    edit(&f, "/a.md", 10, 0, "app\n");
    done(ask(&f, &["folder", "restore"], &[&id]));
    scan(&f);
    check();
    drop(host);
    let host = root(&f);
    scan(&f);
    check();
    assert_eq!(text(&f, "/a.md"), "begin\nend\napp\n");
    fs::write(file, "new\nbegin\nend\n").unwrap();
    scan(&f);
    both(&f, "a.md", "new\nbegin\nend\napp\n");
    authors(&f, "/a.md", 2, 1);
    assert!(!status(&f).contains("FileTooLarge"));
    stop(host);
}

#[test]
fn the_sixty_fifth_copy_waits_for_a_free_slot_before_restore() {
    let f = prepared();
    let host = Child::start(&f, "fast");
    scan(&f);
    let id = resolve(&f, "/a.md");
    let file = notes(&f).join("a.md");
    fs::write(&file, [0xff, 1]).unwrap();
    scan(&f);
    let first = copies(&f).pop().unwrap();
    for n in 2..=64 {
        fs::write(&file, [0xff, n]).unwrap();
        scan(&f);
    }
    let full = copies(&f);
    assert_eq!(full.len(), 64);
    assert!(status(&f).contains("NotUtf8"));
    let last = [0xff, 65];
    fs::write(&file, last).unwrap();
    scan(&f);
    let check = || {
        let state = status(&f);
        assert!(
            state
                .lines()
                .any(|s| s.contains(&id) && s.contains("KeptFull")),
            "{state}"
        );
        assert_eq!(fs::read(&file).unwrap(), last);
        assert_eq!(copies(&f), full);
        authors(&f, "/a.md", 1, 0);
    };
    check();
    done(ask(&f, &["folder", "restore"], &[&id]));
    scan(&f);
    check();
    drop(host);
    let host = root(&f);
    scan(&f);
    check();
    done(ask(&f, &["folder", "kept", "discard"], &[&first]));
    scan(&f);
    let after = copies(&f);
    assert_eq!(after.len(), 64);
    assert!(!after.contains(&first));
    let added = after.iter().find(|k| !full.contains(k)).unwrap();
    assert_eq!(export(&f, added, "sixty-five"), last);
    assert!(status(&f).contains("NotUtf8"));
    assert_eq!(fs::read(&file).unwrap(), last);
    done(ask(&f, &["folder", "restore"], &[&id]));
    scan(&f);
    both(&f, "a.md", "begin\nend\n");
    stop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "begin\nend\n");
    assert_eq!(copies(&f), after);
    assert_eq!(export(&f, added, "after-restart"), last);
    stop(host);
}

#[test]
fn low_space_defers_names_text_and_stage_without_stopping_the_app() {
    let f = prepared();
    let host = Child::start(&f, "fast");
    scan(&f);
    let low = f.base.path().join("StoreSpace");
    fs::write(&low, "limit").unwrap();
    edit(&f, "/a.md", 10, 0, "app\n");
    scan(&f);
    assert!(status(&f).contains("LowSpace"));
    assert_eq!(text(&f, "/a.md"), "begin\nend\napp\n");
    let path = notes(&f).join("a.md");
    assert_eq!(fs::read(&path).unwrap(), b"begin\nend\n");
    fs::write(&path, "file\nbegin\nend\n").unwrap();
    scan(&f);
    assert!(status(&f).contains("LowSpace"));
    authors(&f, "/a.md", 2, 0);
    assert_eq!(fs::read(&path).unwrap(), b"file\nbegin\nend\n");
    fs::write(notes(&f).join("new.md"), "new").unwrap();
    failure(&f, &["folder", "scan"], &[], "LowSpace");
    failure(
        &f,
        &["tree", "resolve"],
        &["--path", "/new.md"],
        "PathNotFound",
    );
    fs::remove_file(low).unwrap();
    scan(&f);
    drop(host);
    let host = root(&f);
    scan(&f);
    assert!(!status(&f).contains("LowSpace"));
    both(&f, "a.md", "file\nbegin\nend\napp\n");
    both(&f, "new.md", "new");
    authors(&f, "/a.md", 2, 1);
    stop(host);
}
