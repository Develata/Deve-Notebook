//! S1 probe (scratchpad, not repository code): redb 5.0.0 facts S1 relies on.
//!
//! - `savepoint`: ephemeral savepoint, write, restore, write a record, commit,
//!   reopen and read; and whether a second savepoint is refused after restore.
//! - `child <db> <quick>`: opens the db, commits one small Immediate txn with
//!   quick_repair = quick, prints "ready", then sleeps (to be SIGKILLed).
//! - `reopen <db>`: times Database::create on the db.
//! - `commits <db> <quick> <n>`: times n small Immediate commits.
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use std::io::Write;
use std::time::Instant;

const T: TableDefinition<u64, &[u8]> = TableDefinition::new("probe");
const REC: TableDefinition<u64, &[u8]> = TableDefinition::new("records");

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args[1].as_str() {
        "savepoint" => savepoint(&args[2]),
        "child" => child(&args[2], args[3] == "1"),
        "reopen" => {
            let t = Instant::now();
            let db = Database::create(&args[2]).unwrap();
            println!("reopen_ms {:.1}", t.elapsed().as_secs_f64() * 1e3);
            drop(db);
        }
        "commits" => commits(&args[2], args[3] == "1", args[4].parse().unwrap()),
        "trial" => trial(&args[2], args[3].as_str(), args[4].parse().unwrap()),
        _ => panic!("mode"),
    }
}

fn savepoint(path: &str) {
    let _ = std::fs::remove_file(path);
    let db = Database::create(path).unwrap();
    let mut tx = db.begin_write().unwrap();
    let sp = tx.ephemeral_savepoint().unwrap();
    {
        let mut t = tx.open_table(T).unwrap();
        t.insert(1, b"trial op".as_slice()).unwrap();
    }
    tx.restore_savepoint(&sp).unwrap();
    // A second savepoint after a restore: S1's one-request-per-transaction rule.
    match tx.ephemeral_savepoint() {
        Ok(_) => println!("second_savepoint_after_restore: allowed"),
        Err(e) => println!("second_savepoint_after_restore: refused ({e})"),
    }
    {
        let mut r = tx.open_table(REC).unwrap();
        r.insert(7, b"rejected record".as_slice()).unwrap();
    }
    tx.commit().unwrap();
    drop(db);
    let db = Database::create(path).unwrap();
    let rx = db.begin_read().unwrap();
    let trial = rx.open_table(T).map(|t| t.get(1).unwrap().is_some());
    let rec = rx.open_table(REC).unwrap();
    println!(
        "after_reopen: trial_row_present={:?} record_present={}",
        trial.ok(),
        rec.get(7).unwrap().is_some()
    );
}

fn child(path: &str, quick: bool) {
    let db = Database::create(path).unwrap();
    let mut tx = db.begin_write().unwrap();
    tx.set_quick_repair(quick);
    {
        let mut t = tx.open_table(T).unwrap();
        t.insert(u64::MAX, b"x".as_slice()).unwrap();
    }
    tx.commit().unwrap();
    println!("ready");
    std::io::stdout().flush().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(600));
}

/// `trial <db> <kept|restored> <n>`: a savepoint before a 300-byte write, then
/// either a commit (`kept`) or a restore and a 100-byte record (`restored`).
/// Each case is one Immediate transaction, quick_repair off.
fn trial(path: &str, mode: &str, n: u64) {
    let db = Database::create(path).unwrap();
    let mut ts = Vec::new();
    for i in 0..n {
        let t = Instant::now();
        let mut tx = db.begin_write().unwrap();
        let sp = tx.ephemeral_savepoint().unwrap();
        {
            let mut t = tx.open_table(T).unwrap();
            t.insert(i, [0u8; 300].as_slice()).unwrap();
        }
        if mode == "restored" {
            tx.restore_savepoint(&sp).unwrap();
            let mut r = tx.open_table(REC).unwrap();
            r.insert(i, [0u8; 100].as_slice()).unwrap();
        }
        drop(sp);
        tx.commit().unwrap();
        ts.push(t.elapsed().as_secs_f64() * 1e3);
    }
    ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p = |q: f64| ts[((ts.len() - 1) as f64 * q) as usize];
    println!(
        "trial {mode} n={n} p50_ms {:.2} p95_ms {:.2} max_ms {:.2}",
        p(0.5),
        p(0.95),
        ts[ts.len() - 1]
    );
}

fn commits(path: &str, quick: bool, n: u64) {
    let db = Database::create(path).unwrap();
    let mut ts = Vec::new();
    for i in 0..n {
        let t = Instant::now();
        let mut tx = db.begin_write().unwrap();
        tx.set_quick_repair(quick);
        {
            let mut t = tx.open_table(T).unwrap();
            t.insert(i, [0u8; 300].as_slice()).unwrap();
        }
        tx.commit().unwrap();
        ts.push(t.elapsed().as_secs_f64() * 1e3);
    }
    ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p = |q: f64| ts[((ts.len() - 1) as f64 * q) as usize];
    println!(
        "commits quick={quick} n={n} p50_ms {:.2} p95_ms {:.2} max_ms {:.2}",
        p(0.5),
        p(0.95),
        ts[ts.len() - 1]
    );
}
