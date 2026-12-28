//! Unix backing for comparison runs. Only the tiny create/unlink interval
//! can leave a name. Never reopen a tape to read data.
use deve_core::sync::{Block, Error, Spill, Tape};
use deve_ledger::store::Store;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const PREFIX: &str = ".deve-compare-";

/// A private directory chosen by the store owner, swept before admitting peers.
pub struct Files(PathBuf);
impl Files {
    /// The caller holds the corresponding open store's exclusive lock.
    pub fn prepare(_owner: &Store, path: &Path) -> io::Result<Self> {
        Self::sweep(path)
    }

    fn sweep(path: &Path) -> io::Result<Self> {
        match fs::DirBuilder::new().mode(0o700).create(path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            result => result?,
        }
        let meta = path.symlink_metadata()?;
        if !meta.is_dir() || meta.mode() & 0o777 != 0o700 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(token) = name.to_str().and_then(|n| n.strip_prefix(PREFIX)) else {
                continue;
            };
            if token.len() != 32
                || !token.bytes().all(|b| b.is_ascii_hexdigit())
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            let mut file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(entry.path())?;
            let info = file.metadata()?;
            if info.uid() != meta.uid() || info.nlink() != 1 || info.mode() & 0o777 != 0o600 {
                continue;
            }
            let mut tag = [0; 32];
            if file.read_exact(&mut tag).is_ok() && tag == token.as_bytes() {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(Self(path.to_owned()))
    }

    fn create(&self) -> io::Result<(PathBuf, Checked)> {
        let mut random = [0; 16];
        (deve_ledger::store::Options::default().entropy)(&mut random)?;
        let token = format!("{:032x}", u128::from_be_bytes(random));
        let path = self.0.join(format!("{PREFIX}{token}"));
        let mut file = OpenOptions::new()
            .create_new(true)
            .mode(0o600)
            .read(true)
            .write(true)
            .open(&path)?;
        let tag = token.as_bytes().try_into().unwrap();
        if let Err(e) = file.write_all(token.as_bytes()) {
            fs::remove_file(path)?;
            return Err(e);
        }
        Ok((path, Checked { file, tag, next: 0 }))
    }
}

use deve_core::sync::{Frozen, IdSet, Scratch};
use deve_model::{OpId, wire::sync::Abort};
use std::sync::{Arc, Weak};

/// Distinctness for one Lane. The driver releases the shared set on
/// Boundary and End. Holding a witness never pins a retired cut.
pub struct Witness {
    cut: Weak<Frozen>,
    ids: Arc<std::sync::Mutex<IdSet>>,
}

/// Kept by the driver while Lane owns the witness.
pub struct Release {
    pool: Scratch,
    ids: Weak<std::sync::Mutex<IdSet>>,
}

impl Release {
    /// Call immediately after accepting Boundary or End.
    pub fn clear(&self) {
        if let Some(ids) = self.ids.upgrade() {
            *ids.lock().unwrap() = IdSet::new(&self.pool);
        }
    }
}
impl Witness {
    /// Both halves of the driver share the same byte allowances.
    pub fn new(cut: &Arc<Frozen>, pool: &Scratch) -> (Self, Release) {
        let ids = Arc::new(std::sync::Mutex::new(IdSet::new(pool)));
        (
            Self {
                cut: Arc::downgrade(cut),
                ids: ids.clone(),
            },
            Release {
                pool: pool.clone(),
                ids: Arc::downgrade(&ids),
            },
        )
    }
}

fn abort(error: Error) -> Abort {
    match error {
        Error::Limit => Abort::Limit,
        Error::Invalid => Abort::Protocol,
        Error::Reset => Abort::Reset,
        _ => Abort::Store,
    }
}
impl deve_protocol::sync::Scratch for Witness {
    fn inferred(&self, g: u8, d: [u8; 32]) -> Result<u64, Abort> {
        self.cut
            .upgrade()
            .ok_or(Abort::Reset)?
            .infer(g, d, &mut self.ids.lock().unwrap())
            .map_err(abort)
    }
    fn insert(&mut self, _plan: Option<u64>, id: OpId) -> Result<(), Abort> {
        self.ids
            .lock()
            .unwrap()
            .insert(id)
            .map_err(abort)?
            .then_some(())
            .ok_or(Abort::Protocol)
    }
}

#[cfg(test)]
mod lanes;

impl Spill for Files {
    fn open(&self) -> Result<Box<dyn Tape>, Error> {
        let (path, tape) = self.create()?;
        fs::remove_file(path)?;
        Ok(Box::new(tape))
    }
}

struct Checked {
    file: File,
    tag: [u8; 32],
    next: usize,
}
impl Checked {
    fn hash(&self, i: usize, b: &Block) -> [u8; 32] {
        Sha256::new()
            .chain_update(self.tag)
            .chain_update(i.to_be_bytes())
            .chain_update(b)
            .finalize()
            .into()
    }
}
impl Tape for Checked {
    fn append(&mut self, b: &Block) -> Result<(), Error> {
        let mut buf = [0; 104];
        buf[..72].copy_from_slice(b);
        buf[72..].copy_from_slice(&self.hash(self.next, b));
        if self.file.write(&buf)? != buf.len() {
            return Err(io::Error::from(io::ErrorKind::WriteZero).into());
        }
        self.next += 1;
        Ok(())
    }
    fn read(&self, i: usize) -> Result<Block, Error> {
        if i >= self.next {
            return Err(Error::Invalid);
        }
        let mut buf = [0; 104];
        if self.file.read_at(&mut buf, 32 + 104 * i as u64)? != buf.len() {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
        }
        let b = buf[..72].try_into().unwrap();
        if self.hash(i, &b) != buf[72..] {
            return Err(io::Error::from(io::ErrorKind::InvalidData).into());
        }
        Ok(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_create() {
        use std::io::BufRead;
        use std::process::{Command, Stdio};
        const VAR: &str = "DEVE_SYNC_TEST_CREATE";
        if let Some(p) = std::env::var_os(VAR) {
            let files = Files::sweep(Path::new(&p)).unwrap();
            let _open = files.create().unwrap();
            println!("created");
            io::stdout().flush().unwrap();
            let _ = io::stdin().read(&mut [0]);
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("private");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "host::sync::scratch::tests::interrupted_create",
                "--nocapture",
            ])
            .env(VAR, &path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let ready = io::BufReader::new(child.stdout.take().unwrap())
            .lines()
            .take(12)
            .any(|s| s.unwrap().ends_with("created"));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(ready);
        assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
        Files::sweep(&path).unwrap();
        assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    }
    #[test]
    fn private_sweep_and_corruption() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("runs");
        let files = Files::sweep(&dir).unwrap();
        let (name, mut t) = files.create().unwrap();
        assert_eq!(name.metadata().unwrap().mode() & 0o777, 0o600);
        t.append(&[1; 72]).unwrap();
        assert_eq!(t.read(0).unwrap(), [1; 72]);
        t.file.write_at(&[2], 33).unwrap();
        assert!(t.read(0).is_err());
        t.file.set_len(40).unwrap();
        assert!(t.read(0).is_err());
        drop(t);
        let other = dir.join(format!("{PREFIX}{:032x}", 1));
        fs::write(&other, b"foreign").unwrap();
        let link = dir.join(format!("{PREFIX}{:032x}", 2));
        std::os::unix::fs::symlink(&other, &link).unwrap();
        Files::sweep(&dir).unwrap();
        assert!(!name.exists() && link.is_symlink());
        assert_eq!(fs::read(&other).unwrap(), b"foreign");
        let _open = files.open().unwrap();
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    }
}
