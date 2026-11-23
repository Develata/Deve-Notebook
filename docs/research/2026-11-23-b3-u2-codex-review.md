# B3 U2 (undo in EgWalkerText) — GPT-6.2 review (2026-11-23)

- **Scope:** `work/1b-b3-integration` at `64e2d0eaf`, the U2 files.
- **Run:** `xhigh`, exit 0, 468 s.
- **Verdict:** 2 blockers. No wrong output from `low`, clearing or the E-side `deleted` bit was found.
  - The control pools impose a fourth capacity limit. Fixed on `work/1b-b3-fu2`.
  - The implementation differs from the written U2 obligations. The representations are equivalent; the spec now accepts them (§3.3, "Equivalent representations").
- **Should-fix:** 4 items (quadratic temporary intersections, Ω(L³) chain cost, clearing-proof wording, rollback wording), 1 nice-to-have and 1 needs-verification. All are fixed or documented on `work/1b-b3-fu2`.

## Review, verbatim

**结论：U2 有两项 BLOCKER。** 一项会让两种 `EgWalkerText` 对契约允许的历史返回额外的 `CapacityExceeded`。另一项是实现与 U2 明文规定的存储义务不一致。就 rules v1 的 `visible()`、`undone()`、`control()` 而言，我没有找到由 `low`、清空重建或 E 侧删除位导致的错误输出。两种存储偏差都有成立的语义依据，但各有短历史测试看不出的代价。

已核对分支 `work/1b-b3-integration`、完整 HEAD `64e2d0eaf37c8b8db79eef121c6405d2a4805fe4` 和干净工作树。指定六个文件的 Git diff 与证据包 SHA-256 相同，四份规范副本与工作树逐字节相同。以下历史均为源码推导；本次没有运行 Cargo，也没有修改文件。

## BLOCKER

**1. 控制列表总长度引入了第四个对外容量限制。** `Store::has_room` 要求所有 `Undo` 的 cover 和 `Revert` 的目标累计少于 `u32::MAX` 项，因为控制记录用 `u32` 保存池尾偏移。公开错误契约和 1a 规范允许触发该错误的维度只有事件数、插入字符数和父边数。两种 Eg 模式都在控制操作提交前执行这项额外检查。[容量判断](crates/deve-crdt/src/text/egwalker/store.rs:404) · [池尾编码](crates/deve-crdt/src/text/egwalker/store.rs:448) · [控制操作入口](crates/deve-crdt/src/text/egwalker.rs:902) · [公开错误](crates/deve-crdt/src/error.rs:71) · [1a 契约](docs/work/1a-semantics.md:53)

- **反例。** 同一作者、同一 intent 顺序插入 65,536 次，每次一个字符，再顺序提交 65,536 个撤销该 intent 的 `Undo`。每个 `Undo` 都有非空 cover，包括文本已经隐藏后的那些。最后一次提交将累计 cover 从 `65,535 × 65,536` 推到 `2³²`。此时总共只有 131,072 个事件、65,536 个插入字符、131,071 条父边。若前缀已装入内存，最后一步在两种 Eg 模式都会返回 `CapacityExceeded`；`ReferenceText` 的有效性分支接受它。拒绝发生在写入前，差异在返回值。[V1 与重复撤销](docs/work/1b-undo.md:179) · [ReferenceText 的 Undo 分支](crates/deve-crdt/src/text/reference.rs:549)
- **最小修复。** 保留 `u32` 事件索引，给控制池使用独立的宽偏移。回归测试可用现有 `set_limit(7)`，依次提交同 intent 的三个单字符插入和三个 `Undo`。第六个事件使控制池从 6 到 9，其他三个维度都低于 7。现有 `set_limit(3)` 测试先撞上事件数上限，无法区分这两种行为。若决定保留第四个限制，需要同步裁定公开契约。[现有容量测试](crates/deve-crdt/src/text/egwalker.rs:1102)

**2. 两项实现偏差阻断按现有 U2 文字验收。** U2 明列 P/E 的逐字符活跃删除数，并要求每条路径记录精确 `(insert OpId, offset, len)`，且快路径产生的记录也要跨清空保留。实际 E 保存一个 `deleted` 位。顺序删除走 `Doc::delete`，仅把最小插入索引写入 `low`；普通 walker 的精确目标池也随 walker 一起释放。举例，插入 `"abc"` 后顺序删除 `b`，此刻就没有跨清空保留的 `(I,1,1)` 记录。后续可以从原事件恢复它。此前的 r4 评审确实允许“保存或从原事件恢复”，而最终 U2 的写法更严格。[U2 义务](docs/work/1b-b3.md:57) · [r5 §3.3](docs/work/1b-undo.md:133) · [r4 评审原文](docs/research/2026-11-22-undo-spec-r4-codex-review.md:51) · [E 的表示](crates/deve-crdt/src/text/egwalker/walker.rs:257) · [快路径](crates/deve-crdt/src/text/egwalker.rs:918) · [清空](crates/deve-crdt/src/text/egwalker.rs:985)

**最小修复。** 如果 owner 接受本次 rules v1 的等价表示，将两份契约明确为允许“从全部活跃删除的精确目标重算 E 的存在位”和“从经 B1/B2 验证的基点重放，按原父版本恢复目标”；同时记入下面两项性能代价。若保持现行文字，则实现 E 计数和跨清空的稳定目标范围。这个阻断项针对验收；我追踪的可见性和身份恢复均符合 §3.1。

## SHOULD_FIX

**3. E 侧重扫会生成二次方数量的临时交集，源码给出的复杂度少了一项。** `intersect` 对一个活跃删除范围与 `redo` 的**每个**交集执行一次 `push`，所有删除扫描结束后才合并。取一次长插入，先交付 `m` 个各自覆盖整段的并发删除，再交付同一 intent 的 `u` 个单字符删除，位置彼此隔开，父版本都只含原插入。最后 `Undo` 这 `u` 个小删除。整段仍被覆盖，净可见变化为零，但 `hidden` 会先收集 `m·u` 对端点。取 `m=u=16,384`，仅这批 `(u32,u32)` 的元素就有 **2 GiB**，尚未计入排序、合并和 walker。这个数是元素量推导，实际 RSS 未测。最小修复是先合并活跃删除范围，再用双指针与已合并的 `redo` 求交；这样无需生成重复交集。[复杂度声明与调用](crates/deve-crdt/src/text/egwalker/walker.rs:954) · [收集后合并](crates/deve-crdt/src/text/egwalker/walker.rs:981) · [逐交集追加](crates/deve-crdt/src/text/egwalker/walker.rs:1560)

**4. 在只有一个字符、始终只有一个 head 的历史中，优化模式也可累计执行 `Ω(L³)` 次控制边访问。** 插入 `x`，令 `c₁=Undo(x)`，之后每个 `cⱼ` 都只 Revert 前一个控制操作，并以它为唯一父。每个 `low` 都是 0，每次提交又清空 walker。处理第 `j` 个控制操作时，先从空基点重放前 `j−1` 个控制操作；重放第 `i` 个时，P 又必须传播经过前面的整条链。因此第 `j` 次至少访问 `Ω(j²)` 条控制边，全链累计 `Ω(L³)`。`stats.replayed` 只数重放的事件，会低估这项工作。另有两个独立成本：一次 `control()` 会为每个有效控制操作重新遍历 reach，在这条链上至少访问 `Ω(L²)` 个节点；反复撤销大 intent 时，持久 cover 池占 `4 × cover 总项数` 字节，即便后续撤销没有可见变化。[重建循环](crates/deve-crdt/src/text/egwalker.rs:683) · [重放时的 P 传播](crates/deve-crdt/src/text/egwalker/walker.rs:909) · [传播循环](crates/deve-crdt/src/text/egwalker/control.rs:120) · [审计投影](crates/deve-crdt/src/text/egwalker.rs:1061)

最小修复是加入按倍数增长的单头链基准，记录传播边数、重放事件数与峰值堆，并修正复杂度说明。连续控制操作可复用上次通过 B1/B2 的 walker，下一次复用仍执行现有准入检查。对旧删除，即便只撤销一次，也可能要从原字符插入处重放几乎全部历史；隐藏 base 目标令 `low=0` 时，连当前确实安全的较晚前缀也会被保守舍弃。[基点选择与复用](crates/deve-crdt/src/text/egwalker.rs:706)

**5. 清空证明把 E 的单调性也写给了会回退的 P。** 取非空基点 `C={I}`，`I` 插入 `x`。依次交付三个都以 `I` 为唯一父的兄弟事件：插入 `a`、删除 `x`、在位置 1 插入 `b`。处理删除后，walker 以 `C` 为基点，P 中的 `x` 隐藏。处理 `b` 时，复用同一个 walker，退回 `I`，`x` 在 P 中重新可见，位置 1 因而合法。B2 在整个过程中成立。代码的 `count_targets` 正确减去该删除；“一旦隐藏就不再可见”这一句缺少版本偏序的限定。最小修复是逐版本写明：对 `C` 中原本可见的字符，P 可见当且仅当 **P 包含的**后缀删除均未命中它；E 及只增长的版本链才具有这里所需的单调性。`C` 中原本隐藏的字符仍可证明始终隐藏。[清空论证](crates/deve-crdt/src/text/egwalker/walker.rs:85) · [基点结论](crates/deve-crdt/src/text/egwalker.rs:143) · [P 的回退](crates/deve-crdt/src/text/egwalker/walker.rs:725)

**6. 错误回滚恢复逻辑记录，但“每个字段都恢复”的测试说明过强。** 在 `with_node_capacity(false, 3)` 上顺序插入 `"abc"`、删除 `b`、撤销该删除，再分别追加 `"X"`、`"Y"`。此时一片叶中有三条记录 `[abc,X,Y]`。再以删除 `b` 的事件为唯一父提交位置 99 的插入。为检查范围，P 回退该 `Undo`，切分 `abc` 时第四条记录使叶分裂。报 `OutOfRange` 后，P 前进并重新合并为 `abc`；两片叶 `[abc]`、`[X,Y]` 都非空，因而保留。逻辑记录、U9 和 stats 可以完全相同，树高已经改变。`Walker`、`Seq` 的 `Debug` 明确略去布局，现有断言观察不到这一点。最小修复是把承诺和测试说明限定在逻辑状态、统计及后续行为，并在拒绝后以相同 ID 提交合法事件；若需要物理布局回滚，则要暂存结构变更。[回滚分支](crates/deve-crdt/src/text/egwalker.rs:938) · [叶分裂](crates/deve-crdt/src/text/egwalker/seq.rs:319) · [仅移除空叶](crates/deve-crdt/src/text/egwalker/seq.rs:414) · [Debug 的边界](crates/deve-crdt/src/text/egwalker/walker.rs:1496) · [回滚测试](crates/deve-crdt/tests/text_egwalker.rs:1162)

## NICE_TO_HAVE

**7. `base_is_admissible` 的返回值文档会误导后续测试。** 空副本、空基点、在位置 1 插入 `"x"` 即可区分：探针返回 `Some(true)`，实际 `apply` 返回 `OutOfRange`。它调用的 `prepare_event` 检查形状和父依赖，位置要到真正应用时才检查。最小修复是注明该探针只判断基点，调用方另行保证主操作位置有效。现有 E7 使用有效的控制操作，不受影响。[探针](crates/deve-crdt/src/text/egwalker.rs:413) · [实际范围检查](crates/deve-crdt/src/text/egwalker.rs:914)

## 已按源码端到端追踪的语义

**清空后的控制操作确实可能需要一个已丢弃的字符。** 代码在复用前检查待提交操作的 `low`，在重建前还检查候选前缀之后的全部既有控制操作。插入的 `low` 是自身事件索引；删除在 P 中选定目标，按所有命中区间取最小插入索引，遇到 E 中已隐藏、无法识别的 base 目标就降到 0。`Undo` 对整个 cover 取最小值，`Revert` 对整批目标取最小值。沿因果 DAG 归纳，长链、批量目标和暂时无净变化的目标都保留下界。于是能翻转某字符的操作会迫使基点退至该字符插入之前或恰在其索引处。其他命中该字符的删除、覆盖其插入的其他 `Undo`，以及竞争的 `Revert`，也都位于重放后缀。这里使用的是本次交付顺序的本地索引。[删除下界](crates/deve-crdt/src/text/egwalker/walker.rs:835) · [控制下界](crates/deve-crdt/src/text/egwalker.rs:630) · [后缀扫描](crates/deve-crdt/src/text/egwalker.rs:549)

**E 的删除位足以表达 v1 的可见性。** 重建时 P 逐事件重放，所以每个删除仍按其原父版本选目标；E 用最终 undone 状态初始化插入，并只把最终活跃的删除并入 `deleted`。在线控制传播按事件索引降序结算所有竞争贡献，再取 primary 的净翻转。对于被翻转删除命中的字符，代码从全部仍然活跃的删除范围重算并集，最后只在净可见性变化时更新 `Doc`。因此撤销多个并发删除中的一个，不会提前恢复字符；撤销最后一个才恢复原 `CharId` 和作者。[重建](crates/deve-crdt/src/text/egwalker.rs:678) · [控制净翻转](crates/deve-crdt/src/text/egwalker/control.rs:122) · [E 重算](crates/deve-crdt/src/text/egwalker/walker.rs:963) · [按原编号复显](crates/deve-crdt/src/text/egwalker/walker.rs:1051)

我在两种模式下手工追踪了下面十个事件。`I` 插入 `"abc"`；`D₁ ∥ D₂` 属于不同 intent，都在 `I` 上删除 `b`。`U₁` 合并两个分支并撤销 `D₁`，`U₂` 随后撤销 `D₂`。其余事件依次以上一事件为父，批量目标按 ID 升序编码。

| 事件 | 源码推导的可见文本 |
|---|---|
| `I`、`D₁`、`D₂` | `abc` → `ac` → `ac` |
| `U₁`、`U₂` | `ac` → `abc` |
| `R=Revert([U₁,U₂])`、`S=Revert([R])` | `ac` → `abc` |
| `T=Revert([U₁,S])` | `ac` |
| `J` 在位置 1 插入 `z`、`V=Revert([T])` | `azc` → `azbc` |

最后 `undone()` 中 `D₁` 仅由 `U₁` 覆盖，`D₂` 仅由 `U₂` 覆盖。`control()` 中 `R`、`T` 的有效集合为空，`S`、`V` 各包含两个删除，`U₁`、`U₂` 各包含自己的删除。优化模式下 `J` 可在清空后走快路径；处理 `V` 重放 `J` 时，隐藏的 `b` 仍是右 origin，最终恢复的是 `(I,1)`。这条路径也与原论文的适用边界一致：Eg-walker §3.5–3.6 给出临界版本和占位符重放，FugueMax 定义 6 给出右兄弟顺序；本仓库的持久撤销还依赖上述 B2 下界。[插入定位](crates/deve-crdt/src/text/egwalker/walker.rs:1119) · [Eg-walker 原论文 §3.5–3.6](https://api.repository.cam.ac.uk/server/api/core/bitstreams/5b788146-546f-46f7-a40c-fe8bb94034f2/content) · [FugueMax 原论文，算法 1 与定义 6](https://arxiv.org/pdf/2305.00583)

## NEEDS_VERIFICATION

**8. 最薄弱的测试是大删除的中间身份、控制池跨块，以及深链的实际成本。** E7 明确断言拒绝哪个非空基点以及重放多少事件；E15 确实把 P 退过竞争 `Revert`；`walked_delete_lows` 也区分了精确下界和隐藏 base 的回退。5,000 字符测试跨字符存储块并使用容量 3，但在删除和再次删除的中间步骤只断言长度，最终才比较几个 Eg 模式的完整输出。一个删错等长区间、最后又恢复整段的实现可以逃过这条特定断言。U4 的源码确实逐事件比较四个实现，但随机门限为 40 步，不能替代这项大输入检查。[E7](crates/deve-crdt/tests/text_egwalker.rs:1085) · [E15](crates/deve-crdt/tests/text_egwalker.rs:1127) · [两种下界](crates/deve-crdt/tests/text_egwalker.rs:1197) · [大删除断言](crates/deve-crdt/tests/text_egwalker.rs:1425) · [U4 比较与规模](crates/deve-crdt/tests/text_differential.rs:234)

最小补证是给大删除的每个检查点直接断言幸存的 `(op,offset,author)` 范围；用 65 个同 intent 主操作和 64 个 `Undo` 让最后一个 cover 从池偏移 4095 跨过 4096；用上面的单头长链和重叠范围历史单独记录传播边数、临时区间数及峰值内存。这样能区分字符数组跨块、控制列表跨块和控制传播的成本。

## 未覆盖

- 未运行 Cargo、差分、穷举、变异测试或基准。调用方报告的通过数、C2 增量和本 HEAD 的 B2 性能门槛均未独立复现。
- 未实测 32 位目标、分配失败、真实 `u32` 上限或 768 MB 环境的 RSS。上述容量分支、复杂度下界和树布局变化均来自源码推导。
- 未对所有 FugueMax 树形做形式化证明，也未重新审计未改动的 B2 B 树和 `ReferenceText` 全实现。
- 未覆盖 rules v2 的 horizon、压缩与快照恢复、账本授权、文件树撤销。
