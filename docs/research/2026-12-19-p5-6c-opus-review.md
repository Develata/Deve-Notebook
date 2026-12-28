> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Review of P5-6 step 3's builder (`eff5a7862`: `crates/deve-core/src/command/edit/`, the changes around it and its `commands` tests; Codex-authored, `gpt-6.3-astra` high) by a fresh Opus subagent with the codex-reviewer charter, read at `42510fc2a`. PASS, no blocker. Findings 1, 2 and 4 were fixed by Claude in `61a9b37c2`, finding 3 in `87dd099ec`; findings 5 and 6 are follow-ups, named in 2-p5.md's step 3 record. Local paths are shortened.

**PASS / no blocker.** I found no semantic error: refusal codes, op payloads, `parents`, `auth_deps` and detail bytes all matched my checks. There are three SHOULD_FIX findings. Two are writer-latency problems and one is an acceptance sentence that is wider than the behaviour.

Reviewed `eff5a7862`, read at `42510fc2a`, in `~/gitclone/Deve-Notebook-p56a`. I changed no tracked files, and `git status` is empty. My experiments live in a scratch crate outside the repository.

The timings are single release runs on this Mac with the testkit feature on and the shadow oracle off. They show trends, not calibrated figures.

## Findings

**1. SHOULD_FIX: `Heads::parents` walks the whole history on every stale edit**
- **Location:** `crates/deve-core/src/command/edit/mod.rs:139-163`.
- **Mechanism:** it starts from the base and calls `cut.op(id)` on every op of `closure_L(B)`. Each call reads the frame, decodes the full body and checks its ID. A normal base also holds the tree heads, so the walk covers all tree history, not just the document's.
- **Evidence:** a document with only a few ops, with one stale edit that is one op behind:

| Tree ops | Current base | Stale base |
|---|---|---|
| 100 | 19 ms (first call, cold) | 10 ms |
| 10,000 | 6 ms | 65 ms |
| 40,000 | 10 ms | 242–249 ms |

  In a separate run at 40,000 tree ops, the same walk done alone took 207 ms of a 234 ms edit. Loading the B view took about 0 ms.
- **Impact:** the answer is correct, but every accepted stale edit blocks the single writer for time linear in repository history. Memory is not the problem: the command's peak was 3.2 MB at 40,000 ops.
- **Smallest repair:**
  - Start from `heads.text` (the current R heads) and descend along `parents`.
  - Stop at the first op covered by a base head (`covers_l`), then keep the R-maximal ones among those (`covers_r`).
  - The cost then follows `C \ B`, and it needs only existing `CommandCut` queries.
  - I have not implemented this. Check it against the current walk as a differential test.

**2. SHOULD_FIX: a redundant base multiplies the replay cost**
- **Location:** `edit/mod.rs:244-251` and `:165-178` pass `base.base` unreduced. `crates/deve-ledger/src/store/view_replica.rs`, `load`, probes every log op against each base head until one covers it.
- **Mechanism:** a legal base may list many dominated ops. An op newer than the base is covered by none of them, so it costs one probe per listed head.
- **Evidence:** an 8,000-op document with equivalent bases, all ending at the same op:

| IDs in base | Time |
|---|---|
| 1 | 44 ms |
| 250 | 396 ms |
| 1,000 | 1.40 s |
| 2,000 | 2.75 s |

- **Impact:** a request of about 64 KB holds the writer for 2.7 s. The comparison runs before authorization is judged. From reading, the cost grows as (base size × later ops), so larger histories would be much worse.
- **Smallest repair:** after the containment check, compute `cut.maximal_l(&base.base)` once. Use it for view loads, `current_in_base` and the parents computation, and keep the base as given in the detail. The closure is unchanged, so the semantics are too. `maximal_l` is itself quadratic on a truly wide antichain, but that needs real concurrent forks.

**3. SHOULD_FIX: the `engine_decode_splices_out_of_order` row claims too much**
- **Location:** `docs/acceptance/flows.toml:2130`; `crates/deve-core/src/command/mod.rs:130`.
- **Mechanism:** the row says splices that "overflow a position" are refused at decode with `SplicesOutOfOrder`. The check uses `windows(2)`, so it never sees an overflow in a single or last splice. For example, `(1, u32::MAX)` gives a recorded `OutOfRange`, which the state test `priority_base` itself asserts.
- **Impact:** the behaviour follows the spec, but the row is not proven as written.
- **Smallest repair:** limit the sentence to a splice whose end overflows before a following splice.

**4. NICE_TO_HAVE: the inheritance check can never fail**
- **Location:** `crates/deve-core/src/command/edit/build.rs:158-163`, and the assertion after `advance_text` in `crates/deve-core/tests/commands/temp_graph.rs:50`.
- **Mechanism:** `Graph::advance_text` overwrites each retained op's edges with exactly the two witnesses. The next query for those witnesses is therefore always empty.
- **Impact:** inheritance does hold by construction, but neither check is evidence for it.
- **Smallest repair:** drop the runtime check, or test the contraction against the uncontracted graph.

**5. NICE_TO_HAVE: the hidden-order query uses a lot of memory on large slots**
- **Location:** `crates/deve-core/src/command/edit/compare.rs:20`, calling `order_in_slot` in `deve-crdt`.
- **Evidence:** the whole command peaked at about 118 bytes per slot character:

| Slot characters | Peak |
|---|---|
| 1 million | 118 MB |
| 4 million | 473 MB |
| 8 million | 946 MB |

  A control edit on the same document, with no slot query, peaked at 33 MB for 8 million characters.
- **Impact:** a stale edit across a multi-million-character deleted region with a concurrent insert can exceed the 768 MB server target. P5-7's `hidden_order` scenario stops at 10⁵ characters and would not show it.
- **Smallest repair:** have `order_in_slot` stream runs to a callback, or add a multi-million-character slot to P5-7. The API belongs to P5-3, so this is a follow-up, not a defect of this commit alone.

**6. NEEDS_VERIFICATION: one legal request can hold the writer for a long time**
- **Evidence:** 400,000 one-character inserts committed in 37.6 s. Growth is linear (10,000 took 0.8 s; 100,000 took 8.8 s), so this is not quadratic behaviour.
- **What to check:** confirm in P5-7 that this is an accepted cost, or cap ops per command.

## Checked and found clean

**Test runs**
- `cargo test --locked --offline -p deve-core` passed. `cargo clippy` with `-D warnings` is clean for the crate and all its targets.

**My own differential test**
- I wrote a separate naive model from the definitions, without using Claude's oracle. It ran 1,500 random histories with multibyte text, undo-restored characters, wide bases, whole drafts, `--merge`, four chunk bounds, and hot and cold views.
- It compared exact detail bytes, codes, payloads, `parents` and empty `auth_deps`. There were no mismatches across these outcomes:

| Outcome | Count |
|---|---|
| Committed (748 with overlaps) | 1,265 |
| `GapBroken` | 1,042 |
| `RunBroken` | 514 |
| `AmbiguousSlide` | 277 |
| `AlreadyAchieved` | 149 |

- It takes hunks from the product's `diff_v1`, so it does not test the diff itself.

**Your nine questions**
1. **Refusal order:** matches the spec by reading. I found no reachable caller input that yields `StoreCorrupt` or a panic. `CounterOverflow` would need a document of about 4.28 billion characters.
2. **Character identity:** covered by the model above, including the fast path. Proposal-branch characters were only read through.
3. **`parents`:** correct, only slow (finding 1). A targeted experiment reached a main-branch op only through `auth_deps` and an invisible proposal op, and the result was right.
4. **`auth_deps`:** minimal at the first op, and later ops inherit by construction (but see finding 4).
5. **Chunks:** the 213-byte envelope, scalar boundaries, positions and `required_bytes` matched the model.
6. **Repeated passes:** deterministic by reading. Each pass restarts the cursor, and the op IDs are compared.
7. **Detail bytes:** covered by the model.
8. **Complexity:** no quadratic cost found in compare, detail or build. The costs found are in findings 1, 2 and 5.
9. **Test strength:** judged by reading, except for the gaps in findings 3 and 4. The other changed rows read as proven.

## Not covered

- I ran no code mutants, because you asked for such experiments to be described only. Question 9 therefore rests on reading.
- My model ran on `MAIN` only and did not check lease or grant witnesses. I relied on reading and the existing tests there.
- The diff algorithm and its limits, process restart and crash recovery, and the full 16 MiB / 10⁶-splice request were not tested.
- The document-history series for finding 1 finished only up to 10,000 ops: stale 190 ms against current 67 ms.
- I did not read `docs/architecture.md`, `1a-semantics.md`, `1b-undo.md` or `1b-b5.md`.

The experiments are in `<scratch>/exp/a/b/tests/brute.rs` and `<scratch>/exp/a/b/tests/perf.rs`. That directory is temporary, so copy them out if you want to keep them.
