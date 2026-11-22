# B3 U3 (tree undo and V4) — GPT-6.2 review (2026-11-23)

- **Scope:** `work/1b-b3-integration` at `64e2d0eaf`, the U3 files.
- **Run:** `xhigh`, exit 0, 408 s.
- **Verdict:** PASS, no blocker. There are 5 should-fix items (complexity bound, the unplacement claim, the generator V4 assertion, two `InvalidRevert` probes, shared `tree_history` without control ops) and 2 nice-to-have items. They are fixed on `work/1b-b3-fu3` and `work/1b-b3-fu4`.

## Review, verbatim

**PASS / no blocker（U3 运行时，rules v1、空 horizon）。** 在指定提交 `64e2d0eaf37c8b8db79eef121c6405d2a4805fe4` 上，我没有找到能让 `MoveTree` 的 `nodes()`、`undone()`、`control()`、错误优先级或错误后的状态偏离定义的历史。找到了一个错误的复杂度上界、一条被合法历史推翻的迁移说明，以及几处能放过具体错误实现的测试。共享 `tree_history` 也仍缺 B3 U4 要求的控制操作。

已核对分支、提交和审查材料。给定 diff 与从两个提交重新取得的范围差异逐字节一致，三份规范也与仓库版本一致。覆盖论证在 `6aec8aa88` 和测试模块文档里。`64e2d0eaf` 本身的提交说明只有启用集成测试的标题。

### 审查发现

1. **SHOULD_FIX — V1/V4 回溯的最坏上界漏算了父边。** `seen` 和 `found` 保证每个顶点至多**展开**一次。同一顶点仍能经许多父边反复入栈、出栈并查询 `events`。取 `k` 个并发的 `aᵢ = New(ROOT)`，再取 `k` 个并发的 `bⱼ = New(ROOT)`，每个 `bⱼ` 都以全部 `aᵢ` 为父。另有已交付的并发创建 `x`。以全部 `bⱼ` 为父查询 `Existing(x)`，结果正确地是 `UnknownNode`，但一次 V4 校验会处理 `k²` 个来自 `bⱼ` 的父引用。以同一 frontier 撤销 `a₁` 的独立 intent，合法的 V1 校验也有同样开销。两层父集各自都是 antichain。最小修复是把文档上界写为 `O((P+E) log n)`，其中 `P` 是起始父集大小，`E` 是展开的父边数；`check_undo` 还会扫描该 intent 在整个副本上的候选。按**事件数**计可达二次，按路径数没有指数展开。[moveop.rs:270](crates/deve-crdt/src/tree/moveop.rs:270) · [moveop.rs:331](crates/deve-crdt/src/tree/moveop.rs:331) · [moveop.rs:357](crates/deve-crdt/src/tree/moveop.rs:357) · [错误的上界，moveop.rs:614](crates/deve-crdt/src/tree/moveop.rs:614) · [Rust 标准库集合复杂度](https://doc.rust-lang.org/std/collections/#cost-of-collection-operations)

2. **SHOULD_FIX — “节点现在只能因 Undo 离开 `nodes()`”需要限定。** 具体交付顺序为 `1,2,5,4,3`。`1,2` 分别在 ROOT 创建 `x,y`；`5` 只撤销 `x` 的创建；`3,4` 都以 `{1,2}` 为父，分别请求 `y→x` 和 `x→y`，这里的箭头表示“子节点移到父节点下”。交付 `4` 后，`x→y` 成功，`x` 已列出。迟到的普通 move `3` 排在 `4` 之前，`y→x` 成功，重做 `4` 时因成环跳过，**`x` 随普通 move 的到达而消失，期间没有 undone bit 改变**。当前实现得到了这个正确结果。最小修复是把永久保持放置的结论限定为纯 move 历史，并把上述交付顺序加回迁移后的回归测试。现有替代测试只覆盖最后到达的是 `Undo`。[tree_moveop.rs:618](crates/deve-crdt/tests/tree_moveop.rs:618) · [exhaustive.rs:135](crates/deve-crdt/tests/exhaustive.rs:135)

3. **SHOULD_FIX — 生成器的独立 V4 断言把当前事件算进了自己的 past。** 单事件 `id=1, parents={}, New(parent=node(1))` 就能通过 `creator_in_past`，因为 `past` 起始已含 `1`，查创建者时又扫描了包括当前事件的整个历史。后面的 `MoveTree::apply` 会拒绝它，所以整项测试目前仍会失败，但独立判据无法识别这个错误。最小修复是先只合并各父事件的闭包，校验完 child 和 parent 后，再将当前 ID 加入供后继使用的闭包。[testkit.rs:359](crates/deve-crdt/tests/testkit.rs:359) · [testkit.rs:390](crates/deve-crdt/tests/testkit.rs:390)

4. **SHOULD_FIX — 树的 `InvalidRevert` 测试缺两种能区分实现的输入。** 令 `c` 创建节点，`u₁ ∥ u₂` 都撤销 `c`，副本已收到两者。探针一以 `{u₁}` 为父，targets 为 `[u₁,u₁]`；探针二仍以 `{u₁}` 为父，targets 为排序后的 `[u₁,u₂]`。两者都应报 `InvalidRevert` 并保持整个副本相等。现有负例测了降序和单个不在 past 的目标，分别挡不住把 `>=` 改成 `>`、把 `all` 改成 `any`。合法生成器又天然排除了这两种输入。最小修复是把这两个探针加入已有的整副本快照断言。当前生产校验的两个条件都正确。[tree_moveop.rs:484](crates/deve-crdt/tests/tree_moveop.rs:484) · [moveop.rs:294](crates/deve-crdt/src/tree/moveop.rs:294)

5. **SHOULD_FIX — B3 集成中的共享 `tree_history` 只能产生 move。** 对任何 seed 和配置，唯一构造事件的分支都写入 `TreeOp::Move`，所以最小合法历史 `c, Undo(c), Revert([Undo])` 对共享调用者不可达。U3 的私有 proptest 生成器能产生这段历史，U3 的随机差分因此有实质覆盖。缺口属于 U4 明写的共享生成器交付。最小修复是提供共享的控制操作生成入口，保留已有 move-only 配置，并对 `Undo`、`Revert` 和三项 U9 输出做固定 seed 检查。[testkit/mod.rs:546](crates/deve-crdt/src/testkit/mod.rs:546) · [私有生成器，tree_moveop.rs:1112](crates/deve-crdt/tests/tree_moveop.rs:1112) · [U4 合同，1b-b3.md:86](docs/work/1b-b3.md:86)

6. **NICE_TO_HAVE — “只更新审计”的测试观察不到是否真的跳过了重放。** 输入就是现有的两个并发 Undo 覆盖同一 move。第二个 Undo 到达时，即使实现从头重放整个日志，`nodes()`、审计输出乃至重算后的日志内容都可以完全相同，现有断言仍通过。相同问题也适用于“从最早变化处开始”与“每次从头开始”的区别。最小修复是在模块内用测试专用观测记录重放条数，分别断言冗余 Undo 为零、非冗余 Undo 恰好包含最早变化项。当前实现的 `if let Some(t0)` 和 `>= t0` 均正确。[tree_moveop.rs:724](crates/deve-crdt/tests/tree_moveop.rs:724) · [moveop.rs:497](crates/deve-crdt/src/tree/moveop.rs:497)

7. **NICE_TO_HAVE — 环长度的覆盖说明强于实际断言。** `New(a,ROOT), New(b,a), New(c,b), Existing(a)→c` 四个顺序事件就能尝试闭合三节点环，且现有四步枚举确实会生成它。需要六个事件的是“三节点先分别创建，再由三个互相并发的 move 闭环”这一特定形状。同时，proptest 将每个 `child != parent` 的环跳过都计为 `cycle`，只出现二节点环便能满足断言。最小修复是收窄六事件的措辞；若要保留“随机样本命中过更长环”的声明，就按实际祖先链长度计数。[exhaustive.rs:140](crates/deve-crdt/tests/exhaustive.rs:140) · [tree_moveop.rs:1268](crates/deve-crdt/tests/tree_moveop.rs:1268)

### 已端到端手工核验

| 问题 | 核验结果 |
|---|---|
| 增量重放、`Filtered` 与环跳过 | 日志按完整时间戳降序。普通 move 插入后回滚并重做 `k+1` 项。控制操作保存每个受影响 move 的初始 bit，完成所有覆盖变化后取净变化的最小时间戳，回滚所有 `ts >= t0` 的项。`Skipped`、`Filtered` 回滚时均无树副作用，重做时重新检查覆盖和成环条件。手推 E6 得到撤销 `x→y` 后原先跳过的 `y→x` 生效；反向变化见发现 2。该回滚顺序与论文 Fig. 4、§3.4–3.5 一致。用户级 `Undo/Revert` 的判据来自仓库 r5。[moveop.rs:409](crates/deve-crdt/src/tree/moveop.rs:409) · [moveop.rs:561](crates/deve-crdt/src/tree/moveop.rs:561) · [Kleppmann 等，作者论文](https://martin.kleppmann.com/papers/move-op.pdf) |
| Lamport、Revert 链与审计 | 所有成功事件都从完整父 DAG 取 `1+max`。U14 两个向量中，竞争改名 `m,n` 的高度分别为 `(4,2)` 和 `(3,2)`，都由 `m` 胜出。对 `u=Undo(c), r=Revert([u]), s=Revert([u,r])`，按时间戳降序处理后，`u,r` 的 `effective_on` 均为空，`s` 为 `{c}`；`undone()` 为空，节点恢复。多个有效 lister 并存时，取消其中一个仍会检查其余 lister。`control()` 保留无效控制操作及其作者，reach 按目标取并集。[moveop.rs:212](crates/deve-crdt/src/tree/moveop.rs:212) · [moveop.rs:525](crates/deve-crdt/src/tree/moveop.rs:525) · [moveop.rs:656](crates/deve-crdt/src/tree/moveop.rs:656) |
| V4 剪枝、错误与原子性 | 每条父边严格降低 Lamport。`in_past` 先比较目标 ID，再剪去高度小于或等于目标的其他分支；`past_from` 保留恰在 floor 的事件并停止向下展开。因此撤销过的创建仍有效，同高度的并发创建不能冒充祖先。`apply` 顺序为重复 ID、最小缺父、保留 child、未知 child、未知 parent；控制操作也先查重复和缺父。所有可返回 `Err` 的检查都在首次写入前。E11、E12 的未放置父子关系及 E19 的树侧 `EmptyUndo` 与此一致。[moveop.rs:241](crates/deve-crdt/src/tree/moveop.rs:241) · [moveop.rs:318](crates/deve-crdt/src/tree/moveop.rs:318) · [moveop.rs:622](crates/deve-crdt/src/tree/moveop.rs:622) |
| 1a 夹具、枚举与共享生成器 | 六个论文夹具的因果边、冲突方向和预期树得到保留。对约定的三节点、唯一 `m<id>` 名称、antichain frontier 字母表，枚举器遍历 `New × 所有合法父` 和 `past 内所有 creator × 所有合法父`，我未发现丢失的 V4 合法 move 形状。冗余父引用和同名兄弟都是合法输入，旧、新枚举均未逐一生成。共享生成器从副本已知创建中选节点，用该闭合集的 heads 作父；按源码可生成非自环尝试、TRASH 和并发分支。固定样本分别对三者设置了频率断言。[tree_fixtures.rs:105](crates/deve-crdt/tests/common/tree_fixtures.rs:105) · [exhaustive.rs:1493](crates/deve-crdt/tests/exhaustive.rs:1493) · [testkit/mod.rs:488](crates/deve-crdt/src/testkit/mod.rs:488) · [testkit.rs:403](crates/deve-crdt/tests/testkit.rs:403) |

**其他性能边界。** 即使父 DAG 稀疏，整次操作也可能超过线性。`k` 个同 intent 的 move 被 `k` 个并发 Undo 全部覆盖，一次批量 Revert 取消它们会遍历 `k²` 个 `(undo, move)` 对。若有 `k` 个这样的批量 Revert，一次 `control()` 重算 reach 至少读取 `k³` 个源集合元素，最终输出只有 `O(k²)` 个 ID。另一个独立例子是深度 `k` 的创建链：只撤销最早创建并重放后续节点，成环检查经过的父链接总数可达二次。这些都是从循环得出的工作量，未测量耗时。[moveop.rs:478](crates/deve-crdt/src/tree/moveop.rs:478) · [moveop.rs:582](crates/deve-crdt/src/tree/moveop.rs:582) · [moveop.rs:755](crates/deve-crdt/src/tree/moveop.rs:755)

**NEEDS_VERIFICATION — 当前提交的运行结果。** 四步纯 move 的固定值从旧版 **1,856,682 个按节点命名归一的历史／8,138,880 个交付顺序**变为 **99,360／249,984**。新版一、二步的 `8` 和 `168` 可独立手算：二步并发创建有 `24` 种，两步因果链有 `144` 种。完整五事件 U11 是 `#[ignore]`，源码记录 **61,027,680 个历史／267,336,000 个顺序**和一次 125 秒的 release 运行。本次按要求没有运行 Cargo，没有修改文件；五事件实跑、随机命中率和生产代码变异运行均未独立复验。若以本提交作集成验收，最小补证是该 SHA 的五事件 release 运行记录。[exhaustive.rs:149](crates/deve-crdt/tests/exhaustive.rs:149) · [exhaustive.rs:1897](crates/deve-crdt/tests/exhaustive.rs:1897) · [exhaustive.rs:1952](crates/deve-crdt/tests/exhaustive.rs:1952)
