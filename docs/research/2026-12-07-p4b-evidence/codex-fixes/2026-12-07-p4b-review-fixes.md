# Handoff: P4b review fixes (Deve-Notebook)

> Historical record. For current scope and status see [work/2-p4b.md](../../../work/2-p4b.md).

## Goal

Fix the confirmed findings of the independent code review of P4b, in one run. P4b is built (`docs/work/2-p4b.md` r4); the review found no blocker. The findings below were checked against the code by Claude; each is real.

## Context

- **Working directory:** the worktree `/Users/develata/gitclone/Deve-Notebook-p4b`, branch `p4b-identity`, at `4329f3986`: your P4b commit `6b5eff949` with `main` (`ab5c8011a`, which now holds P2b's `reach_*` tables) merged in. The tree is clean.
- **Read:** `docs/work/2-p4b.md` (the contract; "Tests", "Negative controls", "Boundaries", "Codes"); `docs/work/2-p2b.md` for the `reach_*` tables and how a store without them is refused; the P4b code under `apps/deve/src/` and `crates/deve-ledger/src/store/identity.rs`.

## What to fix

1. **The emptiness read's `ops` table is untested.** Deleting `Tab::Ops` from `Store::identity_empty`'s list (`store/identity.rs`) leaves every test passing. Add a test with a ledger that holds only admitted ops and no request record or claim, built through the synced-delivery path (`Store::deliver` or whatever P2a/P2e expose for peer delivery), with an admitted genesis grant in it. Assert: `identity_empty()` is false; `init` in create mode without a record on that store gives `InitLedgerNotEmpty` with zero signatures and zero sends; a raw resend through the seam of an entry holding a (different) genesis grant gives `InitLedgerNotEmpty`, nothing settled. Confirm the mutation (drop `Tab::Ops`) now fails that test, and restore.
2. **The spec's test "a store created before P2b's tables exist, once P2b lands: refused, untouched (with P2b)" is now due.** Add it: a store without P2b's tables (build it the way P2b's own tests do) given to `init` (with and without a record, as applicable) and to adopt mode: refused as P2b specifies, and the store's files byte-equal before and after (allow only what S1 §1's erratum allows an open to rewrite, and say which).
3. **The card is presented even when the request already has a terminal refusal or `RequestConflict`** (`init.rs`, around the status match before the presenter). Read the status first; on a terminal refusal or `RequestConflict`, refuse without calling the presenter. The presenter rule stays: called before the first send on every run until the grant commits. Extend the presenter test to assert no call in these two cases.
4. **`Waiting` after the full check is reported as `InitRecordCorrupt`** (`init.rs`). The record is not corrupt. Report it as `InitError::Settlement` carrying the waiting answer (the variant's doc already names "unexpectedly waits"), and test it.
5. **The atomic revoke signs every revocation before the size check** (`entries.rs`, `RevocationTooLarge`). Measure first, as the batch path does, and sign only when it fits; keep the error and its "nothing sent" guarantee, and assert zero signatures in the existing oversize test.
6. **`DeviceKey::open` skips the path checks `open_or_create` makes** (`device.rs`). Apply the same path validation, so a bad path or a link gives the same error kinds as `open_or_create`; add a test for a symlinked key directory.
7. **Untested mismatch branches in batches** (`entries/batch.rs`): `ActionRecord::check` (a record of another `repo`, instance or creating key) and `batch.start != tail`. Add a test per branch asserting `JournalCorrupt` and zero sends.
8. **`docs/guide/identity-recovery.md` is in Chinese;** every current doc of the rebuild is in English. Rewrite it in English, same content and structure, no new claims. Plain, short sentences.

## Constraints

- Change only the P4b files (`apps/deve/src/**`, `crates/deve-ledger/src/store/identity.rs`, P4b's tests, `docs/guide/identity-recovery.md`). Nothing else in `store/`, no other crate's source, no spec or S2 text.
- No change to stored, signed, wire or hash bytes; no new dependency; `Cargo.lock` unchanged.
- Do not weaken or delete any test.
- Public test seeds only. Never `cargo clean`. Do not run other AI agents or CLIs.
- Edit the working tree only: no commit, push, tag, branch, merge or stash.
- **Stop rule:** stop and report a question on any choice that changes bytes or a spec rule; choose and report inside tests, in-memory state and module layout.

## Acceptance

From the worktree, each on its own, paste real output with exit codes and test counts:

```bash
cargo fmt --all --check
```

```bash
cargo clippy --locked --workspace --all-targets -- -D warnings
```

```bash
cargo test --locked -p deve -- --include-ignored
```

```bash
cargo test --locked -p deve-ledger --features store,testkit -- --include-ignored
```

Plus, for items 1, 3, 5 and 7, a mutation per item that the new test catches (the command, the failing test, the source restored and checked by SHA-256).

## Report back

Per item: what changed (file:line), the test added, its mutation and result. Then the acceptance output, your choices, and anything left undone.
