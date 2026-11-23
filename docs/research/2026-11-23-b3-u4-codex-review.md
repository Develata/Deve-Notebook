# B3 U4 (generators, model, differential, exhaustive) — GPT-6.2 review (2026-11-23)

- **Scope:** `work/1b-b3-integration` at `64e2d0eaf`, the U4 files and fixtures E20–E22.
- **Run:** `high`, exit 0, 420 s.
- **Verdict:** 2 blockers in the gates. The zero-control branch of U11 checks only `visible()`, and the U10 replays can repeat orders.
- **Confirmed:** the shadow-tree argument, all 16 shard counts, and fixtures E20–E22 with the three V1 error fixtures.
- **Fixes:** on `work/1b-b3-fu4`.

## Review, verbatim

**结论：有两项 BLOCKER，均在验收门禁。** 无控制操作的四事件历史漏检两项 U9 输出；固定扫描中也确有历史允许至少四种因果顺序，却只检查了三种。另一方面，插入影子树在生成器的尺寸界内成立，16 个分片的计数全部吻合，E20、E21、E22 和三个 V1 错误 fixture 的预期值也都正确。

已核对分支 `work/1b-b3-integration`、提交 `64e2d0eaf37c8b8db79eef121c6405d2a4805fe4`。下文的计数和覆盖率来自按源码在内存中做的独立复算。全程只读，未运行 Cargo，也没有把复算当作 Rust 副本通过测试的证据。

## 按严重度排列的发现

**BLOCKER 1 — U11 的零控制操作分支没有验全 U9。** `text_undo::candidates` 在前三个事件都为主操作时，禁止第四个事件继续取主操作。委托给 1a 的 `text_step` 只读取三个副本的 `visible()`。具体反例是四个并发根插入：一个副本若在收齐第四个根时仍返回正确文本，却在 `control()` 中多报一条记录，两条穷举路径都无法发现。前三事件作为前缀被检查，不能覆盖第四步才出现的错误。最小修复是在现有 1a `text_step` 对每个副本再断言 `undone().is_empty()` 和 `control().is_empty()`。无需增加枚举维度或改变任何计数。[U11 规范](docs/work/1b-undo.md:317) · [末步剪枝](crates/deve-crdt/tests/exhaustive.rs:832) · [1a 实际比较项](crates/deve-crdt/tests/exhaustive.rs:455)

**BLOCKER 2 — U10 的四次回放可能重复，固定扫描中已有反例。** 扫描索引 `75` 生成三个根插入 `3、5、1`，以及仅依赖 `5` 的 `Undo 2`。这组事件有 `4!/2 = 12` 种因果顺序。按实际随机种子复算，四次回放依次为 `[3,5,1,2]`、`[3,1,5,2]`、`[5,3,1,2]`、`[3,1,5,2]`。300 个样本中，有 **14 个含控制操作的历史**明明有至少四种顺序，却没有检查四种不同顺序。最小修复是保留随机抽样并去重，遇到重复时用已有的 `delivery_orders` 补足 `min(4, 可用顺序数)`。此外，当前函数只在同一顺序内比较四个实现；让它返回最终 U9，再与创建顺序的最终值比较，就能在这批历史上直接检查 U8。U1 已有这样的跨顺序断言，可供复用。[四次回放](crates/deve-crdt/tests/text_differential.rs:266) · [扫描种子](crates/deve-crdt/tests/text_differential.rs:353) · [U1 的 U8 断言](crates/deve-crdt/tests/text_reference.rs:1637)

**SHOULD_FIX — `proptest` 的固定种子不能保证 32 位与 64 位得到同一批 384 个用例。** `replicas`、`steps` 的策略都是 `RangeInclusive<usize>`。锁定的 proptest 1.12.0 在 64 位目标上用 `Uniform<u64>` 采样，在 32 位目标上用 `Uniform<u32>`，会改变随机流的消耗。宏还会读取 `PROPTEST_RNG_SEED` 等环境覆盖项。手写的 300 种子扫描没有这个问题。最小修复是用 `u8` 或 `u32` 生成这两个小范围参数，再转为 `usize`，并明确记录验收环境的随机配置。另外，此新测试指定的 `text_differential_undo.txt` 未收录在该提交中，和 1a 对回归种子文件的约定不符；补一个与原门禁相同的空种子文件即可。[策略及文件路径](crates/deve-crdt/tests/text_differential.rs:276) · [1a 约定](docs/work/1a.md:47) · [proptest 采样源码](https://docs.rs/crate/proptest/latest/source/src/num.rs) · [proptest 配置源码](https://docs.rs/proptest/latest/src/proptest/test_runner/config.rs.html)

**SHOULD_FIX — 模型的 `reach()` 会沿同一条控制记录反复展开。** 取一个插入及其 `Undo U`，令 `R1` 指向 `U`，`R2` 指向 `U,R1`，随后每个 `Ri` 都指向前两个控制操作。按 ID 排好每个目标列表，这是合法历史，而且每个 `reach` 的结果始终只有最初那个插入。求最后一个有效 `Revert` 的 `control()` 时，第 159 行却按 `T(n)=T(n−1)+T(n−2)+O(1)` 展开；单目标长链还会消耗线性调用栈。这个问题不影响四事件计数，但会使较长的合法差分用例耗尽时间或栈。最小修复是用显式工作栈和 `visited`，每次查询只访问每个可达控制操作一次。[模型递归](crates/deve-crdt/src/testkit/undo_model.rs:156) · [查询入口](crates/deve-crdt/src/testkit/undo_model.rs:337) · [参考副本已有的去重遍历](crates/deve-crdt/src/text/reference.rs:321)

**SHOULD_FIX — U14 见证表保留了集成前的结论。** 表中仍称只有 V1 无效输入 fixture 能检查“控制操作可被覆盖”，并称该 mutant 通过所有文本 undo fixture。当前提交的 **E22** 已经用合法输入和完整 U9 输出区分它。文件开头也仍说真实副本测试被忽略，第 61 行仍说规范只给 E17 标了 v2；当前测试已经启用，当前规范给 E16、E17 都标了 v2。最小修复是更新见证和启用状态，将旧 scratch 结果标明为 E22 加入前的记录。`multi_target_reverts > 0` 只证明目标数大于一；E18 所需的批次还含有相互依赖的目标，表中应继续以 E18 为具体见证。[U14 表](crates/deve-crdt/tests/text_differential.rs:28) · [E22](crates/deve-crdt/tests/common/undo_fixtures.rs:849) · [当前 U14 规范](docs/work/1b-undo.md:340)

**SHOULD_FIX — 直接调用模型时，合法的可见位置可能使影子位置转换 panic。** 令 `M=u32::MAX`。先插入 `M` 个字符，再用另一 intent 在位置 `M` 追加 `z`，然后撤销第一笔插入。此时可见文本只有 `z`，在位置 `1` 插入合法，但 `z` 在完整遍历中的零基索引为 `M`，影子位置为 `M+1`，第 248 行的 `expect` 会失败。规范允许实现对容量上限返回 `CapacityExceeded`；生成器也已限制累计插入量，所以当前门禁到不了此例。最小修复是让模型在转换失败时返回容量错误并保持状态不变。[影子位置转换](crates/deve-crdt/src/testkit/undo_model.rs:234) · [生成器尺寸界](crates/deve-crdt/src/testkit/mod.rs:250) · [容量规则](docs/work/1a-semantics.md:48)

**SHOULD_FIX — 若按整个 U4 工作项验收，共享 `tree_history` 仍只生成 `Move`。** U4 目标点名了两个共享生成器。`tree_history` 唯一构造事件的位置固定为 `TreeOp::Move`，所以任何种子产生的共享树历史都没有 `Undo` 或 `Revert`。U3 自己的 `history_strategy()` 确有控制操作覆盖。最小修复是给共享 testkit 增加保留既有 move-only 行为和指纹的树 undo 入口，或由工作项明确将该义务交给 U3。这不影响下文复算的文本数字。[U4 目标](docs/work/1b-b3.md:86) · [共享生成器](crates/deve-crdt/src/testkit/mod.rs:546) · [U3 独立入口](crates/deve-crdt/tests/tree_moveop.rs:1227)

**NEEDS_VERIFICATION — 真实 Rust 执行、分片耗时及历史 mutation 结果。** 源码确认三种副本和模型的比较已启用。没有该提交的测试输出可确认它们实际通过，也没有真实副本在 debug 下每个分片的耗时。文档的约 15 秒来自替身外推。U14 所称 scratch mutation 执行同样没有随附可核对的输出。最小补证是提供该 SHA 的文本门禁结果、16 个真实比较分片的耗时，以及声称执行过的 mutant 与首个失败用例的对应记录。[耗时声明](crates/deve-crdt/tests/exhaustive.rs:728) · [已启用的比较分片](crates/deve-crdt/tests/exhaustive.rs:1205)

## Q1 · 影子树为什么成立

**在生成器的尺寸界内，没有找到让树结构分叉的历史。** 承担证明的是第 237–246 行的两步变换。模型先在父版本 `V` 的撤销感知可见序列中选出真正的左原点 `L`，再把影子位置设为 `L` 在 **`V` 的完整遍历**中的索引加一，根对应零。影子事件的父集取 `V` 中的全部插入，所以它恢复的闭包恰好包含这些插入。仓库的 `Frontier` 明确允许冗余祖先。树父节点和右原点均来自因果过去或同批插入，因此把全局遍历限制到 `V` 保持旧节点的相对顺序。[位置及父集变换](crates/deve-crdt/src/testkit/undo_model.rs:221) · [Frontier 契约](crates/deve-model/src/frontier.rs:6)

于是两边得到同一个 `L`、同一个完整遍历后继，也对“`L` 在 `V` 内是否有右孩子”得到同一答案。隐藏孩子仍参与判断，并发但不属于 `V` 的孩子被排除。多字符插入的后续字符都接在前一个字符右边并继承首字符的右原点，归纳随之成立。E20 检查隐藏孩子，E21 检查隐藏右原点。这里的独立性限于 undo 状态和位置映射；模型与 `ReferenceText` 共用字符放置代码，二者一致本身不能证明那份代码正确。[实际放置分支](crates/deve-crdt/src/text/reference.rs:618) · [版本限制与遍历稳定性](crates/deve-crdt/src/text/reference.rs:35) · [FugueMax 原论文 §5.3、定义 6](https://arxiv.org/pdf/2305.00583#page=8)

## Q2 · 枚举与 mutant

独立复算按因果闭集选择父版本，枚举合法操作、键与剩余 ID。每条交付路径计一次；每步都取最小就绪 ID 的路径再计为一个历史。**16 个分片逐项吻合**，不只是总和吻合。两事件层也可直接手算为 `4 × 2 × 3 × 3 = 72`，分别对应插入 ID、插入文本、主操作键和 Undo ID。[候选操作](crates/deve-crdt/tests/exhaustive.rs:829) · [规范顺序判定](crates/deve-crdt/tests/exhaustive.rs:215) · [固定计数](crates/deve-crdt/tests/exhaustive.rs:1106)

| 含 1–2 个控制操作的历史 | 历史数 | 交付路径数 |
|---|---:|---:|
| 恰好 2 事件 | 72 | 72 |
| 恰好 3 事件 | 10,872 | 16,416 |
| 恰好 4 事件 | 1,189,464 | 3,067,920 |
| **至多 4 事件合计** | **1,200,408** | **3,084,408** |

三个键可分别区分“同作者、不同 intent”和“同 intent、不同作者”。控制操作自身的键不参与正确的覆盖判定，但其作者是 U9 输出字段，源码另有三作者、改名和独立撤销者检查。**共享键能杀死所问 mutant，不过光有键碰撞还不够，碰撞必须位于后一个 Undo 的过去。** 具体取链 `I₁(B,0) → U₂(target=B,0) → U₃(target=B,0)`。按 `id % 3`，`U₂` 自身的键恰为 `(B,0)`。正确的 `undone()` 只有 `1 ↦ [2,3]`。即使错误实现排除了 Undo 自身，只要允许覆盖更早的控制操作，也会把 `2` 错列入覆盖结果。若错误实现把这种覆盖解释为取消，E22 还能从可见文本中辨认它。两控制操作界无法包含多目标 Revert 或 Revert-of-Revert，这两类由固定扫描和具名 fixture 补充。[键推导](crates/deve-crdt/tests/exhaustive.rs:868) · [过去中的键碰撞标志](crates/deve-crdt/tests/exhaustive.rs:974) · [作者传递断言](crates/deve-crdt/tests/text_differential.rs:425)

## Q3 · 实际覆盖率

按源码独立重建了两组各 300 个历史。复算先与已提交的 testkit 指纹交叉核对：默认 seed `1` 得到 `902110874a94bc5f`，testkit 的 300 个历史合计得到 `c000c41495801f76`，两者均吻合。下表每格是**至少包含一次该情形的历史数**。[指纹断言](crates/deve-crdt/tests/testkit.rs:740) · [统计谓词](crates/deve-crdt/src/testkit/mod.rs:689)

| 情形 | 差分扫描 / 300 | testkit 扫描 / 300 |
|---|---:|---:|
| Undo | 249 | 252 |
| Revert | 163 | 155 |
| Revert 的目标含 Revert | 68 | 61 |
| 多目标 Revert | 96 | 83 |
| 同一个 Undo 覆盖两个并发主操作 | 88 | 78 |
| Undo 覆盖 Delete | 105 | 107 |
| 编辑的因果过去含控制操作 | 213 | 211 |

**这些事件确实被接到真实副本的测试入口。** 覆盖率测试与 `undo_sweep_agrees` 调用同一个 `undo_sweep()`；后者对每个事件依次调用 `ReferenceText`、优化和未优化的 `EgWalkerText`、`UndoTextModel`，并在每一步比较完整的 `visible()`、`undone()`、`control()`。七项覆盖率均达到源码阈值。“Undo 覆盖 Delete”统计的是覆盖关系，同一字符还可能被其他 Delete 隐藏，因此不能从 105 推出有 105 个历史观察到字符重新出现。[逐事件比较](crates/deve-crdt/tests/text_differential.rs:236) · [同一扫描的统计及回放入口](crates/deve-crdt/tests/text_differential.rs:303)

## Q4 · 六个 fixture 的手算

三条成功 fixture 中，下表每个字符的 offset 都是 `0`，作者取自原插入。`c ↦ S` 在控制列表示控制操作 `c` 的 `effective_on`。三个错误用例均满足重复 ID 和缺失父节点的前置检查，所以能到达预期的 V1 错误。[U9 定义](docs/work/1b-undo.md:318) · [V1 与错误优先级](docs/work/1b-undo.md:178)

| Fixture | 手算结果 |
|---|---|
| [E20](crates/deve-crdt/tests/common/undo_fixtures.rs:664) | 第 3 步只有 `y₃` 可见，`undone={1:[2]}`，控制 `2↦{1}`。隐藏的 `x₁` 仍是根的右孩子，因此 `y₃` 挂在 `x₁` 左侧。`R₄` 后为 `y₃x₁`，`undone=∅`，控制 `2↦∅, 4↦{1}`。正确。 |
| [E21](crates/deve-crdt/tests/common/undo_fixtures.rs:878) | `x₆` 与 `y₅` 都是 `a₁` 的右孩子，右原点分别为 `end`、隐藏的 `b₂`。右原点逆序使 `x₆` 在先。第 6 步为 `a₁x₆y₅b₂`，随后位置 1 的 Delete 删去 `x₆`，终态为 `a₁y₅b₂`。两处均有 `undone=∅`，控制 `3↦∅, 7↦{2}`；`b₂` 保留作者 B。正确。 |
| [E22](crates/deve-crdt/tests/common/undo_fixtures.rs:849) | 第 3 步仅 `y₃` 可见，`undone={1:[2]}`，控制 `2↦{1}`。`U₄` 与 `U₂` 自身的 intent 键匹配，但只能覆盖主操作 `3`。终态文本为空，`undone={1:[2],3:[4]}`，控制 `2↦{1},4↦{3}`。正确。 |
| [V1 · Undo 仅经 `auth_deps` 可达](crates/deve-crdt/tests/common/undo_fixtures.rs:1041) | `text_parents=∅`，可覆盖主操作集合为空，故为 `EmptyUndo(2)`。正确。 |
| [V1 · Revert 仅经 `auth_deps` 可达](crates/deve-crdt/tests/common/undo_fixtures.rs:1049) | `replay_past(3)={1}`。控制操作 `2` 已交付，但不在这个过去中，故为 `InvalidRevert(3)`。正确。 |
| [V1 · 有效控制目标后跟主操作](crates/deve-crdt/tests/common/undo_fixtures.rs:1057) | `[2,3]` 已排序、无重复，两个 ID 都在过去。目标 `2` 是 Undo，目标 `3` 是 Insert，因此整批返回 `InvalidRevert(4)`。正确。 |
