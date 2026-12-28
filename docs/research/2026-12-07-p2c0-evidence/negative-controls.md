# P2c-0 negative controls

> Historical record. For current scope and status see [work/2-s1.md](../../work/2-s1.md).

Run by `negative-controls.py` on `0c5d9de58`. Each is a temporary edit, reverted, with the source's SHA-256 checked equal.

## A1-text cover ignores past

- file `crates/deve-crdt/src/text/egwalker.rs`; expected: group A
- SHA-256 before `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, after `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_fixtures_in_every_order`, `trusted_parent_closed_subsets`, `trusted_questions_are_candidates_or_targets`, `trusted_text_continuation_through_apply`, `trusted_text_equals_apply_on_random_histories`, `trusted_text_filtered_histories`, `trusted_text_invalid_sequences`, `trusted_text_prefix_then_apply`
  - `trusted_fixtures_in_every_order`: entry refused an accepted event: corrupt replay at op:00000002: walker prepare flips: insert absent: E4: coverage is the replay past new
  - `trusted_parent_closed_subsets`: entry refused an accepted event: corrupt replay at op:00000009: walker prepare flips: insert absent: text subset 2 ---- trusted::trusted_fixtures_in_every_order stdout ----
  - `trusted_questions_are_candidates_or_targets`: called `Result::unwrap()` on an `Err` value: LogCorrupt { event: op:00000010, reason: "walker prepare flips: insert absent" } note: run with `RUST_BACKTRACE=1` environment variable
  - `trusted_text_continuation_through_apply`: entry refused an accepted event: corrupt replay at op:0000000b: walker prepare flips: insert absent: prefix ---- trusted::trusted_text_prefix_then_apply stdout ----
  - `trusted_text_equals_apply_on_random_histories`: entry refused an accepted event: corrupt replay at op:00000010: walker prepare flips: insert absent: seed 0, history 1, new ---- trusted::trusted_text_invalid_sequences stdout ----
  - `trusted_text_filtered_histories`: entry refused an accepted event: corrupt replay at op:00000001: walker prepare flips: insert absent: seed 0 ---- trusted::trusted_text_equals_apply_on_random_histories stdout ----
  - `trusted_text_invalid_sequences`: case panicked: exact past refused a valid event: corrupt replay at op:00000010: walker prepare flips: insert absent ---- trusted::trusted_text_continuation_through_apply stdout ---
  - `trusted_text_prefix_then_apply`: entry refused an accepted event: corrupt replay at op:00000001: walker prepare flips: insert absent: seed 0, h 1, k 5 ---- trusted::trusted_parent_closed_subsets stdout ----

## A1-tree cover ignores past

- file `crates/deve-crdt/src/tree/moveop.rs`; expected: group A
- SHA-256 before `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, after `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_parent_closed_subsets`, `trusted_questions_are_candidates_or_targets`, `trusted_tree_continuation_through_apply`, `trusted_tree_equals_apply_on_random_histories`, `trusted_tree_filtered_histories`, `trusted_tree_invalid_sequences`
  - `trusted_parent_closed_subsets`: MoveTree: tree subset 5, step 2
  - `trusted_questions_are_candidates_or_targets`: called `Result::unwrap()` on an `Err` value: LogCorrupt { event: op:00000012, reason: "tree cover: move Lamport order" } note: run with `RUST_BACKTRACE=1` environment variable to d
  - `trusted_tree_continuation_through_apply`: MoveTree: prefix, step 7 ---- trusted::trusted_tree_equals_apply_on_random_histories stdout ----
  - `trusted_tree_equals_apply_on_random_histories`: entry refused an accepted event: corrupt replay at op:00000012: tree cover: move Lamport order: seed 0, history 1 ---- trusted::trusted_tree_filtered_histories stdout ----
  - `trusted_tree_filtered_histories`: entry refused an accepted event: corrupt replay at op:00000012: tree cover: move Lamport order: seed 0 ---- trusted::trusted_tree_invalid_sequences stdout ----
  - `trusted_tree_invalid_sequences`: case panicked: exact past refused a valid event: corrupt replay at op:00000012: tree cover: move Lamport order ---- trusted::trusted_parent_closed_subsets stdout ----

## A2 k* = 0 in the entry

- file `crates/deve-crdt/src/text/egwalker.rs`; expected: group A or B
- SHA-256 before `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, after `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_counts_text_cover`, `trusted_counts_text_oracle`, `trusted_counts_text_revert_k_star_boundary`, `trusted_fixtures_in_every_order`, `trusted_parent_closed_subsets`, `trusted_range_fast_path`, `trusted_range_kept_walker`, `trusted_range_rebuild`, `trusted_retained_reinsert_at_end`, `trusted_text_continuation_through_apply`, `trusted_text_equals_apply_on_random_histories`, `trusted_text_filtered_histories`, `trusted_text_invalid_sequences`, `trusted_text_prefix_then_apply`, `trusted_text_walker_paths_forced`
  - `trusted_counts_text_cover`: assertion `left == right` failed: stats: last increase left: EgWalkerStats { fast_path: 2, walked: 3, rebuilds: 2, replayed: 5, clears: 0, retreats: 4, advances: 2, bases_rejected:
  - `trusted_counts_text_oracle`: assertion `left == right` failed: stats: last increase left: EgWalkerStats { fast_path: 2, walked: 1, rebuilds: 1, replayed: 1, clears: 0, retreats: 1, advances: 0, bases_rejected:
  - `trusted_counts_text_revert_k_star_boundary`: assertion `left == right` failed: stats: last increase left: EgWalkerStats { fast_path: 1, walked: 3, rebuilds: 2, replayed: 3, clears: 1, retreats: 2, advances: 1, bases_rejected:
  - `trusted_fixtures_in_every_order`: assertion `left == right` failed: stats: E1: concurrent deletes new, step 1 left: EgWalkerStats { fast_path: 2, walked: 0, rebuilds: 0, replayed: 0, clears: 0, retreats: 0, advance
  - `trusted_parent_closed_subsets`: assertion `left == right` failed: stats: text witness, step 1 left: EgWalkerStats { fast_path: 2, walked: 0, rebuilds: 0, replayed: 0, clears: 0, retreats: 0, advances: 0, bases_re
  - `trusted_range_fast_path`: assertion `left == right` failed left: "rebuilt delete: end with characters left" right: "fast delete: end with characters left"
  - `trusted_range_kept_walker`: case panicked: assertion `left == right` failed: stats: kept, step 1 left: EgWalkerStats { fast_path: 2, walked: 0, rebuilds: 0, replayed: 0, clears: 0, retreats: 0, advances: 0, b
  - `trusted_range_rebuild`: case panicked: assertion `left == right` failed: stats: rebuild, step 1 left: EgWalkerStats { fast_path: 2, walked: 0, rebuilds: 0, replayed: 0, clears: 0, retreats: 0, advances: 0
  - `trusted_retained_reinsert_at_end`: case panicked: assertion `left == right` failed: questions at 1: undone left: [(op:00000002, op:00000001)] right: []
  - `trusted_text_continuation_through_apply`: assertion `left == right` failed: questions at 1: prefix left: [(op:00000001, op:00000013)] right: []
  - `trusted_text_equals_apply_on_random_histories`: assertion `left == right` failed: stats: seed 0, history 0, new, step 3 left: EgWalkerStats { fast_path: 2, walked: 2, rebuilds: 1, replayed: 1, clears: 1, retreats: 2, advances: 1
  - `trusted_text_filtered_histories`: assertion `left == right` failed: questions at 2: seed 1 left: [(op:0000000b, op:0000000a)] right: []
  - `trusted_text_invalid_sequences`: case panicked: assertion `left == right` failed: stats: seed 0 left: EgWalkerStats { fast_path: 1, walked: 14, rebuilds: 2, replayed: 3, clears: 2, retreats: 12, advances: 6, bases
  - `trusted_text_prefix_then_apply`: assertion `left == right` failed: stats: seed 0, h 0, k 5, step 1 left: EgWalkerStats { fast_path: 2, walked: 0, rebuilds: 0, replayed: 0, clears: 0, retreats: 0, advances: 0, base
  - `trusted_text_walker_paths_forced`: assertion `left == right` failed: stats: fast, step 1 left: EgWalkerStats { fast_path: 2, walked: 0, rebuilds: 0, replayed: 0, clears: 0, retreats: 0, advances: 0, bases_rejected: 

## B1-text apply's pre-checks in the entry

- file `crates/deve-crdt/src/text/egwalker.rs`; expected: group B
- SHA-256 before `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, after `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_counts_text_cover`, `trusted_counts_text_oracle`, `trusted_counts_text_revert_k_star_boundary`, `trusted_fixtures_in_every_order`, `trusted_parent_closed_subsets`, `trusted_range_fast_path`, `trusted_range_kept_walker`, `trusted_range_rebuild`, `trusted_retained_reinsert_at_end`, `trusted_rows_text`, `trusted_text_continuation_through_apply`, `trusted_text_equals_apply_on_random_histories`, `trusted_text_filtered_histories`, `trusted_text_prefix_then_apply`, `trusted_text_walker_paths_forced`
  - `trusted_counts_text_cover`: assertion `left == right` failed left: 1 right: 0
  - `trusted_counts_text_oracle`: assertion `left == right` failed left: 1 right: 0
  - `trusted_counts_text_revert_k_star_boundary`: assertion `left == right` failed left: 1 right: 0
  - `trusted_fixtures_in_every_order`: assertion `left == right` failed: judgments: E1: concurrent deletes new left: 1 right: 0
  - `trusted_parent_closed_subsets`: assertion `left == right` failed: judgments: text witness left: 1 right: 0
  - `trusted_range_fast_path`: case panicked: assertion `left == right` failed: judgments: fast left: 1 right: 0
  - `trusted_range_kept_walker`: case panicked: assertion `left == right` failed: judgments: kept left: 1 right: 0
  - `trusted_range_rebuild`: case panicked: assertion `left == right` failed: judgments: rebuild left: 1 right: 0
  - `trusted_retained_reinsert_at_end`: case panicked: assertion `left == right` failed: judgments: undone left: 1 right: 0
  - `trusted_rows_text`: assertion `left == right` failed left: "replay reached an admission check" right: "store register: duplicate event"
  - `trusted_text_continuation_through_apply`: assertion `left == right` failed: judgments: prefix left: 1 right: 0
  - `trusted_text_equals_apply_on_random_histories`: assertion `left == right` failed: judgments: seed 0, history 0, new left: 1 right: 0
  - `trusted_text_filtered_histories`: assertion `left == right` failed: judgments: seed 0 left: 1 right: 0
  - `trusted_text_prefix_then_apply`: assertion `left == right` failed: judgments: seed 0, h 0, k 5 left: 1 right: 0
  - `trusted_text_walker_paths_forced`: assertion `left == right` failed: judgments: fast left: 1 right: 0

## B2-text cover answered by Past

- file `crates/deve-crdt/src/text/egwalker.rs`; expected: group B
- SHA-256 before `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, after `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_counts_text_cover`, `trusted_fixtures_in_every_order`, `trusted_parent_closed_subsets`, `trusted_past_error_passes_through`, `trusted_point_count_targets_insert_absent`, `trusted_point_prepare_flips_insert_absent`, `trusted_text_continuation_through_apply`, `trusted_text_count_targets_underflow`, `trusted_text_equals_apply_on_random_histories`, `trusted_text_filtered_histories`, `trusted_text_invalid_sequences`, `trusted_text_prefix_then_apply`, `trusted_text_shift_after_incorrect_cover`
  - `trusted_counts_text_cover`: assertion `left == right` failed left: 2 right: 0
  - `trusted_fixtures_in_every_order`: assertion `left == right` failed: walks: E1: concurrent deletes new left: 1 right: 0
  - `trusted_parent_closed_subsets`: assertion `left == right` failed: walks: text subset 2 left: 1 right: 0
  - `trusted_past_error_passes_through`: assertion `left == right` failed left: Err(LogCorrupt { event: op:00000002, reason: "text cover: empty cover" }) right: Err(LogCorrupt { event: op:0000004d, reason: "test past: ind
  - `trusted_point_count_targets_insert_absent`: assertion `left == right` failed left: "text cover: empty cover" right: "walker count targets: insert absent"
  - `trusted_point_prepare_flips_insert_absent`: assertion `left == right` failed left: "text cover: empty cover" right: "walker prepare flips: insert absent"
  - `trusted_text_continuation_through_apply`: assertion `left == right` failed: walks: prefix left: 6 right: 0
  - `trusted_text_count_targets_underflow`: assertion `left == right` failed left: "text cover: empty cover" right: "walker count targets: delete count underflow"
  - `trusted_text_equals_apply_on_random_histories`: assertion `left == right` failed: walks: seed 0, history 1, new left: 2 right: 0
  - `trusted_text_filtered_histories`: assertion `left == right` failed: walks: seed 0 left: 1 right: 0
  - `trusted_text_invalid_sequences`: 632 0
  - `trusted_text_prefix_then_apply`: assertion `left == right` failed: walks: seed 0, h 1, k 5 left: 1 right: 0
  - `trusted_text_shift_after_incorrect_cover`: case panicked: the incorrect cover loads Ok: LogCorrupt { event: op:00000004, reason: "text cover: empty cover" } ---- trusted::trusted_text_filtered_histories stdout ----

## B2-tree cover answered by a walk

- file `crates/deve-crdt/src/tree/moveop.rs`; expected: group B
- SHA-256 before `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, after `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_counts_tree_sources`, `trusted_fixtures_in_every_order`, `trusted_parent_closed_subsets`, `trusted_past_error_passes_through`, `trusted_questions_are_candidates_or_targets`, `trusted_rows_tree`, `trusted_tree_continuation_through_apply`, `trusted_tree_cycles`, `trusted_tree_equals_apply_on_random_histories`, `trusted_tree_filtered_histories`, `trusted_tree_invalid_sequences`
  - `trusted_counts_tree_sources`: assertion `left == right` failed left: 1 right: 0
  - `trusted_fixtures_in_every_order`: assertion `left == right` failed: judgments: E6: undoing a move unblocks a move skipped as a cycle left: 1 right: 0
  - `trusted_parent_closed_subsets`: assertion `left == right` failed: judgments: tree subset 0 left: 1 right: 0
  - `trusted_past_error_passes_through`: assertion `left == right` failed left: Ok(()) right: Err(LogCorrupt { event: op:0000004d, reason: "test past: index read" })
  - `trusted_questions_are_candidates_or_targets`: assertion `left == right` failed: tree questions for op:00000012 left: 0 right: 2
  - `trusted_rows_tree`: expected LogCorrupt, got Ok ---- trusted::trusted_tree_cycles stdout ----
  - `trusted_tree_continuation_through_apply`: assertion `left == right` failed: judgments: prefix left: 1 right: 0
  - `trusted_tree_cycles`: assertion `left == right` failed: judgments: cycle left: 1 right: 0
  - `trusted_tree_equals_apply_on_random_histories`: assertion `left == right` failed: judgments: seed 0, history 1 left: 1 right: 0
  - `trusted_tree_filtered_histories`: assertion `left == right` failed: judgments: seed 0 left: 1 right: 0
  - `trusted_tree_invalid_sequences`: 610 0

## C1 no Lamport guard on tree Revert targets

- file `crates/deve-crdt/src/tree/moveop.rs`; expected: trusted_tree_revert_later_lamport
- SHA-256 before `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, after `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_tree_invalid_sequences`, `trusted_tree_revert_later_lamport`
  - `trusted_tree_invalid_sequences`: case panicked: no entry found for key
  - `trusted_tree_revert_later_lamport`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
- **release:** exit 101, compile error False; failed: `trusted_tree_invalid_sequences`, `trusted_tree_revert_later_lamport`
  - `trusted_tree_invalid_sequences`: case panicked: no entry found for key
  - `trusted_tree_revert_later_lamport`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

## C2 shift precondition as debug_assert

- file `crates/deve-crdt/src/text/egwalker/walker.rs`; expected: trusted_text_shift_after_incorrect_cover, trusted_point_shift_moving_control
- SHA-256 before `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, after `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_point_shift_moving_control`, `trusted_text_shift_after_incorrect_cover`
  - `trusted_point_shift_moving_control`: case panicked: shift precondition ---- trusted::trusted_text_shift_after_incorrect_cover stdout ----
  - `trusted_text_shift_after_incorrect_cover`: case panicked: shift precondition
- **release:** exit 101, compile error False; failed: `trusted_point_shift_moving_control`, `trusted_text_shift_after_incorrect_cover`
  - `trusted_point_shift_moving_control`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
  - `trusted_text_shift_after_incorrect_cover`: expected LogCorrupt, got Ok

## C3 no past question for tree Revert targets

- file `crates/deve-crdt/src/tree/moveop.rs`; expected: trusted_tree_revert_cross_branch
- SHA-256 before `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, after `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_counts_tree_sources`, `trusted_fixtures_in_every_order`, `trusted_questions_are_candidates_or_targets`, `trusted_tree_continuation_through_apply`, `trusted_tree_cycles`, `trusted_tree_equals_apply_on_random_histories`, `trusted_tree_filtered_histories`, `trusted_tree_invalid_sequences`, `trusted_tree_revert_cross_branch`, `trusted_tree_revert_later_lamport`
  - `trusted_counts_tree_sources`: assertion `left == right` failed left: [] right: [(op:00000003, op:00000002)]
  - `trusted_fixtures_in_every_order`: assertion `left == right` failed: questions at 2: U14 Lamport vector 1: c -> U(c) -> R(U) -> m and c -> n left: [] right: [(op:00000003, op:00000002)]
  - `trusted_questions_are_candidates_or_targets`: assertion `left == right` failed: tree questions for op:00000018 left: 0 right: 1
  - `trusted_tree_continuation_through_apply`: assertion `left == right` failed: questions at 8: prefix left: [] right: [(op:00000018, op:00000014)]
  - `trusted_tree_cycles`: assertion `left == right` failed: questions at 5: cycle left: [] right: [(op:00000006, op:00000005)]
  - `trusted_tree_equals_apply_on_random_histories`: assertion `left == right` failed: questions at 10: seed 0, history 1 left: [] right: [(op:00000018, op:00000014)]
  - `trusted_tree_filtered_histories`: assertion `left == right` failed: questions at 10: seed 0 left: [] right: [(op:00000018, op:00000014)]
  - `trusted_tree_invalid_sequences`: tree revert: target outside past not reached
  - `trusted_tree_revert_cross_branch`: expected LogCorrupt, got Ok ---- trusted::trusted_fixtures_in_every_order stdout ----
  - `trusted_tree_revert_later_lamport`: assertion `left == right` failed left: "tree revert: target Lamport order" right: "tree revert: target outside past"
- **release:** exit 101, compile error False; failed: `trusted_counts_tree_sources`, `trusted_fixtures_in_every_order`, `trusted_questions_are_candidates_or_targets`, `trusted_tree_continuation_through_apply`, `trusted_tree_cycles`, `trusted_tree_equals_apply_on_random_histories`, `trusted_tree_filtered_histories`, `trusted_tree_invalid_sequences`, `trusted_tree_revert_cross_branch`, `trusted_tree_revert_later_lamport`
  - `trusted_counts_tree_sources`: assertion `left == right` failed left: [] right: [(op:00000003, op:00000002)]
  - `trusted_fixtures_in_every_order`: assertion `left == right` failed: questions at 2: U14 Lamport vector 1: c -> U(c) -> R(U) -> m and c -> n left: [] right: [(op:00000003, op:00000002)]
  - `trusted_questions_are_candidates_or_targets`: assertion `left == right` failed: tree questions for op:00000018 left: 0 right: 1
  - `trusted_tree_continuation_through_apply`: assertion `left == right` failed: questions at 8: prefix left: [] right: [(op:00000018, op:00000014)]
  - `trusted_tree_cycles`: assertion `left == right` failed: questions at 5: cycle left: [] right: [(op:00000006, op:00000005)]
  - `trusted_tree_equals_apply_on_random_histories`: assertion `left == right` failed: questions at 10: seed 0, history 1 left: [] right: [(op:00000018, op:00000014)]
  - `trusted_tree_filtered_histories`: assertion `left == right` failed: questions at 10: seed 0 left: [] right: [(op:00000018, op:00000014)]
  - `trusted_tree_invalid_sequences`: tree revert: target outside past not reached
  - `trusted_tree_revert_cross_branch`: expected LogCorrupt, got Ok ---- trusted::trusted_tree_revert_later_lamport stdout ----
  - `trusted_tree_revert_later_lamport`: assertion `left == right` failed left: "tree revert: target Lamport order" right: "tree revert: target outside past"

## C4 no ascending check on tree targets

- file `crates/deve-crdt/src/tree/moveop.rs`; expected: trusted_rows_tree
- SHA-256 before `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, after `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_rows_tree`
  - `trusted_rows_tree`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
- **release:** exit 101, compile error False; failed: `trusted_rows_tree`
  - `trusted_rows_tree`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

## C5 empty tree cover accepted

- file `crates/deve-crdt/src/tree/moveop.rs`; expected: trusted_tree_undo_empty_cover
- SHA-256 before `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, after `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_tree_undo_empty_cover`
  - `trusted_tree_undo_empty_cover`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
- **release:** exit 101, compile error False; failed: `trusted_tree_undo_empty_cover`
  - `trusted_tree_undo_empty_cover`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

## C6 unchecked subtraction in count_targets

- file `crates/deve-crdt/src/text/egwalker/walker.rs`; expected: trusted_text_count_targets_underflow
- SHA-256 before `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, after `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_text_count_targets_underflow`, `trusted_text_invalid_sequences`
  - `trusted_text_count_targets_underflow`: case panicked: attempt to subtract with overflow ---- trusted::trusted_text_invalid_sequences stdout ----
  - `trusted_text_invalid_sequences`: case panicked: attempt to subtract with overflow
- **release:** exit 101, compile error False; failed: `trusted_text_count_targets_underflow`, `trusted_text_invalid_sequences`
  - `trusted_text_count_targets_underflow`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
  - `trusted_text_invalid_sequences`: walker count targets: delete count underflow not reached

## C7 unchecked subtraction in the prepare propagation

- file `crates/deve-crdt/src/text/egwalker/control.rs`; expected: trusted_point_contribute_underflow
- SHA-256 before `606c9d161226e2ec107136d685fe5d902b709999b7a3d064e2dc35f3f17bca5e`, after `606c9d161226e2ec107136d685fe5d902b709999b7a3d064e2dc35f3f17bca5e`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_point_contribute_underflow`, `trusted_text_invalid_sequences`
  - `trusted_point_contribute_underflow`: case panicked: attempt to subtract with overflow ---- trusted::trusted_text_invalid_sequences stdout ----
  - `trusted_text_invalid_sequences`: case panicked: attempt to subtract with overflow
- **release:** exit 101, compile error False; failed: `trusted_point_contribute_underflow`
  - `trusted_point_contribute_underflow`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

## C8 walker delete locate back to expect

- file `crates/deve-crdt/src/text/egwalker/walker.rs`; expected: trusted_range_kept_walker, trusted_range_rebuild
- SHA-256 before `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, after `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_range_kept_walker`, `trusted_range_rebuild`, `trusted_text_invalid_sequences`
  - `trusted_range_kept_walker`: case panicked: position validated against the prepare length ---- trusted::trusted_range_rebuild stdout ----
  - `trusted_range_rebuild`: case panicked: position validated against the prepare length ---- trusted::trusted_text_invalid_sequences stdout ----
  - `trusted_text_invalid_sequences`: case panicked: position validated against the prepare length
- **release:** exit 101, compile error False; failed: `trusted_range_kept_walker`, `trusted_range_rebuild`, `trusted_text_invalid_sequences`
  - `trusted_range_kept_walker`: case panicked: position validated against the prepare length ---- trusted::trusted_range_rebuild stdout ----
  - `trusted_range_rebuild`: case panicked: position validated against the prepare length ---- trusted::trusted_text_invalid_sequences stdout ----
  - `trusted_text_invalid_sequences`: case panicked: position validated against the prepare length

## C9 End as success for a delete with characters left

- file `crates/deve-crdt/src/text/egwalker/walker.rs`; expected: trusted_range_kept_walker, trusted_range_rebuild
- SHA-256 before `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, after `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_range_kept_walker`, `trusted_range_rebuild`, `trusted_text_invalid_sequences`
  - `trusted_range_kept_walker`: case panicked: expected LogCorrupt, got Ok ---- trusted::trusted_range_rebuild stdout ----
  - `trusted_range_rebuild`: case panicked: expected LogCorrupt, got Ok ---- trusted::trusted_text_invalid_sequences stdout ----
  - `trusted_text_invalid_sequences`: case panicked: exact past accepted an invalid event: TextEvent { id: op:01c9c389, author: actor:00000001, intent: intent:01c9c389, text_parents: Frontier({op:00000019}), auth_deps:
- **release:** exit 101, compile error False; failed: `trusted_range_kept_walker`, `trusted_range_rebuild`, `trusted_text_invalid_sequences`
  - `trusted_range_kept_walker`: case panicked: expected LogCorrupt, got Ok ---- trusted::trusted_range_rebuild stdout ----
  - `trusted_range_rebuild`: case panicked: expected LogCorrupt, got Ok ---- trusted::trusted_text_invalid_sequences stdout ----
  - `trusted_text_invalid_sequences`: case panicked: exact past accepted an invalid event: TextEvent { id: op:01c9c389, author: actor:00000001, intent: intent:01c9c389, text_parents: Frontier({op:00000019}), auth_deps:

## R-text no past question for text Revert targets

- file `crates/deve-crdt/src/text/egwalker.rs`; expected: trusted_text_revert_outside_past
- SHA-256 before `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, after `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_counts_text_revert_k_star_boundary`, `trusted_fixtures_in_every_order`, `trusted_parent_closed_subsets`, `trusted_text_continuation_through_apply`, `trusted_text_equals_apply_on_random_histories`, `trusted_text_filtered_histories`, `trusted_text_invalid_sequences`, `trusted_text_prefix_then_apply`, `trusted_text_revert_outside_past`
  - `trusted_counts_text_revert_k_star_boundary`: assertion `left == right` failed: target exactly at k* left: [] right: [(op:00000004, op:00000002)]
  - `trusted_fixtures_in_every_order`: assertion `left == right` failed: questions at 3: E3: a new undo beats a concurrent revert of an older one new left: [] right: [(op:00000003, op:00000002)]
  - `trusted_parent_closed_subsets`: assertion `left == right` failed: questions at 4: text subset 13 left: [] right: [(op:0000000e, op:00000019), (op:0000000e, op:0000001b)]
  - `trusted_text_continuation_through_apply`: assertion `left == right` failed: questions at 13: prefix left: [] right: [(op:0000000b, op:00000004)]
  - `trusted_text_equals_apply_on_random_histories`: assertion `left == right` failed: questions at 8: seed 1, history 1, new left: [] right: [(op:0000000e, op:00000013)]
  - `trusted_text_filtered_histories`: assertion `left == right` failed: questions at 12: seed 1 left: [] right: [(op:0000000e, op:00000013)]
  - `trusted_text_invalid_sequences`: text revert: target outside past not reached
  - `trusted_text_prefix_then_apply`: assertion `left == right` failed: questions at 7: seed 1, h 1, k 11 left: [] right: [(op:0000000e, op:00000013)]
  - `trusted_text_revert_outside_past`: assertion `left == right` failed left: "control contribute: count underflow" right: "text revert: target outside past"
- **release:** exit 101, compile error False; failed: `trusted_counts_text_revert_k_star_boundary`, `trusted_fixtures_in_every_order`, `trusted_parent_closed_subsets`, `trusted_text_continuation_through_apply`, `trusted_text_equals_apply_on_random_histories`, `trusted_text_filtered_histories`, `trusted_text_invalid_sequences`, `trusted_text_prefix_then_apply`, `trusted_text_revert_outside_past`
  - `trusted_counts_text_revert_k_star_boundary`: assertion `left == right` failed: target exactly at k* left: [] right: [(op:00000004, op:00000002)]
  - `trusted_fixtures_in_every_order`: assertion `left == right` failed: questions at 3: E3: a new undo beats a concurrent revert of an older one new left: [] right: [(op:00000003, op:00000002)]
  - `trusted_parent_closed_subsets`: assertion `left == right` failed: questions at 4: text subset 13 left: [] right: [(op:0000000e, op:00000019), (op:0000000e, op:0000001b)]
  - `trusted_text_continuation_through_apply`: assertion `left == right` failed: questions at 13: prefix left: [] right: [(op:0000000b, op:00000004)]
  - `trusted_text_equals_apply_on_random_histories`: assertion `left == right` failed: questions at 8: seed 1, history 1, new left: [] right: [(op:0000000e, op:00000013)]
  - `trusted_text_filtered_histories`: assertion `left == right` failed: questions at 12: seed 1 left: [] right: [(op:0000000e, op:00000013)]
  - `trusted_text_invalid_sequences`: text revert: target outside past not reached
  - `trusted_text_prefix_then_apply`: assertion `left == right` failed: questions at 7: seed 1, h 1, k 11 left: [] right: [(op:0000000e, op:00000013)]
  - `trusted_text_revert_outside_past`: assertion `left == right` failed left: "control contribute: count underflow" right: "text revert: target outside past"

## R-tree empty tree Revert targets accepted

- file `crates/deve-crdt/src/tree/moveop.rs`; expected: trusted_tree_revert_no_target
- SHA-256 before `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, after `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_tree_revert_no_target`
  - `trusted_tree_revert_no_target`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
- **release:** exit 101, compile error False; failed: `trusted_tree_revert_no_target`
  - `trusted_tree_revert_no_target`: expected LogCorrupt, got Ok note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

## D1 effect flips accept a control target

- file `crates/deve-crdt/src/text/egwalker/walker.rs`; expected: trusted_defensive_flips_of_a_control_op (lib)
- SHA-256 before `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, after `511de5eeae2882f276dec4e73b0447fb08d596c165de22ffad6631ddc3052347`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_defensive_flips_of_a_control_op`
  - `trusted_defensive_flips_of_a_control_op`: case panicked: expected an error

## G1 generator delete past the end made valid

- file `crates/deve-crdt/src/testkit/invalid.rs`; expected: trusted_generator_covers_every_defect
- SHA-256 before `6f59301edf10ad2236879ff9a3c44358b4d984ff136456e3ce07ce4cc6871b04`, after `6f59301edf10ad2236879ff9a3c44358b4d984ff136456e3ce07ce4cc6871b04`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_generator_covers_every_defect`, `trusted_text_continuation_through_apply`, `trusted_text_filtered_histories`, `trusted_text_invalid_sequences`
  - `trusted_generator_covers_every_defect`: assertion `left == right` failed: DeletePastEnd: TextEvent { id: op:dead0001, author: actor:00000001, intent: intent:dead0001, text_parents: Frontier({op:dead0000}), auth_deps: Fro
  - `trusted_text_continuation_through_apply`: accepted TextEvent { id: op:00989681, author: actor:00000001, intent: intent:00989681, text_parents: Frontier({op:00000008}), auth_deps: Frontier({}), op: Delete { pos: 0, len: 1 }
  - `trusted_text_filtered_histories`: assertion `left == right` failed: seed 2 left: 7 right: 8
  - `trusted_text_invalid_sequences`: case panicked: accepted TextEvent { id: op:02625a05, author: actor:00000001, intent: intent:02625a05, text_parents: Frontier({op:00000005}), auth_deps: Frontier({}), op: Delete { p

## X1 tree Revert target asked twice

- file `crates/deve-crdt/src/tree/moveop.rs`; expected: tree_ (exhaustive)
- SHA-256 before `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, after `acefd9ec1c3d7463ff01c4c59ca448aadcf5815d321d1ddaf352e0f20c07064f`, restored: True
- **debug:** exit 101, compile error False; failed: `tree_undo_every_history_up_to_4_events_shard_0`, `tree_undo_every_history_up_to_4_events_shard_1`, `tree_undo_every_history_up_to_4_events_shard_2`
  - `tree_undo_every_history_up_to_4_events_shard_0`: the trusted entry asked [(op:00000004, op:00000003), (op:00000004, op:00000003)] (2 counted), expected [(op:00000004, op:00000003)], id 4 last: id 1 (causal position 0), parents []
  - `tree_undo_every_history_up_to_4_events_shard_1`: the trusted entry asked [(op:00000003, op:00000004), (op:00000003, op:00000004)] (2 counted), expected [(op:00000003, op:00000004)], id 3 last: id 1 (causal position 0), parents []
  - `tree_undo_every_history_up_to_4_events_shard_2`: the trusted entry asked [(op:00000004, op:00000003), (op:00000004, op:00000003)] (2 counted), expected [(op:00000004, op:00000003)], id 4 last: id 1 (causal position 0), parents []

## G2 generator sentinel ID not checked against applied IDs

- file `crates/deve-crdt/src/testkit/invalid.rs`; expected: trusted_generator_covers_every_defect
- SHA-256 before `6f59301edf10ad2236879ff9a3c44358b4d984ff136456e3ce07ce4cc6871b04`, after `6f59301edf10ad2236879ff9a3c44358b4d984ff136456e3ce07ce4cc6871b04`, restored: True
- **debug:** exit 101, compile error False; failed: `trusted_generator_covers_every_defect`
  - `trusted_generator_covers_every_defect`: assertion `left == right` failed: MissingParent: TextEvent { id: op:dead0001, author: actor:00000001, intent: intent:dead0001, text_parents: Frontier({op:dead0000}), auth_deps: Fro

## X2 text Revert target asked twice

- file `crates/deve-crdt/src/text/egwalker.rs`; expected: text_ (exhaustive)
- SHA-256 before `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, after `5f1501ea2601df0ee01f6480cff23f9d741cf7c37e69c5bbdcdf7f7b76b04cf2`, restored: True
- **debug:** exit 101, compile error False; failed: `text_undo_every_4_event_history_shard_0`, `text_undo_every_4_event_history_shard_1`, `text_undo_every_4_event_history_shard_10`, `text_undo_every_4_event_history_shard_11`, `text_undo_every_4_event_history_shard_12`, `text_undo_every_4_event_history_shard_13`, `text_undo_every_4_event_history_shard_14`, `text_undo_every_4_event_history_shard_15`, `text_undo_every_4_event_history_shard_2`, `text_undo_every_4_event_history_shard_3`, `text_undo_every_4_event_history_shard_4`, `text_undo_every_4_event_history_shard_5`, `text_undo_every_4_event_history_shard_6`, `text_undo_every_4_event_history_shard_7`, `text_undo_every_4_event_history_shard_8`, `text_undo_every_4_event_history_shard_9`
  - `text_undo_every_4_event_history_shard_0`: the trusted entry asked [(op:00000004, op:00000003), (op:00000004, op:00000003)] (2 counted), expected [(op:00000004, op:00000003)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_1`: the trusted entry asked [(op:00000004, op:00000003), (op:00000004, op:00000003)] (2 counted), expected [(op:00000004, op:00000003)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_10`: the trusted entry asked [(op:00000004, op:00000003), (op:00000004, op:00000003)] (2 counted), expected [(op:00000004, op:00000003)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_11`: the trusted entry asked [(op:00000004, op:00000003), (op:00000004, op:00000003)] (2 counted), expected [(op:00000004, op:00000003)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_12`: the trusted entry asked [(op:00000004, op:00000002), (op:00000004, op:00000002)] (2 counted), expected [(op:00000004, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_13`: the trusted entry asked [(op:00000004, op:00000002), (op:00000004, op:00000002)] (2 counted), expected [(op:00000004, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_14`: the trusted entry asked [(op:00000004, op:00000002), (op:00000004, op:00000002)] (2 counted), expected [(op:00000004, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_15`: the trusted entry asked [(op:00000003, op:00000002), (op:00000003, op:00000002)] (2 counted), expected [(op:00000003, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_2`: the trusted entry asked [(op:00000004, op:00000003), (op:00000004, op:00000003)] (2 counted), expected [(op:00000004, op:00000003)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_3`: the trusted entry asked [(op:00000004, op:00000002), (op:00000004, op:00000002)] (2 counted), expected [(op:00000004, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_4`: the trusted entry asked [(op:00000004, op:00000002), (op:00000004, op:00000002)] (2 counted), expected [(op:00000004, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_5`: the trusted entry asked [(op:00000004, op:00000002), (op:00000004, op:00000002)] (2 counted), expected [(op:00000004, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_6`: the trusted entry asked [(op:00000003, op:00000002), (op:00000003, op:00000002)] (2 counted), expected [(op:00000003, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_7`: the trusted entry asked [(op:00000003, op:00000002), (op:00000003, op:00000002)] (2 counted), expected [(op:00000003, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_8`: the trusted entry asked [(op:00000003, op:00000002), (op:00000003, op:00000002)] (2 counted), expected [(op:00000003, op:00000002)]: step 0: id 1 by actor 1, parents [], Insert { p
  - `text_undo_every_4_event_history_shard_9`: the trusted entry asked [(op:00000004, op:00000003), (op:00000004, op:00000003)] (2 counted), expected [(op:00000004, op:00000003)]: step 0: id 1 by actor 1, parents [], Insert { p

## Round-3 controls (`negative-controls-r3.py`, on the round-3 fixes)

### X3 next ID without wrapping

- file `crates/deve-crdt/src/testkit/invalid.rs`; test `trusted_generator_covers_every_defect`, debug
- SHA-256 before `f538f2de0108433e91d087066deb71b7f73226ae997ab9c0dfef822aeeff838d`, after `f538f2de0108433e91d087066deb71b7f73226ae997ab9c0dfef822aeeff838d`, restored: True
- exit 101, test failed: True; thread 'trusted::trusted_generator_covers_every_defect' (94749616) panicked at crates/deve-crdt/src/testkit/invalid.rs:111:13:

### X4 the first intent sentinel assumed free

- file `crates/deve-crdt/src/testkit/invalid.rs`; test `trusted_generator_covers_every_defect`, debug
- SHA-256 before `f538f2de0108433e91d087066deb71b7f73226ae997ab9c0dfef822aeeff838d`, after `f538f2de0108433e91d087066deb71b7f73226ae997ab9c0dfef822aeeff838d`, restored: True
- exit 101, test failed: True; thread 'trusted::trusted_generator_covers_every_defect' (94749805) panicked at crates/deve-crdt/tests/trusted_replay.rs:594:13:
