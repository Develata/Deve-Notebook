# P2d-1 code review by Codex (gpt-6.2-sol, xhigh)

- Reviewer: `codex-reviewer`, read-only, no web search, on `e1133ef57` (base `8617a0b70`), 2026-12-10. A first run on the same commit was refused by OpenAI's content filter ("flagged for possible cybersecurity risk") with no review; this is the owner-approved reworded retry. Verdict **BLOCK**, one blocker. Kept verbatim (Chinese, as written); only the home directory is replaced by `~`.

---

**BLOCK。** 在 `e1133ef57` 上，`apply_reporting_checked` 会把一次合法、已提交的文本 `Undo` 报成 `LogCorrupt`。这个反例来自固定提交的源码和整数边界，可静态推出。本轮未修改文件、未联网、未构建或运行测试。

### 发现

- **BLOCKER** — `apply_reporting_checked` 把不同步骤的删除位置和长度相加，误判合法编辑溢出。令 `N = 2³¹`。先在位置 `0` 插入 `x`，再以同一作者和意图在位置 `0` 插入 `N` 个字符，最后 `Undo` 该意图。总共插入 `N + 1` 个字符，符合内核容量约束。`Undo` 按字符编号先删最早插入的 `x`，再删前面的 `N` 个字符，得到原始编辑 `Delete(N, 1)`、`Delete(0, N)`。旧入口将它们合法合并为 `Delete(0, N + 1)`。新入口在事件提交后，用 `max(pos) + sum(len) = 2N + 1` 拒绝编辑，返回 `"text reporting: deleted range"` 并清空编辑。调用方会按契约丢弃健康副本。最小修复是检查实际执行的删除合并算术，并用这两个合成编辑做回归测试，无需分配大文档。 [容量检查](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker/store.rs:493) · [按字符编号更新效果](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker/walker.rs:1183) · [报告入口](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:808) · [错误上界](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:838) · [旧合并逻辑](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:906)
- **SHOULD_FIX** — 等价性测试会漏掉查询顺序和拒绝前的多余查询。`asked_since` 会排序，属性测试也只对合法输入核对预期查询。若树的 checked `Revert` 改为逐目标交错执行查找和询问，`Revert([U, missing])` 会先询问合法目标 `U`，随后仍返回相同的 `InvalidRevert`。现有比较看不出差异。最小修复是用记录原始顺序、可返回指定 `LogCorrupt` 的源，断言这个用例在 checked 入口零查询，并断言 admitted 入口仍先询问 `U`、原样传回源错误。 [排序辅助函数](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/common/replay_past.rs:227) · [属性测试](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:323) · [两个入口的查询顺序](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/tree/moveop.rs:555)
- **SHOULD_FIX** — 续跑测试没有把生成的有效后续操作和定向 `Undo`、`Revert`、分叉送进文本报告入口。循环每轮先提交一个无效探针，再提交后续操作。奇数次固定走报告入口，故这些后续操作固定走普通 checked，最后的 `join` 才走报告入口。报告成功路径上的控制操作故障可以逃过该属性。此外，持续错误模式在**加载阶段**就可能改变后续成员答案，两组汇总的差异无法归因于加载后的错误。最小修复是单次翻转加载，克隆成功加载的副本，再配对运行两种后续源，并断言报告入口实际处理了控制操作。 [文本续跑分派](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1316) · [持续错误的条件](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1416) · [汇总断言](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1644)
- **SHOULD_FIX** — 树的损坏用例覆盖同一次调用里的 Lamport 拒绝。规范要求的证据还包括错误源先让副本加载成功、后来由 checked 入口发现损坏。这组用例从正常副本开始，只在最后一次判断注入错误。最小补齐是提供后续失败的用例，或记录树的类型、Lamport 和控制图不变量为何排除这类失败，请 owner 确认以该论证和现有守卫测试满足验收。 [树损坏用例](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1072) · [规范](~/gitclone/Deve-Notebook-p2d-crdt/docs/work/2-p2d.md:145)

### 静态核对结论

- 对照 `8617a0b70`，旧入口保留了 `cover`、`check_revert` 和 V4 的查找、短路及成员查询顺序。checked 拒绝在文档或树提交前返回，文本保留 walker 回退和清空编辑的行为。累计诊断计数会随调用更新。 [文本拒绝路径](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:1413) · [树分派](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/tree/moveop.rs:304)
- checked 不进入 `past_from`、`in_past`、`counted_closure` 或 `reaches_all`。文本沿用 P2c-0 的 `k*` 规则，前缀内由构造保证成员关系，前缀外询问 `ReplayPast`。`ReplayError`、`LogCorrupt` 字段、`ReplayPast` 签名及依赖未变。 [文本成员查询](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:1568) · [P2c-0 约定](~/gitclone/Deve-Notebook-p2d-crdt/docs/work/2-p2c.md:103) · [公开错误与 trait](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/replay.rs:6) · [依赖清单](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/Cargo.toml:11)
- 累计计数改变了账本冷加载读到的值。加载每次创建新副本，结束时读一次，因而现在能看到整个加载期间的查询和遍历。旧实现只保留最后一条操作的计数，例如会漏掉历史中段的控制操作。CRDT 现有消费者使用前后差值，或在纯 admitted 阶段断言累计量为零，门禁没有变弱。零遍历链测试同时要求 checked 恰好一问、walking 恰好走 `N−1` 步。三个 `replaying …` 用例分别断言具体错误，能区分越过末尾和到达末尾时仍有字符未删。 [账本加载](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-ledger/src/store/engine.rs:514) · [差值断言](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/trusted_replay.rs:240) · [链测试](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:713) · [三个重放用例](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:2005)

### 未覆盖

- **NEEDS_VERIFICATION** — 测试实际通过、watchdog 余量和负对照击穿结果。可在可写环境运行。 [验收命令](~/gitclone/Deve-Notebook-p2d-crdt/docs/work/2-p2d.md:288)

  ```bash
  cargo test --locked -p deve-crdt --all-features
  cargo test --locked --release -p deve-crdt --all-features apply_checked_
  cargo test --locked -p deve-ledger --features store,testkit --test store_reference cold_replay::history::cold_load_1k
  ```

- **NEEDS_VERIFICATION** — 固定提交的规范要求逐项 panic 审计和其余 51 条原因的证据表，本轮未见对应的实施记录。完整的无 panic 论证、可读 R 行能否在合法历史中触发后续失败，以及 P2d-2 的实际存储门禁均未验证。上游论文也未作外部核验。 [审计与残余项](~/gitclone/Deve-Notebook-p2d-crdt/docs/work/2-p2d.md:137)

**BLOCK**