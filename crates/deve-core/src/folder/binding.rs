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

impl trials::Capabilities {
    fn strategy(self) -> Strategy {
        if self.exchange {
            Strategy::Exchange
        } else {
            Strategy::TwoRenames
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
        self.find(fs)?.ok_or(BOUND)
    }

    fn find(self, fs: &impl Files) -> Result<Option<Token>> {
        let Some((_, bytes)) = identity(fs.read(Path::new(".deve/folder.json"), 512))? else {
            return Ok(None);
        };
        let id = bytes
            .strip_prefix(b"{\"folder\":\"")
            .and_then(|s| s.get(..32))
            .and_then(token);
        Ok(id.filter(|&n| self.marker(n).as_bytes() == bytes))
    }
}

// A missing or malformed marker is a decision. A failed read is not.
// Do not turn a transient device error into a durable restore prompt.
fn identity<T>(observation: io::Result<T>) -> io::Result<Option<T>> {
    use io::ErrorKind::{FileTooLarge, InvalidData, NotADirectory, NotFound};
    match observation {
        Ok(t) => Ok(Some(t)),
        Err(e)
            if matches!(
                e.kind(),
                NotFound | NotADirectory | InvalidData | FileTooLarge
            ) || e.raw_os_error() == Some(libc::ELOOP) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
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

fn refresh(fs: &impl Files, row: &mut Folder) -> Result<()> {
    let trial = trials::probe(fs, Path::new(ADMIN), u128::from_be_bytes(fs.token()?))?;
    row.strategy = trial.strategy();
    row.identity = trial.identity;
    row.can_ask = trial.can_ask;
    Ok(())
}

fn read_run(fs: &impl Files) -> Result<Option<Token>> {
    Ok(identity(fs.read(Path::new(RUN), 32))?.and_then(|(_, bytes)| token(&bytes)))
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
    #[cfg(any(test, feature = "testkit"))]
    pub fn attach(
        fs: &'a F,
        writer: &mut impl Writer,
        wait: impl FnOnce(Duration),
    ) -> Result<Self> {
        Self::attach_when(fs, writer, wait, |_, _| Ok(true))?.ok_or(Error::Stale)
    }

    // Try the actual volume and obtain the lock before the preview.
    // Never keep a lock or an engine job while somebody is deciding.
    pub fn attach_when<W: Writer>(
        fs: &'a F,
        writer: &mut W,
        wait: impl FnOnce(Duration),
        accept: impl FnOnce(&Self, &mut W) -> Result<bool>,
    ) -> Result<Option<Self>> {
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
        let expected = previous.as_ref().map(|r| r.author);
        let author = match jobs::author(writer, expected) {
            Err(Error::Code(Code::FolderAuthorMissing)) => {
                return Err(Error::MissingAuthor {
                    device: owner.device,
                    author: expected,
                });
            }
            result => result?,
        };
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
                #[cfg(feature = "testkit")]
                super::probe::at("Marker")?;
            }
            let lock = trials::lock(fs, work, u128::from_be_bytes(fs.token()?), wait)?;
            #[cfg(feature = "testkit")]
            super::probe::at("AttachLock")?;
            if existing.is_some() && owner.read(fs)? != id {
                return Err(BOUND);
            }
            if let Some(old) = &previous
                && !recognizes(old, read_run(fs)?)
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
            #[cfg(feature = "testkit")]
            super::probe::at("Trials")?;
            fs.sync(work, true)?;
            if !fs.root_here()? {
                return Err(BOUND);
            }
            let run = match &previous {
                Some(row) => row.run,
                None => fs.token()?,
            };
            Ok((lock, trial, run, false))
        };
        let prepared = prepare();
        let mut installed = false;
        let try_binding = || -> Result<Option<Self>> {
            let (lock, trial, run, restored) = prepared?;
            let row = Folder {
                attached: true,
                path,
                root: root.id,
                strategy: trial.strategy(),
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
            let mut active = Self {
                fs,
                id,
                row,
                _lock: lock,
            };
            if !accept(&active, writer)? {
                return Ok(None);
            }
            if !fs.root_here()? || (existing.is_some() && owner.read(fs)? != id) {
                return Err(BOUND);
            }
            if !restored {
                let _ = fs.ignore_sync(work);
                if work == temp {
                    durable(fs, &work.join("run"), hex(&run).as_bytes())?;
                    #[cfg(feature = "testkit")]
                    super::probe::at("InitialRun")?;
                    fs.rename(work, admin, Move::Exclusive)?;
                    installed = true;
                    #[cfg(feature = "testkit")]
                    super::probe::at("Install")?;
                    fs.sync(Path::new(""), true)?;
                } else if previous.is_none() {
                    write_run(fs, run)?;
                }
            }
            #[cfg(feature = "testkit")]
            super::probe::at("BeforeBinding")?;
            jobs::replace(writer, id, previous, active.row.clone(), true)?;
            #[cfg(feature = "testkit")]
            super::probe::at("Binding")?;
            if rotate {
                active.rotate(writer, None)?
            }
            Ok(Some(active))
        };
        let result = try_binding();
        if !installed && work == temp {
            // Only the exclusive, still private trial directory belongs
            // to this attempt. Never remove the installed marker.
            for name in ["run", "lock", ".gitignore", "folder.json"] {
                let _ = fs.remove(&temp.join(name), false);
            }
            for name in ["new", "old"] {
                let _ = fs.remove(&temp.join(name), true);
            }
            let _ = fs.remove(&temp, true);
        }
        result
    }

    pub fn start(fs: &'a F, writer: &mut impl Writer, wait: impl FnOnce(Duration)) -> Result<Self> {
        let (id, row) = jobs::attached(writer)?;
        let owner = Owner::load(writer)?;
        let root = fs.stat(Path::new(""))?;
        if !same_root(&row, root.id)
            || identity(fs.root_here())? != Some(true)
            || owner.find(fs)? != Some(id)
        {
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
        active.rotate(writer, None)?;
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
        let failure = if identity(self.fs.root_here())? != Some(true)
            || owner.find(self.fs)? != Some(self.id)
        {
            Halt::Folder
        } else if read_run(self.fs)? != Some(self.row.run) {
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
    fn rotate(&mut self, writer: &mut impl Writer, answer: Option<Answer>) -> Result<()> {
        let mut row = self.row.clone();
        let found = read_run(self.fs)?;
        if answer.is_none() && !recognizes(&row, found) {
            row.halt = Some(Halt::Restored);
            self.set(writer, row)?;
            return Ok(());
        }
        if answer.is_some() {
            // The old number can be missing altogether. Until the
            // replacement is durable, a crash must leave a halt, not
            // a committed choice tied to a number nobody can find.
            row.halt.get_or_insert(Halt::Restored);
        } else if row.halt.is_some() {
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
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("RunPrepared")?;
        private_dirs(self.fs, Path::new(ADMIN))?;
        if answer.is_some() {
            // A move while halted retains the original question, even
            // when the new volume has different capabilities. Recheck
            // after consent. A failed trial leaves the halt in place.
            refresh(self.fs, &mut row)?;
        }
        write_run(self.fs, next)?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("RunSwitched")?;
        row.run = next;
        row.next = None;
        if let Some(choice) = answer {
            row.halt = None;
            row.answer = choice;
        }
        self.set(writer, row)?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("RunClosed")?;
        Ok(())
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
    if row.halt == Some(reason) {
        return Ok(());
    }
    let mut next = row.clone();
    next.halt = Some(reason);
    jobs::replace(writer, id, Some(row.clone()), next, false)
}

#[cfg(test)]
mod tests;

impl<F: Files> Bound<'_, F> {
    pub(in crate::folder) fn root_matches(&self, writer: &mut impl Writer) -> Result<()> {
        if !self.fs.root_here()?
            || Owner::load(writer)?.read(self.fs)? != self.id
            || !same_root(&self.row, self.fs.stat(Path::new(""))?.id)
        {
            return Err(Error::Code(Code::FolderHalted));
        }
        Ok(())
    }
    pub fn answer(&mut self, writer: &mut impl Writer, choice: Answer) -> Result<()> {
        self.root_matches(writer)?;
        if self.row.halt == Some(Halt::Occupied) {
            // Resolving a restore does not identify an occupied private
            // name. A disappearance still has to be settled normally.
            return Err(Error::Code(Code::FolderHalted));
        }
        self.rotate(writer, Some(choice))?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("Answer")?;
        Ok(())
    }

    pub fn moved(fs: &F, writer: &mut impl Writer, wait: impl FnOnce(Duration)) -> Result<()> {
        let (id, row) = jobs::attached(writer)?;
        let owner = Owner::load(writer)?;
        let new_root = fs.stat(Path::new(""))?;
        if !new_root.ours || fs.nested()? || owner.read(fs)? != id {
            return Err(BOUND);
        }
        let _lock = trials::lock(fs, Path::new(ADMIN), u128::from_be_bytes(fs.token()?), wait)?;
        if !fs.root_here()? || owner.read(fs)? != id {
            return Err(BOUND);
        }
        let mut next = row.clone();
        next.path = fs.location()?.as_os_str().as_bytes().to_owned();
        next.root = new_root.id;
        if !recognizes(&row, read_run(fs)?) || !same_root(&row, new_root.id) {
            next.halt = Some(Halt::Restored);
        } else if next.halt == Some(Halt::Folder) {
            next.halt = None;
        }
        if next.halt.is_none() {
            // Both an inode and a birth time are local to a volume.
            // A matching pair after a move cannot prove how to publish.
            private_dirs(fs, Path::new(ADMIN))?;
            refresh(fs, &mut next)?;
        }
        jobs::replace(writer, id, Some(row), next, false)
    }
}
