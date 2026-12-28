> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Narrow re-review of Claude's fixes (`069f4eb8d..d078f195d`) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). BLOCKER (B2): the antichain shortcut in `deve-ledger`'s maxima could cost a probe per ordered pair where the old rule needed none. Replaced in `d5305b61a`, which the next review blocked too. The tree commands' meaning, the delete's order and the restore's erratum passed. The should-fixes are in `d5305b61a`, `a5c3967d0` and `69bbbbad7`. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

# 审查结论

**BLOCKER，建议暂不通过 `069f4eb8d..d078f195d` 的验收。**

阻塞项是 `b46141181` 引入的性能回退及相应验收失效。存在合法的反链输入，使旧算法完全不需要逐对祖先查询，新算法却执行 \(n(n-1)\) 次查询。新增的两条 required 验收行都无法发现这个问题。

另外，发现一处派生表损坏时的错误处理回退、两处差分测试缺陷，以及若干验收文本和记录问题。

**在派生索引正确的前提下，未发现 `maximal_l` 的结果错误、`witnesses` 的集合错误、`Before` 的状态复用错误或新版 delete/restore 的语义错误。** 上轮 B1 在本次指定的勘误语义下可以关闭，owner 签署仍单独待定。

本次全程只读。已核对补丁涉及的 18 个文件，并在内存中逆向应用补丁、校验前后 Git blob 摘要前缀。以下独立重放数据来自另写的内存模型，没有运行 Rust 测试。

为缩短定位，以下使用这些路径简写。

| 简写 | 路径 |
|---|---|
| `L/` | `crates/deve-ledger/src/store/` |
| `C/` | `crates/deve-core/src/command/` |
| `T/` | `crates/deve-core/tests/` |
| `R/` | `T/commands/tree_change/` |
| `Q` | `T/oracle_commands/change.rs` |
| `LT` | `crates/deve-ledger/tests/command/transaction.rs` |
| `F` | `docs/acceptance/flows.toml` |
| `P5`、`S1`、`S2`、`B5` | `docs/work/` 下相应工作文档 |

---

# 一、BLOCKER

## B2. 新的反链捷径存在二次方回退，两条 required 验收行使用了看不到该开销的计数器

**位置与证据**

- `L/command_cut.rs:249–265,399–443`
- `L/reach/mod.rs:159–216`
- `L/reach/disk.rs:361–381,477–506`
- `LT:1201–1290`
- `T/commands/wide.rs:43–78,83–101`
- `F:2403–2438`
- `P5:195,853,886–887`

### 失败机制

新的 `maximal` 对至少两个已接纳成员先执行 B5 的反链判断。

设 \(n=|S|\)，\(s=\sum_{x\in S}|T(x)|\)，其中 \(T(x)\) 是 L 索引中该成员的祖先 trie。

实际选择规则为：

| 条件 | 算法 | 输入确为反链时的工作量 |
|---|---|---:|
| \(s<n(n-1)\) | `Scan` | 扫描 \(s\) 个条目 |
| \(s\ge n(n-1)\) | `Literal` | 恰好 \(n(n-1)\) 次覆盖查询 |

`Scan` 建立成员的链位置表，然后分别遍历各成员的 trie。它没有合并所有成员的祖先索引，也没有消除共享子树的重复遍历。

上述行为在 `S1:389–408,460–462` 已明确说明。`P5:853` 对算法和开销的描述均不准确。

### 合法反例

构造一个拥有有效 grant 的仓库。

1. 并发创建 \(n\) 个文档，创建操作均无 tree parent，因而分属不同的 L 链。
2. 创建一个树操作 \(J\)，以这 \(n\) 个创建操作为 parents。
3. 每个文档分别产生第一个文本操作 \(t_i\)，其 `parents` 为空，`auth_deps={J}`。
4. 取 \(S=\{t_1,\ldots,t_n\}\)。

这个历史合法。`B5:327–332` 允许通过间接依赖取得文档的创建操作。`S1:397–399` 明确规定 `auth_deps` 不会提供可延伸的链。

于是：

- 所有 \(t_i\) 等高，且彼此不可比较。
- 每个 \(t_i\) 的祖先索引包含至少 \(n\) 条创建操作所属的链。
- 因此 \(s\ge n^2\)，必然选择 `Literal`。

| 算法 | \(n=60\) | \(n=10,000\) |
|---|---:|---:|
| 旧 `by_height` 的覆盖查询 | 0 | 0 |
| 新反链判断的覆盖查询 | 3,540 | 99,990,000 |

旧算法遇到相同高度就停止比较，见 `L/command_cut.rs:432–440`。其剩余工作包括读取高度和排序，Rust 官方文档给出的 [`sort_unstable_by` 最坏复杂度](https://doc.rust-lang.org/std/primitive.slice.html#method.sort_unstable_by)为 \(O(n\log n)\)。

上述反例也适用于一个真正包含所有文档头的命令基线。

对于 rename，旧 `Before` 在基线覆盖当前树头时甚至不需要计算 maxima，见 `../range.diff:78–101`。现在会先执行完整的反链判断。

### 新随机测试自己的输入已经触发这个问题

我按 `LT:1205–1258` 和 `crates/deve-ledger/tests/harness/mod.rs:179–199` 的 SplitMix64，在内存中独立生成历史、显式闭包及各成员的链索引大小。

600 个集合的分类如下。

| 集合类别 | 数量 |
|---|---:|
| 单成员集合 | 61 |
| 多成员反链，选择 `Scan` | 22 |
| 多成员反链，选择 `Literal` | **158** |
| 非反链 | 359 |

这 158 个反链在一次完整的 maxima 遍历中合计产生 **1,282 次逐对查询**。

第一个集合就构成反例。按测试中的零基下标表示，它是 `{31,41}`，两个祖先 trie 大小均为 4，选择 `Literal`，执行两次覆盖查询。

然而 `LT:1280–1285` 只断言 `cut.reads().membership` 不变。

原因在 `L/command_cut.rs:249–257,412`。只有经过 `self.covers` 的调用才增加该计数器。新捷径直接创建 `Query`。`L/reach/disk.rs:367,497–502` 表明这个实例默认没有开启内部工作量计数。

因此，即使把新捷径一律改成 `Literal`，这项计数断言仍然可以通过。

### 影响

- `F:2424` 所承诺的反链无需逐对查询，已有反例。
- `F:2404` 所承诺的 anchor 和 rename 线性祖先查询上界，已有反例。
- `T/commands/wide.rs:76` 还丢弃了两次 rename 的回执，未验证第一次确实提交、第二次确实进入预期的 stale 路径。
- `T/commands/wide.rs:17–40,54–60` 只纳入新增文档，遗漏 `store_S` 原有的文档头，例如 `t0`。参见 `T/commands/main.rs:172–174` 和 `docs/research/2026-12-15-p5-vectors/README.md:27`。
- `L/command.rs:147–188` 将这段额外工作放在写事务内部。仓库锁定的 redb 5.0.0 在其[官方事务文档](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html)中明确说明同时只能存在一个写事务，因而该回退会影响其他写请求。

还应区分命令准备与 B5 trial。后者原本就会执行一次反链检查，见 `L/probes.rs:301–311` 和 `crates/deve-ledger/src/views.rs:129–142`。即使修好准备阶段，也不能直接推导出整个 anchor 命令具有线性总成本。

### 最小修复

1. 在确认所有成员 admitted 后读取高度，等高时直接返回集合。
2. 对其他输入限制反链预检查的工作预算。祖先索引过密时直接采用已有 `by_height`，避免先付出二次方成本再回退。
3. 将真实的 `literal_lookups`、`scan_entries` 和必要的 `node_rows` 纳入自动选择路径的测试计数，分别记录准备阶段和 trial。
4. 加入上述共享宽祖先的固定反例，以及多个规模的稀疏、稠密输入。明确断言两次 rename 的结果。
5. 将 `F:2404,2424` 和 `P5:853,886` 改成经过验证的适用条件和成本上界。

这是本轮唯一阻塞项。它同时涉及真实算法回退和 required 验收对该回退的系统性漏检。

---

# 二、SHOULD_FIX

## S10. 多成员反链绕过了原有的高度行损坏检测

**位置与证据**　`L/command_cut.rs:405–428`，`L/reader.rs:243–247`，`L/disk.rs:163–166`，`LT:421–473`。

**反例**　取已有的 `store_S` 和集合 `{t0,m1}`。两者均为 `c0` 的后继，且彼此不可比较，见 `B5:463–464,490`。在已经打开的 store 上删除 `heights[t0]`，保留正确的 L 索引。

| 调用 | 旧规则 | 新规则 |
|---|---|---|
| `CommandCut::maximal_l` | `StoreCorrupt("heights")` | `Some({t0,m1})` |
| `ReadCut::maximal_l` | `StoreCorrupt("heights")` | `Some({t0,m1})` |

现有损坏测试只使用单成员 `{g1}`，仍然走旧规则，无法发现这个差异。

反过来，若保留正确高度，删除这个等高集合中某成员的 `reach_L_op`，旧规则不会访问它，新规则会报错。两条算法在损坏状态下的可观察错误行为确实不同。

**影响**

`L/engine.rs:549–565` 仍会在新操作投影时读取直接依赖的高度，因而部分缺失仍会被发现。不过检测可能推迟到签名之后，有些路径根本没有后续操作投影。

例如，两个有效且不可比较的候选 grant 中有一个缺失高度，`C/auth.rs:71–85` 的 grant 选择现在可以成功，`C/alias.rs:13–31` 随后可以提交零 op 的别名变更。

普通重新打开数据库时的行数检查也不能覆盖全部情况。`P5:143–145` 已明确记录了补偿性损坏可以通过数量检查。

**最小修复**　在捷径之前统一读取并解码高度，复用结果进行等高判断及必要的排序。将 `LT:421–473` 扩展到多成员反链、非反链及两个调用入口，并验证错误后的 stopped 状态。

当前没有证据表明正常数据库上的 maxima 结果因此错误。

## S11. Alias 差分新增的 facet 会在合法的时钟状态下 panic

**位置与证据**　`Q:769–792,803–805`，`T/oracle/command.rs:304–330`，`S2:1210–1213`。

`of(on)` 只接受成功或者 `Decision::Refused`。然而 `select_grant` 也可以合法返回 `Decision::Unrecorded("ClockUnavailable")`。

**可复现反例**　只需把当前 `0..64` 的种子范围扩到 `0..65`。独立重放定位到 **seed 64，step 21**，均从零开始。

- grant 1 仅覆盖 C，能力为 TEXT，租期 50。
- grant 2 覆盖所有 proposal，能力为 TREE，租期 50，后来被撤销。
- 第 6 步成功写入 `draft → B`。
- 第 21 步请求 `put("draft", Some(B), C)`，此时时钟不可用。

当前分支 B 应当首先返回 `AliasNotAuthorized:Revoked`。假设继续单独检查 C，则会得到 `ClockUnavailable`。

产品和 oracle 可以完全一致。随后的 facet 分类却会在 `Q:781` panic。

**影响**　当前 64 个固定种子没有触发该错误。扩大测试范围时会产生与产品正确性无关的失败。

**最小修复**　显式区分授权成功、终态授权拒绝、时钟不可用三类结果。只有两个分支均产生终态拒绝时，才比较不同拒绝原因。保留 seed 64 作为回归用例。

## S12. `document witness` 仍然可以由纯树操作触发

**位置与证据**　`T/oracle_commands/main.rs:512–523`，`Q:669–671,701–715`。

新增谓词是：

```rust
self.world.ops[d].target != Target::Repository
```

它同时接受 `Target::Tree` 和 `Target::Doc(_)`。

**反例**　`T/commands/anchor.rs:77–94` 已构造一个合法锚点，其唯一 witness 是创建目录的树操作。按上述分类，它会得到 `committed, document witness`。

独立重放还找到一个随机生成器自身的例子。将 anchor 种子范围扩展至包含 **seed 53，step 11**，B 分支基线有两个树操作，均无文档操作，grant 已被覆盖，仍会命中该标签。

当前 48 个种子的八次此标签命中确实包含文档操作，但断言本身没有保证这一点。

**影响**　后续生成器退化成只有树 witness，测试仍有可能声称覆盖了文档 witness。

**最小修复**　将通用标签改为 `content witness`，并为 anchor 单独增加 `matches!(target, Target::Doc(_))` 的覆盖断言。

## S13. 部分 required outcome 仍然漏掉决定结果的前置条件

**位置与证据及反例**

| 位置 | 反例与实际结果 | 最小修复 |
|---|---|---|
| `F:3528–3536` `engine_tree_cycle` | `B=C`，`ROOT/A/x`，A 是目录，x 是文档。`move(A,x)` 满足行中所说的当前后代条件，实际先返回 `NotADirectoryTarget:dst`。见 `C/tree.rs:260–272,149–154` | 限定目标为已放置的目录，且通过更早的检查 |
| `F:3451–3459` `engine_tree_restore_through_ancestor` | `B=C`，存在 `TRASH/A/x` 和 `ROOT/D/x`。恢复到存活的 D 会返回 `NameExists`。见 `S2:790–793`、`R/states.rs:185–195` | 补充 B、C 的 TRASH 条件、目标可用且无重名，以及授权和大小检查通过 |
| `F:3317–3325` `engine_tree_node_unplaced` | 源节点在 C 中位于被删除的祖先下，目标目录在 C 中存活，但创建于 B 之后。实际返回 `NodeNotInBase`。见 `R/priority.rs:42–46` | 补充两个 ID 均属于 B |
| `F:3470–3478` `engine_tree_not_trashed` | 节点在 B 存活，但目标 ID 不在 B。`R/priority.rs:42–46` 已直接得到 `NodeNotInBase` | 补充 containment 已通过 |

上轮指出的 achieved、重复名称、后代变化及非反链锚点的 outcome 已明显改进，见 `F:2300,2321,2342,3490`。

**影响**　现有测试可以全部正确，矩阵仍然描述出与签署优先级相冲突的产品行为。`docs/acceptance/README.md:3–8,125–126` 要求人工核对承诺与规范的语义一致性。

## S14. 差分验收行对每次回答后的独立读取承诺过宽

**位置与证据**　`F:2362`，`Q:83–87,113–118,154–162,175–190`。

实际执行情况如下。

| 命令 | 回答后的检查 |
|---|---|
| 树命令 | 每次读取完整有序树及精确版本 |
| Alias | 每次读取完整映射 |
| Anchor | 检查决定、回执、签名以及成功时的 next base，没有对应的完整树或锚点列表复读 |

**反例**　如果一次 anchor 拒绝错误地污染了可见树缓存，随后其他命令又刷新了缓存，当前 `anchor_in` 本身不会检测到污染。

`P5:872` 对树命令的描述是准确的。`F:2362` 将独立复读写成了整个组合差分的统一承诺。

**最小修复**　按命令类别写清复读范围，或为 anchor 增加相应独立读取。保留现有签名、frame 和 reference Ledger 对照。

---

# 三、NEEDS_VERIFICATION

## V1. 首次运行、变异测试及恢复摘要仍只有作者报告

**位置与证据**　`P5:841,876–880`，`../log-stat.txt:1–32`。

归档中没有包含能独立核实以下历史事实的完整执行证据。

- 第一次运行时 builder 与 oracle 就已一致。
- 13 个固定负控、14 个差分负控、追加的 10 个负控分别实际运行并失败。
- 每次变异后的 SHA-256 恢复检查。
- 两位作者首次接触对方实现的时间。
- 最终候选经过全部要求的测试和验收命令。

`P5:878` 已正确标明早期关于恢复祖先下文件的负控与新解释之间的变化。

**影响**　能够证明源码中存在有效的区分输入，仍无法证明相应变异实际执行过。

**最小修复**　提供绑定候选提交的测试列表、变异差异、预期失败输出、恢复摘要及恢复后的通过记录。没有这些证据时，将上述事项明确标作作者报告。

## V2. Ledger 性能变更的工作项归属需要明确

**位置与证据**　`P5:65–67,407–408,843–848`，`../log-stat.txt:8–27`。

`b46141181` 修改了 `deve-ledger`。P5 文档把该路径划给 P5-4，P5-6 的允许路径清单未包含它。step 4 的提交概述也没有列出这一提交及 `da6b10765`。

该修改没有发现改变存储字节、op 格式或者 crate 方向的证据。

**影响**　现有记录无法确认这个 ledger 变更究竟属于 P5-4 的后续修订，还是已经确认过的 P5-6 范围扩展。

**最小修复**　补齐提交清单和工作项归属，附对应的 ledger 验收证据。无需重新开启整个架构审查。

---

# 四、NICE_TO_HAVE

## N4. Step 4 记录有几处可以直接收紧的陈述

| 位置 | 证据与问题 | 建议 |
|---|---|---|
| `P5:859` | `R/states.rs:84–88` 表明 B 无位置、C 有位置仍可能已经达到请求 | 补充 achieved 优先 |
| `P5:864` | `T/commands/anchor.rs:147–165` 已证明大小不通过时不会进入签名 trial | 补充 containment、授权和 G9 已通过 |
| `P5:872` | `Q:332` 以四分之一概率选择 330 字节，实际重放为 38/160 | 写成选择概率 |
| `P5:874` | `Q:733` 还会产生 `ALL_V1` grant | 写明包含单能力和全能力 |
| `P5:875` | `Q:845–859` 的第二位作者尝试改写，结果被拒绝 | 使用“尝试改写”，限定相同 host key |
| `P5:851,884` | `crates/deve-core/src/cache.rs:361–382,443–464` 只更新受影响的驻留或被观察视图 | 将复制次数限定到实际更新的树视图 |

这些问题主要影响记录精度。

## N5. 规范引用和 covers 仍有遗漏

**位置与证据**　`F:1914–1916,1934–1936,2409–2411,3478,3497`，`docs/acceptance/README.md:3–8,115–126`。

- `engine_wide_base_cost` 还覆盖 `tree.rename` 和 `tree.restore`，目前只列 C6 和 `anchor.create`。
- `engine_tree_not_trashed` 可补 `tree.restore`。
- `engine_tree_descendants_changed` 同时验证 move 到 TRASH，可补 `tree.move`。
- 原有 anchor 创建和 alias CAS 行仍可分别直接引用 `S2:1153,1156`。
- 性能行引用的“反链是自身的 maxima”只能证明集合恒等式，不能证明成本。

**最小修复**　补齐实际适用的 gate，并在 B2 修正后引用经过限定的性能条款。

---

# 五、核心算法的独立复核

以下结论均假定已接纳图有限、无环，L 索引正确，且高度按所有依赖严格递增。

## 1. `maximal_l` 的集合结果

**结论为成立，包含两个调用入口。损坏时的错误等价性不成立，见 S10。**

`L/command_cut.rs:405–415` 在捷径前检查每个成员的 admission 状态。`L/reader.rs:243–247` 和 CommandCut 调用同一个实现。

| 输入 | 判断 |
|---|---|
| 空集合 | 返回空集合 |
| 单成员 | 仍走高度规则 |
| 含未接纳成员 | 返回 `None`，不会进入捷径 |
| 重复 ID | `crates/deve-model/src/frontier.rs:9–13,48–57` 的 `BTreeSet` 已去重 |
| 同一链不同成员 | `Scan` 检测重复 chain，`Literal` 通过自身链位置检测可比较性 |
| 多个 DAG | L 同时纳入 parents 和 auth_deps，见 `L/reach/disk.rs:240–268` |
| 非反链 | 回退到原规则 |
| 写事务 | `L/command.rs:147–188` 使用同一事务内的行，prepare 在 trial 之前完成 |
| 读事务 | `L/reader.rs:152–168,188–199` 在同一个已提交快照中执行 |

反链显然等于其自身的极大元集合。非反链仍用旧算法。旧算法按高度递减处理，每个非极大元必受某个更高的极大元覆盖。相同高度之间不可比较，因此提前停止正确。

这里的高度性质由 `L/engine.rs:549–565` 保证。若人为损坏高度的数值，两个算法都可能返回错误的集合。例如使存在祖先关系的两个成员等高，原规则会保留两者。这是既有假设的边界。

## 2. `witnesses` 是否精确等于指定集合

**成立。**

令 \(S\) 为任意已接纳基线，\(M=\max_L(S)\)，\(g\) 为选中的 grant。记 \(x\le_L y\) 表示 \(x\) 属于 \(y\) 的包含自身的 L 闭包。

由有限偏序的性质，

\[
\downarrow M=\downarrow S.
\]

所以

\[
\max_L(S\cup\{g\})=
\begin{cases}
M,&\exists m\in M,\ g\le_L m,\\[2mm]
\{g\}\cup\{m\in M:m\not\le_L g\},&\text{其余情形}.
\end{cases}
\]

这正是 `C/anchor.rs:8–19`。

它覆盖空基线、非反链、grant 与成员相等、grant 位于成员之上或之下、以及存在不可比较成员的情况。推导不依赖成员所属的 DAG。

`C/anchor.rs:33–44` 仍将原始基线写入 payload，符合 `S2:1491` 的 owner item 3(g) 和 `B5:346–352`。

**测试边界**　`Q:629–639` 虽生成 governance 成员，但 `C/mod.rs:264–268` 和 `crates/deve-core/src/version.rs:49–52` 会先把显式 Repository 成员拒绝为 `UnknownBase`。这些随机案例不能当作 governance 成员成功进入 `witnesses` 的运行证据。

## 3. `Before` 和 Current 下的 delete

**成立。**

`C/tree.rs:182–195` 用基线 maxima 判定是否覆盖全部当前 tree R heads。由于缩减不改变 L 闭包，`C/base.rs:23–44` 的覆盖结果不变。

进一步，已通过 containment 的基线视图满足 \(B\subseteq C\)。若其中含有当前全部 tree R heads，则由 `B5:334–344` 的 own-DAG parent 闭包性质，当前分支的全部树操作也都在 B 中。

因此两个树 replay 输入相同，包括控制操作。根据 `docs/work/1b-undo.md:168–174`，两树状态相同，不会有新增后代。

`C/tree.rs:309–319` 仅在 `Before::Stale` 时计算新增后代是正确的。

我另外枚举了固定拓扑序下全部 1,024 个五节点 DAG，检查了 32,768 个 DAG 与基线组合、163,840 个 DAG 与基线及 grant 组合。高度规则、闭包保持和 witness 集合等式均未出现反例。

## 4. Delete 的检查顺序与两类无位置状态

`C/tree.rs:295–328` 和 `T/oracle/change.rs:122–141` 当前顺序一致。

| 状态 | 正确结果 |
|---|---|
| C 已在 TRASH，包括通过祖先 | `AlreadyAchieved`，随后仍检查授权 |
| 仅 B 或仅 C 无位置 | `NodeChanged:parent`，除非已经满足更早条件 |
| 两侧均无位置，有新增后代 | `DescendantsChanged` |
| 两侧均无位置，无新增后代 | `NodeNotPlaced:node` |
| 节点自身位置未变，祖先失去位置 | 允许 delete，仍须通过其他检查 |
| 后代仅减少 | 不触发 `DescendantsChanged` |

对应固定测试为 `R/states.rs:63–88,105–148,177–183`。

oracle 未像 builder 那样显式使用目录类型约束后代判断，但 `B5:51,228` 和 `crates/deve-ledger/src/rules.rs:147–161` 禁止 Doc 作为父节点。在已接纳历史范围内，两者等价。

## 5. Restore 勘误的一致性

**本次指定解释下通过。**

`S2:1502`、`P5:862`、`C/tree.rs:45–56,96–102,246–260` 和 `T/oracle/change.rs:54–62,108,159–173` 均采用完整祖先路径。

`R/states.rs:17–50` 对应覆盖：

- 单独恢复被删除目录中的文件，重开后目录和其他文件仍在回收站。
- 节点重新进入仍被删除的目录，恢复到该目录会拒绝。
- 目录被并发恢复后，根据当前父节点选择 achieved 或 parent changed。

`R/states.rs:160–175` 的无位置父目录情况与 `P5:885` 所列 owner 待决项一致。这里仍须以已经通过 B 的 TRASH 检查、C 中节点已离开 TRASH 为前提。

Kleppmann 等人的[原论文 §3.6](https://martin.kleppmann.com/papers/move-op.pdf#page=7)确认了删除子树时保留子节点关系的底层语义。具体 host 恢复资格由本仓库的 S2 决定。

本轮没有将尚未签署的勘误、指定保留的 achieved 行为或 W21 作为缺陷。

---

# 六、差分和验收矩阵的核对结果

## 随机差分

独立重放固定种子，树场景共 4,480 次请求。

| 方法 | 请求数 | 实际标签数 | 精确集合断言 |
|---|---:|---:|---|
| rename | 873 | 13 | 有 |
| 普通 move | 1,742 | 16 | 有 |
| delete | 590 | 14 | 有 |
| restore | 900 | 15 | 有 |
| move 到 TRASH | 375 | 14 | 有 |

`Q:487–495,535–583` 当前确实检查集合相等。上轮 move 到 TRASH 缺失的 `ClockUnavailable` 和 `DescendantsChanged` 分别出现 14 次和 7 次。

十项树 facet 均有实际命中。

| Facet | 次数 |
|---|---:|
| 真正 stale 的提交 | 327 |
| Proposal 提交 | 303 |
| 多个树头 | 248 |
| 路径在具名节点上方断开 | 143 |
| 当前分支拒绝、另一分支允许 | 142 |
| 多个重名持有者 | 76 |
| 删除嵌套节点 | 67 |
| 具名节点无位置 | 52 |
| 已随祖先删除 | 12 |
| 从被删除目录中恢复 | 11 |

`Q:440–477` 已经修复 stale 的集合不等误判和将 TRASH 计为无位置节点的问题。

Alias 固定范围内有 15 次两侧拒绝码真正不同的情况。`Q:779–790` 现在比较拒绝码，解决了此前因候选列表不同而误计的情况。其余边界见 S11、S12。

## Matrix 静态核验

| 项目 | 核验结果 |
|---|---|
| 本范围修改文件 | 18 个，补丁前后 blob 摘要前缀均匹配 |
| 本范围修改的 flow | 20 条，含 4 条新增 |
| required | 199 → 203 |
| planned | 142 → 142 |
| 本范围已有行状态转换 | 0 |
| 修改行涉及的不同测试绑定 | 80 个，均可在源码定位 |
| `commands_step4_tests` | 78 个，与 P5 的 1 + 73 + 4 清单双向相等 |
| Ledger 新测试 | 已绑定到 `F:2423–2438` |
| 修改行的 heading、quote、control | 静态检查均可定位，quote 在指定文件中唯一 |
| 显式 inputs | 均存在 |

`P5:881` 的 27 条升级和九条新增采用整个 step 4 的累计口径。本次范围贡献其中四条新增。此前的 27 条升级无法仅凭当前 range 独立重建，未发现计数矛盾。

`F:2384–2400` 的 proposal 用例在 `R/states.rs:284–307` 确实验证四种命令、proposal 分支上的预期操作以及 MAIN 树不变。`F:3451–3467` 的恢复用例也确实有重开后的持久状态检查。

上述结果属于结构和源码核验。官方 matrix lint、nextest 注册列表及实际测试退出状态尚未复现。

---

# 七、上轮全部发现的关闭状态

`../prior-review.md` 中的 14 个发现 ID 均与用户列出的标签一致，没有编号偏差。

| ID | 状态 | 本次归档证据及判断 |
|---|---|---|
| B1 | **CLOSED** | `S2:1502`，`P5:862,885`，`C/tree.rs:96–102,246–260`，`T/oracle/change.rs:159–173`，`R/states.rs:17–50,160–175`。路径解释统一，原兼容性声明已删除。关闭范围不包含 owner 签署。 |
| S1 | **CLOSED** | `C/tree.rs:295–328`，`T/oracle/change.rs:122–141`，`R/states.rs:137–148`。两侧无位置时先判断新增后代。 |
| S2 | **CLOSED** | `T/oracle/change.rs:270–280`，`T/oracle/command.rs:393–413`。Alias 只调用 session 检查，已排除占位 base 和 branch。 |
| S3 | **CLOSED** | `Q:83–87,175–190`。每次树回答都检查有序完整节点序列、分页终止及精确版本。组合行的额外措辞问题见 S14。 |
| S4 | **CLOSED** | `R/priority.rs:244–270,279–302`。两组测试均已加入前后 snapshot。第一组时钟失败和租期拒绝仍共用一次末尾复读。 |
| S5 | **CLOSED** | `T/commands/alias.rs:180–191`，`Q:293–318,473–478,673–680,718–768`，`T/commands/anchor.rs:239–270`。单能力和互斥分支授权均有覆盖。 |
| S6 | **CLOSED** | `T/commands/anchor.rs:149–177`。重开底层 Store 后直接断言 `state(&id)==None`，并保留签名次数、回执及重发检查。 |
| S7 | **PARTLY CLOSED** | `Q:440–477,487–583,775–790` 修复主要集合和 facet 问题。`T/oracle_commands/main.rs:512–523` 仍有 witness 误分类，另见 S11。 |
| S8 | **PARTLY CLOSED** | `F:2300,2321,2342,3490` 已改善。`F:3529` 仍漏掉目录目标条件，新增恢复行等仍有反例。 |
| S9 | **CLOSED** | `P5:851,883–884` 将不复制限定到判定阶段，承认缓存更新复制节点映射。实际峰值仍归 P5-7，当前无测量证据。 |
| V1 | **OPEN** | `P5:841,876–880`。缺首次运行、逐项变异失败和恢复摘要的独立证据。 |
| N1 | **PARTLY CLOSED** | `T/oracle/change.rs:8–9`，`T/oracle/command.rs:12–14` 已限定解码、新请求及历史类型。初始化前提仍主要隐含在 `T/oracle_commands/main.rs:175–217` 的 fixture 中。 |
| N2 | **PARTLY CLOSED** | `Q:192–206` 已修正 C8 注释。`R/mod.rs:375–399` 固定测试保留独立文档头，但 `Q:321–384` 的随机树历史仍缺混合文档头。共享编码器及 limit 截断边界仍在 `T/oracle_commands/main.rs:220–223,439–466`。 |
| N3 | **PARTLY CLOSED** | `F:1759–1761,2307,2369,2907–2947,3265–3267` 已改善引用和授权标签。剩余遗漏见 N5。 |

合计 **8 CLOSED，5 PARTLY CLOSED，1 OPEN**。

---

# 八、未覆盖范围与最终判定

当前沙箱只读，检查到系统临时目录也不可写。按照本次只允许在可写临时副本中构建的限制，没有运行 Cargo、Clippy、Rust 单测、nextest、官方 acceptance check，也没有创建 redb 数据库。

因此以下事项仍未由本轮实际执行验证：

- 最终候选是否编译并通过全部 Rust 测试。
- 实际数据库损坏注入、写事务回滚、重开和并发行为。
- 原生环境的执行时间、I/O、内存峰值及性能回退幅度。
- 作者报告的全部负控和恢复历史。
- `069f4eb8d` 以前 builder 的全面正确性，以及 owner 尚未签署的产品决策。

**最终判定为 BLOCKER — B2。**

正常索引上的集合算法和新版树命令语义通过了本轮静态复核。需要先消除反链捷径的确定性性能回退，并让两条 required 验收真正观测其承诺的开销。S10 的损坏检测回退也建议在同一轮修复。
