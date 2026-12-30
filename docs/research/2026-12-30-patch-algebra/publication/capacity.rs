//! Storage cost of three encodings of the same atomic timeline.
//! A fixture contains one eight-slot base, then whole-group cancellations.
//! All layouts keep every slot and the original grouping. No cryptography.
use super::{R, writer};
use redb::ReadableDatabase;
use redb::{Builder, ReadableTable, ReadableTableMetadata, TableDefinition};
use std::{fs, hint::black_box, os::unix::fs::MetadataExt, time::Instant};

const HISTORY: TableDefinition<u64, &[u8]> = TableDefinition::new("history");
const WIDTH: u64 = 8;
const HEADER: usize = 160;
const SLOT: usize = 40;
const BATCH: u64 = 128;
const CACHE: usize = 8 << 20;

// (header bytes, first slot, number of slots). A normalized header has
// its own row and the same group ID as its eight separately keyed slots.
fn shape(layout: &str, r: u64) -> (usize, u64, u64) {
    match layout {
        "packed" => (HEADER, 0, WIDTH),
        "normalized" if r == 0 => (HEADER, 0, 0),
        "normalized" => (0, r - 1, 1),
        "repeated" => (HEADER, r, 1),
        _ => panic!("unknown layout"),
    }
}

fn event(group: u64, (header, start, width): (usize, u64, u64)) -> Vec<u8> {
    let mut bytes = vec![0u8; header + SLOT * width as usize];
    // Fixed-width opaque placeholders for identities and envelope fields.
    // First group inserts, second undoes, each later group cancels the previous.
    if header != 0 {
        bytes[..8].copy_from_slice(&group.to_le_bytes());
        bytes[8] = group.min(2) as u8;
        bytes[9] = WIDTH as u8;
        bytes[10..header].fill((group % 251) as u8);
    }
    for i in 0..width {
        let p = header + i as usize * SLOT;
        let addr = group.saturating_sub(1) * WIDTH + start + i;
        bytes[p..p + 8].copy_from_slice(&addr.to_le_bytes());
        bytes[p + 8..p + SLOT].fill((start + i) as u8);
    }
    bytes
}

fn metric() -> R {
    let status = fs::read_to_string("/proc/self/status")?;
    let peak = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    let kib = peak.split_whitespace().nth(1).unwrap().parse::<u64>()?;
    println!("rss_bytes={}", kib * 1024);
    Ok(())
}

fn history(layout: &str, n: u64) -> R {
    assert!(n >= BATCH && n.is_multiple_of(BATCH));
    let rows = match layout {
        "packed" => 1,
        "normalized" => WIDTH + 1,
        "repeated" => WIDTH,
        _ => panic!("layout"),
    };
    let open = || Builder::new().set_cache_size(CACHE).create("cost.redb");
    let db = open()?;
    let mut latencies = Vec::new();
    let load = Instant::now();
    for start in (0..n).step_by(BATCH as usize) {
        let begin = Instant::now();
        let tx = writer(&db)?;
        {
            let mut t = tx.open_table(HISTORY)?;
            for g in start..start + BATCH {
                for r in 0..rows {
                    let body = event(g, shape(layout, r));
                    assert!(t.insert(g * rows + r, body.as_slice())?.is_none());
                }
            }
        }
        tx.commit()?;
        latencies.push(begin.elapsed().as_micros());
    }
    drop(db);
    let write = load.elapsed().as_millis();
    let file = fs::metadata("cost.redb")?;
    let file_bytes = file.len();
    let allocated = file.blocks() * 512;
    latencies.sort_unstable();
    let percentile = |p: usize| latencies[(latencies.len() * p).div_ceil(100) - 1];
    let read = Instant::now();
    let db = open()?;
    let t = db.begin_read()?.open_table(HISTORY)?;
    assert_eq!(t.len()?, n * rows);
    let mut active = [true; WIDTH as usize];
    let mut seen = 0;
    let (mut slots, mut bytes) = (0, 0);
    for row in t.iter()?.rev() {
        let (key, body) = row?;
        let k = n * rows - 1 - seen;
        assert_eq!(key.value(), k);
        let g = k / rows;
        let (header, start, width) = shape(layout, k % rows);
        let b = body.value();
        assert_eq!(b, event(g, (header, start, width)));
        bytes += b.len() as u64;
        for i in 0..width {
            slots += 1;
            let p = header + i as usize * SLOT;
            let address = u64::from_le_bytes(b[p..p + 8].try_into()?);
            assert_eq!(address, g.saturating_sub(1) * WIDTH + start + i);
            let a = &mut active[(address % WIDTH) as usize];
            assert_eq!(*a, (n - g) % 2 == 1);
            if g > 0 {
                *a = !*a;
            }
        }
        seen += 1;
    }
    assert_eq!(seen, n * rows);
    assert_eq!(active, [n % 2 == 1; WIDTH as usize]);
    assert_eq!(slots, n * WIDTH);
    let copies = if layout == "repeated" { WIDTH } else { 1 };
    let logical = n * (copies * HEADER as u64 + WIDTH * SLOT as u64);
    assert_eq!(logical, bytes);
    println!(
        "layout={layout} groups={n} rows={seen} slots={slots} body_bytes={logical} file_bytes={file_bytes} allocated={allocated} write_ms={write} batches={} p50_us={} p99_us={} verify_ms={}",
        latencies.len(),
        percentile(50),
        percentile(99),
        read.elapsed().as_millis()
    );
    metric()
}

// n concurrent receipts each release the same n pieces. The output order here
// is fixed by the two ordinal IDs. The consumer checks and discards each page.
fn links(n: u64) -> R {
    let begin = Instant::now();
    let mut page = Vec::with_capacity(256);
    let mut seen = 0u64;
    for p in 0..n {
        for r in 0..n {
            let mut row = [0u8; 64];
            row[..8].copy_from_slice(&p.to_le_bytes());
            row[32..40].copy_from_slice(&r.to_le_bytes());
            page.push(row);
            if page.len() == 256 || (p == n - 1 && r == n - 1) {
                for bytes in black_box(&page) {
                    assert_eq!(u64::from_le_bytes(bytes[..8].try_into()?), seen / n);
                    assert_eq!(u64::from_le_bytes(bytes[32..40].try_into()?), seen % n);
                    seen += 1;
                }
                page.clear();
            }
        }
    }
    assert_eq!(seen, n * n);
    println!(
        "links={seen} output_bytes={} page_bytes={} verify_ms={}",
        64 * seen,
        64 * page.capacity(),
        begin.elapsed().as_millis()
    );
    metric()
}

pub fn run(args: &[String]) -> R {
    let size = args[1].parse()?;
    if args[0] == "links" {
        links(size)
    } else {
        history(&args[0], size)
    }
}
