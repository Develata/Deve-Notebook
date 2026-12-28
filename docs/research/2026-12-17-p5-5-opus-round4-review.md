> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Review of `ec7bf239a..6458742df` (`c0af1624f`, `deve-ledger` `Reader::request_detail_page`; `6458742df`, `deve-core`), Codex-authored, by a fresh Opus subagent: the review the owner's boundary widening requires for the ledger addition. PASS, no blocker. SHOULD_FIX 1 and 2 were fixed by Codex in `7067aab9e` (`command_request_detail_page_detects_corrupt_inline_chunks`; `views_replay_heads_match_decoded_direct_parents`, each with a mutation check); SHOULD_FIX 3 is the implementation record. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

**结论：PASS。** 两个提交按读码审查都没有发现 BLOCKER。按要求我没有构建，也没有跑任何测试，所以测试是否通过没有验证。另有 3 条 SHOULD_FIX，其中最关键的一条是"inline chunk 先校验再屏蔽"这条路径没有测试钉住。

## 已核实的正确性要点

**`request_detail_page`（crates/deve-ledger/src/store/requests.rs）**
- **只开一个读事务**：`Reader::request_detail_page` 只调一次 `read_txn`；`Engine::request_detail`（read.rs）只调它一次，旧的两次 `request_page` 读法已删除。
- **检查顺序不变**：顺序是 key、digest、terminal、fingerprint、page，屏蔽放在全部检查和 chunk 校验之后（:668）。
- **屏蔽规则与规约一致**：ops 第 0 页返回 `NoSuchPage`；`detail_bytes <= 65,536` 时 detail 各页都返回 `NoSuchPage`。它与旧引擎的过滤等价：旧做法是"第 0 页不足 64 KiB 就屏蔽，正好满页则再读第 1 页"。
- **inline 谓词**：detail 的判断 `detail_is_inline`（:230）由 `receipt()` 和屏蔽共用。
- **`request_page` 行为不变**：只是变成以 `PageScope::All` 调用 `read_page`。

**`replay_heads`（crates/deve-core/src/version.rs:136）**
新旧结果集合相等，前提是同一 target 中，可见成员的 R 路径不会经过不可见或不在 closure 内的 op。以下四条事实保证这一点：
- R 的依赖就是 `op.parents`，L 的依赖是 parents 加 auth_deps（`reach/disk.rs:67`）。所以 closure_L 对 R-parents 向下封闭。
- stage 9 规则（`views.rs:47-58`）对所有 Doc/Tree op 都要求 parent 同 target，且 `branch_visible(parent.branch, op.branch)`。所以可见性对 R-parents 向下封闭。
- height 由全部依赖计算，parents 也在其中（`engine.rs:554`）。所以 R 祖先的 height 严格更低，同 height 的 op 互不覆盖，`peers` 的延迟并入是正确的。
- 集合 S 向下封闭时，"只移除直接父节点"和"移除所有 R 祖先"得到同样的极大元。

由此结果相同。"只经另一分支的 op 才到达"的情形仍留在 closure 中，已有测试 `views_closure_crosses_invisible_dependencies` 覆盖。返回值经 `Frontier`（BTreeSet）归一，因此 `Vec` 的顺序不影响结果。

## ledger 测试是否真是差分测试
- **屏蔽写错**：能抓到。长度取 0、1、65,535、65,536、65,537、131,072、131,073，ops 取 2,049 个（覆盖第 0 到 3 页），能抓到 `<` 与 `<=` 写混、屏蔽错页、detail 永远屏蔽等错误。另外 `inline_detail.is_some() == len <= 65_536` 把 `receipt()` 绑到同一边界。
- **检查顺序写错**：能抓到。第二个测试用 `[0;32]` 作 fingerprint，屏蔽若提前到任何一项检查之前，ops 第 0 页或 inline detail 的答案就会翻转（期望值分别是 `ReceiptChanged` 或 `RequestConflict`）。
- **`request_page` 被改**：这两个新测试抓不到，因为它们拿 `request_page` 作对照。真正钉住它的是现有的 `settlement/storage.rs:319-333`、`:387-399`，它们断言 ops 第 0 页和 inline detail 页返回 `Page(..)`，这条路径与 Reader 共用同一个函数。所以作为整体是覆盖的。

## SHOULD_FIX
1. **"先校验再屏蔽"未被测试钉住**（requests.rs:668）
   - 缺陷：没有任何测试在 inline chunk 损坏时调用 `request_detail_page`。把屏蔽挪到 `Tab::Chunks.open` 之前的变体能通过全部新测试。
   - 场景：ops 第 0 页的 chunk 版本字节或长度损坏，再调用 `request.detail(Ops, 0)`。现在返回 `Err(StoreCorrupt)`，变体返回 `NoSuchPage`，但测试不会失败。
   - 修复，二选一：
     - 在差分测试中加一行损坏 inline chunk 的用例，断言两个方法返回相同的 `Err`。
     - 或者先屏蔽再读，并删掉这条注释。理由是 `request_status` 已经校验过同一个 chunk。
   - 代价判断：这次校验不分配内存，只多一次 redb get 和最多 64 KiB 的长度/flag 检查，客户端请求被屏蔽的页本来就少见，所以成本合理。问题只在于这个行为没有被钉住。
2. **`replay_heads` 改写没有差分或性质测试**（version.rs:136-169）
   - 缺陷：任务要求结果"与之前完全相同"，本范围却没有新增针对它的测试。现有用例基本只是单 head 被替换，没有覆盖"多个 running heads 分处不同 height、后来的 op 只覆盖其中一部分"的情形，也就是 `swap_remove` 扫描和 `level` 冲刷这两段新逻辑。
   - 修复：在生成的 DAG 上加差分测试。可以把旧的直接父节点算法留作只在测试中使用的对照；或者断言 `project_base(tip, b, t).parents == cut.heads(t, b)`。
   - 同时在 version.rs:133 的注释里写明：等价性依赖 stage 9 的 parent 可见性不变量（BranchViolation/WrongParentDag）。
3. **边界扩大没有写进工作项**
   - 缺陷：docs/work/2-p5.md 的 P5-5 没有记录新增的公开 API `Reader::request_detail_page`、owner 的授权，以及授权附带的条件（差分测试 + 本次评审）。理由只出现在提交信息里。
   - 修复：在 P5-5 的边界或文档部分补一行，写明理由和测试名。

## NICE_TO_HAVE
- **ops 规则未共用**（requests.rs:668）：ops 的 inline 规则（`number == 0`）没有和 `receipt()` 的 `inline_page(.., 0)` 共用一个谓词，只有 detail 规则共用了。可以合成一个 `is_inline(section, number, terminal)`，两处一起用。
- **新测试未绑定**：`docs/acceptance/flows.toml` 的 `engine_request_detail` 行只绑定了引擎层测试；`command_request_detail_page_*` 和 `views_grants_rejects_unadmitted_frontier_head` 都没有绑定到任何行。
- **提交信息有夸大**：6458742df 写了"grants refuse an unadmitted head"，但 src 里没有 grants 的改动。这只是给已有的 `check_frontier` 行为补了测试，提交信息应如实写。
- **一事务断言只覆盖 Detail**：新增的快照计数（`snapshots == 1`）只在 `Section::Detail` 上断言，没有覆盖 Ops 页。
- **测试矩阵缺 Rejected receipt**：差分矩阵只有 Committed 记录，没有大 detail 的 Rejected receipt。
- **`len == 1` 夹具较脆**：`write_one_byte_detail`（details.rs:650）按偏移手改 header。它有运行时断言兜底，但增加了脆弱性，也没有覆盖新的边界类别。

## NEEDS_VERIFICATION
- **`replay_heads` 复杂度**：每个可见成员要对全部 running heads 逐个做 `covers_r`，每次是两次 `is_admitted` 加 reach 行查询。代价从原来的"每成员一次 op 解码"变成 O(n·W)，W 是 running heads 的宽度。宽目标（很多长期不合并的并发链）可能变慢；大载荷 op 因为不再解码则会变快。先判可见性再判 `contains` 是纯收益。建议在 P5-7 测量。
- **内存**：每页一次 `to_vec`，不超过 64 KiB；`heads`/`peers` 是 O(宽度)。按 768 MB 目标看没有问题。

## 未覆盖
- 没有编译或运行任何测试（`target/` 被占用），新测试能否通过、clippy 能否通过都没有验证。
- 没有逐一核对 `views_next_base_projections_and_scope_reuse` 是否真的读取 vectors.json（`inputs` 绑定）。
- 没有审查 reach 索引中 `covers` 的正确性本身。
- 没有审查 deve-proto-bench 的调用方，只确认了 `request_page` 的签名和行为没有变。
