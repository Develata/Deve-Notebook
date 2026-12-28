> Historical record. For current scope and status see [work/2-p6.md](../../work/2-p6.md).

> Record. The third review of the P6 wire document: the fixes to the second review's findings (`01c8d41b3..721ffd830`), by a fresh Claude Opus subagent, 2026-12-20, since Codex wrote them. BLOCKED: B3-01 is a blocker, S3-01 a should-fix, N3-01 and N3-02 are suggestions. As the reviewer wrote it, with the home path shortened.

# Review, round 3: the fixes to the P6 wire document `deve.v1`

**Candidate:** `~/gitclone/Deve-Notebook`, branch `p6-0-wire`, commit `721ffd830`, against `01c8d41b3`. Both commits still resolved at the end. The repository is unchanged.

Short names:
- W = `docs/work/2-p6-wire.md`
- P6 = `docs/work/2-p6.md`
- S2 = `docs/work/2-s2.md`
- E = `docs/research/2026-12-19-p6-host-ipc/wire/examples.json`
- `check.py`, `host.py`, `controls.py` and `sizes.rs` are in the same `wire/` directory.

**Result:** one BLOCKER. It is one new example and the sentence behind it. Changing one number in two examples repairs the replay. The other seventeen round-2 findings are resolved.

## BLOCKER

### B3-01. `stream.reset.spent` cannot happen on a host that follows P6

**Rules**
- P6:286: "A subscription with credit asks N5 for the next page after its own position. One without credit does nothing and holds only S2 §5.4's bounded state."
- W:1227, new in this change: "It does not fetch another data page without credit."

**Candidate:** E:646 `stream.open.spent`, E:647 `stream.reset.spent`, and W:1227, "checks for eviction and acts on a known size or version failure".

**The failing case**
1. E:646 opens a stream with a window of 1,112 bytes. The snapshot takes 315 + 304 + 493 = 1,112, so no credit is left, and nothing is acknowledged.
2. E:647 sends an edit on the same connection and lists `stream.reset(CursorInvalid:Evicted)` at once. The reason is that the commit's staged size, 1,428, is over the injected 1,427. The note says "The commit is known to be too large."
3. The host cannot know that size. It is a sum over the changes and parts the host would send (W:1243, "the host judges the limit on the parts it would send"). Those come only from N5's page, which the rules above do not let the host ask for. N3 gives only the latest position.
4. W:1815 makes each call wait for what the one before it lists, and no acknowledgement follows. The replay on a real host therefore hangs.

**What I ran:** I changed the model in memory so that a subscription pulls its next commit only while it has credit, as P6:286 says. Of the 440 `host` examples, 439 pass. Exactly one fails:

```text
stream.reset.spent -> pushes: 1 elements, the model has 0
after the edit: []
after the ack:  [('stream.reset', 'CursorInvalid:Evicted')]
```

The model hides this because `Host.deliver` (`host.py:1473`) rebuilds every commit for every subscription, whatever its credit.

**Impact:** part 7 must either fail a listed example or compute every commit's changes for paused subscribers, which P6 forbids. W5 and W6 do not name such a change to P6.

**The other reading:** S2 §5.4 alone lets a host read and encode a page before it waits for credit. P6:286 is later and stands above it, and W:1227 repeats P6. If the owner does want the size judged without credit, this is an amendment of P6:286 and needs its own row under "Choices made here".

**Smallest fix**
- Use 1,113 instead of 1,112: in `limits` of both examples, and in `window_bytes` of E:646's call and answer. One byte of credit is left, so the host may ask for the page. The reset takes 126 bytes, so the example still shows that a reset needs no credit. I ran this: the full checker accepts it, and the pulling host passes all 440.
- In W:1227, let a host without credit act only on a failure it already knows, and drop "checks for eviction" or name it as a change to P6:286.
- Correct the note of E:647 and the name of the control "r2 a zero credit reset withheld".

## SHOULD_FIX

### S3-01. The charge bounds one commit, not what a client holds on one stream

**Rules:** P6:74 wants client staging bounded by decoded bytes and by the number of active streams. W:1244 says of the staged size: "It also bounds what the client holds."

**Candidate:** W:1229 and W:1244.

**The case (derived, not run):** commit `n` has over 64 heads, so the client must page `frontier.heads` before it installs: 1 page for 65 heads, 512 for 524,287. Meanwhile the host goes on. Parts of `n+1` arrive, and a part counts as consumed once it is staged (S2 §5.4), so the client acknowledges it and gets more. Three commits of 64 MiB each are then 192 MiB on one stream, and every message was legal. A client with one `snapshot_bytes` budget for the stream would call this "the host's fault" (W:1245) and close a correct connection.

**Smallest fix:** one sentence in W:1229. While a commit waits for its heads, the client acknowledges nothing after its `commit.end`. The excess is then at most one window. For a 2 MiB window I get at most 7,521,496 charged bytes (72,311 deletes of 29 JSON bytes in one message).

## NICE_TO_HAVE

### N3-01. `hello.limits` excuses a real host from the value it tests
E:83 injects `snapshot_bytes` 1,257 but still lists `result.limits.snapshot_bytes` as volatile, that is, as a path that "may differ on a real host" (W:1829). A real host that ignores the injected limit and reports 67,108,864 passes. Fix: a path whose value the example's own `limits` sets is not volatile.

### N3-02. Two rules that no example or control needs
- `host.py:893,915`: a live claim shields an op from `DependsOnRejectedRequest` (D51, S2:187). With the shield removed, the clean check and both entry controls still pass. The model also cannot reach the case, because S2:514's own test needs an op such as `m2`, and the model refuses that body. "Limits of the model" does not list D51.
- `check.py:311`: the reason must follow from the listed grants. With it removed, the clean check and "r2 a new reason across detail pages" still pass, since that control meets the line above. A ready control: add one revocation to `receipt.SigningRefused:LeaseExpired` and reseal it. The checker then says "its grants do not show it".

## NEEDS_VERIFICATION

None.

## The round-2 findings

| Finding | State | Evidence |
|---|---|---|
| B2-01 | resolved | W:1234, 1240, 1244, 1856; `host.py:1509`; `sizes.rs`. 65 heads without changes cost 3,104; an empty tree costs 1,024. |
| B2-02 | resolved | `host.py:889`; E:262–264. My orders and bad copies agree with S2 §1.5 and `2-p2e.md:86,97`. |
| B2-03 | resolved | W:284; `host.py:626`; `check.py:323`. Putting the old rule back makes both duplicate controls fail. |
| B2-04 | resolved | W:1227–1228; `host.py:1429,1441,1473,1532`; E:640, 641, 648. |
| B2-05 | resolved | W:1192; `host.py:556`. Agrees with P6:239–240. |
| B2-06 | resolved | `check.py:269`; E:309. `g2` names K, and `r1` revokes `g2`. The receipt does not show the author or the branch, and an alias on `g2`'s proposal by its agent author is possible (S2 §6.3). |
| B2-07 | resolved | W:714; `host.py:1167,1239`; `check.py:1065,1146`. |
| B2-08 | resolved | W:1164, 1820–1826, 1866; `host.py:503,544`; E:83, 84, 95, 251. See N3-01. |
| S2-01 | resolved | W:1808, 1810; E:231; `check.py:944`. |
| S2-02 | resolved | `check.py:179,227,1029`. |
| S2-03 | resolved | W:712–714; `check.py:1065,1146`. |
| S2-04 | resolved | W:154; `host.py:577,600,1138`; E:588. |
| S2-05 | partly | The resume boundary is right (W:1300, E:619). The zero-credit example is wrong: B3-01. |
| S2-06 | resolved | W:1720, 1732. Agrees with P6's publishing step 2. |
| S2-07 | resolved | W:504, 1572; `host.py:944,977,1377`. |
| S2-08 | resolved | `host.py:577`. |
| S2-09 | resolved | W:1883–1895 now describe the code as I read it. I did not run the sweep. |
| N2-01 | resolved | W:51, 1859. |

## Question 3: the fixed charge

**Both ends get the same number.** Every term is in the messages: one fixed charge, `count`, the parts, the elements as cut, and UTF-8 lengths. The example values agree: 1,024; 1,258; 1,428. For a commit the host never sends its own number, so a client can compare it only with the limit.

**It bounds one snapshot or one commit.**
- `sizes.rs` compiles, so its assertions hold, and prints `run 72 node 96 text 104 tree 152 content 32 snap 48`. My own types gave the same widths.
- The fixed record is 224 + 56 + 64 + 32 + 24 + 16 + 32 + 128 = **576** of 1,024, so 448 are spare. A cursor, fingerprint and ref kept as text still fit, at about 700.
- A part's own header came to 88 bytes at most in my layout, of 128.

| Case | Charged | Held by that layout |
|---|---:|---:|
| 524,287 heads, no change | 16,778,208 | 16,777,760 |
| 65 heads, no change | 3,104 | 2,656 |
| One head, one part, one delete | 1,288 | 800 |

With the 64 MiB limit, a version of up to 2,097,120 heads fits. A wider one is refused. Elements and strings are charged at their exact size, so the margin never turns negative.

**With the rest of the table** it does not bound one stream, because nothing limits how many commits are staged at once: S3-01.

## Question 4: the claims, tested

- The clean check passes, and so do `gen.py --check` and all 179 controls.
- **Damage:** I made 43 damages of my own, and 39 were found. The four accepted ones are no false claim:
  - two legal variants: a second ref for the same set on another page, and the 1,113 window of B3-01;
  - two changes of prose that "Checks" does not claim to compare: the depth of 127 in W:51, and W:1227's sentence on fetching without credit.
- **Legal sequences:**
  - Entries: all six orders of three new ops, duplicates, and bad copies before and after good ones.
  - Streams: three subscriptions with the middle one closed, commits behind a blocked snapshot, and acknowledgements at every boundary after open and after resume.
  - Others: a ref used again under a tight budget, repeated undo, and two edits from one base.
- The model gave no wrong answer that I could show. It refused where "Limits of the model" says it does: longer out-of-order entries, proposals, view continuations, and a commit while a snapshot waits. It also refuses several splices and `merge`, which fall under "commands outside its … edit … cases".

## Question 5: rules removed in memory

I weakened 38 rules. Of the 59 `r2` controls I exercised 43, and **each of the 43 fails when its rule is gone.**

| Rule removed | Result |
|---|---|
| An op inside the entry is not missing | Clean check and 2 controls fail |
| Grantee; lease; revocation target in detail `0x13` | 1; 2; 1 controls fail |
| Projected heads with a token | Control fails |
| Nothing after a reset | Three guards overlap. With one or two off, all passes. With all three off, the clean check and the control fail. |
| One snapshot slot; its release | Clean check fails; 2 and 1 controls fail |
| The author kept from `hello` | 2 controls fail |
| A challenge for each connection | Clean check and 2 controls fail |
| `hello` reports the limit in force | Clean check and control fail |
| A lookup refreshes the ref | Control fails |
| Frame index; alias fragment; cause of a Close | 1 control each fails |
| The fixed charge | Clean check and 2 controls fail. "The fixed charge removed" itself tests the document's table. |
| Last upload number; last subscription number | 1 control each fails |
| The assembly deadline, removed or 1 ms late | Control fails both times |
| Width before encoding; depth; socket name | 1 control each fails |
| Message 0 on resume; a reset without credit | Clean check and 1 control each fail |
| No commit for a duplicate; old "all new" rule put back | 1 and 2 controls fail |
| Repeated or foreign empty parts; missing receipt pages | 2 and 3 controls fail |
| A whole edit for the diff; whose error a method can give | 1 and 2 controls fail |
| Page cut by its refs; position in a fragment; nodes of a tree code | 1 control each fails |
| The window (older control) | Clean check and control fail |
| Signature of a frame | Clean check fails |
| A missing empty part (`check.py`) | Nothing fails. Another rule finds the same damage, so it is redundant. |
| D51's shield; the reason follows from the grants | **Nothing fails:** N3-02 |

## Verdict

BLOCKED

## Not checked

- The 16 other `r2` controls were run, but I did not remove their rules. I did not run `--sweep`; its description was compared with the code only.
- No real host, engine or IPC ran. My pulling host is the author's model with one change. Multi-splice edits, `merge` and proposals were not checked against the engine.
- In my sequences of three ops I treated signatures as valid. Every other rule stayed in force.
- `sizes.rs` ran on aarch64 macOS only. The real Rust types and real allocations do not exist yet.
- I read `2-s1.md`, `2-p5.md` and `1b-b5.md` only where a changed line depends on them.
- Values that did not change, the owner's decision on W1–W26, the amendments of signed specs and the rows of `flows.toml` were left out, as asked.
- No other agent or reviewer was consulted.
