# P2c-1 Claude-authored diff: codex-reviewer review

Reviewer: `codex-reviewer` (Codex CLI, `gpt-6.2-sol`, reasoning effort high, read-only sandbox), started 2026-12-07T19:38:54Z, exit 0. Under review: `bf747686c..6091228d3`, the Claude-authored commits `1c1fef0f5` and `6091228d3` (Codex's `bf747686c` shown as context, not under review). Cross-model: the author is Claude (Opus), the reviewer Codex. The report is in Chinese, verbatim below. Its links point into a scratch snapshot that no longer exists; the files are at `6091228d3`.

---

**PASS / no blocker** — 审查范围为 `bf747686c..6091228d3` 的第二作者差异。未发现运行时缺陷。组 E 的规范措辞、M1 的差分证据，以及最终提交的验收记录仍需补齐。

### 发现

- **SHOULD_FIX** — 组 E 的后续调用约定与测试不一致。规范要求同一句柄后续也返回 `StoreCorrupt`，但首次 `deliver` 返回错误后，现有 `run_delivery` 会将句柄标为停止，之后追加和读取都返回 `StoreStopped`。新测试正确锁定了现有行为。最小修复是把组 E 写成两条：读取发现 corrupt row 后可重复得到 `StoreCorrupt`，追加发现后首次返回 `StoreCorrupt`，后续调用返回 `StoreStopped`。 [组 E 规范](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/docs/work/2-p2c.md:212) · [现有停止逻辑](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/src/store/mod.rs:349)

- **SHOULD_FIX** — M1 尚未证明组 D 的状态差分能抓住错误的成员关系答案。两次 `cold_load` 都先在树的索引读取计数断言失败，尚未比较树状态，也未执行文档检查。当前记录证明了跳过索引读取会被抓住。最小修复是保留查询和计数，只把 `twin` 的 `false` 改为 `true`，分别记录树和文档的状态比较或加载失败。 [M1 记录](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/negative-controls.md:51) · [组 D 断言顺序](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/tests/cold_replay/history.rs:169)

- **NICE_TO_HAVE** — `trusted_replay` 的注释夸大了计数器的覆盖范围。直接调用内核 `apply` 可以绕过 store 包装器，此时由 `kernel_judgments` 抓住回归。解析失败的行也可能已计入 `replica_load_frames`，却尚未计入 `trusted_replay`。最小修复是注明 `trusted_replay` 统计调用尝试，并写明 `kernel_replay` 的包装器边界。 [计数器注释](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/src/store/testkit.rs:95) · [扫描与回放顺序](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/src/store/engine.rs:490)

- **NICE_TO_HAVE** — M2 覆盖了「已保存索引错误，内核返回 `Err`」，而本次 `finish` 新增的保护针对「已保存索引错误，内核返回 `Ok`」。当前内核会传播查询错误，所以回退到旧写法仍能保留 M2 所检查的错误。最小修复是为 `finish` 补一个直接测试，构造已保存的错误并传入 `Ok(())`。 [M2 记录](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/negative-controls.md:60) · [`finish`](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/src/store/replay.rs:27)

- **NEEDS_VERIFICATION** — 完整验收输出绑定 `1c1fef0f5`。`6091228d3` 的记录是负对照，两个新增 E 用例和修改后的 D 历史仍缺最终提交上的干净运行证据。补齐该提交的验收记录，尤其是 `trusted` 的 release `--list` 和逐名通过结果，以及单独运行组 D 的 release 路径。libtest 按测试全名做子串匹配，`trusted` 不会选中 `cold_load_*`。 [旧提交验收输出](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/acceptance-on-1c1fef0f5.out:1) · [验收规范](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/docs/work/2-p2c.md:269) · [rustc 测试过滤文档](https://doc.rust-lang.org/rustc/tests/index.html#filters)

### 五个问题的核查结果

1. **`1c1fef0f5` 的断言调整成立。** P2b 的合入记录明确要求 P2c-1 将普通回放归零。测试仍比较 shadow 开关两侧的完整计数，保留一帧加载断言，并要求这一帧计入 `trusted_replay`。建议在实施记录注明这是既有套件预期值的一处有意调整。 [P2b 合入记录](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/docs/work/2-p2b.md:415) · [Group C 测试](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/tests/reachability/mod.rs:588)
2. **`tree_apply` 的计数位置正确。** 仅活跃的 A3 加载作用域会累计普通 `apply`。`judge` 的树分支仍将同一事件交给同一内核，原样传回结果。关闭 `testkit` 后，Rust 会移除计数语句。 [树调用与包装器](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/src/store/engine.rs:457) · [加载计数作用域](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/src/store/testkit.rs:280) · [Rust 条件编译规范](https://doc.rust-lang.org/reference/conditional-compilation.html#the-cfg-attribute)
3. **`finish` 的四种组合均正确。** 已保存索引错误时，内核返回 `Ok` 或 `Err` 都交回原错误。无索引错误时，`Ok` 原样通过，`Err(LogCorrupt)` 映射到对应的 `StoreCorrupt`。 [实现](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/src/store/replay.rs:27)
4. **两个新增 E 用例都打到了目标路径。** 树用例在两次 `open` 中都要求精确的 `"tree replay"`。文档用例保留 `ops` 中已入账的父记录，让追加进入 `judge`，随后由加载发现越界删除。E 的两次 panic 负对照分别在缺父检查和删除越界处失败。注入行通过独立事务提交，失败的追加在提交前返回。 [新增用例](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/tests/cold_replay/corruption.rs:221) · [E 负对照](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/negative-controls.md:25) · [redb 5.0.0 事务提交文档](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.commit)
5. **`twin` 的正确答案为 `false`，重钉计数成立。** 两者共享 `(author, intent)`，而 `Undo` 的父闭包只包含左支。文本在 `Undo` 和第一次 `Revert` 时的 `k*` 都是长度为 1 的前缀，因此问两次 cover、一次目标。最后一次 `Revert` 合并全部头，目标位于前缀内，省掉一问。树询问两个 cover 候选和两个 `Revert` 目标。两个 cover 各读两条 R 索引行，直接父目标各读一条，因此文本是 **3 问 / 5 读**，树是 **4 问 / 6 读**。 [历史构造](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/tests/cold_replay/history.rs:11) · [文本成员关系边界](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-crdt/src/text/egwalker.rs:1436) · [R 索引读取路径](/private/tmp/claude-501/s/505631173050/scratchpad/p2c1-cr1/snap/crates/deve-ledger/src/store/reach/disk.rs:314)

**未覆盖** — 全程只读，未修改文件或重跑测试。已核对六个变更文件的 Git blob 哈希与差异目标一致，并核对负对照记录中的两个源码 SHA-256。最终提交的 100k 运行、release 测量、P0 轨迹和全量验收仍未验证。另一作者的实现仅核查了本差异依赖的路径。