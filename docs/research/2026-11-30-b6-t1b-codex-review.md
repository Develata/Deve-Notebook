# B6.7 kernel change output: cross-model review (2026-11-30)

- **Reviewer:** codex-reviewer, with Codex gpt-6.2-astra at effort `high`, in a read-only sandbox. It ran 394 s and exited 0.
- **Scope:** `b6/t1b` `11fdc511d..1b86eb0a7`, which adds `EgWalkerText::apply_reporting` and `VisibleChange`, with tests. The contract is `docs/work/1b-b6.md` B6.7 at `a82fccb84`.
- **Verdict: BLOCK.**
  - The reviewer found no history that gives a wrong viewer text, ID or author, and no `Err` that leaves a visible effect.
  - It reported two blockers:
    1. `Revert` of an `Undo` re-shows k characters through k `reinsert` log entries, and each costs an `event_of_char` lookup at conversion. That is Θ(k log |G|) for one public edit, against the contract's cost bound.
    2. The contract's C2 check, viewer text equal to `endContent` from reported changes alone, is missing.
  - It also reported three should-fix items: test each maximal run independently; narrow the API docs on coalescing control ops; count error paths at the stage where they fail.
- **Verified by the reviewer:**
  - the exhaustive path counts match the pinned ones;
  - `Doc` grows from 136 to 160 bytes;
  - plain `apply` gains one branch per edit and no heap.

## Verbatim

**BLOCKER — `b6/t1b@1b86eb0a7` 暂不应合入 `deve-crdt`。** 我核对了指定的四文件差异和 `a82fccb84` 的 B6.7 原文。没有找到导致 viewer 文本、字符 ID 或作者错误的实际历史，也没有找到返回 `Err` 后残留可见修改的路径。阻止合入的是一项可构造的成本违约，以及缺少 C2 增量回放验收。

### 发现

1. **BLOCKER** — **一次公开的 `Insert` 可以触发 `k` 次二分查找。** 同一作者和 intent 顺序追加 `k` 个单字符，随后 `Undo` 整个 intent，再 `Revert` 该 `Undo`。最后一步从空文档恢复全部字符，最终报告一个位置为 0、长度为 `k` 的 `Insert`。但 walker 的记录只能在 `a.op == b.op` 时合并，所以这次恢复调用 `reinsert` 共 `k` 次。`report` 对每条原始日志先分配 `Vec`、调用 `push_chars` 和 `event_of_char`，然后才合并输出。仅报告转换就花费 `Θ(k log |G|)` 查找时间，超过 B6.7 对这一个公开编辑约定的 `O(k + log |G|)`；普通 `apply` 的控制传播成本另计。最小修复是把 walker 已知的原插入事件索引 `r.op` 随恢复日志传递，新插入使用当前事件索引，提交后直接按索引解码。用上述历史对转换阶段的查找次数作断言。[walker.rs:418](../../crates/deve-crdt/src/text/egwalker/walker.rs:418) · [walker.rs:1104](../../crates/deve-crdt/src/text/egwalker/walker.rs:1104) · [egwalker.rs:683](../../crates/deve-crdt/src/text/egwalker.rs:683) · [store.rs:411](../../crates/deve-crdt/src/text/egwalker/store.rs:411)

2. **BLOCKER** — **缺少 C2 的 `viewer == endContent` 验收。** 指定规范 `a82fccb84:docs/work/1b-b6.md:319` 把这项列为内核门槛。当前 C2 基准逐事件调用普通 `apply`，最后从 `replica.visible()` 取文本。即使某个 C2 事件漏报一次删除，旧基准仍可能通过，而只消费增量的 viewer 会多一个字符。当前提交中没有找到通过 `apply_reporting` 完成这项检查的入口或结果，因此 C2 的增量最终文本仍未验证。最小修复是复用已有 C2 转换器和固定 SHA-256，从空 viewer 开始只消费报告，最后逐字符比较 `endContent`，并保留该候选提交的运行结果。[measure.rs:345](../../crates/deve-proto-bench/src/measure.rs:345) · [measure.rs:360](../../crates/deve-proto-bench/src/measure.rs:360) · [traces.sha256:5](../../crates/deve-proto-bench/traces.sha256:5)

3. **SHOULD_FIX** — **测试不能独立保证每个最大连续目标段只报一次。** 插入 `abc`，然后并发地在位置 2 插入 `x`、删除原来的 `abc`，先交付插入。删除前是 `abxc`，目标只有 `ab`、`c` 两段。假设实现错误地报告三个 `(pos,len)`：`(0,1), (2,1), (0,1)`，回放为 `abxc → bxc → bx → x`。终态正确、总长度为 3，现有相邻对检查也全部通过。**当前实现本身满足这条要求**：普通删除沿 prepare 序列从左到右访问目标，已经隐藏的目标不产生编辑，同一可见段的后续删除落在同一位置并被合并。最小修复是在 `report_ok` 中按删除前后的 `CharId` 独立统计消失字符的最大连续段数，断言等于报告数。[text_reporting.rs:372](../../crates/deve-crdt/tests/text_reporting.rs:372) · [text_reporting.rs:401](../../crates/deve-crdt/tests/text_reporting.rs:401) · [walker.rs:861](../../crates/deve-crdt/src/text/egwalker/walker.rs:861)

4. **SHOULD_FIX** — **公开文档对控制操作的合并作了过强承诺。** 同一 intent 先在 0 插入 `a`，再在 0 插入 `b`，随后 `Undo`、`Revert`。恢复按字符编号进行，依次报告 `Insert(0,"a")`、`Insert(0,"b")`，可等价写成 `Insert(0,"ba")`。现有条件只合并向右追加，所以保留两条。结果符合 B6.7 对控制操作的约定，却违反 API 文档的 “no two consecutive changes make one”。最小修复是收窄文档，写明实际合并规则，无须为控制操作增加前插拷贝。[egwalker.rs:645](../../crates/deve-crdt/src/text/egwalker.rs:645) · [egwalker.rs:695](../../crates/deve-crdt/src/text/egwalker.rs:695)

5. **SHOULD_FIX** — **错误路径计数记在了后续成功事件上。** 例如空目标 `Revert` 在 `prepare_event` 就返回 `InvalidRevert`，测试却根据随后合法控制事件是否重建，给 `ControlRebuilt` 或 `ControlReused` 的错误计数加一。容量错误同样发生在控制状态选择之前。拒绝前后的状态比较有效，但这些计数不能证明错误执行过对应控制路径。最小修复是按实际拒绝阶段计数，另行保留成功事件的六类路径覆盖。[text_reporting.rs:478](../../crates/deve-crdt/tests/text_reporting.rs:478) · [text_reporting.rs:533](../../crates/deve-crdt/tests/text_reporting.rs:533) · [egwalker.rs:892](../../crates/deve-crdt/src/text/egwalker.rs:892)

### 已核实的语义与内存

- **日志和回滚。** 快路径、kept walker、重建后的新事件都经 `Doc::insert/delete` 修改字符序列。历史重建回放传 `None`；实时控制操作经 `Effect` 调用 `delete/reinsert`；retained 和 clearing 只移动或丢弃 walker。`boundary` 的拆段及删除后的并段保留字符序列。所有可返回的错误均在实时文档编辑前发生；kept walker 的回移恢复逻辑状态，内部 B 树节点布局沿用普通 `apply` 已有的约定。[egwalker.rs:935](../../crates/deve-crdt/src/text/egwalker.rs:935) · [egwalker.rs:1173](../../crates/deve-crdt/src/text/egwalker.rs:1173) · [egwalker.rs:1256](../../crates/deve-crdt/src/text/egwalker.rs:1256)
- **字符和位置。** 转换发生在 `store.push` 之后。`push_chars` 从原插入事件读取 ID 和作者，按事件起点计算 offset，并跨存储块累计。与基线的 `visible()` 逐段比较，原循环及输出预分配均保留，未发现行为或渐近成本回归。已实现的每一种成对合并都保持顺序语义，因此级联也保持语义。单侧报错作者会被完整 `VisibleChar` 比较抓住；若报告和 `visible()` 共享同一归属错误，原有三作者测试还会按原始事件独立核对。[egwalker.rs:717](../../crates/deve-crdt/src/text/egwalker.rs:717) · [egwalker.rs:1271](../../crates/deve-crdt/src/text/egwalker.rs:1271) · [text_differential.rs:493](../../crates/deve-crdt/tests/text_differential.rs:493)
- **普通 `apply` 和内存。** 在本机 `aarch64-apple-darwin` 上，用两个提交的源码核对 `size_of::<Doc>()`，结果为 **136 → 160 字节**。普通 `apply` 的日志为 `None`，每次文档编辑多一次条件检查，不为日志分配堆空间。报告调用每次从 `Vec::new()` 开始，`take_log()` 后字段恢复为 `None`，局部日志在返回时释放；大日志的 capacity 不留在副本中。调用者的外层 `changes` 经 `clear()` 保留自己的 capacity。[doc.rs:74](../../crates/deve-crdt/src/text/egwalker/doc.rs:74) · [doc.rs:104](../../crates/deve-crdt/src/text/egwalker/doc.rs:104) · [egwalker.rs:658](../../crates/deve-crdt/src/text/egwalker.rs:658)

### 验证范围

只读运行了工作区已有的 `deve-crdt` debug 测试二进制，**245 项通过，0 项失败**。其中 reporting 的 30 项在 debug、release 均通过，release 的单键计时另行运行通过。成功事件覆盖快路径、kept、重建、控制复用、控制重建和无优化模式；`ControlReused` 把 kept 与 retained 合并计数。实际穷举交付路径与原测试固定值一致：普通文本 1–3 事件分别为 **24、1,752、208,368**，4 事件共 **436,824**；含控制操作的 2–4 事件分别为 **72、16,416、3,067,920**。[text_reporting.rs:251](../../crates/deve-crdt/tests/text_reporting.rs:251) · [exhaustive.rs:651](../../crates/deve-crdt/tests/exhaustive.rs:651) · [exhaustive.rs:1156](../../crates/deve-crdt/tests/exhaustive.rs:1156)

**NEEDS_VERIFICATION** — `cargo fmt --all --check`、使用已有缓存的 workspace Clippy 和 `cargo test --workspace --no-run` 均通过。单独执行默认配置的 `cargo test --offline --locked -p deve-crdt` 被只读的 `.cargo-build-lock` 拒绝。本次没有从干净目录重建并执行完整 workspace 测试，也没有运行默认忽略的 `tree_undo_every_history_of_u11_bound`。修复后仍需在可写构建目录对最终提交运行仓库门槛和 C2 增量回放。工作树保持干净。[AGENTS.md:17](../../AGENTS.md:17)
