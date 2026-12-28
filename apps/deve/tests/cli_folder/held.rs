use super::{child::Child, restarts::prepared, *};
use std::io::Write;

fn private_files(f: &Fixture) -> Vec<PathBuf> {
    fs::read_dir(notes(f).join(".deve/old"))
        .unwrap()
        .map(|item| item.unwrap().path())
        .collect()
}

#[test]
fn folder_open_file() {
    for mapping in [false, true] {
        let f = prepared();
        let host = root(&f);
        scan(&f);
        let path = notes(&f).join("a.md");
        let mut fd = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let mut mapped = mapping.then(|| Mapping::open(&fd));
        if mapping {
            drop(fd);
        } else {
            edit(&f, "/a.md", 10, 0, "app\n");
            scan(&f);
            both(&f, "a.md", "begin\nend\napp\n");
            assert_eq!(private_files(&f).len(), 1);
            fd.write_all(b"B").unwrap();
            fd.sync_all().unwrap();
            drop(fd);
        }
        if let Some(view) = mapped.as_mut() {
            edit(&f, "/a.md", 10, 0, "app\n");
            scan(&f);
            both(&f, "a.md", "begin\nend\napp\n");
            assert_eq!(private_files(&f).len(), 1);
            view.write();
        }
        drop(mapped);
        stop(host);
        let host = root(&f);
        scan(&f);
        both(&f, "a.md", "Begin\nend\napp\n");
        authors(&f, "/a.md", 2, 1);
        stop(host);
        let host = root(&f);
        scan(&f);
        both(&f, "a.md", "Begin\nend\napp\n");
        authors(&f, "/a.md", 2, 1);
        stop(host);
    }
}

struct Mapping(*mut libc::c_void);

#[allow(unsafe_code)]
impl Mapping {
    fn open(file: &fs::File) -> Self {
        use std::os::fd::AsRawFd;
        // SAFETY: the ten-byte file is open for reading and writing.
        // No one truncates that inode while the mapping is live.
        let addr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                1,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        assert_ne!(addr, libc::MAP_FAILED);
        Self(addr)
    }
    fn write(&mut self) {
        // SAFETY: we own this one-byte mapping, until Drop.
        unsafe {
            self.0.cast::<u8>().write_volatile(b'B');
            assert_eq!(libc::msync(self.0, 1, libc::MS_SYNC), 0);
        }
    }
}

#[allow(unsafe_code)]
impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: the sole owner releases exactly the mapping acquired above.
        assert_eq!(unsafe { libc::munmap(self.0, 1) }, 0);
    }
}

// Keep a real descriptor in the parent while the other process
// goes through the kernel's two unlink decisions.
#[cfg(target_os = "macos")]
#[test]
fn folder_busy_at_both_unlinks() {
    use std::os::unix::fs::MetadataExt;
    for (step, kill) in [
        ("OldLinked", true),
        ("OldLinked", false),
        ("OldUnlink", false),
    ] {
        let f = prepared();
        let mut child = Child::start(&f, "fast");
        scan(&f);
        let how = if kill { "stop" } else { "resume" };
        fs::write(f.base.path().join(step), how).unwrap();
        edit(&f, "/a.md", 10, 0, "app\n");
        child.hear(step);
        let paths = private_files(&f);
        assert_eq!(paths.len(), 1);
        let path = &paths[0];
        let dir = notes(&f).join(".deve/new");
        let linked = dir.join(format!(
            "held-{}",
            path.file_name().unwrap().to_str().unwrap()
        ));
        let new_name = step == "OldLinked";
        let meta = fs::metadata(path).unwrap();
        assert_eq!(meta.nlink(), if new_name { 2 } else { 1 });
        if new_name {
            assert_eq!(fs::metadata(&linked).unwrap().ino(), meta.ino());
        }
        let mut fd = fs::OpenOptions::new().write(true).open(path).unwrap();
        if step == "OldUnlink" {
            // The old contents have passed their final stat. Keep
            // this writer open until the worker has acted on it.
            fd.write_all(b"B").unwrap();
            fd.sync_all().unwrap();
        }
        if kill {
            drop(child);
            child = Child::start(&f, "fast");
        } else {
            child.release();
        }
        scan(&f);
        assert!(path.exists(), "{step} / kill={kill}");
        assert!(!linked.exists());
        assert_eq!(fs::metadata(path).unwrap().nlink(), 1);
        if new_name {
            both(&f, "a.md", "begin\nend\napp\n");
            fd.write_all(b"B").unwrap();
            fd.sync_all().unwrap();
        }
        drop(fd);
        scan(&f);
        both(&f, "a.md", "Begin\nend\napp\n");
        assert!(private_files(&f).is_empty());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        authors(&f, "/a.md", 2, 1);
        drop(child);
        let host = root(&f);
        scan(&f);
        both(&f, "a.md", "Begin\nend\napp\n");
        authors(&f, "/a.md", 2, 1);
        stop(host);
        super::restarts::recorded(&f, &[("a.md", "Begin\nend\napp\n", None)]);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn an_open_old_save_is_taken_after_sixty_quiet_seconds() {
    let f = prepared();
    let child = Child::start(&f, "fast");
    scan(&f);
    let mut fd = fs::OpenOptions::new()
        .write(true)
        .open(notes(&f).join("a.md"))
        .unwrap();
    edit(&f, "/a.md", 10, 0, "app\n");
    scan(&f);
    drop(child);
    let old = private_files(&f).pop().unwrap();
    fd.write_all(b"B").unwrap();
    fd.sync_all().unwrap();
    let mut child = Child::start(&f, "miss");
    child.hear("scan 0");
    for n in [2_000, 59_999] {
        child.tick(n);
        child.hear(&format!("scan {n}"));
        assert_eq!(text(&f, "/a.md"), "begin\nend\napp\n");
        assert_eq!(fs::read(&old).unwrap(), b"Begin\nend\n");
    }
    child.tick(60_000);
    child.hear("time 60000");
    let ask = request(&f, true);
    child.hear("scan 60000");
    assert_eq!(text(&f, "/a.md"), "Begin\nend\napp\n");
    assert!(old.exists());
    drop(fd);
    child.tick(92_000);
    complete(ask);
    scan(&f);
    assert!(!old.exists());
    both(&f, "a.md", "Begin\nend\napp\n");
    drop(child);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "Begin\nend\napp\n");
    authors(&f, "/a.md", 2, 1);
    stop(host);
}

#[test]
fn folder_second_name() {
    let f = prepared();
    let host = root(&f);
    scan(&f);
    let path = notes(&f).join("a.md");
    let link = notes(&f).join("b.txt");
    fs::hard_link(&path, &link).unwrap();
    fs::write(&link, "first").unwrap();
    scan(&f);
    both(&f, "a.md", "first");
    fs::write(&path, "second").unwrap();
    scan(&f);
    both(&f, "a.md", "second");
    edit(&f, "/a.md", 6, 0, " app");
    scan(&f);
    assert_eq!(text(&f, "/a.md"), "second app");
    assert_eq!(fs::read(&link).unwrap(), b"second");
    assert_eq!(fs::read(&path).unwrap(), b"second");
    assert!(status(&f).contains("HardLinked"));
    stop(host);
    fs::remove_file(&link).unwrap();
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "second app");
    stop(host);

    let worker = Child::start(&f, "fast");
    scan(&f);
    worker.arm(&f, "Swap", false);
    edit(&f, "/a.md", 10, 0, " next");
    worker.hear("Swap");
    let old = private_files(&f)
        .into_iter()
        .find(|p| fs::read(p).unwrap() == b"second app")
        .unwrap();
    fs::hard_link(&old, &link).unwrap();
    drop(worker);
    let host = root(&f);
    scan(&f);
    assert!(old.exists());
    fs::write(&link, "Second app").unwrap();
    scan(&f);
    both(&f, "a.md", "Second app next");
    assert!(old.exists());
    fs::remove_file(&link).unwrap();
    scan(&f);
    let state = common::cli::result(ask(&f, &["folder", "status"], &[]));
    let can_ask = state["can_ask"].as_bool().unwrap();
    assert_eq!(old.exists(), !can_ask);
    stop(host);
    if !can_ask {
        let worker = Child::after(&f, "miss", 600_000);
        scan(&f);
        assert!(!old.exists());
        drop(worker);
    }
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", "Second app next");
    authors(&f, "/a.md", 3, 3);
    stop(host);
}

#[test]
fn folder_old_files() {
    let f = with_editor();
    let host = root(&f);
    create(&f, "/a.md");
    edit(&f, "/a.md", 0, 0, "v");
    stop(host);
    fs::create_dir(notes(&f)).unwrap();
    let mut e = engine(&f);
    e.test_bind_folder(&notes(&f).canonicalize().unwrap(), false)
        .unwrap();
    e.close().unwrap();
    let mut worker = Child::start(&f, "miss");
    scan(&f);
    let mut pinned = std::collections::BTreeSet::new();
    let mut links = Vec::new();
    for i in 1..=22usize {
        edit(&f, "/a.md", i, 0, "x");
        worker.flush();
        let publish = request(&f, true);
        worker.hear(&format!("scan {}", (i - 1) * 30_000));
        worker.tick(i as u64 * 30_000);
        complete(publish);
        let private = private_files(&f);
        assert!(private.len() <= 21);
        assert_eq!(private.len(), i.min(21), "step {i}");
        for path in private {
            if pinned.insert(path.clone()) {
                let link = notes(&f).join(format!("hold-{i}"));
                fs::hard_link(path, &link).unwrap();
                links.push(link);
            }
        }
        if i == 21 {
            // Losing the second name alone is not enough before ten minutes.
            fs::remove_file(links.pop().unwrap()).unwrap();
            scan(&f);
            assert_eq!(private_files(&f).len(), 21);
        }
    }
    assert!(status(&f).contains("OldFilesFull"));
    let want = format!("v{}", "x".repeat(22));
    assert_eq!(text(&f, "/a.md"), want);
    assert_eq!(
        fs::read_to_string(notes(&f).join("a.md")).unwrap(),
        want[..22]
    );
    for link in links {
        fs::remove_file(link).unwrap();
    }
    worker.tick(1_270_000);
    worker.hear("scan 1270000");
    scan(&f);
    both(&f, "a.md", &want);
    assert_eq!(private_files(&f).len(), 1);
    worker.tick(1_870_000);
    worker.hear("scan 1870000");
    scan(&f);
    assert!(private_files(&f).is_empty());
    drop(worker);
    let host = root(&f);
    scan(&f);
    both(&f, "a.md", &want);
    authors(&f, "/a.md", 23, 0);
    stop(host);
}
