# Acceptance matrix study

> Historical record. For current scope and status see [acceptance/README.md](../../acceptance/README.md).

**Recommendation — merge 50 rows, retain the execution guarantees, simplify the schema, and eliminate duplicate CI execution.** At the studied revision, this reduces the matrix from **503 to 453 rows**, preserves all 491 distinct configured Rust test keys, and leaves all 150 planned rows visible. The larger maintenance saving comes from removing repetitive metadata. The larger runtime saving comes from CI integration.

Keep nextest, exact execution evidence, command bindings, and local reuse under D77. I would reject a blanket deletion of existing library and engine rows.

**One issue cannot wait for the slimming project.** The current binding of `ipc_locks_unsupported` can produce a passing result for an injected failure while the signed real-filesystem obligation remains blocked.

### Scope and evidence

I examined `main`, initially at `6237d5907` and subsequently through `10294d31ad6db60d27f75c8aee3f6f04a8469fc5`. The matrix and tool were unchanged across these revisions. I read the requested decisions, implementation, tests, work records, reviews and Git history. I performed an in-memory TOML and history analysis. No files were changed, and no builds, tests or timings were run.

References below abbreviate `docs/acceptance/flows.toml` as **F**, its README as **R**, `docs/work/2-p5.md` and `2-p6.md` as **P5** and **P6**, and `docs/research/2026-12-17-acceptance-matrix/reviews.md` as **Reviews**. Rust tool paths are relative to `tools/acceptance/src/`.

## 1. What each kind of row catches

The classification below is exhaustive and ordered. First select planned rows by binding, then required IPC/CLI, commands, external Rust suites, exact A1–A6 labels, the two merge classes defined in §3, and finally the remaining engine and library rows.

A configured key comprises the binary, exact test name, feature set and heavy profile. Exclusive keys occur in no other class.

| Class | Rows | Lines | Edits | Keys / exclusive | Additional protection |
|---|---:|---:|---:|---:|---|
| Planned, no binding | 126 | 1,775 | 25 | — | Forgotten promise or premature closure |
| Planned command | 3 | 50 | 3 | — | Same, with an individually executable command |
| Planned other evidence | 21 | 340 | 0 | — | Missing measurement or independent verdict |
| Required IPC/CLI | 48 | 723 | 69 | 55 / 55 | Missing process, transport or platform execution |
| Required command | 19 | 358 | 23 | — | Forbidden dependencies, features, calls, stale reference outputs |
| P5 Rust suite inventories | 5 | 335 | 7 | 248 / 71 | Omitted individual cases from signed test inventories |
| Explicit invariant bindings | 10 | 179 | 18 | 10 / 1 | Loss of the invariant-to-execution link |
| P5-6 suite-contained cases | 46 | 882 | 80 | 78 / 0 | Case-level attribution |
| P5-5 repeated event cases | 4 | 64 | 12 | 1 / 0 | Case-level attribution |
| Remaining engine | 134 | 2,396 | 306 | 154 / 46 | Lost feature-specific checks, independent outcomes and failure cases |
| Remaining library | 87 | 1,648 | 19 | 140 / 140 | Lost exact cases, input vectors and platform requirements |
| **Total** | **503** | **8,750** | **562** | **491 distinct** | |

There are 353 required, 150 planned and zero conditional rows. The file also has 15 introductory lines.

**The distinction that matters.** An ordinary Rust assertion generally detects the same product defect under either runner. The matrix additionally detects its disappearance, exclusion by configuration, failure to execute, or assignment to the wrong verification surface. Compiler and clippy success cannot establish those facts. Review remains essential for judging whether the assertion proves the promise.

I found no matrix-exclusive product defect attributable to the duplicated execution of an ordinary Rust case.

### Recorded catches

- **Actual merge failure.** Both application-limit command rows caught `DiffLimits::for_tests` in an application test after review and part-local checks missed it. Fixed in `5de73e337`. P6:896.
- **Actual platform failure.** Debian exposed `ipc_message_limit` accepting EOF but failing on connection reset. The defect was in the client test. Fixed in `861decce0`. P6:894,911.
- **Coverage audit.** Reverse checking identified 127 missing links, including 33 methods/pushes, 91 error families and three host obligations. Thirty planned rows were added. These were coverage gaps, with no automatic evidence of product defects. Reviews:103–114.
- **Executed negative controls.** Removing `CommandNeedsHostSession` from its IPC row made lint exit 1 despite lower-layer coverage. Ignoring a bound test blocked its row. A hidden application caller passed the literal scan and failed the stricter one. `docs/work/2-p6-rows.md:78–93`, Reviews:18,43.

### Green matrix, defect found elsewhere

At `b2ba7901f`, all 203 then-required rows ran fresh and passed. P5:905. I verified two relevant source blobs against the parents of subsequent fixes.

1. The restore builder could consider a document already restored while its destination remained hidden. Review exposed the interpretation, D74 clarified the contract, and `a5065dfe8` fixed it. P5:896–903. This was partly a specification defect.
2. Settlement of 4,194,294 empty frames could consume 167,800,098 bytes of additional live heap. Capacity analysis prompted an allocation test. The old implementation passed the differential tests and failed that test. The fix reached 28,338 bytes. `8bfec1ac7`, P6:228–235,763–769.

These are strong reasons to preserve independent review, resource assertions and negative controls. Increasing the count of bindings alone would not have prevented either miss.

## 2. What each class costs

**Observed maintenance cost.** The table counts additions separately from changes to existing parsed row IDs across 22 first-parent matrix-changing commits, `292bd905a` through `977a9f56d`, during the week ending December 21. The matrix existed for only five days of that week.

- 503 additions and 562 subsequent row edits.
- 247 state changes and 414 edits touching `inputs`, overlapping. **201 edits changed only inputs.**
- Across non-merge development commits, the matrix received 10,010 added and 1,241 removed lines. The tool received 10,951 added and 1,630 removed lines.

This is initial construction churn. It is unsuitable as a steady-state weekly forecast.

**Rename and prose cost.** I found three quote edits in the first-parent data and no recorded failed invocation caused solely by a test rename or heading rewrite. `7f159785c` removed a real duplicate command quotation that would violate `source.rs:91–107`. `a5bcc2376` retired a pending-method test as implementation advanced. A stale test name fails compiled discovery. Rewording a row also invalidates its cached pass (`inputs.rs:586`).

**Agent context.** F is 356,849 bytes, with 98 distinct specification references across nine files. A row spans 14–95 lines. The tool adds 5,192 source lines, including embedded tests, and 3,568 lines of integration test code outside fixtures. R adds 485 lines.

**Runtime.** Distinct and exclusive keys in the table are workload indicators. Row count is a poor time measure because `check.rs:670–683` deduplicates tests within a build.

| Recorded workload | Time |
|---|---:|
| Early six-row warm check, forced / reused | 15–17 s / 2–5 s |
| P5 width case / matrix including release build | 3.3 s / 117 s |
| P5 step 1 workspace command targets | 14 s |
| P6 four-test idle row | About 11 min |
| Earlier GitHub gates / matrix jobs | About 12 / 17 min |

Sources are Reviews:19,144, P5:559,706 and P6:742–744. There is no defensible current per-class wall-time breakdown in the records I examined. The proposed 50 merges save **zero distinct test executions** on a full run.

## 3. Which rows go, merge or stay

### Merge 46 cases into their existing P5 inventories

Apply this reproducible rule at the studied revision.

- Require `surface=engine`, `state=required`, `due=P5-6`.
- Require every configured key to belong to one existing P5 suite, with matching lane, execution mode and inputs.
- Require `covers` to be a subset of `{C1,C4,C6,C8,G9,T7,T8,doc.edit}`.

The last restriction preserves separately named code, invariant, lifecycle and version obligations. Every allowed tag retains another required engine witness in the same work item.

Keep the old IDs and their specific expectations adjacent to the corresponding suite test entries, as compact TOML comments where the names alone are insufficient. Preserve the signed assertion and control in the work item or Rust test. This changes D61's granularity and requires owner approval.

For example, three separate outcomes already share `all_noop_equal_whole_and_next_base_achieved`. The test checks the different inputs, receipt, reopened state, original base and final text. `crates/deve-core/tests/commands/edit/state.rs:396–418`.

### Merge four event cases

For identical surface, work item, specification, lane, coverage and test keys, consolidate the four prefix quotations of the same no-event clause into `engine_no_event_achieved`. Expand its outcome to name all five cases. F:809–904 and `crates/deve-core/tests/views/commits.rs:378–485`.

Keep the distinct alias and failed-trial obligations.

### Retain everything else

My in-memory comparison of the proposed result preserves **all 491 configured keys**, all 471 distinct `(due, surface, state, lane, coverage key)` combinations, and every planned row. Test references fall from 746 to 657. Gross reduction is 946 lines.

In particular:

- Retain the five inventories. Removing them loses 71 exclusively bound keys.
- Retain `ledger_fixture_outcomes`, `ledger_malformed_subcodes`, and `store_lower_limit`. Their controls demonstrate different observable failures, including incorrect settlement, misclassified truncation and mixed limit changes. `2-p6-rows.md:9–16,53–74`.
- Retain `engine_whole_before_v1` until the signed transition explicitly supersedes it. F:4389–4402.
- Retain `engine_rebuild_view`, rollback and publication failures, all crash obligations and existing process tests, including `device_key_concurrent_publish` despite its library classification.
- Preserve P6 raw resend and P7 journal recovery separately. Both remain planned at F:5314–5326,7239–7251. The required edit-builder fault test cannot establish the planned edit round trip.

A1–A4 appear on 27, 2, 1 and 4 rows respectively, including planned rows. A5 and A6 have no current bindings. Their later gates remain in `docs/roadmap.md:100,107`. The ledger crash suite also remains a separate execution obligation under D77.

**Strongest objection.** Suite aggregation weakens individual failure attribution and `--row` selection. The alternative is to merge only the four event cases. I prefer the 50-case proposal provided the migration preserves case lookup and reports failing keys. Retain any candidate whose signed assertion cannot be located independently or whose individual verdict is operationally necessary. Never apply the rule automatically to future rows.

## 4. Fields and lint rules

| Field | Recommendation | Evidence and trade-off |
|---|---|---|
| `spec` | Keep a tracked section or stable clause reference. | Review caught random testing attached to an exhaustive clause. Removing provenance makes semantic review harder. Reviews:10. |
| `quote` | Make optional with a sufficiently precise section. Retain where it disambiguates clauses. | Exact matching detects missing, duplicated and misplaced text. It cannot establish semantic equivalence. Re-anchor `init_terminal_refusal_kept` first, F:2903. |
| `control` | Remove duplicated quotations after checking the work record contains the controls. | Review caught a reference to a design proposal. P5:704 explicitly says one quotation represents only part of the controls. |
| `covers` | Keep precise keys and surface restrictions. | The executed missing-code control justifies them. Family coverage alone can hide missing subcases. |
| `obligations` | Require the seven current sources in the production matrix. | Today the entire reverse check can silently disappear by omitting the array. F:4–12, `matrix.rs:274–275`. |
| `audience` | Default to `both`. | 502 of 503 rows use it. Keep the agent-specific exception. No behavioral catch found. |
| `mode` | Infer automated for Rust bindings. Keep other modes explicit. | Preserve D64's approval ladder and independent verdict requirements, F:7643–7657. |
| `lane` | Keep explicit. | Platform failures and the real peer-UID prerequisite demonstrate its value. |
| `phase` | Derive from a unique work-item definition. Require a discriminator when ambiguous. | Mismatch has fixture coverage. I found no historical production catch. |
| `due` | Keep with `closed`, including observations. Validate actual subitems. | Prevents premature closure. Current lookup reduces `P5-6` to `P5`, `matrix.rs:280–303`. |

Retain unique IDs, outcomes, surface, state, conditions, kind, exact bindings, evidence contracts, source restrictions, unknown-field rejection and input validation.

These defaults and removal of redundant control fields could save another 1,282 lines. Removing all remaining quotes would save up to 452 more, but I would retain ambiguous ones.

**Strengthen the reverse check in Rust.** Generate test-only name inventories from `methods!`, `pushes!`, `command_methods!` and `codes!`. Compare compiled and signed sets in both directions and require exhaustive dispatch. The existing literal scanner misses bare identifiers such as `CommandNeedsHostSession` in `crates/deve-model/src/code.rs:180–198`. Keep Markdown checks for future promises and scope.

Report planned, bound and executed coverage separately. Currently 40 of 48 method/push names have only planned IPC coverage. A family match accepts any state and strips subcodes (`obligations.rs:10–12,98–115`).

**Objection.** Defaults conceal intent, and two inventories can drift. Require explicit exceptions and equality tests. Restore mandatory quotations if subsequent audits find materially worse clause attribution.

## 5. What of the tool stays

| Component | Decision | Reason |
|---|---|---|
| Compiled nextest discovery | Keep | Detects deleted, ignored and configuration-excluded tests. |
| Exact JUnit comparison | Keep | Detects empty selections, stale reports, duplicates, missing keys and skips. `nextest.rs:268–358`. |
| Input scanning | Keep | Reviews exposed feature unification, external includes, untracked files and environment omissions. Reviews:12–13. |
| Recorded reuse | Keep locally | Required for D77's inexpensive finished-part check. |
| Command rows | Keep | Real merge catches and structured evidence justify them. Retire literal/strict pairs only when the signed command is superseded. |

The scanner, input and ledger modules comprise about 1,371 lines. That is substantial. The scan already eliminated 421 redundant declarations across 183 rows, with byte-change controls demonstrating retained invalidation. Reviews:136.

One repair is worthwhile. `ledger.rs:69–91,166–186` verifies the stored JUnit digest's shape and report existence but rehashes only command artifacts. Verify each referenced JUnit report once per check before reuse.

**Estimated no-reuse cost.** The retained real idle test alone imposes about ten minutes on an applicable full run. Budget roughly eleven minutes for its group, plus ordinary tests, commands and other builds. Combining the older 17-minute cold PR record with that group suggests an illustrative **28-minute** full-run budget. This mixes machines and revisions and is neither a measured current time nor an upper bound.

P5:995 records 252 fresh passes and 69 reused. Removing reuse would make every unchanged part pay again, including the idle wait. Keep fresh work-item and phase exits.

**Objection.** Incorrect reuse can hide regressions and scanning is expensive to maintain. I would reconsider if recorded invalidation audits become unreliable or measured warm reruns approach reuse cost. Until then, fail closed on uncertain inputs and evidence.

## 6. CI — execute each configured test once

Replace the duplicated workspace and matrix execution in `.github/workflows/check.yml:11–45` with one Linux execution job, retaining the independent tool job, formatting and clippy.

1. Discover the whole ordinary workspace test set and all required PR bindings. At this revision the PR lane contains 285 Rust rows, 435 configured keys and 19 required commands.
2. Execute the union through nextest without reuse. Include unbound workspace tests. Combine only demonstrably identical builds. Distinct profiles or effective features remain separate configurations.
3. Require fresh JUnit evidence matching that entire union exactly. Derive row results from the relevant subsets. Any missing, duplicate, failed or skipped required execution fails the job.
4. Preserve Cargo's compilation coverage for examples and run doctests once separately. Run commands once. Keep release-only heavy selection precise.

The current workspace's self-dev-dependencies suggest considerable feature overlap (`deve-core/Cargo.toml:21`, `deve-ledger/Cargo.toml:40`). Confirm effective configurations before coalescing them.

**Strongest objection.** Nextest changes process isolation. P6:864 documents a real descriptor race requiring sibling tests in one process, and P6:913 records unexplained grouped timeouts. Require explicit concurrency regression coverage and a successful equivalence comparison before switching. Otherwise retain the current CI arrangement. This change needs an amendment to D61's literal CI gate.

## 7. Migration path

**Before P6 closes**, keep `ipc_locks_unsupported` blocked for its real filesystem requirement. F:5855–5868 binds only the injected test. `apps/deve/tests/host_rows.rs:299–320` contains the separate ignored real probe. D79 and P6:665–667 require the distinction. Separate the injected evidence from the original obligation, and preserve the outstanding macOS peer-UID run. Continue full part-level `check` under D77.

After P6, I recommend these independently gated changes. Sizes are planning estimates.

| Order | Change | Approximate size |
|---|---|---:|
| 1 | Recompute the inventory at P6 closure, record expected sets and controls, obtain owner sign-off. | 1 work record, 100–150 lines |
| 2 | Repair reuse evidence validation and add corrupted-report controls. | 60–120 Rust lines |
| 3 | Introduce backward-compatible field defaults, migrate rows, then retire obsolete validation. | 150–300 Rust/test lines, 1,282+ TOML lines removed |
| 4 | Merge the appendix groups, preserving exact keys, case references and negative controls. | 946 gross TOML lines removed |
| 5 | Add compiled inventory equality and separate planned-coverage reporting. | 150–300 Rust/test lines |
| 6 | Compare CI implementations on identical source, then switch atomically. | 200–400 Rust/test lines plus workflow |

Each step retains the preceding gate until its replacement passes, including bad-sample controls. Run the prescribed D77 gates at the appropriate boundary. Stop a migration step if it loses a protected obligation or changes the required execution set unexpectedly.

The principal risk is spending more tool complexity than the reduction warrants. Keep the inventory comparison as a migration check, avoid a second permanent registry, and leave CI unchanged if equivalence cannot be established.

---

# Appendix — complete disposition by row ID

**50 merges, zero unconditional deletions.** All IDs absent from this appendix stay. For the first five groups, each existing destination already binds every configured test key of every listed source. Preserve the source case descriptions beside the matching test entries.

### Into `commands_step1_tests` — 2

Guard at F:2047. Exact grant-selection and field-priority tests.

```text
engine_grant_selection
engine_field_priority
```

### Into `commands_step3_tests` — 21

Guard at F:2597. Exact edit, oracle, chunking, receipt, authorization and differential tests. Preserve the signed enumeration sizes, including the 1,296/864 chunk-model cases in P5:798.

```text
engine_next_base_achieved
engine_g9_exact_parents
engine_chunked_insert
engine_diff_oracle
engine_merge_ambiguous_slide
engine_edit_differential
engine_priority_state
engine_replace_model
engine_chunk_model
engine_chunk_parents
engine_diff_fallback_run_broken
engine_merge_hidden_receipts
engine_two_hunk_refusal
engine_achieved_authorization
engine_noop_splice
engine_edit_all_noop
engine_edit_equal_whole
engine_diff_counterexample
engine_diff_slide_lf
engine_hidden_x2
engine_hidden_mirror
```

### Into `commands_step4_tests` — 1

Guard at F:2359. All 22 existing refusal-order test keys remain required.

```text
engine_tree_refusal_order
```

### Into `commands_step5_tests` — 11

Guard at F:2494. Exact undo/redo priority, multi-DAG state transition, independent reopen and refusal tests.

```text
engine_control_priority_containment
engine_control_priority_authorization
engine_control_priority_g9
engine_control_priority_preview
engine_control_priority_clock
engine_multi_dag_create_undo
engine_multi_dag_create_redo
engine_multi_dag_trash_undo
engine_multi_dag_trash_redo
engine_multi_dag_unrelated
engine_multi_dag_e12
```

### Into `diff_v1_tests` — 11

Guard at F:4352. Exact trace, tie-breaking, work and distance boundaries, fallback and slide tests, with the independent reference commands retained.

```text
engine_diff_tie
engine_diff_revisited_diagonal
engine_diff_quadratic_work
engine_diff_work_cutoff
engine_diff_distance_cutoff
engine_diff_precheck
engine_diff_trace
engine_diff_snake_cap
engine_diff_fallback_slide
engine_diff_slide
engine_diff_one_sided
```

### Into `engine_no_event_achieved` — 4

Guard at F:889. Retain the full five-case clause and the shared `commits::views_events_exclude_failed_trial_waiting_receipts_duplicates_and_aliases` test in `crates/deve-core/tests/views/commits.rs:378–485`. Its expanded outcome must explicitly name receipt return, duplicate, waiting, rejection and zero-op achievement on both event streams.

```text
engine_no_event_receipt
engine_no_event_duplicate
engine_no_event_waiting
engine_no_event_rejection
```
