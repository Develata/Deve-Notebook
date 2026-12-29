//! Fixed plans only. No wire encoding or authenticated transport.
#![forbid(unsafe_code)]
mod backend;
mod fixture;

use backend::{TRACE, Traced, WATCH, gate};
use fixture::{N, PROOF, Plan, SEEN};
use redb::{
    Builder, Database, Durability, ReadTransaction, ReadableDatabase, ReadableTable,
    TableDefinition, WriteTransaction, backends::FileBackend,
};
use std::{
    fs::OpenOptions,
    io::{self, Write},
    sync::atomic::Ordering::Relaxed,
};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
const DATA: TableDefinition<u64, &[u8]> = TableDefinition::new("parts");
const LIVE: TableDefinition<&str, &str> = TableDefinition::new("root");
const DB: &str = "receiver.redb";
const INPUT: &str = "D35/undo35/restore-at-12";
const REPLY: &str = "v2/restored/review-needs-ADOPT";

fn open(path: &str, new: bool) -> R<Database> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(new)
        .open(path)?;
    Ok(Builder::new()
        .set_cache_size(8 << 20)
        .create_with_backend(Traced(FileBackend::new(f)))?)
}
fn write(db: &Database) -> R<WriteTransaction> {
    let mut t = db.begin_write()?;
    t.set_durability(Durability::Immediate)?;
    Ok(t)
}
fn finish(t: WriteTransaction) -> R {
    gate("committing");
    TRACE.store(WATCH.load(Relaxed), Relaxed);
    t.commit()?;
    TRACE.store(false, Relaxed);
    gate("committed");
    Ok(())
}
fn read(r: &ReadTransaction, k: &str) -> R<String> {
    Ok(r.open_table(LIVE)?
        .get(k)?
        .ok_or("missing meta")?
        .value()
        .to_owned())
}
fn base(p: Plan) -> u64 {
    if p == Plan::First { 100 } else { 200 }
}
fn seed(second: Plan) -> R {
    assert_ne!(second, Plan::First);
    for p in [Plan::First, second] {
        let donor = open(p.name(), true)?;
        let t = write(&donor)?;
        let mut rows = t.open_table(DATA)?;
        for i in 0..p.length() {
            rows.insert(i, p.payload(i).as_slice())?;
        }
        rows.insert(PROOF, p.proof())?;
        rows.insert(SEEN, p.evidence())?;
        drop(rows);
        t.commit()?;
    }
    let db = open(DB, true)?;
    let t = write(&db)?;
    let mut rows = t.open_table(DATA)?;
    // Already admitted D35 has no middle. The old snapshot cannot
    // determine which old insertion owned those two chunks.
    for i in 0..N {
        if !(8..10).contains(&i) {
            rows.insert(i, Plan::Same.payload(i).as_slice())?;
        }
    }
    drop(rows);
    let mut root = t.open_table(LIVE)?;
    for (k, v) in [
        ("active", "D35"),
        ("attempt", "A"),
        ("pending", INPUT),
        ("draft", "草稿"),
        ("old-request", "v0"),
        ("append", "none"),
    ] {
        root.insert(k, v)?;
    }
    drop(root);
    t.commit()?;
    Ok(())
}

fn switch(db: &Database, p: Plan) -> R {
    assert_ne!(p, Plan::First);
    let t = write(db)?;
    let r = db.begin_read()?;
    let old = read(&r, "attempt")?;
    if old != "A" {
        println!(
            "{}",
            if old == p.name() {
                "pinned"
            } else {
                "conflict"
            }
        );
        return Ok(());
    }
    assert_eq!(read(&r, "active")?, "D35");
    t.open_table(LIVE)?.insert("attempt", p.name())?;
    gate("new-plan");
    finish(t)?;
    assert_eq!(read(&r, "attempt")?, "A");
    println!("pinned");
    gate("ack");
    Ok(())
}

fn stage(db: &Database, p: Plan, lo: u64, hi: u64, mode: &str) -> R {
    assert!(lo < hi && hi <= p.length());
    // Even when every row is already present, a retired attempt has
    // no valid reply. Recheck in each write transaction below.
    {
        let r = db.begin_read()?;
        if read(&r, "attempt")? != p.name() || read(&r, "active")? != "D35" {
            println!("stale");
            return Ok(());
        }
    }
    let width = if p == Plan::First { 4 } else { 3 };
    let mut reused = 0;
    let mut fetched = 0;
    let mut durable = 0;
    let mut pages = 0;
    let donor = open(p.name(), false)?;
    let origin = donor.begin_read()?.open_table(DATA)?;
    for first in (lo..hi).step_by(width) {
        let end = (first + width as u64).min(hi);
        let mut packet = Vec::new();
        let prev = db.begin_read()?.open_table(DATA)?;
        for i in first..end {
            let want = p.payload(i);
            if let Some(existing) = prev.get(base(p) + i)? {
                if existing.value() != want {
                    println!("poisoned");
                    return Ok(());
                }
                durable += 1;
                continue;
            }
            // Only the *new* plan can authorize adoption of cached bytes.
            // Never count an old network response as a new response.
            if p != Plan::First
                && i < N
                && mode != "cold"
                && let Some(cache) = prev.get(100 + i)?
                && cache.value() == want
            {
                packet.push((i, cache.value().to_vec()));
                reused += 1;
                continue;
            }
            if mode == "cache" {
                continue;
            }
            let bytes = origin.get(i)?.ok_or("unavailable")?;
            if bytes.value() != want {
                println!("invalid-source");
                return Ok(());
            }
            packet.push((i, bytes.value().to_vec()));
            fetched += 1;
        }
        if packet.is_empty() {
            continue;
        }
        let t = write(db)?;
        let r = db.begin_read()?;
        if read(&r, "attempt")? != p.name() || read(&r, "active")? != "D35" {
            println!("stale");
            return Ok(());
        }
        let mut dest = t.open_table(DATA)?;
        for (i, b) in packet {
            let slot = base(p) + i;
            if let Some(already) = dest.get(slot)? {
                if already.value() != b {
                    println!("conflict");
                    return Ok(());
                }
            } else {
                dest.insert(slot, b.as_slice())?;
            }
        }
        drop(dest);
        t.commit()?;
        pages += 1;
        gate(&format!("group-{first}"));
    }
    println!("transfer {reused} {fetched} {durable} {pages}");
    Ok(())
}

fn facts(db: &Database, p: Plan, mode: &str) -> R {
    let donor = open(p.name(), false)?;
    let source = donor.begin_read()?.open_table(DATA)?;
    let t = write(db)?;
    let r = db.begin_read()?;
    if read(&r, "attempt")? != p.name() || read(&r, "active")? != "D35" {
        println!("stale");
        return Ok(());
    }
    let mut rows = t.open_table(DATA)?;
    for (i, want) in [(PROOF, p.proof()), (SEEN, p.evidence())] {
        if (mode == "no-seen" && i == SEEN) || (mode == "no-proof" && i == PROOF) {
            continue;
        }
        let data = source.get(i)?.ok_or("no support")?;
        if data.value() != want {
            println!("bad-facts");
            return Ok(());
        }
        let slot = base(p) + i;
        if let Some(prior) = rows.get(slot)? {
            if prior.value() != data.value() {
                println!("conflict");
                return Ok(());
            }
        } else {
            rows.insert(slot, data.value())?;
        }
    }
    drop(rows);
    t.commit()?;
    println!("recorded");
    Ok(())
}

fn publish(db: &Database, expected: &str, mode: &str) -> R {
    let t = write(db)?;
    let r = db.begin_read()?;
    let m = r.open_table(LIVE)?;
    let input = if mode == "conflict" {
        "different"
    } else {
        INPUT
    };
    if let Some(old) = m.get("request")? {
        if old.value() == input {
            println!("reply {}", read(&r, "result")?);
        } else {
            println!("conflict");
        }
        return Ok(());
    }
    let p = Plan::parse(&read(&r, "attempt")?);
    if read(&r, "active")? != "D35"
        || read(&r, "pending")? != input
        || read(&r, "append")? != expected
    {
        println!("stale-root");
        return Ok(());
    }
    let rows = r.open_table(DATA)?;
    for i in 0..p.length() {
        let Some(b) = rows.get(base(p) + i)? else {
            println!("missing-data");
            return Ok(());
        };
        if b.value() != p.payload(i) {
            println!("wrong-data");
            return Ok(());
        }
        if i < N && !(8..10).contains(&i) && b.value() != rows.get(i)?.unwrap().value() {
            println!("mismatch-D35");
            return Ok(());
        }
    }
    let Some(ops) = rows.get(base(p) + PROOF)? else {
        println!("missing-proof");
        return Ok(());
    };
    if ops.value() != p.proof() {
        println!("wrong-proof");
        return Ok(());
    }
    let Some(w) = rows.get(base(p) + SEEN)? else {
        println!("missing-window");
        return Ok(());
    };
    if w.value().first() != Some(&12) {
        println!("different-window");
        return Ok(());
    }
    // Visible just at j iff j has u and v but not h. This query needs the
    // negative answer at 12, not an OR over everything received so far.
    if w.value() != p.evidence() || w.value().get(1) == Some(&3) {
        println!("wrong-window");
        return Ok(());
    }
    gate("checked");
    let mut live = t.open_table(LIVE)?;
    live.insert("active", p.name())?;
    gate("root");
    live.insert("pending", "none")?;
    live.insert("request", input)?;
    live.insert("result", REPLY)?;
    live.insert("review", "12/requires-ADOPT")?;
    drop(live);
    gate("receipt");
    finish(t)?;
    assert_eq!(read(&r, "active")?, "D35");
    assert!(m.get("request")?.is_none());
    println!("reply {REPLY}");
    gate("ack");
    Ok(())
}

fn inspect(db: &Database, dump: bool) -> R {
    let r = db.begin_read()?;
    let active = read(&r, "active")?;
    let rows = r.open_table(DATA)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    for i in 0..N {
        let mid = (8..10).contains(&i);
        let slot = match active.as_str() {
            "D35" if mid => continue,
            "D35" => i,
            "B" => 200 + i,
            "C" if mid => 200 + N + i - 8,
            "C" => 200 + i,
            _ => return Err("unexpected root".into()),
        };
        let b = rows.get(slot)?.ok_or("hole")?;
        let expected = if slot >= 200 + N {
            Plan::Earlier.payload(slot - 200)
        } else {
            Plan::Same.payload(i)
        };
        if b.value() != expected {
            return Err("mixed version".into());
        }
        if dump {
            out.write_all(&b.value()[1..])?;
        }
    }
    if dump {
        if read(&r, "append")? == "!" {
            out.write_all(b"!")?;
        }
        out.flush()?;
        return Ok(());
    }
    let mut count = [0; 3];
    for row in rows.iter()? {
        count[(row?.0.value() / 100) as usize] += 1;
    }
    writeln!(out, "rows {}-{}-{}", count[0], count[1], count[2])?;
    for entry in r.open_table(LIVE)?.iter()? {
        let (k, v) = entry?;
        writeln!(out, "{} {}", k.value(), v.value())?;
    }
    Ok(())
}

// Deliberately corrupt only private test copies so that the final checks
// have to reject invalid input even if prefiltering was bypassed.
fn mutate(db: &Database, kind: &str) -> R {
    let t = write(db)?;
    let r = db.begin_read()?;
    let rows = r.open_table(DATA)?;
    let (idx, mut data) = match kind {
        "window" => (200 + SEEN, Plan::First.evidence().to_vec()),
        "suffix" => (200 + PROOF, Plan::First.proof().to_vec()),
        "origin" => (208, Plan::First.payload(8)),
        "role" => (200 + N, Plan::First.payload(8)),
        "bit" => (200 + SEEN, vec![12, 3, 7]),
        "local" => (2, Plan::First.payload(2)),
        "cache" => (104, Plan::First.payload(4)),
        "append" => {
            t.open_table(LIVE)?.insert("append", "!")?;
            t.commit()?;
            return Ok(());
        }
        "purge" => {
            assert_ne!(read(&r, "attempt")?, "A");
            let mut table = t.open_table(DATA)?;
            for i in 100..200 {
                table.remove(i)?;
            }
            drop(table);
            t.commit()?;
            return Ok(());
        }
        "short" => (200 + SEEN, Vec::new()),
        _ => (202, rows.get(202)?.unwrap().value().to_vec()),
    };
    match kind {
        "author" => data[5] ^= 1,
        "offset" => data[7] ^= 1,
        "repo" => data[1] ^= 1,
        "rules" => data[3] ^= 1,
        "doc" => data[2] ^= 1,
        "grant" => data[6] ^= 1,
        "cache" | "local" | "value" => data[19] ^= 1,
        "origin" | "role" | "window" | "suffix" | "bit" | "short" => (),
        _ => unreachable!(),
    }
    t.open_table(DATA)?.insert(idx, data.as_slice())?;
    t.commit()?;
    Ok(())
}

fn main() -> R {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let plan = || Plan::parse(&args[1]);
    let cmd = args[0].as_str();
    if cmd == "seed" {
        return seed(plan());
    }
    let db = open(DB, false)?;
    WATCH.store(std::env::var_os("INTERRUPT").is_some(), Relaxed);
    match cmd {
        "inspect" | "dump" => inspect(&db, cmd == "dump"),
        "switch" => switch(&db, plan()),
        "stage" => stage(&db, plan(), args[2].parse()?, args[3].parse()?, &args[4]),
        "facts" => facts(&db, plan(), &args[2]),
        "publish" => publish(&db, &args[1], &args[2]),
        "edit" => mutate(&db, &args[1]),
        _ => unreachable!(),
    }
}
