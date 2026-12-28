use super::{
    replace::{Step, replace},
    *,
};
use crate::backup::example;

mod model;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod process;

pub(crate) struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Self {
        Self(std::env::temp_dir().join(format!("deve-client-{}", hex(&random().unwrap()))))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if self.0.exists() {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
}

fn text(name: &str) -> Backup {
    let mut b = example();
    b.entries[0].text.words[0].come = name.into();
    b
}

fn write(files: &Files, id: u8, name: &str, covers: &[u8]) -> PathBuf {
    let mut b = text(name);
    let path = files.path().join(format!(
        "{}{}.bak",
        prefix(b.repo, b.address),
        hex(&[id; 16])
    ));
    b.takes.extend(covers.iter().map(|&n| [n; 16]));
    let file = options().create_new(true).open(&path).unwrap();
    b.write_with(&file, &b.takes).unwrap();
    file.sync_all().unwrap();
    sync(files.path()).unwrap();
    path
}

fn joined(roots: Vec<Backup>) -> Backup {
    let mut b = example();
    b.entries = roots.into_iter().flat_map(|b| b.entries).collect();
    b
}

fn words(kept: &[Kept]) -> Vec<String> {
    let mut all: Vec<_> = kept.iter().map(|k| k.words[0].come.clone()).collect();
    all.sort();
    all
}

#[test]
fn one_claim_per_window_even_while_the_first_is_taking_over() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    write(&files, 1, "a", &[]);
    write(&files, 2, "a", &[1, 9]);
    write(&files, 3, "b", &[]);
    let (mut first, sources) = files.claim(b.repo, b.address).unwrap();
    assert_eq!(
        first.takes,
        BTreeSet::from([[1; 16], [2; 16], [3; 16], [9; 16]])
    );
    // The new window owns its sources even before the first save.
    let page = files.overview().unwrap();
    assert!(page.documents[0].open);
    assert_eq!(page.documents[0].texts.len(), 2);
    let (mut second, none) = files.claim(b.repo, b.address).unwrap();
    assert!(none.is_empty());
    second.save(&text("c")).unwrap();
    first.save(&joined(sources)).unwrap();
    let (_third, none) = files.claim(b.repo, b.address).unwrap();
    assert!(none.is_empty());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&tmp.0), 0o700);
        assert_eq!(mode(&first.path(first.id)), 0o600);
        assert_eq!(mode(&tmp.0.join("client.lock")), 0o600);
    }
    drop(first);
    let (mut again, sources) = files.claim(b.repo, b.address).unwrap();
    assert_eq!(
        words(&joined(sources).offline().collect::<Vec<_>>()),
        ["a", "b"]
    );
    again.save(&joined(vec![])).unwrap();
    let saved = files.saved(b.repo, b.address).unwrap();
    assert_eq!(words(&saved.texts), ["c"]);
    assert!(saved.texts[0].perhaps);
}

#[test]
fn only_texts_held_by_a_window_are_open() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    let (mut first, _) = files.claim(b.repo, b.address).unwrap();
    let (mut second, _) = files.claim(b.repo, b.address).unwrap();
    first.save(&text("left")).unwrap();
    drop(first);

    // The remaining window never took the first one's file.
    let page = files.overview().unwrap();
    assert_eq!(page.documents.len(), 1);
    assert_eq!(page.documents[0].texts.len(), 1);
    assert!(!page.documents[0].open);
    assert_eq!(
        words(&files.saved(b.repo, b.address).unwrap().texts),
        ["left"]
    );

    second.save(&text("living")).unwrap();
    let page = files.overview().unwrap();
    let row = &page.documents[0];
    assert!(!row.open);
    assert_eq!(row.texts.len(), 2);
    for t in &row.texts {
        assert_eq!(t.open, t.come == "living".len());
    }
    let (_third, roots) = files.claim(b.repo, b.address).unwrap();
    assert_eq!(
        words(&joined(roots).offline().collect::<Vec<_>>()),
        ["left"]
    );
    assert!(files.overview().unwrap().documents[0].open);
    drop(second);
    assert!(!files.overview().unwrap().documents[0].open);
}

#[test]
fn a_read_error_blocks_takeover_but_not_listing() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    let old = write(&files, 1, "draft", &[]);
    let (mut window, roots) = files.claim(b.repo, b.address).unwrap();
    let new = window.path(window.id);
    // Stop after publication but before unlinking the predecessor.
    let result = window.save_using(
        &joined(roots),
        |_| (),
        File::sync_all,
        |_| Err(io::ErrorKind::StorageFull.into()),
    );
    assert!(result.is_err());
    drop(window);
    let before = [&old, &new].map(|p| fs::read(p).unwrap());
    for blocked in [&old, &new] {
        let load = |path: &Path| {
            if path == blocked {
                Err(io::ErrorKind::PermissionDenied.into())
            } else {
                fs::read(path)
            }
        };
        let saved = files.saved_with(b.repo, b.address, load).unwrap();
        assert_eq!(saved.unreadable, std::slice::from_ref(blocked));
        assert_eq!(words(&saved.texts), ["draft"]);
        assert!(saved.texts[0].perhaps);
        assert!(matches!(
            files.claim_with(b.repo, b.address, load),
            Err(FileError::Unreadable(path)) if path == *blocked
        ));
        assert_eq!([&old, &new].map(|p| fs::read(p).unwrap()), before);
    }
    let (mut window, roots) = files.claim(b.repo, b.address).unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].entries[0].text.words[0].come, "draft");
    window.save(&joined(vec![])).unwrap();
    drop(window);
    assert!(files.claim(b.repo, b.address).unwrap().1.is_empty());
}

#[test]
fn unreadable_backups_survive_and_do_not_hide_the_others() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    let original = write(&files, 1, "intact", &[]);
    let bad = write(&files, 2, "bad", &[]);
    let newer = write(&files, 3, "future", &[]);
    let mut bytes = fs::read(&newer).unwrap();
    bytes[1] = 2;
    let n = bytes.len() - 32;
    let sum = deve_model::request::record_checksum(&bytes[..n]);
    bytes[n..].copy_from_slice(&sum);
    fs::write(&newer, &bytes).unwrap();
    fs::write(&bad, b"partial").unwrap();
    let saved = files.saved(b.repo, b.address).unwrap();
    assert_eq!(words(&saved.texts), ["intact"]);
    assert_eq!(saved.unreadable.len(), 2);
    let (mut window, roots) = files.claim(b.repo, b.address).unwrap();
    assert_eq!(roots.len(), 1);
    assert!(roots[0].entries[0].text.perhaps);
    window.save(&joined(roots)).unwrap();
    assert_eq!(fs::read(&newer).unwrap(), bytes);
    assert_eq!(fs::read(&bad).unwrap(), b"partial");
    assert!(!original.exists());
}

#[test]
fn a_failed_disk_step_can_be_retried_without_a_second_offer() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    write(&files, 1, "a", &[]);
    write(&files, 2, "b", &[]);
    let b = example();
    let (mut window, sources) = files.claim(b.repo, b.address).unwrap();
    let merged = joined(sources);
    let target = window.path(window.id);
    fs::create_dir(&target).unwrap();
    assert!(window.save(&merged).is_err());
    assert_eq!(window.found.len(), 2);
    fs::remove_dir(&target).unwrap();
    window.save(&merged).unwrap();
    assert!(window.found.is_empty());
    assert_eq!(
        words(&files.saved(b.repo, b.address).unwrap().texts),
        ["a", "b"]
    );
    window.save(&text("new")).unwrap();
    assert_eq!(
        words(&files.saved(b.repo, b.address).unwrap().texts),
        ["new"]
    );
    window.save(&joined(vec![])).unwrap();
    assert!(files.saved(b.repo, b.address).unwrap().texts.is_empty());
}

#[test]
fn contradictory_ownership_never_silently_discards_words() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let a = write(&files, 1, "a", &[2]);
    let b = write(&files, 2, "b", &[1]);
    write(&files, 3, "c", &[]);
    let target = example();
    let saved = files.saved(target.repo, target.address).unwrap();
    assert_eq!(words(&saved.texts), ["c"]);
    assert_eq!(saved.unreadable.len(), 2);
    let page = files.overview().unwrap();
    assert_eq!(page.documents[0].texts.len(), 1);
    assert_eq!(
        page.unreadable,
        [
            (a.clone(), io::ErrorKind::InvalidData),
            (b.clone(), io::ErrorKind::InvalidData),
        ]
    );
    let (mut window, roots) = files.claim(target.repo, target.address).unwrap();
    let result = window.save_using(
        &joined(roots),
        |_| (),
        File::sync_all,
        |_| Err(io::ErrorKind::StorageFull.into()),
    );
    assert!(result.is_err());
    drop(window);
    let (mut window, roots) = files.claim(target.repo, target.address).unwrap();
    window.save(&joined(roots)).unwrap();
    assert!(a.exists() && b.exists());
}

#[test]
fn disappearing_file_restarts_the_whole_inventory() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    let old = write(&files, 1, "old", &[]);
    let mut misses = 0;
    let result = files
        .read_with(b.repo, b.address, None, |path| {
            if path == old {
                misses += 1;
                if misses == 2 {
                    write(&files, 2, "new", &[1]);
                    fs::remove_file(&old)?;
                }
                return Err(io::ErrorKind::NotFound.into());
            }
            fs::read(path)
        })
        .unwrap();
    assert_eq!(misses, 2);
    assert!(result.unreadable.is_empty());
    assert_eq!(
        words(&joined(result.roots).offline().collect::<Vec<_>>()),
        ["new"]
    );
    let mut calls = 0;
    let result = files.read_with(b.repo, b.address, None, |_| {
        calls += 1;
        assert!(calls <= 4);
        Err(io::ErrorKind::NotFound.into())
    });
    assert!(matches!(result, Err(FileError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock));
}

#[test]
fn publication_requires_file_then_directory_sync() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    let old = write(&files, 1, "old", &[]);
    let (mut window, _) = files.claim(b.repo, b.address).unwrap();
    let new = window.path(window.id);
    for fail_file in [true, false] {
        let result = window.save_using(
            &b,
            |_| (),
            |file| {
                assert!(!new.exists());
                assert!(file.metadata()?.len() > 0);
                if fail_file {
                    return Err(io::ErrorKind::StorageFull.into());
                }
                file.sync_all()
            },
            |home| {
                assert_eq!(home, files.path());
                assert!(new.exists());
                Err(io::ErrorKind::ReadOnlyFilesystem.into())
            },
        );
        assert_eq!(
            result.unwrap_err().kind(),
            if fail_file {
                io::ErrorKind::StorageFull
            } else {
                io::ErrorKind::ReadOnlyFilesystem
            }
        );
        assert!(old.exists());
        assert_eq!(new.exists(), !fail_file);
    }
}

#[cfg(unix)]
thread_local! {
    pub(super) static SYNCS: std::cell::RefCell<Vec<fs::FileType>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(unix)]
#[test]
fn both_publishers_sync_the_file_then_its_directory() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let b = example();
    let (mut window, _) = files.claim(b.repo, b.address).unwrap();
    let check = || {
        let calls = SYNCS.take();
        assert_eq!(calls.len(), 2);
        assert!(calls[0].is_file() && calls[1].is_dir());
    };
    SYNCS.take();
    window.save(&b).unwrap();
    check();
    files
        .record(b.key, [2; 16], [3; 32], b"material", None)
        .unwrap();
    check();
}

#[test]
fn even_an_existing_directory_has_to_force_its_parent() {
    let tmp = Scratch::new();
    for _ in 0..2 {
        let result = directory(&tmp.0, |p| {
            assert_eq!(Some(p), tmp.0.parent());
            Err(io::ErrorKind::ReadOnlyFilesystem.into())
        });
        assert_eq!(
            result.unwrap_err().kind(),
            io::ErrorKind::ReadOnlyFilesystem
        );
    }
}

thread_local! {
    pub(super) static MID_CLOSE: std::cell::Cell<Option<fn(&Files)>> = const { std::cell::Cell::new(None) };
}

#[test]
fn closing_releases_a_takeover_together() {
    for settled in [true, false] {
        let tmp = Scratch::new();
        let files = Files::open(&tmp.0).unwrap();
        let b = example();
        write(&files, 1, "draft", &[]);
        let (mut first, roots) = files.claim(b.repo, b.address).unwrap();
        let next = if settled {
            joined(vec![])
        } else {
            joined(roots)
        };
        first
            .save_using(
                &next,
                |_| (),
                File::sync_all,
                |_| Err(io::ErrorKind::StorageFull.into()),
            )
            .unwrap_err();

        // Try the other opening exactly after releasing the predecessor.
        // It must wait or see the successor covering it.
        MID_CLOSE.set(Some(|files| {
            if files.0.active.try_lock().is_ok() {
                let b = example();
                let (second, _) = files.claim(b.repo, b.address).unwrap();
                assert_eq!(second.found.len(), 2, "only the predecessor was visible");
            }
        }));
        drop(first);
        assert!(MID_CLOSE.take().is_none());
        let (mut second, roots) = files.claim(b.repo, b.address).unwrap();
        assert_eq!(roots.len(), 1);
        let next = joined(roots);
        assert_eq!(next.entries.len(), usize::from(!settled));
        second.save(&next).unwrap();
        drop(second);
        let saved = files.saved(b.repo, b.address).unwrap();
        assert_eq!(saved.texts.len(), usize::from(!settled));
    }
}
