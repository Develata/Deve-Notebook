//! Check the parts table of a copy, independently of the original generator.
//! The driver checks the reported counts and root against its expected state.
//! A missing row, an extra row, or a value with even a single wrong byte fails.
#![forbid(unsafe_code)]
use redb::{Builder, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
const DATA: TableDefinition<u64, &[u8]> = TableDefinition::new("parts");
fn expected(plan: u8, i: u64, unit: &[u8]) -> Vec<u8> {
    if i == 80 {
        return if plan == b'C' {
            vec![32, 33, 34, 35, 36]
        } else {
            vec![34, 35, 36]
        };
    }
    if i == 81 {
        return if plan == b'A' {
            vec![11, 3, 7]
        } else {
            vec![12, 1, 7]
        };
    }
    let original = i >= 64;
    let pos = if original { 8 + i - 64 } else { i };
    let op = if original || ((pos == 8 || pos == 9) && plan != b'C') {
        34
    } else {
        1 + (pos as u8) / 2
    };
    let mut row = Vec::with_capacity(unit.len() + 11);
    row.extend_from_slice(&[original as u8, 23, 17, 1, op, 13, 22]);
    row.extend_from_slice(&(((pos % 2) * 98304) as u32).to_le_bytes());
    row.extend_from_slice(unit);
    row[11] = (33 + pos) as u8;
    row
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let sz: Vec<u64> = args[1].split('-').map(|x| x.parse().unwrap()).collect();
    assert_eq!(sz.len(), 3);
    assert_eq!(sz[0], 62);
    let plan = args[2].as_bytes()[0];
    assert!(matches!(plan, b'A' | b'B' | b'C'));
    if plan == b'A' {
        assert_eq!(sz[2], 0);
    }
    let db = Builder::new().set_cache_size(8 << 20).open("audit.redb")?;
    let txn = db.begin_read()?;
    let t = txn.open_table(DATA)?;
    let unit = "a甲🦀".repeat(32768);
    let mut n = 0;
    let mut verify = |slot: u64, p: u8, i: u64| -> Result<(), Box<dyn std::error::Error>> {
        let bytes = t.get(slot)?.ok_or("missing row")?;
        if bytes.value() != expected(p, i, unit.as_bytes()) {
            return Err(format!("mismatch at {slot}").into());
        }
        n += 1;
        Ok(())
    };
    for i in 0..64 {
        if i != 8 && i != 9 {
            verify(i, b'D', i)?;
        }
    }
    if sz[1] > 0 {
        assert!(sz[1] == 34 || sz[1] == 66);
        for i in 0..sz[1] - 2 {
            verify(100 + i, b'A', i)?;
        }
        for i in [80, 81] {
            verify(100 + i, b'A', i)?;
        }
    }
    let total = if plan == b'C' { 66 } else { 64 };
    assert!(sz[2] <= total || sz[2] == total + 2);
    for i in 0..sz[2].min(total) {
        verify(200 + i, plan, i)?;
    }
    if sz[2] == total + 2 {
        for i in [80, 81] {
            verify(200 + i, plan, i)?;
        }
    }
    assert_eq!(n, t.len()?);
    assert_eq!(n, sz.iter().sum::<u64>());
    print!("{n}");
    Ok(())
}
