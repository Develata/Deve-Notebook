> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Review of P5-6 step 1's builder (`0ae39a57c`: `crates/deve-core/src/command/`, `Engine::command`, the `commands` tests and the `apps/deve` signer adapter and bootstrap; Codex-authored, `gpt-6.3-astra` high) by a fresh Opus subagent with the codex-reviewer charter, read at `d0377136f`. PASS, no blocker. SF1 (the `engine_field_priority` outcome) was fixed by Claude in `9812d775f`; SF2 (the `apps/deve` unit tests unbound) waits on the acceptance tool; the other items are dispositioned in 2-p5.md's step 1 record. Local paths are shortened.

**Review of `0ae39a57c` (P5-6 step 1, Codex-authored), read at worktree HEAD `d0377136f`**

**Verdict: PASS / no blocker.** I found no defect in the command path that would give a wrong record, a wrong signature, a wrong row order or a caller-triggered stop of the handle. All findings below are about acceptance evidence, future-step readiness, or cost. I re-ran `cargo test --locked -p deve-core --test commands`: 37 passed.

### Checked and clean (with evidence)

- **Settlement row order.**
  - The store applies 3a, then 4a/4b, then 4c before `prepare` (`deve-ledger/src/store/command.rs:131–182`).
  - Row 5 comes first in `Builder::prepare`. It checks `session.key != signer.public_key()`, giving `CommandNeedsHostSession`. Then `auth::bound` checks the bound author over the admitted, unrevoked grants at the cut, giving `AuthorNotBound`. Lease is correctly ignored for binding (S2 §1.2).
  - Then the create checks run in S2 §2.5 / item 3 (d) order: `UnknownBase`, `NodeNotInBase`, `NodeNotPlaced{parent}`, `NotADirectoryTarget{parent}`, `NameExists`; then authorization, with `ClockUnavailable` unrecorded; then G9.
- **Grant selection** (`auth.rs`) matches S2 §1.3 and §2.6:
  - Near-candidates are filtered on grantee, author, branch (same rule as `authz.rs`) and capability.
  - Revoked grants are excluded first. Then leased grants: `now/1000 >= term` means expired, and no clock sets `missing_clock` only for unrevoked leased grants.
  - Dominated grants are dropped with `maximal_l` among eligible grants only. Since `Frontier` is a `BTreeSet`, the least `OpId` is taken.
  - Refusal reasons follow Revoked → LeaseExpired → NoGrant. Candidates are sorted, and `expires_at` is `None` for term 0. Only admitted revocations count.
- **The built op.**
  - `parents` = C's exact tree R heads.
  - Node IDs are resolved in B through `covers_l` plus `visible_header`.
  - `auth_deps` = `{grant}` minus whatever the parents' or other witnesses' L past already holds.
  - Intent, author, signer, repo and rules are all correct.
  - G9 runs on the encoded body before any signature, and the dependency check is a defect (`Err`, handle stopped), as the store's own defect path is.
- **A caller cannot stop the handle through the base.** `reject`'s `tree(cut, &base.base)` can only return `None` for a head that is not admitted (`view_replica.rs:340–346`). Containment has already proved every head admitted, so a text-op head such as `t0` is safe.
- **The clock** is read once per command, and every unit is milliseconds (`Clock` doc, `store/mod.rs:340`).
- **No panics.** There is no `unwrap`, `expect`, `panic` or indexing in `src/command/`.
- **The tree cache borrow is sound.** `current_tree` is used only when the cache entry's R heads equal the writer's (view theorem).
- **`apps/deve` matches every row of P5-4's table:**
  - `empty` is now `!initialized()`.
  - `settle` goes through `settle_entry`, and `InitLedgerNotEmpty` maps to `SubmitError::InitLedgerNotEmpty`.
  - The test double now follows production.
  - `cuts.rs` is rewritten as specified.
  - The new tests cover the waiting-shaped entry, the adopted empty store, the rejected `gRoot` followed by another configuration, and the injected rejected `init` request (which asserts `InitError::Settlement`, keeps the record, and lets another configuration settle).
  - The race and historical-claim sequences are in `deve-ledger/tests/command/bootstrap.rs`.

### Findings

**SHOULD_FIX 1 — `engine_field_priority` claims a wire code the test cannot show**
- **Evidence:** the row's outcome says "returns -32602". `decode::field_priority` asserts `CommandAnswer::FieldError(FieldError::InvalidParams(Some(ReservedNode)))`. Nothing in the workspace maps `FieldError` to `-32602`: a grep for `32602` in `crates/` and `apps/` finds nothing.
- **Mechanism:** the wire mapping is P6's, so the test proves the engine-level outcome only.
- **Impact:** the matrix reports wire-level evidence that does not exist.
- **Repair:** reword the row to the typed outcome ("the first malformed field in parameter order, as `FieldError`, before settlement, no record"), and leave `-32602` to a P6 wire row. Or add a `FieldError → code` mapping now and assert it.

**SHOULD_FIX 2 — matrix gaps for behaviour step 1 adds**
- **Evidence:**
  - None of `apps/deve`'s four new or rewritten library tests is bound to any row. `flows.toml` has no `identity_tests` key, and library unit tests have no `package::target` key. These include the test that catches control 7 and the `DeviceSigner` adapter's signature check.
  - The following user-visible outcomes are bound only through the umbrella row `commands_step1_tests`:
    - `SigningRefused{Revoked|LeaseExpired|NoGrant}` with its candidate detail (`signing::refusal_order_and_scope`);
    - a retryable signer failure (`signing::signer_failure_is_retryable`);
    - a parked revocation that does not revoke (`signing::parked_revocation_does_not_revoke`);
    - `UnknownBase` and `NodeNotInBase` for create (`tree_create::containment_before_state`);
    - creation built on C's heads (`tree_create::stale_creation_uses_current_visible_tree_heads`).
- **Impact:** C7's observable `init` and entry flow has no row evidence. Several C4 outcomes have no row of their own.
- **Repair:** move the `apps/deve` bootstrap tests into an integration target (`apps/deve/tests/…`) so they can be bound, or let the tool bind library tests. Add rows (or name the planned ones) for the refusal-reason order, signer-failure retry and parked revocation.

**NEEDS_VERIFICATION 1 — refusal detail bytes have no independent check**
- **Evidence:** `oracle_commands`' `expected()` compares only the code string for `Refused` and `Unrecorded`, and the `OpId` for plans. The `TreePositions` and `SigningRefused` detail bytes are checked only by the `commands` tests, whose expected details were written by the builder's own author.
- **Impact:** `engine_tree_name_exists` ("naming every existing holder") and the `NodeNotPlaced:parent` detail rest on same-author expectations.
- **Repair:** have the oracle produce the detail too and compare `encode_detail` bytes.

**NEEDS_VERIFICATION 2 — `SplicesOutOfOrder` is absent (for step 3, not a Codex defect)**
- **Evidence:** P5-0's field-bounds table makes it a row-1 decode error, and `gen_vectors.py validate()` checks it. `fields()` does not check it, and `FieldError` has no variant for it. The handoff's fixed API omitted it.
- **Impact today:** none, because `doc.edit` currently returns `NotImplemented`.
- **Note:** `FieldError` also carries the reason but not the field name, which P5-0 asks for. The field can be derived from (method, reason) in every current case.

**NICE_TO_HAVE 1 — a G9 refusal can mask a builder defect**
- **Evidence:** `graph.rs::build` returns `BaseNotRepresentable` before it checks dependencies, and `preflight` stops at the first G9 refusal.
- **Mechanism:** an op that is both too large and has a missing dependency, or a defect in a later op, would be written as a terminal refusal instead of stopping the handle.
- **Impact:** unreachable for create. It matters for steps 3–5.
- **Repair:** check dependencies first, and for every op before any G9 refusal.

**NICE_TO_HAVE 2 — the temporary graph is not yet exercised in production**
- `built` is filled only when `has_next`, so in step 1 no production path ever uses it.
- If `covers_l` is later asked with the last op as head, it wrongly answers false.
- "Covers through built ops" is tested only through a `#[path]` copy of `graph.rs`, not through the engine.
- The DFS re-probes admitted nodes with no memo and allocates a `HashSet` on every call.
- Each op is cloned and encoded twice: once in `preflight`, once in the trial.
- Step 3's chunk chain should get an end-to-end test.

**NICE_TO_HAVE 3 — per-command cost**
- The `NameExists` check scans the whole current tree on every create. No children index exists; `tree_list` uses the same scan.
- On a non-MAIN branch, or after the cache is cleared, every create replays the whole tree log, with membership probes per op per head.
- Every stale refusal materializes a second full tree at B.
- None of this is memory-critical, but it should be measured in P5-7.

**NICE_TO_HAVE 4 — duplicated rules and API surface**
- `auth::bound` re-implements the bound-author rule of the store's `identity_author`, and `auth::covers` copies `authz.rs`'s branch rule. Two copies of one rule can diverge; reusing them would need deve-ledger changes, which this step forbade.
- `Engine::settle_command` is still public outside `testkit`, though only tests call it. It lets a caller bypass the field checks, row 5 and grant selection; it should be gated under `testkit`.
- Commands use the engine's injected clock, while deliveries and entries still take a per-call clock.

**NICE_TO_HAVE 5 — rows whose claims are guaranteed by structure, not observed**
- `engine_signing_session` says "before … signing anything", but there is no signer spy.
- `engine_whole_before_v1` says "never runs a diff", but there is no counter or trace.
- The T1/T2 `OpId` literals exist only in the test file, while the vectors publish requests only. The body comparison rests on a hand-built `Op` encoded by the same, previously vector-verified, encoder, and on the oracle's `OpId` comparison. Adding `built_ops` for T1/T2 to `gen_vectors.py` would give them independent provenance.

### The 29 rows

- **Proven as written:** 26 rows. Reads after reopen, absence on reread and ordering are shown, for example by the panicking clock in `decode::check`, the `D2`-keyed requests in the bootstrap tests, and the `D2` signer in `refused_resend`.
- **Proven only in part:**
  - `engine_field_priority`: the wire code is not shown (SHOULD_FIX 1).
  - `engine_signing_session` and `engine_whole_before_v1`: their "no signing" and "no diff" parts are structural only (NICE_TO_HAVE 5).
- **Passing for the wrong reason:** none. `failed_entry_with_revocation_then_command_signs` is valid because `gH` is K's only grant in `store_S`.

### Not covered

- deve-ledger internals (the trial, restore, `request_lookup`, `settle_entry`), taken as given.
- The oracle's own correctness.
- `diff.rs`.
- P5-7 costs and peaks.
- No mutation runs, since the worktree is read-only.
- I did not rerun the full workspace gates; I relied on the evidence you supplied.
- I did not independently recompute the T1/T2 `OpId`s.
