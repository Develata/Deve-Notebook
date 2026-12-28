# One text replica for judging and reading: the evidence

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

For [the parked spec](../../work/2-one-replica.md) (D109 step 2, parked by D110). Code is cited at `cb827c11d`.

| File | What |
|---|---|
| `codex-review-r1.md`, `-r2.md`, `-r3.md` | The three reviews (Codex, `gpt-6.3-astra` at max, static reading, in Chinese). None passed. r3 leaves one blocker, R3-B1. Their short paths `code/`, `governing/`, `spec/` and `evidence/` name the bundle they read: the repository, the signed specs, the draft and this test |
| `closure.md` | How each finding was closed, round by round |
| `one_replica.rs` | The scratch property test, in its last form |
| `kernel-hooks.patch` | What the test needs in the kernel, on `cb827c11d`: the checked entry with a run sink, forced cuts, two public modules, `ReferenceText::scratch_order` |
| `run-1000.log`, `controls.log` | Its run over 1,000 histories, and the first failing assertion of each control |

The test is not part of any build. **To run it:** in a copy of `cb827c11d`, apply the patch, put `one_replica.rs` into `crates/deve-crdt/tests/`, then

```bash
SEEDS=1000 cargo test --release -p deve-crdt --test one_replica -- --nocapture --test-threads=1
```

It took 28 s. It uses the repository's `tests/common/replay_past.rs`. Controls: set `NO_COALESCE`, `NO_JOIN`, `BY_OPID` or `WRONG_VIEW`; each must fail. The logs were made when the file was called `one_replica2.rs`; only that name was changed in them, and the first lines of the build output left out.

**Settlements counted** for "After a refused trial: drop", with a counter in `finish_settlement`, `finish` and `discard_trial`, before the `commit()`:

| P5's smoke | settlements with an applied op | deliveries | discarded trials |
|---|---|---|---|
| `keystroke` | 205 | 23 | 0 |
| `nv1` | 205 | 21 | 0 |

## Noted and left: the tree's frontier against its heads

**Neither designed nor verified.** R3-B1 starts from a lost row in `heads(Tree, MAIN)`: a read at the tip then answers with a version that lacks a tree op. Today's code does the same, with or without step 2, because `version.rs` takes the tree's heads as they are stored.

The spec lets a text be lent only if the frontier of the ops it applied equals its branch's stored heads. The same comparison for the tree, at the point where a version is made, looks sufficient for both histories of R3-B1, and would protect every read. Open before anyone builds it:

- whether the tree kernel has its applied frontier at hand, as the text kernel does;
- what to compare for a branch whose tree is not in memory;
- the cost of the comparison for each read;
- whether another lost row still gives a wrong version (`heights` or the reach rows, which `maximal` reads).

It is a new rule, so it needs the owner's approval and a work item of its own.
