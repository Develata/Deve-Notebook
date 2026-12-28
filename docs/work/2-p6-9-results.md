# P6 part 9 measurement record

> Evidence for the revisions below. [P8](2-p8.md) lists remaining checks and measurements on demand (D157).

The [plan](2-p6-9.md) fixes the workload and decision rules. The candidate
is `6fb6846154647018ee768a3ef2e4fd0eaadc70b5` unless a section gives
a different revision. All sizes below use
bytes unless a unit is given. A MiB is 1,048,576 bytes. The D104
container has 512,000,000 bytes. Times default to ms. Measurements are on
arm64, with AC power and Low Power Mode off. The Linux loads here
ran in Docker Desktop on macOS. The owner confirmed the
power conditions. Timed runs were serialized. Production defaults
still require the owner's decision. The separate D119 and G5 changes
are outside this binary. The final build needs new runs of A, B and C
together, including D119. Its defaults cannot be judged from these runs.

## E1 and E2, P5 load

Both ran the same seed-182 schedule on 2026-12-25 UTC. Its SHA-256 was
`2cf424035ae9db437b1c684bb140b85b16522e0814aa61d4976fd6af525c5bed`.
There were 120 seconds of warmup followed by 1,800 seconds of load.
Each accepted 29,940 of 29,941 requests. Each had one `GapBroken`
and no work to drain after the planned end. Each recorded 193 power
samples at most 11 seconds apart. P5 uses 184 MiB for each of its two
caches and includes test instrumentation. The shipped-host rules R2
and R3 use run A.

| Statistic | macOS, E1 | Linux, E2 |
|---|---:|---:|
| Keystrokes timed | 24,270 | 24,270 |
| Mean | 10.393 | 6.434 |
| p50 | 9.232 | 5.974 |
| p95 | 18.319 | 10.326 |
| p99 | 24.903 | 15.487 |
| Maximum | 127.969 | 336.211 |
| Writer queue p95 | 12.319 | 7.487 |
| Command p95 | 10.769 | 7.640 |
| Rust allocator peak | 374,612,217 | 374,269,650 |
| Process peak | 500,891,648 | 411,623,424 |

macOS reports `ru_maxrss`, Linux `VmHWM`. The P5 container reached its
768,000,000-byte memory limit, including file cache, with swap disabled
and zero OOM and OOM-kill events. Mean through maximum cover
keystrokes up to the viewer update. Memory peaks cover the run.
An identical schedule can give different staleness counts.

### E2, Linux commands on an older version

NV1 times a command from its schedule to the return of `Engine::command`.
The interval includes client delay, the writer queue and preparation.
Queue runs from send to the start of writer work. The engine
column covers just the call. An edit counted as stale
when its base differed from the document heads at dispatch and the
engine listed changes since that base.

Of 28,160 offers scheduled in the 1,800 s window, 6,242 looked stale
at send. There were 687 stale only by that estimate and 169 only at
dispatch. Of the resulting 5,724 stale commands, 5,723 committed.
None was an undo or redo. One whole long branch returned
`BaseConflict:GapBroken` in 104.811 ms and is excluded from the
commit table. The full run, including warmup, had 6,167 stale
commands.

| Stale commits | Count | p50, ms | p95, ms | p99, ms | Max, ms | Queue p95, ms | Engine p95, ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| Keystroke | 2,846 | 6.194 | 11.806 | 24.174 | 191.156 | 9.182 | 8.053 |
| Small agent edit | 2,146 | 7.174 | 13.702 | 21.993 | 134.377 | 7.461 | 11.756 |
| Block, splices | 340 | 7.439 | 12.960 | 23.780 | 68.404 | 7.789 | 11.350 |
| Block, whole | 363 | 16.011 | 107.771 | 143.038 | 149.491 | 7.866 | 104.628 |
| Long branch, splices | 15 | 82.913 | 333.920 | 333.920 | 333.920 | 8.809 | 333.321 |
| Long branch, whole | 13 | 83.318 | 239.561 | 239.561 | 239.561 | 6.364 | 239.427 |

The first four times are schedule to return. The pooled mean was
9.370 ms from 53,624,222,148 ns in total. The group summaries do
not determine pooled percentiles. Nearest rank selects the maximum
for both p95 and p99 in each long-branch group.

Regular blocks requested snapshots at or before a time drawn up to
10 s before the scheduled edit. Long branches used the warmup-end
snapshot at minutes 1 through 29. The seed assigned whole input
to 512 of 1,024 regular blocks and 14 of 29 long branches across the
full run, before filtering by window and staleness. Each offer used
one encoding. The groups provide no paired estimate of the cost of
changing encoding or of the effect of snapshot age.

**Engine phases.** Each cell gives the p95 in ms for that phase.
A dash means the command did not reach that phase. The last row
gives the single refusal, whose commit persisted the receipt.

| Stale commands | Older version | Diff | Authorization | Signing | Trial | Commit | Rest |
|---|---:|---:|---:|---:|---:|---:|---:|
| Keystroke | 0.882 | — | 0.083 | 0.123 | 1.334 | 4.761 | 2.176 |
| Small agent edit | 1.964 | — | 0.083 | 0.122 | 1.447 | 4.621 | 5.184 |
| Block, splices | 1.270 | — | 0.083 | 0.162 | 1.732 | 6.854 | 3.209 |
| Block, whole | 53.489 | 58.450 | 0.066 | 0.078 | 1.238 | 6.060 | 4.887 |
| Long branch, splices | 6.344 | — | 0.045 | 0.073 | 6.725 | 7.748 | 315.286 |
| Long branch, whole | 50.337 | 9.134 | 0.049 | 0.079 | 4.720 | 4.145 | 222.582 |
| Refused long branch, whole | 4.251 | 0.326 | — | — | — | 0.751 | 99.353 |

Older version covers `diff_since` and, when needed, `diff_since_named`.
All 526 whole inserts were one-sided. Diff covers trim, slide and
replay. None entered search. Trial excludes signing. Rest includes
lookup, comparison, preparation inside the engine, preflight,
receipt handling, publication and other unmarked work. Phase sums
add to engine time. Percentiles do not add. By sums, older version
and diff together took 74.73% of engine time for whole block commits.
Rest took 87.57% across the 28 long-branch commits. These counters
cannot attribute that remainder to one step.

**P2d comparison.** The earlier ledger run measured through the viewer
update across all ages and encodings. It has no stale-only command
return times. The table compares committed samples in the window.

| Viewer group | P2d count | P2d p95, ms | E2 count | E2 p95, ms |
|---|---:|---:|---:|---:|
| Small agent edit | 2,895 | 8.821 | 2,895 | 12.812 |
| Block | 963 | 10.035 | 963 | 72.054 |
| Long branch | 29 | 15.560 | 28 | 239.569 |

P2d accepted all 29,941 offers. E2 adds authorization, signing and a
separate view budget. Receipt waits, event delivery, instrumentation
and peer scheduling also differ.

An independent check of the recorded NV1 aggregate verified the
group counts, phase sums, feasibility of ranks and sums, nested
durations and embedded baseline groups. It rejected 117 in-memory
mutations, a duplicate key and a changed file digest. The check
cannot reconstruct individual timings.

### How often the slow keystrokes waited

Take the 1,214 observations starting at the nearest-rank p95 on macOS.
At most 242 have command time above the command p99. In every observation
total time is the sum of queue, command, post-return time and a nonnegative
remainder. The [timing code](../../crates/deve-proto-bench/src/p5/load/record.rs)
leaves two intervals in the remainder, from the scheduled instant to
sending and from starting work to calling the command. Among the
remaining 972 or more, a queue below 4 ms forces a remainder of at
least 2,289,342 ns, by the
total p95, command p99 and maximum post-return time. The sum of all
remainders is 548,291,868 ns. At most 239 can have such a remainder.
**At least 733 of the 1,214 waited at least 4 ms.** No independence
assumption is needed. This bound gives zero for Linux. It does not
identify a cause for every slow command.

### Raw record digests

| File | SHA-256 |
|---|---|
| `p5/keystroke.json` | `2a0c1d7ac50ba80aae1b27a13266b3cb8a183435664c69f911bf3a48f2ef7ddd` |
| `p5/nv1.json` | `72162b9fa8b6df10e0199b093ef00ee35f31b98afb538d903e0319859e0a57b7` |

## E3, the diff limits

The non-grid run used D = 3,000 and W = 10,000,000. Its ten constructed
cases and one replay produced 490,577 samples. The joint pressure tests
reached 477,216,768 bytes RSS and 330.514 ms holding the writer. The
slowest search in this selection took 12.840 ms. It used 4,504,501
units, short of W. The grid adds cases that reach W for every pair.

The seven traces with matching final text had 64 fallbacks in 487,385
edits (0.01313%). Including A2 gives 82 in 490,567 (0.01672%).
A2 is timing only under B1. Its 31,912 events produce 3,210 snapshots
and 3,182 edits. The independent replay agrees on the transaction
images. Its end differs from the supplied text at 130 positions.
An earlier full run at `30f15b3fd` stopped when the other ID order
gave an invalid position. It contributes no diff measurement here.

The SHA-256 of `p5/diff.json` is
`b032282ba23593fe0a0e58c06d8ec9a92330923ebfd5fb81280e3104376d3da8`.

### Grid

The first fallback column counts the 487,385 edits on matching traces.
The next counts all 490,567. Search is the slowest search that used up
W. No earlier stop produced a slower search in these nine selections.
Hold and RSS are separate maxima across `joint` and `largest`.

| D | W | Fallbacks on seven | Fallbacks on eight | Search, ms | Hold, ms | RSS, bytes |
|---:|---:|---:|---:|---:|---:|---:|
| 1,000 | 1,000,000 | 268 | 512 | 2.040 | 319.196 | 458,309,632 |
| 1,000 | 10,000,000 | 207 | 327 | 6.207 | 316.571 | 458,276,864 |
| 1,000 | 100,000,000 | 207 | 323 | 44.939 | 332.921 | 458,244,096 |
| 3,000 | 1,000,000 | 226 | 426 | 5.060 | 320.048 | 460,488,704 |
| 3,000 | 10,000,000 | 64 | 82 | 14.397 | 327.537 | 476,889,088 |
| 3,000 | 100,000,000 | 62 | 76 | 53.973 | 338.269 | 477,265,920 |
| 10,000 | 1,000,000 | 226 | 426 | 4.560 | 321.365 | 460,406,784 |
| 10,000 | 10,000,000 | 44 | 52 | 30.851 | 341.225 | 493,568,000 |
| 10,000 | 100,000,000 | 10 | 12 | 158.432 | 446.541 | 675,217,408 |

The proposed D = 10,000 and W = 10,000,000 meet the proposed one-second
hold and 512,000,000-byte pressure criteria. They have the fewest
fallbacks on either set among the eight eligible pairs. The measured
headroom is 18,432,000 bytes. Increasing W tenfold at the same D
would reduce the first count to 10, but exceed the memory criterion
by 163,217,408 bytes.

The selected pair's slowest search spent 40,000,000 bytes on rounds
and 196,608 on round metadata. The general D = 10,000 bound allows
393,216 for that metadata and an estimated 196,608 extra during vector
growth. The allocator's `realloc` count omits possible overlap. An
observed process peak alone cannot prove the bound.

The grid's replay process retained statistics for all nine pairs. It
peaked at 695,877,632 bytes, separately from the pressure cases. Across
93 cases the sample count was 4,415,195. Both diff records were checked
independently against inputs and case totals. Each checker rejected 12
single-field changes. The SHA-256 of `p5/diff-grid.json` is
`0302069ea932a3cfb19a1132512b37d78dd425a29e03c2d39d16812dba782077`.

### Signed rerun at D136

The owner signed D = 10,000 and W = 10,000,000. On 2026-12-26 UTC a
clean macOS release at `77e951466fa368d78a7cb8e5b768a7ed2b2d1119`
ran `p5 v1-rerun` with seed 182, the pinned traces and no override.
It recorded 33 power samples at most 11 seconds apart. The six
commands passed. The three release test suites, with ignored tests
included, covered exactly the 25 named P5-6 cases and the two
constants cases. Both Python checks and the full diff passed.

Of 487,385 edits on the seven traces checked to their final text, 44
fell back. Including the separate timing stream gives 52 in 490,567.
Together with the ten individual cases the run has 490,577 samples.

| Pressure case | Operations | Charged working peak, bytes | Process RSS peak, bytes | Search, ms | Writer hold, ms |
|---|---:|---:|---:|---:|---:|
| `joint` | 17 | 168,196,608 | 474,824,704 | 26.971 | 330.572 |
| `largest` | 18 | 174,412,840 | 502,398,976 | 26.485 | 362.261 |

Both pressure cases spent W on probes and zero on snakes. The first
4,471 rounds took 9,997,156 probes in total. The next round charged
2,844 probes, through diagonal 1,215. Probe (d, k) = (4,471, 1,217)
was the first one left undone. Both spent 40,000,000
bytes on the rounds and 196,608 on their metadata. The largest RSS
left 9,601,024 bytes under 512,000,000. The longest hold took
362,260,833 ns of the one second. These are checks on completed
commands. They introduce no runtime timeout.

An independent check rejected 12 mutations of the diff and 15 of
the rerun record. A further check recomputed the pressure shapes,
stop, work, memory and timing relationships and rejected 34 mutations.
The evidence applies to this constants revision. Later combinations
of changes need their own checks.

| File | SHA-256 |
|---|---|
| Release `p5` | `a0d0c0d7ad456a9c9568478bd514db0378dca1a342fbf22ef906ef737403a9a5` |
| `p5/diff.json` | `d377b6f31782eec7cd3fd2bcca983ea1791c246e98732b3886d40268911f56be` |
| `p5/v1-rerun.json` | `f6f5f7652af498aaf09836a4ef44a80e9e625f8b3536d860d92853041d2ccb2a` |

## E, peak cases on macOS

Each of the eight cases ran once in a fresh process. RSS is
`ru_maxrss`. The allocator column includes setup. For the last two
compound cases the two peaks cover the whole sequence.

| Case | Command ms | Writer held ms | Allocator | RSS |
|---|---:|---:|---:|---:|
| Base conflict | 589.934 | 589.922 | 123,816,635 | 166,625,280 |
| Tree positions | 54.842 | 54.828 | 315,550,081 | 377,028,608 |
| 10⁶ refused splices | 792.705 | 766.367 | 91,509,161 | 140,165,120 |
| 10⁶ committed inserts | 604,440.349 | 67,481.774 | 642,661,253 | 782,057,472 |
| Repeated missing ID | 159.455 | 156.254 | 49,426,230 | 68,141,056 |
| Grant scan | 98.152 | 98.091 | 24,760,342 | 45,809,664 |
| Delete, undo, redo and cold load | — | — | 191,177,810 | 262,864,896 |
| Tree restore | — | — | 413,555,505 | 453,951,488 |

All 1,000,000 inserts were admitted and delivered to a test
subscription. Preflight grew by 137,810,023 bytes, of which 103,809,655
were transient above the end. Trial peaked at 455,866,667. Events
grew by 502,116,812 and took 536,917.067 ms after commit. This timer
includes replay into a view, the watched rope and publication. Only
testkit has the in-process subscription. Run B measures the shipped
host with its own workload. Both reports are needed for the op-cap
decision. Five command membership probes were counted. The extra six
record reads in the reach estimate are inferred.

The checker accepted all eight cases and rejected three controls.
SHA-256 of `p5/peaks.json` is
`782c47ce1a3edb462231a112116022438db92ab03a27c47836cbf3bf56d91d8b`.

## E3, hidden order on macOS

The cross product was 3 history lengths × 7 slot sizes × 2 replay
prefixes. Each of the 42 cases issued one merge and one refusal. All
84 commands called `diff_since` once. Only the 21 refusals with a
nonempty critical prefix (`tail`) called `diff_since_named`. For
100,000 ops and a slot of 4,000,000 characters the results were

| Prefix | Merge, since | Refusal, since | Refusal, named | Merge total | Refusal total |
|---|---:|---:|---:|---:|---:|
| Empty | 35.611 | 36.823 | — | 63.531 | 48.086 |
| Critical | 0.008 | 0.011 | 0.004 | 11.921 | 11.192 |

The slowest command was the first merge in this table. Maximum
allocator usage across the cases was 185,061,019. The highest
case `ru_maxrss` was 240,058,368. A single measurement per cell
cannot estimate a tail probability. The checker rejected three
controls. SHA-256 of `p5/hidden_order.json` is
`fd4dff3b5a2545dc30cf4cb03c2a99d0725d6fdf104946d5939ad1b02837b329`.

## A and H12, Linux

The host had CPUs 0 and 1, 512,000,000 bytes and zero swap. The driver
and owner were outside its cgroup. Four people and eight agents shared
one signer across twelve connections, with eight hot and 10,000 cold
documents. Budgets were 96 MiB for judging and 80 MiB for views
(D110). After 120 seconds of warmup the measured interval was 1,800
seconds. There were 196 power samples at most 11 seconds apart.

**R2 missed by 7,920,640 bytes through the end check.** The host
started at 214,384,640. The old driver stopped sampling at 389,779,456
after the unlock, so its stored `passed` omits the independent reads
of eight hot and five imported documents. Its first reading in
`stress`, before any stress client started, puts the same host at
407,920,640. Only the simultaneous extra edits and reads are outside
R2 (D104 and [the plan](2-p6-9.md#11-observation-status-on-2026-12-26-utc)).
A lower budget or fewer connections must be tried before settling
the defaults unless the owner changes that scope.

The old records keep their digests. All four full Linux drivers
took the last judged reading too early. The diagnostic runs have
different inputs to the executable and cannot replace A.

| Driver | Old judged high water | RSS before stress | High water before stress | Above 400,000,000 |
|---|---:|---:|---:|---:|
| `6fb684615` (A) | 389,779,456 | 400,543,744 | 407,920,640 | 7,920,640 |
| `3089e9e87` | 389,459,968 | 400,625,664 | 408,178,688 | 8,178,688 |
| `a23e9bf2e` | 391,176,192 | 401,055,744 | 408,440,832 | 8,440,832 |
| `b584b2d92` | 390,082,560 | 401,391,616 | 408,731,648 | 8,731,648 |

In A, cgroup peak usage
reached 512,000,000, with 38,814 `max` events and zero OOMs or OOM
kills. RSS and cgroup usage measure different costs. There were
19,097 host readings. The logN = 17 unlock had 65 paired readings.
Host peak during it was 374,349,824 and owner peak was 136,769,536.
The maximum of the paired sums was 511,119,360. The probes before
and after it each saw twelve connections.

**R3 missed.** The proposed line is 16 ms for answer p95 from the
scheduled time. Of 29,941 attempted commands 29,940 committed and one
long branch got `GapBroken`. The timed window includes 28,159 committed
answers. The checks found no mismatching watched document or import
and no unpublished operation. The four viewers had no backlog at the end.

| Keystroke sample | Count | Mean | p50 | p95 | p99 | Maximum |
|---|---:|---:|---:|---:|---:|---:|
| Scheduled to answer | 24,270 | 8.582 | 5.770 | 31.192 | 54.843 | 235.175 |
| Sent to answer | 24,270 | 8.078 | 5.639 | 31.120 | 40.113 | 230.796 |
| Scheduled to viewer | 24,270 | 12.459 | 6.661 | 61.106 | 93.918 | 241.647 |
| Sent to viewer | 24,270 | 11.955 | 6.532 | 58.897 | 83.639 | 239.077 |
| Scheduled to viewer during imports | 2,487 | 63.495 | 60.264 | 104.671 | 143.680 | 241.321 |

The five nonoverlapping imports took 179.577 seconds together (9.98%
of the window). Their 611,735 frames, 215,989,367 bytes, went in 9,571
entries. The longest entry took 185.062 ms. Keystrokes scheduled
during these intervals account for 10.25% of viewer samples and 52.22%
of their summed latency. The remaining 21,783 averaged 6.633 ms by
subtraction of sums.

The import subset alone forces a viewer p95 of at least 60.263703 ms.
For nearest rank, 1,244 of its values are at least the median. The
95th percentile over 24,270 samples is the 1,214th largest. This holds
even if all observations outside these intervals were zero. It makes
no causal attribution. Answer timing has no import breakdown in this
build. The scheduled and sent answer sums differ by 0.504 ms per
keystroke on average. Even from send the answer p95 exceeds the line.

**After the load.** High water just before stress was 407,920,640 after
the independent check. The twelve clients each wrote 2,093,056 text
bytes in two ops and read back their documents. None was refused.
High water reached 443,162,624. This extra load is outside R2. The
resulting ledger for B and C is 2,281,705,472 bytes.

| File | SHA-256 |
|---|---|
| `p6/ipc_host_tail_latency.json` | `44a5700045ea80e8c98136a5d19435826ad762622bd87555908c0494b110acb3` |
| `p6/linux/ipc_joint_unlock_measurement.json` | `f7f16d6926390305a8e3a44c9c1f6526232e81e22ff7f9c5fe34c0e9683952fc` |
| Ledger after A | `cd7b030379beeeaba35e0e6f508ac2aade20a7b59ff859970e1cbc382aab29ac` |

### Import windows with the original host

A second full Linux load used the `6fb684615` host and the
`3089e9e87b703c9ca7c3a8b8f75dcee3804e4c3c` driver on 2026-12-26 UTC.
It adds the split after the clock stops. The host, starting store,
setup, import frames, schedule and owner executable matched A. The
public example seals a fresh unlock fixture for each run. The
fixture digest matched across the two records within this run.
There was no observed desktop input. Two background processes
reached 75% and 92% CPU respectively in individual samples. The
observations do not quantify their effect.

Of 29,941 requests, 29,940 committed and one long branch had
`GapBroken`. All five imports finished. Their intervals were
disjoint and totalled 178.792 s. A keystroke belongs to an import
if its scheduled time lies in that interval, endpoints included.
The measured population includes 24,270 committed keystrokes.

| Interval and clock | Count | p95, ms | p99, ms | Above 16 ms |
|---|---:|---:|---:|---:|
| During, scheduled to answer | 2,465 | 65.178 | 94.254 | 2,445 |
| Outside, scheduled to answer | 21,805 | 8.585 | 10.834 | 35 |
| During, sent to answer | 2,465 | 41.047 | 45.679 | 2,442 |
| Outside, sent to answer | 21,805 | 8.109 | 10.363 | 30 |
| During, scheduled to viewer | 2,465 | 105.791 | 138.824 | 2,457 |
| Outside, scheduled to viewer | 21,805 | 10.965 | 14.240 | 111 |

**The import group alone forces the miss in this run.** The pooled
answer p95 from schedule was 31.297 ms and p99 was 53.302 ms.
Rank 23,057 allows at most 1,213 observations above 16 ms. The
import group accounts for 2,445 of the 2,480 above that line.
Reducing every outside observation to 16 ms or less would still
leave an excess of 1,232. With all outside answers fixed at their
observed values, at least 1,267 inside would have to cross the
line. Even from send, 2,442 inside exceeded it. Outside, the longest
scheduled answer took 303.441 ms. These counts describe overlap.
They do not identify the component responsible or change A's result.

Both records passed the original checks. The split recombines by count and
sum for the answer from both clocks, the wait before send and the
viewer. The viewer group also equals the original within-run import
statistic. An independent check used the order statistics, threshold
counts and sums and rejected 36 mutations and boundary controls.
The aggregate report cannot reconstruct individual timings.
The high water was 389,459,968 bytes at the old cutoff and
408,178,688 after the end check, in a 512,000,000-byte cgroup. Across 68 paired samples the maximum sum including
the separate unlock was 526,233,600 bytes. All 12 clients were
present at both probes. There were no OOM kills.

| Diagnostic record | SHA-256 |
|---|---|
| Load | `8fae0e5718521a9962157c5103c3cd3d238141cdd28dd5fbcf33b67e03930d65` |
| Joint unlock | `dab561755bcc11713528364c5e17008f0a09545b89335f0cabcd15f488c38e0c` |

### Where keystrokes waited during imports

A separate full Linux diagnostic used counters in host and driver
`a23e9bf2e5b3821ae15065ca49b10d590fb1cd91` on 2026-12-26 UTC. It
kept A's input, workload, admission checks and durability. The traces
cost time and memory. These observations describe that run only.
Host high water rose from 391,176,192 at the old cutoff to
408,440,832 before stress. The container reached
its 512,000,000-byte limit, with no swap or OOM kills. There was no
observed desktop input. All five imports finished. Of 29,941
commands, 29,940 committed and one returned `GapBroken`.

| Planned time | Keystrokes | Answer p95, ms | Answers over 16 ms |
|---|---:|---:|---:|
| Inside an import | 2,418 | 63.840 | 2,397 |
| Outside | 21,852 | 8.530 | 33 |
| All | 24,270 | 30.817 | 2,430 |

For each keystroke, measure the wait from submission to the start of
engine work. Intersect that wait with the service intervals of jobs
served before the keystroke, from start through publication.
The 2,418 in-window waits totalled
69.430 s. They overlapped 65.434 s of entry service and 2.143 s of
Pull service, including 0.747 s of import admission proofs. The
sums count a shared interval once per keystroke that waited there.
Entry service itself had median 17.338 ms and p95 19.031 ms.
Of 9,571 entries, 7,514 took more than 16 ms.

Of those 2,418 keystrokes, 2 overlapped no entry, 113 overlapped
one and 2,303 overlapped two. Every one in the last group took
longer than 16 ms and waited across a Pull on its own connection.
For 2,302 of them, one entry had a later submission timestamp than
the keystroke. For the other keystroke both did. This is compatible
with one turn per connection, in order, and a busy reply slot.
The trace does not say when a connection became eligible.

Each of the eight hot streams built exactly one step for each
of the 9,571 entries in the five imports. Of those 76,568 steps, 76,528 were unaffected and
40 advanced just the tree. They made 8 × 611,735 = 4,893,880
logical admission-header reads for proof. The tree steps also made
2,560 reads for advancement and read 40 frames. Proof for the
unaffected steps took 1.988 s in total. These are logical accesses,
irrespective of cache hits. The integrity checks include unaffected
groups.

Holding the recorded intervals fixed, subtracting all overlapping
Pull service from each answer leaves p95 at 30.015 ms and 2,428
above 16 ms. Subtracting just import proof gives 30.500 ms and
2,430. Subtracting entry service alone gives 9.012 ms and 286.
These are paired differences, with no change of schedule. They
motivate measuring entry work. They do not predict the effects of
an optimization or justify dropping any integrity check.

SHA-256 of the answer and unlock records, respectively, followed by
the host job and driver sample traces.

```text
730dbc82de22ce93685e9e1af6c4f8c81b2cdaaebd5541967e7934a2c03b22e2
78593e0b53be7993e4576f5cef8c16e6f4d4b3dd6ad47c25ffd823a9d589f91b
da8e2e4622b81369a3127df90b35fa73daa25642fe2b560f692512fc19596a06
180a2175481317dfe761a3eb0defc7e5465c7addda90a0b87627fb39daa6d6a5
```

### Entry service and writer turns

A further full Linux diagnostic used
`b584b2d92444473e28a4f0fd6b387af00f84cdea` on 2026-12-26 UTC. The
workload, round robin, frame checks and durability stayed as in A.
The diagnostic added host clocks, a queue scan and a second trace.
Desktop services were active at times. No user input was observed.
Host high water rose from 390,082,560 B at the old cutoff to
408,731,648 B before stress. The container reached its
512,000,000 B limit with swap off and no OOM kills. All five imports
completed. Of 29,941 commands, 29,940 committed and one returned
`GapBroken`. Judge R2 through A's end check and R3 by A's latency samples.

The two traces joined on the writer's dispatch order. There were
286,077 jobs, including 39,524 writes (29,941 commands, 12 stress
writes and 9,571 entries). A stream advance confirmed the size of
every entry. The entries admitted
611,735 frames. All passed through strict verification and a stored
grant read. Entry service took 165.326 s in total, measured from
dispatch through publication. Its median was 17.419 ms, p95 19.265 ms.
7,588 entries took more than 16 ms.

| Part of entry service | Calls | Exclusive seconds |
|---|---:|---:|
| File backend `sync_data` inside commit | 9,571 | 96.425 |
| Strict verification of new frames | 611,735 | 14.779 |
| Reachability index | 611,735 | 14.080 |
| Rest of commit | 9,571 | 9.586 |
| Other admission work | 611,735 | 7.961 |
| Grant read and decode after the header check | 611,735 | 6.360 |
| Genesis check | 9,571 | 2.914 |
| Incoming decode | 611,735 | 2.861 |

These are selected non-overlapping elapsed times, including any time
descheduled. The clock charged only the innermost scope. One further
sync occurred inside an entry outside its commit phase. During entry
settlement the backend saw 6,357,864 writes of
26,006,490,048 B in total and 2,808,181 reads of 11,513,647,104 B.
These are logical I/O counts. They do not measure physical traffic.
The median in-commit file sync took 9.971 ms, p95 11.488 ms.
The sync scope alone accounted for 58.3% of entry service.

| Keystrokes by planned time | Count | Answer p95, ms | Over 16 ms |
|---|---:|---:|---:|
| Inside an import | 2,428 | 62.734 | 2,408 |
| Outside | 21,842 | 8.394 | 33 |
| All | 24,270 | 30.416 | 2,441 |

The in-window waits totalled 69.562 s, of which 65.638 s overlapped
entry service. Of the 2,428 waits, 2,322 intersected two entries.
Each of these also intersected one Pull on the same connection. In
each, exactly one of the two entries was submitted after the
keystroke. Another 103 waits intersected one entry. Of those entries,
34 were submitted after the keystroke and 69 were not. Three waits
intersected no entries.

Across all waits, there were 2,356 intersections with entries submitted
after the keystroke. In every such case the writer had received the
keystroke by entry dispatch and it was at its connection's queue head.
The dispatch scan found it eligible in 1,967 cases. In the other 389
the writer still awaited `ReplyFree` after a Pull. In 387 of
these, the release submission stamp fell after the entry start stamp,
at most 69,583 ns later. In two it fell earlier. The sender stamps
before sending and the writer stamps the start after selection. The
earlier stamp alone does not show the release was available to the
scan. The writer received all 389 releases after the entry published.
No connection took two turns while a measured keystroke was eligible
and waiting. This says nothing about the duration of a busy slot.

**An earlier slot release alone would not change these turns.** Match
the writer's job and queue records by dispatch number, connection,
kind, request key and submit and start stamps. All 389 cases with a
held reply involved the same two connections. The immediately
preceding job was a Pull on the keystroke connection C. The importing
connection E had already received service before that Pull. The
keystroke was at the head of C's queue at the next selection. Its
release reached the writer only after E's publication. All 389 answers
took more than 16 ms.

The writer rotates the ring to the selected connection and returns
that connection to the tail. Thus E was ahead of C immediately after
the Pull. Connection identifiers are not reused in the run. New
registrations append, retirement preserves the remaining order and a
scan without a selection does not rotate. There was no intervening
selection. With the same queues, ring and other eligibility flags,
making C eligible at that scan still picks E. In the other 1,967
cases C was eligible already. Selecting C over E in either situation
would change the dispatch rule.

The consecutive turns matter. From an order E, D, C after the Pull,
selecting D while E is unavailable leaves C, E, D. C can then precede
E. The two connections' last service numbers alone cannot prove the
order. The check rejected twelve changes to the witness conditions,
including an intervening turn. It makes no prediction for a run with
different timings or a different order of arrivals. A read-only
Qwen4-Max review of the writer and argument found the witnesses
sufficient for that selection. It did not inspect the run data.
The release could still affect a subsequent selection.

As a scale check, subtract from each answer just its wait overlapping
the 1,967 eligible cases above. The resulting p95 is 16.019 ms.
Subtracting all 2,356 later cases instead gives 14.108 ms. The first
leaves 23,051 answers at or below 16 ms, six short of rank 23,057.
These are calculations on fixed records. A change in the order of
service would change the waits themselves.

There are totals for inner scopes, but no absolute times. For entry
length L, overlap h and combined duration p of disjoint scopes, their
contribution to the overlap is between max(0, h + p − L) and min(h, p).
Subtract each bound per entry per keystroke before taking the nearest
rank. Even taking the largest possible overlap for the genesis check,
incoming decode and grant together leaves p95 at 27.874 ms. This
does not predict a speedup. It provides no basis to skip validation,
change fairness, or relax durability.

The SHA-256 of the manifest binding the inputs, raw jobs, samples
and second trace is
`24f5d1429fd5449f7842805a2766156f865ccfe791cc1e111631a8eb759d270b`.
The joined entry summary has SHA-256
`85f8cf770474cf76300998de25bfb3fbb16fc4f073ac1c27a43369873af8412f`.

## H12, macOS

Native arm64 ran the same seed and corpus with twelve connections,
120 seconds of warmup and 1,800 measured seconds. No overlapping
build or benchmark was launched. The 195 power samples were at most
11 seconds apart. Desktop input was observed late in the run. These
measurements describe that session and do not isolate OS scheduling.

**Unlock.** Of 17,789 host readings, 42 were paired with the owner
unlock. The largest paired sum was 470,106,112 bytes. The individual
peaks there were 332,873,728 for the host and 137,232,384 for the
owner. The connection probes both counted twelve. Sampled host RSS
rose from 214,499,328 before load to a peak of 338,509,824 in the
old window. The subsequent reading after verification was 382,124,032.
This is sampled RSS. R2 applies only to the Linux host.

**Load.** 29,940 of 29,941 commands committed. One got `GapBroken`.
The timed window contained 28,159 committed answers. The driver
found no mismatching import or watched document. No viewer had
pending pushes at the end. The answer p95 of 41.158 ms exceeds the
proposed 16 ms.

| Keystroke sample | Count | Mean | p50 | p95 | p99 | Maximum |
|---|---:|---:|---:|---:|---:|---:|
| Scheduled to answer | 24,270 | 13.422 | 9.257 | 41.158 | 73.084 | 238.435 |
| Sent to answer | 24,270 | 12.542 | 9.065 | 40.828 | 50.974 | 125.240 |
| Scheduled to viewer | 24,270 | 18.290 | 10.131 | 74.646 | 118.020 | 268.050 |
| Sent to viewer | 24,270 | 17.411 | 9.938 | 70.905 | 105.254 | 198.150 |
| Scheduled to viewer during imports | 2,827 | 74.694 | 70.048 | 131.250 | 176.569 | 268.050 |

The five imports took 203.046 seconds in total, 11.28% of the
measured interval. They contained 11.65% of the viewer keystrokes
by schedule and 47.57% of their summed duration. At least 1,414
samples were at or above their median of 70.048 ms. That already
covers the 1,214 values needed for a global p95 floor. Outside
imports the viewer mean was 10.854 ms. The historical driver
cannot assign *answer* delays to the import windows.

The separate twelve-client stress step started at 382,124,032
bytes and reached 584,859,648 sampled resident bytes. All twelve
writes committed and read back. This is outside the load and the
unlock. A paired sum is neither the peak of that step nor a bound
on other activity.

| File | SHA-256 |
|---|---|
| `p6/macos/ipc_joint_unlock_measurement.json` | `05fc303acd3fe77e32d89cf60d5e7d7ea1f22434a5d35d0fe00a00f7668d43f6` |
| Accompanying `load.json` | `e744189402bcda9dae1d463823def14ffecd32f00fc1d2acff754f8012bced4e` |

## B and C, writing and starting after a kill

The store both runs took from A was 2,281,705,472 bytes. Its SHA-256
was `cd7b030379beeeaba35e0e6f508ac2aade20a7b59ff859970e1cbc382aab29ac`.
All runs used copies. Both original Linux rows remain **NOT TESTED**.
The macOS rows below ran to completion.

### Linux failed before launching the host

In B and C the driver and its child share a container. The Linux
kernel stopped the driver during setup with one OOM kill in each
attempt. The container exited with 137. The limit was 512,000,000
bytes and swap was off. Each input copy on the volume had A's
complete digest. Each destination below was exactly that many
initial bytes of A. No request, kill of a holder or startup
observation was made.

| Scenario | First copy, bytes | One repeat, bytes |
|---|---:|---:|
| B, writer | 1,838,874,624 | 1,484,242,944 |
| C, ready | 1,668,775,936 | 1,510,514,688 |

A separate size study on the same build and memory limit completed
the copy twice and failed once. That made it worth attempting the
missing runs once more. The repeat above was fixed before either
retry and kept the original command, resources and store. Both
failures recur before a timed command. These observations locate
the interruption. They do not isolate which pages caused it or
show what the product host would have done at this limit.

### B, macOS

Each request inserted four ASCII bytes at the same position one
million times, on its own cold document. They sent 16,000,347 bytes
in 62 parts each. All three committed. Both senders beside each
request finished. There were 90 power samples at most 11 seconds
apart. A desktop process reached 104% CPU in one background sample
during this run. The magnitude of any effect on latency is unknown.

| Request | Sending the parts, ms | Finish as seen by the sender, s |
|---|---:|---:|
| 1 | 82.656 | 91.927 |
| 2 | 83.696 | 264.439 |
| 3 | 81.740 | 431.073 |

**Size and clock.** This is the million-insert shape selected in
the plan. Each request was 776,869 bytes short of 16 MiB. D uploads
all 16 MiB but aborts before settlement. Neither exercise by itself
measures the exact-size transaction in S2 §4.3 (NV2).

The finish interval includes confirming the parts, any retransmission,
the queue, processing and the reply. This timer cannot give the hold
of the writer alone. The store accumulated history between requests.
One size in this order cannot show the effect of changing the op count.

The small writer scheduled one command every 50 ms, one in flight
at a time. All 15,935 succeeded. Of those, 15,749 were due or in
flight during settlement. In this group, p99 was 424,100.700 ms
from the schedule and 8.077 ms from send. The longest interval from
send was 431,045.913 ms. Commands held up on the client still had
to be sent before the run could end.

**A lower bound on that backlog.** Both clocks measure to the same
answer for each success. In the same 15,749 requests, at least 788
had a duration from schedule of at least 395,949,662,833 ns (p95,
rank 14,962). At least 15,592 had a duration from send of at most
8,077,250 ns (p99, rank 15,592). Their intersection has at least
631 requests. Each of these waited at least 395,941,585,583 ns
before send. This bound needs no assumption about the pairing of
the two ranked samples. The difference of the sums also puts the
average pre-send delay at no less than 186.540 s in this group.

The driver also tried a new connection each second. Of 886 attempts,
757 hit the connection limit. The remaining 129 had p99 of 6.834 ms
from schedule. A connection can answer `hello` while the engine is
busy, but registration holds its slot until the engine can process
the close and retire the client. The probe totals alone do not
identify the cause of each refusal.

SHA-256 of `p6/macos/ipc_writer_latency.json` is
`8dbfe91329b47fa56da9756f730647e40caeecaea2a18bc82aa36e299d623d2e`.

### C, macOS

Each trial made one empty-effect commit, killed its holder with
`SIGKILL` and read the entire file before starting the host. The
timer ends at the first answered `hello`. Each of the ten headers
required recovery and had the expected two-phase bit. In the first
trial of each kind a separate copy checked which repair ran. The
callback count was three for full repair and zero for quick repair.
The other eight entries intentionally have no such witness.

| Repair | Five starts in order, ms | Median, ms | Maximum, ms |
|---|---|---:|---:|
| Full | 1,109.453 / 1,106.377 / 1,098.000 / 1,105.118 / 1,110.951 | 1,106.377 | 1,110.951 |
| Quick | 95.119 / 77.016 / 79.951 / 77.771 / 77.021 | 77.771 | 95.119 |

The first independent reader required an integer for every witness
and failed on the second sample. Rechecking the same artifact with
the rule above passed. Two sets of 108 controls checked the
correction. The product uses full repair. Doubling this platform's
maximum, rounding up to ten seconds and applying the 30 s floor
gives 30 s. Linux has no completed result on the original driver
under the prescribed memory limit.

SHA-256 of `p6/macos/ipc_host_ready_measurement.json` is
`b5e3e6e502fce9daf46c7a9b04bcdf01538c7064db0a30d570d715bba6557023`.

### Larger Linux container, diagnostic only

The same Linux executables, input and workload completed at 4 GiB.
The driver and the host shared the cgroup. The writer run reached
4,294,967,296 bytes in that cgroup, including file cache. There
were no OOM kills. Two desktop processes each exceeded 75% CPU in
one background observation. Their effects on timing are unknown.
Neither run supplies a D104 observation.

- B committed each of the three million-op requests. Its three
  finish intervals were 107.566, 205.958 and 264.868 seconds.
  Of 11,753 small commands, 11,567 overlapped settlement. For those
  the scheduled p99 was 259.300 s and the p99 from send was 4.026 ms.
  The maximum from send was 264.820 s. Of 609 new connection probes,
  547 hit the limit.
- C, five starts of each kind, had median and maximum 6,063.362 and
  10,369.027 ms for full repair, 120.958 and 262.885 ms for quick.
  The first witnesses again recorded three callbacks and zero.

| Diagnostic | SHA-256 |
|---|---|
| B | `d2245e81a8dc3e0291543f0905eb413e7e669ee10a016385e83485c550a1a3ce` |
| C | `8f6dc675712219f60d0522e752b43ebcc4999954d43a095c5150499a324f68e4` |

### Linux with a different copy loop, diagnostic only

On 2026-12-26 UTC the host from A ran with driver
`d2c0b43d7d4c86905000bf69e8b6a1cb20f944f1`. This driver syncs the
destination's data after each 8 MiB of ledger writes, including the
last partial batch. Three preliminary copies matched the stopped
source byte for byte, including its length and permissions. The
source volume was mounted read-only. The driver and its children
shared 512,000,000 bytes with swap off. This changes how pages can
be cached before timing. It cannot replace a record on the original
binary.

**B reached the host and failed.** The driver sent all 62 parts of
the first request in 70.996 ms. The connection ended 193.668 s later.
No second or third request began. The container reported one OOM
kill 200.125 s after launch. The host died. The later process
listing showed only the shell and the driver, which still held
40,372 KiB of RSS and later exited 1. These observations point to
the host as the OOM victim. The event gives no victim PID. The
shared cgroup here differs from D104's host-only container. The final cgroup
peak was 512,004,096 bytes, 4,096 above the configured limit. The
placement snapshot taken before the workload still showed zero
kills. The record of the completed container supplies the final
counts. These observations do not identify the allocation that
triggered the failure.

Of 43 small writes, 40 before upload and two during upload succeeded.
One during settlement lost the connection. Of 316 connection probes,
13 succeeded, 183 reached the connection limit and 120 could no
longer connect. A separate byte-matched copy of the stopped database
passed redb's integrity check after recovery. Scanning the request
keys and chunk keys in every creating namespace for the run's seed
and four writer IDs found the 42 acknowledged small writes, each
with one committed operation and one chunk. It found no request row
or chunks for the unanswered small write or the large write. This
checks persistence for those IDs, without inferring a failure time
inside a transaction. The source digest was unchanged.

**C completed.** Full repair was the product mode. The first full
and quick starts had independent witnesses of three and zero
callbacks. All ten headers requested the expected repair. One
background process reached 109% CPU in one desktop sample. There
was no observed user input. The run gives no estimate of that
process's effect.

| Repair | Five starts in order, ms | Median, ms | Maximum, ms |
|---|---|---:|---:|
| Full | 18,331.238 / 18,004.914 / 18,089.802 / 18,558.016 / 19,913.140 | 18,331.238 | 19,913.140 |
| Quick | 800.265 / 694.524 / 656.192 / 807.156 / 697.610 | 697.610 | 807.156 |

The deadline rule applied to this diagnostic would give 40 s.
The production value still needs a decision on the measurement
method and confirmation on the final build. Checks of C rejected
13 mutations. Nine changes to the failed B evidence were detected.

| Diagnostic | SHA-256 |
|---|---|
| B, failed | `5d631204bff8fae7e3887a08fe83b739c0d8fe36f126962bff0961d8dfe48fd7` |
| C | `099d205f036b6b3b97481e56612ada262b8545e007a887573220407920fc521d` |

### Smaller requests on A's store, diagnostic only

Each size began with A's final store. The three requests at that
size shared a run, each on a different cold document. They had six
base IDs and n four-byte inserts at one gap, giving
155 + 6 × 32 + 16n bytes and n signed operations on success.
All completed runs used the original release binaries, the same
50 ms small writer and the one-second connection probes. On Linux
the limit was 512,000,000 bytes with swap off.

| Platform | n | Bytes | Parts | Three finish intervals, seconds | Small commands overlapping settlement | Their scheduled p99, ms |
|---|---:|---:|---:|---|---:|---:|
| macOS | 4,096 | 65,883 | 1 | 0.425 / 0.590 / 0.635 | 34 | 596.390 |
| macOS | 10,000 | 160,347 | 1 | 0.930 / 1.505 / 1.190 | 74 | 1,464.970 |
| macOS | 16,384 | 262,491 | 2 | 1.745 / 1.740 / 1.822 | 108 | 1,738.332 |
| Linux | 4,096 | — | — | OOM during the copy after 1,557,200,896 bytes | — | — |
| Linux | 10,000 | 160,347 | 1 | 1.740 / 2.636 / 4.598 | 181 | 4,509.116 |
| Linux | 16,384 | 262,491 | 2 | 2.798 / 6.279 / 7.265 | 329 | 7,077.875 |

All 15 measured writes committed. None of the 88 connection probes
was refused. For 10,000 and 16,384, the first finish interval per
op was 93 and 106 µs on macOS, 174 and 171 µs on Linux. Counting
the later writes too, the ranges at these two sizes were 93–151
and 171–460 µs per op respectively. The input count grows linearly
in this family. The timings give no uniform cost per op, deadline
or safe memory bound. In particular the one-second criterion of
D136 concerns two specific diff measurements.

The driver marks these sizes `other`. Counts, sizes, parts, input
identities and the successful responses were checked separately.
The five positive records rejected 89 mutations. The row for B
still concerns the unreduced workload.

| Diagnostic | SHA-256 |
|---|---|
| macOS 4,096 | `f3821a39933baef5437438a4388405a153aced3f8c9f51563442336afba9b019` |
| macOS 10,000 | `59e1c93ab8d5a84e33c632c91b142c63389ca687acd42b47758c6cc608ebdce9` |
| macOS 16,384 | `7be147c83977b16fff4af61bb464747f45090b3309c96969adf68e3b43cb7e9c` |
| Linux 10,000 | `cb44666bf1ef088d10e3875cfbaef4289cefd460338c7067ddad8b45edd451ac` |
| Linux 16,384 | `bdf6ca66960d7e7663a1ddc5e352a3c499999575d0d860ba5a3a9fd93ff160a0` |

### Exact size with 10,000 insertions, diagnostic only

On 2026-12-26 UTC, driver `06f63a4c5f7b43a6577c8cbf08c4e2a3efe444e1`
settled 16 MiB edits through B's sender and receipt checks. It used
A's final store and B's 50 ms small commands and one-second connection
probes. Each run started from a fresh copy, using the 8 MiB flush
loop on Linux. Its three requests went to distinct cold documents.
Each had six heads and 10,000 insertions at the same gap. The
canonical form took 347 + 12 × 10,000 + 16,656,869 = 16,777,216 B
in 64 parts. Four uses 4,164,217 four-byte scalars and one ASCII
character. ASCII uses 16,656,869 one-byte characters. The request
digests matched across systems and builds for each shape and document.

The first runs used the original hosts at `6fb684615`. Finish runs from the
acknowledgment of the last part through the big request's answer,
including the upload check, any resend, queue and settlement. For
each row pool the small commands whose interval from scheduled time
to answer overlapped finish. The fraction counts how many of them
went out at or after the big request's answer (`sent ≥ answered`).
This differs from selecting commands *scheduled* after that answer.
Both p99s use the overlapping commands with different starting times.

| Host | Shape | Three finishes, s | Sent late / overlapping | From plan p99, ms | From send p99, ms |
|---|---|---|---:|---:|---:|
| Linux | Four | 4.614 / 7.804 / 3.570 | 316 / 319 | 7640.824 | 2.115 |
| Linux | ASCII | 5.345 / 6.583 / 5.118 | 338 / 341 | 6420.450 | 2.084 |
| macOS | Four | 1.286 / 2.979 / 1.513 | 113 / 116 | 2927.009 | 1502.967 |
| macOS | ASCII | 1.298 / 1.519 / 1.532 | 85 / 88 | 1524.012 | 1521.376 |

Of the overlapping commands, one per large request went out before
the large one was answered. The rest were waiting behind it at the sender.
For example, for Linux Four, p99 from send is rank 316 of 319. It
leaves out the three longest waits. Looking only at that column
would miss the queue.

The next runs timed the write transaction on a separate host build,
`2e6e35301ee28b11a55484c9973afc64fcb7c141`. It sampled just the three large
requests per run. Span starts when the immediate write
transaction is returned and ends when commit returns. Body ends just
before calling commit. Acquisition and release occur within the calls.
Body is a lower bound on the hold, and the interval from starting
the transaction call through commit return is an upper bound. The
probe wrote after the transaction. The times belong to these runs
alone. Do not subtract them from the earlier sender times.

| Host | Shape | Three transaction spans, s | Three bodies, s |
|---|---|---|---|
| Linux | Four | 4.628 / 2.783 / 2.685 | 4.101 / 1.779 / 1.561 |
| Linux | ASCII | 4.489 / 6.005 / 4.627 | 3.801 / 3.291 / 3.192 |
| macOS | Four | 1.051 / 1.296 / 1.310 | 0.852 / 0.782 / 0.784 |
| macOS | ASCII | 1.046 / 1.494 / 1.343 | 0.785 / 0.860 / 0.796 |

All 24 requests committed with 10,000 operations each. There was no
small-command or connection refusal. The four Linux runs each reached
the shared 512,000,000 B limit, with swap off and no OOM kills. This
gives no safe bound on memory or duration, even at this operation
count. The one-second calibration in D136 concerns the signed diff
cases. These runs are diagnostic (`other`, publication disabled).
They leave the original B result and `ipc_writer_latency` row open.

The input check re-encoded each request and verified its digest.
Independent time checks rebuilt the windows, queue delays and nearest
ranks from the raw samples. The run checks rejected 140 mutations
across eight runs (two OSes × two shapes × two host builds).
The following hashes cover the original-host
`nv2-result.json` files.

| Host | Shape | SHA-256 |
|---|---|---|
| Linux | Four | `e1bbf769b11213e4405cbb4fb013c7b4c93f9e7f5c6a4092ba875d93902afd43` |
| Linux | ASCII | `e908383c5406317f537bc247f0fdf80d2da34a87c5fa0f4bb423f61d11d6bc29` |
| macOS | Four | `7f6ca8ad6577d6b52772315735a7bbbc97708ddcf3b248927b171ba794da7d1a` |
| macOS | ASCII | `1589beeb08eb693e74a94855749c9b804d1d729648e464c7a255c3185cdcf763` |

### How many operations a single edit builds

This is a count on the signed v1 rules at `77e951466`. No limit on
the count has been set. Let F count generated operation bodies of a
completed `doc.edit` plan in order, including duplicates, before any
deduplication or wake. It excludes the work of other requests.
Equal whole text and an empty splice build nothing. An explicit
replace with the original character can still build a delete and an
insert. A larger replacement can build several inserts. The number of splices, the bytes of the request,
the number of distinct IDs and F measure different things.

**Capacity of the first body.** Let h count the actual parents and
authorization dependencies of the first operation. Its envelope takes
213 + 32h bytes. A replace's delete and first insert are siblings.
An insert that fits at all has at least 11 bytes of capacity, since
1,048,576 − 213 − 32h = 32(32,761 − h) + 11. An insert continuation
has one parent and no remaining witness. A nonfinal continuation
therefore uses at least 1,048,328 text bytes, allowing for the cut at
a UTF-8 boundary. The next edit inherits at most two parents and
needs no further witnesses.

The number of IDs in the request base can be one even for a very
wide first body. Insert a seed covering creation and the grant. Give
each of h concurrent single-character insertions the same seed as
parent, a distinct intent and, after the first, the preceding
insertion as an authorization dependency. The last L head covers
all h text heads. Replacing the entire text with 12 ASCII bytes in
one explicit splice took 211 request bytes in each of these engine
tests. Each began with an admitted signed entry.

| h | Body lengths in order, bytes | Signatures | Settlement |
|---:|---|---:|---|
| 32,760 | 1,048,533 and 1,048,545 | 2 | Committed |
| 32,761 | 1,048,565, 1,048,576 and 246 | 3 | Committed |
| 32,762 | First delete needs 1,048,597 | 0 | BaseNotRepresentable |

Adding 10,001 one-byte insertions at gap zero before the last splice
gave the same G9 refusal, including its exact detail. The builder
processes the replace first. The tests checked text, IDs, status
after reopening and identical resend. They make no resource claim.

**Whole input.** An exact search deletes J scalars and inserts I.
Each deletion and each insert chunk consumes at least one of them,
including after a slide. Hence F ≤ J + I = D ≤ 10,000. One-sided,
precheck and budget fallbacks have at most one hunk. With u > 0
inserted bytes they give F ≤ 2 + ceil((u − 1) / 1,048,328), including
at most one deletion. That is at most 19 on the wire and 4,099 even
for u up to the u32 byte limit. A pure deletion costs at most one.

The work budget makes the stronger bound **4,470** possible. Write
S for the number of matched scalars in the chosen path after trimming.
The middle lengths are n = J + S and m = I + S. At most S + 1 hunks
are separated by matches. Slides preserve lengths. At most 40,000
bytes are inserted, so only the first hunk processed can need an
extra chunk. Thus F ≤ min(D, n + 2, m + 1). If F ≥ 4,471, then
n ≥ 4,469, m ≥ 4,470 and D ≥ 4,471.

The search charges even for a probe returning no point. Rounds
0 through 4,469 require 4,470 × 4,471 / 2 = 9,992,685 probes and
round 4,470 at least 4,470 more. If D > 4,471, round 4,471 needs at
least 4,470 probes. Otherwise its last diagonal is 2J − 4,471,
starting at −4,471 or −4,469 in steps of two. That costs at least J
probes. The S chosen matches also cost one unit each, so this last
contribution is at least n. Either case gives W ≥ 10,001,624,
contradicting the signed 10,000,000.

For equality, separate 2,235 copies of `a` with 2,234 distinct
scalars starting at U+4E00 and replace all the `a`s by `b`s, with
one head and a current base. Matches occur only at diagonal zero.
There is one per separator, with no slide. The final round visits
2,235 diagonals through zero. The observed W was
9,992,685 + 2,234 + 2,235 = 9,997,154. The engine built and signed
4,470 operations.

**Explicit splices.** The base must cover document creation, so the
number b of base IDs is at least one. The encoded size is
155 + 32b + Σ(12 + u), with u the text bytes of each splice. If
that splice generates f bodies, 2(12 + u) − 13f is nonnegative
and at least 9 for odd f. For f ≤ 2 this follows from u ≥ 1 at
f = 2. Three operations need at least two inserts, hence u ≥ 12.
For f ≥ 4 there are at least f − 3 nonfinal continuations. At
16 MiB the doubled budget for all splices is at most 33,554,058.
Taking F = 2,581,081 would leave only 5 and require an odd f.
Larger F exceed the budget outright.

The shape with 1,290,540 adjacent single-character replacements
takes 16,777,207 bytes on one head and gives **2,581,080** bodies.
This is an encoding and plan bound. The maximum was not committed
end to end. A much smaller example did commit. On 5,001 `a`s,
replace the first 5,000 individually with `b` for 10,000 operations
in 65,187 bytes. Append a deletion of the last character and the
result is 10,001 operations in 65,199 bytes. Both returned ten pages
of IDs. Tests covered 9,999 through 10,002 with replacements, with
6,000 additional no-ops and with pure inserts, each under two cache
settings. All 24 cases committed. Resend signed nothing. A limit of 10,000
would change the 10,001 and 10,002 cases. It would have to preserve
conflict, authorization, dependency and G9 priority.

## D, idle sockets and transfers

The host settled for two seconds at each count from zero through
twelve. Each connection completed `hello` and then sent nothing.
Both hosts refused the thirteenth. A per-connection figure divides
the two endpoint readings' difference by twelve, rounded towards
zero. The protocol reserves space for later use too.

| Platform | Initial RSS | RSS at 12 | Increment per connection |
|---|---:|---:|---:|
| Linux | 98,738,176 | 99,053,568 | 26,282 |
| macOS | 156,319,744 | 156,729,344 | 34,133 |

The driver dropped the twelve idle connections before this test.
A separate connection sent `write.begin`, all parts of 16 MiB and
`write.abort`. The overlap window begins at `send_parts` and ends
at its return, before the abort. Merely touching an endpoint does
not count. The background writer scheduled a one-character
edit every 50 ms on another document with one in flight. Of 1,261
commands on each platform, 1,201 had an interval from schedule to
answer that overlapped a transfer. All succeeded and all senders
finished. The following p99s use just those 1,201 commands.
The transfer stops before settlement, which B exercises separately.

| Platform | Transfers in the 60 s run | p99 from schedule, ms | p99 from send, ms |
|---|---:|---:|---:|
| Linux | 1,492 | 12.606 | 2.078 |
| macOS | 1,130 | 9.488 | 7.256 |

| Record in `p6/` | SHA-256 |
|---|---|
| `linux/ipc_buffer_idle_measurement.json` | `ebe9c9f46d6cc943228f69feae0293b9c794ac068035eb4dd3e10fd4d642d24e` |
| `macos/ipc_buffer_idle_measurement.json` | `825ce717c5fd696dcad71e61c1d4f6843447d85bb0a05ba0e19da2f73bb2e59e` |
| `linux/ipc_buffer_latency_measurement.json` | `b35436b2c8accf61eea17459560c6964305031f708006f859fc3ccc5ce61c972` |
| `macos/ipc_buffer_latency_measurement.json` | `51aabca41e09295b76d0e0ff26b8148cadd59d851db912b832d73249ccae489c` |

## F, counts on macOS

The three full runs on 2026-12-25 UTC used the same release build of
`p5` at `6fb684615`, seed 182. The desktop was busy. Counts and
allocations are the evidence here. No latency decision uses these times.

**A3.** For each history length H in 1,000, 10,000 and 100,000, there
were 100 warm-up appends and 1,000 measured append/read pairs per mode.
Write B = 1,000(H + 100) + 499,500 for the sum of lengths before the
measured appends and A = B + 1,000 for the sum after. Both members of
each pair of counters had the value in the table.

| Mode | Judgment rows and trusted replay | Command scanned and fed | View scanned and fed |
|---|---:|---:|---:|
| Warm | 0 | 0 | 0 |
| Cold | B | B | A |
| Deliberately stale | 0 | A | A |

All 54 counts agreed. Across 9,000 measured pairs no forbidden work
was recorded. A warm append still does the work of the new operation.

**Charge.** Each cache in this experiment had 96 MiB. The two 96 MiB
budgets differ from A's 96 and 80 MiB. On the 31 charged samples,
charge divided by bytes freed ranged from 1.000109 to 1.146324.
This covers hot text, text with undo, multiple views and the main
tree view. It supplies no bound for untested inputs. At a history of
10,000, a commit updated 1, 3 or 10 branch views respectively. The
judging replica and those views together were charged 3,349,398,
6,699,762 and 18,426,036 bytes before the update.

| Tree observation | 10,000 nodes | 1,000,000 nodes |
|---|---:|---:|
| Freed by dropping one reloaded judging tree | 12,047,438 | 1,101,537,686 |
| Freed by dropping one reloaded MAIN view | 12,047,438 | 1,101,537,686 |
| MAIN view charge | 13,675,344 | 1,262,718,672 |
| Two node maps | 2,821,038 | 287,392,542 |
| Allocator peak including fixture setup | 50,974,253 | 3,662,704,081 |
| Process high-water RSS | 77,021,184 | 4,497,702,912 |
| Export pages at 4,096 nodes | 3 | 245 |

Each failed trial returned `OutOfRange` and restored the tree once.
The setup includes a separate calibration copy. A single reloaded
tree at a million nodes already exceeds the D104 container. Sharing
the judging tree with MAIN could save one copy at the cost of proving
that changes on other branches and all failed trials leave MAIN correct.
The two maps were measured before D133's net-change implementation.
Their size cannot establish how much that implementation saves.

**Tables.** After 1,000,000 text operations, rebuilding the derived
tables preserved the checked answers, including 1,004 sampled membership
queries with their candidates. The 19 tables occupied 114,492 pages of
4,096 bytes. Stored data (337,001,367), metadata (46,110,333) and
fragmentation (85,847,532) sum to 468,959,232 bytes. The rebuild made
4,000,013 reach-index puts. Its 7,886,138 page writes included 7,771,347
rewrites of pages already touched. The single append before the rebuild
wrote 47 distinct pages once each. Rebuild time on the busy machine was
94,828.847 ms. These figures describe the workload before D119.

The raw records and published copies agreed byte for byte. For each run,
separate checks rejected a missing case, a wrong sample count and an
inconsistent measurement. The A3 counter control also changed its
recorded reference.

| File | SHA-256 |
|---|---|
| `p5` executable | `d7332d875e08bcf74e4d861594cd852182f26ed4b08ab9c6666a90c9eb88bcf5` |
| `p5/a3.json` | `4cfa92db7be7c2dcadfe1a48f5389298654e2e57b9660901a83308ff0346c4d4` |
| `p5/charge.json` | `36a1c5cdfcd286f356db2f89ecd1cd3ddd64a4f8b656fde69a3b3c22f08a3e01` |
| `p5/tables.json` | `a111a357fdfee495b4454979e7b0f22f862b83afb22f54533f6adc82b40db220` |

## A full run of the D114 study

On 2026-12-26 UTC the release of `6fb684615` on Linux arm64 ran the
four cases in a 512,000,000-byte container. Each used 12,000 primary
ops, then 12,000 undos of one intent, either in a line or as siblings with
the same parent. The load replays the tree during open. For text it
measures the requested text replay after open. Each checked the
visible result and the exact frontier after reopen. A line had one
head, a fork 12,000. Each tree case read and replayed 24,001 frames,
each text case 24,000.

| Case | Questions to the index | Load, ms | Peak over the case by the allocator, bytes |
|---|---:|---:|---:|
| Tree line | 12,000 | 36.258 | 61,076,873 |
| Tree fork | 144,011,999 | 61,309.908 | 69,867,413 |
| Text line | 0 | 746.198 | 47,644,605 |
| Text fork | 11,999 | 15,854.314 | 56,358,627 |

For these histories with n primary ops, the first tree undo asks
about n moves. Each later undo in the line takes over the complete
cover from its parent. In the fork, each later undo asks about the
newest undo, which is a sibling, then about all n moves. That gives
n + (n − 1)(n + 1) questions. In text the prefix already answers the
questions about primary ops. The fork still asks about the newest
undo each time after the first. All four counts agree. The question
count leaves out work on the covered ops themselves, as the text
times illustrate.

The cgroup peak was 215,826,432 bytes under 512,000,000, swap off,
with zero OOM events. Three altered records were rejected.
SHA-256 of `p5/covers.json` is
`39ee858ee242fd095bcad7e19028f1d32f7a8ec2cb0a592bd2d1e1b3f540df44`.
This is a separate study. D114(3), the bound on load work, remains
open.

The [load work analysis](../research/2026-12-26-d114-load-work.md)
at `aa9ac1cc9` separates kernel questions, tree cover visits and
logical R-index reads. In the three-chain examples both tree and
text ask 980 questions at k = 9. The tree also makes 648 visits
when settling its nine covers.

After adding reverts, alternating between branches and repeatedly
joining and forking, the signed text example with 155 events and 190
parent edges gives 997 questions, but 754,272 local visits on load.
With 173 events and 288 edges it gives 997 questions and 1,780,920
visits. Both give 771,039 control list entries in propagation. The
tests deliver signed batches and compare the reopened document with
the reference interpreter. These examples and the finite bounds on
visits do not extend the above timing results to other histories.
The response to these costs remains open.
