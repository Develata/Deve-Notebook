# Checking the two-peer exchange

This experiment exercises the [unsigned Phase 5 draft](../../docs/work/5-sync.md).
Run from this directory with the Python standard library. The recorded
run used Python 3.13. No workspace crate, service or trace is needed.

~~~sh
python3 -B -m unittest -q
python3 -I -B probe.py
~~~

## Model boundary

- [replica.py](replica.py) models a fixed repository, durable arrivals
  and the B5 fixpoint for missing dependencies, recorded rejections
  and version regression. The tests name bodies with distinct symbols
  for distinct content, including any payload not represented here.
  A v1 per-DAG `seq` records a local admission position. The model
  omits it and does not infer order between replicas from it. It also
  maintains target covers separately from exact global L maxima. For
  documents and tree remove own-branch parents. For the repository
  remove direct same-target dependencies of either kind. The model
  maintains this cover incrementally. S1 needs a repository scan.
  Siblings can share an author and dependencies. Positive signature
  labels mean verified copies of one body. Zero denotes an invalid copy.
- [exchange.py](exchange.py) retains the baseline sweep. Only
  advertisement, gap answers, page offers, requests and replies pass
  between the sides. They are Python values. An attempt is identified
  by object identity. This assumes authenticated binding and detects
  stale replies in the model only. Memory holds the whole cut for
  enumeration. A request for a direct page stands for the sender's own
  choice to put IDs and bodies in one message.
- [discovery.py](discovery.py) compares admitted covers. Above 256
  source heads, only differing groups send ID lists. The model uses
  SHA-256 of a document's symbolic name as its DocId and assumes
  distinct inputs give distinct digests on these cuts. One FIFO
  shares expansion and probe limits across targets. A lazy walk of
  K's past gives local differences. The receiver summarizes records
  outside that past with a fresh salt, including pending records.
- [delta.py](delta.py) merges per-DAG sorted runs. It chooses direct
  or exact delivery per op before grouping consecutive equal choices.
  A negative propagates even through omitted rules and parked copies
  when the complete exception list fits. Listed positives remain exact.
  Both exchanges share page bounds, request validation, delivery and retry.
- [live.py](live.py) follows a single writer. Drive all source writes
  through `Delivery.commit` while following. Insertion order in the
  heights map gives first admissions, including wake-ups. A generation
  can start with existing history. Eviction and abbreviation are
  injected. A `Reset` requires discarding the link and opening a fresh
  one. The page driver serializes replies. `Window` checks cumulative
  credit for supplied bytes independently of `Follow.finish`. There
  is no transport scheduler in that check.
- [session.py](session.py) interleaves the two directions of §7, one
  delivered message, credit or writer visit at a time.
  Plan gives all offered bytes. At most 64 KiB goes straight to Page.
  Larger plans need Ready per page, optionally after Queued.
  Both local cuts are taken back to back after Hello. The existing
  discovery oracle supplies a transcript from those cuts. A page can
  span transactions and a transaction can wake earlier records. Both
  kinds of admission feed the reverse direction's delivery log.
  Metadata costs one symbolic unit and parts cost their weight plus
  one. Credit is returned on the lane's next turn. Polling a tip models
  a reliable wake. The model does not encode messages or implement
  the proposed wire hash mapping, watch registration, authentication,
  allocation or the host engine rotation.
- Outside the duplex traces each incoming original commits separately.
  A simulated reopen replays the retained originals, possibly from an
  earlier prefix, replacing the local epoch. This checks cursor loss
  only. The product must restore the recorded state, including holds,
  without recomputing it. Numeric rules 2 and 3
  stand for hypothetical decoders. These examples assume all other
  static and contextual checks pass and there is room for every op.
  Abstract edge patterns include graphs with no corresponding v1
  payload. No claim about a wire encoding, signatures, disk, real
  limits, hold policy, or elapsed time follows.

## Count the difference

[probe.py](probe.py) gives both exchanges a one-branch chain and a
receiver short by the last original, with 200 bytes per frame, 173
items and 127 KiB per page. The baseline hint has seeded 1% extra
positives. The new filter is empty because the entire receiver history
is in the common past.

| N | Old pages / explicit IDs | New pages / explicit IDs | New slots | Head / probe IDs | Probe rounds | Bitmap bytes | Bodies each |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1,000 | 6 / 1,000 | 1 / 0 | 1 | 1 / 1 | 1 | 0 | 1 |
| 4,000 | 24 / 4,000 | 1 / 0 | 1 | 1 / 1 | 1 | 0 | 1 |
| 16,000 | 93 / 16,000 | 1 / 0 | 1 | 1 / 1 | 1 | 0 | 1 |

A **slot** counts an eligible occurrence on a data page, even if sent
directly. **Explicit IDs** count every ID on exact offer pages, including
ones already recorded. Neither includes discovery, body fields or retries.

For the same cut each new slot is an old slot. An old global skip
implies every per-target cover is admitted. With **identical per-ID
answers** and no bitmap overflow, each new explicit ID was positive and
hence on an old exact page. Compare bitmap overflow in exact mode on both sides.
Different salts or fallback versus lucky negatives need not preserve
the explicit-ID inequality. Neither bound limits all metadata or pages.

## New checks

[Differential checks](test_comparison.py) repeat all three baseline
enumerations below, including upgrades, from separate copies of each
initial state. Compare actual offers, admissions, recorded states,
L heads and retained copies. Check the residual against an independent
walk, the bound `2d − 1` for d > 0, probe uniqueness and bounds. When hits
include every record, require exactly the missing bodies. Also run
300 seeded histories with overlapping paths and four targets.

[Search cases](test_search.py) check 13 suffixes of 20,000 edits. Writers
name all local heads. Counts below exclude heads, with 10,000 missing.

| Writers / delay | Forks missing | Probe rounds | Probe IDs | Candidates |
|---|---:|---:|---:|---:|
| 1 / 1 | 0 | 14 | 14 | 16,383 |
| 2 / 2 | 5,020 | 13 | 28 | 16,131 |
| 2 / 10 | 6,634 | 11 | 84 | 10,734 |
| 5 / 5 | 9,533 | 10 | 86 | 13,091 |

Chains and layers attain `2d − 1`. A spine takes d rounds. A merge can
probe all nonheads. Refilling the allowance instead would leave 72
candidates for d = 16. Equal covers of 10,000 documents send no head IDs.

[Reconnect traces](test_delta.py) cover opaque and parked heads,
cross-document order, incomplete pages, the two deployment topologies,
rollback and repeated one-body connections. The empty-first-page
trace stays stuck. In the A5 control, salt zero and receiver-only
ID 1 give an actual false positive for 27503. Its child is negative.
Check the exact request and both bodies in causal order. Other tests
check fresh salts, bitmap fallback, an unrelated rejection, parked
intermediates and exception overflow.

[Live traces](test_live.py) include maximal whole rows by item and byte
limits, a single multi-page row, append during the cut, filtered-empty
commits, wake-ups, echoes, retention boundaries, generation changes,
ahead and reused numbers, missing rows, repeated and invalid credit acks
and a commit larger than its credit window.

[Duplex traces](test_session.py) check bursts of 1, 10 and 100 commits
of 300 bytes each in one live plan per burst (three round trips).
Understated plan bytes fail before staging the offending page.
Overstated totals fail at End without rolling back committed pages.
Four more cases inject page, window, part and slice limits. Fixing
the salt makes prefixes repeatable.

- Lose the connection at every boundary of a trace with an equal group
  of 257 heads, divergent edits and a late root. Check the exact records
  on each side, cursor movement only on Done and exactly the outstanding
  bodies on reconnection. There are 122 message deliveries including
  credits and six transactions, giving 129 cuts including
  the empty one.
- At each of 110 boundaries of a second trace, including quiescence,
  append on both sides, waking a parked op on one. Check both cursors
  reach their own tips with one comparison each, without echoing bodies.
- Stop, abort or disconnect between the two slices of a three-body page.
  Only the first two survive. On reconnect request the third.
- Change support with both directions mid-part, or evict the suffix
  during catch-up. Both lanes retire and a fresh connection converges.

These are finite checks of one interleaving policy. An ordered connection
can break after any delivered prefix. Losses within one message are modelled
as failure to deliver it. The tests do not enumerate all network schedules.
Before adding grants, two in-memory controls failed as intended.
Bypassing the reverse log lost the first committed slice's publication.
Setting the cursor to the latest tip on Done skipped concurrent
admissions in 79 append cases.

### Sharing a receiver

[turns.py](turns.py) charges one fixed reservation per connection
including an idle codec and 64 KiB for small plans (384 KiB for six),
and a separate place per incoming page of larger plans until
the last transaction. Queued and Ready both use credit. A sender needs
only the receiver's grant for those plans. The program estimates profile sizes with
P6's high-water formula and compact P6 fields. The largest allowance
is for a full hint. It simulates neither heap allocation nor a wire
parser. The last table from `probe.py` gives the trial reservations.
The shared 4 MiB is an assumption. Socket buffers, originals at senders,
proof places and TLS cost extra. No writer deadline is simulated.

| Followers | No active page | One active page | Two active pages |
|---:|---:|---:|---:|
| 4 | 14.25 MiB | 16.25 MiB | 18.25 MiB |
| 6 | 19.375 MiB | 21.375 MiB | 23.375 MiB |
| 7 | 21.9375 MiB | 23.9375 MiB | 25.9375 MiB |

Under 24 MiB with both places reserved, the last row fails.
[test_turns.py](test_turns.py) checks six links to one hub, loss
during a part and in the queue, progress in the opposite direction,
handoff after a page, stale tickets, idle use and overflow.
At capacity retire the longest idle connection, excluding pending
wakes, queued uploads and unfinished comparisons. Repeated polling
does not refresh idle order. The previous unconditional Busy failed.
Two stalled grants allow a 65,536-byte plan through while 65,537
bytes queue even when divided into two small pages. It repeats
all 720 arrival orders with either active peer releasing first and
the other stalled. Each next grant must go to the oldest remaining
waiter, even when the last holder asks again immediately.

The old fixed charge allowed only two followers. After changing it,
25 broken variants failed assertions. They undercharged buffers,
allowed another join, served the tail first, sent before Ready or
failed to release. A duplicate join initially escaped behind a full
list. Testing it before saturation caught it. Two protocol errors were
also repeated with earlier assertions on the first illegal message
and on place ownership at Recorded. Charging two places in the one-place
alternative also failed the separate seventh-follower check.

Session takes the winning connection from authority after proof. It
retires the pair's old ticket before allocating even at capacity. Check
an opposite dial during an upload and a late close. The previous Busy
rule failed this case. Key ordering, proof and identity are inputs.

### Waiting for the writer

Separately, [turns.py](turns.py) rotates continuously ready connections.
A single place serves all six busy peers in turn. Insert a local
connection during any visit of the first round in each permutation of
two local connections and the sync place. In all 18 cases check the
peer order and at most one peer write ahead of each of three successive
local jobs, including any visit in progress. Requeueing before arrivals,
a place per peer, never rotating peers and an extra write per turn all
failed [test_turns.py](test_turns.py). The actual P6 host has no such
sync slot today. This experiment omits time and stalled replies.

### At the pending limit

[pending.py](pending.py) models one ordinary transaction per bounded
slice. The judge checks remaining records and bytes for new unadmitted
frames before writing anything. A no-room report leaves a hole, and
the rest of the slice can still repair the pool. The transaction event
lists stored or duplicate IDs, possibly none. Each withheld event
reports a slot of that same turn. Its page gets Deferred. This lane
returns Incomplete for this and every later plan until reconnect.
Both directions keep following. Tests drive the later reconnect
explicitly. The model has
no timer, no real capacity holds and no speculative storage. It
does not implement the ledger interface needed for this in production.

[test_pending.py](test_pending.py) fills 1,024 slots or 32 MiB and
offers the last parent. Both refused it under the old rule. It also
takes 2,000 usable frames in eight slices of up to 256 at capacity
(previously 2,000), sends an unnamed ancestor, checks both quotas,
reuses space freed within a slice, keeps a rejection on reopen and exercises
a duplicate and a bad copy. With a version gap a mixed page skips a
slot, repairs a later one and preserves the reverse transfer. At a full
pool a later edit in another document arrives without repeating
the deferred body. Release a stalled place after Incomplete and check
the queued reverse upload finishes. The scan passes a hole while the
covered prefix stays put. Check recovery with new comparisons,
including after upgrade. On a second pair both directions lack a
required version and both quotas are zero. Stop after every prefix
of that trace and check no stored child, cursor advance or retained
place. After reopening and upgrading both endpoints, check agreement.
Suppressing either Incomplete, advancing on a hole, keeping the place
or storing a deferred copy failed these checks.

Independently of wire order, cross the 729 four-op graphs below with
all 24 permutations. Body weights are their reverse topological IDs
from 4 to 1. Retry unrecorded bodies in that same order. Use quota
pairs of records and symbolic bytes (0, 0), (1, 16), (4, 3).
Check both caps and independent admissions and heads after each visit.
The 52,488 cases finished as follows.

| Complete passes needed | 1 | 2 | 3 | 4 |
|---|---:|---:|---:|---:|
| Cases | 23,728 | 23,672 | 4,872 | 216 |

Broken variants sent only directly named parents, exceeded either
quota, stored a deferred body, stopped at a deferral, erased
a hole, confirmed an incomplete page, skipped the reverse plan or
advanced a live position. Each turned a check red. A count limit first
masked charging one byte per frame. The cumulative byte case now
fails on its own. These finite inputs support the candidate argument
under reoffers. Beyond support or capacity there is no such conclusion.

## Original 29 checks on 2026-12-26

[Traces](test_traces.py) and [enumerations](test_finite.py) ran 29
tests. The small graph checks compute the expected sets directly
from the topologically ordered input edge matrix.

- With four operations in a chosen topological order, each of six
  possible edges is absent, a parent or an auth dependency. Cross
  all 729 graphs with 16 initial record sets, including parked
  records, and 16 Bloom answer vectors, using rules 1 and page
  limits of two items and four weight units. For these 186,624 cases
  compare the final admitted set and exact L heads. When the hints
  cover all known records, also require exactly the missing bodies.
- With three operations and rules 1, 2 and 3, assign labels monotone
  along dependencies. Grouped by edge count, the numbers of labelled
  graphs are 27, 108, 152 and 80. Cross with all eight version
  subsets for 2,936 cases. Check the offered subset, order, fixpoint
  and heads. Upgrade on the same receiver, then check full admission.
- For all 362 other labelled three-vertex graphs, cross every subset
  of records with all its arrival orders (1 + 3 + 6 + 6). In 5,792
  cases compare each state with a transitive-closure oracle. A
  regression in a complete past rejects its recorded descendants
  along recorded edges. Check that the exchange offers just admitted
  originals to a fresh peer supporting all three rules.
- Check every cut in one three-original response. Simulate a longer
  chain of 16,385 frames, charging each 1,024 bytes. With 173 items
  and 127 KiB per page, disconnect after 90 pages and 11 more
  records. The remaining transfer contains exactly the suffix. With
  101 items and the same byte limit, expect 162 full pages and a
  final 23 frames. These numbers are fixture parameters. No payload
  bytes cross a network.
- Check direct links and a relay, in-flight appends, stale replies,
  two senders, sender and receiver recovery, incompatible versions
  and a relay that cannot admit a dependency.
- In isolated copies, 20 intentional changes each turned the relevant
  test red. They suppressed closure under a newer head, confused
  parked with admitted, dropped repository heads or auth edges,
  accepted a short head stream, trusted Bloom positives, ignored
  promised gaps, resumed across receiver recovery, accepted an old
  attempt, advanced on a lost final reply, broke the page or single
  item bound, replaced the first signature, stored an unsupported
  version, skipped parked wake-up, accepted reordered requests, kept
  an invalid attempt live, dropped the item cap, allowed a version
  regression or ignored a rejected dependency. The original files
  passed before and after.

The actual host, network, fault and adoption tests remain due in Phase 5.
