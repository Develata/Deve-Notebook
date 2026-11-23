# B3 fix round — GPT-6.2 delta reviews (2026-11-23)

- **Scope.**
  - First delta review: `git diff b81d1cf3c..8ced44330 -- crates/`, the fixes for the U2, U3 and U4 reviews (effort `xhigh`, exit 0, 615 s).
  - Second delta review: `33b3273b9`, Claude's fix for the first (effort `high`, exit 0, about 250 s).
- **First verdict: hold.** All four original blockers were resolved. One new blocker was found: `control_edges` was accumulated in `usize` before the saturating `u64` statistics, so a long single-head `Revert` chain could panic on a 32-bit target with overflow checks.
- **Should-fix items in the first review:**
  - the retained internal state raises the peak, and the probes did not show it;
  - the tree replay counter was visible in `Debug` and could overflow;
  - the tree V1 bound omitted the `Revert` target count.
- **Fix.** `33b3273b9` makes the edge counts `u64` and saturating from the innermost accumulator out, with a unit test. It also adds the peak note, has the probes report retained state, hides the counter from `Debug` and saturates it, and adds `t` to the tree bound.
- **Second verdict: PASS.** No new blocker. One nice-to-have remains: a `+1` in the tree V1 bound.
- **Claude's gates** at `33b3273b9`, then on `main` after the merge at `68dc0f041`:
  - fmt and clippy, exit 0;
  - 233 tests passed, 0 failed, 1 ignored (the full U11 tree bound, run in release by the U3 fix at 109 s);
  - the wasm build of `deve-model`.

  The U2 fix branch reran the bench on S1, C2 and A1, and every B2 trigger passed.

## First delta review, verbatim

**结论：暂缓合入 `main`。** 三份前审中的四项原始 BLOCKER 均已在源码或规范中解决。本轮新增了一项运行时 BLOCKER：`control_edges` 在进入最终的 `u64` 饱和计数器之前，先用 `usize` 累加。一个只含一个字符、约 9.3 万个事件的合法历史，就能在 32 位、开启溢出检查的构建中让 `apply` panic。另有一项内存结论被代码反驳：单头保留的 walker 可以与下一次重建的 walker 同时存活。

核对的分支为 `work/1b-b3-integration`，HEAD 为 `8ced44330cc5be3801b50ec1e13da5c06c24bfa4`。重新取得的 `crates/` diff 与随附补丁 SHA-256 相同，三份前审、undo 规范和 `AGENTS.md` 与仓库副本逐字节相同，`f1818d23b` 是 HEAD 的祖先。全程只读，未运行 Cargo。以下历史均为源码推导，另注明了两项独立的内存演算。

## 按严重度排列的发现

### BLOCKER · `control_edges` 能让合法事件在准备版本回退途中 panic

插入 `I="x"`，提交 `c₁=Undo(I)`，随后每个 `cⱼ=Revert([cⱼ₋₁])` 都以上一个控制操作为唯一父，直至 `c₉₂₆₈₂`。此时交付另一个合法的 `Revert([c₁])`，其唯一父为 `c₁`。优化模式会复用基点为 0 的 retained walker，普通模式也有基点为 0 的 walker。为了到达新操作的父版本，两者都要从 `c₉₂₆₈₂` 一直退到 `c₁`。每次退掉 `cⱼ` 都要沿链走 `j` 条控制边，包含末端 `Undo → I`。[复用条件与 `move_to`](crates/deve-crdt/src/text/egwalker.rs:783) · [回退与累加](crates/deve-crdt/src/text/egwalker/walker.rs:678) · [传播循环](crates/deve-crdt/src/text/egwalker/control.rs:125)

这一次 `move_to` 的边数为 `2 + … + 92,682 = 4,295,022,902`，超过 `u32::MAX`。32 位上的 `edges += self.shift(...)` 开启溢出检查时会在 `shift` 已经修改准备状态后 panic；关闭检查时会把本次边数记成 **55,606**。外层 `saturating_add` 收到的已经是错误值。事件数、字符数和父边数均远低于公开容量限制。最小修复是让边数从 `Cascade`、`shift`、`Moves` 到 `EgWalkerStats` 全程使用 `u64`，在工作量累加处做饱和加法，并对中间累加器加临界值测试。现有 `counters_saturate` 只验证外层。[中间字段](crates/deve-crdt/src/text/egwalker/walker.rs:1564) · [外层饱和测试](crates/deve-crdt/src/text/egwalker.rs:1380) · [Rust 整数溢出规则](https://doc.rust-lang.org/reference/expressions/operator-expr.html#overflow)

### SHOULD_FIX · 单头保留会提高峰值，现有探针还会把保留状态报为已丢弃

顺序插入 `I₁…​Iₙ`，每次一个字符，只有 `I₁` 属于 intent `K`。在唯一 head 上 `Undo(K)`，其 `low=0`，会产生并保留一个含整段后缀的 walker。随后交付一个无父、位置 0 的根插入。它必须从空基点重建；主操作分支只查 `self.walker`，旧状态仍在 `self.retained`，直到提交末尾才释放。因而新旧两个大 walker 会同时存在。把根插入的位置改成 1，即使事件最终被拒绝，重建期间也有同样的重叠。[峰值不变的声明](crates/deve-crdt/src/text/egwalker.rs:288) · [主操作重建](crates/deve-crdt/src/text/egwalker.rs:1044) · [释放位置](crates/deve-crdt/src/text/egwalker.rs:1075)

最小修复是更正峰值说明，让 `internal_records()` 和 `internal_base()` 的文档或返回值明确体现 retained 状态，并用上述交付顺序测量峰值。现在两个探针在 `Undo(K)` 之后都返回 `None`。双状态同时存活可由所有权追踪确定；是否越过 B2 的内存阈值仍需测量。[探针](crates/deve-crdt/src/text/egwalker.rs:452) · [T3 阈值](docs/work/1b.md:259)

### SHOULD_FIX · 树重放计数不参与相等比较，但可观察且会溢出

取两个并发根创建 `a < b`。按 `[a,b]` 交付的重放条数为 `1+1=2`，按 `[b,a]` 为 `1+2=3`。两份树的语义状态及 U9 相同，`ReplayCount::eq` 也确实忽略数值；公开的 `replayed_entries()` 和派生的 `Debug` 却能区分它们。`#[doc(hidden)]` 只影响文档。当前穷举按 `MoveTree::eq` 合并状态，因此在这个有限测试范围内不会被诊断差异拆分。[相等实现](crates/deve-crdt/src/tree/moveop.rs:146) · [派生 `Debug` 与公开探针](crates/deve-crdt/src/tree/moveop.rs:204) · [穷举状态合并](crates/deve-crdt/tests/exhaustive.rs:1795) · [rustdoc 官方说明](https://doc.rust-lang.org/rustdoc/write-documentation/the-doc-attribute.html#hidden)

此外，`replayed.0 += k as u64` 没有饱和保护。将 `n` 个不同的并发根创建按 ID 降序交付，累计值为 `n(n+1)/2`；在 `n=6,074,001,000` 首次超过 `u64::MAX`，而当前事件已经写进索引和日志。这个规模远超部署目标，所以列为 SHOULD_FIX。最小修复是饱和累加；若按前审要求把它限定为测试观测，可用已有 `testkit` feature 隔离字段和 getter，让正常构建的 `Debug` 也不再暴露它。该 feature 已用于本 crate 的集成测试。[先写日志再重放](crates/deve-crdt/src/tree/moveop.rs:432) · [计数加法](crates/deve-crdt/src/tree/moveop.rs:603) · [测试 feature](crates/deve-crdt/Cargo.toml:15)

### SHOULD_FIX · 树 V1 的总复杂度说明仍漏掉批量 `Revert` 的输入长度

在副本中先装入 `k` 个有效 `Undo`，再提交一个无父、targets 为这 `k` 个 ID 的有序 `Revert`。它应返回 `InvalidRevert`。此时 `P=0`、展开父边 `E=0`，代码依然先扫描整个 targets 检查升序，并对每个目标查 `events`，然后才发现目标不在过去。已修正的父图遍历上界成立，但 `apply` 的 V1 总上界还应包含 `t = targets.len()`。最小修复是在批量校验说明中写明 `O((P+E+t) log n)`；无需改语义。[目标扫描](crates/deve-crdt/src/tree/moveop.rs:329) · [总上界](crates/deve-crdt/src/tree/moveop.rs:652)

### NICE_TO_HAVE · 三处可以用很小的输入补强

| 位置 | 具体缺口、影响与最小修复 |
|---|---|
| [共享树差分](crates/deve-crdt/tests/testkit.rs:1213) | 创建序 `[a,b,Undo(a)]` 中，`a,b` 为并发创建。若随机序是 `[b,a,Undo(a)]`，只在前缀 `{b}` 出错、随后恢复的实现能通过这项共享测试。创建序已逐步比较，随机序只比终态。对随机序的每个已交付前缀也调用 `tree_sorted_replay` 即可；U3 自己的另一套测试已经这样做。[U3 前缀比较](crates/deve-crdt/tests/tree_moveop.rs:311) |
| [U10 顺序断言](crates/deve-crdt/tests/text_differential.rs:293) | 当前算法的结果确实互异。断言自身只比长度，`filled` 在固定扫描末尾也只打印。若以后删掉随机抽样处的去重，前审的 seed 75 又可能以四个槽位、三个不同顺序通过长度断言。给该样本断言集合大小为 4 即可。[扫描出口](crates/deve-crdt/tests/text_differential.rs:423) |
| [区间谓词](crates/deve-crdt/src/text/egwalker/walker.rs:1607) | `overlaps(&[(1,4)], (2,2))` 返回 `true`，虽然查询区间为空。生产调用取自非空删除片段，当前 E 侧结果不受影响。写明并断言 `a < b` 前置条件，或对空区间返回 `false`。现有随机探针强制长度至少为 1。[测试输入](crates/deve-crdt/src/text/egwalker/walker.rs:1867) |

## 三份前审逐项复核

以下“已解决”表示在指定 HEAD 能追到相应实现或断言。执行证据单列。表中未展开的 Rust 路径均在 `crates/deve-crdt/` 下。

### U2 · Eg-walker

| 前审项 | 状态 | HEAD 证据 |
|---|---|---|
| 1 · BLOCKER，控制池成为第四个容量限额 | **已解决** | `src/text/egwalker/store.rs:423` 只检查事件、插入字符、父边三项。`:479` 用 `u64` 写池尾。`src/text/egwalker.rs:1280` 的限额 7 用例让池长达到 9，第六个事件仍接受，两种模式都覆盖。 |
| 2 · BLOCKER，E 位与删除目标恢复不符合书面义务 | **已解决** | §3.3 明确接受两种等价表示，工作项也记录了裁定。实现从合格基点按原父版本重放删除，E 从最终活跃删除重算。[规范](docs/work/1b-undo.md:149) · [工作项](docs/work/1b-b3.md:57) · [重建](crates/deve-crdt/src/text/egwalker.rs:753) |
| 3 · SHOULD_FIX，临时交集达 `m·u` | **已解决** | `src/text/egwalker/walker.rs:1018` 先收集完整活跃区间，`:1033` 合并后才双指针求交。`tests/text_egwalker.rs:1522` 有 24 个整段删除与 24 个离散小删除的历史。 |
| 4 · SHOULD_FIX，连续单头 Revert 链立方成本 | **部分解决** | `src/text/egwalker.rs:783` 消除了连续控制链的重复重建，链长 `L` 的传播边数为 `L(L+1)`。`tests/text_egwalker.rs:1625` 对 64、128、256 做倍增检查。交错主操作的立方成本已记录；原审要求的峰值堆仍未补实，计数还有上述 32 位缺陷。 |
| 5 · SHOULD_FIX，清空证明把 P 写成单调 | **已解决** | `src/text/egwalker.rs:178` 与 `src/text/egwalker/walker.rs:89` 已按版本表述。P 退过删除后，基点字符可以重新可见。 |
| 6 · SHOULD_FIX，回滚承诺过强 | **已解决** | `src/text/egwalker.rs:956` 将保证限定为逻辑状态、诊断计数和后续行为。`tests/text_egwalker.rs:1565` 在拒绝位置 99 后复用同一 ID，继续与未见过拒绝事件的副本比较。 |
| 7 · NICE_TO_HAVE，基点探针说明 | **已解决** | `src/text/egwalker.rs:481` 说明探针不校验位置。`tests/text_egwalker.rs:1673` 直接断言空基点返回 `Some(true)`，实际插入返回 `OutOfRange`。 |
| 8 · NEEDS_VERIFICATION，大删除身份、控制池跨块、深链成本 | **部分解决** | `tests/text_egwalker.rs:1445` 固定幸存 offset `0..5` 和 `4201..5000`，`:1468` 每步比较完整字符；`:1474` 固定 cover 跨 `4095..4160`；`:1625` 检查深链工作量。峰值堆、实际临时区间数及本 HEAD 实跑仍未核验。 |

### U3 · 树 undo 与 V4

| 前审项 | 状态 | HEAD 证据 |
|---|---|---|
| 1 · SHOULD_FIX，回溯上界漏父边 | **部分解决** | `src/tree/moveop.rs:363`、`:395` 已按展开的父边计费，`:296` 也计入 Undo 的全副本 intent 候选。批量 `Revert` 的总校验上界仍有上文所列遗漏。 |
| 2 · SHOULD_FIX，普通 move 也能使节点离开 `nodes()` | **已解决** | `src/tree/mod.rs:30` 已更正；`tests/tree_moveop.rs:705` 覆盖交付 `1,2,5,4,3`，迟到的 3 使 4 重做时因环跳过。 |
| 3 · SHOULD_FIX，V4 生成器把当前事件算进 past | **已解决** | `tests/testkit.rs:391` 只合并父闭包，`:440` 校验后才加入当前 ID，`:450` 明确拒绝单事件 `New(parent=自身)`。 |
| 4 · SHOULD_FIX，缺两个 `InvalidRevert` 探针 | **已解决** | `tests/tree_moveop.rs:745` 同时检查重复 `[u₁,u₁]` 和仅有部分目标在 past 的 `[u₁,u₂]`，断言错误与副本相等，并检查相邻合法输入。 |
| 5 · SHOULD_FIX，共享生成器只有 move | **已解决** | `src/testkit/mod.rs:565`、`:638` 增加独立入口并实际生成两类控制操作；`tests/testkit.rs:350` 保留 move-only 指纹，`:1324` 要求控制形状达到固定覆盖率。 |
| 6 · NICE_TO_HAVE，测不到跳过重放或最早起点 | **已解决** | `tests/tree_moveop.rs:921` 固定逐事件增量 `1,1,1,1,3,0,0,3,4,3`。新增探针的生产可见性及溢出是本轮独立发现。 |
| 7 · NICE_TO_HAVE，长环覆盖声明过强 | **已解决** | `tests/exhaustive.rs:157` 将六事件限定为三个并发 move 的形状；`tests/tree_moveop.rs:1471` 实算环长，`:1513` 对三节点以上环设置正阈值。 |
| 8 · NEEDS_VERIFICATION，五事件 U11 实跑 | **部分解决** | `tests/exhaustive.rs:1999` 记录旧基线加 U3 修复的 109.27 秒及计数，`:2009` 仍是 `#[ignore]`。没有 `8ced44330` 的执行记录供本审查核实。 |

### U4 · 生成器、差分与穷举

| 前审项 | 状态 | HEAD 证据 |
|---|---|---|
| 1 · BLOCKER，零控制分支只比 `visible()` | **已解决** | `tests/exhaustive.rs:473` 比较可见字符，`:494` 对三个真实副本逐一断言 `undone()`、`control()` 为空。四个并发根也经过此处。 |
| 2 · BLOCKER，U10 重复顺序且缺 U8 跨序比较 | **已解决** | `tests/text_differential.rs:298`、`:310` 两处去重，`:305` 用 DFS 补足；`:324` 与创建序最终完整 U9 比较。下节给出 seed 75 的复算。 |
| 3 · SHOULD_FIX，平台位宽、环境和种子文件 | **已解决，实际运行环境待验** | `tests/text_differential.rs:152`、`:356` 都先抽 `u8`、`u32` 再转 `usize`；`:30` 记录环境覆盖条件，`proptest-regressions/text_differential_undo.txt:1` 已纳入 Git。锁定版本为 1.12.0；宏确实会再次应用环境配置。[proptest 配置源码](https://docs.rs/proptest/latest/src/proptest/test_runner/config.rs.html) |
| 4 · SHOULD_FIX，模型 `reach` 重复展开 | **已解决** | `src/testkit/undo_model.rs:184` 用显式工作表，在入表时去重；`:435` 有 Fibonacci 形 Revert 历史。每次查询中每个可达控制节点最多展开一次。 |
| 5 · SHOULD_FIX，U14 表及 fixture 状态过时 | **已解决，执行声明待验** | `tests/text_differential.rs:40` 区分 E22 加入前后的记录，`:63` 将 E16、E17 都标成 v2，`:65` 保留相互依赖批次的 E18 见证。 |
| 6 · SHOULD_FIX，影子位置转换 panic | **已解决** | `src/testkit/undo_model.rs:281` 在写入前返回容量错误；`:492` 以限额 3 验证合法可见位置 1 映射越界、拒绝后模型相等、同 ID 的位置 0 仍可接受。 |
| 7 · SHOULD_FIX，共享树 undo 生成器缺失 | **已解决** | `src/testkit/mod.rs:576` 从已知 move 的键选 Undo，从已知控制操作选 Revert；`:409` 取不重复目标并排序。`tests/testkit.rs:1213` 与独立排序重放比较。 |
| 8 · NEEDS_VERIFICATION，真实分片与 mutation 证据 | **部分解决** | `tests/exhaustive.rs:779` 已将替身外推换成真实副本的历史耗时说明；`tests/text_differential.rs:45` 标明 mutation 来自 scratch。未取得本 HEAD 的分片输出或可核对的 mutation 执行记录。 |

## Verified end to end

- **容量与分配。** `EgWalkerText::apply` 返回 `CapacityExceeded` 的显式路径只依赖事件、插入字符、父边三项，控制操作先做 V1，主操作先做范围检查。设最终事件数为 `n < u32::MAX`，第 `i` 个事件最多列出 `i` 个互异先前事件，因此所有控制列表总长至多 `n(n−1)/2 < 2⁶³`，池尾 `u64` 加法足够。读池时转回 `usize`，对应已实际分配的分块元素。物理内存仍有限：16,384 个同 intent 主操作再接 16,384 个撤销，单是持久 cover 元素就需 **1 GiB**。普通 `Vec` 分配和公开 `visible()` 的连续输出仍受地址空间及分配器限制，源码没有承诺把 OOM 转成可恢复的容量错误。[三项检查](crates/deve-crdt/src/text/egwalker/store.rs:423) · [池尾读写](crates/deve-crdt/src/text/egwalker/store.rs:323) · [可见输出分配](crates/deve-crdt/src/text/egwalker.rs:1090) · [Rust `Vec` 分配上界](https://doc.rust-lang.org/std/vec/)
- **E 侧重扫。** 对 `abcde`，令并发删除 `D₁=[1,4)`、`D₂=[2,5)` 分属不同 intent。两者到齐后为 `a`；撤销 `D₁` 时，`[2,4)` 仍由 `D₂` 覆盖，右端的 `e` 也仍隐藏，结果为 `ab`；再撤销 `D₂` 恢复原身份的 `abcde`。两个区间仅接触时 `lo == hi`，不会产生交集；右端相等时只推进一侧也不会漏项，因为同一已合并列表的下一段必在该端点之后。我另将双指针公式与位集合交集独立比较，在 0 附近及最高合法字符端点附近各穷举八个位置，合计 **131,072 对**，结果一致。这是公式复算，未执行 Rust 测试。[活跃删除过滤与区间切分](crates/deve-crdt/src/text/egwalker/walker.rs:1015) · [双指针](crates/deve-crdt/src/text/egwalker/walker.rs:1622) · [按原字符重插](crates/deve-crdt/src/text/egwalker/walker.rs:1090)
- **retained 的生命周期。** 只有成功控制操作留下单 head 才会保留。下一个控制操作重新检查 `base ≤ k*` 和 `base ≤ incoming.low`，已存后缀由原 walker 的不变量 K 保证；不满足时走 `admissible` 重建。例如依次插入 `x`、另一 intent 的 `y`，只撤销 `y` 可以保留非空基点，再撤销更早的 `x` 就必须降基点。非法控制事件在取走 retained 前返回；主操作拒绝时保留旧状态，成功提交时才释放它。`visible()` 来自 `Doc`，两个审计投影来自 store 和 E 计数。除上述计数溢出外，未找到清空、拒绝、主操作或 Revert 链导致旧状态污染 U9 的路径。论文支持临界版本重建，持久 undo 所需的附加条件由仓库 §3.3 给出。[复用检查](crates/deve-crdt/src/text/egwalker.rs:778) · [拒绝与提交](crates/deve-crdt/src/text/egwalker.rs:1022) · [审计投影](crates/deve-crdt/src/text/egwalker.rs:1129) · [Eg-walker 原论文 §3.5–3.6](https://api.repository.cam.ac.uk/server/api/core/bitstreams/5b788146-546f-46f7-a40c-fe8bb94034f2/content)
- **正常范围的 `control_edges`。** 每条实际参与传播的列表项在 `contribute` 内计一次；在线事件计 E 和 P，重建计重放的 P，`move_to` 计退回与前进中的传播。对 `I,U,R(U)`，两次控制事件分别增加 2、4，累计为 6。没有发现业务分支读取该统计；上面的中间加法溢出是它改变行为的途径。[逐边计数](crates/deve-crdt/src/text/egwalker/control.rs:162) · [在线 P/E 汇总](crates/deve-crdt/src/text/egwalker.rs:809) · [重建汇总](crates/deve-crdt/src/text/egwalker.rs:759)
- **树 oracle 的独立性。** 它共用数据类型与 `causal_order` 拓扑工具，自行构造严格 past、在完整 DAG 上算 Lamport、逆序算控制有效性、正序算 reach，再排序并自行沿父链判环。实际副本直接按给定顺序调用 `MoveTree::apply`。生成器中的 move-only `sorted_do_op` 只用于挑选尝试构环的输入，不参与期望输出。没有发现拿被测树的输出给自己打分的路径；随机序中间结果的盲点见上。[oracle](crates/deve-crdt/tests/testkit.rs:1064) · [独立判环](crates/deve-crdt/tests/testkit.rs:1121) · [生成器选点](crates/deve-crdt/src/testkit/mod.rs:690)
- **U10 与 U8。** 我按实际 RNG、生成顺序和 DFS 在内存复算了前审的 seed 75。生成了三个根 `3,5,1` 和仅依赖 `5` 的 `Undo 2`，共有 12 个因果顺序。随机抽样仍出现原来的重复，但最终选中的四个顺序为 **`3512`、`3152`、`5312`、`3521`**。每个顺序逐事件比较四个实现的完整 U9，之后再把最终 U9 与创建序比较。空历史或全链只有一个拓扑序，跨序循环自然运行零次；固定扫描包含上面的非平凡样本。四序抽样不能证明其余八个顺序收敛。[四个实现及比较项](crates/deve-crdt/tests/text_differential.rs:252) · [选择与 U8 断言](crates/deve-crdt/tests/text_differential.rs:293) · [DFS](crates/deve-crdt/src/testkit/mod.rs:755)
- **proptest 的实际边界。** 两个差分测试都抽 2–5 个副本、1–40 步，默认每次最多插入 3 个字符，因此最多 40 个事件、120 个插入字符。它们能覆盖短区间的首尾、并发和撤销，不能碰到真实 `u32` 容量、4096 项控制池块界或本次边数溢出。一步若恰好是 merge，甚至可产生空历史。小限额、跨块和长链已有专门测试；还可以给父边数单独留一个见证：限额 7，三个根插入，两个删除都以三个根为父，第六个事件只引用一个父。这时父边恰好达 7，而事件和字符仍低于限额。[参数](crates/deve-crdt/tests/text_differential.rs:350) · [默认尺寸](crates/deve-crdt/src/testkit/mod.rs:101) · [小限额测试](crates/deve-crdt/src/text/egwalker.rs:1256)

## Not covered / NEEDS_VERIFICATION

- **当前候选的四条集成命令。** 未取得 `fmt`、`clippy`、workspace tests 或 `deve-model` 的 wasm32 构建结果。调用方告知全量测试正在另跑，本审查没有其完成回执。属性测试、差分测试和本次独立审查均有对应交付；运行是否通过仍未验证。[项目门禁](AGENTS.md:17) · [B3 引用的四条命令](docs/work/1a.md:39) · [B3 合入顺序](docs/work/1b-b3.md:5)
- **U11、U14 及性能验收。** 默认 workspace test 会跳过完整五事件树 U11。源码中的旧耗时、16 个文本分片说明和 mutation 表均已核读，但未独立复验。本次也没有 B1/B2 rerun、retained 双 walker 峰值堆、真实 32 位执行或 OOM 实测。U2 明列 B1/B2 rerun 为验收项。[完整 U11](crates/deve-crdt/tests/exhaustive.rs:1996) · [U14 记录](crates/deve-crdt/tests/text_differential.rs:40) · [U2 验收项](docs/work/1b-b3.md:65)

**合入 `main` 仍有两项阻断。**

1. **BLOCKER** — 修复 `control_edges` 中间累加溢出，并用覆盖中间层的边界测试验证诊断计数不会中断 `apply`。
2. **NEEDS_VERIFICATION（合入门禁）** — 对修复后的候选提交取得四条集成命令、完整 U11 和规定的 B1/B2 验收结果，并对齐适用的 U14 见证记录。当前证据不足以签发 PASS。

## Second delta review, verbatim

**上一轮的 BLOCKER 已解决。本次四文件差异中未发现新的运行时阻断。** 在 `work/1b-b3-integration` 上核对了干净的 HEAD `33b3273b9` 及其父提交 `8ced44330`。`git show HEAD -- crates/` 与证据包补丁的 SHA-256 相同，两份规范副本也与仓库一致。已读中文前审，全程只读，未运行 cargo。

### BLOCKER · Q1 · 已验证，原问题关闭

| 控制边经过的位置 | 核对结果 |
|---|---|
| `contribute → Cascade → propagate` | 每访问一项执行 `saturating_add(1)`。`Cascade.edges` 和 `propagate` 返回的边数都是 `u64`。[字段](crates/deve-crdt/src/text/egwalker/control.rs:106) · [累加](crates/deve-crdt/src/text/egwalker/control.rs:165) · [返回](crates/deve-crdt/src/text/egwalker/control.rs:152) |
| `shift → move_to → Moves` | `shift` 原样返回 `u64`。`move_to` 的局部量显式为 `u64`，退回和前进两个循环分别饱和累加。`Moves.edges` 也是 `u64`。相邻的两个 `usize` 字段分别是退回、前进的事件数。[shift](crates/deve-crdt/src/text/egwalker/walker.rs:706) · [两个循环](crates/deve-crdt/src/text/egwalker/walker.rs:680) · [Moves](crates/deve-crdt/src/text/egwalker/walker.rs:1561) |
| 重建、在线 `apply_control → EgWalkerStats` | walker 返回值的第三项是 `u64`。重建计入回放的准备侧边数，在线提交分别计入效果侧和准备侧，`add_moves` 计入移动边数。三条路径均用 `bump_u64`，最后逐字段合并再次饱和。未发现控制边经 `usize` 中转、普通 `+` 或窄化 `as`。[返回类型](crates/deve-crdt/src/text/egwalker/walker.rs:933) · [重建](crates/deve-crdt/src/text/egwalker.rs:772) · [在线提交](crates/deve-crdt/src/text/egwalker.rs:841) · [统计合并](crates/deve-crdt/src/text/egwalker.rs:905) · [饱和加法](crates/deve-crdt/src/text/egwalker.rs:942) |

复算前审的 92,682 层反例，单次 `move_to` 的退回边数为 `2 + … + 92,682 = 4,295,022,902`。当前实现可以精确表示这个值。即使累计统计已经达到 `u64::MAX`，两个循环仍会执行每次 `shift`，随后才将返回的工作量加到统计值。饱和不会跳过状态转换。[move_to](crates/deve-crdt/src/text/egwalker/walker.rs:682) · [Rust `u64::saturating_add`](https://doc.rust-lang.org/std/primitive.u64.html#method.saturating_add)

其余普通加减也核对了上界。在合法、可驻留内存的历史上，`old ± 1` 数的是对同一目标有贡献的不同事件，每条控制列表内目标互异，移除的贡献此前必然存在。`dels ± 1` 同样受不同删除事件数约束。`diff.open` 只数当前堆中尚未由两侧共同到达的条目。`shown/hidden` 在互不相交的字符区间上累计，每个字符至多改变一次。事件数和总插入字符数都严格小于 `u32::MAX`，`base + pc.len()` 等于当前事件索引。这些路径上的 `u32 as usize` 在 32 位等宽、在 64 位扩宽，未找到可达的算术溢出或截断。[容量检查](crates/deve-crdt/src/text/egwalker/store.rs:423) · [贡献计数](crates/deve-crdt/src/text/egwalker/control.rs:170) · [删除计数](crates/deve-crdt/src/text/egwalker/walker.rs:761) · [堆计数](crates/deve-crdt/src/text/egwalker/walker.rs:1701) · [字符区间累计](crates/deve-crdt/src/text/egwalker/walker.rs:1045) · [Rust 整数转换规则](https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast)

### SHOULD_FIX · Q2 · 上一轮三项的源码核验

- **retained 探针与峰值说明已修正。** `internal_records()` 和 `internal_base()` 都先读 `walker`，再读 `retained`。两次调用 `apply` 之间，这两个槽位至多一个有值。反例仍成立：单头 `Undo` 后交付一个新根插入，重建期间旧 walker 和局部新 walker 同时存活；若位置越界，局部 walker 丢弃，旧状态继续保留。文档已写明双状态峰值。两个 getter 能观察调用之间的保留状态，实际峰值字节数仍须在 `apply` 内计量。[探针](crates/deve-crdt/src/text/egwalker.rs:462) · [互斥不变量](crates/deve-crdt/src/text/egwalker.rs:567) · [重建与拒绝](crates/deve-crdt/src/text/egwalker.rs:1062) · [提交时释放](crates/deve-crdt/src/text/egwalker.rs:1092) · [峰值说明](crates/deve-crdt/src/text/egwalker.rs:293)
- **树重放计数的 `Debug` 和溢出已修正。** `ReplayCount::fmt` 固定输出 `..`，`PartialEq` 忽略其数值。两个并发根按正序和逆序交付，getter 仍可分别读出 2 和 3，但派生的 `MoveTree::Debug` 只显示 `replayed: ..`。`replay_prefix` 使用 `try_from(k)` 和饱和加法，实际重放循环仍由原始 `k` 驱动。`replayed_entries()` 仍是公开诊断接口，`#[doc(hidden)]` 只控制文档展示。[格式化与相等](crates/deve-crdt/src/tree/moveop.rs:157) · [公开探针](crates/deve-crdt/src/tree/moveop.rs:236) · [计数与重放](crates/deve-crdt/src/tree/moveop.rs:612) · [rustdoc 官方说明](https://doc.rust-lang.org/rustdoc/write-documentation/the-doc-attribute.html#hidden)
- **树 V1 上界已计入批量 `Revert` 的 `t` 个目标。** 即使无父、`P=E=0`，一份有序且目标均已存储的列表也要先检查顺序、逐项查事件，之后才会被过去集合校验拒绝。新公式覆盖了前审的反例。另有一个零输入边界，见下一项。[目标校验](crates/deve-crdt/src/tree/moveop.rs:338) · [上界文字](crates/deve-crdt/src/tree/moveop.rs:669)

### NICE_TO_HAVE · 已验证 · 树 V1 公式还省略了一次固定查找

在已有许多 intent 的树上，交付无父、目标 intent 未出现的 `Undo`。此时 `P=E=c=t=0`，`check_undo` 仍须执行 `by_intent.get(target)` 才能返回 `EmptyUndo`。按字面代入，新上界为零，遗漏了这次最坏 `O(log n)` 的查找。影响仅限复杂度文档。最小修复是在括号内加 `1`，写成 `O((1 + P + E + c + t) log(n + 2))`。[实际查找](crates/deve-crdt/src/tree/moveop.rs:314) · [公式](crates/deve-crdt/src/tree/moveop.rs:674)

### Q3 · 已验证 · 未发现本提交引入语义回归

文本仍先检查重复 ID、缺父和操作有效性。控制操作在容量检查通过后才取走 retained；主操作先判范围，再报告容量错误。复用 walker 的拒绝路径会把准备版本移回原处，重建路径的拒绝会丢弃局部状态及暂存统计。U7 保证的逻辑状态、探针结果和后续行为均未发现新增破口；B 树叶节点布局允许因移回而不同。树的所有可返回错误也在写入和增加重放计数之前判定。[错误优先级规范](docs/work/1b-b3.md:31) · [文本验证](crates/deve-crdt/src/text/egwalker.rs:652) · [控制操作容量检查](crates/deve-crdt/src/text/egwalker.rs:1007) · [原地回滚](crates/deve-crdt/src/text/egwalker.rs:1043) · [树提交前校验](crates/deve-crdt/src/tree/moveop.rs:696)

确定性方面，文本传播仍按逆拓扑顺序处理控制事件，只向字符层提交净翻转；树仍按完整 DAG 的时间戳，从最早发生变化的 move 开始重放。没有业务判断读取本次变更的诊断计数。按差异检查，未发现影响字符身份、可见顺序、控制关系或树节点的路径。[文本净翻转](crates/deve-crdt/src/text/egwalker/control.rs:128) · [准备侧与效果侧](crates/deve-crdt/src/text/egwalker.rs:816) · [树重放起点](crates/deve-crdt/src/tree/moveop.rs:548) · [U7–U10 规范](docs/work/1b-undo.md:321)

### NEEDS_VERIFICATION · Q4 · 未经本轮执行验证

- **候选提交的合入门禁。** 未取得该 SHA 的 fmt、clippy、workspace tests 或 `deve-model` wasm32 构建回执。还需对齐完整文本与树 U11、适用的 U14 见证及 B1/B2 基准复跑结果。尤其是完整五事件树 U11 标有 `#[ignore]`，普通 workspace 测试成功不会执行它。[四条门禁](docs/work/1a.md:38) · [B1/B2 验收](docs/work/1b-b3.md:65) · [完整树 U11](crates/deve-crdt/tests/exhaustive.rs:1995) · [U14 记录](crates/deve-crdt/tests/text_differential.rs:40)
- **本次修复的运行表现。** 未实跑 32 位开启溢出检查的长链、两种文本模式的拒绝后重试、跨交付顺序的 U9 对照、树 `Debug` 对照或树计数饱和。新增单测直接把 `Cascade.edges` 置于 `u64::MAX - 1`，覆盖最内层饱和；它没有执行原反例的整次 `move_to`。本轮对这些行为的结论来自源码追踪。[新增边界单测](crates/deve-crdt/src/text/egwalker/control.rs:206) · [现有长链测试规模](crates/deve-crdt/tests/text_egwalker.rs:1649) · [树重放计数断言](crates/deve-crdt/tests/tree_moveop.rs:934)
- **内存。** 未测单头撤销后的空闲驻留字节数、紧接新根插入时的峰值堆或内存耗尽行为。双 walker 同时存活已由源码确认，峰值大小和是否越过 T3 阈值仍需测量。B6 的专项测量与 B3 已规定的 B1/B2 复跑应各自记录。[双状态说明](crates/deve-crdt/src/text/egwalker.rs:293) · [T3 阈值](docs/work/1b.md:263)

**PASS / no blocker — 就 `33b3273b9` 的四文件增量而言可合入；主会话确认该 SHA 的既定 B3 门禁与验收通过后，可合入 `main`。**
