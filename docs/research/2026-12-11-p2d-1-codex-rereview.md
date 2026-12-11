# P2d-1 narrow re-review by Codex (gpt-6.2-sol, xhigh)

- Reviewer: `codex-reviewer`, read-only, no web search, on `git diff e1133ef57 88943d71b`, 2026-12-11. Verdict: no blocker (the text ends with two verdict lines, "PASS / no blocker" and "PASS_WITH_FIXES"; read as PASS_WITH_FIXES). Its findings were fixed in `1c708d538` without a further round (review-convergence rule). Kept verbatim; only the home directory is replaced by `~`.

---

`88943d71b` 修复了上轮的删除溢出反例。静态核对未发现旧入口的结果、错误、编辑列表或查询顺序发生变化。剩余问题集中在测试能证明什么，以及树的替代验收证据仍待 owner 确认。

## 上轮四项

1. **FIXED — 删除合并算术。** 对已通过插入来源校验的日志，`check_edits` 和 `report` 保持同样的末尾编辑形状。两者都只在相邻删除的位置不同时求右侧 `pos + len`，只在合并时求 `l + len`，并在弹出末项后继续检查。第一次超出 `u32::MAX` 的求和因此必被拦截。对 `N = 2³¹`，`Delete(N, 1), Delete(0, N)` 两次求和分别得 `N` 和 `N + 1`，可以通过。单条 `Delete(MAX, 1)` 无需做加法，放宽符合报告器行为。放宽也适用于其他被旧全局上界误拒的日志，例如 `Delete(MAX-1, 1), Delete(0, 1)`，以及被插入隔开的两段删除。只有 `apply_reporting_checked` 调用这项检查。 [检查](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:850) · [实际合并](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:931) · [旧报告入口](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:759)

2. **PARTIALLY_FIXED — 拒绝时的查询顺序。** 测试能击穿把 checked 的查找和查询交错执行的实现。普通源会留下多余的 `(R, U)`，故障源会使返回值从内层 `InvalidRevert` 变成外层错误。测试也能击穿 admitted 先查完所有目标的实现，因为它要求先询问 `U`。错误原因的透传有断言，错误中的事件 ID 是否原样保留仍有盲点。 [测试](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1095) · [两条入口的查找和查询](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/tree/moveop.rs:555)

3. **FIXED — 续跑的分派和覆盖。** 每个翻转对只加载一次。成功后，四个文本分支从同一状态出发，用相同种子驱动两种后续源和两个入口。报告分支对整段后续操作调用 `apply_reporting_checked`，且两种源都要求至少一个控制操作得到 `Ok(Ok(()))`。已走到的控制操作若 panic，watchdog 会使测试失败。逐事件等价和实际产生控制编辑仍有下述盲点。 [配对加载](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1514) · [入口分派](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1577) · [覆盖断言](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1940)

4. **PARTIALLY_FIXED — 树的后续失败。** 从空树开始，只改变成员布尔值且每次加载成功时，核心论证成立。`Undo` 只能覆盖已登记的同意图 move，`Revert` 只能引用已登记的 control，正向引用都通过严格 Lamport 检查。控制传播沿较小时间戳前进，日志回滚恢复旧树，重放跳过成环的 move，未放置的父节点也是允许的。注释漏写了 `NodeRef::New` 的例外，其子节点由当前事件创建。固定用例确实把并发 move 3 纳入错误 cover，随后用精确源执行的 `Revert` 会消费该 cover。这个用例展示的是后续仍可物化，规约第 150 行要求的后续 `LogCorrupt` 用例仍待 owner 确认替代证据。 [类型与检查](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/tree/moveop.rs:319) · [控制传播](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/tree/moveop.rs:792) · [重放与环检查](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/tree/moveop.rs:973) · [固定用例](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1021) · [规约](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:150)

## 新发现与剩余缺口

- **SHOULD_FIX** — 透传用例的源错误使用了被判断事件的 ID。若实现用当前事件 ID 重建 `LogCorrupt`，同时保留 `reason`，测试仍通过。契约允许源设置自己的事件 ID。最小修复是让 admitted 和 checked 用例共用一个带不同事件 ID 的哨兵，并断言完整错误相等。 [测试](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1104) · [透传契约](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/replay.rs:6)
- **SHOULD_FIX** — 续跑只比较汇总计数，报告编辑也未被读取。把一次 `OutOfRange` 换成 `EmptyOperation` 会保留相同计数。丢掉成功控制操作的全部编辑也能通过这项性质测试。最小修复是按同一翻转对和事件比较完整返回值，并要求至少一个改变可见文本的控制操作，其报告能从调用前的文本重建调用后的文本。 [汇总逻辑](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1381) · [续跑断言](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1940)
- **SHOULD_FIX** — 树用例允许两边一起拒绝。若第一条合法 `Revert` 错误返回 `InvalidRevert`，后续操作可以一起返回 `MissingParent`，所有断言仍成立。最小修复是逐步断言 `Ok(Ok(()))`，并检查首个 `Revert` 后两边均解除 move 3 的撤销、节点名恢复为 `b`。规约的替代验收依据应记录 owner 的确认。 [用例断言](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1049) · [待确认项](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1267)
- **NICE_TO_HAVE** — 算术注释把上界写成了整次事件前的可见长度。若一次 `Undo` 先恢复 `a`，再删除同一意图插入的 `b`、`c`，日志可先把 `bc` 变成 `abc`，随后合并出 `Delete(1, 2)`，末端超过事件前长度 2。实际证明仍成立：使用该段删除开始时的中间版本长度，且它受已存插入字符总量限制。最小修复是更正注释中的上界。 [上界说明](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:844) · [逐步更新可见文本](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker/walker.rs:1246)

## 未覆盖

**NEEDS_VERIFICATION** — 本轮未修改文件、联网、构建或运行测试。固定种子的结果、watchdog 余量，以及 debug 和 release 的门禁仍待实跑。删除差分测试以 `debug_assertions` 为开关，自定义 overflow-checks 配置下的行为也未验证。未复核完整 panic 审计、其余 51 项证据表或 P2d-2 的真实账本损坏路径。 [续跑结果声明](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/tests/apply_checked.rs:1849) · [差分测试开关](~/gitclone/Deve-Notebook-p2d-crdt/crates/deve-crdt/src/text/egwalker.rs:2191) · [验收命令](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:288)

```bash
cargo test --locked -p deve-crdt --all-features
cargo test --locked --release -p deve-crdt --all-features apply_checked_ -- --nocapture
CARGO_PROFILE_TEST_DEBUG_ASSERTIONS=true CARGO_PROFILE_TEST_OVERFLOW_CHECKS=false cargo test --locked -p deve-crdt --all-features --lib apply_checked_reporting_edit_checks
```

**PASS / no blocker**

**PASS_WITH_FIXES**