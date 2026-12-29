//! Storage experiment only. Each row stands for a previously evaluated effect.
//! The parent kills a blocked child. No unwinding or clean shutdown on that path.
#![forbid(unsafe_code)]
mod capacity;
use redb::ReadableDatabase;
use redb::{
    BackendError, Builder, Database, Durability, ReadableTable, StorageBackend, TableDefinition,
    backends::FileBackend,
};
use std::{
    fs::OpenOptions,
    io::{self, Read, Write},
    ops::Bound,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
const LIVE: TableDefinition<&str, &str> = TableDefinition::new("published");
const BUFFER: TableDefinition<&str, &str> = TableDefinition::new("incoming");
// One actor, one request ID, full canonical input by value in this tiny fixture.
const REQUEST: &str = "P/42@v0:g[undo-a,undo-b,undo-move]";
const REPLY: &str = "P/42:v1:accepted";
const PARTS: [(&str, &str); 4] = [
    ("manifest", REQUEST),
    ("0", "undo-a"),
    ("1", "undo-b"),
    ("2", "undo-move"),
];
static WATCH: AtomicBool = AtomicBool::new(false);
static COMMIT: AtomicBool = AtomicBool::new(false);
static FAIL: OnceLock<String> = OnceLock::new();
static INJECTED: AtomicBool = AtomicBool::new(false);

fn boundary(label: &str) {
    if WATCH.load(Relaxed) {
        println!("at {label}");
        io::stdout().flush().unwrap();
        io::stdin().read_exact(&mut [0]).unwrap();
    }
}

// Same exclusive-writer backend as the ordinary store, without its damage checks.
#[derive(Debug)]
struct Traced(FileBackend);

fn io_boundary(label: String) -> Result<(), BackendError> {
    boundary(&label);
    if FAIL.get() == Some(&label) && !INJECTED.swap(true, Relaxed) {
        return Err(io::Error::other("injected IO error").into());
    }
    Ok(())
}

fn around(label: &str, f: impl FnOnce() -> Result<(), BackendError>) -> Result<(), BackendError> {
    let watch = COMMIT.load(Relaxed);
    if watch {
        io_boundary(format!("before-{label}"))?;
    }
    f()?;
    if watch {
        io_boundary(format!("after-{label}"))?;
    }
    Ok(())
}

impl StorageBackend for Traced {
    fn len(&self) -> Result<u64, BackendError> {
        self.0.len()
    }
    fn read(&self, off: u64, buf: &mut [u8]) -> Result<(), BackendError> {
        self.0.read(off, buf)
    }
    fn set_len(&self, n: u64) -> Result<(), BackendError> {
        around("resize", || self.0.set_len(n))
    }
    fn write(&self, off: u64, data: &[u8]) -> Result<(), BackendError> {
        around("write", || self.0.write(off, data))
    }
    fn sync_data(&self) -> Result<(), BackendError> {
        around("sync", || self.0.sync_data())
    }
    fn try_lock_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<bool, BackendError> {
        self.0.try_lock_range(a, b)
    }
    fn unlock_range(&self, a: Bound<u64>, b: Bound<u64>) -> Result<(), BackendError> {
        self.0.unlock_range(a, b)
    }
    fn close(&self) -> Result<(), BackendError> {
        self.0.close()
    }
}

fn writer(db: &Database) -> R<redb::WriteTransaction> {
    let mut tx = db.begin_write()?;
    tx.set_durability(Durability::Immediate)?;
    Ok(tx)
}

fn setup(db: &Database) -> R {
    let tx = writer(db)?;
    tx.open_table(BUFFER)?;
    {
        let mut live = tx.open_table(LIVE)?;
        for (k, v) in [
            ("a", "定理仍成立"),
            ("b", "证明见附录"),
            ("tree", "A-in-B"),
            ("review", "open"),
            ("head", "v0"),
            ("h0", "a,b,move"),
        ] {
            live.insert(k, v)?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn stage(db: &Database, slot: usize, bytes: &str) -> R<&'static str> {
    let tx = writer(db)?;
    {
        let mut table = tx.open_table(BUFFER)?;
        let (key, expected) = PARTS[slot];
        if bytes != expected {
            return Ok("mismatch");
        }
        if tx.open_table(LIVE)?.get("input")?.is_some() {
            return Ok("finished");
        }
        if let Some(known) = table.get(key)? {
            return Ok(if known.value() == bytes {
                "duplicate"
            } else {
                "mismatch"
            });
        }
        table.insert(key, bytes)?;
    }
    tx.commit()?;
    Ok("staged")
}

fn submit(db: &Database, req: &str, split: bool) -> R<String> {
    // Lookup and validation are under the same writer. An old success is still
    // retrievable when the current head and the receiver's buffer have changed.
    let mut tx = writer(db)?;
    {
        let live = tx.open_table(LIVE)?;
        if let Some(stored) = live.get("input")? {
            if stored.value() != req {
                return Ok("conflict".into());
            }
            return Ok(live.get("answer")?.unwrap().value().to_owned());
        }
        if live.get("head")?.unwrap().value() != "v0" {
            return Ok("stale".into());
        }
        let inbox = tx.open_table(BUFFER)?;
        for (k, v) in PARTS {
            let Some(row) = inbox.get(k)? else {
                return Ok("incomplete".into());
            };
            if row.value() != v {
                return Ok("mismatch".into());
            }
        }
        if req != REQUEST {
            return Ok("conflict".into());
        }
    }
    boundary("verified");
    tx.open_table(LIVE)?.insert("a", "定理成立")?;
    if split {
        // Deliberate defect, so the oracle must see a fractured version.
        tx.commit()?;
        tx = writer(db)?;
    }
    boundary("first-document");
    for (key, value) in [
        ("b", ""),
        ("tree", "roots"),
        ("h1", REQUEST),
        ("review", "resolved:g"),
        ("head", "v1"),
        ("input", req),
        ("answer", REPLY),
    ] {
        tx.open_table(LIVE)?.insert(key, value)?;
        boundary(key);
    }
    for (k, _) in PARTS {
        tx.open_table(BUFFER)?.remove(k)?;
    }
    boundary("before-commit");
    COMMIT.store(true, Relaxed);
    tx.commit()?;
    COMMIT.store(false, Relaxed);
    boundary("committed");
    Ok(REPLY.into())
}

fn main() -> R {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let action = args[0].as_str();
    if action == "capacity" {
        return capacity::run(&args[1..]);
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(action == "seed")
        .open("state.redb")?;
    let db = Builder::new()
        .set_cache_size(8 << 20)
        .create_with_backend(Traced(FileBackend::new(file)))?;
    match action {
        "seed" => setup(&db)?,
        "inspect" => {
            let snapshot = db.begin_read()?;
            for (name, tab) in [("live", LIVE), ("stage", BUFFER)] {
                for entry in snapshot.open_table(tab)?.iter()? {
                    let (key, value) = entry?;
                    println!("{} {}={}", name, key.value(), value.value());
                }
            }
        }
        "later" => {
            let tx = writer(&db)?;
            let mut live = tx.open_table(LIVE)?;
            live.insert("a", "后来的编辑")?;
            live.insert("h2", "later")?;
            live.insert("head", "v2")?;
            drop(live);
            tx.commit()?;
        }
        "watch" | "split" | "early" | "retry" | "fault" => {
            WATCH.store(matches!(action, "watch" | "early" | "split"), Relaxed);
            let old = db.begin_read()?;
            let live = old.open_table(LIVE)?;
            let first = live.get("head")?.unwrap().value().to_owned();
            if first == "v0" {
                for (i, label) in [
                    (0, "manifest"),
                    (3, "first-part"),
                    (1, "middle-part"),
                    (2, "last-part"),
                ] {
                    boundary(&format!("before-{label}"));
                    assert!(matches!(stage(&db, i, PARTS[i].1)?, "staged" | "duplicate"));
                    boundary(label);
                }
            }
            if action == "early" {
                println!("reply {REPLY}");
                boundary("ack");
            }
            if action == "fault" {
                FAIL.set(args[1].clone()).unwrap();
                let failure = submit(&db, REQUEST, false).unwrap_err();
                assert!(INJECTED.load(Relaxed));
                eprintln!("unknown: {failure}");
                std::process::exit(86);
            }
            let answer = submit(&db, REQUEST, action == "split")?;
            assert_eq!(live.get("head")?.unwrap().value(), first);
            assert_eq!(answer, REPLY);
            println!("reply {answer}");
            boundary("ack");
        }
        "submit" => println!("{}", submit(&db, REQUEST, false)?),
        "clash" => println!(
            "{}",
            submit(&db, "P/42@v0:g[undo-b,undo-a,undo-move]", false)?
        ),
        "part" => {
            let i = args[1].parse::<usize>()?;
            println!(
                "{}",
                stage(&db, i, if args.len() > 2 { "wrong" } else { PARTS[i].1 })?
            );
        }
        _ => panic!("unknown mode"),
    }
    Ok(())
}
