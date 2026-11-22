# B2 kernel diff — GPT-6.2 review and delta review (2026-11-22)

- **Scope.** `git diff main...work/1b-b2 -- crates/`: the B2 rewrite of the Eg-walker kernel.
  - New modules: `seq.rs`, an order-statistic B-tree; `doc.rs`, a run-length document; `store.rs`, struct-of-arrays storage with an id index and the critical-prefix stack.
  - Rewritten: `egwalker.rs` and `walker.rs`.
  - Tests: `egwalker_structures.rs`.
- **Run.** `codex exec -m gpt-6.2-astra`, `model_reasoning_effort=xhigh`, `-s read-only`, `--search`, exit 0, about 10 min at `e58b11639`, then about 8 min at `803e7cca9`.
- **First review: BLOCKER, plus 5 should-fix.**
  - **The blocker** was in Claude's own commit `e58b11639`: `CapacityExceeded` was checked before the range check, masking `OutOfRange`.
  - **Should-fix:**
    - S2's tree-height bound is false (the reviewer gave a model counterexample);
    - `visible()` panics on 32-bit targets for documents above about 30 M characters;
    - `visible()` scans delete runs;
    - `diff` heap size grows with parent edges;
    - repeated full replays happen on a root-and-merge pattern.
  - **Verified:**
    - no counterexample to `(CharId, value, author)` equality within capacity;
    - the critical-prefix test without graph search, by proof check and an independent enumeration of 33,867 DAGs of up to 6 events.
- **Fixes.**
  - `a9eb1fa51`: capacity is reported after the range check on all three paths, with a test-only limit and a unit test; the complexity notes are corrected.
  - `803e7cca9`: clippy.
  - `ef5964a0f`: a rebuild-path test, mutation-checked by Claude; the `diff` and tree-height bounds are restated.
- **Delta review: PASS, B2 can land.** Old finding 1 is resolved on all three paths, and the `expect`s are safe when capacity is exceeded. Open, all documentation or 32-bit items:
  - 32-bit `visible()`;
  - remaining height-based bounds in other modules;
  - memory-layout and platform notes;
  - a measurement of the repeated-rebuild pattern.
- **Claude's check.** Gates rerun on `main` after the merge (`4b895a004`): fmt; clippy, exit 0; 118 tests, 0 failed; the wasm build of `deve-model`. The bench was rerun on S1, C2 and A1 with the capacity fix in place, and the figures match the B2 artifacts.

## First review (verbatim)

**结论：`BLOCKER`，建议暂缓合并 `e58b11639`。** `CapacityExceeded` 会遮蔽规范要求优先返回的 `OutOfRange`。另有一个可构造的树高反例、一个 32 位目标上的确定性 panic，以及几项影响 B2 性能判断的复杂度偏差。对于容量内的成功回放，我没有找到 `(CharId, value, author)` 与 `ReferenceText` 不同的反例。

审查基于干净的 `work/1b-b2` 工作树，按指定的三点差异读取了全部 8 个文件。`main` 为 `f7ba48751`，共同祖先为 `02dc16605`。当前目录没有 `bundle/`，以下行号均指分支实际源码。全程只读，未运行 Cargo。下文把源码推导、独立模型结果和待执行验证分别标明。

## 阻塞与主要发现

1. **BLOCKER — 容量检查抢在位置校验之前。** 空副本收到无父事件的 `Insert(pos=1, text="a" 重复 u32::MAX 次)`。长度恰好可表示，不触发 `InsertTooLong`。`ReferenceText` 返回 `OutOfRange { pos: 1, len: 0, visible: 0 }`。Eg-walker 在进入任何一条 `check_range` 路径前就返回 `CapacityExceeded`。这会把确定无效的操作报告为副本资源不足，与本次新增的规范句和错误类型说明同时冲突。**已静态走通两种实现。** 最小修复是预先计算容量是否足够，在各路径取得正确父版本长度后，统一按“位置、容量、提交”的顺序处理。复用 walker 时，两种失败都要恢复旧 prepare。用测试专用小上限即可覆盖同一载荷的 `pos=0` 和 `pos=1`，无需分配数 GB。[egwalker.rs:459](crates/deve-crdt/src/text/egwalker.rs:459) · [reference.rs:315](crates/deve-crdt/src/text/reference.rs:315) · [1a-semantics.md:53](docs/work/1a-semantics.md:53) · [error.rs:54](crates/deve-crdt/src/error.rs:54)

2. **SHOULD_FIX — S2 声称的树高上界不成立。** 取 `cap=3`，反复向最右叶追加。每次追加后，沿最右路径，把每个旁支子树删到仅剩一项。旁支仍非空，因此 `remove_leaf` 会保留单孩子祖先，最右路径仍能继续分裂。按源码的四项对半分裂和仅删空节点规则，独立树形模型在第 32 次追加时得到 `height=4`，历史峰值仅 10 项；第 4096 次追加时为 `height=11`，峰值仅 24 项。这个构造中，每层只需保留常数项，故树高也不能按历史峰值项数取对数。**反例由模型复算，未执行 Rust `Seq`。** S3 的和与 S4 的叶链可以始终正确，现有 `check()` 仍会通过。最小修复是把查询界改为 `O(B·实际树高)`，补上交替增长和稀疏化的回归。若 B2 需要对当前规模的对数保证，删除时必须维护最低占用率或触发重建。[seq.rs:18](crates/deve-crdt/src/text/egwalker/seq.rs:18) · [seq.rs:423](crates/deve-crdt/src/text/egwalker/seq.rs:423) · [seq.rs:741](crates/deve-crdt/src/text/egwalker/seq.rs:741)

3. **SHOULD_FIX — 32 位目标上，合法且能存下的文档可以使 `visible()` 确定性 panic。** 单个根事件在位置 0 插入 30,000,000 个 ASCII 字符，远低于三个 `u32` 上限，文档只需一个 span。随后 `Vec::with_capacity(self.doc.len())` 为每个 `VisibleChar` 请求至少 72 字节，共 2,160,000,000 字节，超过 32 位 `isize::MAX`。这在 debug 和 release 都是容量 panic，即使机器仍有空闲内存。**由字段宽度、调用路径和标准库契约确定，未在 32 位运行。** 当前 wasm 门禁只编译 `deve-model`。若 `deve-crdt` 支持 32 位，需在提交前保证整个返回向量可表示，或提供可失败、可分段的物化接口并明确原接口边界。另应将人工构造 `Prep::Del(u32::MAX as usize)` 后再加一的测试限定在 64 位。[egwalker.rs:533](crates/deve-crdt/src/text/egwalker.rs:533) · [text/mod.rs:22](crates/deve-crdt/src/text/mod.rs:22) · [walker.rs:1152](crates/deve-crdt/src/text/egwalker/walker.rs:1152) · [Rust `Vec::with_capacity` 契约](https://doc.rust-lang.org/std/vec/struct.Vec.html#method.with_capacity)

4. **SHOULD_FIX — `visible()` 可以为两个可见字符线性扫描整段删除历史。** 根事件插入 `x` 重复 `m` 次再接 `a`，随后沿单链执行 `m` 次 `Delete(0,1)`，最后追加 `b`。结果是 `"ab"`，两个字符编号连续，`N=2, S=1`。输出 `a` 后，循环逐个读取中间的 `m` 个 delete 才找到 `b`，实际为 `Θ(m)`，与文档的 `O(N + S log |G|)` 不符。**已从编号、span 合并走到物化循环。** 最小修复是让遇到 delete 的分支按下一字符编号调用 `event_of_char(n)` 跳过整段，并据此修订上界。若要保留原上界，可维护只含 insert 的后继索引。[egwalker.rs:105](crates/deve-crdt/src/text/egwalker.rs:105) · [egwalker.rs:560](crates/deve-crdt/src/text/egwalker.rs:560)

5. **SHOULD_FIX — `diff` 的时间和临时堆空间都受父边数支配。** 构造 `n` 个并发根，再构造 `n` 个并发子事件，每个都以全部根为父，最后用一个事件合并全部子事件。这些父集合都是反链。以 `floor=0` 从合并头移到空版本时，弹完子事件、尚未开始弹根的瞬间，堆中有 `n²` 个根条目，整张图却只有 `2n+1` 个事件。相同索引在弹出时才合并。**已静态走通，未测实际耗时。** 结果集合仍正确，但按访问事件数写的 `O(V log V)` 会低估合并峰值。最小修复是按扫描的父边和入堆条目计费，加一项宽 DAG 的峰值测试；若需将堆空间限制为 `O(V)`，应在入堆阶段合并同一索引的标记。[walker.rs:153](crates/deve-crdt/src/text/egwalker/walker.rs:153) · [walker.rs:1089](crates/deve-crdt/src/text/egwalker/walker.rs:1089)

6. **SHOULD_FIX — 单头即清理仍允许重复全量重放。** 先提交长度为 `n` 的单链，此后每轮提交一个新的无父插入，再提交一个同时依赖旧头和新根的合并插入，位置均可取 0。每个新根都使 `k*=0`，每次合并又清掉 walker。经过 `r` 轮，按代码计数，`replayed` 增量恰为 `rn + r(r−1)`。**这是成功事件路径的源码推导，具体延迟未测。** 该策略符合 1a 可见语义，但 B2 点名的重复重建问题仍有短小、合法的见证。最小修复是把这组历史加入 B2 基准，记录 `rebuilds`、`replayed` 和单事件延迟，再据预算决定是否保留可复用状态。[egwalker.rs:379](crates/deve-crdt/src/text/egwalker.rs:379) · [egwalker.rs:526](crates/deve-crdt/src/text/egwalker.rs:526) · [1b.md:204](docs/work/1b.md:204)

## 次要发现与验证缺口

- **SHOULD_FIX — 内存和快速路径说明需要收窄。** 单事件文档的 ID 表首次分配 16 个槽，已经是 64 字节；每个不同作者在 `authors` 和 `author_index` 各存一份完整 `ActorId`。删空文档时，空叶仍留在 arena 的空闲表中，叶内 `Vec` 可以保留先前的分配。快速路径删除跨越 `t` 个 span 时也会做 `t` 轮定位和删除。故“8 字节/span”可作为元素布局，不能据此估算删改后的常驻堆；“一次删除 `O(B log S)`”也缺少跨度参数。`store.rs` 开头还保留了“容量会 panic、没有错误变体”的旧说明。最小修复是分别写明元素大小、保留容量和操作成本，并同步最后一次提交的错误说明。[store.rs:15](crates/deve-crdt/src/text/egwalker/store.rs:15) · [store.rs:291](crates/deve-crdt/src/text/egwalker/store.rs:291) · [seq.rs:437](crates/deve-crdt/src/text/egwalker/seq.rs:437) · [doc.rs:119](crates/deve-crdt/src/text/egwalker/doc.rs:119) · [Rust `Vec` 分配保证](https://doc.rust-lang.org/std/vec/struct.Vec.html#guarantees)
- **NICE_TO_HAVE — 错误回滚测试证明的是逻辑状态相同。** 在未优化模式先提交长单链，再提交一个越界事件，把链上许多已知 ID 都列为冗余父项。`move_to` 会把 `prepare` 扩到足以容纳所有父项，回滚后长度恢复为 1，扩大的容量仍可保留。`Debug` 也有意略去树形和 keymap。**已静态核对；没有找到逻辑记录、统计或后续输出因此变化的反例。** 最小修复是明确“unchanged”涵盖哪些可观察状态。若还要求失败不增加常驻内存，可延后安装候选 frontier。[walker.rs:556](crates/deve-crdt/src/text/egwalker/walker.rs:556) · [walker.rs:997](crates/deve-crdt/src/text/egwalker/walker.rs:997) · [egwalker_structures.rs:369](crates/deve-crdt/tests/egwalker_structures.rs:369)
- **NICE_TO_HAVE — ID 索引的随机化保证应限定平台。** 源码在碰撞后比较完整 `OpId`，负载超过 3/4 前扩表，正常查找有空槽终止；我没有找到碰撞导致认错事件的路径。文档对随机密钥的说明则不能直接推广到 `wasm32-unknown-unknown`，Rust 官方明确说明该目标的标准哈希表没有通常的随机化保证。最小修复是注明目标平台前提。可给测试加入确定性的同槽、跨表尾回绕、扩表后再查询三步用例，补足现有 5,000 个 ID 的随机布局测试。[store.rs:369](crates/deve-crdt/src/text/egwalker/store.rs:369) · [store.rs:569](crates/deve-crdt/src/text/egwalker/store.rs:569) · [Rust wasm32 目标说明](https://doc.rust-lang.org/stable/rustc/platform-support/wasm32-unknown-unknown.html)
- **NEEDS_VERIFICATION — B2 门禁仍缺当前 HEAD 的执行结果。** 原有差分和穷举测试文件确实未变。新增测试实际覆盖了微型节点、级联分裂、四条拒绝路径、跨 4096 字符的身份和值比对，以及与 `ReferenceText` 的比较。最弱的三处是容量错误交叉优先级、树长期稀疏化、以及大量 delete 让相同 `chars_start` 横跨第 4096 个**事件**的边界。现有跨块集成用例只有 10 个事件。最小补证是在可执行环境运行修复后的回归、原样的差分和穷举门禁，并提供 B1 前后测量。本次没有 Cargo、clippy、测试通过率或性能实测结论，`docs/research` JSON 按范围未审。[egwalker_structures.rs:418](crates/deve-crdt/tests/egwalker_structures.rs:418) · [exhaustive.rs:6](crates/deve-crdt/tests/exhaustive.rs:6) · [1b.md:223](docs/work/1b.md:223)

## 已核对的正确性边界

**临界前缀判定成立。** 对旧图中已经临界的长度 `k`，任一索引 `≥ k` 的父事件都因临界性而覆盖整个前缀；若父事件全在前缀内，前缀的极大元只能通过直接列为父项进入父闭包。这也适用于冗余父项。嵌套临界前缀的 frontier 两两不交，故同时保留的 frontier 池元素数不超过事件数，`frontier_end` 的转换有界。我另外用独立内存模型枚举了按固定拓扑编号、最多六个事件的 33,867 个非空 DAG，与直接闭包判定所得的整栈一致。这是对证明的有限复核。[egwalker.rs:297](crates/deve-crdt/src/text/egwalker.rs:297) · [store.rs:482](crates/deve-crdt/src/text/egwalker/store.rs:482) · [Eg-walker 原论文 §3.5–3.6](https://api.repository.cam.ac.uk/server/api/core/bitstreams/5b788146-546f-46f7-a40c-fe8bb94034f2/content)

**记录回滚、右孩子判定和字符边界未见语义反例。** 固定 effect 后，retreat/advance 只改变 prepare 状态。恢复同一 prepare 后，各字符状态相同，W3 的局部合并条件又唯一确定逻辑分段。右孩子判定从中序后继沿左孩子边向上走，到第一条右孩子边时核对父节点，符合 FugueMax 的树序。对于已通过 `has_room` 的状态，累计插入字符数严格小于 `u32::MAX`，合法 span 的排他端点及块内 offset 因而可表示。沿分裂、删空叶、根折叠和复用叶的代码检查，也未发现 S3 求和、S4 双向链或 D2/D3 在正常插删中失效。[walker.rs:310](crates/deve-crdt/src/text/egwalker/walker.rs:310) · [walker.rs:604](crates/deve-crdt/src/text/egwalker/walker.rs:604) · [walker.rs:852](crates/deve-crdt/src/text/egwalker/walker.rs:852) · [FugueMax 原论文 §5.3](https://arxiv.org/abs/2305.00583)

**B3 可以复用 `Seq`，但要改 `Doc` 的重显操作和 walker 的重建基线。** 例如从 `"abc"` 删除再恢复 `b`，现有 `Doc::insert` 会与左边的 `a` 合并后立即返回，使 `[ab] [c]` 仍相邻可合并，违反 D2。另一方面，当前基线只保存可见长度，`Key::Base(position)` 无法直接给出可恢复字符的稳定 ID、树位置和删除目标。B3 的最小正确起点是支持旧编号区间插回并双侧合并，同时从空基线重放，直到能证明某个非空基线满足 §3.3。这里审查的是 B2 留下的接口假设。[doc.rs:97](crates/deve-crdt/src/text/egwalker/doc.rs:97) · [walker.rs:379](crates/deve-crdt/src/text/egwalker/walker.rs:379) · [1b-undo.md:127](docs/work/1b-undo.md:127)

## Delta review (verbatim)

**PASS / no blocker。就 `e58b11639..803e7cca9 -- crates/` 这两个提交，B2 可以合入。** 前次唯一的 BLOCKER 已修复。三条 `apply` 路径都先检查父版本中的位置，再报告容量不足；失败时副本的逻辑状态和计数器保持不变。我没有发现新增的语义、算术或 panic 回归。

六项旧发现中，**1、4 已解决，2、5、6 部分解决，3 仍开放**。最值得保留在交接记录中的运行时问题是 32 位 `visible()` 的确定性 panic。此次新增的 `diff` 复杂度公式也仍有反例。

已核对分支、完整 HEAD 和两个提交的父子关系。bundle 的补丁与 Git diff 逐字节一致，所附源码和四份规范也与该 HEAD 一致。实际 delta 只有四个文件；下文引用的 `doc.rs` 和已有集成测试用于核对声明。

### 按严重度排列的发现

| 级别 | 位置与证据 | 失败机制及影响 | 最小修复 |
|---|---|---|---|
| **SHOULD_FIX · 主要 · 旧 3** | [egwalker.rs:557](crates/deve-crdt/src/text/egwalker.rs:557)、[返回类型 mod.rs:45](crates/deve-crdt/src/text/mod.rs:45) | 32 位副本可以接受一次 30,000,000 个 ASCII 字符的插入。随后 `visible()` 请求至少 `30,000,000 × 72 = 2,160,000,000` 字节，超过 `isize::MAX = 2,147,483,647`。即使内存充足，`Vec::with_capacity` 也会 panic。新注释准确描述了输出上限，`apply` 仍允许形成这个文档。[Rust `Vec::with_capacity`](https://doc.rust-lang.org/std/vec/struct.Vec.html#method.with_capacity) | 为 32 位调用方提供分段物化并迁移读取入口。若要求现有 `visible() -> Vec<_>` 对所有已接受状态均可调用，则需明确批准并写入更小的副本容量约定。 |
| **SHOULD_FIX · 主要 · 旧 2** | [seq.rs:22](crates/deve-crdt/src/text/egwalker/seq.rs:22)、[egwalker.rs:94](crates/deve-crdt/src/text/egwalker.rs:94)、[walker.rs:149](crates/deve-crdt/src/text/egwalker/walker.rs:149)、[doc.rs:119](crates/deve-crdt/src/text/egwalker/doc.rs:119) | S2 已纠正峰值项数的对数界。我按源码的分裂与删除规则做了独立内存模型：`cap=3`，持续向右追加并把侧子树各削到一项，第 32 次追加得到高度 4、峰值 10，第 4096 次得到高度 11、峰值 24。模块开头及调用方仍写 `O(log n)`、`O(B log S)`、`O(B log R)`。此外，一次删除横跨 `t` 个 span，`Doc::delete` 就会重新定位 `t` 次；walked delete 也逐目标 record 循环。 | 用实际文档树高 `H_d` 和记录树高 `H_w`。单次排名查询写 `O(B(H+1))`，其中 `+1` 计入高度为零时的叶扫描。跨 span 删除写 `O((t+1)B(H_d+1))`，walked delete 另计触及的记录和文档更新。 |
| **SHOULD_FIX · 主要 · 旧 5，delta 新公式仍错** | [walker.rs:153](crates/deve-crdt/src/text/egwalker/walker.rs:153)、[堆初始化 walker.rs:1085](crates/deve-crdt/src/text/egwalker/walker.rs:1085) | 取 `n` 个无父独立根，`floor=0`，从最后一个根移动到包含全部根的 frontier。扫描父边数 `P=0`，两个输入 frontier 却产生 `n+1` 次入堆，峰值空间至少为 `Ω(n)`。这一输入也能通过无优化模式的 `apply` 到达。新说明抓到了稠密图中的重复边，漏掉了初始堆项。 | 令 `M = |from| + |to| + 扫描的父边数`，写时间 `O(1 + M log(1+M))`、辅助空间 `O(1+M)`。同时纠正“只访问差集”的摘要，共享事件也可能被弹出并展开。[Rust `BinaryHeap` 操作代价](https://doc.rust-lang.org/std/collections/struct.BinaryHeap.html#method.pop) |
| **SHOULD_FIX · 次要 · 既有说明** | [egwalker.rs:96](crates/deve-crdt/src/text/egwalker.rs:96)、[前缀查找 :305](crates/deve-crdt/src/text/egwalker.rs:305)、[提交 :543](crates/deve-crdt/src/text/egwalker.rs:543) | 单个前缀的成员检查对每个 frontier 元素二分查找 parents。连续失败的请求不会弹栈：对长度 `n` 的单链反复提交越界的新根，每次都能重新扫描同一批前缀。成功快路径也要处理文本、父列表、作者索引和 frontier；单事件插入 `L` 个字符就有 `Ω(L)` 工作。 | 将弹栈摊销限定于成功提交；前缀检查计入 `log(1+parents.len())`。快路径分别列出树编辑、文本与父列表处理、frontier 更新，将 ID 表的期望摊销成本限定在索引操作。 |
| **SHOULD_FIX · 次要 · 内存说明** | [store.rs:26](crates/deve-crdt/src/text/egwalker/store.rs:26)、[egwalker.rs:119](crates/deve-crdt/src/text/egwalker.rs:119)、[seq.rs:442](crates/deve-crdt/src/text/egwalker/seq.rs:442)、[walker.rs:666](crates/deve-crdt/src/text/egwalker/walker.rs:666) | 首个 ID 就分配 16 槽、共 64 字节。每个作者 ID 同时进 `authors` 和 `author_index`。8 字节是 `Span` 元素大小，空叶进入空闲列表后仍可保留 `Vec` 容量；首个存储 chunk 增长也可能搬移元素。walker 另存删除目标：让 `d` 个并发删除都覆盖同一批分属 `m` 个插入事件的记录，可积累 `d·m` 个目标范围。56 字节 record 的尺寸测试仅启用于 64 位。 | 区分元素布局、数组预留容量和实测堆用量，补上作者的两份存储及删除目标池。将 5–11 字节/事件注明为 ID 表进入正常装载区间后的估算。 |
| **SHOULD_FIX · 次要 · 平台说明** | [store.rs:384](crates/deve-crdt/src/text/egwalker/store.rs:384) | 自建线性探测表使用 `RandomState`。在 `wasm32-unknown-unknown` 上，不能从这个类型推出与原生宿主相同的随机播种保证。结果顺序不依赖哈希键这一点成立，探测性能的说明需要平台限定。[Rust 官方目标说明](https://doc.rust-lang.org/rustc/platform-support/wasm32-unknown-unknown.html) | 将随机播种与预期探测性能限定于提供相应随机性的目标。 |
| **NICE_TO_HAVE · 测试缺口 · 旧 1** | [egwalker.rs:617](crates/deve-crdt/src/text/egwalker.rs:617)、[egwalker_structures.rs:394](crates/deve-crdt/tests/egwalker_structures.rs:394) | 新测试第 644 行的重建成功了，后续两个拒绝都走 kept 分支。已有随机测试用计数器区分两种重建并检查越界回滚，但没有压低容量。因此，仅删除重建中的容量判断，新容量测试也可能继续通过。 | 在仅有根 `"ab"`、`limit=5` 的优化副本上，分别提交无父的 `"ccc"`，位置取 `1` 和 `0`。前者应返回 `OutOfRange { pos:1, len:0, visible:0, … }`，后者应返回 `CapacityExceeded`。每次拒绝后分别检查状态及 stats。 |
| **NEEDS_VERIFICATION · 测量 · 旧 6** | [egwalker.rs:111](crates/deve-crdt/src/text/egwalker.rs:111)、[A2 基准记录:102](docs/research/2026-11-22-b2-A2-agent-asc.json:102) | 长度 `n` 的链之后，每轮新增独立根，再合并两个头。第 `j` 轮重建重放 `n+2j` 个旧事件，从 `j=0` 累加恰为 `rn+r(r−1)`。公式成立。仓库的 B2 基准记录来自 `394750a3c`，A2 记录了 8 次重建、59,854 个重放事件；聚合计数无法判定每次的形状，也没有树高字段可验证“实测树都很浅”。 | 增加这条参数化轨迹，记录 `n、r、Δreplayed` 和耗时。若保留树高的实测断言，记录两棵树的最大高度。论文 §3.6 也明确允许单次重放整个事件图。[Eg-walker 原文](https://api.repository.cam.ac.uk/server/api/core/bitstreams/5b788146-546f-46f7-a40c-fe8bb94034f2/content) |

### 容量、回滚与两个 `expect`

**旧 1 在三条生产路径上均已解决。** `prepare_event` 先处理重复 ID、最小缺失父项、空操作和过长插入。恰好 `u32::MAX` 个字符能通过长度转换，所以原反例会继续进入位置检查。空副本、`pos=1` 时，按代码返回 `OutOfRange { pos:1, len:0, visible:0, … }`，与参考实现一致。[规范:48](docs/work/1a-semantics.md:48) · [prepare_event:333](crates/deve-crdt/src/text/egwalker.rs:333) · [ReferenceText:315](crates/deve-crdt/src/text/reference.rs:315)

| 路径 | 端到端核对结果 |
|---|---|
| Fast | 用当前文档长度执行 `check_range`，然后检查 `room`。两处拒绝都在文档修改和 stats 更新之前。[egwalker.rs:485](crates/deve-crdt/src/text/egwalker.rs:485) |
| Kept | 保存旧 prepare frontier，移动到候选 parents，以父版本长度校验。`Result::and` 保留左侧的范围错误；任一错误都走同一条 `move_to(old)`。反向移动恢复 prepare 状态，重新合并后恢复相同的逻辑 records。文档、store、critical、frontier、stats 均未提交。`Debug` 比较覆盖逻辑状态，不能证明树布局和分配容量相等。[egwalker.rs:505](crates/deve-crdt/src/text/egwalker.rs:505) · [walker.rs:550](crates/deve-crdt/src/text/egwalker/walker.rs:550) · [Debug 实现:1000](crates/deve-crdt/src/text/egwalker/walker.rs:1000) |
| Rebuild | `rebuild(&self)` 创建局部 walker 和局部 stats，重放旧事件时传 `doc=None`。范围和容量检查都在首次传入 `&mut self.doc`、安装 walker、合并 stats 之前。包括已有 walker 但其 base 太新的情形，错误都会丢弃临时结果并保留原副本。缺少直接容量用例影响回归保护，本版控制流可以静态确认。[egwalker.rs:387](crates/deve-crdt/src/text/egwalker.rs:387) · [egwalker.rs:522](crates/deve-crdt/src/text/egwalker.rs:522) |

**`room == false` 时两个 `expect` 都会执行，转换仍然安全。** 它们读取的是提交前的事件数和已插入字符数。从空 store 开始，生产代码唯一的 `store.push` 在三条路径通过容量判断后执行，而 `has_room` 对提交后的事件数、字符数、父链接数分别做 `checked_add`，并要求严格小于 `u32::MAX`。因此可达副本的两个旧值都严格小于该上限。即使候选操作使加法溢出，失败也只影响 `room`。32 位上范围加法饱和到 `usize::MAX` 时，该值仍大于可达的可见长度，会被正确拒绝。[两个 expect:474](crates/deve-crdt/src/text/egwalker.rs:474) · [has_room:286](crates/deve-crdt/src/text/egwalker/store.rs:286) · [唯一生产提交点:546](crates/deve-crdt/src/text/egwalker.rs:546)

非测试构建固定使用 `u32::MAX`；单测默认 `limit=None` 时采用相同判定。唯一的 `set_limit` 调用传 `5`，同时降低三项上限。测试 setter 本身允许传更大的值，若要让未来测试也严格保持生产上限，可在 setter 取 `min`。第二个提交只把 `and_then` 改成 `and`，提前构造的右侧结果没有副作用。delta 没有新增 lint suppression。[store.rs:287](crates/deve-crdt/src/text/egwalker/store.rs:287) · [egwalker.rs:507](crates/deve-crdt/src/text/egwalker.rs:507)

### 其余复杂度结论与覆盖边界

- **旧 4 已按“修正上界”解决。** `visible()` 每个 span 二分查找首个插入，随后按 chunk 输出字符，并逐个跳过中间的 delete 事件。先插入 `xᵐa`，连续 `m` 次删除首字符，再追加 `b`，最终只有一个 span、两个可见字符，仍需跳过 `m` 个删除事件。`O(N + S log |G| + E_s)` 覆盖了这个反例，其中 `E_s` 按所有 span 的实际扫描工作累计。[egwalker.rs:556](crates/deve-crdt/src/text/egwalker.rs:556) · [跳过 delete 的循环:584](crates/deve-crdt/src/text/egwalker.rs:584)
- **walker 的局部结论有成立范围。** 区域内 `K` 条记录的排序、二分和带缓存的祖先查找支持 `O(K log(K+1))`。右孩子检查的每一步是 keymap 查找加一次叶扫描；叶分裂还可能更新 `O(B)` 个 keymap 条目。重建确实重放 `D` 个事件，其总时间要累计这些实际成本。`check_invariants` 还逐删除目标访问字符，同一字符可被访问多次。[walker.rs:432](crates/deve-crdt/src/text/egwalker/walker.rs:432) · [区域排序:788](crates/deve-crdt/src/text/egwalker/walker.rs:788) · [不变量检查:959](crates/deve-crdt/src/text/egwalker/walker.rs:959)

本次未运行 Cargo、32 位二进制或实际四十亿字符用例。调用方报告该 HEAD 的 fmt、clippy、118 项测试及 `deve-model` wasm 构建通过；后者不覆盖 `deve-crdt` 的 32 位物化。上面的错误顺序、回滚、计数公式和 32 位字节上限来自源码与标准库契约，树高数字另经独立模型复现。实际耗时、峰值内存和精确 HEAD 的基准结果仍未独立验证。
