# P6 part 9 measurement record

The [plan](2-p6-9.md) fixes the workload and decision rules. The candidate
is `6fb6846154647018ee768a3ef2e4fd0eaadc70b5` unless a section gives
a different revision. All sizes below use
bytes unless a unit is given. A MiB is 1,048,576 bytes. The D104
container has 512,000,000 bytes. Times default to ms. Measurements are on
arm64, with AC power and Low Power Mode off. The owner confirmed the
power conditions. Timed runs were serialized. Production defaults
still require the owner's decision. The separate D119 and G5 changes
are outside this binary.

## E1 and E2, P5 load

Both ran the same seed-182 schedule on 2026-12-25 UTC. Its SHA-256 was
`2cf424035ae9db437b1c684bb140b85b16522e0814aa61d4976fd6af525c5bed`.
There were 120 seconds of warmup followed by 1,800 seconds of load.
Each accepted 29,940 of 29,941 requests. Each had one `GapBroken`
and no work to drain after the planned end. Each recorded 193 power
samples at most 11 seconds apart. P5 uses 184 MiB for each of its two
caches and includes test instrumentation. The shipped-host rules R2
and R3 use run A.

| Statistic | macOS, keystroke | Linux, nv1 |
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
and zero OOM and OOM-kill events. The nv1 observation counts committed
stale commands in the timed window. Of 5,724 stale commands, 5,723
committed. The two workloads can have different staleness counts even
with an identical schedule.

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
4,471 rounds took 9,997,156 probes in total. The next 2,844 took the
search to the stop at (d, k) = (4,471, 1,217). Both spent 40,000,000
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

**R2 passed.** Host high water went from 214,384,640 to 389,779,456,
leaving 10,220,544 below the 400,000,000 line. Cgroup peak usage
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
went from 214,499,328 before load to a peak of 338,509,824 in the
window. The Linux high-water rule R2 applies only to the Linux host.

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
