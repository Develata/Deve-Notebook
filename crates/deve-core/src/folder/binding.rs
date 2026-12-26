//! A binding is published as one exclusive rename. The real lock stays
//! open across that rename, the store commit and the entire scan.
use super::{
    Code, Error, Result, SameFile,
    bridge::Writer,
    files::{Files, Kind, Move},
    jobs, trials,
};
use deve_ledger::store::folder::{Answer, Fingerprint, Folder, Halt, Strategy, Token};
use deve_model::{RepoId, SignerKey};
use std::{
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::Duration,
};

const ADMIN: &str = ".deve";
const RUN: &str = ".deve/run";
const BOUND: Error = Error::Code(Code::FolderBoundElsewhere);

impl From<trials::Error> for Error {
    fn from(error: trials::Error) -> Self {
        match error {
            trials::Error::Unsupported {
                filesystem,
                operation,
                source,
            } => Self::Unsupported {
                filesystem,
                operation,
                source,
            },
            trials::Error::InUse => Self::Code(Code::FolderInUse),
            trials::Error::Io(e) => Self::Io(e),
        }
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        s.push(DIGITS[usize::from(byte >> 4)] as char);
        s.push(DIGITS[usize::from(byte & 15)] as char);
    }
    s
}

pub(super) fn token(bytes: &[u8]) -> Option<Token> {
    if bytes.len() != 32 {
        return None;
    }
    let mut id = [0; 16];
    for (byte, digits) in id.iter_mut().zip(bytes.chunks_exact(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
    }
    (hex(&id).as_bytes() == bytes).then_some(id)
}

#[derive(Clone, Copy)]
struct Owner {
    repo: RepoId,
    device: SignerKey,
}

impl Owner {
    fn load(writer: &mut impl Writer) -> Result<Self> {
        Ok(Self {
            repo: writer.reader().repo(),
            device: writer.run(|e| Ok(e.signer.public_key()))?,
        })
    }
    // The same repository can be on several devices. The public key's
    // fingerprint keeps a synced copy from becoming a new local binding.
    fn marker(self, id: Token) -> String {
        format!(
            "{{\"folder\":\"{}\",\"repo\":\"{}\",\"device\":\"{}\",\"notice\":\"Deve Notebook metadata. Stop the host before moving or restoring this folder.\"}}\n",
            hex(&id),
            hex(&self.repo.0),
            hex(&Fingerprint::of(&self.device.0).hash)
        )
    }
    fn read(self, fs: &impl Files) -> Result<Token> {
        let (_, bytes) = fs
            .read(Path::new(".deve/folder.json"), 512)
            .map_err(|_| BOUND)?;
        let id = bytes
            .strip_prefix(b"{\"folder\":\"")
            .and_then(|s| s.get(..32))
            .and_then(token)
            .ok_or(BOUND)?;
        if self.marker(id).as_bytes() != bytes {
            return Err(BOUND);
        }
        Ok(id)
    }
}

pub(super) struct Bound<'a, F: Files> {
    pub fs: &'a F,
    pub id: Token,
    pub row: Folder,
    _lock: F::Guard,
}

pub(super) fn directory(fs: &impl Files, dir: &Path, mode: u32) -> Result<()> {
    match fs.mkdir(dir, mode) {
        Ok(()) => {}
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists
                && fs.stat(dir)?.kind == Kind::Directory => {}
        Err(e) => return Err(e.into()),
    }
    fs.sync(dir, true)?;
    fs.sync(dir.parent().ok_or(BOUND)?, true)?;
    Ok(())
}

fn durable(fs: &impl Files, file: &Path, bytes: &[u8]) -> Result<()> {
    fs.create(file, bytes, 0o600, None)?;
    fs.sync(file, false)?;
    fs.sync(file.parent().ok_or(BOUND)?, true)?;
    Ok(())
}

fn private_dirs(fs: &impl Files, admin: &Path) -> Result<()> {
    for dir in ["new", "old"] {
        directory(fs, &admin.join(dir), 0o700)?;
    }
    Ok(())
}

fn read_run(fs: &impl Files) -> Option<Token> {
    let (_, bytes) = fs.read(Path::new(RUN), 32).ok()?;
    token(&bytes)
}

// Three locations can hold a private name: new/, old/, and the rows.
// Run files stay in new/ only until their own atomic replacement.
fn write_run(fs: &impl Files, run: Token) -> Result<()> {
    let path = Path::new(".deve/new").join(format!("run-{}", hex(&run)));
    durable(fs, &path, hex(&run).as_bytes())?;
    fs.rename(&path, Path::new(RUN), Move::Run)?;
    for name in [".deve/new", ADMIN, ""] {
        fs.sync(Path::new(name), true)?
    }
    Ok(())
}

impl<'a, F: Files> Bound<'a, F> {
    pub fn attach(
        fs: &'a F,
        writer: &mut impl Writer,
        wait: impl FnOnce(Duration),
    ) -> Result<Self> {
        if writer.reader().folder(|r| r.attached())?.is_some() {
            return Err(Error::Code(Code::FolderAlreadyAttached));
        }
        let owner = Owner::load(writer)?;
        let root = fs.stat(Path::new(""))?;
        if !root.ours || fs.nested()? {
            return Err(BOUND);
        }
        let path = fs.location()?.as_os_str().as_bytes().to_owned();
        let admin = Path::new(ADMIN);
        let existing = match fs.stat(admin) {
            Ok(stat) if stat.kind == Kind::Directory && stat.ours => Some(owner.read(fs)?),
            Ok(_) => return Err(BOUND),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let id = match existing {
            Some(id) => id,
            None => fs.token()?,
        };
        let previous = writer.reader().folder(|rows| rows.get::<Folder>(id))?;
        if existing.is_none() && previous.is_some() {
            return Err(BOUND);
        }
        let author = jobs::author(writer, previous.as_ref().map(|r| r.author))?;
        let temp = PathBuf::from(format!(".deve-{}", hex(&id)));
        let work = if existing.is_none() {
            fs.mkdir(&temp, 0o700)?;
            temp.as_path()
        } else {
            admin
        };
        let prepare = || -> Result<_> {
            if work == temp {
                fs.sync(work, true)?;
                fs.sync(Path::new(""), true)?;
                durable(fs, &work.join("folder.json"), owner.marker(id).as_bytes())?;
                durable(fs, &work.join(".gitignore"), b"*\n")?;
            }
            let lock = trials::lock(fs, work, u128::from_be_bytes(fs.token()?), wait)?;
            if existing.is_some() && owner.read(fs)? != id {
                return Err(BOUND);
            }
            if let Some(old) = &previous
                && !recognizes(old, read_run(fs))
            {
                // Keep a restored folder halted. Even test writes in new/
                // wait for the user's choice of a backup to trust.
                return Ok((
                    lock,
                    trials::Capabilities {
                        exchange: old.strategy == Strategy::Exchange,
                        identity: old.identity,
                        can_ask: old.can_ask,
                    },
                    old.run,
                    true,
                ));
            }
            private_dirs(fs, work)?;
            let trial = trials::probe(fs, work, u128::from_be_bytes(fs.token()?))?;
            let _ = fs.ignore_sync(work);
            fs.sync(work, true)?;
            if !fs.root_here()? {
                return Err(BOUND);
            }
            let run = if let Some(row) = &previous {
                row.run
            } else {
                let next = fs.token()?;
                if work == temp {
                    durable(fs, &work.join("run"), hex(&next).as_bytes())?
                } else {
                    write_run(fs, next)?
                }
                next
            };
            if work == temp {
                fs.rename(work, admin, Move::Exclusive)?;
                fs.sync(Path::new(""), true)?;
            }
            Ok((lock, trial, run, false))
        };
        let (lock, trial, run, restored) = match prepare() {
            Ok(result) => result,
            Err(error) => {
                // This name was created by us, exclusively. Never clean up
                // an existing binding or a directory from another attempt.
                if work == temp {
                    for name in ["run", "lock", ".gitignore", "folder.json"] {
                        let _ = fs.remove(&temp.join(name), false);
                    }
                    for name in ["new", "old"] {
                        let _ = fs.remove(&temp.join(name), true);
                    }
                    let _ = fs.remove(&temp, true);
                }
                return Err(error);
            }
        };
        let row = Folder {
            attached: true,
            path,
            root: root.id,
            strategy: if trial.exchange {
                Strategy::Exchange
            } else {
                Strategy::TwoRenames
            },
            can_ask: trial.can_ask,
            identity: trial.identity,
            author,
            halt: if restored {
                Some(Halt::Restored)
            } else {
                previous.as_ref().and_then(|r| r.halt)
            },
            answer: previous.as_ref().map_or(Answer::None, |r| r.answer),
            run,
            next: previous.as_ref().and_then(|r| r.next),
        };
        let rotate = previous.is_some() && !restored;
        jobs::replace(writer, id, previous, row.clone(), true)?;
        let mut active = Self {
            fs,
            id,
            row,
            _lock: lock,
        };
        if rotate {
            active.rotate(writer, false)?
        }
        Ok(active)
    }

    pub fn start(fs: &'a F, writer: &mut impl Writer, wait: impl FnOnce(Duration)) -> Result<Self> {
        let (id, row) = jobs::attached(writer)?;
        let owner = Owner::load(writer)?;
        let root = fs.stat(Path::new(""))?;
        if !same_root(&row, root.id) || !fs.root_here()? || owner.read(fs).ok() != Some(id) {
            halt(writer, id, &row, Halt::Folder)?;
            return Err(Error::Code(Code::FolderHalted));
        }
        let lock = trials::lock(fs, Path::new(ADMIN), u128::from_be_bytes(fs.token()?), wait)?;
        if owner.read(fs)? != id {
            return Err(BOUND);
        }
        let mut active = Self {
            fs,
            id,
            row,
            _lock: lock,
        };
        active.rotate(writer, false)?;
        Ok(active)
    }

    pub fn set(&mut self, writer: &mut impl Writer, row: Folder) -> Result<()> {
        jobs::replace(writer, self.id, Some(self.row.clone()), row.clone(), false)?;
        self.row = row;
        Ok(())
    }

    pub fn verify(&mut self, writer: &mut impl Writer) -> Result<()> {
        if let Some(halt) = self.row.halt {
            return Err(halted(halt));
        }
        let owner = Owner::load(writer)?;
        let failure =
            if !self.fs.root_here().unwrap_or(false) || owner.read(self.fs).ok() != Some(self.id) {
                Halt::Folder
            } else if read_run(self.fs) != Some(self.row.run) {
                Halt::Restored
            } else {
                return Ok(());
            };
        let mut row = self.row.clone();
        row.halt = Some(failure);
        self.set(writer, row)?;
        Err(halted(failure))
    }

    // A successful handover admits two numbers only between its store
    // transactions. Use the one actually found, including after a kill.
    pub fn rotate(&mut self, writer: &mut impl Writer, answered: bool) -> Result<()> {
        let mut row = self.row.clone();
        let found = read_run(self.fs);
        if !answered && !recognizes(&row, found) {
            row.halt = Some(Halt::Restored);
            self.set(writer, row)?;
            return Ok(());
        }
        if row.halt.is_some() {
            return Ok(());
        }
        if let Some(n) = found {
            row.run = n
        }
        let next = self.fs.token()?;
        if next == row.run || Some(next) == row.next {
            return Err(Error::Io(io::Error::other("repeated run number")));
        }
        row.next = Some(next);
        self.set(writer, row.clone())?;
        private_dirs(self.fs, Path::new(ADMIN))?;
        write_run(self.fs, next)?;
        row.run = next;
        row.next = None;
        self.set(writer, row)
    }
}

fn recognizes(row: &Folder, found: Option<Token>) -> bool {
    found.is_some_and(|n| n == row.run || Some(n) == row.next)
}

fn same_root(row: &Folder, now: super::FileId) -> bool {
    row.root.inode == now.inode && (!row.identity || row.root.matches(now))
}

pub(super) fn halted(halt: Halt) -> Error {
    Error::Code(if halt == Halt::Restored {
        Code::FolderRestored
    } else {
        Code::FolderHalted
    })
}

pub(super) fn halt(writer: &mut impl Writer, id: Token, row: &Folder, reason: Halt) -> Result<()> {
    let mut next = row.clone();
    next.halt = Some(reason);
    jobs::replace(writer, id, Some(row.clone()), next, false)
}

#[cfg(test)]
mod tests;
