use super::*;

#[test]
fn folder_bytes() {
    let f = folder();
    let host = root(&f);
    let bytes = "\u{feff}a\r\nb\r\u{0}c\n\u{2028}\u{2029}\u{85}\t\u{65}\u{301}";
    create(&f, "/mixed.md");
    let at = edit(&f, "/mixed.md", 0, 0, bytes);
    scan(&f);
    both(&f, "mixed.md", bytes);
    let before = past(&f, "/mixed.md");
    stop(host);

    let host = root(&f);
    scan(&f);
    both(&f, "mixed.md", bytes);
    assert_eq!(past(&f, "/mixed.md"), before);
    assert_eq!(
        done(ask(
            &f,
            &["checkout"],
            &["--path", "/mixed.md", "--at", &at]
        )),
        bytes
    );
    authors(&f, "/mixed.md", 1, 0);
    stop(host);
}

#[test]
fn folder_interleaved() {
    let f = folder();
    let host = root(&f);
    create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "apple");
    ordinary_scan(&f);
    both(&f, "a.md", "apple");
    stop(host);

    fs::write(notes(&f).join("a.md"), "apple桃").unwrap();
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "apple桃");
    authors(&f, "/a.md", 1, 1);
    edit(&f, "/a.md", 5, 0, "+");
    scan(&f);
    both(&f, "a.md", "apple+桃");
    stop(host);
    let host = root(&f);
    fs::write(notes(&f).join("a.md"), "apple+桃 red peach").unwrap();
    ordinary_scan(&f);
    both(&f, "a.md", "apple+桃 red peach");
    authors(&f, "/a.md", 2, 2);
    stop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "apple+桃 red peach");
    authors(&f, "/a.md", 2, 2);
    stop(host);
}

#[test]
fn folder_author() {
    let f = folder();
    let host = root(&f);
    create(&f, "/two.md");
    edit(&f, "/two.md", 0, 0, "mine");
    scan(&f);
    fs::write(notes(&f).join("two.md"), "mine + yours").unwrap();
    scan(&f);
    authors(&f, "/two.md", 1, 1);
    stop(host);
    let host = root(&f);
    let history = past(&f, "/two.md");
    let person = format!("author {} intent ", "03".repeat(32));
    let intent = history
        .split_once(&person)
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap();
    commits(&f, &["undo"], &[intent]);
    scan(&f);
    both(&f, "two.md", " + yours");
    assert!(past(&f, "/two.md").contains(&"05".repeat(32)));
    stop(host);
    let host = root(&f);
    both(&f, "two.md", " + yours");
    stop(host);
}

#[test]
fn folder_two_programs() {
    let f = folder();
    let host = root(&f);
    create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "letter ");
    scan(&f);
    let file = notes(&f).join("a.md");
    let loaded = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("{loaded}A")).unwrap();
    scan(&f);
    let first = past(&f, "/a.md");
    fs::write(&file, format!("{loaded}B")).unwrap();
    scan(&f);
    both(&f, "a.md", "letter B");
    stop(host);
    let host = root(&f);
    scan(&f);
    let saved = done(ask(&f, &["folder", "marks"], &["--saved-over"]));
    assert!(saved.contains("SavedOver"), "{saved}");
    assert!(!command(&f, "marks").contains("SavedOver"));
    let note = saved.split_whitespace().next().unwrap();
    assert!(done(ask(&f, &["folder", "marks", "show"], &[note])).contains('A'));
    authors(&f, "/a.md", 1, 2);
    let actor = format!("author {} intent ", "05".repeat(32));
    let one = first
        .split_once(&actor)
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap();
    assert!(past(&f, "/a.md").contains(one));
    done(ask(&f, &["folder", "marks", "clear"], &[note]));
    stop(host);
    let host = root(&f);
    both(&f, "a.md", "letter B");
    assert!(!done(ask(&f, &["folder", "marks"], &["--saved-over"])).contains(note));
    stop(host);
}

#[test]
fn folder_exact_old_text() {
    let f = folder();
    let host = root(&f);
    let id = create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "old\n");
    scan(&f);
    let old = fs::read(notes(&f).join("a.md")).unwrap();
    let at = edit(&f, "/a.md", 0, 0, "new\n");
    scan(&f);
    both(&f, "a.md", "new\nold\n");
    fs::write(notes(&f).join("a.md"), old).unwrap();
    scan(&f);
    both(&f, "a.md", "old\n");
    stop(host);
    let host = root(&f);
    scan(&f);
    let marks = command(&f, "marks");
    assert!(
        marks.contains(&id) && marks.contains("TakenBack"),
        "{marks}"
    );
    let old = done(ask(&f, &["checkout"], &["--id", &id, "--at", &at]));
    assert_eq!(old, "new\nold\n");
    authors(&f, "/a.md", 2, 1);
    both(&f, "a.md", "old\n");
    stop(host);
}

#[test]
fn folder_stale_buffer() {
    let f = folder();
    let host = root(&f);
    create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "intro\nbody\n");
    scan(&f);
    let file = notes(&f).join("a.md");
    let old = fs::read_to_string(&file).unwrap();
    edit(&f, "/a.md", 0, 0, "from the application\n");
    scan(&f);
    fs::write(&file, format!("{old}more\n")).unwrap();
    scan(&f);
    both(&f, "a.md", "from the application\nintro\nbody\nmore\n");
    assert!(command(&f, "marks").contains("Kept"));
    stop(host);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "from the application\nintro\nbody\nmore\n");
    authors(&f, "/a.md", 2, 1);
    let old = fs::read_to_string(&file).unwrap();
    edit(
        &f,
        "/a.md",
        21,
        5,
        "longer and completely different opening",
    );
    scan(&f);
    let app = text(&f, "/a.md");
    fs::write(&file, old.replace("intro", "start")).unwrap();
    scan(&f);
    both(&f, "a.md", &app);
    assert!(command(&f, "candidates").contains("Conflict"));
    stop(host);
}

#[test]
fn folder_kill_after_confirm() {
    let f = folder();
    let mut host = root(&f);
    create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "first\n");
    scan(&f);
    fs::write(notes(&f).join("a.md"), "first\nlast\n").unwrap();
    edit(&f, "/a.md", 0, 0, "app\n");
    host.child().kill().unwrap();
    let out = host.output(Instant::now() + WAIT);
    assert!(!out.status.success());
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "app\nfirst\nlast\n");
    authors(&f, "/a.md", 2, 1);
    stop(host);
}

#[test]
fn folder_ambiguous() {
    use super::child::Child;
    let f = folder();
    let host = root(&f);
    for path in ["/alone.md", "/other.md"] {
        create(&f, path);
        edit(&f, path, 0, 0, "aaaa");
    }
    scan(&f);
    stop(host);
    let mut worker = Child::after(&f, "miss", 30_000);
    worker.hear("scan 0");
    edit(&f, "/other.md", 2, 0, "x");
    for name in ["alone.md", "other.md"] {
        fs::write(notes(&f).join(name), "aaaaa").unwrap();
    }
    let client = request(&f, true);
    worker.hear("scan 0");
    let shown = status(&f);
    assert_eq!(shown.matches("pending since ").count(), 2, "{shown}");
    worker.tick(2_000);
    worker.hear("scan 2000");
    let out = client.output(Instant::now() + std::time::Duration::from_secs(125));
    assert!(out.status.success(), "{out:?}");
    let message = String::from_utf8(out.stdout).unwrap();
    assert!(
        message.contains("1 save") && message.contains("deve folder candidates"),
        "{message}"
    );
    drop(worker);
    let host = root(&f);
    let json = |command| {
        let answer = done(ask(&f, &["folder", command], &["--json"]));
        let reply: serde_json::Value =
            serde_json::from_str(answer.lines().last().unwrap()).unwrap();
        reply["result"]["candidates"].clone()
    };
    assert_eq!(json("scan"), "0");
    assert_eq!(json("status"), "1");
    let summary = status(&f);
    assert!(
        summary.contains("1 open") && summary.contains("deve folder candidates"),
        "{summary}"
    );
    both(&f, "alone.md", "aaaaa");
    authors(&f, "/alone.md", 1, 1);
    both(&f, "other.md", "aaxaa");
    authors(&f, "/other.md", 2, 0);
    let proposals = command(&f, "candidates");
    assert_eq!(proposals.lines().count(), 1, "{proposals}");
    assert!(proposals.contains("AmbiguousSlide"), "{proposals}");
    let branch = proposals.split_whitespace().next().unwrap();
    let diff = done(ask(&f, &["folder", "candidates", "show"], &[branch]));
    assert!(
        diff.contains("--- N") && diff.contains("--- MAIN"),
        "{diff}"
    );
    assert!(diff.contains("+\"a\"") && diff.contains("-\"x\""), "{diff}");
    stop(host);
}

#[test]
fn equally_near_saved_and_published_versions_leave_a_candidate() {
    let f = folder();
    let host = root(&f);
    create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "apple");
    scan(&f);
    fs::write(notes(&f).join("a.md"), "apple桃").unwrap();
    scan(&f);
    edit(&f, "/a.md", 5, 0, "+");
    scan(&f);
    both(&f, "a.md", "apple+桃");
    stop(host);
    // One deletion plus nine insertions from the current spelling,
    // or ten insertions from the earlier 'apple'. Do not choose a base.
    fs::write(notes(&f).join("a.md"), "apple+red peach").unwrap();
    for _ in 0..2 {
        let host = root(&f);
        scan(&f);
        let proposals = command(&f, "candidates");
        assert_eq!(proposals.matches("NoSingleBase").count(), 1, "{proposals}");
        let branch = proposals.split_whitespace().next().unwrap();
        let display = done(ask(&f, &["folder", "candidates", "show"], &[branch]));
        assert!(display.contains("red peach"), "{display}");
        both(&f, "a.md", "apple+桃");
        authors(&f, "/a.md", 2, 1);
        stop(host);
    }
}

#[test]
fn an_old_clear_cannot_remove_a_later_mark_at_the_same_number() {
    let f = folder();
    let host = super::child::Child::start(&f, "fast");
    create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "letter ");
    scan(&f);
    let file = notes(&f).join("a.md");
    for save in ["letter A", "letter B"] {
        fs::write(&file, save).unwrap();
        scan(&f);
        both(&f, "a.md", save);
    }
    let list = || done(ask(&f, &["folder", "marks"], &["--saved-over"]));
    let first = list();
    let old = first.split_whitespace().next().unwrap();
    done(ask(&f, &["folder", "marks", "clear"], &[old]));
    assert!(list().trim().is_empty());
    host.terminate();
    let host = super::child::Child::start(&f, "fast");
    fs::write(&file, "letter C").unwrap();
    scan(&f);
    both(&f, "a.md", "letter C");
    let second = list();
    let new = second.split_whitespace().next().unwrap();
    let clear = common::cli::said(ask(&f, &["folder", "marks", "clear"], &[old]));
    let show = common::cli::said(ask(&f, &["folder", "marks", "show"], &[old]));
    assert_eq!(list(), second, "stale clear returned {clear:?}");
    assert_ne!(old, new);
    assert_ne!(clear.0, 0);
    assert_ne!(show.0, 0);
    host.terminate();
    let host = root(&f);
    assert!(done(ask(&f, &["folder", "marks", "show"], &[new])).contains('B'));
    done(ask(&f, &["folder", "marks", "clear"], &[new]));
    assert!(list().trim().is_empty());
    authors(&f, "/a.md", 1, 3);
    stop(host);
}

#[test]
fn folder_old_file_and_app() {
    use super::child::Child;
    use std::io::Write;
    for restart in [false, true] {
        let f = super::restarts::prepared();
        let host = Child::start(&f, "fast");
        scan(&f);
        let path = notes(&f).join("a.md");
        let mut old = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let own = "[the program saved this passage]\n";
        let app = "甲乙丙丁戊己庚辛";
        assert_eq!(app.len(), 24);
        edit(&f, "/a.md", 10, 0, "x");
        scan(&f);
        both(&f, "a.md", "begin\nend\nx");
        host.arm(&f, "Look", false);
        let buffer = format!("{own}begin\nend\n");
        old.write_all(buffer.as_bytes()).unwrap();
        old.sync_all().unwrap();
        drop(old);

        // Stop just before the old file's save reaches the public file.
        // The app writes beside that save and the next publish brings both.
        host.hear("Look");
        assert_eq!(text(&f, "/a.md"), format!("{buffer}x"));
        assert_eq!(fs::read(&path).unwrap(), b"begin\nend\nx");
        let at = edit(&f, "/a.md", 0, 0, app);
        drop(host);
        let mut host = Child::start(&f, "fast");
        scan(&f);
        let joined = format!("{app}{buffer}x");
        both(&f, "a.md", &joined);
        if restart {
            host.terminate();
            host = Child::start(&f, "fast");
            scan(&f);
        }
        let again = format!("{buffer}!");
        fs::write(&path, &again).unwrap();
        scan(&f);
        both(&f, "a.md", &again);
        host.terminate();
        let host = root(&f);
        scan(&f);
        both(&f, "a.md", &again);
        authors(&f, "/a.md", 3, 2);
        assert!(command(&f, "candidates").is_empty());
        assert_eq!(
            done(ask(&f, &["checkout"], &["--path", "/a.md", "--at", &at])),
            joined
        );
        let list = command(&f, "marks");
        let mut passages = list
            .lines()
            .filter(|s| s.contains("TakenBack") && s.ends_with(" 0..8"));
        let mark = passages
            .next()
            .unwrap_or_else(|| panic!("missing app passage in {list:?}"));
        assert!(passages.next().is_none());
        let note = mark.split_whitespace().next().unwrap();
        let passage = done(ask(&f, &["folder", "marks", "show"], &[note]));
        assert_eq!(passage.trim_end(), format!("TakenBack [0..8] {app:?}"));
        stop(host);
    }
}
