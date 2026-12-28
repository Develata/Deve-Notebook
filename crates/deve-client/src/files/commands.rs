//! Private tree request files. A single worker per repository checks
//! the previous generation before replacing or removing it. Offline
//! readers see only complete generations.
use super::{
    FileError, Files, Temp, hex, id,
    replace::{Step, replace},
    sync, sync_file,
};
use crate::{
    TreeCommand, TreeEntry, TreeState,
    seal::{Input, Sealed, checked},
    submission::limit,
};
use deve_editor::Code;
use deve_model::{
    NodeId, RepoId, SignerKey,
    request::{RequestForm, RequestV1, request_digest},
    wire::{Bytes, ErrorCode, MESSAGE_BYTES, RequestId},
};
use std::{
    fs::{self, File},
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
};

/// One repository, across all branches and stores in this private directory.
#[derive(Debug, Default)]
pub struct TreeCommands {
    /// In creation order. Includes abandoned commands and endings.
    pub entries: Vec<TreeEntry>,
    /// Unsupported or unreadable files. None were changed.
    pub unreadable: Vec<PathBuf>,
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn encode(out: impl Write, row: &TreeEntry, bytes: &[u8]) -> io::Result<()> {
    let mut out = Sealed::new(out);
    out.put(&1u16.to_be_bytes())?;
    out.put(&row.seq.to_be_bytes())?;
    out.put(&row.repo.0)?;
    out.blob(&row.store.0)?;
    out.put(&row.key.0)?;
    out.put(&row.id)?;
    out.put(&row.digest)?;
    out.blob(bytes)?;
    use TreeState::*;
    match &row.state {
        Open => out.put(&[0])?,
        Abandoned => out.put(&[1])?,
        Done(node) => {
            out.put(&[2])?;
            out.put(&node.0)?;
        }
        Refused(code) => {
            out.put(&[3])?;
            out.blob(code.as_str().as_bytes())?;
        }
        Unknown => out.put(&[4])?,
        NotCarriedOut => out.put(&[5])?,
        ShownUnknown => out.put(&[6])?,
        Held(code) => {
            out.put(&[7])?;
            out.blob(code.as_str().as_bytes())?;
        }
    }
    out.finish().map(drop)
}

fn decode(data: &[u8]) -> io::Result<(TreeEntry, &[u8])> {
    let mut input = Input(checked(data).ok_or_else(invalid)?);
    if u16::from_be_bytes(input.fixed().ok_or_else(invalid)?) != 1 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    body(input).ok_or_else(invalid)
}

fn body(mut input: Input<'_>) -> Option<(TreeEntry, &[u8])> {
    let seq = u64::from_be_bytes(input.fixed()?);
    let repo = RepoId(input.fixed()?);
    let store = input.blob()?;
    if seq == 0 || store.len() > MESSAGE_BYTES {
        return None;
    }
    let key = SignerKey(input.fixed()?);
    let id = input.fixed()?;
    let digest = input.fixed()?;
    let bytes = input.blob()?;
    if bytes.len() > limit() || request_digest(bytes) != digest {
        return None;
    }
    let request = RequestV1::decode_command(bytes).ok()?;
    if request.repo != repo {
        return None;
    }
    let RequestForm::Command(c) = request.form else {
        return None;
    };
    let author = c.author();
    let (branch, command) = TreeCommand::read(c.into_command())?;
    let state = match input.fixed()? {
        [0] => TreeState::Open,
        [1] => TreeState::Abandoned,
        [2] => {
            let node = NodeId(input.fixed()?);
            if node.is_reserved() || command.target().is_some_and(|target| target != node) {
                return None;
            }
            TreeState::Done(node)
        }
        [3] => {
            let code = str::from_utf8(input.blob()?).ok()?;
            if code != ErrorCode::RequestConflict.name()
                && deve_model::code::Code::from_recorded_name(code).is_none()
            {
                return None;
            }
            TreeState::Refused(Code::from(code))
        }
        [4] => TreeState::Unknown,
        [5] => TreeState::NotCarriedOut,
        [6] => TreeState::ShownUnknown,
        [7] => {
            let code = str::from_utf8(input.blob()?).ok()?;
            if code != "ClientProtocol" && ErrorCode::from_name(code).is_none() {
                return None;
            }
            TreeState::Held(Code::from(code))
        }
        _ => return None,
    };
    input.0.is_empty().then(|| {
        (
            TreeEntry {
                id,
                seq,
                repo,
                store: Bytes(store.to_owned()),
                key,
                author,
                branch,
                command,
                state,
                digest,
                size: bytes.len(),
            },
            bytes,
        )
    })
}

fn load(path: &Path) -> io::Result<Vec<u8>> {
    if !path.symlink_metadata()?.is_file() {
        return Err(invalid());
    }
    let file = File::open(path)?;
    let info = file.metadata()?;
    // The instance fits hello. Fixed fields plus any code fit 1 KiB.
    let bound = (limit() + MESSAGE_BYTES + 1024) as u64;
    if !info.is_file() || info.len() > bound {
        return Err(invalid());
    }
    let mut data = Vec::with_capacity(info.len() as usize);
    file.take(bound + 1).read_to_end(&mut data)?;
    if data.len() as u64 != info.len() {
        return Err(invalid());
    }
    Ok(data)
}

pub(super) fn read_entry(path: &Path, repo: RepoId, suffix: &str) -> io::Result<TreeEntry> {
    let id = id(suffix).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let data = load(path)?;
    let (row, _) = decode(&data)?;
    if row.repo != repo || row.id != id {
        return Err(invalid());
    }
    Ok(row)
}

impl Files {
    /// Read commands and their last states without connecting to a host.
    /// This performs disk I/O. A concurrent unlink can interrupt a scan.
    pub fn commands(&self, repo: RepoId) -> Result<TreeCommands, FileError> {
        for _ in 0..4 {
            match self.scan_commands(repo) {
                Err(e) if e.kind() == io::ErrorKind::NotFound && self.path().is_dir() => continue,
                result => return Ok(result?),
            }
        }
        Err(io::Error::from(io::ErrorKind::WouldBlock).into())
    }

    fn scan_commands(&self, repo: RepoId) -> io::Result<TreeCommands> {
        let prefix = format!("{}-", hex(&repo.0));
        let mut result = TreeCommands::default();
        for item in fs::read_dir(self.path())? {
            let item = item?;
            let name = item.file_name();
            let Some(suffix) = name
                .to_str()
                .and_then(|n| n.strip_prefix(&prefix)?.strip_suffix(".tree"))
            else {
                continue;
            };
            let path = item.path();
            match read_entry(&path, repo, suffix) {
                Ok(row) => result.entries.push(row),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e),
                Err(_) => result.unreadable.push(path),
            }
        }
        result.entries.sort_by_key(|r| (r.seq, r.id));
        result.unreadable.sort();
        Ok(result)
    }

    #[cfg(test)]
    pub(crate) fn fail_next_tree_sync(&self) {
        self.0
            .fail_tree_sync
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub(crate) fn claim_commands(&self, repo: RepoId) -> Result<CommandStore, FileError> {
        if !self.0.trees.lock().unwrap().insert(repo) {
            return Err(FileError::Locked);
        }
        Ok(CommandStore {
            files: self.clone(),
            repo,
        })
    }
}

/// Held by the worker, including through its last disk operation.
pub(crate) struct CommandStore {
    files: Files,
    repo: RepoId,
}

impl Drop for CommandStore {
    fn drop(&mut self) {
        self.files.0.trees.lock().unwrap().remove(&self.repo);
    }
}

// Only the directory barrier follows a successful rename or unlink.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
struct Unsynced(io::Error);

impl CommandStore {
    pub fn uncertain(error: &io::Error) -> bool {
        error.get_ref().is_some_and(|e| e.is::<Unsynced>())
    }

    pub fn list(&self) -> Result<TreeCommands, FileError> {
        // A previous owner could have died between rename and sync.
        sync(self.files.path())?;
        self.files.commands(self.repo)
    }

    pub fn path(&self, id: RequestId) -> PathBuf {
        self.files
            .path()
            .join(format!("{}-{}.tree", hex(&self.repo.0), hex(&id)))
    }

    pub fn read<T>(
        &self,
        row: &TreeEntry,
        f: impl FnOnce(&[u8]) -> io::Result<T>,
    ) -> io::Result<T> {
        let data = load(&self.path(row.id))?;
        let (found, bytes) = decode(&data)?;
        if found != *row || row.repo != self.repo {
            return Err(invalid());
        }
        f(bytes)
    }

    pub fn give(&self, row: &TreeEntry, bytes: &[u8]) -> io::Result<()> {
        if row.repo != self.repo
            || row.state != TreeState::Open
            || row.size != bytes.len()
            || row.size > limit()
            || row.store.0.len() > MESSAGE_BYTES
            || row.seq == 0
        {
            return Err(invalid());
        }
        match self.path(row.id).symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        }
        self.publish(row, Some(bytes), |_| Ok(()))
    }

    pub fn change(&self, row: &TreeEntry, state: TreeState) -> io::Result<TreeEntry> {
        self.read(row, |bytes| {
            let mut next = row.clone();
            next.state = state;
            self.publish(&next, Some(bytes), |_| Ok(()))?;
            Ok(next)
        })
    }

    pub fn shown(&self, row: &TreeEntry) -> io::Result<()> {
        if !row.state.is_end() {
            return Err(invalid());
        }
        if row.state == TreeState::Unknown {
            return self.change(row, TreeState::ShownUnknown).map(drop);
        }
        self.read(row, |_| self.publish(row, None, |_| Ok(())))
    }

    /// Acknowledging again after a failed final barrier must not try
    /// to unlink a second file or overwrite a changed record.
    pub fn confirm_shown(&self, row: &TreeEntry) -> io::Result<()> {
        if row.state == TreeState::Unknown {
            let mut shown = row.clone();
            shown.state = TreeState::ShownUnknown;
            self.read(&shown, |_| Ok(()))?;
        } else {
            match self.path(row.id).symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
                Ok(_) => return Err(invalid()),
            }
        }
        self.barrier()
    }

    fn barrier(&self) -> io::Result<()> {
        #[cfg(test)]
        if self
            .files
            .0
            .fail_tree_sync
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(io::ErrorKind::StorageFull.into());
        }
        sync(self.files.path())
    }

    fn publish(
        &self,
        row: &TreeEntry,
        bytes: Option<&[u8]>,
        mut after: impl FnMut(Step) -> io::Result<()>,
    ) -> io::Result<()> {
        let home = self.files.path();
        let path = self.path(row.id);
        let mut temp = None;
        replace(row.id, &[], bytes.is_none(), |step| {
            match step {
                Step::Create => temp = Some(Temp::new(home)?),
                Step::Write { .. } => encode(
                    BufWriter::new(&temp.as_ref().unwrap().file),
                    row,
                    bytes.unwrap(),
                )?,
                Step::Flush => sync_file(&temp.as_ref().unwrap().file)?,
                Step::Publish => temp.take().unwrap().publish(path.clone())?,
                Step::Remove(_) => fs::remove_file(&path)?,
                Step::Barrier => self
                    .barrier()
                    .map_err(|e| io::Error::new(e.kind(), Unsynced(e)))?,
            }
            after(step)
        })
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::sample;
