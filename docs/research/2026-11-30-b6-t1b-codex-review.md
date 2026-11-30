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

## Delta check (2026-11-30)

- **Scope:** `1b86eb0a7..34f4d4fa5`, with gpt-6.2-astra at effort `high`. Codex ran 417 s and exited 0.
- **Verdict: PASS, no blocker. It may land in `deve-crdt`.**
  - Both blockers are closed. A `Revert` that re-shows 300 characters makes no extra lookups, and the real C2 replays incrementally to `endContent`.
  - Two should-fix items, both in tests: the C2 check could false-pass on a missing or stub trace, and the error tests accept `InvalidRevert` from a non-control op. They are fixed before the merge.

### Verbatim

**PASS / no blocker。`b6/t1b@34f4d4fa5` 的六文件增量可以合入 `deve-crdt`。** 我按主线 `77215036b` 的 B6.7 核对了实现。上轮两个阻断项均已关闭：恢复 300 个来自不同插入事件的字符时，报告阶段没有增加字符编号查找；固定哈希的真实 C2 也已通过增量回放。未找到报告产生错误文本、`CharId`、作者，或 `Err` 留下副本逻辑状态变化的历史。

### 仍有的发现

- **SHOULD_FIX — C2 验收命令可能假通过。** 缺少 `traces/C2.json` 时，显式执行 `--ignored` 会打印 `SKIPPED` 后正常返回，测试框架仍记为 `ok`。文件存在时，测试也只打印清单哈希。按源码可构造更隐蔽的反例：若文件内容为 `{"endContent":"","txns":[]}`，两项终态比较都会通过，实际回放了零个事件。这会误导后续候选的验收。本次运行已独立核对文件哈希，因此本次结果有效。最小修复是保留 `#[ignore]`，显式运行时要求文件和清单项存在，并用仓库已有的 `sha256::hex` 校验实际读入的字节。[b6_7_c2.rs:142](../../crates/deve-proto-bench/tests/b6_7_c2.rs:142) · [sha256.rs:89](../../crates/deve-proto-bench/src/b3/sha256.rs:89) · [Rust 官方测试成功判据](https://doc.rust-lang.org/reference/attributes/testing.html#the-test-attribute)
- **SHOULD_FIX — 错误覆盖测试会接受普通删除误报 `InvalidRevert`。** 例如空副本先后收到越界插入和 `Delete(0, u32::MAX)`。假设实现回归，前者正确返回 `OutOfRange`，后者错误返回 `InvalidRevert`，当前断言会接受两个结果，并给一个从未执行过的 Revert 校验阶段加一。前者仍足以让快路径的范围错误计数大于零。当前内核没有返回这个错误；盲点在测试。最小修复是按送入的 `bad.op` 断言具体错误，并让 `stage` 仅在 `control == true` 时接受 `InvalidRevert`。[text_reporting.rs:579](../../crates/deve-crdt/tests/text_reporting.rs:579) · [text_reporting.rs:379](../../crates/deve-crdt/tests/text_reporting.rs:379)
- **NICE_TO_HAVE — C2 viewer 的 `CHUNK` 注释容易被读成块长上限。** 现有测试一次插入 `3 × 2048` 个字符；实现只对半拆一次，留下两个长度为 3072 的块。文本正确，但后续块内移动的成本可超过注释暗示的范围。最小修复是把 `CHUNK` 描述为触发一次拆分的阈值。[b6_7_c2.rs:22](../../crates/deve-proto-bench/tests/b6_7_c2.rs:22) · [b6_7_c2.rs:62](../../crates/deve-proto-bench/tests/b6_7_c2.rs:62)

### 上轮五项复核

| 项目 | 判定 | 证据 |
|---|---|---|
| 1. 恢复插入的查找成本 | **已修复** | `reinsert` 传入原记录的 `r.op`，报告按该索引直接解码。300 次单字符追加经过 `Undo → Revert` 后，两种模式均只报一个 300 字符的 `Insert`，查找增量与普通 `apply` 相等；测试在调用 `visible()` 前读取计数。[walker.rs:1105](../../crates/deve-crdt/src/text/egwalker/walker.rs:1105) · [text_reporting.rs:870](../../crates/deve-crdt/tests/text_reporting.rs:870) |
| 2. C2 增量验收 | **本候选已修复并实跑** | SHA-256 匹配清单。空 viewer 只消费报告，160,700 个事件产生 160,700 项变更，最终 528,700 个字符逐一等于 `endContent`，也等于 `visible()` 的字符值。上述假通过问题影响今后单凭退出码采信结果。[traces.sha256:5](../../crates/deve-proto-bench/traces.sha256:5) · [b6_7_c2.rs:163](../../crates/deve-proto-bench/tests/b6_7_c2.rs:163) |
| 3. 删除的最大连续段 | **已修复** | `removed_runs` 从终态建立保留的 `CharId` 集合，再扫描前态计数。`abxc → x` 得到两段；上轮三次删除虽能重放出 `x`，现在会因 `3 ≠ 2` 被拒绝。[text_reporting.rs:399](../../crates/deve-crdt/tests/text_reporting.rs:399) · [text_reporting.rs:473](../../crates/deve-crdt/tests/text_reporting.rs:473) |
| 4. 合并规则文档 | **已修复** | API 明列向右续接插入、同位删除和向左紧接删除。先后在位置 0 恢复 `a`、`b` 的例子保留两项，重放得到 `ba`，与文档一致。[egwalker.rs:647](../../crates/deve-crdt/src/text/egwalker.rs:647) · [text_reporting.rs:896](../../crates/deve-crdt/tests/text_reporting.rs:896) |
| 5. 错误阶段计数 | **部分修复** | 缺失父事件、非法 Revert 和控制操作容量错误已归到实际拒绝阶段。普通操作的范围、容量错误仍借随后成功事件的路径归因。按当前实现，同父集、同副本状态决定同一路径，这个推断成立；它是间接证据，且错误种类仍有上述误计可能。[text_reporting.rs:615](../../crates/deve-crdt/tests/text_reporting.rs:615) · [egwalker.rs:1233](../../crates/deve-crdt/src/text/egwalker.rs:1233) |

### 内核边界

**字符归属与原地续接。** 新记录的 `op` 是插入事件索引；拆分通过 `..r` 保留它，合并要求 `a.op == b.op`。历史重建使用历史索引并关闭文档输出，复用 retained walker 直接取回原记录。恢复只处理 `Key::Char`，每步最多取当前记录的余段。即使两段来自不同作者并续接进同一个输出 `Vec`，每段也独立读取自己的 `op`、`author` 和起始 offset。只有后一次插入恰在前一次末端时才会续接，顺序位置语义成立。三作者归属测试也已通过。[walker.rs:1260](../../crates/deve-crdt/src/text/egwalker/walker.rs:1260) · [walker.rs:608](../../crates/deve-crdt/src/text/egwalker/walker.rs:608) · [walker.rs:418](../../crates/deve-crdt/src/text/egwalker/walker.rs:418) · [egwalker.rs:720](../../crates/deve-crdt/src/text/egwalker.rs:720) · [egwalker.rs:777](../../crates/deve-crdt/src/text/egwalker.rs:777)

**普通 `apply` 与计数器。** `reinsert` 的运行时代码只有 walker 一处调用，另一处是 `Doc` 单测，均已更新。新增参数只在日志开启的闭包内使用，普通 `apply` 没有新增查找或日志分配。计数器字段和 `fetch_add` 均受 `cfg(any(test, feature = "testkit"))` 控制。默认生产依赖图没有 `testkit`，计数成本为零；显式启用该 feature 的非测试构建也会含计数器，例如仓库的 `loro-diff`，其中普通 `apply` 每次实际调用 `event_of_char` 都会执行一次原子加法。[doc.rs:117](../../crates/deve-crdt/src/text/egwalker/doc.rs:117) · [store.rs:435](../../crates/deve-crdt/src/text/egwalker/store.rs:435) · [loro-diff/Cargo.toml:16](../../tools/loro-diff/Cargo.toml:16) · [Cargo 官方 feature 解析规则](https://doc.rust-lang.org/cargo/reference/resolver.html#features)

**错误原子性。** 快路径先检查范围和容量；控制路径先检查有效性和容量；kept walker 可在验证前临时移动 prepare 版本，但失败时移回；重建路径在局部 walker 上验证，失败即丢弃。所有可返回的错误均先于可见文档编辑。`changes` 在入口清空，只有 `apply` 成功提交后才填入。[egwalker.rs:665](../../crates/deve-crdt/src/text/egwalker.rs:665) · [egwalker.rs:1225](../../crates/deve-crdt/src/text/egwalker.rs:1225) · [egwalker.rs:1261](../../crates/deve-crdt/src/text/egwalker.rs:1261) · [egwalker.rs:1280](../../crates/deve-crdt/src/text/egwalker.rs:1280)

**验证范围。** 格式检查、workspace Clippy 和完整默认 workspace 测试均通过；另跑了 release C2 和默认忽略的 reporting 单键计时。构建使用现有 Cargo 缓存。未做跨平台实跑，也未执行其余默认忽略的长测。审查结束时工作树干净。
