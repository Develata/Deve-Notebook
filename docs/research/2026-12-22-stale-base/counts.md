# P5-7: what a full replay costs, counts first (2026-12-22)

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Status: **the counts are final. The times are provisional**, taken with a load average of 11-17 and 2 samples each (4 where stated). The quiet run of 10 samples each is still to come, and so is the container figure for item 1.

## Setup

- Code: `e0a671b94`, release, bench feature `engine` (so `testkit` and `store-metrics` are on). A scratch clone with temporary timers; nothing committed. Probe and patch: `probe.rs`, `probe_patch.py`, `probe_run.py` in the session's scratch folder `p5/p57/`.
- Stores: S1 and C2 imported from the pinned traces by `spike2-setup --backend ledger --cold-docs 0 --hot-short 0 --hot-traces <t> --imports ""`, then opened through `Store::open` and `Engine`. Each job runs on a fresh copy. The synthetic document is 10,000 appended characters, one op each. The tree is 10,000 nodes.
- Judging budget 184 MiB. View budget 184 MiB, or 0 where stated. The shadow oracle is off.
- "Split" runs time each row, which adds a little. The totals come from runs without it.

## Counts

`scanned / fed / membership` for the one replay in each command:

| Item | S1 | C2 | synthetic 10,000 |
|---|---|---|---|
| Edit on the current version, view loaded | no replay | no replay | no replay |
| 1. Base one commit behind | 166,302 / 166,301 / 166,302 | 160,706 / 160,705 / 160,706 | 10,006 / 10,005 / 10,006 |
| 2. Base is the client's own previous op | 166,305 / 166,304 / 166,305 | 160,709 / 160,708 / 160,709 | 10,009 / 10,008 / 10,009 |
| 3. Cold read at the tip | 166,296 each | 160,700 each | 10,000 each |
| 4a. Edit on the current version, view budget 0, judging 184 MiB | 166,296 each | 160,700 each | 10,000 each |
| 4 as the host runs, **both budgets 0**, current version | **2 replays**, 166,296 rows each | 2 replays, 160,700 each | - |
| 4 as the host runs, both budgets 0, base one behind | **3 replays**, 166,298 each | 3 replays, 160,702 each | - |
| 4b. The same, budget 184 MiB, never read | 166,296 each, **on every edit** | 160,700 each, on every edit | 10,000 each, on every edit |
| 5. Tree rename, base one behind | - | - | 10,002 / 10,001 / 10,002 (10,000 nodes) |

- One membership probe per row. The kernel asked the index no causal question in any of these replays.
- Items 1 to 4 do the same work. **The matter is every load of a long document, not stale bases alone.**
- 4b: four edits in a row replayed four times. After one read of the document, edits on the current version replay nothing.

## Times (provisional), ms, median

| | S1 | C2 | synthetic | tree |
|---|---|---|---|---|
| Edit on the current version, view loaded | 53 | 60 | 20 | 219 |
| 1. One behind | 2,504 | 3,100 | 220 | - |
| 2. Own previous op | 2,475 | 3,262 | 238 | - |
| 3. Cold read at the tip | 3,991 | 5,220 | 275 | - |
| 4a. Budget 0 | 3,394 | 3,990 | 320 | - |
| 4b. Never read | 3,838 | 2,884 | 172 | - |
| 5. Tree, one behind | - | - | - | 232 |

Most of the first row is the commit's disk sync (48-216 ms here on the busy machine). Two samples, so single slow ones show: 4a's first command also loads the judging replica.

With both budgets 0 (3 samples each, busy machine): a current edit took 4.2-9.2 s on S1 and 5.9-11.3 s on C2, a stale one 6.5-7.1 s and 8.3-9.6 s.

Split of one replay, item 1:

| | S1 | C2 | synthetic |
|---|---|---|---|
| Decode of the rows | 1,726 (73%) | 1,764 (58%) | 156 (77%) |
| Membership probes | 344 (15%) | 447 (15%) | 26 (13%) |
| Kernel apply | 173 (7%) | 728 (24%) | 16 (8%) |
| Row scan | 110 (5%) | 123 (4%) | 3 (2%) |
| Outside the replay: comparison | 9 | 100 | 6 |
| Trial | 0.5 | 0.6 | 0.4 |

## What the decode does

A profile of repeated cold reads of S1 (macOS `sample`, 8 s, 6,295 samples inside the replay):
- **3,556 samples (56% of the whole replay) are `crypto::verifying_key`:** `parse_admitted` calls `parse`, which calls `parse_key` on the signer, and that decompresses the Ed25519 point, compresses it again and checks for small order. It runs once per row, on a row that passed the same check when it was admitted.
- About 540 (9%) are SHA-256 for the OpId.

Inference, not measured: a document has few signers, so remembering the last accepted keys during a replay would remove most of the 56% without dropping the check for any distinct key. It would help every load that goes through `scan_log`, the judging replica's included. It leaves the cost proportional to the history.

## A rewrite of old text, constructed

One commit on the tip deletes 400 visible characters and inserts 400 (two ops). Then a view is wanted at the version before it. `w` is the view's event count minus `k`. "Tightened" caps `k` at the delete's `low`; here `low` was always exactly the insert index of the oldest deleted character. 203 places per document: the start, the end, the newest text and 200 spread evenly.

"Rebuild" is the kernel alone, in memory: `rebuild` from the tightened `k`, then `move_to(B)`. No log read, no key check, no decoding. Reading the text out of that state is not included. Load average about 9; 5 samples for the three named places, 1 for each spread place.

| | S1 (166,298 events) | C2 (160,702) |
|---|---|---|
| `w`, plain base check | 2 everywhere | 2 everywhere |
| `w`, tightened: start / end / newest text | 55,434 / 166,279 / 32,877 | 6,408 / 154,307 / 12,836 |
| `w`, tightened, spread: min / median / p95 / max | 741 / 92,300 / 158,748 / 166,296 | 1,028 / 82,788 / 153,430 / 160,155 |
| Records in the rebuilt state, spread: median / max | 19,889 / 37,462 | 75,831 / 146,658 |
| Rebuild, ms: start / end / newest text (provisional) | 22 / 70 / 12 | 12 / 211 / 18 |
| Rebuild, ms, spread: median / p95 / max (provisional) | 37 / 65 / 74 | 85 / 193 / 281 |

One rewrite of old text therefore undoes the short suffix: the tightened `w` is about half the history at the median. The rebuild is still far cheaper than the log replay (about 2.5 s on S1, 3 s on C2), but it grows with the history.

## Not covered yet

- The quiet timed run, 10 samples each; the container figure for item 1.
- A build without `testkit`, so the share of its hooks in these times is unknown.
