# S1 redb probe (2026-12-02)

> Historical record. For current scope and status see [work/2-s1.md](../../work/2-s1.md).

A standalone crate, outside the workspace (its own `[workspace]` table), that checks the redb 5.0.0 facts S1 relies on ([2-s1.md](../../work/2-s1.md) §1, §5). It is evidence, not repository tooling.

## Running it

```bash
cd docs/research/2026-12-02-s1-redb-probe
CARGO_TARGET_DIR=/tmp/redbprobe cargo build --release --offline
```

**The store** used for the timings is B6's spike 2 store, a 2,281,705,472-byte file from P1's local inputs (`target/p1/spike2.redb`, not committed). It is copied for each case with an APFS clone (`cp -c`).

## Results (this Mac, macOS, arm64)

**Savepoints** (`redbprobe savepoint <db>`):

- **A second ephemeral savepoint after a restore** is refused: `Savepoint is invalid or cannot be created.`
- **After a savepoint, a write, a restore, then a record write and a commit,** a reopen shows no trial row and the record present.

**Reopening after a SIGKILL.** `redbprobe child <db> <quick>` commits one small transaction and is killed while it holds the store. `redbprobe reopen <db>` then times the open.

| Case | Reopen |
|---|---|
| A clean copy, first open with a cold cache | 1,145 ms |
| Killed, `quick_repair` off | 11,468 ms (a full repair) |
| Then reopened again | 3.9 ms |
| Killed, `quick_repair` on | 8.2 ms |

**Commits.** `redbprobe commits <db> <quick> 300`: one 300-byte insert per `Durability::Immediate` transaction.

| Store | `quick_repair` | p50 | p95 | max |
|---|---|---|---|---|
| The 2.28 GB clone | off | 4.00 ms | 4.15 ms | 7.73 ms |
| The 2.28 GB clone | on | 8.98 ms | 9.15 ms | 17.32 ms |
| A fresh file | off | 4.00 ms | 4.13 ms | 7.99 ms |
| A fresh file | on | 8.00 ms | 8.93 ms | 16.30 ms |

**Savepoint cost.** `redbprobe trial <db> <kept|restored> 300`, on the 2.28 GB clone, `quick_repair` off. Each case is a savepoint, a 300-byte write, then either a commit or a restore, a 100-byte record and a commit.

| Path | p50 | p95 | max |
|---|---|---|---|
| Kept | 4.00 ms | 4.24 ms | 7.71 ms |
| Restored | 4.03 ms | 5.11 ms | 7.86 ms |
| No savepoint (`commits`, the same run) | 4.03 ms | 5.04 ms | 10.87 ms |

**Evidence class:** single runs on one machine. Linux numbers come from P6, in the D40 container.
