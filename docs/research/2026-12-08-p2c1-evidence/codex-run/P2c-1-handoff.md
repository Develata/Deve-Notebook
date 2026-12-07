# P2c-1 实施记录

工作树基线是 `p2c-loads` 的 `665637c5a96b1bb9b4a8ce0f8f280a300537a9e6`。P2b 合并 `c074dc6ee`、记录 `09abdf159` 和 P2c-0 合并 `c5abf6af8` 均为基线祖先。源码改动留在工作树，证据存放在仓库外。

## 解码与 R 查询

- `pub(crate) fn parse_admitted(body: &[u8]) -> Result<AdmittedRow, Error>` 位于 `decode.rs`。它复用 stage 3 步骤 1–2 的解析器，检查正文长度、字节序字段、长度与 UTF-8、集合严格顺序和正文结尾，再按现有 SHA-256 公式计算 `OpId`。`AdmittedRow` 限定了加载用解析值的用途，公开 `Decoded` 仍代表通过完整 stage 3。
- 直接调用来自 `Decoder::admitted` 的 V1 和模拟版本两个分支。上一层 `Versions::stored_admitted` 和 `Versions::stored` 共用 `stored_with` 的两字节前缀、版本分派和错误转换。上游调用点只有 `engine::log`，由两种加载到达。`check_static` 的调用仍在 `stage3`，待定帧、授权帧、重建与读帧继续用 `decode_kept`。
- `store/replay.rs` 的 `IndexedReplayPast` 按事件借用解析出的 `Op` 和加载事务的 `Rows<T>`。每问执行一次 `Query::new(rows, Index::R).member(op, candidate)`，复用 P2b 的 `in_replay_past` 查询。它读候选的 `ops` 状态、候选的 `reach_R_op`，直接父命中便返回，否则读父的 R 行和所需 trie 节点，首次命中便返回。索引读计数单位为 R 行与节点读，不含 primary state read。
- 两个加载都调用 `apply_admitted`。内核物化的 `LogCorrupt` 经 `finish` 映射为 `StoreCorrupt("text replay")` 或 `StoreCorrupt("tree replay")`。查询错误先由适配器保存原 `StoreError`，经内核返回后还原。P2b 的 `Rows::required` 对缺行报表名，E 组观察到 `StoreCorrupt("reach_R_op")`。

## 加载保留的步骤

| 规格行 | 位置 | 分类 |
|---|---|---|
| `dag_log` 范围、连续 `seq`、正文目标匹配 | `engine::scan_log`，含受检 `seq` 递增 | 存储完整性 |
| 规则前缀、版本、文法和 ID | `kept_body`、`Versions::stored_admitted`、`parse_admitted` | 解码 |
| 载荷类型匹配 DAG | `text_event`、`tree_event`，类型错误返回 `StoreCorrupt` | 解码 |
| `Text` 的总量 | `Text::next_totals` 的 `checked_add`、`load_text` 的成功后更新，溢出返回 `CounterOverflow` | 物化 |
| 与 `Limits` 比较 | 仅在首接纳的 `Text::apply` | 接纳配额，移出加载 |
| `docs.next_seq` 对照实际事件数 | `check_docs_sequence` | 存储完整性 |

## 计数与实现选择

| 计数 | 计数点 |
|---|---|
| `replica_load_frames` | 沿用 P2b，在扫描读出一行时加一 |
| `kernel_replay` | 沿用 P2b 命名，在实际普通内核调用处，仅活动加载范围收集 |
| `stored_row_predicates` | `stage3` 调用 `check_static` 前，仅活动加载范围收集 |
| `kernel_judgments`、`kernel_past_walk_steps`、`replay_past_questions` | 每个加载结束时读取内核 `replay_counters()`，合计 judgments、四种 walk source 和 questions，也记录返回错误的加载 |
| `trusted_replay` | 两处 `apply_admitted` 调用前 |
| `replay_past_index_reads` | 适配器记录 R op 行和节点读取，包括遇到的缺行 |

计数沿用句柄级 `Observations` 和线程本地加载范围。`testkit` 的 `Options::a3_counting` 允许从 open 的第一轮加载收集，默认关闭。选择在 `testkit/profile.rs` 分相计时，并让普通 `apply` 基线共用范围扫描。D 组和 C2 的准备阶段在一笔测试事务中经过正常入账引擎，保留每条签名帧的接纳检查。E 组的单行写入由测试辅助函数在其独立事务中进行。

## 四个加载入口

每行的六个零为 `stage_reruns`、`walk_visits`、`kernel_replay`、`stored_row_predicates`、`kernel_judgments`、`kernel_past_walk_steps`。这些见证的 R 查询数和索引行读数也都是零。

| 正向测试 | 已读行数 | `trusted_replay` 增量 | A3 |
|---|---:|---:|---|
| `trusted_site_open`，加载含模拟规则 2 的树，V1 入站已禁用 | 2 | 2 | 六项均为 0 |
| `trusted_site_failed_trial`，先接纳临时树操作，再以截断帧触发回滚 | 1 | 1 | 六项均为 0 |
| `trusted_site_read`，通过 `Store::text` | 1 | 1 | 六项均为 0 |
| `trusted_site_judge`，首接纳前加载文档 | 1 | 1 | 六项均为 0 |

## D、E、F

- **D** 对单文档和树各测 1,000、10,000、100,000 条接纳记录。两种历史都有分叉、汇合、Undo、使 Undo 失效的 Revert、再次 Revert 及线性后缀。普通 `apply` 从相同帧逐条构建参考副本，比较带 ID 和作者的可见字符、撤销与控制状态、frontier、统计量、整个 `MoveTree`，并比较两种 DAG 的后续追加与追加后状态。另写入一条树名为 `.` 的帧，普通解码返回 `InvalidName`，可信加载实际物化出该节点。
- **E** 用真实存储和单行修改。每个腐坏案例在同一个句柄上读两次，断言相同错误。范围内的末行改动连续两次读到 `ab!`，并显式验证新的 `OpId`。
- **F** 在 P2b 原有的三档混合历史上增加加载断言，保留治理链、分叉签名者、分叉与汇合、跨文档授权依赖、唤醒、锚和原索引界限。三档文档追加各加载 104、554、5,054 行。仓库、树和锚追加加载行数为零。唤醒 12 条的用例加载空的新文档。F 的历史无控制操作，R 加载问答和索引行读均为零。

| E 用例 | 读结果 |
|---|---|
| `trusted_corrupt_truncated_frame` | `StoreCorrupt("kept frame")` |
| `trusted_corrupt_body_grammar` | `StoreCorrupt("stored op body")`，完整帧的正文有尾字节 |
| `trusted_corrupt_wrong_dag` | `StoreCorrupt("DAG replay sequence")`，正文目标与键不一致 |
| `trusted_corrupt_seq_gap` | `StoreCorrupt("DAG replay sequence")`，删除首行保留下一行 |
| `trusted_corrupt_missing_parent` | `StoreCorrupt("text replay")` |
| `trusted_corrupt_delete_past_end` | `StoreCorrupt("text replay")`，在 `ab` 中从位置 1 删除 2 字符 |
| `trusted_corrupt_revert_primary` | `StoreCorrupt("text replay")`，目标为 Insert |
| `trusted_corrupt_revert_outside_past` | `StoreCorrupt("text replay")`，Undo 只经 `auth_deps` 可达 |
| `trusted_corrupt_missing_r_row` | `StoreCorrupt("reach_R_op")`，撤销候选缺行 |
| `trusted_corrupt_extra_row` | `StoreCorrupt("docs sequence")` |
| `trusted_corrupt_in_range_last_insert` | 成功，因果尾行在正文末尾的单字符 `界` 改为 `!` |

零重校验依据是加载路径执行表中步骤、内核的结构守卫和索引查询。D 和 F 量到零重校验，负对照验证计数或相应断言会对错误路径失败。可读但内容错误的 R 行、host 的正式停机和热冷对照依规格留在 P2d。

## 验收

每条命令的原始输出和退出码见 [验收原始记录](acceptance.log)。下表统计各命令的全部测试二进制和 doc-test 结果。

| 命令 | 通过 | 失败 | 忽略 | 退出码 |
|---|---:|---:|---:|---:|
| [`cargo fmt --all --check`](01-fmt.log) | — | — | — | 0 |
| [`cargo clippy --locked --workspace --all-targets -- -D warnings`](02-workspace-clippy.log) | — | — | — | 0 |
| [`cargo test --locked --workspace`](03-workspace-test.log) | 644 | 1 | 6 | 101 |
| [`cargo test --locked -p deve-ledger -- --include-ignored`](04-ledger-default.log) | 111 | 0 | 0 | 0 |
| [`cargo build --locked -p deve-model --target wasm32-unknown-unknown`](05-model-wasm.log) | — | — | — | 0 |
| [`cargo clippy --locked -p deve-ledger --all-targets --features store -- -D warnings`](06-store-clippy.log) | — | — | — | 0 |
| [`cargo check --locked -p deve-ledger --lib --no-default-features --features store`](07-store-check.log) | — | — | — | 0 |
| [`cargo test --locked -p deve-ledger --features store,testkit -- --include-ignored`](08-store-all.log) | 243 | 1 | 0 | 101 |
| [`set -o pipefail`](09-pipefail.log) | — | — | — | 0 |
| [`cargo tree --locked -p deve-ledger --no-default-features --features store -e normal,build,features -i deve-ledger -i deve-crdt --prefix none \| awk '/feature "testkit"/ { found = 1 } END { exit found }'`](09-testkit-off.log) | — | — | — | 0 |
| [`cargo tree --locked -p deve-ledger -e normal,build --prefix none \| awk '$1 == "redb" { found = 1 } END { exit found }'`](10-redb-off.log) | — | — | — | 0 |
| [`cargo test --locked -p deve-crdt --all-features -- --include-ignored`](11-crdt-all-features.log) | 304 | 0 | 0 | 0 |
| [`cargo test --locked --release -p deve-crdt --all-features trusted`](12-crdt-trusted.log) | 53 | 0 | 0 | 0 |
| [`cargo test --locked --release -p deve-crdt --all-features trusted -- --list`](12-crdt-trusted-list.log) | — | — | — | 0 |
| [`cargo clippy --locked -p deve-crdt --all-targets --all-features -- -D warnings`](13-crdt-clippy.log) | — | — | — | 0 |
| [`cargo build --locked -p deve-crdt --target wasm32-unknown-unknown`](14-crdt-wasm.log) | — | — | — | 0 |
| [`cargo test --locked --release -p deve-ledger --features store,testkit trusted`](15-ledger-trusted.log) | 16 | 0 | 0 | 0 |
| [`cargo test --locked --release -p deve-ledger --features store,testkit trusted -- --list`](16-ledger-trusted-list.log) | — | — | — | 0 |

**全量验收未通过。** 既有 `reachability::group_c_shadow_has_no_effect_on_a3_counters` 在 crate 的 tests/reachability/mod.rs:605 断言 `kernel_replay == 1`。r5 要同一个加载的普通回放为 0，该用例中的一条回放现由 `trusted_replay` 记录。交接又限制既有测试的修改范围，旧断言留待授权。可复现证据见 [定位输出](existing-shadow-mismatch.log)。

两条原命令在失败套件之后停止。其余目标补跑均退出 0。[工作区向量](extra-workspace-tail-vectors.log) · [模型和原型基准](extra-workspace-tail-packages.log) · [工作区文档](extra-workspace-docs.log) · [store 向量](extra-store-tail-vectors.log) · [store 文档](extra-store-docs.log)

两套 release 过滤与 D、P0 测量使用 Cargo `release`，`overflow-checks = false`，配置来源见 [环境记录](environment.log)。release 的 `deve-crdt` 选中并运行 53 项，release 的 `deve-ledger` 选中并运行 16 项，ledger 的 debug 过滤也选中并运行 16 项。测试名从相应的 `--list` 逐个与运行结果核对。

Ledger 的 release 逐项结果

```text
test cold_replay::corruption::trusted_corrupt_body_grammar ... ok
test cold_replay::corruption::trusted_corrupt_extra_row ... ok
test cold_replay::corruption::trusted_corrupt_seq_gap ... ok
test cold_replay::corruption::trusted_corrupt_wrong_dag ... ok
test cold_replay::corruption::trusted_corrupt_delete_past_end ... ok
test cold_replay::history::trusted_parse_skips_static_predicates ... ok
test cold_replay::corruption::trusted_corrupt_missing_parent ... ok
test cold_replay::corruption::trusted_corrupt_missing_r_row ... ok
test cold_replay::corruption::trusted_corrupt_revert_outside_past ... ok
test cold_replay::corruption::trusted_corrupt_revert_primary ... ok
test cold_replay::corruption::trusted_corrupt_in_range_last_insert ... ok
test cold_replay::corruption::trusted_corrupt_truncated_frame ... ok
test cold_replay::trusted_site_judge ... ok
test cold_replay::trusted_site_failed_trial ... ok
test cold_replay::trusted_site_read ... ok
test cold_replay::trusted_site_open ... ok
```

Ledger 的 debug 逐项结果

```text
test cold_replay::corruption::trusted_corrupt_delete_past_end ... ok
test cold_replay::corruption::trusted_corrupt_body_grammar ... ok
test cold_replay::corruption::trusted_corrupt_seq_gap ... ok
test cold_replay::corruption::trusted_corrupt_missing_parent ... ok
test cold_replay::corruption::trusted_corrupt_wrong_dag ... ok
test cold_replay::corruption::trusted_corrupt_in_range_last_insert ... ok
test cold_replay::corruption::trusted_corrupt_extra_row ... ok
test cold_replay::corruption::trusted_corrupt_revert_outside_past ... ok
test cold_replay::corruption::trusted_corrupt_truncated_frame ... ok
test cold_replay::corruption::trusted_corrupt_revert_primary ... ok
test cold_replay::corruption::trusted_corrupt_missing_r_row ... ok
test cold_replay::history::trusted_parse_skips_static_predicates ... ok
test cold_replay::trusted_site_failed_trial ... ok
test cold_replay::trusted_site_judge ... ok
test cold_replay::trusted_site_read ... ok
test cold_replay::trusted_site_open ... ok
```

CRDT 的 release 逐项结果

```text
test text::egwalker::control::tests::trusted_defensive_cascade_and_counts ... ok
test text::egwalker::doc::tests::trusted_doc_delete_across_the_end ... ok
test text::egwalker::doc::tests::trusted_doc_positions_past_the_end ... ok
test text::egwalker::store::tests::trusted_defensive_store_indexes ... ok
test text::egwalker::walker::tests::trusted_defensive_delete_targets ... ok
test text::egwalker::walker::tests::trusted_defensive_effect_flips_of_a_delete ... ok
test text::egwalker::walker::tests::trusted_defensive_event_numbering ... ok
test text::egwalker::walker::tests::trusted_defensive_flips_of_a_control_op ... ok
test text::egwalker::walker::tests::trusted_defensive_prepare_counts_outside_the_state ... ok
test text::egwalker::walker::tests::trusted_defensive_record_lookup ... ok
test text::egwalker::walker::tests::trusted_defensive_record_splits ... ok
test text::egwalker::walker::tests::trusted_defensive_shift_insert_state ... ok
test trusted::trusted_counts_text_oracle ... ok
test trusted::trusted_counts_text_cover ... ok
test trusted::trusted_counts_tree_sources ... ok
test trusted::trusted_counts_text_revert_k_star_boundary ... ok
test trusted::trusted_dropped_v4_past ... ok
test trusted::trusted_point_contribute_underflow ... ok
test trusted::trusted_point_count_targets_insert_absent ... ok
test trusted::trusted_point_prepare_flips_insert_absent ... ok
test trusted::trusted_retained_reinsert_at_end ... ok
test trusted::trusted_point_shift_moving_control ... ok
test trusted::trusted_past_error_passes_through ... ok
test trusted::trusted_rows_text_capacity ... ok
test trusted::trusted_range_rebuild ... ok
test trusted::trusted_range_kept_walker ... ok
test trusted::trusted_text_count_targets_underflow ... ok
test trusted::trusted_range_fast_path ... ok
test trusted::trusted_text_revert_outside_past ... ok
test trusted::trusted_rows_text ... ok
test trusted::trusted_rows_tree ... ok
test trusted::trusted_text_shift_after_incorrect_cover ... ok
test trusted::trusted_text_walker_paths_forced ... ok
test trusted::trusted_tree_cycles ... ok
test trusted::trusted_questions_are_candidates_or_targets ... ok
test trusted::trusted_tree_filtered_histories ... ok
test trusted::trusted_tree_revert_cross_branch ... ok
test trusted::trusted_tree_revert_later_lamport ... ok
test trusted::trusted_tree_revert_no_target ... ok
test trusted::trusted_tree_undo_empty_cover ... ok
test trusted::trusted_tree_continuation_through_apply ... ok
test trusted::trusted_watchdog_negative_control ... ok
test trusted::trusted_fixtures_in_every_order ... ok
test trusted::trusted_parent_closed_subsets ... ok
test trusted::trusted_text_continuation_through_apply ... ok
test trusted::trusted_generator_covers_every_defect ... ok
test trusted::trusted_text_filtered_histories ... ok
test trusted::trusted_tree_equals_apply_on_random_histories ... ok
test trusted::trusted_tree_invalid_sequences ... ok
test trusted::trusted_text_prefix_then_apply ... ok
test trusted::trusted_text_invalid_sequences ... ok
test trusted::trusted_text_equals_apply_on_random_histories ... ok
test trusted::trusted_watchdog_control_never_finishes - should panic ... ok
```

## 负对照

| 组 | 临时改动 | 捕捉位置 | 退出码 |
|---|---|---|---:|
| D | 文档加载改经 `Text::apply` | `cold_load_1k` 在普通回放计数断言处见 1000，预期 0 | 101 |
| E | `IndexedReplayPast::finish` 对错误结果执行 `unwrap` | `trusted_corrupt_delete_past_end` 到达 `replay.rs` 的 unwrap，debug 和 release 同样失败 | 两次 101 |
| F | 加载解码改走 `decode_kept` | `group_f_1k` 在静态谓词计数断言处见 104，预期 0。点号行用例在 open 收到 `StoreCorrupt("stored op body")` | 两次 101 |

三个对照恢复后的 SHA-256 均与修改前相等。每组的实际 diff 和日志在下表。

| 对照 | 修改前与恢复后的 SHA-256 | 证据 |
|---|---|---|
| D | `6890a0deaeb7598056051144f80f02036bb6c68bda720c4d6486b82ef565c30a` | [diff](negative-D.diff) · [输出](negative-D.log) |
| E | `a1564a93f3f07845ecdb041bf85d87ec74f173bafb08ddff9586366b3fc3ae8e` | [diff](negative-E.diff) · [输出](negative-E.log) |
| F | `6890a0deaeb7598056051144f80f02036bb6c68bda720c4d6486b82ef565c30a` | [diff](negative-F.diff) · [输出](negative-F.log) |

## Release 测量

Rust 1.97.0，aarch64-apple-darwin，Apple M6，macOS 27.2.1（26B7131），redb 5.0.0，`store,testkit`。每种路径三个样本，按交替顺序从同一已接纳日志重建新副本。保留 OS 页缓存，后台另有验收进程。P0 初测的总耗时在并行验收期间波动较大，表使用复测结果。表以毫秒给出各分项的中位数，计时区间从 redb 读表打开后开始。总时含范围扫描、完整性检查和计时开销。普通路径物化列包含普通 `apply` 的判定与过去遍历，可信路径物化列扣除了索引查询时间。索引时间包含候选状态的 primary read，逻辑索引读单独按 op 行与 trie 节点计数。

| 历史 | DAG | 行数 | 路径 | 总计 ms | 解码 ms | 物化 ms | 索引 ms | 每载入问/读 | 每 Undo 问/读 | Undo ms |
|---|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| D | 树 | 100,000 | 可信 | 604.9327 | 519.7311 | 75.9575 | 0.0094 | 3/4 | 1/2 | 0.0064 |
| D | 树 | 100,000 | `apply` | 624.8174 | 534.8457 | 80.8506 | 0.0000 | 0/0 | 0/0 | 0.0024 |
| D | 文档 | 100,000 | 可信 | 556.8705 | 509.3761 | 38.7933 | 0.0243 | 2/3 | 1/2 | 0.0211 |
| D | 文档 | 100,000 | `apply` | 588.6812 | 531.0557 | 40.7685 | 0.0000 | 0/0 | 0/0 | 0.0036 |
| D | 树 | 10,000 | 可信 | 53.1005 | 47.4427 | 4.9236 | 0.0050 | 3/4 | 1/2 | 0.0049 |
| D | 树 | 10,000 | `apply` | 51.8867 | 46.7670 | 4.4450 | 0.0000 | 0/0 | 0/0 | 0.0024 |
| D | 文档 | 10,000 | 可信 | 53.1897 | 49.3087 | 3.0310 | 0.0049 | 2/3 | 1/2 | 0.0073 |
| D | 文档 | 10,000 | `apply` | 52.3106 | 48.7133 | 2.9133 | 0.0000 | 0/0 | 0/0 | 0.0030 |
| D | 树 | 1,000 | 可信 | 6.3053 | 5.7247 | 0.4762 | 0.0033 | 3/4 | 1/2 | 0.0040 |
| D | 树 | 1,000 | `apply` | 6.1094 | 5.5759 | 0.4542 | 0.0000 | 0/0 | 0/0 | 0.0027 |
| D | 文档 | 1,000 | 可信 | 6.0695 | 5.6075 | 0.3788 | 0.0029 | 2/3 | 1/2 | 0.0057 |
| D | 文档 | 1,000 | `apply` | 6.1690 | 5.6792 | 0.4042 | 0.0000 | 0/0 | 0/0 | 0.0042 |
| C2-k0 | 文档 | 160,702 | 可信 | 1665.0750 | 1062.6066 | 543.8628 | 0.0000 | 0/0 | 0/0 | 110.2094 |
| C2-k0 | 文档 | 160,702 | `apply` | 1624.6037 | 1049.3424 | 526.9870 | 0.0000 | 0/0 | 0/0 | 106.0779 |
| C2-k10000 | 文档 | 170,702 | 可信 | 1813.8191 | 1150.2415 | 579.8410 | 0.0000 | 0/0 | 0/0 | 128.8238 |
| C2-k10000 | 文档 | 170,702 | `apply` | 1899.8724 | 1207.0377 | 614.4422 | 0.0000 | 0/0 | 0/0 | 127.3075 |

P0 使用与 B6/P0 相同 SHA-256 的 C2 正文轨迹，按原依赖、作者和事务划分转换为实际签名帧，验证 C2 末文与原轨迹一致。最老存活字符的插入序号为 22，删除位于正文位置 507,564。比较零输入控制和 10,000 个位置 0 的插入。两次 Undo 各重建一次，重放 160,679 与 170,679 条，恢复原字符，A3 计数为零。

[D 原始样本](measurement-d.log) · [D 3 项列表](measurement-d-list.log) · [P0 1 项列表](measurement-p0-list.log) · [F 3 项列表](extra-f-counters-list.log) · [P0 复测样本](measurement-p0-repeat.log) · [P0 初测样本](measurement-p0.log) · [F 原始计数](extra-f-counters.log) · [工作树文件校验值](working-tree.sha256)

本轮按交接留在工作树。合并前的跨模型审查由后续流程执行。
