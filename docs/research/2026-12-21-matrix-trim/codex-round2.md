# Verdict — a mix, with one entry type

> Historical record. For current scope and status see [acceptance/README.md](../../acceptance/README.md).

**Keep `[[flows]]`, permit a compact form for selected internal bindings, and leave CI unchanged.** I would retain 92 of the 281 required internal rows in their full form. The remaining 189 are candidates for compression. Keep every stable ID and every configured test key.

The second design is convincing about redundant prose. Its weakness is making a test binary the unit of selection, failure and reuse. Those are three separate decisions, and none is necessary to obtain most of the maintenance saving.

The strongest argument against my recommendation is that it retains hundreds of entries whose individual verdicts often convey identical information. Suites would remove considerably more text and make the inventory easier to scan. I would reconsider them if they were an authoring convenience that preserved independent verdicts underneath.

## Evidence and scope

Read-only study, pinned to `10294d31`, the last revision examined in round 1. HEAD advanced during this study, but the matrix, runner, workflow and sampled tests remained unchanged in my final comparison. No builds, tests, timings or file changes.

References abbreviate `docs/acceptance/flows.toml` as **F**, its README as **R**, `docs/work/2-p5.md`, `2-p6.md`, `2-p6-wire.md`, `2-p6-rows.md` and `2-s2.md` as **P5**, **P6**, **Wire**, **Rows** and **S2**. Runner paths are relative to `tools/acceptance/src/`.

## 1. What disappears with the prose?

**Reconstruction.** Exclude exact A1–A6 tags, heavy bindings, and outcomes containing `crash|reopen|recover|rollback|restart|rebuild`, case-insensitively. This reproduces all four estimates, including 4,245 lines when standalone section comments are excluded. The original selector was unspecified, so identical membership remains unconfirmed.

The resulting 231 rows contain 369 test references, 306 distinct configured keys, 230 quotations and 91 controls. Of those keys, 150 also occur outside the proposed migration. Of the rows, 52 bind multiple tests and eight span binaries.

**Sample.** I selected contiguous blocks by subject, including every represented package, deliberately oversampling shared tests, controls, boundary conditions and recovery candidates. The following are one-based `[[flows]]` ordinals in the complete file. I compared all 102 selected rows, covering 93 distinct configured tests, with their implementations and governing clauses.

Rust paths below are relative to each package's `tests/`, except where indicated.

| Sample | Comparison with test and specification |
|---|---|
| 1, 72 | Model command bytes, digests and alias ordering agree. `command_form.rs:243–291`, P5:104,440. |
| 2–4 | CRDT differential and exhaustive assertions agree with the stated bounds. The four-event text alphabet is narrower than the original proposal. `text_differential.rs:105–164`, `exhaustive.rs:6–39,740–800,2093–2105`, `docs/work/1a.md:71,99–100`. |
| 11–20 | Core resolution, governance, branch filtering, error order and fixed pages have identifiable assertions. `views/reads.rs:384–516,617–671,762–831`, `views/pages.rs:171–187,245–272,332–358`, P5:262–279, S2:1233. |
| 22–24 | All three rebuild comparisons are real, including character IDs, encoded history and alias mapping. `views/reads.rs:372–379,946–975,1066–1071`, P5:279. |
| 34–37, 41–45, 64–66 | The specific heads, scope reuse, inclusion classifications and next bases survive in assertions. `views/reads.rs:442–615,622–671`, `views/pages.rs:313–378`, P5:268–279. |
| 46–52 | Six silent outcomes share one test. Invisible admission has a separate positive assertion. `views/commits.rs:13–36,378–485`, P5:278. |
| 53–63 | Repository identity, ordered listings, exports, alias reads, four status answers and detail boundaries agree. `views/reads.rs:31–196,393–402,1026–1126`, `views/pages.rs:54–224,528–570`, S2:199–227,1147–1156. |
| 128, 131 | Ledger maxima and intent traversal use explicit comparisons and skipping. `command/transaction.rs:359–402,1396–1473`, P5:855,927. |
| 133–134 | Hidden-run cases and the million-character compression check are encoded directly. Core `oracle_commands/models.rs:241–298`, CRDT `src/text/reference/slot_tests.rs:150–261`, P5:823–830. |
| 147–148 | Rejected genesis and frozen retry distinguish another configuration succeeding from this one retrying without sending. `apps/deve/src/identity_tests/{bootstrap.rs:128–170,initialization.rs:962–1017}`, P5:206–210,454. |
| 170, 207–211, 228 | Field precedence, invalid names, anchor bounds and pre-freeze refusal have direct assertions. Core `commands/decode.rs:4–46,206–237,272–303`, P5:119–120,320,423,974. |
| 191–196 | Model counts, chunk parents, fallback, hidden receipts and hunk attribution agree. `oracle_commands/models.rs:173–211,307–341`, `commands/edit/{text.rs:315–371,detail.rs:94–129,156–198}`, P5:342. |
| 199, 202–204 | Authorization, zero-op edits and empty redo are asserted, including persisted state. `commands/edit/state.rs:330–368,396–418`, `commands/control/mod.rs:158–185`, P5:424,427. |
| 212–224 | Diff traces, cutoffs and identities correspond to the named cases. The general cutoff formula is sampled at five sizes. `diff/diff_v1.rs:126–312`, `commands/edit/text.rs:187–207`, P5:306,342–343. |
| 258–261, 264 | Ledger rejection, hold progression and open errors have corresponding controls. `encoding_vectors.rs:458,726–745`, `ledger_scenarios.rs:146–189`, `ledger_holds.rs:276–326`, `store_cases/lifecycle.rs:60–106`, Rows:18–51. |
| 445–448 | Assembled bytes, canonical digests, staging and field bounds agree. Model `wire.rs:157–351`, core `field_rules.rs:43–251`, Wire:94,105,288,1230, P6:521–524. |
| 452–453, 455–460, 481 | Protocol allocation, Unix close, session checks, proof and busy handling have corresponding tests. `codec_memory.rs:76–202`, `oversized.rs:136–192`, `protocol/session.rs:102–396`, `driver.rs:114–199`, `client.rs:339–367`, P6:556–564,588. |

**Finding.** I found no independent signed product promise in these 102 rows that exists exclusively in their prose. Quotations are necessarily copies, enforced by `source.rs:91–107`. There are nevertheless valuable relationships and qualifications.

- `engine_achieved_authorization` associates a named authorization mutant with a particular fixed test. P5:802–803 records both fixed-test and oracle campaigns, with the latter explicitly naming `edit_against_oracle`. F:3836–3854 provides the specific association. It does not establish which execution killed the mutant.
- `protocol_creating_key` promises preservation of the open Frontier. Wire:1435,1461 requires this, but `protocol/session.rs:348–396` checks the deadline remains set without completing that Frontier. This is an existing evidence gap.
- `ledger_reserved_child` distinguishes actual input from an injected creating ID. The tests document both (`encoding_vectors.rs:726–745`, `src/check.rs:181–192`). R:110–113 expressly requires the outcome to identify injection.

Removing the anchors also removes a drift detector. The historical review caught a random differential test attached to an exhaustive clause and a control attached to a proposal (`docs/research/2026-12-17-acceptance-matrix/reviews.md:10`).

## 2. Which rows stay full?

**Recommendation.** The appendix applies the following rule, with overlaps counted once.

Protect explicit invariants, recovery of durable or surviving state, failed-trial isolation, publication failures, fatal shutdown, and restart-dependent behavior. An ordinary reopen used to verify a successful operation is insufficient by itself.

Preserve platform-dependent witnesses, exceptional execution or evidence requirements, and temporary guards pending their replacement. Preserve each sole internal witness for a family whose outward bindings remain wholly planned, plus the direct command journeys awaiting P6's corresponding round trips.

This deliberately retains 54 of the reconstructed 231 and permits compression of 12 other rows excluded by the crude selector.

The selector misses `engine_rebuild_view`, `engine_rebuild_history` and `engine_rebuild_alias` because their outcomes say *rebuilt*. It also misses `engine_signer_failure_rollback` and `engine_commit_failure_no_event` (F:377–425,1647–1665,3799–3817). Rebuild equality and trial isolation are explicit requirements in `docs/work/2.md:503–510`. `engine_rebuild_view` also carries the sole `STORE-005` mapping.

No internal test can discharge an outward obligation. P6:324,348,361 requires the real host. Keep `ipc_resend` and `cli_journal_resend` independently planned (F:5314,7239).

Ten internal rows require Unix-capable tests. Only `device_key_concurrent_publish` currently declares `linux+macos`. Preserve the existing lane distinctions (`apps/deve/tests/processes.rs:2`, `apps/deve/src/lib.rs:27`, protocol `oversized.rs:2`, `client.rs:339,369,435,472`).

## 3. Reverse coverage

**Equivalent only under explicit conditions.** Today's check takes the family before `:` or `{`, accepts any state, and optionally restricts surfaces (`matrix.rs:219–223,274–275`, `obligations.rs:10–12,98–115`). The proposed example lacks `surface`. Retain it explicitly and preserve the seven obligation sources.

Per-test labels improve attribution when assigned precisely. They cannot be generated by copying every row label to every member. Of 41 shared candidate keys, 32 have differing coverage sets across rows.

`ledger_malformed_subcodes` binds 41 subcodes to 14 tests across three binaries. Catalog spelling and actual rejection are different assertions (F:4850–4896, Rows:66–74). Family lint survives the disappearance of an individual subcase.

A migration should compare all 491 configured keys and all 471 existing `(due, surface, state, lane, coverage key)` combinations, then review multi-test assignments separately.

## 4. Reuse and failure scope

**Yes, fingerprints differ today.** Package closure and scanned files are shared for these same-configuration bindings, and none of the 281 declares additional inputs. But `inputs.rs:470–542,584–618` also hashes the exact row text. The neighboring-row edit control confirms independent reuse (`tools/acceptance/tests/check.rs:865–872`).

Source edits usually invalidate siblings together. Metadata edits, failures and skipped tests become materially coarser under suites.

A concrete counterexample is `deve-protocol::protocol`. Its 19 migrating tests have no other bindings. With today's discovery algorithm, removing `session::size_and_id_closes` blocks the entire proposed suite and suppresses the other 18 tests in that binding. Currently discovery drops only defective rows and deduplicates the rest (`check.rs:654–709`, F:7884–8207,8516). Passing siblings can publish independently (R:446–453).

That conflicts with D64's failure isolation.

## 5. Tool cost and simpler alternative

**Estimates, in Rust lines.**

| Change | Implementation | Tests |
|---|---:|---:|
| Suites with independent member results | 250–400 | 300–500 |
| Compact existing flows and defaults | 60–120 | 100–200 |

Suites require schema and coverage work in `matrix.rs`, shared parsing and identity handling in `check.rs`, fingerprint boundaries in `inputs.rs`, reporting in `main.rs`, and ledger compatibility tests. The current parser slices each flow through the next flow or EOF (`check.rs:180–209`). Interleaving suite tables would contaminate the preceding fingerprint.

The proposed grouping also crosses deadlines in `deve-model::command_form` and `deve-ledger::command` (F:16,1237,2341,2476,4850). Preserving one deadline per entry produces **36 suites**. `P5` itself is absent from the allowed list (F:2).

Test mixed-table boundaries, duplicate keys, ignored and configured-out members, independent failure and reuse, shared-key revocation, selection, surface restrictions and migration equivalence. No runner, discovery, scanner or ledger module becomes redundant.

My alternative defaults `audience` to `both`, derives unambiguous phases, infers automated mode for test bindings, and inlines multiline singleton arrays. These changes alone save **1,657 lines**. An explicit compact opt-in permitting omission of redundant prose adds up to 255 net lines across the 189 candidates. Retain section references, IDs, exact keys and deadlines. Keep the exceptional agent audience at F:2575.

## 6. Closed lists

Keep closed lists. Offer a separate informational inventory of discovered tests unbound by **either** flows or suites, partitioned by configuration. A mandatory completeness check would effectively reverse D86.

Existing examples include core `views/reads.rs:1163` and protocol `protocol/session.rs:312`. Workspace execution still depends on configuration. P5:661 records a workspace run that previously executed zero tests in two targets.

Clarify the signed “orphan” wording. Today's fixture tests a listed name absent from discovery (`tools/acceptance/tests/check.rs:262–294`).

## 7. CI

Keep the parallel `gates` and `matrix` jobs, alongside `tool` (`.github/workflows/check.yml:11–45`). P6:864 records 38 failures in 300 concurrent endpoint runs, zero serially, and zero in 300 concurrent runs after the harness fix. That is concrete evidence for retaining same-process sibling execution.

A single run becomes worthwhile with measured runner-minute or critical-path savings and preserved sibling stress, doctests, unbound tests, feature/profile coverage, command evidence and exact execution reconciliation.

## 8. Decision and open points

Adopt the compact schema after P6 and owner approval under D86. Preserve D61's observable promises and D64's independent verdicts. Reassess the temporary witnesses against the matrix at migration time.

Separately, retain the blocked real-filesystem lock obligation and outstanding macOS peer-UID evidence. The injected lock test cannot establish the former (F:5855–5868, `apps/deve/tests/host_rows.rs:299–320`, P6:666–667).

The outstanding uncertainty is how often finer reuse saves meaningful time. This study establishes the difference in behavior, without measuring its frequency.

---

# Appendix — internal rows to retain as full flows

**92 required rows**, grouped by their principal reason for retention. All other required internal IDs remain as compact flows under my recommendation.

### Explicit A1–A6 bindings — 10

```text
store_resend
engine_resend
engine_request_id_conflict
engine_rename_keeps_doc_id
engine_stale_disjoint_edit
engine_stale_overlap
engine_stale_k1_delete
engine_receipt_after_revocation
engine_stale_tree_delete
engine_next_base_resend
```

### Rebuild, continuity and post-commit view failures — 11

```text
engine_anchor_grant_fixed_pages
engine_history_pagination
engine_rebuild_view
engine_rebuild_history
engine_rebuild_alias
engine_missed_view_update
engine_corrupt_view_update
engine_view_update_storage_error
engine_anchor_tip_reuse
engine_inclusion_rebuild
engine_history_rebuild_between_pages
```

### Failed trials and publication — 5

```text
engine_no_failed_trial_event
engine_trial_isolation
engine_trial_revocation_isolation
engine_signer_failure_rollback
engine_commit_failure_no_event
```

### Receipt recovery, restart, retry and draft preservation — 14

```text
engine_request_status_terminal
engine_request_status_claim
engine_request_status_conflict
engine_request_status_unknown
engine_next_base_read_resend
engine_lease_deadline
engine_clock_unavailable
engine_refused_resend
engine_base_not_representable
engine_edit_builder_defect
engine_anchor_not_antichain
engine_session_author_lifetime
engine_control_priority_clock
engine_control_preview_duplicate
```

### Store recovery, rollback and protocol failure handling — 14

```text
store_rejected_dependency
store_counter_stop
store_open_refusals
store_lower_limit
store_derived_open
ledger_delivery_read
ledger_empty_frames
ledger_commit_fault
ledger_lock_fault
ledger_anchor_check_time
protocol_suspended_failure
protocol_host_stop
protocol_fatal_detail
protocol_check_order
```

### Platform-dependent witnesses — 10

```text
device_key_concurrent_publish
app_uninitialized_store_refuses
app_rejected_first_genesis
init_terminal_refusal_kept
protocol_oversized
protocol_busy
protocol_client_size
protocol_client_identity
protocol_client_signer
protocol_client_parts
```

### Remaining sole internal witnesses pending outward coverage — 8

```text
engine_tree_resolve_ambiguity
engine_tree_resolve_path
engine_anchor_branch_check
engine_tree_list
engine_alias_resolve
engine_create_document
engine_create_directory
ledger_author_rule
```

### Direct journeys awaiting P6 round trips — 8

```text
engine_inclusion_fixed_version
engine_move_node
engine_delete_node
engine_restore_node
engine_anchor_create
engine_alias_compare_and_set
engine_undo_intent
engine_redo_ops
```

### Exceptional execution, transition and compound evidence — 5

```text
engine_anchor_tip_concurrent
library_hidden_order_runs
engine_whole_before_v1
ledger_fixture_outcomes
ledger_malformed_subcodes
```

### Qualifications or evidence gaps requiring explicit review — 3

```text
crdt_text_exhaustive
engine_achieved_authorization
protocol_creating_key
```

### Injection and simulation qualifications — 4

```text
ledger_reserved_child
ledger_upgrade_dependency
protocol_suspension
protocol_proof
```

### All existing planned internal rows — 10 additional

```text
engine_a3_at_scale
engine_stale_command_latency
engine_cache_charge_measurement
engine_command_peak_measurement
engine_diff_measurement
engine_hidden_order_measurement
engine_derived_tables_measurement
engine_keystroke_observation
engine_diff_constants
engine_diff_v1_rerun
```
