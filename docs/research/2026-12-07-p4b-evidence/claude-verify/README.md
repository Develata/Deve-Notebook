# Claude's verification of P4b (Codex-authored), before the code review

> Historical record. For current scope and status see [work/2-p4b.md](../../../work/2-p4b.md).

- **Tree:** worktree `Deve-Notebook-p4b`, branch `p4b-identity`, base `5e1786018`, Codex's working tree as delivered.
- **Acceptance:** `acc.sh` ran the spec's ten commands, each on its own; all exit 0 (`summary.txt`). Test counts: step 3 645 passed, 0 failed, 4 ignored (pre-existing manual or release cases); step 4 111/0/0; step 5 210/0/0; step 6 99/0/0, nothing ignored in `apps/deve`. Per-step result lines in `acc-<n>.results.txt`.
- **Mutations** (`mut.py`, `mutations.json`), each restored and checked by SHA-256; the whole source tree's hashes equal those taken before:
  - M1, the genesis rule off in the seam: `round_trip_before_signature_and_ordinary_genesis_settlement`, `process_races_and_interleaved_raw_resend` fail.
  - M2, emptiness ignores `requests`: `empty_includes_claim_parked_rejected_and_author_is_unique` fails.
  - M3, a frameless batch re-planned from `tip`: `frameless_batch_uses_original_grants_and_matching_receipt` fails.
  - M4, no `realpath` check after the open: `moved_or_replaced_ledger_and_failed_parent_fsync` fails.
  - M5, `tip` heads ignore the revocation index: `v1_reference_closure_heads_and_revocation_past` fails.
  - M6, the encoder's form byte `0x02` → `0x03`: `mut.py` named the wrong test target (`settlement` is a module of `store_reference`), so its entry shows exit 101 with no test run. Re-run by hand against `--test store_reference`: `settlement::rules::entry_digest_vectors_and_conflicts` fails; restored by SHA-256.
- **Same-model checks only.** The independent review is the fresh Opus review that follows.
