# Phase 2 P6 ledger and store rows

> Evidence for the revisions below. [P8](2-p8.md) lists remaining checks and measurements on demand (D157).

## Ledger and store negative controls

Each run used `CARGO_BUILD_JOBS=4` and one substitution under
`crates/deve-ledger/src/`. Each selected test failed (exit 101).
The original bytes were restored after each run.

- **`ledger_fixture_outcomes`** — misclassify a recorded dependency rejection.
  In `rules.rs`, replace `State::Rejected(Rejection::DependsOnRejected)` with `State::Rejected(Rejection::WrongParentDag)`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test ledger_fixtures table_order -- --exact`.
  `table_order` failed on `q2` with `left: "new:WrongParentDag"` and `right: "new:DependsOnRejected"`.
  For the S5-1 clause, in the `TextOp::Delete` arm of `ledger.rs` replace
  `pos: *pos,` with `pos: pos.saturating_sub(1),` and run
  `cargo test --locked -p deve-ledger --features store,testkit --test ledger_scenarios s5_1_on_its_cut -- --exact`.
  It failed (exit 101): `e1` left the text at `Some("Xb")`, not `Some("Xa")`.

- **`ledger_empty_payload`** — return InvalidName for a zero-length delete.
  In `check.rs`, replace `Payload::Delete { len: 0, .. } => Err(Error::EmptyOperation)` with `Payload::Delete { len: 0, .. } => Err(Error::InvalidName)`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test encoding_vectors empty_operations -- --exact`.
  `left: Err(InvalidName)`, `right: Err(EmptyOperation)`.

- **`ledger_reserved_child`** — report a reserved child as an invalid name.
  In `check.rs`, replace `return Err(Error::ReservedNode);` with `return Err(Error::InvalidName);`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test encoding_vectors reserved_nodes -- --exact`.
  `left: Err(InvalidName)`, `right: Err(ReservedNode)`.

- **`ledger_upgrade_dependency`** — misclassify a rules regression as a DAG error.
  In `rules.rs`, replace `return Ok(Err(Rejection::RulesVersionRegression));` with `return Ok(Err(Rejection::WrongParentDag));`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test ledger_scenarios upgrade_case -- --exact`.
  `left: Some(Rejected(WrongParentDag))`, `right: Some(Rejected(RulesVersionRegression))`.

- **`ledger_hold_chain`** — attribute a dependent hold to local capacity.
  In `rules.rs`, replace `Some(State::Held(Hold::DependsOnHeld))` with `Some(State::Held(Hold::CapacityExceeded))`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test ledger_holds three_level_case -- --exact`.
  `held ranks above missing` failed with `left: "held(CapacityExceeded)"` and `right: "held(DependsOnHeld)"`.

- **`store_rejected_dependency`** — drop the request distinction from the rejection.
  In `store/settlement.rs`, replace `"DependsOnRejectedRequest".into()` with `"DependsOnRejected".into()`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test store_reference settlement::rules::held_occurrence_with_a_rejected_external_dependency -- --exact`.
  The receipt comparison failed at index 0 with `code: "DependsOnRejected"` on the left and `code: "DependsOnRejectedRequest"` on the right.

- **`store_counter_stop`** — report counter exhaustion as store corruption.
  In `store/commits.rs`, replace `n.checked_add(1).ok_or(StoreError::CounterOverflow)?;` with `n.checked_add(1).ok_or(StoreError::StoreCorrupt("next_commit"))?;`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test store_reference settlement::storage::counter_overflow_stops_the_handle_without_partial_record -- --exact`.
  The `matches!` assertion failed on `Err(StoreError::CounterOverflow)`.

- **`store_open_refusals`** — report schema 1 instead of the found schema.
  In `store/lifecycle.rs`, replace `StoreError::SchemaUnsupported(schema)` with `StoreError::SchemaUnsupported(1)`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test store_reference store_cases::lifecycle::open_refusals_and_create_cleanup -- --exact`.
  The `matches!` assertion failed on `Err(StoreError::SchemaUnsupported(2))`.

- **`store_lower_limit`** — require every limit to decrease before refusing.
  In `store/lifecycle.rs`, replace `.any(|(new, old)| new < old)` with `.all(|(new, old)| new < old)`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test store_reference store_cases::lifecycle::configured_limits_compare_every_component_and_raise_atomically -- --exact`.
  The `matches!` assertion failed on `Err(StoreError::LimitsLowered)`.
  A lexicographic comparison, `.fields() < old.fields()` in place of the
  per-component `any`, also fails the test (exit 101), on the samples that
  lower one limit and raise another.

- **`store_derived_open`** — accept an overlong admission projection.
  In `store/disk.rs`, replace `self[tab].len()? != admitted` with `self[tab].len()? < admitted`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test derived_tables derived_open_refuses_each_long_table -- --exact`.
  `missed long heights`.

- **`ledger_malformed_subcodes`** — blame enrolment for a truncated lease term.
  In `decode.rs`, replace `r.u64(Malformed::LeaseTerm)?` with `r.u64(Malformed::Enrolment)?`.
  Run `cargo test --locked -p deve-ledger --features store,testkit --test encoding_vectors truncated_fixed_width_fields -- --exact`.
  `left: Err(Malformed(Enrolment))`, `right: Err(Malformed(LeaseTerm))`.
  All 41 sub-codes have real inputs. Cutting one byte before the end of
  `branch`, `author`, `intent`, `len`, `new_parent`, `target_author`,
  `target_intent` or `lease_term` reaches that field's read in `decode_body`.
  The other 33 already had exact refusal assertions. The name mapping
  checks the spelling and reverse lookup separately.

## Wire codes and protocol sub-codes

Both wire tables require a row on `ipc` or `cli`. Negative control on the
matrix: with the `CommandNeedsHostSession` key removed from
`ipc_bound_session_command`,
`cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- lint`
exited 1 with

```text
obligations[3] [uncovered_obligation]: CommandNeedsHostSession from docs/work/2-p6-wire.md#Errors has no covering row on cli or ipc surface
```

Negative controls for the array form of `surface`, run on the tool with
`cargo test --locked --manifest-path tools/acceptance/Cargo.toml`: with `any`
changed to `all`, the either-surface test failed on an
`uncovered_obligation` naming `cli or ipc` (`left: Some(1)`,
`right: Some(0)`); with the named surfaces ignored, a test that expects a
finding got `findings: []` (`left: Some(0)`, `right: Some(1)`).

A code reached only by an injected fault counts when the host's own code
carries it to a client. The rows that rely on one:

| Row | Codes | What is injected |
|---|---|---|
| `ipc_command_signing_retry` | `ClockUnavailable`, `SignRefused`, `DeviceKeyUnavailable` | the host's clock and signer |
| `ipc_counter_overflow_stop` | `CounterOverflow` | the store's commit counter |
| `ipc_next_base_corrupt_page` | `StoreCorrupt` | a damaged page |
| `cli_start_refused` | `SchemaUnsupported` | the store's schema version |
| `ipc_edit_builder_defect` | `BuilderDefect` | a failing diff check |

Every other key added here has a real input or a real operation behind it,
among them a missing device key at start, `DerivedMissing` (the checked-in
store from before P5) and `EndpointRefused:Io` (a parent without search
permission), which need no fault.

**Obligation of the part that builds `ipc_edit_builder_defect`:** the test
host needs a `testkit` seam that reaches its engine. Today the diff check
fails only through `BAD_LENGTH`, a `cfg(test)` thread-local of `deve-core`,
which another crate's test cannot set on an engine that runs on its own
thread. Move it into the `testkit` diff limits (`Engine::with_diff_limits`),
off by default, so it travels with the engine. The product build has no
`testkit` (`check-product-features.sh`).

The protocol sub-codes of `AssemblyBroken`, `CursorInvalid`,
`EndpointRefused` and `BindNotAllowed` (23) are each named in the outcome
of an `ipc` or `cli` row, and `MethodNotFound` is named both for an
ordinary call and for assembled bytes. Lint checks families only.

`ledger_fixture_outcomes` also binds `s5_1_on_its_cut`: the clause it cites
asks for the S5-1 replay assertion, which no row bound.

**Obligation of the part that builds `ipc_command_signing_retry`:** the clock
fault is the test host's `clock: null`. The signer has no seam there yet. The
product's device key signs or does not start, so the test host must give
`Engine::new` a `DeviceSigner` that fails on request, for `SignRefused` and for
`DeviceKeyUnavailable`. It belongs to the test host alone and is in no product
build.

## Reviews

Each family reviewed what the other wrote.

| Round | Over | Verdict |
| --- | --- | --- |
| Opus, fresh | the tool change, the ledger tests, the `required` rows, Codex's row analysis | No blocker. One should-fix, the signer seam, recorded above. Two unneeded `features` lines dropped |
| Codex (`gpt-6.3-astra`, max) | the row texts, this record | BLOCK, 3: one error class for distinct decoding failures, a narrowed recovery promise, a real input of `EndpointRefused:Io` left to injection. All fixed, with 5 should-fixes |
| Codex, narrow | those fixes | PASS. 2 should-fixes, both fixed: mixed limit samples, and preconditions of three session rows |
