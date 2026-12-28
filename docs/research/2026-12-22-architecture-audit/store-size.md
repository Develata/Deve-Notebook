# Store size per op

> Historical record. For current scope and status see [README.md](../../README.md).

Evidence for finding 6. It describes the store's shape. It is not an acceptance result, and no gate uses it (D68).

- **Stores.** Written on 2026-12-22 by P5-7's bench on the Mac, from the branch `p5-7-charge`:
  - *S1* and *C2*: the pinned traces of `docs/work/1b.md`, imported by delivery. They hold no request rows.
  - *Commands*: a 30-minute diagnostic run with 4 people and 8 agents on 8 hot and 24 cold documents, built at `e0a671b94`. It added one op per request. The figure is the difference between the store after and before the run.
- **Method.** redb 5.0.0's `TableStats` for every table, on a copy of each store: stored, metadata and fragmented bytes, divided by the op rows. The program is below.
- **Limits.** One run each. The exact commit of the two imports was not checked. Files are larger than these sums, because redb grows a file by whole regions.

Stored bytes per op, for each table with at least 1 byte:

| Table | S1 | C2 | Commands |
|---|---|---|---|
| `dag_log` | 390 | 409 | 483 |
| `delivery` | 33 | 33 | 184 |
| `requests` | 0 | 0 | 142 |
| `intents` | 113 | 113 | 113 |
| `ops` | 106 | 106 | 106 |
| `request_chunks` | 0 | 0 | 91 |
| `history_order` | 73 | 73 | 73 |
| `reach_L_op` | 59 | 64 | 60 |
| `reach_R_op` | 51 | 64 | 60 |
| `reach_L_node` | 0 | 220 | 47 |
| `reach_R_node` | 0 | 220 | 43 |
| `heights` | 41 | 41 | 41 |
| `reach_R_chain` | 0 | 1 | 1 |
| `reach_L_chain` | 0 | 1 | 1 |
| **Stored, all tables** | 866 | 1343 | 1446 |
| **Metadata, all tables** | 74 | 168 | 137 |
| **Fragmented, all tables** | 245 | 387 | 849 |
| **Total** | 1,184 | 1,898 | 2,431 |
| Op rows | 166,310 | 160,714 | 29,941 added |

```rust
use redb::{Database, ReadableDatabase, ReadableTableMetadata, TableHandle};
fn main() {
    let ops: f64 = std::env::args().nth(2).unwrap().parse().unwrap();
    let db = Database::create(std::env::args().nth(1).unwrap()).unwrap();
    let r = db.begin_read().unwrap();
    let mut v = vec![];
    for h in r.list_tables().unwrap() {
        let n = h.name().to_string();
        let t = r.open_untyped_table(h).unwrap();
        let s = t.stats().unwrap();
        v.push((s.stored_bytes(), s.metadata_bytes(), s.fragmented_bytes(), t.len().unwrap(), n));
    }
    v.sort(); v.reverse();
    let (mut a, mut b, mut c) = (0, 0, 0);
    for (st, me, fr, len, n) in v {
        a += st; b += me; c += fr;
        println!("{n:24} rows {len:9} stored/op {:7.1} meta/op {:6.1} frag/op {:6.1}", st as f64/ops, me as f64/ops, fr as f64/ops);
    }
    println!("TOTAL per op: stored {:.0} meta {:.0} frag {:.0}", a as f64/ops, b as f64/ops, c as f64/ops);
}
```
