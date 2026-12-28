# Phase 1b B5: Op v1 encoding, signing and validation, implementation

> Phase record. See [Op v1](../adr/0025-op-v1.md) for the frozen rules.

- **Spec:** [1b-b5.md](1b-b5.md) r9, signed off by the owner on 2026-11-24 (D35).
- **Phase:** roadmap Phase 1b, B5. Rules v1 only.
- **Way of working.** As in B3 ([1b-b3.md](1b-b3.md)):
  - Writers own disjoint files on their own branches.
  - Claude reruns the gates and reads the diff.
  - A `codex-reviewer` pass comes before anything merges to `main`.
  - An agent's report is not acceptance.

## Status

| Item | State |
|---|---|
| L0 | **done** (`d4a8c6445`). 18 ops of every payload kind and G-1, encoded independently. Every cross-check agrees with the reviewers' values ([record](../research/2026-11-24-b5-vectors/README.md)). |
| L1 | **done on `work/1b-b5-integration`**, awaiting L4's review because it touches `deve-crdt`. The gates pass: fmt, clippy, 234 tests with 0 failures and 1 ignored, and the wasm build. The pinned history counts are unchanged, and the ignored release tree bound passes in 94 s. |
| L0.5 | **done on `work/1b-b5-integration`.** The `deve-ledger` skeleton (sha2 0.10 and ed25519-dalek 2.2, with their memory notes) and the 75 frozen fixture rows in `crates/deve-ledger/tests/common/fixtures.rs`, generated from the §F list. It pins `rcpt`'s lone `0x13` tag, the simulated rules-2 and rules-0 headers, and the intent numbering. The shape tests pass, with counts matching the reviewers' independent tally (36 admitted, 6 parked, 2 unsupported, 6 unrecorded). The gates pass: 238 tests with 0 failures. |
| L2 | **done on `work/1b-b5-integration`** (`0a57d5ca0`..`8166c3835`, written by an Opus writer and checked by Claude). <ul><li>**The codec:** stages 1–4 and 6, hashing, strict Ed25519, and the enrolment request.</li><li>**Vectors:** every entry of L0's `vectors.json` is reproduced byte for byte.</li><li>**Fixtures:** all 75 rows give their expected stage 1–4 results.</li><li>**Properties:** P1 over 2,048 ops; P2 over random mutations plus an exhaustive single-mutation sweep of the 75 rows (more than 100,000 mutants); P4.</li><li>**Ed25519 vectors:** the 12 Taming vectors are vendored under Apache-2.0, and only case 3 is accepted, matching the reviewers.</li><li>**Gates, rerun by Claude:** 299 tests with 0 failures; fmt, clippy and wasm pass.</li><li>**Measured memory** (macOS arm64, release; see the table below).</li></ul> |
| L3 | **done on `work/1b-b5-integration`** (`5487cb710`..`bc6ec16d0`, written by an Opus writer and checked by Claude). <ul><li>**The in-memory `Ledger`:** stages 5–12, the fixpoint with a reverse dependency index, holds through the kernel's seam, raising limits, upgrades, and the descriptor pin.</li><li>**Fixtures:** all 75 rows reach their expected outcome and `recorded` flag in 66 orders. Every response is exact, including forged-first copies, resends and second signatures.</li><li>**Scenarios:** holds, the boundary, the two-document hold, the upgrade, S5-1 (`Xa`), refusals, retention, and double errors.</li><li>**Default build:** only rules 1, and other versions are refused with `NoDecoder`. Simulated versions exist only under `testkit` (`upgrade_simulated`), after Claude's review.</li><li>**Gates, rerun by Claude:** 319 tests with 0 failures, and the default-build clippy is clean.</li></ul> |
| L3.5 | **done on `work/1b-b5-integration`** (`b064e7c6c`, `229c81e7c`). A second Opus writer built P3 against an independent oracle, from the spec and the ledger's public API only. <ul><li>**Oracle:** its own stage-7 classification and from-scratch fixpoint, its own stages 8–10, and stage 11 through its own `deve-crdt` replicas.</li><li>**P3:** compares exact responses and whole snapshots after every delivery: 37,456 deliveries in about 5 s, plus an ignored heavy run of 562,490 deliveries that passes.</li><li>**Fixtures:** the oracle reproduces all 75 frozen rows.</li><li>**Mutations:** 24 of the 26 applicable ones are caught by P3. The two it misses need a hold and are caught by L3's hold tests.</li><li>**Open:** the order of anchor faults when several apply is untested, and the spec lists them without saying which wins. It is a candidate clarification, taking list order.</li><li>**Gates, rerun by Claude:** 325 tests with 0 failures and 2 ignored.</li></ul> |
| L4 | **done; landed on `main` at `29752e7a7`.** Three delta reviews passed the production path, and their remaining items are fixed. The last two, in the L0 script, were verified by Claude against the reviewer's counterexamples ([record](../research/2026-11-24-b5-l4-codex-review.md)). Gates on `main`: 331 tests with 0 failures and 2 ignored. **Earlier rounds:** The first ([`b1658f846`]) passed the production path and left the `testkit` boundary of `snapshot()`, the frozen intent numbers, kinds by ID, and `Sync`. All are fixed in `82343b286`. The second passed the production path again, and left the reproduction of L0 against the D35 spec and asserts on the three restored `OpId`s. Both are fixed next. Known limit: the `testkit` walk counter uses `AtomicU64`, so `testkit` needs a target with 64-bit atomics; every target the project builds has them. **History of the first round:** The GPT-6.2 review was not ready, on 1 blocker ([record](../research/2026-11-24-b5-l4-codex-review.md)). It recomputed every field of `vectors.json` independently, and all of them agreed. It found no consensus defect. <ul><li>**Blocker fixed** (`55f5ea084`): the simulated-grammar decoder and its re-export exist only under `testkit`. A default-build probe crate confirms that every test seam is absent.</li><li>**Should-fix items fixed:**<ul><li>an invalid root key is refused in `Ledger::new`, after the pin check, as `InvalidRootKey` (`7dc0d7707`);</li><li>`text`, `text_replica` and `tree` are `testkit` diagnostics covering every branch, not branch views (`ccbbe23cf`);</li><li>`ledger_past` is built lazily, so a chain of grants is Θ(n), and finished ops leave the reverse index (`381327009`);</li><li>the exact 1 MiB body goes through `Ledger::deliver`, admitted, and one more byte is unrecorded `Malformed{size}` (`2947d2cb9`);</li><li>the generators derive node kinds, and the creation predicates match any kind (`65961267e`);</li><li>the anchor fault order is settled by D36, with fixture `AN6` (`f79561381`).</li></ul></li><li>**Hold-mutation receipts,** run by Claude on the merged code: keeping holds after a raise (M12) fails 4 tests in `ledger_holds.rs`, and not re-running held ops (M13b) fails 3. P3, which has no holds, is supplemented by those tests.</li><li>**Gates after the merge** (`1ff1a5a12`): fmt, clippy (also the default `deve-ledger` lib), 329 tests passed with 0 failed and 2 ignored, and wasm.</li></ul> |

## Items

| Item | Owner | Content | Done when |
|---|---|---|---|
| L0 vectors | Claude | An independent script (Python, `cryptography`, run with `uv`) reads the fixture table of the signed-off spec §F and encodes from it, never from the model or Rust. It covers: <ul><li>G-1's request and grant `g4`;</li><li>at least one op of every payload kind (`Insert`, `Delete`, `Move` with `New` and with `Existing`, `Undo`, `Revert`, `Anchor`, `Grant`, `Revocation`), with their dependency closure;</li><li>the 1 MiB `t0` variant.</li></ul>For each it gives the body, `OpId`, signature, `RepoId` and digest. The output is a vector file with its script and a research record. | Committed *before* the `deve-ledger` branch exists (ADR 0024, D35). It agrees with the reviewers' independent numbers: the G-1 digest `8d736e5c…`, `g4`'s `OpId` `aa826e2d…`, and the 1 MiB `t0`'s `OpId` `b7e5fee1…`. On a disagreement, stop and find the misreading; never tune the script to match. |
| L0.5 frozen fixtures | Claude | The 75 §F rows become Rust data (`crates/deve-ledger/tests/common/fixtures.rs`), generated from the same list that produced §F, with every field and expected outcome. It pins what the spec leaves open: `rcpt`'s bytes after tag `0x13`, and the simulated rules-2 ops. The crate skeleton (`Cargo.toml`, an empty `lib.rs`) is created here. | Writers do not edit expected outcomes. Changes go through Claude. |
| L1 model types and kernel seam | Claude | **`deve-model`:** <ul><li>`RepoId`, `BranchId` (`MAIN`), `SignerKey`, `ActorId::ROOT`;</li><li>`NodeKind` and `NodeRef::New(NodeKind)`;</li><li>the envelope, payload, grant and revocation types;</li><li>the `id.rs` doc comment (G2).</li></ul>**`deve-crdt`:** <ul><li>the kernel ignores `NodeKind`;</li><li>every fixture is updated mechanically, and the exhaustive and property tests derive `NodeKind` rather than enumerating it;</li><li>the test-only capacity limit becomes reachable from `deve-ledger`'s tests, through `cfg(any(test, feature = "testkit"))` and a `set_capacity_limit` on `EgWalkerText` under `testkit`. There is no change to the default build.</li></ul> | The gates pass with no change to any expected output, and the history counts are identical: 1,189,464 text histories, and the tree shards. The ignored release tree bound runs once. The wasm build of `deve-model` passes. |
| L2 codec | writer | A new crate, `deve-ledger`: <ul><li>canonical encode and decode (§A.1–§A.6), with the decoder obligations and the stage 1–3 errors in the spec's order;</li><li>`OpId`, `RepoId` and the domain tags (§A.4);</li><li>strict Ed25519 (§A.5);</li><li>the enrolment request and its digest (§B.5).</li></ul> | P1, P2 and P4 pass. Every encoding and signature vector of §F passes. L0's file is reproduced byte for byte. The Ed25519 test vectors are vendored only after a licence check at their pinned commit. |
| L3 validation | writer | An in-memory ledger: <ul><li>stages 4–12, with the five outcomes and per-delivery responses (§A.7);</li><li>the fixpoint rule, holds and limit raising;</li><li>branch visibility, document existence, anchors and authorization (§B.3, §B.4);</li><li>stages 11 and 12 through `deve-crdt`'s replicas, with holds tested through the kernel's own limit seam, never a re-implemented limit.</li></ul> | Every L0.5 fixture row passes, as do the holds, boundary and upgrade scenarios. |
| L3.5 P3 oracle | a second writer, not L3's | P3: generated histories over every delivery order, checked after every delivery against an oracle written from the spec. The oracle uses no ledger internals and has its own dependency classification and fixpoint. | Every mutation in the [fixture model record](../research/2026-11-24-b5-fixture-model.md) that applies to the Rust ledger is injected and caught. A mutation that passes is a P3 gap. |
| L4 gates and review | Claude | The AGENTS.md gates, the wasm build, and a cross-model review of L0.5–L3.5, including the `deve-crdt` seam. The reviewer recomputes L0's vector file independently. | The review passes, or its findings are fixed and checked by a delta review |

**Acceptance commands** (every item, on its branch and again on `main`):

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked -p deve-model --target wasm32-unknown-unknown
```

**Docs each item updates:**

- this file's status;
- [1b.md](1b.md)'s B5 row;
- research records for L0 and the L4 review;
- architecture §5 when `deve-ledger` first appears in the workspace.

## Dependencies (the spec's crate plan; report §5)

- **`sha2` 0.10.** SHA-256 for `OpId`, `RepoId` and the digest. No heap; a few KiB of code.
- **`ed25519-dalek` 2.2,** without `legacy_compatibility`. Strict verification and signing from a 32-byte seed. curve25519-dalek's precomputed basepoint table is static, in the binary, on the order of tens of KiB. Verification runs on the stack, with no heap at rest. L2 measures and records both.
- **Measured in L2.** Size figures are code plus constant sections, macOS arm64, release.

  | Build | Added size |
  |---|---|
  | `sha2` | +8 KB |
  | `sha2` and verification (a replica) | +48 KB |
  | `sha2`, signing and verification (tools) | +88 KB |

  - **No heap allocation at rest:** none on first use, and none on a successful verify or sign.
  - **A failed verify** allocates one boxed error source, freed at once.
  - **The wrapper** adds one transient buffer of `21 + body` bytes per call.
- **`thiserror`.** Already a workspace dependency.
- **`serde_json`, dev only:** it reads L0's vector file and the vendored Ed25519 vectors. It is already a workspace dependency of the B1 bench.
- **Dev only:** `proptest`, already present.

## Boundaries

- No change to the kernel's behaviour. `deve-crdt` sees `NodeKind` only as a field it ignores.
- No persistence. redb and the storage prototype are B6.
- The throwaway fixture model is not ported. L3's tests are written from the spec, and P3 is the binding test (D34).
