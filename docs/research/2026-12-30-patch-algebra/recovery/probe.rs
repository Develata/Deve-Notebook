//! Bounded recovery experiment. Only used inside the isolated container.
#![forbid(unsafe_code)]
mod backend;
mod cost;
mod model;

use backend::{TRACE, Traced, WATCH, gate};
use model::{COMPLETE, OLD_KEY, PAGES, WINDOW, events, page, seen, visible};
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
const DATA: TableDefinition<u64, &[u8]> = TableDefinition::new("generations");
const LIVE: TableDefinition<&str, &str> = TableDefinition::new("manifest");
const SOURCE: &str = "source.redb";
const DB: &str = "receiver.redb";
const PENDING: &str = "branch-b/delete0+undo-K";
const DRAFT: &str = "未发送的草稿";
const PRIOR: &str = "Q9-accepted-at-1";
const USED: [&str; 4] = ["", "seed", "cut-from-1", "return-from-2"];
const REPLIES: [&str; 4] = ["", "seed", "cut-2", "recovered-3"];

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

fn writer(db: &Database) -> R<WriteTransaction> {
    let mut t = db.begin_write()?;
    t.set_durability(Durability::Immediate)?;
    Ok(t)
}

fn id(g: u64, i: u64) -> u64 {
    assert!(i <= PAGES);
    g * 100 + i
}

fn row(r: &ReadTransaction, g: u64, i: u64) -> R<Vec<u8>> {
    Ok(r.open_table(DATA)?
        .get(id(g, i))?
        .ok_or("missing page")?
        .value()
        .to_vec())
}

fn meta(r: &ReadTransaction, k: &str) -> R<String> {
    Ok(r.open_table(LIVE)?
        .get(k)?
        .ok_or("missing fact")?
        .value()
        .to_owned())
}

fn seed(source: bool) -> R {
    let db = open(if source { SOURCE } else { DB }, true)?;
    let tx = writer(&db)?;
    let g = u64::from(!source);
    {
        let mut table = tx.open_table(DATA)?;
        for i in 0..PAGES {
            table.insert(id(g, i), page(i).as_slice())?;
        }
        let mut proof = if source {
            COMPLETE.to_vec()
        } else {
            events(g).to_vec()
        };
        if source {
            proof.extend_from_slice(&WINDOW);
        } else {
            proof.push(seen(&WINDOW));
        }
        table.insert(id(g, PAGES), proof.as_slice())?;
    }
    {
        let mut m = tx.open_table(LIVE)?;
        for (k, v) in [
            ("head", "1"),
            ("append", "0"),
            ("draft", DRAFT),
            ("prior", PRIOR),
            ("pending", "none"),
            ("unrelated", "waiting"),
        ] {
            m.insert(k, v)?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn compact(ops: &[u8]) -> Vec<u8> {
    let mut s = visible(1, &ops[..4]);
    s.push(OLD_KEY);
    s.extend_from_slice(&ops[4..5]);
    s
}

fn transfer_header(from: &ReadTransaction, g: u64) -> R<Vec<u8>> {
    if g == 2 {
        let old = row(from, 1, PAGES)?;
        let mut reduced = compact(&old);
        reduced.push(*old.last().unwrap());
        Ok(reduced)
    } else {
        let full = row(from, 0, PAGES)?;
        let mut copy = full[..COMPLETE.len()].to_vec();
        copy.push(seen(&full[COMPLETE.len()..]));
        Ok(copy)
    }
}

// An initial read can go stale while the page is in flight. Decide again
// under the write lock. This fixture reserves one generation per transfer.
fn put(db: &Database, g: u64, i: u64, packet: &[u8], trace: bool) -> R<&'static str> {
    let tx = writer(db)?;
    let head = tx
        .open_table(LIVE)?
        .get("head")?
        .unwrap()
        .value()
        .parse::<u64>()?;
    if head + 1 != g {
        return Ok("stale-generation");
    }
    {
        let mut table = tx.open_table(DATA)?;
        let pos = id(g, i);
        if let Some(entry) = table.get(pos)? {
            return Ok(if entry.value() == packet {
                "duplicate"
            } else {
                "page-conflict"
            });
        }
        table.insert(pos, packet)?;
    }
    if trace {
        transaction(tx)?;
    } else {
        tx.commit()?;
    }
    Ok("stored")
}

// The page identity includes its physical generation. Generation 3
// reuses the logical base of 1 but is never stored under key 1.
fn stage(db: &Database, g: u64, mode: &str) -> R {
    let current = db.begin_read()?;
    let head = meta(&current, "head")?.parse::<u64>()?;
    if head >= g {
        println!("already");
        return Ok(());
    }
    assert_eq!(head + 1, g);
    let source;
    let from = if g == 3 {
        source = open(SOURCE, false)?;
        source.begin_read()?
    } else {
        db.begin_read()?
    };
    let pages = current.open_table(DATA)?;
    let mut count = 0;
    let mut sent = 0;
    for n in 0..=PAGES {
        // A permutation, with the facts arriving before most of the body.
        let i = (n * 17 + PAGES) % (PAGES + 1);
        if mode == "hole" && i == 23 {
            continue;
        }
        let pos = id(g, i);
        if pages.get(pos)?.is_some() && mode != "repeat" {
            continue;
        }
        let packet = if i == PAGES {
            transfer_header(&from, g)?
        } else {
            row(&from, if g == 2 { 1 } else { 0 }, i)?
        };
        gate(&format!("before-{i}"));
        match put(db, g, i, &packet, mode == "trace")? {
            "stored" => (),
            "duplicate" => continue,
            reason => {
                println!("{reason}");
                return Ok(());
            }
        }
        count += 1;
        sent += packet.len();
        gate(&format!("page-{i}"));
    }
    println!("transferred {count} {sent}");
    Ok(())
}

fn change(db: &Database, action: &str) -> R {
    let t = writer(db)?;
    {
        let mut m = t.open_table(LIVE)?;
        match action {
            "append" => {
                m.insert("append", "1")?;
                m.insert("local8", "!/8/0/1")?;
            }
            "offer" => {
                assert_eq!(m.get("head")?.unwrap().value(), "2");
                m.insert("pending", PENDING)?;
            }
            _ => unreachable!(),
        }
    }
    t.commit()?;
    Ok(())
}

// Only the writer linearises final checks and the pointer change. Reads
// see one root. The "append" row is an independently admitted suffix.
fn publish(db: &Database, g: u64, expect: &str, mode: &str) -> R {
    let t = writer(db)?;
    let old = db.begin_read()?;
    let head = meta(&old, "head")?.parse::<u64>()?;
    let request = format!("request{g}");
    let reply = format!("reply{g}");
    let input = if mode == "conflict" {
        "altered"
    } else {
        USED[g as usize]
    };
    if let Some(prior) = old.open_table(LIVE)?.get(request.as_str())? {
        if prior.value() != input {
            println!("conflict");
        } else {
            println!("reply {}", meta(&old, &reply)?);
        }
        return Ok(());
    }
    if head + 1 != g || meta(&old, "append")? != expect {
        println!("stale");
        return Ok(());
    }
    let pending = meta(&old, "pending")?;
    if (g == 3 && pending != PENDING) || (g == 2 && pending != "none") {
        println!("wait-input");
        return Ok(());
    }
    let pages = old.open_table(DATA)?;
    for i in 0..PAGES {
        let Some(next) = pages.get(id(g, i))? else {
            println!("wait-page");
            return Ok(());
        };
        // In this workload the entire common suffix should be unchanged.
        if pages.get(id(head, i))?.unwrap().value() != next.value() {
            println!("bad-page");
            return Ok(());
        }
    }
    let Some(h) = pages.get(id(g, PAGES))? else {
        println!("wait-proof");
        return Ok(());
    };
    let proof = h.value();
    let prior = row(&old, head, PAGES)?;
    let valid = if g == 2 {
        proof.len() == 5 && proof[..4] == compact(&prior) && proof.last() == prior.last()
    } else {
        proof.len() == 8
            && &proof[..7] == COMPLETE
            && compact(proof) == prior[..4]
            && proof.last() == prior.last()
    };
    if !valid {
        println!("bad-proof");
        return Ok(());
    }
    gate("validated");
    let receipt = REPLIES[g as usize];
    if mode == "early" {
        println!("reply {receipt}");
        gate("early");
    }
    {
        let mut m = t.open_table(LIVE)?;
        m.insert("head", g.to_string().as_str())?;
        gate("pointer");
        if g == 3 {
            m.insert("pending", "none")?;
        }
        m.insert(request.as_str(), input)?;
        m.insert(reply.as_str(), receipt)?;
        gate("receipt");
    }
    transaction(t)?;
    assert_eq!(meta(&old, "head")?, head.to_string());
    assert_eq!(meta(&old, "pending")?, pending);
    assert!(old.open_table(LIVE)?.get(reply.as_str())?.is_none());
    println!("reply {receipt}");
    gate("ack");
    Ok(())
}

fn transaction(t: WriteTransaction) -> R {
    gate("committing");
    TRACE.store(WATCH.load(Relaxed), Relaxed);
    t.commit()?;
    TRACE.store(false, Relaxed);
    gate("committed");
    Ok(())
}

// One small slice per commit. A delayed job must never match an active
// physical generation by its (possibly identical) logical start alone.
fn collect(db: &Database, g: u64, limit: u64) -> R {
    let t = writer(db)?;
    if t.open_table(LIVE)?
        .get("head")?
        .unwrap()
        .value()
        .parse::<u64>()?
        <= g
    {
        println!("protected");
        return Ok(());
    }
    let mut n = 0;
    {
        let mut table = t.open_table(DATA)?;
        for i in 0..=PAGES {
            if table.remove(id(g, i))?.is_some() {
                n += 1;
            }
            if n == limit {
                break;
            }
        }
    }
    gate("slice");
    transaction(t)?;
    println!("collected {n}");
    Ok(())
}

fn inspect(db: &Database, dump: bool) -> R {
    let r = db.begin_read()?;
    let g = meta(&r, "head")?.parse::<u64>()?;
    let pages = r.open_table(DATA)?;
    let mut output = io::BufWriter::new(io::stdout().lock());
    for i in 0..PAGES {
        let data = pages.get(id(g, i))?.ok_or("hole in published body")?;
        if data.value() != page(i) {
            return Err("mixed body".into());
        }
        if dump {
            output.write_all(data.value())?;
        }
    }
    if dump {
        output.flush()?;
        return Ok(());
    }
    let header = row(&r, g, PAGES)?;
    let (bits, ops) = header.split_last().unwrap();
    if ops != events(g) || *bits != seen(&WINDOW) {
        return Err("mixed facts".into());
    }
    let mut counts = [0; 4];
    for item in pages.iter()? {
        let (k, _) = item?;
        counts[(k.value() / 100) as usize] += 1;
    }
    for item in r.open_table(LIVE)?.iter()? {
        let (k, v) = item?;
        writeln!(output, "{} {}", k.value(), v.value())?;
    }
    writeln!(output, "counts {}-{}-{}", counts[1], counts[2], counts[3])?;
    writeln!(output, "review {}", model::decisions(*bits))?;
    writeln!(output, "title {}", model::identities(g, ops))?;
    Ok(())
}

// Mutants are applied only to independent, disposable test fixtures.
fn break_row(db: &Database, g: u64, mode: &str) -> R {
    let i = match mode {
        "proof" | "key" | "missing" => PAGES,
        _ => 13,
    };
    let r = db.begin_read()?;
    let mut data = row(&r, g, i)?;
    match mode {
        "author" => data[1] ^= 1,
        "offset" => data[3] ^= 1,
        "content" => data[21] ^= 1,
        "proof" => *data.last_mut().unwrap() ^= 1,
        "key" => data[2] ^= 1,
        "swap" => data = row(&r, g, i + 1)?,
        "missing" | "aba" => (),
        "split" => {
            let tx = writer(db)?;
            tx.open_table(LIVE)?
                .insert("head", g.to_string().as_str())?;
            tx.commit()?;
            return Ok(());
        }
        _ => unreachable!(),
    }
    let tx = writer(db)?;
    if matches!(mode, "missing" | "aba") {
        tx.open_table(DATA)?.remove(id(g, i))?;
    } else {
        tx.open_table(DATA)?.insert(id(g, i), data.as_slice())?;
    }
    tx.commit()?;
    Ok(())
}

fn main() -> R {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let cmd = args[0].as_str();
    if cmd == "cost" {
        return cost::run(args[1].parse()?, &args[2]);
    }
    if cmd == "seed" {
        seed(true)?;
        return seed(false);
    }
    let db = open(DB, false)?;
    let g = || args[1].parse::<u64>().unwrap();
    WATCH.store(std::env::var_os("INTERRUPT").is_some(), Relaxed);
    match cmd {
        "stage" => stage(&db, g(), &args[2]),
        "packet" => {
            let mut packet = page(13);
            if args[2] == "altered" {
                packet[1] ^= 1;
            }
            println!("{}", put(&db, g(), 13, &packet, false)?);
            Ok(())
        }
        "local" => {
            let r = db.begin_read()?;
            if meta(&r, "head")? == "2" {
                let short = row(&r, 2, PAGES)?;
                // Operation 6 has only 3 as its parent, not the start
                // head 4. Operation 7 names the retained key of 4.
                assert_eq!(short[2], OLD_KEY);
                println!(
                    "{}",
                    if std::path::Path::new(SOURCE).exists() {
                        "need-history"
                    } else {
                        "HistoryDeletedHere"
                    }
                );
            } else {
                println!("supported");
            }
            Ok(())
        }
        "offer" | "append" => change(&db, cmd),
        "publish" => publish(&db, g(), &args[2], &args[3]),
        "collect" => collect(&db, g(), args[2].parse()?),
        "inspect" | "dump" => inspect(&db, cmd == "dump"),
        "mutate" => break_row(&db, g(), &args[2]),
        _ => unreachable!(),
    }
}
