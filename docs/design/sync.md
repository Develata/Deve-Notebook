# Peer sync

## Before Hello (5-5a)

The ledger owns original bytes, admission and pending state. The host's
authority owns the published projection of root records and the clock.
It alone evaluates membership. A connection holds identities and its binding,
never a cached permission. Decide each use under the publication lock. Release
it before a socket call, including a poll or a callback. Recheck before the next
handoff and on each flush. Publish before stream wakes, even without a tip change. Withdrawal is
terminal for an attempt. The writer owns dispatched batches and their places
to completion. Places owns replacement, proof slots and the shared receive FIFO.
Only the device backend signs. Transport supplies the channel and expected
listener, never the statement. Local command authority stays with S2.

Both devices sign exactly the following concatenation with pure Ed25519.
Numbers in backticks are single hex octets. Keys, challenges and RepoId are
raw 32-byte strings. The NUL ends the ASCII purpose. The channel is last.

~~~text
deve-notebook.sync-v1\0 || RepoId ||
01 || dialler key || dialler challenge ||
02 || listener key || listener challenge ||
(00 || exporter[32] | 01 || configured HTTPS origin in ASCII)
~~~

Use fresh independent challenges. SHA-256 over all these bytes is the
binding. Reject a peer showing our key or the root and reject non-ASCII origins. Origin canonicalization
belongs to the transport. These encoding vectors use repeated octets,
independent of key validity. RepoId, dialler key and challenge, listener key
and challenge are respectively 32 copies each of 01,02,03,04,05.

| Channel | Total bytes | Binding in hex |
|---|---:|---|
| 32 copies of 06 | 217 | f4a2aaf9e3d28f9a702491100e36ddefe204be12fefb024b63cf235c1eb46359 |
| `https://a.test` | 199 | d9224090d15c479df0a3610ef0cfe47779983301a09b3ea52f09313232488f33 |

### Authority pushes

The pre-Open catalogue uses the same compact JSON-RPC envelope and scalar
codecs as Open, on the same socket. No message is valid in both catalogues.
The role is local configuration. Only a dialler supplies the expected key.
Apply the handshake clock through the last LiveGrants, including upgrade.

| Order | Parameters |
|---|---|
| Challenge | listener key and challenge |
| DialProof | repo, key, challenge, signature |
| ListenProof | signature |
| LiveGrants | bytes of concatenated B5 frames, at most 65536 raw bytes |
| RootDigest | digest, count, revocations |
| RootIds | slots as in Page |
| RootWant | mask as in Want |
| RootPart | bytes of one requested frame, full parts except its last |
| Decision | verdict, one of yes, no_local_grant, no_peer_grant, full, busy |

The dialler shows first. Sort infinite terms first, then descending term,
then ascending ID. Stop at the first grant that cannot fit. Exact kept
copies cost no fresh check. After the peer proof only one fresh grant
signature fits the check budget. A stranger receives no reply. For a
former member the listener skips LiveGrants and sends RootDigest directly.

The listener offers first. Hash all permitted raw IDs in ascending order
with SHA-256. Even on equality send the list, in two individually sorted
runs, revocations first. The first run length is revocations. An ID that
the receiver already has must stand in the run of its kind. Pack whole
slots through 256 and 4 MiB, then repeat RootIds, RootWant and requested
parts. Compare the hash as soon as the last IDs arrive, before the last
RootWant, or immediately on an empty list. This single hash cannot vouch
for a prefix. Prior batches of checked root originals stand on their own.
Each selected frame carries the time in its slot, including absence.
Each page is verified in memory before one engine visit with the soft
slice clock disabled. A proof keeps its private 64 KiB, borrowing both
page places together once from the first larger batch through the end
of reception or its last writer, whichever comes later. Send one part
at a time from the retained original. The sending end checks the list
once per publication and the current clock at every handoff. No change
of the rights projection means no second walk of the list.
The 30 second clock includes the FIFO and writer queue. Cancellation
cannot roll back dispatched work. A fresh exchange starts from retained IDs.

The root reserve is separate from ordinary waiting usage. Reserve for the
whole new input staying unadmitted before dispatch. Refuse an oversized batch and
end its session. Since it could have contained a revocation, retire Open sessions
and answer Full at the final decision until occupancy falls. Known keys can still
exchange roots, including a smaller batch that fills the gap. This can refuse a
batch that would free space inside its transaction. Open visits separate root originals from ordinary slots.
The pool signals every committed root grant or revocation transition,
including entry to waiting or rejection. Refresh from one committed cut.
The provisional host projection includes up to 32768 root IDs and 131072
edges and refuses sync on overflow or more than 32768 pending IDs. Metadata,
including the sorted offer and seen IDs, is separate from raw batch space.
Rebuilding scans repository history and pending headers on a change.
Only grants and revocations need a frame read.
The authority clock is checked on every use and at least once a second
at idle, at rest with every ping. If the last local grant ends, suppress further dials until
a live grant not yet tried in this process appears. An overlapping
opposite dial prefers the smaller dialler key. One that starts between the
handoffs of the two ends can close both connections. Each end then dials
again after its delay.
Give both decisions five seconds. Only then reserve the older attempt's place
for one successor and retire the old attempt. The last local owner (including
a writer in a transaction) releases it directly to that successor. A later
proof can supersede a waiting proof under the same rule. If no place is
available, try one bound Busy abort and close.

## Host ownership (5-4)

| Owner | Lifetime and release |
|---|---|
| Engine thread | Sole writer, local ring and one sync turn. Drain arrivals and cancellations before returning that turn behind ready locals. Rotate peers then lanes. A visit owns one bounded read or one slice through publication. Only consumed slots advance intake. A store failure stops the host. |
| Host | One preparation under the open store lock, one memory account including writer reservations, a bounded pool of comparison threads on demand. No peer means no worker or timer. |
| Peer | The upgraded socket, the binding, the counters of both lanes, ping and silence. It moves between a session and the process and outlives any opening of the store. |
| Parking | One for the process. A row for each peer at rest: the position it has confirmed, the end of its right and its wake. A row leaves with a lease, or its connection ends. |
| Places | Proof and follower reservations, idle order, the line of the woken, and one receive FIFO. Identify an attempt independently of its key. Cancel waiting tickets on exit. The final user of a grant or follower returns it by drop, including work already dispatched. Sending takes no place. |
| Session | What one peer takes of an open store: tip subscription before capture, reader, scratch, deadlines, scan, covered prefix and sticky gap per direction. It ends the connection or hands it on at rest, when both lanes are at the tip and owe nothing. One exit cancels both lanes and drops their work. A new connection starts empty. Only retry delay belongs to the dialler. |
| Comparison | Both halves share one frozen cut and one follower scratch account. For a message that uses scratch the job exclusively owns the protocol lane and its witness until reply or cancellation. The socket task keeps the timers, staged bytes and the other lane moving. Keep offers through End and advance follow only after its checked reply. |
| Ledger | Pending counts and committed originals. A withheld ordinary slot leaves a gap. The authority path separately reserves root input. Product load approval remains a prerequisite for serving. |

5-4 runs over an already connected test socket. The 5-4 fixture can still supply a binding in tests. The 5-5a harness authenticates before Open. Listener setup, dialling and status presentation await 5-5b/c. The host log records a failed scratch preparation and local work continues. On a host without an enabled peer service only an existing runtime scratch directory needs a sweep. The store lock precedes that sweep.

At 512 million bytes use §7's six followers, two incoming W grants and 4 MiB shared scratch. Reserve the serial writer's maximum input and result vectors first. Use a trial 384 MiB disk allowance for six equal 64 MiB shares, enough for multiple spill passes on small histories. Check a separate 256 million byte free-space floor before growth to leave room for local commits. These are refusal thresholds, with no claim about peak use. Scale follower count (round down), scratch and total spill linearly with the configured byte allowance clamped to 128–4096 million. Keep two page grants, fixed message bounds and the same free-space floor. No borrowing between disk shares. A small plan or rights list through 64 KiB uses private space. Above that, rights wait for both grants at once.

Capture must keep one snapshot. Capture, planning and set merges have synchronous interfaces with no resumable cursor. One thread stuck inside any of them cannot service another lane. Allow one running step per lane, up to twice the follower limit in worker stacks (twelve at 512 MB, outside the buffer subtotal). Grow only on demand. Take jobs in FIFO order and refuse none: a lane has at most one step and one check there, and both keep the place. Hand back control after each message or page, and yield during spill walks every 256 block operations. Independent stacks let the scheduler preempt even a scan without spills. No bound on a disk operation or on elapsed time follows. The engine's [one place](core.md#the-hosts-one-engine-thread) serves page selection, intake and state reads. Drop page ownership before sending the receipt. A queued or running job retains its own references until discarded or finished. On cancellation skip undispatched work and discard stale replies. Only a disposable comparison job may unwind after the host panic hook logs its location. Its lost reply resets the attempt. The writer and store owner retain the fatal panic policy. A store error still reaches the writer even after cancellation.

A connection that ends for lack of room gets one nonblocking Busy abort. An idle follower whose place is needed is asked to rest and hears nothing. A bound peer Stop returns success and a peer Abort returns its reason without an echo. Ping every 10 s. Treat 30 s of transport silence as loss even at a quiet tip or in the FIFO. Incoming bytes cannot renew the codec's partial-message deadline or the driver's required-message and assembly deadlines. While a lane is on a worker, coalesce validated credit through actual handoffs and apply it to the returning lane. Each outstanding send keeps its own 30 s credit deadline, including the last send. Only Queued suspends waiting for Ready (§7), never credit or silence. Report waiting at Queued. Give writer completion no required-reply deadline. On a gap continue following and request a new attempt after both units and outstanding credit clear. The caller retains only a retry delay doubling from 1 s through 64 s. Reset it to 1 s once both lanes have completed a unit without deferral, even under further edits. A fresh attempt compares from scratch. Report scan separately from the last clean coverage, even when a later unit is clean.

The unauthenticated 5-4 fixture uses the ledger's peer-only pending caps directly. Authenticated visits use the reserve above. Product load approval is still required.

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

## What a refusal reads

A withheld edit earns no cache use. A resident text returns to its old
position, charged again because even a refused walk can split nodes or
reserve space. If it no longer fits, drop that text. A cold load serves
the rest of the slice. After publishing kept uses, put each load used
only by withheld edits at the cold end if it fits in free space. It
evicts nothing and goes before warmer entries on eviction. A later kept
use promotes it normally. Without room the next slice loads it again.

At a full pool the store checks its limits before applying an edit in
place. A hold and a rejection both give a withheld slot (`None`). With
room in the pool, validity errors still take precedence over a capacity
hold. If the kernel has applied an edit that the store must then hold,
discard the changed replica. No trial copy is needed. For 256 admitted
edits on one resident document at a full pool,
`full_pool_admits_without_copying_the_replica` counts zero allocations
of a full character chunk, against one for a control clone.

`refusals_reload` counts log rows, not elapsed time. Without a time limit,
50 distinct edits after 200 admissions fit in one slice. The cache can
hold the text. With pending space the ledger keeps the rejection or hold.
At a full pool it withholds all 50.

| Starting replica | Edit | Full pool | With pending space |
|---|---|---:|---:|
| Cold | Out of range | 200 | 200 |
| Resident | Out of range | 0 | 0 |
| Cold | Over capacity | 200 | 200 |
| Resident | Over capacity | 0 | 0 |

With the default 4 ms limit, loading the cold document ends the first
slice after one frame. For 32 distinct out-of-range edits at a full pool
after 4,096 admissions, the counts were as follows.

| Cache space | Log loads | Rows read |
|---|---:|---:|
| Enough for the text | 1 | 4,096 |
| None | 32 | 131,072 |

The limit is checked between frames. Without space the cost is one
load per slice, here one per edit. With space, later slices read no log
rows while the document remains resident.

The move tree stays resident. In `refused_moves_need_no_tree_reload`,
50 withheld moves and a valid move in the following slice read zero log rows.

At a full ordinary pool the unextended ledger API still withholds a waiting revocation. Authenticated sync reserves space for these originals before delivery.

## Comparison workers (5-3)

A Frozen cut owns one Reader, its position, target-sorted covers and bounded pending
sample. Share it between directions. Capture in one cancellable read. Source and
Receiver consume checked Body values on reader workers. Lane checks the envelope,
transcript and distinctness using the same scratch service, while Source
rejects denials in the closure of K and Receiver checks admitted targets
on receipt and at the final gap check. With no digest an unseen replacement
ID or a different valid head of the same target is indistinguishable from
another source cut. A missing head remains a gap. No worker holds a read
across a message. Have tests inclusive frozen membership, Want tests live records.
The source owns the cumulative search counters, FIFO and ordered runs. Both ends
derive K. Reserving a probe consumes no expansion room (§3 step 2). At Boundary release the walk, after Hint release receiver K, after
packing release source K and marks. Retain received heads for the final gap check.

One network step handles at most one page. Local preparation can scan the cover,
expand a round or sort the entire difference in bounded storage. A small walk
stops at K's closure. Overflow restarts from target histories and merges by full
height and ID. A frozen offer run holds only metadata. Read selected originals
from the same open instance. Following validates whole commits before filtering.

Scratch supplies append-only runs and membership by handle. The host owns private
temporary files and verifies each block before use. Charge memory and disk before
growth, including both merge inputs and output, until drop deletes storage.
Discard the attempt on cancellation, exhaustion (Limit), or a missing or
damaged block (Reset). Only ledger errors return through the reader gate.
No scratch survives as a cursor.
Runs, sets and halves latch the first failure. Return its abort class on
later calls, even if a failed merge has consumed one of the runs.

Prepare Files once under the store lock and clone it for every follower.
Its startup callback reports only the retained count or the reason sync is
unavailable. Local editing remains independent. Sweep only private, singly
linked regular files matching the token and marker, including a zero-length
file from interruption before the marker. Keep unreadable and foreign entries.
The directory serializes free-space checks at file and block growth with the
host's floor (supplied in 5-4). Use one MemoryShare per host including writer
reservations, one Scratch per follower with independent disk and cancellation
for both directions and their Witness sets. Each witness replaces
its set on the first ID of a new plan and releases the final set on drop.
A run charges 72 bytes per allocated memory slot, including the old allocation during growth.
Files charge 104 bytes per record plus a 32-byte marker, rounded up to 4 KiB
per file. A SHA-256 check binds each record to its random file ID and offset.
Binary merges keep one sorted run per occupied size class. A set lookup needs
at most O(log² n) checked blocks. These counters exclude fixed handles, allocator
overhead, the separate message and bitmap buffers, one decoded op with its
dependencies, and the ledger frontier pool. They do not bound process RSS.

Frozen admission probes chunks of 128 own-target heads (§2). For §3 merge
inferred, listed and probe positives in target and ID order. One linear pass
eliminates identical local heads. B5 §B.3 and ledger views::check_structure
constrain parents alone. An auth_dep can even reach another document, so
discarding foreign K entries would change the residual. For remaining heads
project K once onto S1 §7 chains. Each chain stays in one DAG. Include each
member's own position and every reachable trie leaf, visiting shared nodes once.
The first sorted coordinate at or above (chain, position) must match that chain.
This costs two ledger reads per K member plus distinct trie nodes, then two
per candidate membership, independent of K width. Large cross-DAG histories
can have more trie nodes than heads. Binary scratch merges cost extra local
I/O. Scratch::cancel interrupts run reads and growth in both directions.
Scan enumerates at most 256 required dag_log frames per snapshot. In each
differing DAG its last frozen admission is maximal in that slice, hence in
its cover. The maximum head seq bounds the exact immutable log prefix even
under low-height appends. This reads frames instead of history keys and
uses seq only to enumerate. Output still sorts by (full L height, ID).
Follow reads at most 256 admission headers per snapshot and revalidates the
whole row fingerprint on every slice. A concurrent eviction invalidates the
attempt. Use Offers::declaration, page and part in Lane order. Sizing borrows
the ledger frame because S1 keeps no separate length. Only part copies data.
Offers::follow requires an emitted End and consumes the plan. Keep Follow
and wait for the checked reply before calling batch.
