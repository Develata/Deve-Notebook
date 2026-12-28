# P2e implementation: Opus review (2026-12-06)

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

A fresh Opus subagent reviewed Codex's implementation of P2e (tree `d4f15d12a`, committed as `456d53bcb` on `p2e-settlement`) with the `codex-reviewer` charter and a neutral evidence bundle: the spec, the diff against `4f71af030`, and Claude's run of the ten acceptance commands. It had no author verdict. Its review follows verbatim.

---

## P2e candidate review (Opus, independent, adversarial)

**Artifact:** tree `d4f15d12a3b70702248a9fc6e9f3c46887ee4a72` (snapshot), diff against `4f71af030`, all under `crates/deve-ledger/`.
**Contract:** `docs/work/2-p2e.md` r3, with S1/S2 and their D52 errata, D50–D55, `2-p2a.md`.

## Verdict

**PASS / no blocker.**

I found no defect in the settlement path, the judgment, the record writer, `claim_ops`, commit numbers or the reads that breaks the contract. The findings below are about missing evidence, one negative control that no named test catches, and smaller test gaps.

## Findings

### 1. SHOULD_FIX: no implementation record, negative controls or "choose and report" items

- **Where:** the diff changes only `crates/`. `docs/work/2-p2e.md` ends at "Changes in r3". `docs/work/2.md` is unchanged.
- **What is missing:** the spec asks for these, and none of them is in the artifact:
  - "Negative controls … Each is recorded, with the test that fails, in the implementation record";
  - "The budget and the rebuild are the implementer's to choose and report" (in-memory state);
  - "This file's implementation record: commits, gates, negative controls and reviews".
- **Why it matters:** nothing shows that any control was run. For each group A–E, "at least one mutation that it catches" is so far only my static reading (finding 2 is a case where that reading finds a gap). The in-memory choice also goes unstated:
  - text replicas are transaction-local: `Engine.docs` is a fresh `HashMap` per `Engine`, so there is no clone and no budget;
  - the tree is replayed in full from `dag_log` after any successful `apply` in a failed trial (`settlement.rs:134-137`). That costs O(tree log) for each rejected or waiting request that touches the tree. P2d needs this stated so it can measure it.
- **Smallest repair:** before acceptance, write the implementation record. List each control as mutation, test that fails and observed output. Report the in-memory strategy: text replicas transaction-local with no budget, and the tree's full replay with its trigger.

### 2. NEEDS_VERIFICATION: no named test catches "run the lookup after the trial"

- **Where:** `settlement.rs:82-102` runs the lookup before the trial, which is correct. The concern is the negative-control list, "run the lookup after the trial".
- **How the mutant would escape:** with the lookup moved after the trial, rows 4a and 4b would still drop the engine and `abort()` (`settlement.rs:96-100`), so nothing reaches disk. The only symptom is in memory: the abort path does not put back `self.tree` or `self.held`, so a trial that applied a tree op, or created a hold, leaks.
- **What the named row-4a and row-4b resends actually do:**

  | Resend | Why it leaks nothing |
  |---|---|
  | revocation case, `[c0]` | `Duplicate`, no `apply` |
  | E1/E4, E2/E3, the resigned `g1` | `Duplicate` or `CopyRefused` |
  | the 45,000-copy resend | all `Duplicate` |
  | `rejected_dependency…`, `[e]` under its rejected ID | a text op, and text replicas are transaction-local |
  | indeterminate commit, `[g1]` | `Duplicate` |

  None applies a tree op or creates a hold, so no named test fails under the mutant. The proptest (`random.rs`) may catch it, through a resend of a rejected entry that contains `m1` or `tm` to the same key, compared before the reopen. That is probabilistic and not demonstrated.
- **Impact:** a regression that moves the lookup would pass the named suite, and would also cost a full trial on every resend.
- **Smallest repair:** add a named case and compare it before the reopen (`settle_live`):
  - settle `[M, bad]` under key K, with `M` a creating move: rejected;
  - resend `[M, bad]` under K (row 4a), and the same frames under K with another digest (row 4b);
  - then `batch_live(&[&M])` must answer `New(Admitted)`.

  A held variant, `[big]` under small limits resent to its rejected key and then a small insert, covers `held` too. Record it as the control for this mutation.

### 3. NICE_TO_HAVE: a P2a code path was changed without being recorded (`Text::apply`)

- **Where:** `engine.rs:393-407` and `engine.rs:166-167`.
- **What changed:** before, when a configured component would fill, the kernel judged validity on a **clone** and left the replica untouched. Now the event is applied **in place** and the replica is then dropped with `self.docs.remove(&doc)`.
- **Why it is equivalent:** I checked the cases.
  - `docs` is per-`Engine`, so the dropped replica is never written back.
  - Every later op of that document in the same transaction stops at `self.held.contains(&doc)` (line 156) before any replica is loaded.
  - On a failed `apply`, both versions return the same `Err`.
  - `load_text`'s replay maps either result to `StoreCorrupt`.
  - `raise` runs in a new `Engine`.
- **Why it matters:** this is a hot path under the 768 MB target, outside P2e's stated scope, and it depends on two invariants that hold now but are not written down: `docs` is per-transaction, and the `held` check comes before the replica.
- **Smallest repair:** record the change and its reason (a clone avoided) in the implementation record. Add a line to the comment at 399-401 saying that the `held` check at line 156 is what makes discarding the replica safe.

### 4. NICE_TO_HAVE: the proptest does not assert which rows it reached

- **Where:** `random.rs:47-59`.
- **What it does:** it forces one rejection (restore path) and one claim at the start. The spec requires "so rows 4a and 4b and claims recur".
- **What is not checked:** nothing counts the outcomes. A pool of 18 frames, 4 to 6 of them always bad, drawn 1–7 at a time, makes multi-frame commits rare. I cannot tell from the code how often a committed multi-frame trial, a row-4b conflict against a claim, or a re-judged claim that then commits occurs over the 24 fixed cases.
- **Smallest repair:** tally the answers per run, and assert that over the fixed seed each of committed, rejected, waiting, 4a, 4b and `RepositoryMismatch` occurs at least once.

### 5. NICE_TO_HAVE: test D, item 4 uses a settlement where the spec names a delivery

- **Where:** `isolation.rs:105`.
- **What the spec says:** "The next delivery and every query see only committed state".
- **What the test does:** after the rejected `[x, bad]`, the next write is `settle_live([x])`, not a delivery. A leak would probably show either way through the shared engine.
- **Smallest repair:** add `check.batch_live(&[&x_frame], None)` (expect `New(Admitted)`, and `P` admitted), or replace the settlement with it.

### 6. NICE_TO_HAVE: smaller test gaps

- **The page read past the last page:**
  - `NoSuchPage` is checked only for section 3 (`settlement/mod.rs:291-296`).
  - Pages beyond the end of section 1 or 2 are never asked for, nor section 1 page 0 of a rejected record.
  - `Section::page_len` is correct by inspection (`codec.rs`, `checked_sub` and `remaining != 0`).
- **`RequestConflict` after a claim** uses `[P]` against `[Q]` (`rules.rs:292-295`), not the E-vectors. That is acceptable, since E1–E4 commit on an empty store and cannot easily be claims.
- **A cfg-gated variant in a public enum:** `StoreError::InjectedSettlementFault` exists only under `cfg(feature = "testkit")`, in an enum that is not `#[non_exhaustive]`. Feature unification would change the enum's shape for an exhaustive `match` downstream. Gate 9 keeps `testkit` out of the normal graph, so there is no impact today.

## What I verified, and how

### redb 5.0.0 semantics

Read from `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/redb-5.0.0/src/transactions.rs`.

- **`ephemeral_savepoint`** (1219-1238) refuses with `InvalidSavepoint` if the transaction is dirty. Opening any table sets dirty (`set_dirty`, 646-652, called from `open_table`, 700-720).
  - In the candidate, the savepoint is taken at `settlement.rs:73`, before `Engine::new` opens the 17 tables, the `requests` lookup included. This is correct.
  - Tracking of allocations stays on because a savepoint exists (651), so the restore can free the trial's pages.
- **A table cannot be opened twice:** `inner_open` returns `TableAlreadyOpen` (663-666). The writer takes the trial's `WriteRows` (`settlement.rs:112-118`), and re-opens only after `drop(engine)` and the restore (`settlement.rs:124-133`). This is correct.
- **`restore_savepoint`** takes `&mut self`, so no table handle can be alive. It restores the root the savepoint captured (`get_data_root()` at creation, which is the committed root) and frees the transaction's tracked allocations. It poisons the transaction on a failure midway (1255-1306).
  - In the candidate, any error is returned with `?` and the handle is stopped (`settlement.rs:58-61`). `commit` is never called after a restore error, as S1 §5 requires.
- **`commit`'s own doc (1644-1658):** after a non-poison error, "may already have become durable, so they must not be assumed rolled back".
  - In the candidate, the error is mapped to `StoreError::Commit` and the handle stopped. `retained_delivery_bytes` is updated only after `Ok` (165). This matches step 8.
- **Dropping an uncommitted `WriteTransaction`** aborts it (`Drop`, 2636+). Every error path before the commit therefore leaves nothing.

### The request transaction against "The request transaction"

- **Order:** stopped check, then `repo`, then empty (`settlement.rs:50-56`), all with no transaction. Then the savepoint, then the lookup:
  - a terminal record with the same digest is row 4a;
  - a record of another digest, terminal or claim, is row 4b;
  - a claim of the same digest goes on.
- **Committed:** the record is written with the trial's handles, then `finish_settlement`. `Commit::write` takes no number when it admitted nothing (`commits.rs:78-80`). One transaction.
- **Rejected or waiting:** drop the engine, restore, reopen, put the memory back, write the record, and for `rejected` write `rejected_seen` after the restore.
- **Memory put back:**
  - the tree is replayed when any `apply` succeeded (`engine.rs:148-154`, `TrialEffects.tree_applied`), so a move that changes nothing visible counts too;
  - the trial's new holds are removed from `held`; `held` is inserted only at `engine.rs:171`, and only for a document not already held;
  - `retained_delivery_bytes` is unchanged;
  - text replicas are per-transaction.
- **Atomicity of a failed tree `apply`:** `MoveTree::apply` checks everything before it mutates (`deve-crdt/src/tree/moveop.rs:696-713`). So "rebuild only after a successful apply" is sound.
- **Fault points:** `RequestsInsert` sits inside `write_record`, after the old claim and its pages are removed and before the insert. `BeforeRestore` and `AfterRestore` bracket the restore. `BeforeCommit` and `AfterCommit` bracket the commit. Each stops the handle.

### The judgment against "Judging the entry"

- **OpIds:** every frame that passes framing gets `op_id(body)`, including those refused at decode or binding. `deliver_framed` returns `Some(id)` after the decode, and `Trial::run` falls back to `op_id(frame.body)`. `decode_body` computes `op_id(body)` itself (`decode.rs:99`).
- **Flags** come from the `Response`.
- **Row 7, in order:** I checked each occurrence's conditions 1, 2 and 3.
  - Final states are re-read for every pending op, once per distinct `OpId`.
  - Condition 3 follows D51: outside the request, in this key's `rejected_seen`, not in `ops`, and in no claim of this creating key (`requests::claimed`, a prefix scan on `creating key ‖ OpId`).
  - The first hold comes next, then waiting if any op is parked, then committed.
- **The missing list:** the dependencies of each parked request op that are outside the request and not admitted, with no duplicates, sorted, and returned whole.
- **Equal to the model:** the store's and the model's judgments match line for line.
- **The `check_binding` refactor:** `check_binding` returns only `WrongRepository` and `Malformed::Grantee` (`check.rs:142-150`), neither of them copy-refused (`error.rs:54-59`). Delivery's answers are unchanged.

### The record writer, `claim_ops` and the rebuild

- **`write_record`** keeps the spec's order (`requests.rs:237-281`):
  1. read the old claim and remove its `claim_ops` rows, from its section-3 pages;
  2. delete all the key's pages;
  3. write the value and pages;
  4. add the new claim's rows.
- **The rebuild:** `claim_ops` is in `DERIVED`, so it is dropped, and `rebuild_claims` rebuilds it from the claims' section-3 pages. Order and page lengths are validated, and anything else is `StoreCorrupt`.
- **`open`** refuses a store without `claim_ops` through `ReadRows::read`'s `TableDoesNotExist` mapping. `Tab::ClaimOps` is appended last, so no existing index moves.

### The codec and stored bytes

- **`encode` is untouched** by the diff.
- **The decode refactor reads the same fields in the same order** (`read_header`).
- **The fingerprint offset cannot underflow** once the header parses.
- **Page checks are equivalent:** `page_len` matches the old `units * width`.
- **P2a's codec and fixture-row tests** pass in gate 8.

### The reads

- **The status query:** one `get` on `requests`, then at most section 1's page 0 and section 2's page 0 when the detail is at most 64 KiB.
- **The page read:** answers in the order unknown, conflict, waiting, `ReceiptChanged`, no such page. Section 3 is never served, and it reads one `get`.
- **The `testkit` counter** counts each `chunk()` call and each range step on `request_chunks`.

### The tests

- **The model is independent.** `model.rs` uses only `Ledger`, `codec::encode` (allowed by the spec), the test-side digest encoder and P2a's test helpers. It never calls `settle_signed_entry` or any of the store's settlement internals.
- **The `persistent/mod.rs` refactor moves `Pair::compare` and `compare_derived` into free functions** with the same assertions. `Pair` passes an empty `received` map, which gives the old `push(0)`. No assertion was dropped.
- **Fixture semantics I checked:**
  - `c0` is a creating move signed by `D1` under `g1`;
  - `rv1` is a root-signed `Revocation` of `g1`;
  - so the revocation case is what the spec asks for.
- **The held case in `held_occurrence_with_a_rejected_external_dependency`:** `q` is held, by stage 7, because of its held parent. So it really tests "`DependsOnRejectedRequest` for an op that is also held".
- **The mutations I expect the named tests to catch** (static reading, not run):

  | Mutation | Test that catches it |
  |---|---|
  | skip the restore | `settle_live`'s ledger-table equality |
  | skip putting memory back | isolation tests 1–3 |
  | put the tree back only after a visible change | isolation test 2, through `DuplicateEvent`, then `StoreCorrupt` and a panic |
  | drop the D51 check | the `live_claim…` assertion |
  | leave the old pages or `claim_ops` rows | `two_claim_pages…` |
  | delete the pages before reading the claim | `StoreCorrupt` |
  | overwrite `rejected_seen` | the `rejected_dependency…` row assertion |
  | take a flag from the final state | the `flags…` test |
  | commit in two transactions | the `RequestsInsert` fault test |
  | take a number for a commit that admits nothing | the counters assertions in `commits.rs` |
  | leave `claim_ops` out of the rebuild | the rebuild assertion |
  | reset `received` | the mixed-clock assertions through `op_row` |
  | read the whole record or list the pages | the chunk counter |

  The one exception is finding 2.

### Gates

`gates/summary.txt` records all ten acceptance commands with `exit=0`. In gate 8, `store_reference` ran 91 tests, all passed, including every `settlement::` test and the proptest. I read these logs and did not re-run them.

## What I did not cover

- **I ran no builds, tests or mutations myself.** Every negative-control claim above is a static reading.
- **I did not re-derive E1–E4,** beyond reading the test that checks the test-side encoder against `vectors.json`.
- **I did not audit P2a code the diff does not touch** (`commits.rs`, `probes.rs`, `rules.rs`, `reads.rs`) beyond what settlement calls.
- **Performance and memory were not measured,** P2d's scope: the tree replay per failed request, and the 45,000-frame trial.
- **The S2 §1.11 tests outside P2e's "P5, settlement" subset.** I did not check them.
