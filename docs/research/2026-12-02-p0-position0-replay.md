# P0: the replay cost of inserts at position 0 (2026-12-02)

> Historical record. For current scope and status see [README.md](../README.md).

Phase 2's P0 (`docs/work/2.md`) measured B6.4's open follow-up: a run of inserts at position 0 looked quadratic during a rebuild (`1b-b6.md`).

**Result: reproduced and located.**

- A rebuild after `k` inserts at position 0 costs about `k^2.2`. The same `k` typed forward costs about `k^1.1`, and both rebuilds replay exactly the same number of events.
- **The cause** is the right-child test in the kernel's walker (`Walker::has_right_child`). It climbs from the right origin along left-child edges, one `BTreeMap` lookup per step. Typing backwards makes that path as long as the run.
- **A fix item follows** (`docs/work/2.md`, P0 pass rule).

## Setup

- **Command:** `deve-proto-bench p0 --trace-dir traces --out <file> --reps 3`. The source is `crates/deve-proto-bench/src/p0.rs`, on measurement 2b (`b3/old_text.rs`) with a typing direction.
- **Construction:** delete the oldest surviving character; insert `k` one-character edits, each on the previous one, either forward (edit `e` at position `e`) or at position 0; then time the `Undo` of the delete. The `Undo` does exactly one rebuild, which replays the insert, the delete and the `k` edits, plus C2's history on C2.
- **Assertions per sample:**
  - the setup's ops all take the fast path;
  - the `Undo` does one rebuild, replays at least `age + 1 + k` events, and shows exactly one character.
- **Documents:**
  - **C2**, B6's original case, with `k` up to 10⁴;
  - **one character**, which isolates the edits, with `k` up to 10⁵.
- **Machine:** this Mac (arm64), release build, 3 samples per `k`. The artifact is `2026-12-02-p0-position0-replay.json`.

## Results (median of 3)

**One character:**

| `k` | Forward | At position 0 | Events replayed (both) |
|---|---|---|---|
| 100 | 0.02 ms | 0.09 ms | 102 |
| 1,000 | 0.15 ms | 8.10 ms | 1,002 |
| 3,000 | 0.46 ms | 82.4 ms | 3,002 |
| 10,000 | 1.82 ms | 1,157 ms | 10,002 |
| 30,000 | 5.72 ms | 16,774 ms | 30,002 |
| 100,000 | 20.4 ms | 227,957 ms | 100,002 |
| **Exponent** (fit over `k` ≥ 10³) | **1.08** | **2.24** | 1.00 |

**C2** (160,700 events; at `k = 0` the rebuild replays 160,679, from prefix 22 plus the new delete):

| `k` | Forward | At position 0 |
|---|---|---|
| 0 | 74.7 ms | 77.2 ms |
| 1,000 | 76.8 ms | 99.3 ms |
| 3,000 | 82.2 ms | 229.3 ms |
| 10,000 | 103.3 ms | 1,728 ms |

B6.4 saw 2.6–3.2 s at `k = 10⁴` on C2, the same order.

## Cause

- **Profile.** macOS `sample`, at `k = 16,000` on one character, with a symbolized build. 4,610 of 4,673 samples are in `Walker::lookup` called from `Walker::apply`, mostly in its `BTreeMap::range(..=k)` search. `has_right_child` and `char_parent` are inlined into `apply`.
- **Mechanism** (`crates/deve-crdt/src/text/egwalker/walker.rs`, `integrate` and `has_right_child`):
  - When a character is inserted between `L` and `R`, Fugue makes it a right child of `L` if `L` has no right child, and otherwise a left child of `R`.
  - The walker answers "has `L` a right child" by climbing from `R` along left-child edges until it reaches a right child, then comparing that node's parent with `L`. Each step is a `lookup`.
  - Typing at position 0 makes each new character a left child of the previous one, so the climb from the current first character passes the whole run. That is `O(k)` steps per insert, and `O(k² log k)` for the rebuild.
- **Scope:**
  - The fast path never calls this. That path applies ordinary inserts and deletes one after another, each on the full current version.
  - **A rebuild** calls it, as when undoing an old op here.
  - **Any walker replay** that crosses a long left-child path calls it. That includes merging concurrent edits, control ops, and a cold load that meets a concurrent op whose parent version is an early prefix.

## The fix item (to follow)

- **Change:** cache the climb.
  - A character's tree position never changes once it is inserted. So the node where the climb from a character stops is fixed.
  - For a new left child of `R` it is the stopping node of `R`; for a right child, it is the character itself.
  - Keeping it for left-child record heads, which are rare in forward typing, turns the climb into one lookup.
  - Splits and merges keep it valid: split tails and merged continuations are right children.
- **Gates (AGENTS.md):**
  - the existing differential suites against `ReferenceText`;
  - the debug oracle that already compares every right-child decision with the 1a full scan (`has_right_child_by_scan`);
  - P0 re-run as the complexity evidence;
  - a cross-model review.

## After the fix (P0a, same command and machine)

The artifact is `2026-12-02-p0a-after-fix.json`. Medians are of 3 samples:

| Case | Before | After |
|---|---|---|
| One character, `k = 10⁵`, at position 0 | 227,957 ms (exponent 2.24) | 28.2 ms (exponent 1.04) |
| One character, `k = 10⁵`, forward | 20.4 ms (1.08) | 23.9 ms (1.04) |
| C2, `k = 10⁴`, at position 0 | 1,728 ms | 93.6 ms |
| C2, `k = 10⁴`, forward | 103.3 ms | 88.5 ms |

**What changed.** The climb no longer costs a lookup per step, so the cost no longer grows with the length of a left-child chain.

- The fitted exponent over the measured range is 1.04.
- The replay is still `Ω(k log k)`: each insert updates the record tree up to its root, and the maps have logarithmic cost.
- `O(k² log k)` before and `Ω(k log k)` after are both bounds from reading the code, not from measurement.

**Forward typing, before and after,** was compared separately. Two binaries were built from the kernel at `5a41373b8` and at `cccb93991`, then run interleaved for 20 rounds of 3 samples each: the one-character document, `k = 10⁵`, typing forward.

| Kernel | Median | p10 | p90 |
|---|---|---|---|
| Before | 20.23 ms | 19.11 ms | 23.93 ms |
| After | 21.09 ms | 19.30 ms | 23.59 ms |

The median is 4.2% higher after the fix, with p10 and p90 overlapping. The 17% difference between the two artifacts above came from separate runs, and is not this measurement.

**Memory.** A left-child record costs one `left_stops` entry. In the `k = 10⁵` position-0 case, the Undo window's extra peak heap grew from 9,239,044 to 12,667,396 bytes, which is 3.27 MiB (the artifacts' heap windows).

**Review.** The fix passed a cross-model review (Codex `gpt-6.2-astra`, max). The review found no blocker, and its wording corrections are applied here and in the kernel's docs: `docs/research/2026-12-02-p0a-codex-review.md`.
