# P2a-0: fresh Opus review of Codex's refactor (2026-12-05)

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

- **Under review:** branch `p2a0-shared-rules` against `40860ac33`, by Codex (`gpt-6.2-sol`, xhigh).
- **Verdict: PASS / no blocker,** with 2 should-fix and 4 nice-to-have.
  - A differential run compared old and new over the whole suite: 748,348 judgments, all identical.
- **Disposition:**
  - should-fix 1 (the probe contract) was applied in `rules.rs` before the commit;
  - should-fix 2 (two test gaps) and nice-to-have 1 (a shared stage sequence) go to P2a-1, in `2-p2a.md`.
- **Paths:** redacted.

## Review (verbatim)

## P2a-0 review: the shared stage rules in `deve-ledger`

- **Reviewer:** Opus, a fresh subagent. Codex wrote the change, so this is a cross-model review. It is independent of the implementer's report, which I did not read.
- **Artifact:** the worktree `~/gitclone/Deve-Notebook-p2a0`, branch `p2a0-shared-rules`, against `40860ac33`.
  - The tracked diff touches 5 files (+264 / −316), and two files are new and untracked: `src/rules.rs` and `src/views/context.rs`.
  - Code locations below are relative to `~/gitclone/Deve-Notebook-p2a0/crates/deve-ledger/src/`.
- **Contract:** `docs/work/2-p2a.md` §"P2a-0: the shared rules", D55, the handoff `.handoff/2026-12-05-p2a0-seam.md`, and the reference at `40860ac33`.

### Verdict

**PASS / no blocker.** 0 BLOCKER, 2 SHOULD_FIX, 4 NICE_TO_HAVE. The constant-factor costs are listed below as information.

**No behaviour change found.**
- **Read-through:** every stage's order and walk trigger is unchanged.
- **Differential run:** across the whole suite, `p3_heavy` included, old and new give identical `(OpId, state, level, walks)` for each of 748,348 judgments.
- **Targeted probe:** a check of the one rewritten priority that the suite does not exercise also agrees.

**The interface fits P2a-1, with one gap.** The probe contract does not say what `Ok(None)` must mean for two probes whose absence the rules turn into a terminal verdict or a panic (SHOULD_FIX 1).

**The suite leaves two rewritten points unpinned** (SHOULD_FIX 2):
- the parent-fault order of stage 9;
- walk parity outside the grant and text paths.

This change cannot add tests, so the fix belongs to the next item.

### Findings

#### SHOULD_FIX 1: the probe contract lets a damaged row become a terminal rejection or a panic

- **Location:** `crates/deve-ledger/src/rules.rs:36-55`, the `Probes` trait docs, and the call sites that consume them:
  - `authz.rs:111-113`: `grant(&g)? == None` → `Unauthorized::NotAGrant`;
  - `authz.rs:37-39`: `retained_control_level(t)?.expect(..)`;
  - the `header(..)?.expect(..)` calls at `rules.rs:93` and `views.rs:51, 70, 88, 117, 146`.
- **Evidence:** the trait says only "Absence is a value; read failures use the backend's error type" and "A positive membership result implies that the member has a stored header." It says nothing per probe about when `Ok(None)` is allowed.
- **Mechanism:**
  - **`grant`.** In P2a-1 a grant's fields come from its frame in `dag_log` (S1 §3). Its kind, though, is in `OpRecord`. Suppose a redb backend finds `OpRecord.kind = Grant` but the frame is missing or fails to decode, and it reads "absence is a value" literally and returns `Ok(None)`. Then stage 10 records `Unauthorized:NotAGrant`. That verdict is terminal, persisted, and wrong.
  - **`retained_control_level`.** Its data is the derived table `control_levels` (S1 §4). A missing row gives `Ok(None)`, and the shared rule panics.
  - **S1's stance on damage.** S1 §9 handles damage on the cold-load path: "A damaged row stops the load as store corruption" (`StoreCorrupt`), and a materialization failure is `StoreCorrupt`, "never a panic" (lines 422-423, erratum N-f). The judging path should treat damage the same way, by analogy. S1 says nothing about it directly.
  - **`header`.** The `expect`s carry the same risk, but lower: S1 keeps `state` and the header in the same `OpRecord`.
- **Impact:** none for P2a-0, since the reference never fails. P2a-1 is the first backend that can be damaged. This interface is the contract it will be written against, and that is exactly brief item 2.
- **Smallest repair** (doc only), on the trait methods:
  - `grant`: `Ok(None)` iff the stored op is not a `Grant`. A grant whose fields cannot be read is `Err`.
  - `retained_control_level`: for an admitted control op, it is `Some` or `Err`, never `Ok(None)`.
  - `header`: for an admitted or past member, it is `Some` or `Err`.
  - **Alternative:** decide `NotAGrant` from `header(g).kind`, as stage 9 already does for `InvalidRevocation`, and make `grant` non-optional.

#### SHOULD_FIX 2 (follow-up, outside P2a-0's boundary): the suite does not pin two points the refactor rewrote

##### (a) Stage 9's parent-fault priority across distinct parents

- **Location:** `views.rs:45-60`. The old code had two `any` passes. The new code is one pass with a deferred `branch_violation` flag.
- **Evidence:**
  - **Mutation B** returns `BranchViolation` inside the loop. That makes an invisible parent that sorts before a wrong-DAG parent win.
  - **Under mutation B:** the full suite passes 107/107, and the judgment-level differential is identical to old across 57,241 judgments. So no input in the non-ignored suite has that shape. Mutation B was not run on `p3_heavy`.
  - **Spec coverage:** B5's fixture list only covers one parent that is both in the wrong DAG and invisible (`1b-b5.md:689`).
- **Targeted probe** (scratch test, run on old, new and mutation B):
  - the op is an insert in `Doc(c0)` on `MAIN`, with parents `{k1, m2}`;
  - `k1` is invisible on `MAIN`, `m2` is a tree op, and `k1 < m2`;
  - old gives `WrongParentDag`, new gives `WrongParentDag`, and mutation B gives `BranchViolation`;
  - four other pairs, where the wrong-DAG parent sorts first, give `WrongParentDag` in all three.
- **Verdict:** the new code is right. A future regression at this point would pass the suite.

##### (b) Walk parity outside grants and text ops

- **The test's scope:** `past_walks_are_lazy` asserts counts only for grant chains, a `New` move under `ROOT`, and a text op.
- **Evidence:**
  - **Mutation A** (`in_ledger_past` walks before its lookup) passes 107/107.
  - The differential flags it on 239 judgments, for example an anchor whose unknown first member gave `NotInPast` with 1 walk instead of 0.
- **What it means:** the parity of this change on the Revert, anchor, revocation and existing-node paths is shown by my differential, not by the suite.

##### Impact and repair

- **Impact:** none on this change. It is a regression net for the shared rules that P2a-1 and P2b will call.
- **Repair** (in P2a-1 or a later item that may add tests):
  - one fixture-style case with an invisible parent sorting before a wrong-DAG parent;
  - `past_walks` assertions for a `Revert`, an anchor (including an empty frontier and an unknown first member), a revocation, and a move of an existing node.

#### NICE_TO_HAVE 1: the order between stages lives only in the reference's `judge`

- **Location:** `ledger.rs:261-290` (`judge`) and `ledger.rs:221-230` (`apply_tree`: the pre-check, then the kernel).
- **Mechanism:**
  - The per-stage decisions are shared, but their sequencing is not: 7 → 8 → 9 → 10 → the move pre-check → the kernel.
  - That sequencing is itself a B5 decision (§A.7's table decides which rejection wins across stages). P2a-1 has to rewrite it in its own `judge`.
  - The handoff listed only per-stage functions, so this is not a defect of the change.
- **Impact:** a backend could misorder the stages. P2a-1's differential runs would likely catch that, since every one of the 27 possible states occurs in the suite's judgments (see Coverage, under Evidence).
- **Repair:** a shared `rules::stages_7_to_10(probes, id, op, root_key) -> Result<Result<Option<Level>, State>, E>` that `judge` calls.

#### NICE_TO_HAVE 2: the reference `Context` ignores the `op` argument in release builds

- **Location:** `views/context.rs:37-46`.
- **Mechanism:** `ledger(op)` and `replay(op)` only `debug_assert_eq!(*op, self.record.id)`. In release, a probe asked about another op silently answers for the bound record.
- **Impact:** none today. Every caller passes `record.id` (`judge`, `apply_tree`).
- **Repair:** use `assert_eq!`, which costs nothing measurable, or document that a `Context` answers only for its own op.
- **Related:** the old `store.admitted(d)` debug assertion (state `Admitted`) on the stage 8 and stage 9 parent reads is gone, since `header()` does not assert admission. This is debug-only.

#### NICE_TO_HAVE 3: the boundary between shared code and the backend is blurred in module layout

- **Location:**
  - `views.rs:10-12`: the reference's probe implementation is the child module `views::context`, inside the shared stage-9 module;
  - `rules.rs:6` and `authz.rs:10`: the shared rules import `Level` from `state.rs`, which is the reference store's module.
- **Impact:** P2a-1 will import the shared rules from a module tree that also holds the reference backend. Nothing is wrong functionally.
- **Repair:**
  - move `Context` beside `Store`, for example `state/probes.rs`;
  - move `Level` into `rules.rs` or its own module. Keep `pub use state::Level`'s path by re-export, so the public API does not change.

#### NICE_TO_HAVE 4: some cost and order-independence sentences were dropped (none falsified)

- **The views.rs module doc** dropped "Two copies of one history therefore give the same answer in every arrival order".
- **The Context doc** dropped the Θ(n) grant-chain note. "A grant never walks a past" remains, and the test's doc still carries the note.
- **`authorize`** dropped its cost note: "walks `ledger_past(o)` once if stage 9 has not … O(1) per admitted revocation of `g`". The new text omits the revocation term, O(|revocations(g)|).
- **Still true:** the remaining docs, S1–S6 in `state.rs`, and `ledger.rs`'s fixpoint section. The fixpoint's "every later stage reads only the op and its own past" still holds: `is_antichain` reads the closure of frontier members, which is inside `ledger_past(o)`.
- **One fix in the right direction:** `revocations_of`'s doc now says "admission order", matching S6.

### Information: constant-factor costs (the handoff asked for them)

**Asymptotics are unchanged.** Every walk is triggered under the same conditions, and the differential confirms this. The extra cost is O(1) hash lookups per ID in the reference:

| Read | Old lookups | New lookups |
|---|---|---|
| Stage 9, rule 3 (the document) | 1 | 2 (`in_ledger_past` + `header`) |
| A revocation's named grant | 1 | 2 |
| Stage 10, the grant | 1 | 2 (`in_ledger_past` + `grant`) |
| Each `Revert` target | 1 | 3 (`in_replay_past`, `header`, then stage 10's `retained_control_level`, where old used positions) |
| Each anchor frontier member | 1 | 3 (`in_ledger_past`, `is_antichain`'s `admitted`, `header`) |
| Stage 8 deps, stage 9 parents, stage 7, the move pre-check | — | unchanged |

- **Allocations:** fewer than before. Old `check_structure` built a `Vec<&Op>` of parents and returned a `Vec<usize>`. New returns a borrowed `&[OpId]`. `is_antichain` keeps one `Vec<usize>`, as old `check_anchor` did.
- **Time:** not measured in release. In debug, `p3_heavy`, with logging, ran in 163.27 s on old and 163.66 s on new, side by side: no visible difference.

### Checked, no finding

**Item 1: no behaviour change.** I compared old (`git show 40860ac33:…`) with new, stage by stage.

- **Stage 7:**
  - the same iteration over `parents ∪ auth_deps`, with `op_state` = `get(id).map(|r| r.state)`;
  - `DependsOnRejected` returns at the first rejected dependency;
  - held beats missing.
- **Stage 8:** the same deps, the same `rules >` comparison, now read via `header(d).rules`.
- **Stage 9, rules 1–2:**
  - new is one pass that returns `WrongParentDag` at once but only flags `BranchViolation`, reporting it after the loop;
  - so an invisible parent listed **before** a wrong-DAG parent still gives `WrongParentDag`, as old's two separate `any` passes did;
  - `branch_visible(parent.branch, op.branch)` is old `visible(p, op.branch)`;
  - `has_view(op.target)` is old `has_view(op)`.
- **Stage 9, rule 3:**
  - `in_ledger_past` looks the ID up before walking, so an unknown document walks nothing, as old `in_ledger` did;
  - `header.creates == Some(Doc)` is old `Move{child: New(Doc)}`;
  - the branch check reads the creating move's branch.
- **Revert:**
  - the replay past is walked on the first target even when it is unknown (`context.rs:73-76`), matching old's unconditional `cx.replay()` (targets are non-empty by stage 3);
  - `Undo | Revert` and the same target;
  - stage 9 returns the op's own `targets` slice, which old's position list mapped one to one, in the same order.
- **Revocation:** in the past, then `kind == Grant`, as before.
- **Anchor:**
  - `NotInPast` short-circuits at the first member not in the past, as old's `collect::<Option<_>>()` did. An unknown first member walks nothing: the differential shows walk delta 0 for such a `NotInPast`.
  - Then `NotAntichain` by one walk from the members' deps. An empty frontier still walks once.
  - Then `NotVisible`. D36's order is kept.
- **Stage 10:**
  - `RootOnly` / `RootCannotWrite` → `GrantNotInPast` → `NotAGrant` → `SignerMismatch` → `AuthorNotGranted` → `BranchNotGranted` → the level → `CapabilityNotGranted` → `Revoked`. Identical, and `CapabilityNotGranted` is still before `Revoked`.
  - The revocation check reuses the cached ledger past.
- **`Level`:**
  - `Undo`: unchanged;
  - `Revert`: `highest.max(Some(edge))` over the targets equals old `.max()`, since `None < Some(_)` and the targets are non-empty;
  - `required()`: unchanged.
- **Move pre-check:**
  - `child_known` and `parent_is_doc` are computed exactly as before, both unconditionally, each doing its lookup before the walk;
  - an unknown child with a document parent passes the pre-check, so the kernel reports `UnknownNode`;
  - `NodeRef::New` with a reserved parent walks nothing (`c0` in `past_walks_are_lazy`).
- **`kernel_rejection`:** moved verbatim, plus one doc line.
- **The fixpoint and holds:** `settle`, `raise_limits`, `apply_text`, `Store::insert`, `wake` and `set_state` have no diff hunks. `judge`'s only side effect is still `replicas.apply`. `Context::new` moved before stage 7 but does nothing.
- **Public query rewrites:** `state`, `control_level`, `node_kind` and `is_visible` are equivalent.

**Item 2: fitness of the interface.**

- **Nothing positional:** a grep of `rules.rs`, `views.rs` and `authz.rs` for `usize`, `records[`, `lookup(`, `Past` and `Store` finds no hits other than `Level` imports and doc text.
- **Probe list:** every probe matches the spec's list.
- **Header fields:** `OpHeader`'s fields map onto S1 §3 `OpRecord` (`rules`, `kind`, `creates`, `dag`, `branch`), with no author. `retained_control_level` maps onto `control_levels` (author and level).
- **Error plumbing:**
  - every one of the 18 probe calls in the shared code is followed by `?`: 4 in `rules.rs`, 10 in `views.rs` and 4 in `authz.rs`. For the 7 calls that span lines, I checked the `?` in the source;
  - nothing calls `.ok()`, `unwrap_or` or `is_ok` on probe results;
  - `Decision<T, E, R>` keeps the storage error in the outer `Result`, so the type system cannot mistake it for a rejection. The only gap is the contract one in SHOULD_FIX 1.
- **The reference's `.unwrap()`s** are on `Result<_, Infallible>`.

**Item 3: cost.**

- **One walk per judgment:** each past is still walked at most once per judgment, via `OnceCell`.
- **`past_walks_are_lazy` stays meaningful:** every walk still goes through `Store::past`, which the diagnostic counts. The test passes.
- **More than the test covers:** walk parity also holds on the paths the test does not cover (Revert, anchor, revocation, moves of existing nodes). That is per the differential, below.

**Item 4: tests unchanged.**

- `git diff 40860ac33 -- crates/deve-ledger/tests` is empty, and `git status` shows no untracked or ignored files under `tests/`.
- The files with inline `#[cfg(test)]` modules (`check.rs`, `error.rs`, `reject.rs`, `wire.rs`) are not in the diff. The new files have none.

**Public API.** No `pub` item outside `pub(crate)` changed. `views::visible`, which is re-exported, keeps its signature.

**The handoff's boundary is kept.**
- `git diff 40860ac33 --name-only` lists only `crates/deve-ledger/src/{authz,ledger,lib,state,views}.rs`, and the only untracked files are the two new sources.
- No `Cargo.toml` or `Cargo.lock` changed, no dependency was added, and `deve-model` and `deve-crdt` are untouched.

**Item 5: the docs are still true.**
- **No changed lines:** S1–S6 in `state.rs` and `ledger.rs`'s fixpoint section, which is the module doc from "# The fixpoint" to "Order independence". The nearby hunks add only `state.rs`'s module-doc sentence and imports, and rewrite `ledger.rs`'s stage table above the section.
- **The fixpoint's premises still hold.** "Every later stage reads only the op and its own past" stays true: `is_antichain` walks from frontier members that are already in `ledger_past(o)`.
- **`Store::revocations_of`'s doc** changed from "arrival order" to "admission order", matching S6.
- **New docs checked against the code:**
  - the stage table and stage-split paragraph in `ledger.rs`;
  - `judge`'s cost paragraph;
  - the `Context` doc;
  - the `Probes` and `OpHeader` docs;
  - `check_move_parent`'s and `kernel_rejection`'s docs.

  All are accurate. Rustdoc resolves their intra-doc links.
- **Dropped sentences:** see NICE_TO_HAVE 4.

### Evidence

**Verified (commands run, exit codes read directly):**

- **In the worktree:**
  - `cargo fmt --all --check`: exit 0;
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`: exit 0;
  - `cargo clippy --locked -p deve-ledger --lib -- -D warnings`, without `testkit`: clean.
- **Rustdoc:** `cargo doc -p deve-ledger --document-private-items` gives 2 warnings, both in unchanged files (`frame.rs:66`, `enrol.rs:65`). The new intra-doc links resolve.
- **The remaining gates,** each run unpiped with `$?` read directly. Outputs are `<scratch>/p2a0-opus-gates.{fmt,ledger,ws,wasm}`.
  - `cargo test --locked -p deve-ledger -- --include-ignored`: exit 0. 108 passed, 0 failed, 0 ignored; `p3_heavy ... ok`.
  - `cargo test --locked --workspace`: exit 0. 517 passed, 0 failed, 4 ignored.
    - **One of the 4 is `deve-ledger`'s `p3_heavy`,** which the `--include-ignored` gate above runs.
    - **The other 3** I did not identify.
  - `cargo build --locked -p deve-model --target wasm32-unknown-unknown`: exit 0.
- **Tests unchanged:** `git diff 40860ac33 --stat -- crates/deve-ledger/tests` is empty.
- **The differential:**
  - **Setup:**
    - `git archive 40860ac33` was extracted twice into the scratchpad, outside the repository. One copy was overlaid with the worktree's `crates/deve-ledger/src`.
    - Both copies got the same wrapper around `judge`. It logs `OpId`, state, level and the change in `past_walks` for every judgment.
    - Each copy was built in its own target directory. I checked the `Compiling deve-ledger (…/diff/old|new/…)` lines.
    - `cargo test -p deve-ledger -- --test-threads=1`, without the ignored `p3_heavy`.
  - **Result, without `p3_heavy`:** old and new both pass 107 tests. Both logs have 57,241 lines, and `cmp` says they are identical.
  - **Result, `p3_heavy` alone:** run with `--ignored` on both. Both logs have 691,107 lines, and `cmp` says they are identical.
  - **Coverage:** the non-heavy log holds all 27 possible states:
    - the 23 recorded rejections: the 11 plain `Rejection` kinds, the 3 `AnchorFault`s and the 9 `Unauthorized` kinds;
    - both `Hold`s;
    - `Parked` and `Admitted`.

    Those 27 states are every `State` the enums in `reject.rs` allow, and I checked each one against the log's counts.

    Its walk deltas are 0, 1 and 2.
- **Negative controls:**
  - **Mutation A** (`in_ledger_past` walks before its lookup): the suite still passes 107/107, but the differential flags 239 judgments. So the suite alone does not pin walk parity, and the differential does.
  - **Mutation B** (an early `BranchViolation`): the suite passes and the differential is identical. That is the coverage gap of SHOULD_FIX 2(a).
  - **The targeted probe** separates mutation B from old and new, and old and new agree.
  - **Build check:** each mutation run showed its own `Compiling deve-ledger (…/mut/…)` line. A first run of mutation B silently reused mutation A's binary, because cargo keys freshness on mtimes; it was discarded and rerun after a `touch`.

**Inferred:**

- That P2a-1 can implement every probe with S1's tables. This comes from S1 §3 and §4, not from code.
- That no order change is reachable outside the suite's inputs. This rests on the read-through, not on the differential.

**Not covered:**

- the release-mode constant-factor cost (not measured);
- a review of the B5 spec's own correctness, as opposed to old-versus-new equivalence;
- the implementer's report.

### Note for the caller

- **The gates log was written twice.** My first gate command wrote to `<scratch>/p2a0-gates.log`. Another writer also uses that file, so its contents are interleaved. Do not cite it. My clean gate outputs are `<scratch>/p2a0-opus-gates.*`.
- **Nothing in the repository was changed.**
  - `cargo` wrote build output to the worktree's `target/`, as the brief allows.
  - Every experiment ran on a scratchpad copy under `<scratch>/diff/`. That holds the logs `old.log`, `new.log`, `heavy-old.log`, `heavy-new.log` and `mut/{a,b}.log`, the probe `zz_review.rs`, and the outputs `zz-*.out`.
  - At the end, the worktree's `git status` was the same as at the start.
- **The main checkout has uncommitted changes I did not make.** It now shows edits to `docs/work/2-p2a.md`, `2-s1.md`, `2-s2.md` and `2.md`, a draft r3. I ran only read-only git commands there (`show`, `archive`, `status`, `diff`), so another session made them.
  - **What they touch in `2-p2a.md`:** the P2a-0 hunk only rewords "Shared", separating D55's stages 7–10 from the two stage-11 checks as the item's own choice. The probe list, the interface rules and P2a-0's acceptance are untouched. The other hunks are P2a-1's.
  - **What they touch in S1 and S2:** the lock probe and journal re-judgments. Nothing about `OpRecord`, `control_levels`, or damage on the judging path.
  - **So none of them changes a finding.** I reviewed against the worktree's copies of these docs, which are at `40860ac33`.
