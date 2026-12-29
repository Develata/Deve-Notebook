//! Cost of exact answers for a known disjoint union of chains.
//! Physical index from an opaque boundary ID to its chain and rank is
//! charged to both threshold layouts. The character dictionary is shared.
use super::{R, writer};
use redb::{Builder, ReadableDatabase, ReadableTable, TableDefinition};
use std::{fs, os::unix::fs::MetadataExt, time::Instant};

const N: usize = 4096;
const CHARS: usize = 2048;
const INDEX: TableDefinition<&[u8], &[u8]> = TableDefinition::new("boundary");
const CUTS: TableDefinition<u32, &[u8]> = TableDefinition::new("first");

fn name(i: usize) -> [u8; 32] {
    let mut k = [0; 32];
    // Merely a fixed-size injective label. No signatures in this test.
    k[..4].copy_from_slice(&(((4051 * i + 173) % N) as u32).to_be_bytes());
    k
}

fn first(chain: usize, c: usize, depth: usize) -> usize {
    // depth stands for "never", 0 for "already on the first boundary".
    (137 * c + 71 * chain + 17 * c * chain + 31) % (depth + 1)
}

fn encode(bits: usize, mut value: impl FnMut(usize) -> usize) -> Vec<u8> {
    let mut out = vec![0; CHARS * bits / 8];
    for c in 0..CHARS {
        let x = value(c);
        assert!(x < 1 << bits);
        for b in 0..bits {
            let offset = c * bits + b;
            out[offset / 8] |= (((x >> b) & 1) as u8) << (offset % 8);
        }
    }
    out
}

fn decode(data: &[u8], c: usize, bits: usize) -> usize {
    let offset = c * bits;
    let i = offset / 8;
    let mut bytes = [0; 4];
    let n = (data.len() - i).min(4);
    bytes[..n].copy_from_slice(&data[i..i + n]);
    ((u32::from_le_bytes(bytes) as usize) >> (offset % 8)) & ((1 << bits) - 1)
}

pub fn run(width: usize, layout: &str) -> R {
    assert!(width > 0 && N.is_multiple_of(width));
    let depth = N / width;
    let bits = match layout {
        "dense" => 1,
        "rank16" => 16,
        "packed" => depth.ilog2() as usize + 1,
        _ => unreachable!(),
    };
    let ranked = layout != "dense";
    let path = "cost.redb";
    assert!(!std::path::Path::new(path).exists());
    let open = || Builder::new().set_cache_size(8 << 20).create(path);
    let start = Instant::now();
    let db = open()?;
    let tx = writer(&db)?;
    let mut logical = 0;
    {
        let mut index = tx.open_table(INDEX)?;
        for i in 0..N {
            let value = if ranked {
                (i as u32).to_le_bytes().to_vec()
            } else {
                encode(1, |c| usize::from(first(i / depth, c, depth) <= i % depth))
            };
            logical += 32 + value.len();
            assert!(
                index
                    .insert(name(i).as_slice(), value.as_slice())?
                    .is_none()
            );
        }
        if ranked {
            let mut cuts = tx.open_table(CUTS)?;
            for k in 0..width {
                let row = encode(bits, |c| first(k, c, depth));
                logical += 4 + row.len();
                cuts.insert(k as u32, row.as_slice())?;
            }
        }
    }
    tx.commit()?;
    drop(db);
    let write = start.elapsed().as_micros();
    let file = fs::metadata(path)?;
    let db = open()?;
    let snapshot = db.begin_read()?;
    let index = snapshot.open_table(INDEX)?;
    let cuts = if ranked {
        Some(snapshot.open_table(CUTS)?)
    } else {
        None
    };
    let read = Instant::now();
    let mut yes = 0;
    for x in 0..N {
        let i = (x * 97) % N;
        let r = index.get(name(i).as_slice())?.unwrap();
        let packed;
        let data = if let Some(table) = &cuts {
            let ordinal = u32::from_le_bytes(r.value().try_into()?) as usize;
            assert_eq!(ordinal, i);
            packed = table.get((ordinal / depth) as u32)?.unwrap();
            packed.value()
        } else {
            r.value()
        };
        for c in 0..CHARS {
            let v = decode(data, c, bits);
            assert!(v <= depth);
            let seen = if ranked { v <= i % depth } else { v == 1 };
            assert_eq!(seen, first(i / depth, c, depth) <= i % depth);
            yes += usize::from(seen);
        }
    }
    let verify = read.elapsed().as_micros();
    let status = fs::read_to_string("/proc/self/status")?;
    let hwm = status.lines().find(|s| s.starts_with("VmHWM:")).unwrap();
    let rss = hwm.split_whitespace().nth(1).unwrap().parse::<u64>()? * 1024;
    println!(
        "cost,{width},{layout},{depth},{bits},{logical},{},{},{write},{verify},{rss},{yes}",
        file.len(),
        file.blocks() * 512
    );
    Ok(())
}
