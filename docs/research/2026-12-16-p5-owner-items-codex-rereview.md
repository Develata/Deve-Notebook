> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. codex-reviewer (gpt-6.3-astra, max, read-only), the narrow re-review of `8279967ec`. BLOCK, the second blocker round. Its findings are fixed in `2e5a222e4`, a same-model check (Claude's own runs, no further review), which the owner accepted under the review stop rule with no third round (2026-12-16, relayed by the orchestrating session: "Accept (A)"). `2e5a222e4` is not wording only: besides the notes in P2b and P5, it changes the vector generator's containment check, where an unknown ID now makes the check fail instead of raising `KeyError` (no vector changed), and a comment in `crates/deve-model/tests/command_form.rs`. Local paths are shortened; links point to the files in the repo, whose line numbers may have moved since.

Verdict: BLOCK

## Findings

**BLOCKER — `docs/work/2-p2b.md:95`** — The revised promise still says that a primary-row fault detected during rebuilding produces `StoreCorrupt`. A counterexample follows directly from `crates/deve-ledger/tests/integrity/checks.rs:120–147`. Change an admitted document op's stored sequence to `u64::MAX` and move its unchanged frame to the corresponding `dag_log` key. — `store/disk.rs:395–444` accepts that sequence, and `store/rebuild.rs:125–138` accepts the matching frame. Reconstruction of `docs.next_seq` then returns `StoreError::CounterOverflow` at `store/rebuild.rs:199–203`. `store/lifecycle.rs:270–278` propagates it unchanged. S1 explicitly specifies this stable overflow error in `docs/work/2-s1.md:128–134`. — The documented recovery error contract remains false, although recovery correctly fails closed in this case. — Replace the universal promise with specific examples of `StoreCorrupt` and explicitly preserve other errors, including `CounterOverflow`.

**SHOULD_FIX — `docs/work/2-p2b.md:85–93`, `docs/work/2-p5.md:143,433`** — The stated ordering is substantially corrected, but passing steps 1 and 2 alone does not guarantee `DerivedMissing` when both generations of derived tables are absent. Consider the same store with `ops` missing and intact `meta`. — `store/disk.rs:36–49,67–74,98–103` opens primary tables first, so this returns `StoreCorrupt("ops")`. Moreover, `store/lifecycle.rs:56–62,112,482–485` checks configuration, path and lock before connection and starts a read transaction before binding. Owner item 7 remains unchanged and unqualified. — The summary can still predict the wrong first error for combined faults. — Require successful preceding checks, including all primary-table opens, in the example. Cross-reference the same ordering from owner item 7. Distinguish an unsupported schema value from a missing or malformed schema row at `lifecycle.rs:225–230`.

**NICE_TO_HAVE — `docs/research/2026-12-15-p5-vectors/gen_vectors.py:481–485,783–785`** — I substituted an unknown 32-byte ID into T1's base in memory. The generator raised `KeyError` at line 482. A known but unadmitted `tX` and the governance op `gH` both produced the intended containment diagnostic. — `self.lg.name[i]` assumes the ID exists in the fixture ledger. — The new predicate is incomplete for S2 §2.1's explicitly unknown-ID case, although no published vector is incorrectly accepted. — Use `self.lg.name.get(i)` and return `False` for an absent mapping.

**NICE_TO_HAVE — `docs/research/2026-12-15-p5-vectors/vectors.json:89–92`, `crates/deve-model/tests/command_form.rs:56–62`** — The AC3 change invalidates the Rust fixture helper's comment that AC3's base names `gH`. — AC3 now obtains both base IDs from B5. — The comment misidentifies what the catalog test exercises. — Remove the obsolete parenthetical. The helper's behavior need not change.

**NEEDS_VERIFICATION — `docs/research/2026-12-15-p5-vectors/README.md:225–230`** — Both exact Rust mutation sites and failure assertions are present. The current source SHA-256 is `fdc26e5e7390b764af799e7dac04778effbec5dd5080b34275cd27fe96b04e86`, matching the supplied hashes. — A current hash cannot establish two historical mutation runs and restoration. — The claimed exit codes and restoration remain author-supplied evidence. — Retain the exact diffs, complete hashes and failure logs, or independently rerun both controls in an authorized writable environment.

## Previous findings

1. **RESOLVED — AC3.** `vectors.json:86–120,1275–1288`, `gen_vectors.py:875–885`, `docs/work/1b-b5.md:314–321,346–350,463–464,490`. Both heads are admitted on `MAIN`. Independent body parsing gives `past(t0) = past(m1) = {c0,g1}` and `past(gH) = {g1}`. Consequently the base is an antichain, and `committed` with empty parents, raw-order dependencies `[t0,gH,m1]` and Frontier `[t0,m1]` is correct. The P5 record agrees at `2-p5.md:493`.

2. **PARTLY RESOLVED — Recovery.** `2-p2b.md:95` now correctly describes the orphaned-frame test at `checks.rs:365–396`, the terminal-page gap at `requests.rs:121–131,268–270,345–364`, and the distinction between missing tables and wrong table types at `disk.rs:67–74` and `store/mod.rs:175–196`. The overflow counterexample above remains. See [redb's table error definitions](https://github.com/cberner/redb/blob/0d53424a7e0a38b2665e4d41f40bb6372da953ad/src/error.rs#L261-L274).

3. **PARTLY RESOLVED — Open order.** `lifecycle.rs:102–150,189–251,320–331` and `disk.rs:87–103,150–159` confirm the relative order and the documented `reach_L_node` counterexample. The connection maps `Corrupted` and `InvalidData` to `StoreCorrupt("redb")`. The remaining precondition and owner-item defects are described above. See [redb's read-only table lookup](https://docs.rs/redb/5.0.0/src/redb/transactions.rs.html#2690-2706).

4. **RESOLVED — Logical preservation.** `2-p4b.md:150,567` now agrees with `initialization.rs:267–314,334–393`. The snapshot excludes ledger file bytes and compares table names, types and rows across all three refusal paths. `2-p2b.md:96` explicitly qualifies the historical reopening statement. The distinction is supported by redb's [header update](https://github.com/cberner/redb/blob/0d53424a7e0a38b2665e4d41f40bb6372da953ad/src/tree_store/page_store/page_manager.rs#L1474-L1480) and [allocator-state handling on close](https://github.com/cberner/redb/blob/0d53424a7e0a38b2665e4d41f40bb6372da953ad/src/db.rs#L2159-L2180).

5. **RESOLVED — Python controls.** `README.md:67,214–223` and `gen_vectors.py:121–127,155–157,250–255,585–595`. Independently reproduced all eight current mutant failures, all six baseline mutant successes, and successful unmutated runs in both modes. AC3 is the sole valid command vector with a multi-ID `B.base`. N4 is deliberately malformed.

6. **PARTLY RESOLVED — Rust controls.** `command.rs:329–336,414–418,465–475,566–581` confirms the mutations. The reader consumes both IDs before returning one, reaching typed equality at `command_form.rs:239`. The writer emits a 170-byte request instead of 202 bytes, reaching line 215. The redo assertions at lines 493 and 495 also cover both paths. The historical executions remain unverified.

## Independent verification

I confirmed `main` at `8279967eccfdf13f52ebf2fde4864198882d68d6` and the specified ancestry. Only AC3 changed in the command JSON.

Using `python3 -I -B` and the standard library, independently of the generator's encoding functions, I reconstructed `gH`, AC3's request and its Anchor body. Every byte matched.

| Value | Independently computed |
|---|---|
| Grant body | 268 bytes |
| Request | 202 bytes |
| Anchor body | 353 bytes |
| Request digest | `b9d544dd77cfcc5e96dec945a76ab39a237b81144fffa2093a0b176f956d88bc` |
| OpId | `1b6fb65301dc8785e562745dce0a2159c0426217d0cb15979925935dc35014b5` |

**Containment coverage.** Runtime tracing of `put` and `Store.contains` confirmed exactly 15 checks among 19 command vectors, consistent with `docs/work/2-s2.md:158–172,614–617,1492`.

| Classification | Vectors | Observed |
|---|---|---|
| Row 6 with base | T1–T3, T5–T6, C6–C8, AC1–AC3, UN1 | All 12 checked |
| Row 8 with base | T4, T7, RD1 | All 3 checked |
| Row 5 | NB1 | Skipped |
| No base | AL1–AL3 | Skipped |
| Row 1 negatives | N1–N7, X1–X17 | Skipped |

There is no row-7 command vector. Construction-only and digest-only cases do not assert settlement outcomes. No existing vector receives the wrong containment treatment. The author-prefix condition is sufficient for this catalog, but would need extending if other early settlement outcomes were added.

Additional in-memory probes confirmed that an admitted branch-B `k1` is visible on B only, MAIN text and tree ops are visible on MAIN, B and C, and `gH` is invisible on all three.

**Python mutation results.** Both modes produced the same result for each mutation. Generated output was intercepted in memory and compared with the appropriate commit's JSON.

| Mutation | `8279967ec` | `c75f22a6a` |
|---|---|---|
| M1 | 1, AC3 field `B` mismatch | 0 |
| M2 | 1, 321 versus 353 bytes | 0 |
| M3 | 1, `set32` ordering | 0 |
| M4 | 1, AC3 containment | Inapplicable |
| Unmutated | 0 | 0 |

I also ran the existing `command_form-d87844f6284f2398` binary directly after verifying it embeds the complete current P5 JSON, **9/9 passed**. The pre-P2b fixture's table directory contains all eight primary tables and neither generation of derived tables, consistent with its expected refusal.

## Not covered

- No Rust compilation, Rust mutation execution, or independent historical restoration verification.
- No write-dependent ledger recovery, corruption or initialization tests. The overflow and combined-missing-table counterexamples follow from source inspection.
- No Ed25519 signing or end-to-end command settlement.
- No review beyond the six changed files and the implementation, fixtures and specifications necessary to check the requested claims.

The repository was not modified.
