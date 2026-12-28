> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Narrow re-review of the fix commit `a69e9b46f` (Codex-authored, `gpt-6.3-astra` high; Claude removed its test shim) by a fresh Opus subagent with the codex-reviewer charter. PASS, no blocker: no change alters v1's output, every former panic path is an error, the memory bound holds. SHOULD_FIX 1 (the defect test did not pin which check fires) and 2 (no gate compiled deve-core's product configuration after the self dev-dependency) and the memory-note NICE_TO_HAVE were fixed by Claude in `fea849e6a`: the test now names the check for each case, and the required row `deve_core_product_lint` runs `cargo clippy --locked -p deve-core --lib -- -D warnings`. Its control (the product build's `expect(dead_code)` removed) fails that row while the workspace gate passes. The stale P5-5 note on gated views is superseded by 2-p5.md's step 2 record. The review is in English, as the reviewer wrote it. Local paths are shortened.

**Verdict: PASS.** I found no blocker. There are two SHOULD_FIX items: one test gap and one gate-coverage gap. I ran no test and no build; the reasoning below comes from reading `git show a69e9b46f` and the worktree code. HEAD's diff from `a69e9b46f` in deve-core is only the licence-notice addition from `b7b5f6f21`.

## Does any change alter v1 behaviour? No.

- **Trim (`diff.rs:132-143`).**
  - `p ≤ min(n,m)`, so `n-p-r = n-min(n,m) ≥ 0` and there is no underflow.
  - `scalars_from(p).skip(n-p-r)` lands at `n-r`, the same place as the old direct seek. The loop then pairs the same `r` elements and folds `s` the same way.
  - On a consistent base, `scalars_from(p)` yields exactly `n-p` items and the draft yields exactly `r`. So "short base tail" and "long base tail" can never fire.
  - Cost is still O(N), and slide and replay already stream the whole base. There is no product `BaseText` implementer yet (only `str`, `[char]` and the test's `ShortBase`), so a future rope's seek advantage is not lost today.
- **Round capacity (`:291-294`).**
  - Every push follows a successful `unit` at the top of the loop in the same round. So pushes ≤ min(width, `w_max - w_start`) = capacity, and the buffer never reallocates.
  - `w ≤ w_max` always holds, because `unit` stops at equality before incrementing. So `w_max - trace.w` cannot underflow.
  - `hi ≥ lo` holds because search runs only with `na, nb ≥ 1`. So `width` is never negative before the `as u64` cast.
- **Dropped partial round on WMax.** Nothing reads `values` after a WMax return. The trace fields are set by `unit` and are unchanged.
- **Backtrack.** The old code pushed round D and iterated `windows(2).rev()`, so `prev` ran over rounds D−1 down to 0. The new code iterates `iter().rev()` over rounds 0..D−1, which is the same sequence with the same `values` slices.
  - D=1 reads round 0 at diagonal 0, as before.
  - D=0 runs zero steps either way, and it cannot occur after trim anyway.
- **`str::len` saturation and the draft's `try_from`.**
  - With more than u32::MAX base scalars, `n` = u32::MAX and trim always ends in "long base tail".
  - A draft over u32::MAX scalars gives "draft exceeds u32".
  - Both used to panic; they are now errors. v1 output on legal inputs is unchanged.
- **`no_point` comment.** The proof is correct: `y ≥ 0` gives `x ≥ k ≥ 1` for k > 0. For k ≤ 0, `x` = u32::MAX forces `n = x`, `k = 0` and `y = m`, which is the end point, and search returns before storing it.

## Is every former panic path now an error? Yes, on every path a lying `BaseText` can reach.

- **len too small:** always ends in "long base tail".
- **len too large, `r > 0`:** always ends in "short base tail".
- **len too large, `r = 0`:** trim passes, because the draft is a prefix of the base. The diff goes OneSided and fails in slide or replay. Hand trace: real base `"aaaa"`, reported len 5, draft `"aa"` gives shift 1 and then "replay tail mismatch", with no underflow.
- **Materialization:** `na > 0 && nb > 0` implies `r > 0`, so trim has already proved the real length equals `n`. A lying len cannot inflate `Vec::with_capacity(na)` at `:183`, so "short base middle" is unreachable for a deterministic base and is purely defensive.
- **Search indexing:** `a[x]` and `b[y]` index local vectors with `x < n == a.len()` and `y < m == b.len()`, so they are safe whatever the base does.
- **Arithmetic:**
  - `n-p-s` and `m-s` cannot underflow, since `s ≤ r`.
  - In slide, `h.ins.end - before`, `right - (h.pos+h.del)`, `h.pos - shift` and `h.ins.start - shift` depend only on the shape of the raw script. Search builds that script from consistent local vectors, so none of them can underflow.
  - Cursor `pos` is bounded by `start + len ≤ n` or `≤ m`.
- **Termination:** an infinite base iterator is caught by the trim's final `tail.next()`, and `check_replay`'s `a.eq(b)` stops when the draft ends.
- **Casts:** the remaining `count() as u32` casts are bounded by `take(…)`.

## Memory: the bound holds

- Completed rounds have len == width == capacity, so `into_boxed_slice` never shrinks or reallocates.
- The total allocated values come to at most `w_start_last + (w_max - w_start_last) = W_max`, and at most Σ(d+1) = (D+1)(D+2)/2.

## Findings

**SHOULD_FIX 1: the defect test covers only "len too large" (`tests/diff/diff_v1.rs:71-87`).**
- **What it misses:** `ShortBase` reports len 2 but yields `"a"`. Its four drafts reach the slide's cursor error (`""`), the replay deletion check (`"a"`) and "short base tail" (`"ab"`, `"xy"`). "long base tail" (len too small) is never exercised, and neither is the silent `r=0` pass-through above.
- **Why it matters:** `is_err()` accepts any defect. If the "long base tail" check were deleted, a too-small len would still return `Err` through a later check, or, if a regression touches the later checks too, might return a silently wrong `Ok`.
- **Repair:**
  - Add a long base, for example reported len 1 yielding `"ab"`, with drafts `""`, `"a"`, `"ab"` and `"b"`.
  - Add the `r=0` case: real `"aaaa"`, reported len 5, draft `"aa"`.
  - Assert `err.to_string()` for each case so the test pins which check fires.

**SHOULD_FIX 2: no gate compiles deve-core's product configuration any more.**
- **Cause:** the self dev-dependency (`crates/deve-core/Cargo.toml:21`) turns `testkit` on in every build that includes dev targets. That covers `cargo clippy --workspace --all-targets` and `cargo test --workspace`, so the deve-core lib is now compiled only with `testkit`.
- **Effect:** the non-testkit branch, `lib.rs`'s `#[cfg(not(feature = "testkit"))] #[expect(dead_code)] mod diff`, is never compiled under `-D warnings`.
  - `apps/deve` does not depend on deve-core yet, so `cargo build -p deve` does not reach it either.
  - The `core_dependency_boundary` row is only a `cargo tree` call.
  - Before this commit, the gates linted the product configuration and left the testkit one unlinted; now it is the reverse.
- **Failure scenario:** in P5-6 step 3, diff gets partly wired and the `expect` becomes unfulfilled, or code in the product configuration breaks. No gate notices.
- **Precedent:** deve-ledger and deve-crdt already use the same self dev-dependency pattern.
- **Repair:** add a gate or matrix row, `cargo clippy --locked -p deve-core --lib -- -D warnings`. Building only `--lib` does not turn on dev-dependency features under resolver 2. I did not run it.

**NICE_TO_HAVE**
- **Memory doc comment (`diff.rs:150-152`):** it should mention that the `rounds` Vec grows by doubling, so old and new buffers coexist briefly (about 3×24×(D+1) bytes), plus allocator rounding for each Box. This is O(D) against at least Θ(D²) or W of values, so the bound itself is unaffected.
- **Stale record line (`docs/work/2-p5.md:559`):** it still says `tests/views` is gated, so the workspace gate runs none of it. It is a P5-5 record and so historical, but the commit changed no docs. Consider a note in the P5-6 record about the ungating and the new `Result`/`DiffDefect` API.

**NEEDS_VERIFICATION**
- **Test runtime:** `trace_matches_reference_digests` (about 416k diffs) and the oracle differential are not `#[ignore]`d. They now run in debug under `cargo test --workspace`. I did not measure the time.
- **`views` target behaviour:** ungating it looks sound, because deve-core's `testkit` enables `deve-ledger/testkit`, and these tests ran before under `--features testkit`. Whether they pass under the plain workspace gate depends on the acceptance run.

## Self dev-dependency evidence (run)
- `cargo tree --locked --offline -p deve-core -e normal,build,features -i deve-core` shows only the `default` feature.
- With `-e features`, which includes dev edges, it also shows `deve-core feature "testkit"`.
- So normal and build edges exclude the dev-dependency, and the product feature check's `-e normal,build` reasoning holds.
- `-p deve` cannot show deve-core today because the app does not depend on it.

## MT19937 port in `corpus.rs`: exact for the draws `random_checks` makes, and independent
- **Seeding:** `init_by_array` with the one-word key `[182]` runs 624 steps adding the seed and 623 steps subtracting `i`, then sets `mt[0] = 0x80000000`. This matches CPython.
- **Twist:** the lazy ring twist reads already-updated words exactly where the batch twist does, for both `kk+M` and the wrap to `mt[0]`.
- **Output functions:**
  - tempering matches;
  - `random()` is exact, since `(hi<<26)|lo < 2^53`;
  - `below` is `_randbelow_with_getrandbits`, and `n` is never 0.
- **Draw order:** it matches `diff_v1.py:304-317`:
  - the `randrange(0,200)` bound is drawn before the choices;
  - the `b and rng.random()` short-circuit is mirrored.
- **Input hash:** the bytes fed to the input hash equal `trace_digests.py:170`. The Python side draws through the real `random_checks` with `check_pair` intercepted, so `inputs_sha256` is a real check.
- **No sign of copying from `tests/oracle/pyrandom.rs`.** The two ports differ in structure:
  - ring twist vs batch twist;
  - one merged seeding loop with a mixing closure vs `init_genrand` plus two loops;
  - bit-or composition vs float multiply-add;
  - `ilog2` vs `leading_zeros`;
  - `usize`/`String` vs `u32`/`Vec<char>`.
  
  The constants are the ones the algorithm fixes.

## Not covered
- **No tests run:** I executed no test, clippy or build, at your instruction. Every test `.unwrap()`s the result, so the running acceptance pass is the empirical check that `Err` never fires on a consistent base.
- **Out of scope:** I did not review `b7b5f6f21`, main's side of the merge, `trace_digests.json`'s provenance, or the `views` test bodies.
- **Unverified Cargo semantics:** I reasoned about `clippy --all-targets` feature unification from resolver 2's rules and the `cargo tree` output, but did not observe it in an actual compile.
