# The feature check under injected faults: r4 against r5

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Same-model evidence for the r4 re-review's B3 (Claude, 2026-12-16). By the owner's decision, B3 is not sent to review; this record is its evidence. Each case below was run on this machine, with the outcome recorded.

- **Setup:** Cargo 1.97.0 and GNU Bash 5.3.20 (macOS). `CRATE=deve-ledger` stands in for `deve-core`, which does not exist yet. Its `testkit` is enabled either through `deve`'s dependency or through the bench's `measurement-fixtures`.
- **r4 script:** `git show 544c650ec:docs/research/2026-12-15-p5-diff/check-product-features.sh`, SHA-256 `be40e79e…d258be`.
- **r5 script:** this directory's `check-product-features.sh` at r5, SHA-256 `1643548f…0e5ab6`.

## The fault

The r4 re-review's mechanism is an open-file limit that hits only the feature match. Each script was copied to a scratch file and given one changed line that wraps the match in a subshell with `ulimit -n 4`:

```bash
# r4: has() uses a here-string and grep
if (ulimit -n 4; has "^$crate feature \"testkit\"" "$feats"); then  # FAULT INJECTED
# r5: line() uses only [[ ]]
if (ulimit -n 4; line "$feats" "$crate feature \"testkit\""); then  # FAULT INJECTED
```

## Results

| Script | Selection (testkit enabled in both) | No fault | Fault injected |
|---|---|---|---|
| r4 | `-p deve --features deve-ledger/testkit` | 4 | **0, "ok"**: Bash cannot create the here-document ("Too many open files"), `grep` never runs, and status 1 reads as "absent" |
| r4 | `-p deve -p deve-proto-bench --features deve-proto-bench/measurement-fixtures` | 4 | **0, "ok"**, same message |
| r5 | `-p deve --features deve-ledger/testkit` | 4 | 4 |
| r5 | `-p deve -p deve-proto-bench --features deve-proto-bench/measurement-fixtures` | 4 | 4 |

r4's false pass is reproduced, and r5 reports the enabled feature under the same fault. r5's `[[ ]]` needs no file descriptor.

## r5's other fault controls

These were run on the unmodified r5 script.

| Case | Exit |
|---|---|
| The product selections, no fault | 0 |
| Unknown package | 2 |
| `testkit` forced on `deve`'s dependency | 4 |
| Joint invocation with `measurement-fixtures` | 4 |
| Joint invocation without it | 0 |
| `CARGO=false` | 2 |
| `CARGO=true`, which gives an empty tree | 6 |
| `CARGO=fake-cargo-empty-inverted.sh`, the empty inverted tree | 6 |
| The same with `testkit` forced | 6 |
| Missing crate (`CRATE=deve-core`) | 3 |
| `CRATE=deve-crdt` on `-p deve-ledger` (dev edge, not in the build) | 0 |

**Whole-process open-file limits.** Each limit from 4 to 64 was applied to the whole script, 61 runs per mode:
- With `testkit` forced, the result is 6, 2 or 4, never 0.
- On the product selections, the result is 6 or 2 below 8, and 0 from 8 up, where Cargo runs whole.
- The r4 script under the same limits, with `testkit` forced, gives 1, 2 or 4. It is never 0, but 1 is no exit status the r4 script defines.

The false pass needs the fault at the match alone, as above.

**`[[ ]]` edge cases.** The match is `"$nl$text" == *"$nl$prefix"*`, so it anchors at a line start:
- a line `deve-core feature "testkit" (*)` matches;
- `xdeve-core feature "testkit"` does not, because the crate name must start the line;
- `deve-core feature "testkit2"` does not, because the closing quote is part of the prefix.
