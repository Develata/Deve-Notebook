//! The host and offline store commands. A spawner and the user's guide
//! rely on their messages.

use super::{
    error::{advice, told},
    output,
};
use crate::{host, key_file::Publish, snapshot};
use deve_ledger::store::Store;
use deve_local::key_file::{Directory, check_private_file, parent_directory};
use deve_model::{RepoId, wire::StartFailure};
use std::{
    fs::File,
    io::{self, Write},
    os::fd::AsRawFd,
    path::Path,
    sync::Arc,
};

/// What a failed command says on standard error. Empty if it was said elsewhere.
type Said = String;

fn line(failure: &StartFailure) -> String {
    let mut line = failure.code.name().to_owned();
    if let Some(reason) = &failure.detail.reason {
        line.push_str(&format!(":{reason:?}"));
    }
    let more = told(&failure.detail);
    if !more.is_empty() {
        line.push(' ');
        line.push_str(&more);
    }
    if failure.code == deve_model::code::Code::FolderVersionUnsupported {
        line.push_str(" (a newer program wrote the folder records)");
    }
    line
}

/// Check the store offline. Neither the host nor an identity is needed.
pub(super) fn check(store: &Path, repo: RepoId) -> Result<(), Said> {
    host::check(store, repo).map_err(|failure| format!("deve check: {}", line(&failure)))?;
    writeln!(
        io::stdout(),
        "Checked a private copy. The original store was unchanged. This check cannot \
         establish freshness or full logical consistency."
    )
    .map_err(|e| {
        format!(
            "deve check: the check passed, but writing the result failed ({})",
            output::line(&e.to_string())
        )
    })
}

// As for 'check', only an unlinked scratch file may meet a writable
// database. Keep it outside the locked source, including through links.
fn scratch(source: &Path) -> io::Result<File> {
    let dir = Directory::open_followed(&std::env::temp_dir())?;
    if dir.inside(&[source])? {
        return Err(io::Error::other("scratch directory is inside the store"));
    }
    let (mut name, file) = dir.create_temp(b".deve-copy-")?;
    name.remove()?;
    check_private_file(&file)?;
    Ok(file)
}

pub(super) fn export(store: &Path, repo: RepoId, out: &mut dyn Write) -> Result<(), Said> {
    Store::with_checked_reader(store, repo, scratch, |reader| snapshot::export(reader, out))
        .map_err(|e| {
            format!(
                "deve export: {}. Discard any output.",
                output::line(&e.to_string())
            )
        })
}

pub(super) fn backup(store: &Path, repo: RepoId, to: &Path) -> Result<(), Said> {
    Store::with_checked_reader(store, repo, scratch, |reader| {
        if Directory::open_followed(parent_directory(to))?.inside(&[store])? {
            return Err(io::Error::other("backup directory is inside the store").into());
        }
        snapshot::backup(reader, to)
    })
    .map_err(|e| format!("deve backup: {}", output::line(&e.to_string())))
}

/// Rebuild the derived tables of a store that no host holds (D98).
pub(super) fn recover(store: &Path, repo: RepoId) -> Result<(), Said> {
    // Before anything is opened: an open can rewrite the header.
    let _ = writeln!(
        io::stderr(),
        "Copy the store directory first: opening a store can rewrite its header."
    );
    host::recover(store, repo).map_err(|failure| format!("deve recover: {}", line(&failure)))?;
    writeln!(
        io::stdout(),
        "recovered: every derived table was rebuilt from the primary rows. This does not \
         prove the primary tables are whole: a damaged row the rebuild does not read is found \
         only when it is read. If the same error returns, restore a backup."
    )
    .map_err(|e| {
        let e = output::line(&e.to_string());
        format!("deve recover: the store was rebuilt, and only that could not be written: {e}")
    })
}

struct Spawned;

impl host::Hooks for Spawned {
    fn reached(&self, _: host::Point) {}

    fn before_ready(&self) -> io::Result<()> {
        // The launcher may disappear as soon as it gets a hello. Even a
        // dependency that panics on stderr errors must be safe thereafter.
        let null = File::options().write(true).open("/dev/null")?;
        // SAFETY: null owns a live writable fd. Only the dedicated child
        // replaces its process-wide stderr, atomically before serving.
        #[allow(unsafe_code)]
        if unsafe { libc::dup2(null.as_raw_fd(), libc::STDERR_FILENO) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Serve this device until a signal or, for a spawned process, idle exit.
pub(super) fn serve(
    mut config: host::Config,
    memory: Option<&std::ffi::OsStr>,
) -> Result<(), Said> {
    host::size::configure(&mut config, memory).map_err(|e| format!("deve host: {e}"))?;
    let mut env = host::Env::product().map_err(|e| format!("deve host: runtime: {e}"))?;
    if config.spawned {
        env.pipe = Some(Box::new(io::stdout()));
        env.hooks = Arc::new(Spawned);
    }
    served(config, |config| host::run(config, env))
}

/// Run a host, and say what became of it. The host opens the store at the path that the
/// advice names, whatever a link leads to by then.
fn served(
    mut config: host::Config,
    run: impl FnOnce(host::Config) -> Result<(), host::RunError>,
) -> Result<(), Said> {
    if let Some(first) = &mut config.initial
        && let Ok(real) = first.store.canonicalize()
    {
        first.store = real;
    }
    let spawned = config.spawned;
    let first = config.initial.clone();
    run(config).map_err(|error| match error {
        // Already reported through the pipe or the local diagnostic writer.
        host::RunError::Start { cause, .. } if spawned || cause.is_some() => Said::new(),
        host::RunError::Start { failure, .. } => {
            let mut said = format!("deve host: {}", line(&failure));
            if let Some(advice) = first.and_then(|r| advice(failure.code, &r.store, r.repo)) {
                said.push('\n');
                said.push_str(&advice);
            }
            said
        }
        other => format!("deve host: {}", output::line(&other.to_string())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{code::Code, wire::StartDetail};
    use std::{fs, os::unix::fs::symlink};

    /// The link leads to another store by the time at which the host opens it. The one that
    /// is opened is the one that the advice names.
    #[test]
    fn the_advice_names_the_store_that_was_opened() {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        let [store, other, link] = ["store", "other", "link"].map(|name| base.join(name));
        fs::create_dir(&store).unwrap();
        fs::create_dir(&other).unwrap();
        symlink(&store, &link).unwrap();
        let config = host::Config::new(link.clone(), RepoId([7; 32]), base.clone());
        let mut opened = None;
        let said = served(config, |config| {
            fs::remove_file(&link).unwrap();
            symlink(&other, &link).unwrap();
            opened = Some(config.initial.unwrap().store.canonicalize().unwrap());
            let failure = StartFailure {
                code: Code::StoreCorrupt,
                detail: StartDetail {
                    path: None,
                    reason: None,
                    errno: None,
                    found: None,
                },
            };
            Err(failure.into())
        })
        .unwrap_err();
        assert_eq!(opened, Some(store.clone()));
        let advice = format!("deve recover --store '{}' ", store.display());
        assert!(said.contains(&advice), "{said}");
    }
}
