//! All decisions about a file live on this side of the connection.
//! The app owns the clock, watcher and thread. It can hold a directory
//! and its lock for a run, but cannot itself open a document through it.
mod cycle;
mod pace;
mod unknown;
use super::{
    Code, Error, Result,
    binding::{self, Bound},
    bridge::{Connection, Writer},
    files::{Files, Stat, unix::Disk},
    jobs, publish,
};
use deve_ledger::store::folder::{Answer, Halt, Token};
use deve_model::NodeId;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::Duration,
};
pub use unknown::Unknown;

/// Current monotone and wall times, both in milliseconds. A missing
/// wall clock is not a reason to abandon a file or to age a lease.
#[derive(Clone, Copy)]
pub struct Clock {
    /// Since this thread started.
    pub now: u64,
    /// Since the Unix epoch, if available.
    pub wall: Option<u64>,
}

/// A fresh directory handle, opened on the folder thread.
pub struct Directory(Disk);

/// The current binding owns the advisory lock.
pub struct Run<'a> {
    bound: Bound<'a, Disk>,
    plan: Schedule,
}

#[derive(Default)]
struct Schedule {
    candidates: u64,
    warning: Option<Error>,
    pace: pace::Pace,
    waiting: BTreeMap<NodeId, Option<u64>>,
    reread: BTreeSet<NodeId>,
    blocked: BTreeMap<PathBuf, (Code, Option<u64>)>,
    largest: Option<(Token, u64)>,
    restored: Option<(u64, u64, u64)>,
    last_scan: Option<u64>,
    // Only a complete pass puts all the exclusions in pace.blocked.
    // Wall time can be unavailable even when that pass succeeded.
    exclusions_known: bool,
    paths: BTreeSet<PathBuf>,
    next: u64,
    revisit: bool,
    periodic: u64,
    force: bool,
    read_all: bool,
}

/// One item not following the normal pace.
#[derive(Clone, Debug)]
pub struct Problem {
    /// A new file may not have a document yet.
    pub node: Option<NodeId>,
    /// Only for an unbound name.
    pub path: Option<PathBuf>,
    /// None while waiting for quiet.
    pub code: Option<Code>,
    /// Raw filesystem error, if any.
    pub system: Option<i32>,
    /// The public file was absent when the failed operation returned.
    pub missing: bool,
    /// Wall time of first detection.
    pub since: Option<u64>,
}

/// Last completed scan. The engine can answer with this even while
/// the folder thread is stuck in a call to the file system.
#[derive(Default, Clone)]
pub struct Progress {
    /// Unix milliseconds.
    pub last_scan: Option<u64>,
    /// The file list can include new, untracked paths.
    pub problems: Vec<Problem>,
    /// Which old file holds the most bytes.
    pub largest: Option<([u8; 16], u64)>,
    /// First visible holder when the old files prevent publishing.
    pub holder: Option<u32>,
    /// Paired files with different bytes, recognised texts, missing names.
    pub restored: Option<(u64, u64, u64)>,
}

impl Directory {
    /// An explicit host path. Never resolve a relative path under the
    /// host's own working directory.
    pub fn open(path: &[u8], stop: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Result<Self> {
        let path = Path::new(OsStr::from_bytes(path));
        if !path.is_absolute() {
            return Err(Error::Code(Code::PathBlocked));
        }
        Ok(Self(Disk::open(path)?.until(stop)))
    }

    /// Trial and preview the folder under its own lock. A confirmation
    /// of another observation returns a new preview, without binding.
    pub fn attach(
        &self,
        writer: &mut Connection,
        yes: bool,
        expected: Option<[u8; 32]>,
        wait: impl FnOnce(Duration),
    ) -> Result<(super::Preview, Option<Run<'_>>)> {
        let mut preview = None;
        let bound = Bound::attach_when(&self.0, writer, wait, |folder, writer| {
            let offer = folder.preview(writer)?;
            let confirmed = yes && expected.is_none_or(|s| s == offer.stamp);
            preview = Some(offer);
            Ok(confirmed)
        })?;
        Ok((
            preview.ok_or(Error::Stale)?,
            bound.map(|bound| Run {
                bound,
                plan: Schedule::default(),
            }),
        ))
    }

    /// Leave every record and file in place, even if the folder is
    /// currently offline. Called after the last step of a run.
    pub fn detach(writer: &mut Connection) -> Result<[u8; 16]> {
        jobs::detach(writer)
    }

    /// Update only a moved binding that still carries our marker.
    pub fn moved(
        writer: &mut Connection,
        path: Vec<u8>,
        wait: impl FnOnce(Duration),
    ) -> Result<()> {
        let path = Path::new(OsStr::from_bytes(&path));
        if !path.is_absolute() {
            return Err(Error::Code(Code::PathBlocked));
        }
        let fs = Disk::open(path)?;
        Bound::moved(&fs, writer, wait)
    }

    /// Open the recorded location without following a replacement.
    pub fn current(
        writer: &mut Connection,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Self> {
        let (id, row) = jobs::attached(writer)?;
        // The grant authorizes incoming entries, not a publication
        // to an unchanged file. Check it in the signing transaction.
        let name = Path::new(OsStr::from_bytes(&row.path));
        match Disk::open(name) {
            Ok(fs) => Ok(Self(fs.until(stop))),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                binding::halt(writer, id, &row, Halt::Folder)?;
                Err(Error::Code(Code::FolderHalted))
            }
            Err(e) => Err(e.into()),
        }
    }
    /// Own the lock through all scans until this run ends.
    pub fn start(&self, writer: &mut Connection, wait: impl FnOnce(Duration)) -> Result<Run<'_>> {
        Ok(Run {
            bound: Bound::start(&self.0, writer, wait)?,
            plan: Schedule::default(),
        })
    }
}

impl Run<'_> {
    /// The binding for this run.
    pub fn id(&self) -> [u8; 16] {
        self.bound.id
    }
    /// New candidate rows committed by the latest pass.
    pub fn candidates_created(&self) -> u64 {
        self.plan.candidates
    }

    /// Watch only this absolute path.
    pub fn root(&self) -> &Path {
        Path::new(OsStr::from_bytes(&self.bound.row.path))
    }

    /// A hint from the watcher. Paths only shorten a retry delay.
    pub fn hint(&mut self, path: &Path) {
        if let Ok(relative) = path.strip_prefix(self.root()) {
            if relative.starts_with(".deve") {
                return;
            }
            if relative == Path::new(".deveignore") {
                self.plan.force = true;
            }
            if self.plan.paths.len() < 512 {
                self.plan.paths.insert(relative.to_owned());
            } else {
                self.plan.force = true;
            }
            self.plan.next = 0;
        }
    }

    /// A lost event or manual request requires a new name pass. Only
    /// --full needs to bypass every file's read attributes.
    pub fn request(&mut self, full: bool) {
        self.plan.force = true;
        self.plan.read_all |= full;
        self.plan.next = 0;
    }

    /// Read commit notifications. Overflow is an ordinary full scan.
    pub fn due(&mut self, connection: &Connection, time: Clock) -> bool {
        // The same request and an edit at the same instant are idempotent.
        // There is no need to merge ID sets from different commits.
        connection.drain(|touched| {
            if touched.all || touched.grants || !touched.tree.is_empty() {
                self.request(false);
            }
            for id in touched.docs {
                self.plan.pace.edit(id, time.now);
            }
        });
        self.plan
            .next
            .min(self.plan.periodic)
            .min(self.plan.pace.wake.unwrap_or(u64::MAX))
            <= time.now
    }

    /// Run one scan and arrange the next deadline. Absence of a watcher
    /// changes only the maximum interval.
    pub fn scan(
        &mut self,
        connection: &mut Connection,
        store: &Path,
        time: Clock,
        watching: bool,
    ) -> Result<()> {
        let plan = &mut self.plan;
        plan.candidates = 0;
        if time.now >= plan.periodic || plan.force {
            plan.periodic = time
                .now
                .saturating_add(if watching { pace::SCAN } else { pace::POLL });
        }
        if !watching {
            plan.periodic = plan.periodic.min(time.now.saturating_add(pace::POLL));
        }
        let paths = std::mem::take(&mut plan.paths);
        let full = std::mem::take(&mut plan.read_all);
        let force = std::mem::take(&mut plan.force);
        let result = cycle::Cycle {
            bound: &mut self.bound,
            writer: connection,
            store,
            plan,
            time,
            full,
            force,
            paths: &paths,
        }
        .run();
        let halted = matches!(
            &result,
            Err(Error::Code(Code::FolderHalted | Code::FolderRestored))
        );
        plan.restored = if self.bound.row.halt == Some(Halt::Restored) {
            match self.bound.differences(connection) {
                Ok(info) => Some(info),
                Err(e @ Error::Store(_)) => return Err(e),
                Err(_) => None,
            }
        } else {
            None
        };
        if halted {
            plan.pace.wake = None;
        }
        plan.next = if halted || result.is_ok() {
            u64::MAX
        } else {
            plan.pace.wake = None;
            plan.read_all |= full;
            time.now.saturating_add(1_000)
        };
        if matches!(result, Err(Error::Stale)) {
            // A concurrent move or a changed ledger cut invalidates
            // this pass. The manual scan is still outstanding.
            plan.revisit = true;
            plan.force |= force;
            return Ok(());
        }
        result
    }

    /// A command can finish once all files it found were processed or
    /// reported. A held but unchanged old file is no reason to wait.
    pub fn pending(&self) -> bool {
        self.plan.revisit || !self.plan.waiting.is_empty()
    }

    /// A nonfatal problem reported even when the scan succeeded.
    pub fn warning(&self) -> Option<&Error> {
        self.plan.warning.as_ref()
    }

    /// A cheap copy into the host mailbox, containing no document text.
    pub fn progress(&self) -> Progress {
        let mut problems = Vec::new();
        for (&id, b) in &self.plan.pace.blocked {
            problems.push(Problem {
                node: Some(id),
                path: None,
                code: Some(b.code),
                system: b.system,
                missing: b.missing,
                since: b.since,
            });
        }
        for (&id, &since) in &self.plan.waiting {
            problems.push(Problem {
                node: Some(id),
                path: None,
                code: None,
                system: None,
                missing: false,
                since,
            });
        }
        for (path, &(code, since)) in &self.plan.blocked {
            problems.push(Problem {
                node: None,
                path: Some(path.clone()),
                code: Some(code),
                system: None,
                missing: false,
                since,
            });
        }
        let holder = if problems.iter().any(|p| p.code == Some(Code::OldFilesFull)) {
            self.plan
                .largest
                .and_then(|(name, _)| self.bound.fs.holder(&publish::private(publish::OLD, name)))
        } else {
            None
        };
        Progress {
            problems,
            holder,
            largest: self.plan.largest,
            last_scan: self.plan.last_scan,
            restored: self.plan.restored,
        }
    }

    /// Resolve a halt or one document. No replacement precedes the
    /// durable answer and a fresh look at the files.
    pub fn answer(
        &mut self,
        connection: &mut Connection,
        node: Option<NodeId>,
        notebook: bool,
    ) -> Result<()> {
        let answer = if notebook {
            Answer::Notebook
        } else {
            Answer::Files
        };
        if let Some(node) = node {
            self.bound.answer_document(connection, node, answer)?;
        } else {
            self.bound.answer(connection, answer)?;
        }
        self.request(true);
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn converge(
    bound: &mut Bound<'_, impl Files>,
    writer: &mut impl Writer,
    store: &Path,
    start: u64,
) -> Result<()> {
    let mut plan = Schedule::default();
    for i in 0..12 {
        let now = start + 31_000 * i;
        let time = Clock {
            now,
            wall: Some(now),
        };
        cycle::Cycle {
            bound,
            writer,
            store,
            time,
            plan: &mut plan,
            force: true,
            full: true,
            paths: &BTreeSet::new(),
        }
        .run()?;
        if !plan.revisit
            && plan.waiting.is_empty()
            && plan.pace.blocked.is_empty()
            && plan.blocked.is_empty()
        {
            return Ok(());
        }
    }
    Err(Error::Stale)
}

#[cfg(feature = "testkit")]
impl crate::Engine {
    /// Set up a real binding for a product process without depending on
    /// the availability of owner commands in the bootstrap binary.
    pub fn test_bind_folder(&mut self, path: &Path, can_ask: bool) -> Result<()> {
        self.test_bind_trial(path, can_ask, None)
    }
    /// Override a volume trial when exercising a recovery path for a
    /// different filesystem on this disk.
    pub fn test_bind_trial(
        &mut self,
        path: &Path,
        can_ask: bool,
        identity: Option<bool>,
    ) -> Result<()> {
        let disk = Disk::open(path)?;
        let mut lock = Bound::attach(&disk, self, |_| {})?;
        if !can_ask {
            let mut row = lock.row.clone();
            row.can_ask = false;
            lock.set(self, row)?;
        }
        if let Some(identity) = identity {
            let mut row = lock.row.clone();
            row.identity = identity;
            lock.set(self, row)?;
        }
        Ok(())
    }
}
