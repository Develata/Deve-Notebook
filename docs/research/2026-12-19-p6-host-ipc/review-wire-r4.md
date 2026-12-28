> Historical record. For current scope and status see [work/2-p6.md](../../work/2-p6.md).

> Record. The fourth review of the P6 wire document: the fixes to the third review's findings (`a7c5df896..6d46d149e`), by a fresh Claude Opus subagent, 2026-12-20, since Codex wrote them. PASS, no blocker: S4-01 is a should-fix, N4-01 and N4-02 are suggestions. As the reviewer wrote it, with the home path shortened.

# Review, round 4: the fixes to round 3 of the P6 wire document `deve.v1`

**Candidate:** `~/gitclone/Deve-Notebook`, branch `p6-0-wire`, commit `6d46d149e`, against `a7c5df896`. The repository is unchanged.

Short names:
- W = `docs/work/2-p6-wire.md`
- P6 = `docs/work/2-p6.md`
- S2 = `docs/work/2-s2.md`
- E = `docs/research/2026-12-19-p6-host-ipc/wire/examples.json`
- `check.py`, `host.py`, `controls.py` and `gen.py` are in the same `wire/` directory.

**Result:** no blocker. There is one SHOULD_FIX, in the example that replaced B3-01's, and two small test gaps. All four round-3 findings are resolved.

## BLOCKER

None.

## SHOULD_FIX

### S4-01. `stream.reset.one-byte` hangs on a host that W:1227 allows

**Rules**
- W:1227: "A host may first push a part of what the reset cuts short, and `message` counts on from there."
- S2:1088: a paused subscriber holds only its scope, cursor, next part position and bounded counters. So a host may keep a running staged size and judge it message by message.
- W:1815: "Each call waits for what the one before it lists."

**Candidate:** E:651–652, made at `gen.py:1511`. The window is 1,113, one byte of credit is left, and `snapshot_bytes` is 1,427.

**The failing case**
1. The commit is charged 1,428. Up to its one part the charge is 1,364 (1,024 + 128 + 2 × 104 + 4), which is under 1,427. Only the two heads in `commit.end` add the last 64.
2. A host that judges message by message pulls the page, as P6:286 says. It finds the part legal, but the part's 343 bytes do not fit into one byte of credit. So it waits.
3. The example sends no acknowledgement, and the listed reset never comes.

**What I ran:** I changed the model in memory to charge each message as it is built. Of the 445 `host` examples, 443 pass. The other two:
- `stream.reset.commit` gives `stream.part` 4, then `stream.reset` 5. That is the freedom W:1227 grants.
- `stream.reset.one-byte` gives nothing. The part and the reset come only after an acknowledgement that no example sends.

**Why it is not a blocker:** the listed answer can happen. A host that judges the whole encoded page before it waits gives it, and S2:1089 ("Each page is read and encoded … before the host waits") supports that order. Clients handle both hosts. Only the replay breaks.

**Smallest fix:** use `snapshot_bytes` 1,363 in both one-byte examples, which is `size1 - 1 - 64` at `gen.py:1511`. The part alone is then over the limit, so both kinds of host reset at once, with message 4. I ran this: the full checker accepts it, and the message-by-message host passes the example. The alternative is a sentence in W:1227 that a host judges a whole page before it waits for credit.

## NICE_TO_HAVE

### N4-01. No listed example fails on a host that pulls without credit
P6:286 and W:1227 forbid a pull at zero credit. With that rule removed from `host.py:1533`, all 445 examples still pass. A pulled page that cannot be sent leaves no trace on the wire. Only a reset would show it, and no listed example has an oversize commit at zero credit. The probe `r3 no pull without credit` finds the fault, but it runs on the model. So part 7 gets no test of the rule that B3-01 was about.

**Fix:** list the probe's second half as two examples, with the window 1,112 and `snapshot_bytes` 1,363. The edit lists no push, and the acknowledgement then lists `stream.reset` 4. I ran it: the candidate does exactly that, and a host that pulls without credit already sends the reset with the edit.

### N4-02. Nothing closes a subscription whose snapshot still waits
The changed guard `other.n is None` (`host.py:1434`) stops a running snapshot from starting again when a waiting one is closed. With the guard removed, the clean check and all 183 controls pass.

**The case:** `stream.open.queued`, then close subscription 2, then acknowledge messages 2 and 3 of subscription 1. The candidate pushes `snapshot.end` 3 and nothing more. Without the guard, a second `snapshot.begin` and `snapshot.part` follow as messages 4 and 5.

**Fix:** one example or probe with this sequence.

## NEEDS_VERIFICATION

None.

## The round-3 findings

| Finding | State | Evidence |
|---|---|---|
| B3-01 | resolved | W:1227 now agrees with P6:286. `host.py:1530–1553` is the only place that pulls. E:644–646 show the pause, and the pull after the acknowledgement. E:651–652 show the reset with one byte left. That example still depends on how the host judges: S4-01. |
| S3-01 | resolved | W:1229 stops acknowledgements past the end that waits for its heads. W:1244 now claims only one staged snapshot or commit. See question 3. |
| N3-01 | resolved | W:1829; `check.py:543,797`. E:83 no longer lists `snapshot_bytes` as volatile. |
| N3-02 | resolved | `controls.py:1065` follows D51's test in S2 §1.11: after a bad copy, `c0` waits for `g1`, and `m1` waits for `c0`. `controls.py:736` reaches `check.py:311`. |

## Question 2: new contradictions

I read every changed line of W and every new example against the contracts. S4-01 is the only conflict I found.
- **The sizes in the new examples are right:** 315 + 304 + 493 = 1,112; the second snapshot's 1,365; the commit's 1,428; the reset's 126.
- **So are the counts in `review-wire-r3-fixes.md`:** 594 examples unchanged, one changed, two renamed and five new.

## Question 3: no acknowledgement past the end

**It cannot deadlock.**
- `frontier.heads` is a call, and no call waits for credit (P6:70). The pages come whatever the stream holds.
- The client may still acknowledge through the end itself. Only later data stays unacknowledged, and the client works through it once the version is installed. A 2 MiB part that needs an empty window goes out then.
- The snapshot slot is freed when `snapshot.end` is pushed, not when it is acknowledged (W:1228). A client that pages heads blocks no other stream.
- I ran 100,000 random interleavings of host, network, pages and late acknowledgements in a small simulation of my own. All finished, and the buffer never passed one window.

**It breaks no other rule.**
- **`InvalidAck`:** the client acknowledges no more than was sent. It gives `applied_cursor` after the install, which W's third check accepts.
- **Order:** the client keeps reading, so replies can arrive between pushes.
- **Close:** after `FrontierRefExpired` the client closes the stream and drops its buffer. That needs no credit.
- **Deadlines:** the write deadline hits only a client that stops reading (P6, "Failures"). No deadline covers a missing acknowledgement.
- **P6:289** wants a part acknowledged when it is validated and staged. A buffered part is neither yet.

**It bounds one stream:** one staged snapshot or commit of at most `snapshot_bytes`, at most one window of later data in wire form, and the message being decoded. A `stream.reset` can add its 126 bytes. With several streams the bound holds for each one, as in P6:74.

**The number in the ledger is right, for a 2 MiB window.**
- 72,311 deletes take 2,097,131 wire bytes, and one more takes 2,097,160. The charge is 1,024 + 128 + 104 × 72,311 = 7,521,496.
- I compared the charge per wire byte. A delete has 3.59, a `commit.end` at most 1.9, and everything else less. No mix of small commits and extra parts that I computed gives more.
- The ledger rightly leaves out the heads of a later wide version, because that message stays in wire form until its turn.

**One cost, not a fault:** while the client pages one wide version, the refs of later wide commits can expire. It then opens a new stream. The ref being paged is refreshed by every page, so each round can still install a newer state.

## Question 4: W27

**It is consistent with the contracts and with W.**
- P6:291 says the second snapshot "starts when the first has ended". N4 takes the version and the position in one transaction. S2 §5.3 wants one read cut, and does not say that it comes before the answer.
- W speaks of the cut in "Streams", in the third check of `stream.ack`, at `F₀` and `cursor₀`, and in W5. All of these hold with a later cut.
- A waiting stream has no position, so it cannot be `Evicted`. Its first push can still be `SnapshotTooLarge` or `ResourceExhausted:Versions`, judged at the later cut.
- An `applied_cursor` for a waiting stream is `InvalidAck`, since no `snapshot.end` has been consumed. The model agrees.

**I found no forbidden order.** A client can get the answer to its own edit, and then a snapshot that already contains it, with no live change for it. W:1228 and W27 allow this, and E:642–643 show it. The flows `ipc_snapshot_before_cut` and `ipc_snapshot_handover` keep their meaning, since both are stated relative to the cut.

## Question 5: the model against a host of my own

I wrote a pulling host from W, P6 and S2. It has its own text and tree state, heads, charges, cursors and message sizes, and its own slot, credit and acknowledgement rules. A client on top installs every snapshot and commit and compares the result with that state.

**I ran 12,000 random sequences:** 30,788 opens, 4,617 resumes, 54,376 commits, 29,276 acknowledgements, 11,835 closes and 1,817 new connections. Among them:
- 9,489 commits came while a snapshot waited;
- 5,920 commits came while a stream had no credit;
- 1,301 closes hit a waiting stream;
- 3,779 pushes were resets.

**There was no wrong answer.** After every step, the pushes of each subscription were equal in order, content and number. So was every `InvalidAck` and `ResourceExhausted:Subscriptions`. The model refused 6,503 sequences part of the way, for two inserts in one gap or a tree command without a grant. "Limits of the model" names both.

**The comparison does find faults.** It reported a difference when the model pulled without credit, started a running snapshot again, took every cut at commit 4, or held back a message that exactly fills the credit.

## Question 6: the `r3` controls with their rules removed

| Rule removed in memory | Clean check | Its control |
|---|---|---|
| A path set by `limits` is not volatile (`check.py:543`) | fails at `hello.limits` | `r3 an injected limit marked volatile` fails |
| The reason follows from the listed grants (`check.py:311`) | passes | `r3 expiry despite a listed revocation` fails |
| No pull without credit (`host.py:1533`) | passes: N4-01 | `r3 no pull without credit` fails |
| A live claim shields an op (`host.py:915`) | passes | `r3 a live claim shields c0` fails |

Each control fails when its rule is gone. W27 has no `r3` control, but taking the cut at the open makes the clean check fail at `stream.close.after-commit`.

On the unchanged tree, `check.py` and `gen.py --check` exit 0, and all 183 controls pass.

## Verdict

PASS / no blocker

## Not checked

- No real host, engine or IPC ran. My host takes the op bodies and the commit lists from the model's ledger.
- My sequences use one-splice edits, creates and renames on `main`, at current heads, on `store_C7` and `store_S`. They have no undo, redo or proposal, and no real eviction, since the model has no delivery budget.
- The model's fixtures have no version of over 64 heads. I paged a registered set of 1,025 IDs at zero credit, and got `FrontierRefExpired` after an eviction. The rest of question 3 rests on the rules and on my simulation.
- I did not run `--sweep`. Its numbers are in the caller's evidence file only.
- Unchanged values, the owner's decision on W1–W27, the amendments of the signed specs and the rows of `flows.toml` were left out, as asked.
- No other agent took part. One call to a built-in advisor tool timed out and returned nothing.
