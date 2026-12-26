# deve-proto-bench: scenario list

Phase 1b benchmark entry (`docs/work/1b.md`, B1). Not shipped. It replays editing traces
through the 1a text kernel (`deve_crdt::text::EgWalkerText`), measures latency, memory and
correctness, evaluates the B2 triggers, and writes one JSON artifact per trace to
`docs/research/`. Numbers from the Mac are indicative.

## Traces

Traces are fetched, never committed: `traces/` is gitignored, and `egwalker-paper` declares
no license. All positions and delete lengths count Unicode scalar values (F1).

| Trace | Source | Raw / preprocessed | Agents | Txns | Patches | Final length |
|---|---|---|---|---|---|---|
| S1 | `josephg/egwalker-paper` @ `4d9bef55e4f2e3b3b8b0efe8f91cd35d34ed35a8`, `datasets/S1.json` | raw `automerge-paper`, **preprocessed** (duplicated 3x by `dt bench-duplicate`) | 1 | 1 | 166,296 | 314,556 |
| S2 | same, `datasets/S2.json` | raw `seph-blog1`, **preprocessed** (3x) | 1 | 1 | 67,620 | 170,307 |
| S3 | same, `datasets/S3.json` | raw `egwalker`, **preprocessed** (1x; contains non-BMP characters) | 1 | 1 | 84,635 | 122,271 |
| C1 | same, `datasets/C1.json` | raw `friendsforever`, **preprocessed** (25x) | 2 | 93,151 | 146,075 | 534,050 |
| C2 | same, `datasets/C2.json` | raw `clownschool`, **preprocessed** (25x) | 3 | 134,476 | 160,700 | 528,700 |
| A1 | same, `datasets/A1.json` | raw `node_nodecc` (git import), **preprocessed** (1x) | 204 | 955 | 53,622 | 38,142 |
| A2 | same, `datasets/A2.json` | raw `git-makefile` (git import), **preprocessed** (2x; 5 root txns) | 375 | 3,210 | 31,912 | 227,352 |
| automerge-paper | `josephg/editing-traces` @ `762fa6c51605c88a05ebe5c4b9d4540caca30b97`, `sequential_traces/automerge-paper.json.gz` (CC BY 4.0), gunzipped | **raw, undecompressed original** (sequential: a chain) | 1 | 259,778 | 259,778 | 104,852 |

The eight traces cover: long single-agent histories (S1-S3), two and three agents with many
small concurrent transactions (C1, C2), git imports with hundreds of agents and merges, which
can hold concurrent inserts at the same position (A1, A2), and the original sequential trace.

Formats:

- Concurrent (S1-A2): `{"kind":"concurrent","endContent","numAgents","txns":[{"parents":[idx],"agent","patches":[[pos,del,ins]],..}]}`.
  Parent indices point to earlier transactions; a transaction with no parents is a root.
- Sequential (automerge-paper): `{"startContent":"","endContent","txns":[{"patches":[[pos,del,ins]],..}]}`,
  read as a chain. A patch may carry extra trailing elements; they are ignored.

## Conversion

Each patch becomes one `TextEvent`, or two when it both deletes and inserts (delete first,
then insert at the same `pos`). A patch with no deletion and no insertion produces no event.
The first event of a transaction has as `text_parents` the last event of each parent
transaction (a transaction that produced no event passes its own parents on); later events
have the previous event. `id = OpId::from_u64(seq)` counting from 1 in trace order;
`author = ActorId::from_u64(agent)` (agent 0 for the sequential format); `auth_deps` is empty.
Trace order is a causal order and is the replay order. The replayed text must equal
`endContent`; a mismatch is reported (first differing position and context, whether it is a
pure ordering difference, whether the unoptimized replay agrees), never worked around.

## Fetch and verify

From the repository root:

```sh
cd crates/deve-proto-bench && mkdir -p traces
for t in S1 S2 S3 C1 C2 A1 A2; do
  curl -fsSL -o traces/$t.json \
    https://raw.githubusercontent.com/josephg/egwalker-paper/4d9bef55e4f2e3b3b8b0efe8f91cd35d34ed35a8/datasets/$t.json
done
curl -fsSL https://raw.githubusercontent.com/josephg/editing-traces/762fa6c51605c88a05ebe5c4b9d4540caca30b97/sequential_traces/automerge-paper.json.gz \
  | gunzip > traces/automerge-paper.json
shasum -a 256 -c traces.sha256      # Linux: sha256sum -c traces.sha256
```

## Run

Always a release build: one trace per process, because peak figures cover a process's
lifetime. The driver spawns itself once per trace and mode, strictly one at a time.

```sh
cargo build --release --locked -p deve-proto-bench

# One trace, one mode; JSON on stdout.
target/release/deve-proto-bench run --trace crates/deve-proto-bench/traces/S2.json --mode egwalker
target/release/deve-proto-bench run --trace crates/deve-proto-bench/traces/S2.json --mode reference

# All eight traces, both modes; writes docs/research/<date>-b1-<trace>.json.
target/release/deve-proto-bench artifact \
  --trace-dir crates/deve-proto-bench/traces --out-dir docs/research \
  [--traces S1,S2] [--cap-secs 600] [--ref-cap-secs 300] [--mem-cap-mb 4096] \
  [--visible-every 100] [--no-reference] [--date YYYY-MM-DD] \
  [--id-scheme trace|agent-asc|agent-desc]
```

`--id-scheme` is for investigations only. The kernel breaks ties between concurrent inserts at
the same position by `OpId`, so the order in which IDs are assigned decides who wins. The
plan's rule is `trace` (IDs in trace order). `agent-asc` and `agent-desc` order IDs by agent
index first; their artifacts get a `-<scheme>` suffix in the file name and are not B1 results.

Defaults: 600 s cap for each `EgWalkerText` pass, 300 s for `ReferenceText`, and a 4096 MB
cap on `ReferenceText`'s live-heap growth (it keeps a causal closure per event, so memory
grows quadratically and the heap cap is expected to bind first). `visible()` is called after
every 100th event in pass 2.

## What is measured

- **Pass 1, `apply` only:** latency per event (p50, p95, p99, max) over all events, local-like
  events and merge-like events; total replay time from empty; heap (live and peak from a
  counting global allocator, `src/alloc_count.rs`, the only `unsafe` in the crate); on Linux
  `VmRSS` and `VmHWM`; `EgWalkerStats`; the `endContent` check.
- **Pass 2, `apply` plus `visible()`:** a second replay on a fresh replica, `visible()` after
  every k-th `apply`, timing both. It is separate because `visible()` copies the document and
  would inflate pass 1's peak heap. It replays only the prefix pass 1 reached.
- **Local-like** means the event's `text_parents` equal the frontier of the events before it
  in replay order; everything else, including a second root, is **merge-like**. It is computed
  in a pre-pass, outside the timed loop.
- **Heap sampling points:** after parsing, after conversion (parsed trace still alive), and
  after dropping the parsed trace and allocating the sample buffers (the baseline, where the
  peak is reset), then after replay. T3 uses baseline-relative figures.
- **`ReferenceText` mode:** replays under its own caps, then compares `visible()` (including
  `CharId` and author) with `EgWalkerText` on the same prefix.

## B2 triggers (fixed before any number existed; `docs/work/1b.md` B2)

B2 runs if any of these fires on any trace (release build). A verdict is `pass` when the
trigger does not fire. Megabytes are decimal (10^6 bytes).

| Id | Fires when |
|---|---|
| T1 | p95 of `apply` over local-like events > 4 ms |
| T1b | p95 of `apply` + `visible()` > 16 ms |
| T2 | full replay > 10 s, or a single event > 250 ms |
| T3 | replica live heap after replay > 40 MB, or peak growth during replay > 80 MB over the live heap after conversion |

Each artifact lists every threshold, the measured value and the verdict.

## B6: spike 2 and the B3 micro-benchmarks

**Spike 2** (`docs/work/1b-b6.md`) has five subcommands:

- `spike2-setup` builds the corpus and the import frames, in its own process.
- `spike2-run --role official|diagnostic` is the measured launcher and worker. It writes a receipt.
- `spike2-report` builds the artifact from the receipt outside the cgroup.
- `spike2-build-receipt` records the build provenance.
- `spike2-run --mode host-preflight` checks the host evidence.

The official container procedure (D40) is authoritative in the module docs of `src/spike2/harness.rs`. The official run passed on 2026-12-01: `docs/research/2026-12-01-b6-spike2-official.json`.

**`b3`** runs the B3 micro-benchmarks (B6.4).

## Phase 2

- **`p0`** measures the replay of inserts at position 0 (`docs/research/2026-12-02-p0-position0-replay.md`).
- **`p1`** is a discardable prototype of S1's reachability index (`src/p1/`). It runs the correctness checks and measures a spike 2 database and the adversarial inputs: `p1 --db <run.redb> --setup <setup.redb> --out <file> [--n7] [--quick]`. The method and results are in `docs/research/2026-12-02-p1-reachability.md`.

## Concurrent load shape (for B6; B1 only records it)

- 4 people and 8 agents for 30 minutes after a warm-up, over 8 hot documents and 10,000 cold ones.
- People type in bursts of about 5 characters per second, with about 10 % deletes.
- Agents write 1-4 KB blocks every 10-20 s plus small edits, on the same hot documents.
- Cold documents are 2-50 KB with short histories; one random cold document is opened per second.

## Tests

`cargo test --locked -p deve-proto-bench` needs no fetched traces: `tests/fixtures/` holds a
hand-written fixture in each format (a merge, two roots, a non-BMP character, a patch that
both deletes and inserts, multi-patch and empty transactions, a no-op patch, a patch with a
trailing element). The tests check the conversion, `endContent` equality on both kernels, the
mismatch diagnostics, the caps, and the artifact's JSON shape.

## P2d-3: Spike 2 on the production ledger

Build with `cargo build --locked --release -p deve-proto-bench --features metrics`.
Pass `--backend ledger` to setup and run. The default backend is the B6
prototype. The ledger backend reuses the seed, pinned traces, generators,
schedules, cold-reader LRU and launcher/reporter protocol.

Setup creates `ledger.redb`, `ledger-setup.json`, `ledger-setup.frames` and
`imports.frames` in a fresh directory. It checks the original frames,
grants, creating moves, heads and text. It checks the import stream through
production delivery on a disposable copy of the setup database. Each
worker claims a pristine directory with an exclusive `ledger-run-started`
marker.

The launcher fixes the independent request plan before worker spawn.
The reporter joins request IDs from that plan to the worker's transaction
and viewer completion and to the durable signed-entry receipt. It
recomputes the receipt digest from the stored signed frames. The same
committed cut provides D44's rows. The setup journal and the writer's
request and slice records recover admission order. The warm-up and window
split uses scheduled request time. Every import has its own segment and
each creating move is charged to its document. Whole-file backend counts
are write calls and bytes, including redb housekeeping. Per-table
attribution of writes belongs to M7.

The cold read cache has a 16-entry LRU and a 96 MiB estimated text budget.
The production judging cache for spike 2 is 184 MiB (192,937,984 bytes) of
calibrated charge. P2d's receipts record the budget and the four coefficients
in events, inserted scalars, parent links and fixed-byte order. The store
charges the heap itself since D106, so newer receipts name no coefficients,
and `spike2-calibrate` keeps the four numbers to repeat P2d's record. From the
Mac calibration, all eight hot histories and all five completed imports
sum to about 167.1 MB of charge, leaving about 25.8 MB for growth.
The earlier short Docker diagnostic peaked at 386.9 MB VmHWM and 269.7 MB
allocator live bytes. Adding the entire new charge budget and the 9.8 MB
of import-op samples to the old VmHWM gives about 590 MB as a sizing
comparison against the observed 600 MB line. The earlier cgroup had
already reached its 768 MB limit with zero OOM kills and zero swap.
The worker's new measured peaks determine how this estimate holds up.
The store's production default is 0. redb uses 64 MiB and the trial clone
budget is 0 B.

The Mac M5 command checks an untouched ledger setup and copies it to a new
work directory. It drops each detached judging replica in an allocation-only
window and keeps the largest drop across cold replays and the incrementally
built resident when available. Both cuts use the same eight hot histories.
The second cut adds the five imported histories. A separate 10,240-event
history repeats insert, undo, redo, revert of redo and redo, so 80% are
control events. For each input, twenty new read transactions time replay
and replay through `visible()`. The redb and OS page caches stay in place.
The fit starts from `(95, 4, 35, 4096)`, scales by the largest observed
heap-to-base ratio, and rounds each coefficient up. Mac M5 gave
`(108, 5, 40, 4644)` with a largest charge/heap of 1.4944. The command
prints the complete table, input digests, timing distributions and the
2× check.

```bash
target/release/deve-proto-bench spike2-calibrate \
  --setup-dir /path/to/pristine-setup --work-dir /path/to/new-calibration
target/release/deve-proto-bench spike2-saturate \
  --setup-dir /path/to/pristine-setup --work-dir /path/to/new-saturation
```

The independent saturation command continuously submits pre-signed,
one-scalar entries on one writer. It measures transaction latencies and
the throughput distributions across one-second buckets. The sync counts
come from redb's file backend. The script runs it in its own cgroup on a
copy before starting the worker or the host run window.

The report's `production.m4` uses the independent schedule for offered
requests and the viewer completion stamps for completed requests, with
warm-up, window and drain accounted for at their boundaries. Each import
frame (creating moves included) retains B6's chunk timestamp through the
Immediate commit. Each slice reports frames, framed bytes and writer
time through the store return. Its timing separates the frame cut
(transaction open, validation, apply and row writes), finalization,
commit, and the remaining time including cache publication. The writer
signals import completion at the end marker. Production import done times
and `writer_ns` stop there. B6's `completed_s` and `writer_ns` also include
the final `visible()` and eviction, so the two sets of times are not directly
comparable. After the worker exits, the reporter verifies the setup oracle
texts against the SHA-256 digests carried in the launch receipt, then checks
exact text against cold replays of the completed imports. This runs outside
the worker's timing and memory measurements.
The report places the worker's `VmHWM` and allocator run peak from immediately
before the final hot-document replay checks beside their whole-run peaks.
The pending-frame pre-check remains inside the scheduled-to-viewer
interval and has its own duration and share.

The report uses `null` for prototype-only counters and timing splits on
the production path. Import slices have measured commit durations. A
signed entry reports the whole store call. Logical-byte reconciliation
includes the final `reach_L_revoke` table and fails if it contains rows,
because the per-op measurement has no attribution for those rows.

### Docker Desktop procedure

Use the `desktop-linux` context, Git with `clone --revision`, `jq`, and
the pinned traces fetched using the commands above. The script uses a
fresh arm64 Debian 13 image, a fresh named volume and separate
processes for setup, the separate saturation measurement, the measured worker and report. The worker's cgroup
has 768,000,000 bytes of RAM, zero swap and CPU set 0,1. The script
retains the named volume and writes the image identity, setup checks,
receipt, raw results, report and host/exit evidence to the chosen directory.

```bash
crates/deve-proto-bench/run-spike2-ledger.sh diagnostic \
  /path/to/repo <commit> /path/to/traces /path/to/new-diagnostic-evidence
```

Before the candidate has been committed, append `--candidate` and pass the
checkout and its present HEAD. The script checks that baseline's fresh clone
and applies the local measurement edits in a diagnostic-only image.
It preserves the patch, untracked-source archive and binary hashes.
The diagnostic build receipt binds those inputs to the executable and
records its clean baseline. Add `--full` for B6's full workload and
end-to-end checks under the diagnostic role. A diagnostic that passes
reports `production.validity: "diagnostic_checks_passed"`. Its D44
measurements and gate classifications are diagnostic, and its
`production.d44_verdict` is `"not_evaluated"`. A qualifying official run
reports `"valid"`, a D44 verdict of `"pass"` or `"fail"`, and
`"observed"` gates. Failed qualification or correctness checks yield
`"invalid"` for either role.
Without `--full`, the diagnostic uses 60 s warm-up and 3 minutes of
measurement. `P2D_REPLICA_BUDGET` is a diagnostic override.

For the owner's single official run after review, use the reviewed commit
and confirm AC power and disabled power-mode automation:

```bash
P2D_AC_POWER=yes P2D_NO_POWER_AUTOMATION=yes \
  crates/deve-proto-bench/run-spike2-ledger.sh official \
  /path/to/repo <reviewed-commit> /path/to/traces /path/to/new-official-evidence
```

The official build and receipt both check the clean checkout. The official
window is 120 s of warm-up and 30 minutes of measurement. Use F14's rerun
rules in `docs/work/1b-b6.md` and record each rerun. D44 binds on a valid
official run. The 16 ms keystroke p95 and 600,000,000-byte VmHWM are
observations. Diagnostic and invalid runs preserve their samples with
D44's official verdict unevaluated.

### Standalone P2d-3 measurements

Build the container measurements and the remaining Mac file and graph
measurements in a single-package release build. The fixture build adds the
ledger's A3 testkit for M2, H4 and A1. Keep its executable separate from the
metrics-only build used by the timed worker.

```bash
E=/tmp/p2d3-diag-p2d3b2
mkdir -p "$E/bin" "$E/p1"
export DEVE_BUILD_COMMIT="$(git rev-parse HEAD)"
unset DEVE_DIAGNOSTIC_SOURCE
git diff --binary HEAD > "$E/source.diff"
while IFS= read -r -d '' path; do
    git diff --no-index --binary /dev/null "$path" >> "$E/source.diff" || test "$?" = 1
done < <(git ls-files --others --exclude-standard -z)
if [[ -s "$E/source.diff" ]]; then
    export DEVE_DIAGNOSTIC_SOURCE="$(shasum -a 256 "$E/source.diff" | awk '{print $1}')"
fi
cargo build --locked --release -p deve-proto-bench --features metrics
cp target/release/deve-proto-bench "$E/bin/metrics"
cargo build --locked --release -p deve-proto-bench --features measurement-fixtures
cp target/release/deve-proto-bench "$E/bin/fixtures"
cp ~/gitclone/Deve-Notebook/target/p1/{setup,spike2}.redb "$E/p1/"
```

Set `CUT` to a completed production Spike 2 directory containing
`ledger.redb`, `ledger-setup.json`, `ledger-setup.frames` and `imports.frames`.
Set `RAW` to the raw JSONL named in its worker receipt and `BUDGET` to the
receipt's replica budget. Set `SETUP` to a fresh setup directory for the same
corpus, before the worker ran. The container procedure regenerates this
setup in the ordinary setup process before launching the capped M7 replay.
Each work directory must be new.
Record `uptime` immediately before each Mac command and use
`/usr/bin/time -l` to retain the process's maximum RSS in stderr.
When using a reported run, pass `--run-validity` with its
`production.validity`. Preserve the worker report with the measurements.

| Row | Standalone command |
|---|---|
| M1 | `"$E/bin/metrics" p2d-m1 --work-dir "$E/m1"` |
| M2 | `"$E/bin/fixtures" p2d-m2 --work-dir "$E/m2"` |
| M3 | `"$E/bin/metrics" p2d-m3 --work-dir "$E/m3" --vectors docs/research/2026-11-24-b5-vectors/vectors.json` |
| M5 cold load | `"$E/bin/metrics" p2d-m5-cold --store-dir "$CUT" --work-dir "$E/m5-cold"` |
| M6 | `"$E/bin/metrics" p2d-m6 --work-dir "$E/m6"` |
| M7 | `"$E/bin/metrics" p2d-m7 --store-dir "$CUT" --raw "$RAW" --replica-budget "$BUDGET" --setup-dir "$SETUP" --work-dir "$E/m7"` |
| M8 | `"$E/bin/metrics" p2d-m8 --store-dir "$CUT" --work-dir "$E/m8"` |
| H4 | `"$E/bin/fixtures" p2d-h4 --work-dir "$E/h4"` |
| A1 | `"$E/bin/fixtures" p2d-a1 --work-dir "$E/a1"` |
| S3 | `"$E/bin/metrics" p2d-s3 --db "$E/p1/spike2.redb" --setup "$E/p1/setup.redb" --p1-record docs/research/2026-12-02-p1-reachability.json --work-dir "$E/s3"` |
| K6 | `"$E/bin/metrics" p2d-k6 --store-dir "$CUT" --work-dir "$E/k6"` |

The JSON reports record the build commit and the candidate source digest
compiled into the executable, the build compiler and profile, machine,
cache condition, input digests and coverage. The profile name is Cargo's
`PROFILE`. The Docker candidate digest covers the patch and untracked-file
archive recorded by the build. Local candidates use the hash of `source.diff`
above. A `null` digest means one was not supplied. Calibrate, saturate and
the standalone measurements require `DEVE_BUILD_COMMIT` at build time.
Mac timings are shared-machine diagnostics. H4 uses five fresh copies per
case and history size, with a new redb handle per trial. An untimed append
primes each handle and produces the same pre-measurement history. Earlier
`warm_hit` numbers used a different redb cache condition and are incomparable.
H4 records each trial and the distributions. M1
measures each detail shape in its own process so allocator retention from
the first shape does not affect the second. M2's zero replica clones are
inferred from a source scan of the trial, rollback and restore paths.
M6 also measures automatic check selection on an independent copy. Its
backend reads can come from the OS page cache.

M8 fails on a change in the stable digest or in the sampled L/R answers.
The stable digest covers stable rows, visible characters and control state.
It excludes the four reach allocation counters and `generation`, `next_commit`,
`evicted_through` and `fp_evicted`, which track delivery and restart on rebuild.
Each index keeps its admitted op-row count. After rebuild, `next_chain` and
`next_node` equal their respective table row counts, and the sum of chain
lengths equals the admitted DAG log count. The output records before and after
values. `reach/disk.rs` (`reset`, `Writer::new_chain`, `Writer::allocate`)
allocates from zero, and `reach/mod.rs::push` updates one op row and the
chain length to its position plus one for each admission. Different admission
orders can produce different chain and trie allocations.

M8 asserts that every sampled transitive ancestor from signed dependencies
answers true before and after, and excludes self and direct dependencies.
It first draws concurrent candidates from the same document, then from the
whole admitted set, using the pre-rebuild L index in both directions.
Coverage includes same-document concurrent pairs and, before and after,
positive answers per index whose proof requires a cross-chain trie hit.
The negative control corrupts one sampled ancestor's L row on the disposable
copy and requires membership to change while the stable digest and allocation
summary match. The control covers that one L row, with no R control. Discard
the copy after collecting the result.
`index_put_calls` counts successful puts, including replacements.
`primary_read_calls.ops` counts successful reads, including repeats.

S3 compares per-op results with P1's code re-executed inside the same
binary. Its comparison against the recorded P1 JSON is aggregate.
It hashes each input, makes and verifies its own fresh copies, then passes
only those copies to redb. Before the redb open, it records each file hash
and the P1 incident's per-user-table digest, the SHA-256 of full reachable
page allocations in root-first, left-to-right order from the durable slot.
The K6 child acknowledges its checkpoint and is killed with its handle
live. The parent times the dirty open and the clean reopen after close.
The K6 label `repair_mode` names the last commit option. Only the
measurement helper `metrics_checkpoint` turns on quick repair.
D119 requires a full check after either kill because the checksum
table is absent. The clean control checks for a published table and
no full-repair callbacks. Failure to publish the table would cost the
product a scan and would invalidate that control.

M7 replays the worker's transaction boundaries and ordered frames on a setup
copy and compares final state counts, receipt fingerprints and reach table
row counts with the completed cut. Its JSONL contains the successful
`[offset, length]` calls, sync positions, and last-write page owners for
each transaction. Calls, bytes and syncs reconcile with counters at the
same backend hook. This checks completeness of the trace window. The
per-table `stats()` describe the final committed snapshots.

The offline reader takes each disposable replay snapshot after the store
call returns and before the next transaction. For redb 5.0.0 format v3 it
follows the durable primary slot through both table directories, and
expands buddy allocations to file pages. It resolves the last write to each
page to its committed table, directory, region state or header, and reports
pages unreachable at that commit. The `redb/data_pages_unreachable` and
`redb/system_pages_unreachable` owners are redb system tables that track
pending frees (`transactions.rs:64,68`). Superseded visits are counted
separately. Those categories partition whole-file page visits by construction.
Any unreachable last writes or superseded visits leave exact historical
per-table write totals unverified. `reach_pages_written_bounds` gives the
sum of the `reach_*` last writes as the lower bound and adds superseded
visits and unreachable last writes for the upper bound. Both shares use all
page visits as the denominator. A failed attribution leaves the bounds null.

At redb 5.0.0 `tree_store/page_store/cached_file.rs:1045–1083`, rule 1
can flush the write buffer above 32 MiB with the store's 64 MiB cache.
`transactions.rs:2074–2155` also publishes a non-durable epilogue after
the durable commit. It can leave the buffered-commit flag set when the
next `Immediate` transaction begins. A cache miss can then run
`flush_buffered_pages` on the shared write buffer
(`cached_file.rs:841–856,954–1008`) and flush that transaction's dirty
pages before its header is published. The eviction counter includes
read-cache evictions. The trace uses the durable drain's stripe order
and header write to bound early writes from below. Same-transaction free
cancels the pending write (`page_manager.rs:2095–2105`). A later
writeback can reuse the offset or rewrite an in-place page, and the
committed roots preserve only the surviving version.
File growth can also sync the resized file mid-transaction before its layout
reaches the durable header (`page_manager.rs:2420–2431`). The trace records
the sync position separately from page visits.

After a completed worker and its report, the procedure runs M1, M5 cold load,
M6, M7 and K6 in separate containers under the same limits. It records the
result, exit, logs and container state under `results/measurements/`.
Each step copies the reporter's `production.validity` to `run_validity`.
An invalid verdict
changes all result fields ending in `label` to `diagnostic_of_invalid_run`.
The launcher exits 0 when the run reports `valid` or
`diagnostic_checks_passed` and all post-run steps succeed, 1 when the report
fails, its run identity differs from the worker receipt, or the run is invalid,
and 3 when the run passed its checks and a post-run step fails. The standalone
measurement procedure exits 4 on report/receipt `run_id` or `raw` mismatch,
before any measurement starts. The launcher reports the reporter and
post-run statuses separately, including when the report is unavailable.
M1, M5 and K6 use copies of the completed store in the
container. M6 builds and copies P2b's separate anchor fixture. M7 reads a
copy of the completed store and writes its replay into a separate setup copy.
The post-run procedure can be resumed with `run-spike2-measurements.sh`
with `NAME IMAGE VOLUME WORKER_RECEIPT REPORT NEW_EVIDENCE_DIR [ROW]`.
Pass a row name to retry one measurement. Each retry needs a new NAME and
evidence directory. The old NAME reuses the on-volume work paths, where
`create_dir` fails closed.

## P5-7 engine measurements

The optional `engine` feature brings in `deve-core` to exercise real commands
and views. Its testkit provides candidate diff limits, phase observations and
counters. The feature also enables P2d's store metrics. Build this package by
itself. Never combine it with a product build. The ordinary bench remains
the default binary.

```sh
DEVE_BUILD_COMMIT=$(git rev-parse HEAD) cargo run --locked --release \
  -p deve-proto-bench --features engine --bin p5 -- \
  tables --seed 182 --smoke --out /tmp/p5-tables-smoke.json
```

Use `a3`, `charge`, `covers`, `peaks`, `diff`, `hidden_order`, `tables`, `keystroke`, `nv1` or
`v1-rerun`. The launcher runs one child at a time, and
writes the combined JSON only after all cases succeed. A full run needs a release
build and a clean checkout at the binary's commit, and never writes over an
existing output. It cannot tell that a binary was built from changes since undone,
so build it from the clean checkout.

For D114, `p5 covers --seed 182` builds four signed stores. Each child makes
12,000 primary operations of one intent and undoes it 12,000 times.
In a line every undo after the first names its predecessor as parent.
In a fork all undos name the last primary op. The smoke uses 80 of each,
past both list limits. The child checks the exact heads, the visible result,
and how many log rows the load replayed. It counts calls to the index without
retaining one diagnostic record per question.

For the tree, `load.whole` covers reopening the store. For text it covers
the first document load after reopening. The peak growth in that window
excludes setup. The process high water mark includes it. The page cache is
left warm. Use the P5 image in a fresh container with CPUs 0 and 1, a
512,000,000-byte memory limit, no swap and an ext4 work directory.
The timing includes benchmark hooks. It does not measure CLI readiness.

While it runs, `<output>.cases.jsonl` holds one line for the run's identity and one
for each case, written when the case ends: its result, or its error. A failed case
does not stop the others. If one failed, the launcher exits 1, writes no output and
leaves that file, with everything that finished. A new run at the same output
refuses to start until the file is moved away. On success the output replaces it. Each store is generated in a
fresh temporary directory. A process peak includes setup and observation
overhead. The allocator reports bytes, Linux reports `VmHWM` in bytes and
Darwin reports `ru_maxrss` in bytes. Each child uses the production redb
cache. The per-child budget fields are bytes. The calibration uses 96 MiB
per cache, with the resident MAIN tree charged separately. These are
experimental settings. Reserve full runs (omit `--smoke`) for a quiet window.

All full P5 and P6 runs use the embedded `DEVE_BUILD_COMMIT` or the
prepared run's commit. Resolve `evidence/` under `<git common dir>/deve/`
in the source repository. Find that directory with
`git rev-parse --path-format=absolute --git-common-dir` from any linked
worktree. The runners share these paths and refuse occupied names. The
first publication for a commit stays in place. Missing Git metadata blocks
publication. Keep legacy files in place. The runners never import evidence
from Cargo's target directory.
Smoke and rehearsal paths remain relative to the workspace.

| Run | Default JSON |
| --- | --- |
| Full scenario, including plain `diff` | `evidence/{source_sha}/p5/<scenario>.json` |
| Full `diff --grid` | `evidence/{source_sha}/p5/diff-grid.json` |
| Smoke scenario | `target/p5-smoke/{source_sha}/<scenario>.json` |
| `diff --grid --smoke` | `target/p5-smoke/{source_sha}/diff-grid.json` |
| `nv1` or `keystroke` with `--rehearse` | `target/p5-smoke/{source_sha}/<scenario>.json` |

An explicit `--out` overrides the default. The P5 launcher rejects legacy
`target/acceptance/` destinations. Smoke runs and rehearsals also reject
destinations under shared `evidence/`. A smoke verdict covers only the
small workload.
The engine smoke tests use Python 3.11+ (`tomllib`
and `hashlib`) to check the matrix contracts and executable digest without
adding a Cargo dependency or writing to the acceptance path.

`command` records the launcher's argv, including argv[0]. `exit_code` is
the success code returned after the write. `child_exit_codes` records
observed statuses by case. Each scenario reports its sample unit in
`workload`. Top-level times are nanoseconds and peaks are bytes.
`allocator_peak` takes the maximum live heap across command windows,
including page reads and the post-redo cold load in `peaks`. The per-case
`allocation_peaks` in `charge` cover the commit or the maximum over Move,
invisible Move, Undo and rollback. Tree export and the separate two-map
control retain their own reports. Resident data counts in each window.
`allocator_run_peak_including_setup` takes the maximum of the children's
`allocator_run_peak_bytes`. It and `vmhwm.bytes` include setup and validation.
In `nv1` and `keystroke` the corpus setup runs in another process, so the
peak does not contain it, as `allocator_run_peak_scope` says.
`shadow_oracle` is not a constant: the store has no getter, so the worker
counts the oracle's walks in its measured calls. A run with one walk fails.
`joint_peak` measures the failed trial with the preview live, by tree case.
`phase_timings` and the replay entry in `diff_trace` use JSON Pointers
into `cases` to avoid duplicating detailed reports.

- `a3` compares its log rows with six counts, scan then feed for the judging
  replica, the command and the read. They were derived before any run; the
  derivation is beside them in `a3.rs`. A full case reads the table, a smoke the
  formula. `--mutant wrong-pin` adds one to a stale count and must fail.
  The stale path retains one saved B and deliberately misses a publication
  before checking the live proof and reloading the tip. Only the tip read
  is timed in `reads`. The saved B read still counts toward view hits and
  the live proof is checked before starting the timer. Each measured append
  must produce one load with an old proof. Command scans on that path include
  the single tree row. Violation checks and the warm replay/log-read gate
  include warm-up. Hit minima, timing samples and pins cover measured appends.
  With `--smoke --seed 182`, each of `--mutant forced-cold`, `--mutant warmup-read`
  (one cold fixed read during warm-up) and `--mutant drop-stale` (evict the
  last stale entry before the tip read) must fail.
- `charge` compares replica charges with heap freed on dropping a separately
  loaded replica. It measures one MAIN commit with 1, 3 or 10 live branch
  views. The tree cases report the MAIN view (`main`) and the judging tree
  (`judging`) apart. The judging tree has no charge, so it has freed bytes
  only. Every op of these fixtures is on MAIN, so the judging copy and the
  MAIN view hold the same ops. An op private to another branch would be in
  the judging copy only.
  The tree test measures the actual Events phase and a separate
  two-map copy control. The failed two-op trial uses the testkit writer cut
  to keep a real tree preview alive across restore.
- `peaks` consumes inline receipt data and fetches all omitted pages.
  After timing, `repeated_missing` validates inline bytes or re-reads one
  64 KiB page at a time, dropping it before fetching the next. Page cuts
  may split any field. The fixture has four singleton frontiers, empty
  surviving segments and fixed 233-byte hunks. The reader checks both
  counts and each splice, then frames each hunk with the original header
  for the ledger's complete-value decoder. Every index, deleted ID and
  anchor must match, including across page cuts. Truncation and trailing
  bytes fail. Validation retains one page and one hunk at a time.
  The smoke case uses 1,025 hunks to exercise paging.
  The preflight transient peak includes the temporary ID set and other
  scratch space. The extra admission-record reads on public reach queries
  are inferred from the checks for distinct IDs. The public API supplies
  no direct counter for those record reads.
- `diff` takes its pair as `--d-max` and `--w-max`, one of the grid's nine, and has
  no default. It adds two forced fallbacks. `--grid` sweeps all nine pairs of D in {1000, 3000, 10000}
  and W in {10⁶, 10⁷, 10⁸}. Smoke grid uses D in {16, 48, 160} and W in
  {100, 1000, 10000}, running `joint`, `shifted` and `probes` for each pair.
  The engine discards the search trace. Its trace fields come from a
  separate call to the same diff on identical strings before store setup.
  Command phases come from the real stale whole-draft edit with C extended
  by one trailing character. The trace case replays converted events and
  compares consecutive changed transaction snapshots. A full run needs the eight
  files of `traces.sha256`, in this crate's `traces/` or in `--traces DIR`. It
  checks them before the first case and fails if one is missing or differs. A
  smoke replays the first three transactions of `tests/fixtures/sequential.json`.
  See [P5-7](../../docs/work/2-p5.md) for the input pins. The seven exact
  replays must match `endContent` in trace order. Only A2 uses B1's
  agent-ascending order for timing. Its transaction images must match
  a second replay's fixed digest and its terminal mismatch stays visible
  in `trace_replays`. Read `fallback_share` for all eight workloads and
  `matched.fallback_share` for the seven that match the exporter. A smoke
  prefix has no end check and a null matched share. The per-pair distances
  and timings cover all eight inputs. The trace process peak includes the
  replay state and A2's 102,720-byte digest buffer. Only the synthetic
  command cases measure the diff working bound.

  The grid-only `shifted` case transforms `a^n` into `b^k a^n c^k` with
  k = 128 (smoke 4) and n = ⌈W_max/k⌉ + k. Neither end trims. The length
  gap 2k fits every D_max and rules out success before round 2k.
  For t = 0,…,k−1 in round k+t, diagonal t−k can enter the run at (t,k).
  Its down predecessor spent t deletions and k−1 insertions with no matches.
  Its right predecessor either does not exist or already reached the end
  of the base on the preceding long snake. This charges n−t matches per
  diagonal until stopped. Their sum alone exceeds W_max by round 2k−1.

  The second grid-only case, `probes`, transforms `b^k a^n c^(D-k)` into
  `a^n`. Write D and W for the two limits and T(d) = (d+1)(d+2)/2.
  Neither end trims. The length gap D passes precheck and delays success
  until at least round D, diagonal D. Since n > D, all rounds have full
  width. The search charges a probe even for a diagonal with no point.

  With fewer than k right moves, the base still points into the b prefix.
  At d = k+j the diagonal k−j has k right and j down moves. Its right
  predecessor reaches (k−1,j) without matches. Its down predecessor is
  absent for j = 0 and otherwise has already exhausted the draft. The
  probe therefore reaches (k,j) and matches n−j scalars. With more than k
  right moves a reachable point has already exhausted the draft, so no
  other probe adds matches. The diagonal is j places before the end of
  round d, hence its one-based probe number is T(d)−j.

  Use r = 1 for W ≤ T(D), otherwise r = max(2, ⌈W/16,000,000⌉).
  Put t = r−1 and take the largest 1 ≤ k < D with k+t ≤ D and T(k) < W.
  Set P = T(k+t)−t and n = max(D+1, ⌈(W+1−P+r·t/2)/r⌉).
  Including probe P, work before its snake is A = P + t·n − t(t−1)/2.
  For every grid pair the parameter test checks A ≤ W < A+n−t,
  10P ≥ 9 min(T(D),W) and n+187 ≤ 16 MiB. Thus v1 refuses a snake
  unit on that diagonal before success or the next round. When r > 1
  the earlier snakes interleave with the last r rounds of probes.

  The trace combines both units. `probe_units` and `snake_units` are
  derived from the construction and checked against the stopping round,
  diagonal and W. For `shifted` the corresponding probe is T(k+t)−k.
  For both shapes a refused probe would fall short of A, and a completed
  snake would cost at least A+n−t. Snake units equal actual W less probes.
  Any shortfall or stop other than `WMax` for either shape aborts publication,
  as exercised by `diff --grid --smoke --seed 182 --mutant cap-w`.

  Grid `worst_search_ns` selects the slowest command search that exhausted
  the pair's W. A slower unsaturated run appears under `slowest_observed`.
  Plain `diff` reports its slowest observed search. Each time carries its
  case, trace W and stop reason, ns per actual W, and absolute search and
  command heap peaks. `working_peak_bytes` subtracts live bytes at middle
  entry from the larger of the middle and search peaks.

  `spec_rounds_bound_bytes` (also `rounds_bytes`) is 4 min(T(D),W).
  `middle_bytes` counts four bytes per middle scalar. `excess_over_spec_bytes`
  is the positive part of the working peak minus those two terms.
  `working_bound_bytes` adds `round_metadata_bytes` to their sum. Capacity
  is recomputed from the trace. v1 pushes only completed rounds, so the
  count is d_stop for either fallback or d for success. On the pinned
  64-bit build the vector starts empty, allocates four slots on first
  push and doubles thereafter, at 24 bytes per slot. Precheck has no
  working window. Every search past the precheck, at both scales, must have a measured
  peak within the corrected bound. `--mutant inflate-peak` raises the
  measured `joint` peak above it and must prevent publication.
- `hidden_order` counts visible intruders in the slot, with one additional
  hidden target, and times the list since the base (D93): the `Since`
  phase, and apart the `SinceNamed` phase when a refusal needs names.
  Each command must make one list call; a `--merge` commit makes no named
  call. The cases are named by what the list does. In `tail` (a linear
  history) it rebuilds from a critical prefix inside the base, so a refusal
  asks for names. In `whole` a concurrent root leaves only the empty
  prefix, so the list rebuilds the whole history, names every run, and a
  refusal asks for no names.
- `tables` measures a synthetic signed history, validates answer digests
  across the rebuild, and reports redb table statistics, a single signed
  append’s writes and rebuild writes.
  M7 assigns final writes to durable owners. Rewritten pages and unreachable
  last writes remain separate from the per-table figures.

Times are monotonic nanoseconds. `ns` and hook counts include nested phases.
`exclusive_ns` subtracts child intervals. `peak_bytes` includes nested high
water marks, `peak_growth_bytes` subtracts live bytes at entry and
`peak_over_end_bytes` subtracts live bytes at exit. Repeated phases sum
durations and counts and take maxima of peaks. The writer interval runs
from the first observed point through Commit End. `BuildAndLookup` starts
at SavepointAfter and stops at preflight, refusal restore or receipt.
`TreeRebuild` spans RestoreAfter to RestoreTreeInstall.

### The rerun at the signed limits

`v1-rerun` runs the diff's tests, the differential against the oracle, the Python
reference and the plain `diff` scenario on one commit, and writes `v1-rerun.json`. It
requires each test by name, since Cargo exits 0 when a filter matches nothing. A full
run checks the checkout again after the tests, which compile it.

The full run reads both thresholds from `DiffLimits::V1` (D136). It rejects
either command-line limit even if the values match. Each expected Rust test
must appear once and pass. Extra tests also fail the check. The smoke compares
the list with the matrix, including `engine_diff_constants`. It needs both
`--d-max` and `--w-max`, always says `signed: false`, and leaves out two steps
that take about a minute each.

In a full run both pressure cases (`joint` and `largest`) must stay within
512,000,000 bytes and one second of writer hold each. The rerun checks
the two readings and their maxima before publishing a pass. Inspect
`diff.json` and the rerun's journal if the calibration fails.

### Spike 2 through the engine

Run `keystroke --seed 182 --smoke` or `nv1 --seed 182 --smoke` with the same build command as above.
Setup runs in a separate process. The small corpus has two synthetic
traces, six short hot documents, 24 cold documents and one peer import.
Four people and eight agents run for 2 s of warm-up and a 24 s window.
Bursts have 12–20 keys and always end in undo and redo if time allows.
Each smoke cache gets 96 MiB. Both scenarios support the same controls.
`--mutant drop-viewer` skips a key update, `--mutant replace-block` adds a
deletion to a whole draft and `--mutant extra-answer` double counts an
answer. `--mutant shadow-oracle` turns the store's shadow oracle on,
`--mutant lose-history` dates each hot document's first version at the
window's end, so an agent finds no version at its staleness, and
`--mutant panic-generator` makes a generator panic. Each must fail before
writing the file.

For full observations, first run the P2d setup in a fresh directory
with the pinned traces. Both judging and views get 184 MiB each
(192,937,984 bytes) as run settings only. Override either in bytes with
`--judging-budget` or `--view-budget`. Zero is valid.

```sh
cargo run --locked --release -p deve-proto-bench --features metrics \
  --bin deve-proto-bench -- spike2-setup --backend ledger --seed 182 --out-dir "$CORPUS"
DEVE_BUILD_COMMIT=$(git rev-parse HEAD) cargo run --locked --release \
  -p deve-proto-bench --features engine --bin p5 -- keystroke --seed 182 \
  --corpus "$CORPUS" --out "$OUT"
```

The launcher copies and hashes the four prepared files. It checks the
signed frame streams and request plan against the official P2d run.
The measured process opens only the copy. Its peak includes recovery,
initial reads, recording and validation. Corpus generation is excluded.
The full schedule has 120 s of warm-up, 30 minutes of measurement,
five imports and one cold open per second. It includes three undos and
no redo at this seed.

People use published MAIN document heads at sync. Between syncs they
chain on their own receipts. A generator queues the previous sequence
number even if the receipt is pending. The FIFO writer replaces it with
the exact op ID. `own_ready` and `own_pending` compare receipt return with
the next scheduled time. `previous_pending` also counts independent sends.
Redo targets the undo receipt even across a sync. After a control, a key
that still lacks a length waits for publication and syncs. The schedule
never moves. Agents draw stale snapshots for blocks and chain small
edits on the block. A long branch uses the warm-up snapshot and leaves
that chain intact.

Both scenarios shuffle block identities within each class on separate
seed-182 streams (`p5-block`, `p5-long`). The first floor(n/2) use whole
drafts. The others and all small edits use splices. No schedule, content
or staleness draw is consumed by this split. Published snapshots pair
heads with a cheap clone of the viewer rope. The generator inserts the
block into that exact base before offering the request. Draft time includes counting the actual scalar length delta
for trace validation. The open-loop clock still starts at the scheduled time, so
it includes a slow generator. Engine call time excludes draft building.

Any other recorded refusal fails the run, as D90 says, but at its end: it is kept
as a finding with its code, class, client and time, and the client goes on as after
a conflict. The case's result, with its `findings`, stays in the `.cases.jsonl`
file; there is no output. Everything without a recorded refusal (a field error, an
unrecorded answer, an engine error) stops the load at once, and so does a redo
whose undo was refused, which has no target. The full plan has no redo.

Merge is always off. A recorded `BaseConflict` has a durable receipt
and no viewer completion. The client never retries it. It refreshes its
view or continues on a queued successor. A queued command whose base is
the refused command itself keeps its time, class and content and takes
current heads at dispatch. Commands in other documents, and commands that
chain on such a successor, keep their own bases.
Insert positions clamp to length, deletes to the last start that fits.
A queued whole draft is rebuilt on those heads before the engine call.
Its client time includes both builds. The first successor starts the
new chain. Undo targets the same intent and affects surviving commits.
If all members were refused, the engine answers `EmptyUndo`, a finding. Redo needs
a real undo receipt. Every planned slot must be filled once and every
client must have offered = committed + refused.

One engine switches testkit signing devices between clients. Each session
binds to its own device. Imports keep P2d's interactive priority, 256-frame
offer, 64 KiB and 4 ms soft limits, with the first frame unconditional.
The product slice starts its timer inside the transaction. P2d starts it
before opening the transaction.

Every hot subscription receives the same batch. The writer checks all
copies against the commit, applies each text delta once to a rope and
checks every final rope against an engine read. Latency runs from the
scheduled key to that rope update. P2d groups use scheduled times and
actual import intervals, inclusive at both ends. Empty groups are null.
`keystroke_writer_queue` starts at the generator's send and ends at writer
dispatch. `keystroke_command` covers the engine call. `keystroke_return`
starts at the schedule and ends at command return. `keystroke_after_return`
ends at the viewer update. The 16 ms p95 and 600 MB process peak are
references only.

Keystroke phase samples are inclusive totals per committed window key,
zero for an unused phase. Authorization covers the grant read and selection, including
eligibility, maximal grants, tie-breaking and refusal details. For aliases
it covers one grant read and both applicable branch checks after CAS.
Session binding, control target discovery and witness construction are
outside this interval.

#### In P2d's container

`run-p5-container.sh` runs `nv1` or `keystroke` where P2d's official run was: a fresh
clone at the commit, a named ext4 volume, setup in a process of its own, then
768,000,000 bytes, no swap and CPUs 0 and 1. It needs Docker Desktop and `jq`.
Full runs also need Python 3 and hard links in the evidence directory for
exclusive publication. The memory is `MEMORY` in the script, and `P5_MEMORY`
replaces it for one run. Each run records the value it started with, and the
checks after it compare both Docker's
limit and the kernel's with that record.

```sh
crates/deve-proto-bench/run-p5-container.sh prepare . "$COMMIT" crates/deve-proto-bench/traces "$DIR"
crates/deve-proto-bench/run-p5-container.sh run "$DIR" nv1 rehearsal
P2D_AC_POWER=yes P2D_NO_POWER_AUTOMATION=yes \
  crates/deve-proto-bench/run-p5-container.sh run "$DIR" nv1 full
crates/deve-proto-bench/run-p5-container.sh remove "$DIR"
```

- `prepare` times nothing, so it can be done before the quiet window. The image's
  build checks the commit and the traces. The corpus comes from the `metrics`
  build, as P2d's did, and `p5` from the `engine` build.
- `full` runs P2d's host preflight first. Before the load, `full` and `rehearsal` run
  P2d's saturating single writer for 20 s (`saturation.json`; P2d's official figure is
  1,058 commits a second). The imports are mostly commits, so a slower disk shows
  there, and no time compares with P2d's without it.
- Each run's results, a failed run's too, are copied to a new directory under `DIR`, and
  Ctrl-C stops the container first. After a full run come P2d's checks of the host: no
  gap in the Low Power Mode samples, both power profiles off, the container's limits.
  Only then is the output copied to `evidence/<commit>/p5/`, never over an
  existing one, with the host's and the cgroup's files in `<scenario>-container/`.
- After a zero exit, the runner checks the exported report before marking the
  container as copied. If export fails, recover the stopped container's results
  by ID before `remove`. Look in the run's `containers.*/results/` for files
  that could not be moved into the run directory. A complete export can still
  fail the resource checks. `remove` only removes containers with verified
  launch and export records. Inspect any
  leftover `.json.part`, `.json.cases.jsonl` or `<scenario>-container/` before retrying.
- `rehearsal` is `--rehearse`: the real corpus, all its digest checks, and P2d's
  diagnostic load of 60 s and 3 minutes. It tries the path and is no evidence.
- **What still differs from P2d's run:** the measured process works on a copy of the
  corpus, made inside the same container, so the copy's page cache starts in the
  run's cgroup, and the launcher stays in it. The kernel can reclaim the cache.
  `cgroup` in the case has the cgroup's counters at the load's start and end, which
  tells the copy's share from the load's, and `cgroup.txt` those at the end. `VmHWM`
  is the measured process alone. The views have 184 MiB that P2d did not have.

#### Stale commands and comparisons

`counts` separates the whole run and the measurement window. Each block
class has an aggregate and two encoding rows. `refusals` groups whole-run
timings by class, encoding and receipt sub-code. Only committed keys
enter viewer groups. `nv1` also reports `latency.stale` for the window,
with commits and refusals separate. `samples` counts committed stale
commands there. Nearest-rank percentiles that select the last sample
are listed in `maximum_at_percentiles`.

Each edit base consists of actual document heads or one own op.
At dispatch the last published engine heads are current because only
the single writer updates hot documents. A stale edit lists the runs
since B from C's replica (D93); B is not replayed. Its `Since` phase,
with `SinceNamed` when the answer needs names, is the older version.
A stale edit needs both that phase and a dispatch head check. Controls
use the head check alone and have no list. The send-time estimate can disagree after queueing or
receipt resolution. Both directions are counted. Rebased commands have
no matching send estimate.

`scheduled_to_return` ends at command return. `command` brackets only
Engine::command. The diff sums trim, slide and replay. The engine point
trace must show all three, one diff call, no middle collection and no
search or backtrack. The block adds at most 4,096 scalars. Trim preserves
the length difference, ruling out precheck. Only one-sided remains.
The constructor pair (10,000, 100,000,000) is never consulted. Use
`diff` for search. Trial excludes signing. Rest includes request lookup,
comparison, preparation, preflight, receipt, publication and other
unassigned engine time. Sum durations per command before comparing
totals. Percentiles are not additive.

The launcher reads the pinned P2d artifact outside the worker. Compare
`baseline.groups` with `baseline.engine_viewer` for the same window,
all ages and encodings, through the viewer update. P2d has no stale-only
agent samples or agent return times. Engine authorization,
signing, testkit observation, refusal, rebasing and separate view memory
change the workload. Smoke only exercises the path.

#### Lag, writer time and harness memory

`lag` splits every command of the run, refusals included, from its
schedule to its return: schedule to wake, wake to send, send to writer,
the writer's preparation and the engine call. The parts add up for each
command and for the sums. `generators.*.max_send_delay_ns` is each
generator's largest delay. `queues_high_water` and `depth_at_schedule_end`
give the levels, and `drain` the time from the schedule's end to the last
return. `writer` splits the writer's whole span into waiting, engine
calls, peer slices and the harness's own work.

A generator, the cold reader, the import streamer or a relay that fails
stops the run at once. The error names the first reason, then the queue
depths and the age of the oldest waiting command. No depth is a limit.
The receipt checks and the event checks run after the viewer's time is
taken.

`harness_memory` gives the viewer ropes, the cold reader's cache and the
whole drafts queued at their high water. `snapshots` and `recorder` give
the other two parts. The process peak contains all of them. They are
estimates and nothing is subtracted.

#### Full-scale storage estimates

On this 64-bit build 29,941 slots × 248 B plus 611,735 peer times × 8 B
take 12,319,248 B. The lag table copies at most 48 B per key after the run. Refusals also retain their reason strings. A reusable
sort buffer takes 239,528 B. The cold reader keeps 1,920 records
separately.
Frames, receipts, events and phase maps are released as the writer runs.

At the P2d window mean, 12 s × 28,160 / 1,800 gives about 188 versions.
With eight predecessors, eight current handles and eight warm handles,
212 snapshots × 40 B take about 8.5 kB, including 8 B per rope handle.
Budget roughly 196 × 4 × 1 KiB for old copy-on-write paths assuming four
nodes per edit. Estimate warm text at 1.26 MB using 843,256 trace
scalars × 1.05 B, six 35 KiB short texts, 61 warm blocks × 2,560 B
and about 1,537 key bytes. Allow another 1.9 MB if warm text stops
sharing with current versions (70% leaf occupancy plus internal nodes).
This estimates about 2.7 MB extra. The eight live ropes come on top: P2d
measured 31.6 MB of live heap for building them. Bursts, splits, multi-run controls,
frontiers, queued flat drafts and allocator overhead can change the peak.

## P6 part 9: the wire driver

`wire` drives a product `deve host` over `deve.v1` with spike 2's people and agents
([2-p6-9.md](../../docs/work/2-p6-9.md), "The wire driver"). It links nothing of the
host. `load` is run A, `writer` run B, `ready` run C and `idle` run D.

```sh
cargo build --locked --release -p deve
DEVE_BUILD_COMMIT=$(git rev-parse HEAD) \
  cargo build --locked --release -p deve-proto-bench --features wire
# The corpus, once: spike2-setup --backend ledger --seed 182 --out-dir "$CORPUS"
target/release/wire load --corpus "$CORPUS" --work "$NEW_DIR" \
  --host target/release/deve --out load.json \
  --memory-limit 512000000 --peak-line 400000000
```

- `--people` and `--agents` (4 and 8), `--warmup-secs` and `--minutes` (120 and 30).
  `--smoke` is seconds of a small load. A run that is not a smoke needs a release build
  with `DEVE_BUILD_COMMIT`, and never writes over an artifact. The shipped host takes
  four connections, so more clients need a host built for them.
- `--memory-limit` and `--peak-line` are recorded. They set no limit: the container
  does. `peak_line_verdict` in the artifact says `passed`, `missed` or `not judged`.
  On Linux R2 uses the highest `VmHWM` of the host's readings through the independent
  reads after the unlock. A completed load can miss the line and still exit zero.
- `--work` must not exist. It gets a copy of the store, checked against the setup
  record, the device key of the corpus's first person and the host's runtime directory.
  The host's log is `host.log` there.
- With the host in a container of its own, `wire prepare --corpus DIR --work NEW_DIR`
  makes the directory on the shared volume and prints the repository to pin. `load`
  then takes `--attach PID` instead of `--host`, and needs the host's PID namespace to
  read its binary and its memory. It stops unless the socket's listener is that PID.
- For H12 add `--key-evidence EXE --joint-out NEW_FILE` together. Build the owner
  example separately with `cargo build --locked --release -p deve --features owner --example key_evidence`.
  The driver calls `seal17` on a fresh file in the private work directory before the
  workload. After all subscriptions have caught up, and before closing the same
  workload connections, it calls `open17` once in another process. A `repo.status`
  on each socket before and after the unlock checks both repository and instance.
  Use two new output paths, also for a smoke. The example uses the public P4 fixtures and
  takes the OS account's normal unlock lock, even on a smoke. No owner key is needed.

The H12 record repeats the load's build, host SHA-256, workload and command. It adds
`inputs_sha256.owner_binary`, `owner_fixture` and `load` (the final load JSON), both
PIDs, the two connection counts and `workload.log_n`. The load also counts these
host readings in its peak. The load's `memory.period_ms` is the cadence outside
the unlock. The joint record gives the pause within it. Before publication the
runners compare the two records' sample counts, RSS maxima and (on Linux)
high-water marks. Both runners write `host-features.txt` (the server
without default features on Linux, the default build on macOS).
Each item of `samples` holds `begin_ns` and `end_ns` on one
monotonic clock from owner launch and the paired `host_rss` and `unlock_rss` in bytes.
Linux reads both `/proc/PID/status` files and records `host_hwm` and `unlock_hwm`
separately. macOS uses one `ps` for both PIDs and leaves the high-water fields null.
There is a 2 ms pause before each pair. Discard a pair the owner exited during.
On Linux the owner can release its address space before the parent sees its
exit. A missing owner reading with all seven fields of `/proc/PID/statm`
zero ends sampling. The runner still waits for successful exit and refuses
the run if a reading returns. This never contributes a zero to the peaks.
`host_peak` and `unlock_peak` are maxima of the two RSS columns during this window.
`joint_peak` is the largest **row sum**. Samples can miss a short peak and the two
reads can differ in time by up to the recorded interval. The sum counts pages shared
by the processes twice. R2 uses the host alone.

A command counts as resolved once a viewer has published its op, so a generator never
takes a version that lacks its own edit. `latency.answer` is from an op's scheduled
time to its receipt, `latency.viewer` to the push that shows it, and `samples` their
number. Both, which the rows are judged by, are of commands that committed: a refusal is
quick and commits nothing, so it is apart, in `answer_refused` (and
`answer_refused_from_send`). Every client writes as the host's one author (D103).
`latency_judged` says the row judges `answer` and puts the viewers' p99 beside it:
answers can be quick while the viewers are far behind.

A command is published by its first viewer push, so at `done` the streams can still be
behind. The first agent's connection, which watches nothing, then reads each hot
document's version, and each watching connection reads on until its documents are at
those versions: until they are equal, not until the stream is quiet, which a long write
also makes it. The settle deadline bounds the wait. `catch_up` records, for each watching
connection, the documents behind at `done`, the pushes received after it and the time to
the tip.

Beside the typing, as in spike 2, both on the agents' connections, which watch nothing:

- **Cold opens:** a second apart, over the agents in turn, each `stream.open`, its
  snapshot installed, `stream.close`. The documents are drawn as spike 2's reader draws
  them. The driver keeps no cache.
- **Imports:** the corpus's import frames, each trace at its sixth of the window, as
  `entry.submit` on the last agent's connection, one entry in flight. An entry has at
  most 64 frames and 64 KiB: it is one transaction on the host's engine thread.

`keystrokes_by_import` partitions measured keystrokes by their scheduled time.
`during` means the time falls in at least one import, including both endpoints.
`outside` takes the complement. Each reports committed answers from the
schedule and from send, their wait before send, and viewer delays from the
schedule. For each series, `ns` is the distribution (null for an empty
sample) and `over_16ms` counts values strictly above 16 ms. A refused
request still contributes to the original all-request wait summary. A late
send keeps its original group. The partition describes overlap and cannot
identify a cause.

The load fails on a refusal other than `BaseConflict` (an `EmptyUndo` to one of the
plan's undos is counted), on an entry that does not commit whole, on a reset stream, on
a cold open or a frame missing at the end, and if a watched or an imported document
differs from what it should be.

At the end, every connection at once sends a `doc.edit` of nearly a message's limit into a
cold document of its own, and then each reads that document's snapshot. The artifact's
`stress` starts with the last sample of the load. On Linux `memory.host_high_water`,
which R2 judges, is the highest `VmHWM` of all the host's readings up to that sample,
those that get no pair with the unlock's included, and `stress.host_high_water_before`
is that sample's own, which is no higher. A reading without `VmHWM`, or with zero,
fails the run. The runner checks the highest against the requested line and the
reported verdict. Only the subsequent stress activity lies outside R2. The host's
interleaving affects its peak.

The artifact is written before this step, with `stress_error` "did not finish" and
`exit_code` 1, and again after it: a host that dies in the step takes, in a container,
the driver with it, and the load's figures are already there. What goes wrong at the end
check, the step or the host's stop is in `check_error`, `stress_error` and `stop_error`.
`void_because` says why a run does not count although its figures stand there: a failed
load, a last step that failed, was refused or did not finish, a host that did not stop.
A run that has failed drops the calls still waiting, so a host that stops answering ends
it, `--settle-secs` (60) after the window.

### Runs B, C and D

During setup the driver writes a new `ledger.redb` and syncs its
data after each 8 MiB, including the final partial batch (D137 (6)).
Allow space for a full copy on disk. This applies to the pristine
input, a stopped run chosen with `--from` and C's private copies.
For `--from` it checks the pristine file against the setup record
and the new copy against the earlier run's ledger. Keep both inputs
unchanged. The setup copies only the ledger data file. The product
host's commit and sync policy stays the same.

Each takes `--corpus DIR --work NEW_DIR --host DEVE --out FILE` and works on a copy of the
pristine store. `--from WORK` takes the store an earlier run left in its work directory
instead (B and C run on A's store). `source_sha` is the driver's build commit and the
host is recorded by its digest only, so build both from one commit: `run-wire-rows.sh`
does. Outside a smoke a run does not write over an artifact, and `full` is a run with the
plan's sizes on its corpus. `--host-cpus LIST` (Linux) starts the host under `taskset`.
`placement` records that list, the CPUs the host and the driver ran on, and the cgroup.

```sh
target/release/wire writer --corpus "$CORPUS" --from "$A_WORK" --work "$B_WORK" \
  --host target/release/deve --out writer.json
target/release/wire ready --corpus "$CORPUS" --from "$A_WORK" --work "$C_WORK" \
  --host target/release/deve --out ready.json
target/release/wire idle --corpus "$CORPUS" --work "$D_WORK" \
  --host target/release/deve --out idle.json --latency-out transfer.json
```

- **`writer`** (NV2): `--runs` (3) requests, each a `doc.edit` of 10,000 inserts at one
  position, the most that one plans (D137), with text that makes the request exactly
  16 MiB, sent in 64 parts, each on a cold document of its own. Beside each, a one-character
  `doc.edit` every 50 ms on another document and a new connection every second.
  `requests[]` records the encoded bytes, the text's bytes, the base's heads and the
  digest. After them, alone, a control: one insert more at the same size on one more cold
  document. It must be refused with `TooManyChanges`, with no op and unchanged heads, and
  `request.status` must give the same receipt (`limit_control`). No latency has it.
  `latency.before` holds the commands answered before the request began, the baseline,
  `sending` those while the parts went, `settling` those due or in flight between the last
  part and the answer, and `after` those due later, which what was held back goes ahead
  of. A refused or late command or connection is recorded and does not fail the run. The
  run fails, after the artifact is written, if a request does not commit, if the control
  does not hold, if a sender
  stops because it cannot reconnect, or if a request has no committed command before it
  or while it settled (`requests[].refused`, `requests[].gave_up`, `failed`).
  `longest_ns` counts the refused ones too. A connection closed while the engine settles
  keeps its slot until the engine sees it close, so new ones are refused until then.
- **`ready`** (H11, D45): `--samples` (5) starts after each kind of cut commit. The
  product never sets redb's `quick_repair`, so `wire hold` makes both: one empty-effect
  commit, then `SIGKILL` with the store open. In `repair_modes`, `full` and
  `quick` identify the last commit setting (off and on). Each start checks
  the recovery bit, the two-phase flag and the absence of `ledger.sums`.
  Once per setting the driver opens a separate copy. D119 requires
  full-repair callbacks for both copies. The remaining samples have a
  null callback count. The driver reads the file through before starting
  the clock. It does not measure how much stays in the OS page cache.
  Time runs from launching the host to its first answered `hello`.
- **`idle`** (Q7): the host's resident memory with 0 to `--connections` (the host's
  limit, 4 as shipped) idle connections, `--settle-ms` (2000) after each, and what it says to one more. With
  `--latency-out`, a second connection then sends the parts of a 16 MiB request and
  aborts, again and again for `--transfer-secs` (60), with the small commands beside it.

### Run A in containers

`run-wire-container.sh` puts the host in a container of its own (512,000,000 bytes, D104, no
swap, CPUs 0 and 1) and the driver in a second one on the other CPUs, on one named ext4
volume, with the host's PID namespace. It needs Docker Desktop and `jq`.
Full wire runs, including native runs, also need Python 3 and hard links in
the evidence directory for exclusive publication.
`WIRE_MEMORY` and `WIRE_PEAK_LINE` (400,000,000, R2) replace the two figures for a run,
and the artifact records them, both containers' cgroups among `container_config`. Such a
run is a diagnosis: `full` with either figure changed publishes nothing. What it
shares with `run-p5-container.sh` (the records of the host, the power samples, the
limit's check, publishing) is `container-common.sh`, and both check an evidence run with
P2d's rules.

```sh
crates/deve-proto-bench/run-wire-container.sh prepare . "$COMMIT" crates/deve-proto-bench/traces "$DIR"
crates/deve-proto-bench/run-wire-container.sh run "$DIR" smoke
P2D_AC_POWER=yes P2D_NO_POWER_AUTOMATION=yes \
  crates/deve-proto-bench/run-wire-container.sh run "$DIR" full
crates/deve-proto-bench/run-wire-container.sh remove "$DIR"
```

On Linux run A uses the server build (`--no-default-features`). The owner example
runs in the driver's container outside the host's memory limit. The runner checks
both records and on `full` publishes `p6/ipc_host_tail_latency.json` and
`p6/linux/ipc_joint_unlock_measurement.json`. A failed command, fewer than two usable
pairs, a failed load or stress, a host that did not exit with 0, a digest mismatch or a
wrong peak stops publication.

A run leaves its store in `DIR/<run>/work`, which `--from` takes. The store is copied
once the host has exited with 0, and the volume keeps the run until the copies of its
artifact and store match. A run that passed writes the digest that the store's copy was
compared with to `DIR/<run>/store.sha256`, and a published one has that file among its
records. The host's cgroup is in the
artifact before and after the last step. `full` is D40's 12 clients, and the shipped host takes four: it needs the candidate
build of [2-p6-9.md](../../docs/work/2-p6-9.md), section 4.

### Runs B, C and D through their runner

`run-wire-rows.sh` ties each artifact to the commit and to the host binary's SHA-256, and
publishes it under `evidence/<commit>/p6/linux` or `macos`.

- **linux** takes the `DIR` that `run-wire-container.sh prepare` made, so run A's image and
  volume. One container with the memory limit of A's host (`WIRE_MEMORY` replaces it), no
  swap; it holds the driver too. The host is on CPUs 0 and 1, the driver on the others.
- **macos** builds `wire`, `deve` and `key_evidence` from a fresh clone at the commit and
  records their digests. For H12, `joint` runs the same load natively from the pristine
  corpus. Only its `ipc_joint_unlock_measurement.json` is a macOS row. The companion
  `load.json` stays with its evidence. Nothing limits or places the processes.

`FROM` is a run directory of run A, whose store the run starts from: `full` needs it for
`writer` and `ready`, on macOS too. For `full` the store there has to have the digest that
a published full run A of the same commit names, in
`evidence/<commit>/p6/ipc_host_tail_latency-container/store.sha256`. A smoke
compares it with the directory's own `store.sha256`. The driver's own `--from` compares
only its copy with the file.

```sh
crates/deve-proto-bench/run-wire-rows.sh linux "$DIR" writer smoke
P2D_AC_POWER=yes P2D_NO_POWER_AUTOMATION=yes \
  crates/deve-proto-bench/run-wire-rows.sh linux "$DIR" writer full "$DIR/full-…"
crates/deve-proto-bench/run-wire-rows.sh prepare-macos . "$COMMIT" crates/deve-proto-bench/traces "$MAC"
crates/deve-proto-bench/run-wire-rows.sh macos "$MAC" joint smoke
P2D_AC_POWER=yes P2D_NO_POWER_AUTOMATION=yes \
  crates/deve-proto-bench/run-wire-rows.sh macos "$MAC" joint full
P2D_AC_POWER=yes P2D_NO_POWER_AUTOMATION=yes \
  crates/deve-proto-bench/run-wire-rows.sh macos "$MAC" writer full "$DIR/full-…"
```

`tests/wire_smoke.rs` builds the product `deve` under `target/product` and runs each
command on a small corpus, with a synthetic trace to import, so it needs no download. A second
test sends scripted commands through the driver's client, for what the load reaches only
by chance: a `BaseConflict`, the rebase of the command that named the refused one, and a
redo whose undo was refused. A third stops the host (`SIGSTOP`) under a load and wants
the artifact all the same.

```sh
cargo test --locked -p deve-proto-bench --features wire
cargo clippy --locked -p deve-proto-bench --all-targets --features wire -- -D warnings
bash crates/deve-proto-bench/tests/wire_joint.sh
```
