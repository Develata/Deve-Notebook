//! P2a open-path probe for redb 5.0.0 (S1 section 1). Evidence, not repository tooling.
use redb::{
    Builder, Database, ReadableDatabase, ReadableTable, TableDefinition, backends::FileBackend,
};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader};
use std::os::unix::io::AsRawFd;
use std::process::{Command, Stdio};

const T: TableDefinition<u64, &str> = TableDefinition::new("t");

#[derive(Debug)]
enum Probe {
    Free,
    Held,        // a conflicting lock is held elsewhere
    Unsupported, // neither OFD byte-range nor flock supported
    Other(String),
}

/// Probe with the kind of lock redb takes: an exclusive F_OFD_SETLK over [0, EOF) on this very
/// description, released at once. Falls back to flock(LOCK_EX|LOCK_NB) as redb does on EINVAL/ENOTSUP.
fn probe(f: &File) -> Probe {
    unsafe {
        let mut l: libc::flock = std::mem::zeroed();
        l.l_type = libc::F_WRLCK as _;
        l.l_whence = libc::SEEK_SET as _;
        l.l_start = 0;
        l.l_len = 0;
        if libc::fcntl(f.as_raw_fd(), libc::F_OFD_SETLK, &mut l) == 0 {
            l.l_type = libc::F_UNLCK as _;
            if libc::fcntl(f.as_raw_fd(), libc::F_OFD_SETLK, &mut l) != 0 {
                return Probe::Other(format!("unlock: {}", std::io::Error::last_os_error()));
            }
            return Probe::Free;
        }
        let e = std::io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EAGAIN) | Some(libc::EACCES) => Probe::Held,
            Some(libc::EINVAL) | Some(libc::ENOTSUP) | Some(libc::EOPNOTSUPP) => {
                match f.try_lock() {
                    Ok(()) => {
                        let _ = f.unlock();
                        Probe::Free
                    }
                    Err(std::fs::TryLockError::WouldBlock) => Probe::Held,
                    Err(std::fs::TryLockError::Error(e2))
                        if e2.kind() == std::io::ErrorKind::Unsupported =>
                    {
                        Probe::Unsupported
                    }
                    Err(std::fs::TryLockError::Error(e2)) => Probe::Other(format!("flock: {e2}")),
                }
            }
            _ => Probe::Other(format!("{e}")),
        }
    }
}

fn rw(p: &str) -> File {
    OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(false)
        .open(p)
        .unwrap()
}

fn open_via_backend(f: File) -> Result<Database, redb::DatabaseError> {
    Builder::new().create_with_backend(FileBackend::new(f))
}

fn read_back(db: &Database) -> Option<String> {
    let r = db.begin_read().unwrap();
    let t = r.open_table(T).ok()?;
    t.get(7).unwrap().map(|v| v.value().to_string())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a[1].as_str() {
        "hold" => {
            // child: open with Database::create and hold until killed
            let db = Database::create(&a[2]).unwrap();
            println!("ready");
            let _keep = db;
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        "holdbackend" => {
            let db = open_via_backend(rw(&a[2])).unwrap();
            println!("ready");
            let _keep = db;
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        "a" => check_a(&a[2]),
        "b" => check_b(&a[2]),
        "c" => check_c(&a[2], &a[0]),
        "d" => check_d(&a[2]),
        "flockchild" => {
            // holds a plain flock on the file
            let f = rw(&a[2]);
            f.lock().unwrap();
            println!("ready");
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        "ofdchild" => {
            let f = rw(&a[2]);
            unsafe {
                let mut l: libc::flock = std::mem::zeroed();
                l.l_type = libc::F_WRLCK as _;
                l.l_whence = libc::SEEK_SET as _;
                assert_eq!(libc::fcntl(f.as_raw_fd(), libc::F_OFD_SETLK, &mut l), 0);
            }
            println!("ready");
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        _ => panic!(),
    }
}

fn check_a(p: &str) {
    {
        let db = Database::create(p).unwrap();
        let w = db.begin_write().unwrap();
        w.open_table(T).unwrap().insert(7, "seven").unwrap();
        w.commit().unwrap();
        db.close().unwrap();
    }
    let len0 = std::fs::metadata(p).unwrap().len();
    let before = std::fs::read(p).unwrap();
    let db = open_via_backend(rw(p)).unwrap();
    println!(
        "a1 reopen via create_with_backend: Ok; read back t[7] = {:?}",
        read_back(&db)
    );
    db.close().unwrap();
    let after = std::fs::read(p).unwrap();
    println!(
        "a1 len before/after = {}/{}; first 64 bytes equal = {}; whole-file differs bytes = {}",
        len0,
        after.len(),
        before[..64] == after[..64],
        before
            .iter()
            .zip(after.iter())
            .filter(|(x, y)| x != y)
            .count()
    );
    // a2: caller holds the lock kind (OFD wrlck) on the SAME description, then hands it to redb
    let f = rw(p);
    println!("a2 probe on f -> {:?}", probe(&f));
    unsafe {
        let mut l: libc::flock = std::mem::zeroed();
        l.l_type = libc::F_WRLCK as _;
        l.l_whence = libc::SEEK_SET as _;
        assert_eq!(libc::fcntl(f.as_raw_fd(), libc::F_OFD_SETLK, &mut l), 0);
    }
    let r = open_via_backend(f);
    println!(
        "a2 caller HOLDS OFD wrlck [0,EOF) on same description, then redb: {}",
        match &r {
            Ok(d) => format!("Ok, t[7]={:?}", read_back(d)),
            Err(e) => format!("Err({e:?})"),
        }
    );
    drop(r);
    // a3: caller holds OFD lock on a DIFFERENT description (second open) in the same process
    let g = rw(p);
    unsafe {
        let mut l: libc::flock = std::mem::zeroed();
        l.l_type = libc::F_WRLCK as _;
        l.l_whence = libc::SEEK_SET as _;
        assert_eq!(libc::fcntl(g.as_raw_fd(), libc::F_OFD_SETLK, &mut l), 0);
    }
    let r = open_via_backend(rw(p));
    println!(
        "a3 other description in same process holds OFD wrlck, then redb: {}",
        match &r {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        }
    );
    drop(r);
    drop(g);
    // a4: same-process second Database on same path
    let d1 = open_via_backend(rw(p)).unwrap();
    let r2 = open_via_backend(rw(p));
    println!(
        "a4 two Databases in one process, second: {}",
        match &r2 {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        }
    );
    let r3 = Database::open(p);
    println!(
        "a4 Database::open while d1 open: {}",
        match &r3 {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        }
    );
    drop(r2);
    drop(r3);
    drop(d1);
    // a5: probe-release-then-redb on the same description
    let f = rw(p);
    println!("a5 probe -> {:?}", probe(&f));
    let r = open_via_backend(f);
    println!(
        "a5 after probe-release, redb on same description: {}",
        match &r {
            Ok(d) => format!("Ok, t[7]={:?}", read_back(d)),
            Err(e) => format!("Err({e:?})"),
        }
    );
    // a6: while redb holds it, probe from a new description of the same process
    let g = rw(p);
    println!(
        "a6 probe on a second description while redb holds it (same process): {:?}",
        probe(&g)
    );
    drop(r);
    println!("a6 probe after redb dropped: {:?}", probe(&g));
}

fn check_b(p: &str) {
    // which syscalls: verified by reading source; here show conflict structure empirically.
    Database::create(p).unwrap().close().unwrap();
    let me = std::env::args().next().unwrap();
    // flock held by another process: does probe see it? does redb refuse?
    let mut c = Command::new(&me)
        .args(["flockchild", p])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    BufReader::new(c.stdout.take().unwrap()).lines().next();
    let f = rw(p);
    println!(
        "b1 other process holds flock(LOCK_EX): probe (OFD [0,EOF)) -> {:?}",
        probe(&f)
    );
    let r = open_via_backend(rw(p));
    println!(
        "b1 redb open -> {}",
        match &r {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        }
    );
    drop(r);
    c.kill().unwrap();
    c.wait().unwrap();
    // OFD lock held by another process: redb refuses; flock-only probe?
    let mut c = Command::new(&me)
        .args(["ofdchild", p])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    BufReader::new(c.stdout.take().unwrap()).lines().next();
    println!("b2 other process holds OFD wrlck: probe -> {:?}", probe(&f));
    println!(
        "b2 flock-only probe (try_lock) -> {:?}",
        f.try_lock().map(|_| {
            let _ = f.unlock();
        })
    );
    let r = open_via_backend(rw(p));
    println!(
        "b2 redb open -> {}",
        match &r {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        }
    );
    c.kill().unwrap();
    c.wait().unwrap();
    // redb in another process holds; a flock-only probe sees?
    let mut c = Command::new(&me)
        .args(["holdbackend", p])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    BufReader::new(c.stdout.take().unwrap()).lines().next();
    println!("b3 redb in other process: OFD probe -> {:?}", probe(&f));
    println!(
        "b3 flock-only probe -> {:?}",
        match f.try_lock() {
            Ok(()) => {
                let _ = f.unlock();
                "acquired (does NOT see redb)".to_string()
            }
            Err(e) => format!("{e:?}"),
        }
    );
    c.kill().unwrap();
    c.wait().unwrap();
    println!("b4 after holder killed: probe -> {:?}", probe(&f));
    // read-only probe on a file opened without write permission?
    let ro = OpenOptions::new().read(true).open(p).unwrap();
    println!("b5 probe on a read-only description: {:?}", probe(&ro));
}

fn check_c(p: &str, me: &str) {
    Database::create(p).unwrap().close().unwrap();
    let mut c = Command::new(me)
        .args(["hold", p])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    BufReader::new(c.stdout.take().unwrap()).lines().next();
    let f = rw(p);
    println!("c1 probe while child holds -> {:?}", probe(&f));
    let r = open_via_backend(f);
    println!(
        "c1 create_with_backend while child holds -> {}",
        match &r {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?}) / Display: {e}"),
        }
    );
    let r = Database::create(p);
    println!(
        "c2 Database::create while child holds -> {}",
        match &r {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        }
    );
    let r = Database::open(p);
    println!(
        "c2 Database::open while child holds -> {}",
        match &r {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        }
    );
    println!(
        "c3 file len after refused opens = {}",
        std::fs::metadata(p).unwrap().len()
    );
    c.kill().unwrap();
    c.wait().unwrap();
    let f = rw(p);
    println!("c4 after SIGKILL of holder: probe -> {:?}", probe(&f));
    let r = open_via_backend(f);
    println!(
        "c4 create_with_backend after kill -> {}",
        match &r {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        }
    );
}

fn check_d(p: &str) {
    File::create(p).unwrap();
    println!("d0 len before = {}", std::fs::metadata(p).unwrap().len());
    let f = rw(p);
    println!(
        "d0 probe on zero-byte file -> {:?}; len after probe = {}",
        probe(&f),
        std::fs::metadata(p).unwrap().len()
    );
    let r = open_via_backend(f);
    println!(
        "d1 create_with_backend on zero-byte file -> {}",
        match &r {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        }
    );
    let len = std::fs::metadata(p).unwrap().len();
    let head = std::fs::read(p).unwrap();
    println!(
        "d1 len after = {len}; magic = {:?}",
        String::from_utf8_lossy(&head[..9.min(head.len())])
    );
    drop(r);
    // Database::open on a zero-byte file (not allowed to initialize)
    let q = format!("{p}.2");
    File::create(&q).unwrap();
    let r = Database::open(&q);
    println!(
        "d2 Database::open on zero-byte file -> {}; len after = {}",
        match &r {
            Ok(_) => "Ok".into(),
            Err(e) => format!("Err({e:?})"),
        },
        std::fs::metadata(&q).unwrap().len()
    );
    // host-side refusal: metadata len == 0 on the opened description
    let f = rw(&q);
    println!(
        "d3 host check f.metadata().len()==0 on the open description: {}",
        f.metadata().unwrap().len() == 0
    );
}
