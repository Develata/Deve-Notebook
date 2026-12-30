//! Unix backing for comparison runs. Only the tiny create/unlink interval
//! can leave a name. Never reopen a tape to read data.
use deve_core::sync::{Block, Error, Spill, Tape};
use deve_ledger::store::Store;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const PREFIX: &str = ".deve-compare-";

/// A private directory chosen by the store owner, swept before admitting peers.
#[derive(Clone)]
pub struct Files(Arc<Directory>);
struct Directory {
    path: PathBuf,
    floor: u64,
    device: u64,
    growth: Arc<AtomicU64>,
}
pub(super) type Mounts = BTreeMap<u64, Weak<AtomicU64>>;
struct Growth<'a>(&'a AtomicU64);
impl Drop for Growth<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}
impl Directory {
    // Claim before checking. Each later writer sees either the completed
    // growth or an outstanding block. No lock spans a file operation.
    #[allow(unsafe_code)]
    fn growing(&self, file: &File) -> io::Result<Growth<'_>> {
        use std::os::fd::AsRawFd;
        let blocks = self.growth.fetch_add(1, Ordering::AcqRel) + 1;
        let guard = Growth(&self.growth);
        if self.floor != 0 {
            let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
            // SAFETY: the fd is borrowed and success initializes stats.
            let stats = unsafe {
                if libc::fstatvfs(file.as_raw_fd(), stats.as_mut_ptr()) != 0 {
                    return Err(io::Error::last_os_error());
                }
                stats.assume_init()
            };
            #[allow(clippy::unnecessary_cast)]
            let block = stats.f_frsize as u64;
            #[allow(clippy::unnecessary_cast)]
            let free = (stats.f_bavail as u64).saturating_mul(block);
            if free
                .checked_sub(block.max(4096).saturating_mul(blocks))
                .is_none_or(|n| n < self.floor)
            {
                return Err(io::ErrorKind::StorageFull.into());
            }
        }
        Ok(guard)
    }
}
impl Files {
    pub(super) fn join(&mut self, mounts: &mut Mounts) {
        let dir = Arc::get_mut(&mut self.0).expect("first attachment");
        mounts.retain(|_, weak| weak.strong_count() > 0);
        if let Some(counter) = mounts.get(&dir.device).and_then(Weak::upgrade) {
            dir.growth = counter;
        } else {
            mounts.insert(dir.device, Arc::downgrade(&dir.growth));
        }
    }
    /// The caller holds the corresponding open store's exclusive lock.
    /// Report the retained count or reason for disabling sync to the host log.
    pub fn prepare(
        _owner: &Store,
        path: &Path,
        floor: u64,
        log: impl FnOnce(io::Result<usize>),
    ) -> Option<Self> {
        let mut retained = 0;
        match Self::prepare_directory(path, floor, |n| retained = n) {
            Ok(files) => {
                log(Ok(retained));
                Some(files)
            }
            Err(e) => {
                log(Err(e));
                None
            }
        }
    }

    #[cfg(test)]
    fn sweep(path: &Path) -> io::Result<Self> {
        Self::prepare_directory(path, 0, |_| {})
    }
    fn prepare_directory(path: &Path, floor: u64, report: impl FnOnce(usize)) -> io::Result<Self> {
        match fs::DirBuilder::new().mode(0o700).create(path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            result => result?,
        }
        let meta = path.symlink_metadata()?;
        if !meta.is_dir()
            || meta.uid() != deve_local::key_file::uid()
            || meta.mode() & 0o7777 != 0o700
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut retained = 0;
        for entry in fs::read_dir(path)? {
            if !entry.is_ok_and(|entry| Self::remove_stale(entry, meta.uid()).unwrap_or(false)) {
                retained += 1;
            }
        }
        report(retained);
        Ok(Self(Arc::new(Directory {
            path: path.to_owned(),
            floor,
            device: meta.dev(),
            growth: Default::default(),
        })))
    }

    fn remove_stale(entry: fs::DirEntry, uid: u32) -> io::Result<bool> {
        let name = entry.file_name();
        let Some(token) = name.to_str().and_then(|s| s.strip_prefix(PREFIX)) else {
            return Ok(false);
        };
        if token.len() != 32
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
            || !entry.file_type()?.is_file()
        {
            return Ok(false);
        }
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(entry.path())?;
        let info = file.metadata()?;
        if !info.is_file()
            || info.uid() != uid
            || info.nlink() != 1
            || info.mode() & 0o7777 != 0o600
        {
            return Ok(false);
        }
        // A kill can precede the marker. A partial or foreign marker stays.
        if info.len() != 0 {
            let mut tag = [0; 32];
            file.read_exact(&mut tag)?;
            if tag != token.as_bytes() {
                return Ok(false);
            }
        }
        fs::remove_file(entry.path())?;
        Ok(true)
    }

    fn create(&self) -> io::Result<(PathBuf, Checked)> {
        let mut random = [0; 16];
        (deve_ledger::store::Options::default().entropy)(&mut random)?;
        let token = format!("{:032x}", u128::from_be_bytes(random));
        let path = self.0.path.join(format!("{PREFIX}{token}"));
        let folder = File::open(&self.0.path)?;
        let _guard = self.0.growing(&folder)?;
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
        Ok((
            path,
            Checked {
                file,
                tag,
                next: 0,
                dir: self.0.clone(),
            },
        ))
    }
}

use deve_core::sync::{Frozen, IdSet, Scratch};
use deve_model::{OpId, wire::sync::Abort};
use std::sync::{Arc, Weak};

/// One Lane's comparison, then its current plan. Does not pin the cut.
pub struct Witness {
    cut: Weak<Frozen>,
    pool: Scratch,
    plan: Option<u64>,
    ids: std::sync::Mutex<IdSet>,
}
impl Witness {
    pub(super) fn following(pool: &Scratch) -> Self {
        Self {
            cut: Weak::new(),
            pool: pool.clone(),
            plan: None,
            ids: std::sync::Mutex::new(IdSet::new(pool)),
        }
    }
    /// Share the follower's allowance with its comparison workers.
    pub fn new(cut: &Arc<Frozen>, pool: &Scratch) -> Self {
        Self {
            cut: Arc::downgrade(cut),
            pool: pool.clone(),
            plan: None,
            ids: std::sync::Mutex::new(IdSet::new(pool)),
        }
    }
}

fn abort(error: Error) -> Abort {
    match error {
        Error::Limit => Abort::Limit,
        Error::Invalid => Abort::Protocol,
        Error::Reset => Abort::Reset,
        Error::Store(_) => Abort::Store,
        Error::Io(_) => Abort::Reset,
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
    fn insert(&mut self, plan: Option<u64>, id: OpId) -> Result<(), Abort> {
        let ids = self.ids.get_mut().unwrap();
        if self.plan != plan {
            *ids = IdSet::new(&self.pool);
            self.plan = plan;
        }
        ids.insert(id)
            .map_err(abort)?
            .then_some(())
            .ok_or(Abort::Protocol)
    }
}

#[cfg(test)]
#[path = "../../../../../crates/deve-ledger/tests/common/mod.rs"]
mod common;
#[cfg(test)]
mod lanes;
#[cfg(test)]
#[path = "../../../../../crates/deve-ledger/tests/support/mod.rs"]
pub(in crate::host) mod support;

fn storage(e: io::Error) -> Error {
    match e.kind() {
        io::ErrorKind::StorageFull
        | io::ErrorKind::QuotaExceeded
        | io::ErrorKind::FileTooLarge
        | io::ErrorKind::OutOfMemory
        | io::ErrorKind::WriteZero => Error::Limit,
        _ => Error::Reset,
    }
}

impl Spill for Files {
    fn open(&self) -> Result<Box<dyn Tape>, Error> {
        let (path, tape) = self.create().map_err(storage)?;
        fs::remove_file(path).map_err(storage)?;
        Ok(Box::new(tape))
    }
}

struct Checked {
    dir: Arc<Directory>,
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
// A single protocol page can merge many older runs.
fn block_turn() {
    thread_local! { static BLOCKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
    let next = (BLOCKS.get() + 1) % 256;
    BLOCKS.set(next);
    if next == 0 {
        std::thread::yield_now();
    }
}
impl Tape for Checked {
    fn append(&mut self, b: &Block) -> Result<(), Error> {
        block_turn();
        let mut buf = [0; 104];
        buf[..72].copy_from_slice(b);
        buf[72..].copy_from_slice(&self.hash(self.next, b));
        let start = 32 + 104 * self.next;
        let _guard = if start / 4096 != (start + 103) / 4096 || start.is_multiple_of(4096) {
            Some(self.dir.growing(&self.file).map_err(storage)?)
        } else {
            None
        };
        if self.file.write(&buf).map_err(storage)? != buf.len() {
            return Err(Error::Limit);
        }
        self.next += 1;
        Ok(())
    }
    fn read(&self, i: usize) -> Result<Block, Error> {
        block_turn();
        if i >= self.next {
            return Err(Error::Reset);
        }
        let mut buf = [0; 104];
        if self
            .file
            .read_at(&mut buf, 32 + 104 * i as u64)
            .map_err(storage)?
            != buf.len()
        {
            return Err(Error::Reset);
        }
        let b = buf[..72].try_into().unwrap();
        if self.hash(i, &b) != buf[72..] {
            return Err(Error::Reset);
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

#[cfg(test)]
mod sharing {
    use super::*;
    #[test]
    fn one_floor_per_file_system_even_after_unwind() {
        let root = tempfile::tempdir().unwrap();
        let mut mounts = Mounts::new();
        let mut a = Files::sweep(&root.path().join("a")).unwrap();
        let mut b = Files::sweep(&root.path().join("b")).unwrap();
        let mut other = Files::sweep(&root.path().join("other")).unwrap();
        Arc::get_mut(&mut other.0).unwrap().device ^= 1;
        for files in [&mut a, &mut b, &mut other] {
            files.join(&mut mounts)
        }
        let file = File::open(root.path()).unwrap();
        let first = a.0.growing(&file).unwrap();
        assert!(
            std::panic::catch_unwind(|| {
                let _second = b.0.growing(&file).unwrap();
                assert_eq!(b.0.growth.load(Ordering::Acquire), 2);
                panic!("interrupted write")
            })
            .is_err()
        );
        assert_eq!(b.0.growth.load(Ordering::Acquire), 1);
        assert_eq!(other.0.growth.load(Ordering::Acquire), 0);
        drop(first);
        assert_eq!(b.0.growth.load(Ordering::Acquire), 0);
        assert!(b.open().is_ok());
    }
    #[test]
    fn second_follower_never_sweeps() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("runs");
        let files = Files::sweep(&dir).unwrap();
        let (name, _creating) = files.create().unwrap();
        let memory = deve_core::sync::MemoryShare::new(0);
        let first = memory.follower(4096, files.clone());
        let second = memory.follower(4096, files.clone());
        let mut a = IdSet::new(&first);
        let mut b = IdSet::new(&second);
        assert!(a.insert(OpId([1; 32])).unwrap());
        assert!(b.insert(OpId([1; 32])).unwrap());
        assert!(!a.insert(OpId([1; 32])).unwrap());
        assert_eq!(first.usage().1, 4096);
        assert_eq!(second.usage().1, 4096);
        assert!(name.exists());
    }

    #[test]
    fn floor_stops_creation() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("runs");
        let files = Files::prepare_directory(&dir, u64::MAX, |_| {}).unwrap();
        assert!(matches!(files.open(), Err(Error::Limit)));
        assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
    }

    #[test]
    fn private_directory_and_unclaimed_entries() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("runs");
        let files = Files::sweep(&dir).unwrap();
        let alias = root.path().join("alias");
        symlink(&dir, &alias).unwrap();
        assert!(Files::sweep(&alias).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o750)).unwrap();
        assert!(Files::sweep(&dir).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let (wrong, _) = files.create().unwrap();
        fs::write(&wrong, [b'x'; 32]).unwrap();
        let (linked, _) = files.create().unwrap();
        fs::hard_link(&linked, root.path().join("hard")).unwrap();
        let (mode, _) = files.create().unwrap();
        fs::set_permissions(&mode, fs::Permissions::from_mode(0o640)).unwrap();
        let (unreadable, _) = files.create().unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        let (link, _) = files.create().unwrap();
        let outside = root.path().join("foreign");
        fs::rename(&link, &outside).unwrap();
        symlink(&outside, &link).unwrap();
        let mut count = 0;
        Files::prepare_directory(&dir, 0, |n| count = n).unwrap();
        assert_eq!(count, 5);
        for p in [wrong, linked, mode, unreadable, link] {
            assert!(p.exists())
        }
    }
    #[test]
    fn empty_private_file_is_swept() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("runs");
        let files = Files::sweep(&dir).unwrap();
        let (name, t) = files.create().unwrap();
        t.file.set_len(0).unwrap();
        drop(t);
        Files::sweep(&dir).unwrap();
        assert!(!name.exists());
    }
    /// One place, every other block that could lie there.
    #[test]
    fn blocks_of_others() {
        let root = tempfile::tempdir().unwrap();
        let files = Files::sweep(&root.path().join("runs")).unwrap();
        let mut a = files.create().unwrap().1;
        let mut b = files.create().unwrap().1;
        for i in 0..4u8 {
            a.append(&[i; 72]).unwrap();
            b.append(&[i; 72]).unwrap();
        }
        let raw = |t: &Checked, i: u64| {
            let mut r = [0; 104];
            t.file.read_at(&mut r, 32 + 104 * i).unwrap();
            r
        };
        let good = raw(&a, 1);
        // The same bytes at the same place of another run.
        a.file.write_at(&raw(&b, 1), 32 + 104).unwrap();
        assert!(a.read(1).is_err(), "other run");
        // Another block of the same run.
        a.file.write_at(&raw(&a, 2), 32 + 104).unwrap();
        assert!(a.read(1).is_err(), "other place");
        a.file.write_at(&good, 32 + 104).unwrap();
        assert_eq!(a.read(1).unwrap(), [1; 72]);
        // Every single byte.
        for at in 0..104u64 {
            let mut x = good;
            x[at as usize] ^= 1;
            a.file.write_at(&x, 32 + 104).unwrap();
            assert!(a.read(1).is_err(), "byte {at}");
        }
        a.file.write_at(&good, 32 + 104).unwrap();
        // Longer: the end is what was written, not what the file has.
        let mut extra = good;
        extra[72..].copy_from_slice(&a.hash(4, &[1; 72]));
        a.file.write_at(&extra, 32 + 4 * 104).unwrap();
        assert!(a.read(4).is_err());
        // A short read can leave a zero which happens to match the digest.
        let mut block = [0; 72];
        for n in 0..65536u32 {
            block[..4].copy_from_slice(&n.to_be_bytes());
            if a.hash(4, &block)[31] == 0 {
                break;
            }
        }
        assert_eq!(a.hash(4, &block)[31], 0);
        a.append(&block).unwrap();
        a.file.set_len(32 + 5 * 104 - 1).unwrap();
        assert!(matches!(a.read(4), Err(Error::Reset)));
        for cut in [32 + 104, 32 + 104 * 2 - 1, 0] {
            a.file.set_len(cut).unwrap();
            assert!(a.read(1).is_err());
        }
    }

    #[test]
    #[allow(unsafe_code)]
    fn short_write_is_limit() {
        const VAR: &str = "DEVE_TEST_SHORT_SPILL";
        if std::env::var_os(VAR).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "host::sync::scratch::sharing::short_write_is_limit",
                    "--test-threads=1",
                ])
                .env(VAR, "1")
                .output()
                .unwrap();
            assert!(status.status.success(), "{status:?}");
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let files = Files::sweep(&root.path().join("runs")).unwrap();
        let mut tape = files.open().unwrap();
        // SAFETY: lower only the isolated child's file limit.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            let limit = libc::rlimit {
                rlim_cur: 64,
                rlim_max: 64,
            };
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
        assert!(matches!(tape.append(&[1; 72]), Err(Error::Limit)));
        assert!(matches!(tape.read(0), Err(Error::Reset)));
        assert_eq!(
            abort(storage(io::Error::from_raw_os_error(libc::ENOSPC))),
            Abort::Limit
        );
    }
    #[test]
    fn damage_restarts_only_comparison() {
        let root = tempfile::tempdir().unwrap();
        let files = Files::sweep(&root.path().join("runs")).unwrap();
        let (_, mut t) = files.create().unwrap();
        t.append(&[1; 72]).unwrap();
        t.file.set_len(36).unwrap();
        assert_eq!(abort(t.read(0).unwrap_err()), Abort::Reset);
    }
}
