//! The `stickymd-smoke mac-latency` note contract, mirrored cheaply: the note is
//! `<directory holding the .app>/note/note.md` (or beside a bare executable). When it exists it is
//! the editor's document; on SIGTERM the editor's text is written back atomically.

use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Same rule as StickyMD's `program_dir_of`: the `.app`'s parent, or the executable's directory.
fn program_dir_of(executable: &Path) -> Option<&Path> {
    let parent = executable.parent()?;
    let bundled = (|| {
        let contents = parent.parent()?;
        let bundle = contents.parent()?;
        let in_bundle = parent.file_name()? == "MacOS"
            && contents.file_name()? == "Contents"
            && bundle.extension()? == "app";
        in_bundle.then(|| bundle.parent()).flatten()
    })();
    Some(bundled.unwrap_or(parent))
}

/// `note/note.md` when it exists.
pub fn note_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let path = program_dir_of(&exe)?.join("note").join("note.md");
    path.is_file().then_some(path)
}

/// Loads the note into the shared initial document; returns its path when one was loaded.
pub fn load_into_app() -> Option<PathBuf> {
    let path = note_path()?;
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let _ = crate::app::INITIAL_DOC.set(text);
            Some(path)
        }
        Err(error) => {
            eprintln!("spike: note {} unreadable: {error}", path.display());
            None
        }
    }
}

/// Write to a fresh temporary beside `path`, fsync, rename over it.
#[cfg_attr(not(feature = "native-base"), allow(dead_code))]
pub fn save(path: &Path, text: &str) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}
