# Damaged store files, read in four ways

> Historical record. For current scope and status see [work/2-damaged-store.md](../../work/2-damaged-store.md).

For [the proposal](../../work/2-damaged-store.md). Run on 2026-12-24 on macOS, on a copy of `be8fd7c13` with redb 5.0.0. The first version of this experiment had a judge that could hide a wrong answer behind a later error, and tried two ways only; [the reviews](reviews.md) found that. Everything here was run again with the new judge.

| File | What |
|---|---|
| `guard.rs` | The remembering disk, as a prototype: a storage backend below redb. This is its fourth form; [the reviews](reviews.md) say what was wrong with the first three |
| `verify-reads.patch` | The first version's prototype, on redb 5.0.0's `src`: a page is compared with the checksum in its parent. Off unless switched on. With prints that say why redb refuses a file |
| `wiring.patch` | What the experiment changes in `deve-ledger`: the modes, and the fault inside a transaction |
| `damage.rs` | The experiment, a module of `deve-core`'s `commands` tests: `damage`, `inside`, `table`, `again` and `header` |
| `drive.py` | Runs one mode. A fault that aborts the whole process is counted, skipped, and the run repeated |
| `results.txt` | The output |

## Method

- **The store:** about 160 ops: the P5 fixtures, a document with 100 edits, 51 directories. The last commit is an edit after many others, or an edit or a revocation as the first or second commit after the store was opened again. The file has 137 blocks of 4 KiB.
- **The modes:** *today*; *full check*, redb's check of the whole file at each open; *patch*, `verify-reads.patch`; *disk*, `guard.rs`. The run prints which one is really on.
- **The faults:**
  - in the closed file, and in the file under an open store before a question: flipped bits, each block that the last commit wrote set back to what it held before, and each pair of those;
  - in the file as a killed process leaves it: the same;
  - inside a transaction: a page that the write has written and reads again comes back with one bit changed, for each such read and four places;
  - in the table of checksums: 64 flipped bits, each also together with a damaged page, half a table, one of an earlier close, one that cannot be read, none;
  - in a closed file without a table: two bits of each page, then opened twice;
  - in the header: each bit of its first 32 bytes, and one of each byte of its two slots, in a closed file with and without a table and in the file of a killed process.
- **The questions:** the text, the tree, the grants and the history at the tip, a scan of 26 tables, and one write followed by all scans. Each is asked alone, on an instance of its own; then all on one instance, which goes on after an error; then the store is opened again and scanned, also when the first open was refused.
- **The judge:** every answer that was completed is compared, also when an error or a panic came with it. *Wrong*: an answer that differs from the sound store's. *Older*: the answers differ, and all are those of the file before its last commit. *Error*: no answer is wrong, and at least one question ended in an error. Panics are counted apart.
- **No page cache,** so that every access goes to the file, except where the table says so. The syncs were left out for speed; this does not change what is read.

## Results

**The closed file, and the open store.** Two last commits: an edit after many, and a revocation as the first after opening.

| | Faults | Sound | Error | Wrong | With a panic |
|---|---|---|---|---|---|
| Closed, today | 1,419 | 378 | 386 | **655** | 77 |
| Closed, full check | 1,419 | 351 | 1,068 | 0 | 0 |
| Closed, patch | 1,419 | 352 | 1,067 | 0 | 0 |
| Closed, disk | 1,419 | 185 | 1,234 | **0** | 0 |
| Open, today | 1,419 | 381 | 46 | **992** | 109 |
| Open, full check | 1,419 | 374 | 53 | **992** | 109 |
| Open, patch | 1,419 | 359 | 1,060 | 0 | 0 |
| Open, disk | 1,419 | 185 | 1,234 | **0** | 0 |

The disk refuses more: it compares whole blocks, so damage in the unused end of a page is an error too.

**Inside a transaction.** The write reads 69 pages again.

| | Faults | Sound | Error | Wrong | With a panic |
|---|---|---|---|---|---|
| Today | 276 | 236 | 18 | **22** | 10 |
| Patch | 276 | 232 | 22 | **22** | 10 |
| Disk | 276 | 0 | 276 | **0** | 0 |

All 22 stay wrong after the store is opened again: the commit computed valid checksums over the changed pages.

**The table itself:** 131 cases, 0 wrong. Each damaged, unreadable or missing table alone gave the sound answers, by a full check. A whole table of an earlier close was refused. The test fails on any other outcome.

**A closed file without a table, opened twice:** 270 damaged pages. The first open refused 154 of them, and so did the second. The prototype's first form wrote a table after a refused open, and the second open then gave a wrong answer in 66 cases (that run is not in `results.txt`).

**The header,** 512 flipped bits, with the product's page cache:

| | Sound | Error | Older | Wrong |
|---|---|---|---|---|
| Closed, with its table | 0 | 512 | 0 | 0 |
| Closed, no table | 154 | 358 | 0 | 0 |
| Killed | 215 | 170 | 127 | 0 |
| Killed, two-phase commits | 214 | 297 | 1 | 0 |

- The one is bit 0 of byte 9, which says which slot is the newer one. No checksum covers it.
- The whole header block put back to what it was before the last commit: an error in a closed file, with its table and without; the older commit in the file of a killed process.

**After a kill** no answer was wrong. What differs is whether the store goes back to the commit before the last one, or refuses to open. Five kinds of last commit, on the disk:

| | Lost writes, single and pairs | Lost header | Flipped bits |
|---|---|---|---|
| No page cache, an edit after many | 493 of 496 older | older | 9 of 137 older |
| No page cache, first or second commit after opening (four kinds) | all but 12 of 1,831 an error | error | none older |
| The product's page cache (five kinds) | all 2,090 older | older | 8 to 11 of 137 older |
| The same, two-phase commits | all 2,090 an error | older | none older |

- **Why the first two rows differ:** once a commit is durable, redb frees the pages that only the commit before needed, and goes on writing. Without a page cache these pages reach the file at once, and may land on freed ones. Then the older commit is no longer whole, and redb has nothing to go back to. In the traces, the table that failed was `allocator_state` of the closing commit, or `dag_log` of the commit before. With the page cache the writes stay in memory until the next commit.
- **So the older commit is what the product would come back with.** The first version of this record had this wrong for the revocation.

**Two rows deleted through the API,** so that the file stays valid: `heads(u)` alone gives a wrong text page in every mode. With `reach_L_op(i)` gone too, every mode stops. No check of the file can see such a deletion.

**A sound store is not refused:** the tests of `deve-core` and `deve-ledger` on the disk, with the product's page cache: 1,134 passed, 36 failed, 19 were ignored.

- 31 of the 36 are ten tests, seven of them in four settings. They close the store, change its file with redb alone, and open it again: the file is then not the one that was closed, and the disk refuses it. With a disk that only notes this, the 31 pass, and nothing but these ten tests is noted.
- 4 compare the list of files in the directory, which has the new one.
- 1 is a test of redb's quick repair, which the product does not use. It expects an open without a full check.

## Limits

One store of one size, one platform, fixed positions of the bits. In the prototype a refused block comes out as redb's I/O error, not yet as `StoreCorrupt`. Several threads on one store, a kill in the middle of writing or removing the table, and damage while the table is written were not tried here. The second Opus reviewer ran a small model of redb and the prototype's third form in memory: 5,066 random sessions with kills, power cuts and damage, and no wrong answer. That model is not in this record. The lost header block of a closed file is counted in the last list only, not in the first table. No time was measured (D68).
