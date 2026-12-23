//! `deve host` and `deve recover`, with P6's own texts: a spawner and the user's guide
//! rely on them.

use super::error::{advice, told};
use crate::host;
use deve_model::{RepoId, wire::StartFailure};
use std::{
    fs::File,
    io::{self, Write},
    os::fd::AsRawFd,
    path::Path,
    sync::Arc,
};

/// What a failed command says on standard error. Bytes, so that a path in it stays the
/// path. Empty if it was said elsewhere.
type Said = Vec<u8>;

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
    line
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
    .map_err(|e| e.to_string().into_bytes())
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

/// Serve a store until a signal, or until it is idle if it was spawned.
pub(super) fn serve(config: host::Config) -> Result<(), Said> {
    let mut env = host::Env::product().map_err(|e| format!("deve host: runtime: {e}"))?;
    let spawned = config.spawned;
    if spawned {
        env.pipe = Some(Box::new(io::stdout()));
        env.hooks = Arc::new(Spawned);
    }
    let (store, repo) = (config.store.clone(), config.repo);
    host::run(config, env).map_err(|error| match error {
        // Already reported through the pipe or the local diagnostic writer.
        host::RunError::Start { cause, .. } if spawned || cause.is_some() => Said::new(),
        host::RunError::Start { failure, .. } => {
            let mut said = format!("deve host: {}", line(&failure)).into_bytes();
            if let Some(advice) = advice(failure.code, &store, repo) {
                said.push(b'\n');
                said.extend(advice);
            }
            said
        }
        other => format!("deve host: {other}").into_bytes(),
    })
}
