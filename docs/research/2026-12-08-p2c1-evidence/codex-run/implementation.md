# P2c-1 实施记录

> 历史记录。现行范围与状态见 [work/2-s1.md](../../../work/2-s1.md)。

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
