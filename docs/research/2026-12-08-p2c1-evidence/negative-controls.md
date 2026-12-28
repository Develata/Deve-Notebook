# P2c-1 negative controls on `b31e8d9ec`

> Historical record. For current scope and status see [work/2-s1.md](../../work/2-s1.md).

Each a temporary product edit, the tests run, the file restored with its SHA-256 checked.

## D text: load_text through the ordinary apply

- file `crates/deve-ledger/src/store/engine.rs`; SHA-256 before `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, after `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay`: exit 101, compile error False; failed: `trusted_corrupt_revert_outside_past`, `trusted_corrupt_missing_r_row`, `trusted_site_read`, `trusted_site_judge`, `cold_load_1k`, `cold_load_10k`
  - crates/deve-ledger/tests/cold_replay/corruption.rs:173:9: assertion `left == right` failed
  - crates/deve-ledger/tests/cold_replay/corruption.rs:24:9: read 1: expected StoreCorrupt("reach_R_op"), got Ok(Some("x"))
  - crates/deve-ledger/tests/cold_replay/mod.rs:64:5: assertion `left == right` failed: ordinary kernel replay
  - crates/deve-ledger/tests/cold_replay/mod.rs:64:5: assertion `left == right` failed: ordinary kernel replay
- `cargo test --locked -p deve-ledger --features store,testkit --lib group_f_1k`: exit 101, compile error False; failed: `group_f_1k`
  - crates/deve-ledger/src/store/reach/scale.rs:508:5: assertion `left == right` failed

## D tree: load_tree through the ordinary apply

- file `crates/deve-ledger/src/store/engine.rs`; SHA-256 before `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, after `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay`: exit 101, compile error False; failed: `trusted_site_failed_trial`, `trusted_parse_skips_static_predicates`, `trusted_site_open`, `cold_load_1k`, `cold_load_10k`
  - crates/deve-ledger/tests/cold_replay/mod.rs:64:5: assertion `left == right` failed: ordinary kernel replay
  - crates/deve-ledger/tests/cold_replay/mod.rs:64:5: assertion `left == right` failed: ordinary kernel replay
  - crates/deve-ledger/tests/cold_replay/mod.rs:64:5: assertion `left == right` failed: ordinary kernel replay
  - crates/deve-ledger/tests/cold_replay/mod.rs:64:5: assertion `left == right` failed: ordinary kernel replay

## E text: LogCorrupt as a panic in load_text

- file `crates/deve-ledger/src/store/engine.rs`; SHA-256 before `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, after `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay::corruption`: exit 101, compile error False; failed: `trusted_corrupt_append_through_judge`, `trusted_corrupt_missing_parent`, `trusted_corrupt_delete_past_end`, `trusted_corrupt_missing_r_row`, `trusted_corrupt_revert_primary`, `trusted_corrupt_revert_outside_past`
  - crates/deve-ledger/src/store/engine.rs:547:17: called `Result::unwrap()` on an `Err` value: LogCorrupt { event: op:98f3fa25, reason: "fast delete: end with characters left" }
  - crates/deve-ledger/src/store/engine.rs:547:17: called `Result::unwrap()` on an `Err` value: LogCorrupt { event: op:2bccba4c, reason: "text parents: missing parent" }
  - crates/deve-ledger/src/store/engine.rs:547:17: called `Result::unwrap()` on an `Err` value: LogCorrupt { event: op:98f3fa25, reason: "fast delete: end with characters left" }
  - crates/deve-ledger/src/store/engine.rs:547:17: called `Result::unwrap()` on an `Err` value: LogCorrupt { event: op:98392689, reason: "replay past index" }

## E tree: LogCorrupt as a panic in load_tree

- file `crates/deve-ledger/src/store/engine.rs`; SHA-256 before `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, after `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay::corruption`: exit 101, compile error False; failed: `trusted_corrupt_tree_missing_parent`
  - crates/deve-ledger/src/store/engine.rs:526:17: called `Result::unwrap()` on an `Err` value: LogCorrupt { event: op:704951b7, reason: "tree parents: missing parent" }

## F: admitted rows decoded with decode_kept

- file `crates/deve-ledger/src/store/engine.rs`; SHA-256 before `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, after `f8109278b9ad774c50b3f1d27179e09e6436a9d451b4e4dea19c43e0851c2f13`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay`: exit 101, compile error False; failed: `trusted_site_judge`, `trusted_site_failed_trial`, `trusted_site_read`, `trusted_site_open`, `trusted_parse_skips_static_predicates`, `cold_load_1k`, `cold_load_10k`
  - crates/deve-ledger/tests/cold_replay/mod.rs:65:5: assertion `left == right` failed: stage 3 predicates in load
  - crates/deve-ledger/tests/cold_replay/mod.rs:65:5: assertion `left == right` failed: stage 3 predicates in load
  - crates/deve-ledger/tests/cold_replay/mod.rs:65:5: assertion `left == right` failed: stage 3 predicates in load
  - crates/deve-ledger/tests/cold_replay/mod.rs:65:5: assertion `left == right` failed: stage 3 predicates in load
- `cargo test --locked -p deve-ledger --features store,testkit --lib group_f_1k`: exit 101, compile error False; failed: `group_f_1k`
  - crates/deve-ledger/src/store/reach/scale.rs:507:5: assertion `left == right` failed: stage 3 predicates in load

## M1: the membership source always answers yes

- file `crates/deve-ledger/src/store/replay.rs`; SHA-256 before `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, after `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay`: exit 101, compile error False; failed: `trusted_corrupt_missing_r_row`, `trusted_corrupt_revert_outside_past`, `cold_load_1k`, `cold_load_10k`
  - crates/deve-ledger/tests/cold_replay/corruption.rs:24:9: read 1: expected StoreCorrupt("reach_R_op"), got Ok(Some("x"))
  - crates/deve-ledger/tests/cold_replay/corruption.rs:174:9: assertion `left == right` failed
  - crates/deve-ledger/tests/cold_replay/history.rs:174:5: assertion `left == right` failed
  - crates/deve-ledger/tests/cold_replay/history.rs:174:5: assertion `left == right` failed

## M2: a failed index read dropped when the kernel answers Err

- file `crates/deve-ledger/src/store/replay.rs`; SHA-256 before `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, after `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay::corruption`: exit 101, compile error False; failed: `trusted_corrupt_missing_r_row`
  - crates/deve-ledger/tests/cold_replay/corruption.rs:24:9: read 1: expected StoreCorrupt("reach_R_op"), got Err(StoreCorrupt("text replay"))

## M1b: the membership source answers yes where the index says no

- file `crates/deve-ledger/src/store/replay.rs`; SHA-256 before `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, after `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay`: exit 101, compile error False; failed: `cold_load_1k`, `cold_load_10k`
  - crates/deve-ledger/tests/cold_replay/history.rs:176:5: assertion `left == right` failed
  - crates/deve-ledger/tests/cold_replay/history.rs:176:5: assertion `left == right` failed

## M1c: for a document, the membership source answers yes where the index says no

- file `crates/deve-ledger/src/store/replay.rs`; SHA-256 before `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, after `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay`: exit 101, compile error False; failed: `cold_load_1k`, `cold_load_10k`
  - crates/deve-ledger/tests/cold_replay/history.rs:183:44: called `Result::unwrap()` on an `Err` value: StoreCorrupt("text replay")
  - crates/deve-ledger/tests/cold_replay/history.rs:183:44: called `Result::unwrap()` on an `Err` value: StoreCorrupt("text replay")

## M3: a failed index read dropped when the kernel answers Ok (the pre-review finish)

- file `crates/deve-ledger/src/store/replay.rs`; SHA-256 before `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, after `0a84b746c63fd5eaae23e67dba58fd8e96171ca4603ab5367275347d6c6ba198`, restored: True
- `cargo test --locked -p deve-ledger --features store,testkit --lib settle_every_combination`: exit 101, compile error False; failed: `settle_every_combination`
  - crates/deve-ledger/src/store/replay.rs:102:9: assertion failed: matches!(settle(index(), Ok(()), "tree replay"),
- `cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay::corruption`: exit 0, compile error False; failed: 
