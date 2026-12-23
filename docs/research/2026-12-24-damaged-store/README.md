# Damaged store files, read in three ways

For [the proposal](../../work/2-damaged-store.md). Run on 2026-12-24 on macOS, on a copy of `be8fd7c13` with redb 5.0.0.

| File | What |
|---|---|
| `verify-reads.patch` | The prototype on redb 5.0.0's `src`: a page is compared with the checksum in its parent. Off unless switched on |
| `damage.rs` | The experiment, a module of `deve-core`'s `commands` tests |
| `drive.py` | Runs one mode. A fault that aborts the whole process is counted, skipped, and the run repeated |
| `results.txt` | The output |

## Method

- **The store:** about 160 ops: the P5 fixtures, a document with 100 edits, 51 directories, then an edit (scenario 1) and a revocation (scenario 2) as the last commit. The file has 137 blocks of 4 KiB.
- **The faults:** four flipped bits in each block; each block that the last commit wrote, set back to what it held before; and each pair of those. They are applied to the closed file, and to the file under an open store. A third set hits a file as a killed process leaves it.
- **The questions:** the text, the tree, the grants and the history at the tip, a scan of 26 tables, and one write followed by all scans. A fault counts by its worst answer.
- **The modes:** *today*; *open*, redb's full check at each open; *read*, the prototype.
- **No page cache in any mode,** so that every access goes to the file. The syncs were left out for speed; this does not change what is read.

## Results

Both scenarios together. "Wrong" is an answer that differs from the sound store's.

| | Faults | Sound | Error | Panic or abort | Wrong |
|---|---|---|---|---|---|
| Closed file, today | 1,967 | 706 | 374 | 57 | **830** |
| Closed file, open | 1,967 | 672 | 1,295 | 0 | 0 |
| Closed file, read | 1,967 | 673 | 1,294 | 0 | **0** |
| Open store, today | 1,967 | 710 | 3 | 60 | **1,194** |
| Open store, open | 1,967 | 710 | 3 | 60 | **1,194** |
| Open store, read | 1,967 | 686 | 1,281 | 0 | **0** |

- **Sound** means that the fault hit bytes nobody uses.
- **After a kill** redb repairs at the next open in every mode, and the three modes give the same counts, up to one fault. No answer was wrong, but in scenario 1 the store went back to the commit before the last one for 30 of 548 flipped bits, 29 of 31 lost writes, 464 of 465 pairs and the lost header. In scenario 2 all of these were errors; why the two differ was not looked into.
- **With two-phase commits** (one more sync per commit) only the lost header still went back.
- **Two rows deleted through the API,** so that the file stays valid: `heads(u)` alone gives a wrong text page in every mode. With `reach_L_op(i)` gone too, every mode stops. No check of the file can see such a deletion.
- **A sound store is not refused:** the 828 tests of `deve-core` and `deve-ledger` passed on the prototype with the check on and no page cache.

## Limits

One store of one size, one platform, fixed positions of the bits. The prototype does not cover the walks that free a table or compact the file, nor multimap tables. No time was measured (D68).
