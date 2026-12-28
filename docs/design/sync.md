# Peer messages after Open

[Phase 5 §7](../work/5-sync.md) defines the exchange. [Vectors](../../experiments/sync-model/wire.jsonl)
fix the JSON spellings. Run `python3 -B experiments/sync-model/wire.py` to reproduce them.
One text push names the method as in §7. Data parameters include the binding, source lane,
sender number m and optional reply alongside the method’s own fields. Credit has only binding, lane and
through. Stop and Abort apply to the connection. Omit absent options, including a slot's received.
P6 decimal strings carry counts, indices and timestamps. Frame lengths and profile constants are u32.
Masks, salt, target and generation use Bytes. States are one byte in the order of §7.
The bounded schema itself keeps metadata under 4096 bytes. No free text or extensions.
The peer catalogue is independent of the local endpoint.

## Keys and bounds

Object key order is free. The envelope has `jsonrpc` ("2.0"), `method` (the exact name below)
and `params` (object). Every params object carries `binding` (Digest). Data and Credit also
carry `lane` ("dialler" or "acceptor"). All data carry `m` (positive U, consecutive from 1).
Only data marked ← carry `reply` (positive U, triggering m). The last three rows are controls.

U means a minimal decimal u64 string, N a JSON u32 integer. ID and Digest are 32 bytes
in lowercase hex. B(n) means canonical base64 of n bytes. A position has `generation` B(16),
`number` U and `prefix` Digest. Rules use B(8192) indexed by u16 with bit zero clear.
Item masks are B(ceil(items/8)), low bit first with zero padding. Indices start at zero.
The text limit is 131072 bytes, 4096 for controls.

| Method | Additional params and bounds |
|---|---|
| Hello | `repo` ID, `versions` rules, N constants `message` 131072, `part` 65536, `window` 2097152, `items` 256 |
| Cut | `position`, `heads` U, `digests` array of 256 Digests iff heads > 256 |
| Diff ← | `mask` B(32) |
| Dir | `targets`, `heads` U for listed groups |
| Heads | `target` B(33) in S1 order, `total`, `offset` U, `ids` array of 1–256 increasing IDs |
| Probe | `round` U, `total`, `offset`, `ids` as in Heads |
| Have ← | `mask` for ids |
| Boundary | `rounds`, `probes` U |
| Hint ← | `summary` "exact" or object with key `bloom` (below) |
| Plan | `position`, `pages`, `slots`, `bytes` U before selection, `skipped_versions` rules |
| Queued ← | `index` U < pages |
| Ready ← | `index` U < pages |
| Page | `index` U < pages, `mode` "exact" or "direct", `slots` array of 1–256 objects with `id` ID, `length` N ≥ 70 (sum ≤ 2097152), optional `received` U |
| Want ← | `mask` for slots |
| Part | `page` U < pages, `index` U within page, `bytes` B(1–65536), full except last |
| Recorded ← | `page` U < pages |
| Deferred ← | `page` U < pages, `mask` nonempty subset of selected slots in full page order |
| End | `pages`, `slots` U matching Plan |
| Done ← | `position`, `states` B(1) value 0–15, `head_gap` boolean for initial cut only |
| Incomplete ← | `position` |
| Credit | `through` U ≤ sent m |
| Stop | none |
| Abort | `code` "Protocol", "Limit", "Copy", "Busy", "Timeout", "Reset", "Authority" or "Store" |

The `bloom` object has `salt` B(16), `count` U, `bitmap` B(ceil(10 × count / 8)) up to
65536 bytes and `exceptions` ("overflow" only above 256, otherwise an object with `list`
of 0–min(count, 256) strictly increasing IDs). For a nonempty bitmap reduce each of the
first seven big-endian u32 words of SHA-256(salt ‖ raw ID) modulo **eight times the
allocated bytes**. An empty bitmap always misses.

## Driving a lane

`deve_protocol::sync::Socket` upgrades an existing stream. Poll reads while flushing, including
control frames. Supply each validated `Push` and its sender to `Lane::receive`. Use `Lane::send`
at local handoff. False leaves the message unsent. Both endpoints account for both directions.
Take the latest `credit` after staging, ahead of more data, including midway through a page.
The 5-4 driver checks that `skipped_versions` is disjoint from the receiver’s own supported rules.
The driver coordinates both Hello and Cut barriers, authority, clocks, terminal priority and lane rotation.
Discard both lanes on any error, terminal or transport loss. A short exchange conveys no completion.

`Scratch` supplies verified equal-group counts and remembers distinct IDs across pages.
Seed comparison membership with inferred heads. Use a separate set per plan. The driver owns
spill and release at Boundary and End. Rounds start at zero. IDs increase within each round.
Bloom uses all bits of its allocated bytes as in core. Selection and state masks have zero padding.
The receiving driver reserves `Assembly` at Direct or Want for a nonempty selection.
Stage each validated Part before credit. Verify all original IDs via `finish` and pass the charged
`Frames` to the writer. Emit receipts only on durable results. The lane checks the transcript,
including sticky gaps. It cannot infer ledger answers, membership or the truth of an offered timestamp.

## Comparison workers (5-3)

A Frozen cut owns one Reader, its position, target-sorted covers and bounded pending
sample. Share it between directions. Capture in one cancellable read. Source and
Receiver consume checked Body values on reader workers. Lane checks the envelope,
transcript and distinctness using the same scratch service. No worker holds a read
across a message. Have tests inclusive frozen membership, Want tests live records.
The source owns the cumulative search counters, FIFO and ordered runs. Both ends
derive K. At Boundary release the walk, after Hint release receiver K, after
packing release source K and marks. Retain received heads for the final gap check.

One network step handles at most one page. Local preparation can scan the cover,
expand a round or sort the entire difference in bounded storage. A small walk
stops at K's closure. Overflow restarts from target histories and merges by full
height and ID. A frozen offer run holds only metadata. Read selected originals
from the same open instance. Following validates whole commits before filtering.

Scratch supplies append-only runs and membership by handle. The host owns private
temporary files and verifies each block before use. Charge memory and disk before
growth, including both merge inputs and output, until drop deletes storage.
Exhaustion, damaged scratch and cancellation discard the attempt. Ledger errors
return through the reader gate. No scratch survives as a cursor.

Use one Scratch per follower for both directions and their Witness sets. The
driver calls Release::clear after each accepted Boundary and End. A run charges
72 bytes per allocated memory slot, including the old allocation during growth.
Files charge 104 bytes per record plus a 32-byte marker, rounded up to 4 KiB
per file. A SHA-256 check binds each record to its random file ID and offset.
Binary merges keep one sorted run per occupied size class. A set lookup needs
at most O(log² n) checked blocks. These counters exclude fixed handles, allocator
overhead, the separate message and bitmap buffers, one decoded op with its
dependencies, and the ledger frontier pool. They do not bound process RSS.

A membership test uses chunks of 128 heads from the target or all of K.
A miss may visit each member. Scan reads at most 256 history rows per snapshot.
Follow reads at most 256 admission headers per snapshot and revalidates the
whole row fingerprint on every slice. A concurrent eviction invalidates the
attempt. Use Offers::declaration, page and part in Lane order. Sizing borrows
the ledger frame because S1 keeps no separate length. Only part copies data.
Keep Follow after End and wait for the checked reply before calling batch.
