> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Narrow re-review of Claude's fixes for P5-6 step 5 (`5667f4d83`, `3e6a1c0b1`, `1fd22782b`) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). PASS, no blocker. Its five should-fixes and four lesser points are fixed in `0d7590d9f` (2-p5.md, step 5). The review is in Chinese, as the reviewer wrote it.

# 复审结论

**PASS / no blocker。** 在指定的 `1fd22782b` 上，没有发现会导致错误签名、错误撤销范围、错误拒绝决定或错误 receipt detail 的反例。发现 **5 项 SHOULD_FIX、4 项 NICE_TO_HAVE**，其中两项性能问题值得在合入前处理。

审查期间分支前进到了 `1156ac0ae`。我已核对差异，以下结论固定在你指定的三个提交，排除后续追加的测试。

全程只读。除了阅读源码和契约，我用独立的内存计算复核了 fixture 的 OpId、探测次数和随机场景生成逻辑。**没有运行 Rust 测试，下面的复算结果不代表测试执行通过。**

以下源码路径中，`command/` 相对 `crates/deve-core/src/`，`tests/` 相对 `crates/deve-core/`，`store/` 相对 `crates/deve-ledger/src/`。契约文件均在 `docs/work/`。

## Findings

### SHOULD_FIX

**S1 — 拒绝路径可以把一个 base head 放大成一万个 tree heads**

- **位置** — `command/control.rs:211–221`，`command/document.rs:65–71`，`store/view_replica.rs:354–369`。
- **契约** — `2-s2.md:889` 要求测量 stale-command latency，`2-s2.md:1494` 将实际测量安排在 P5-7。
- **具体输入** — 创建文档 `d`，随后有 10,000 个并发且互不覆盖的树操作 `mᵢ`，各自以 `d` 为 parent。文档插入 `p` 通过 `auth_deps` 覆盖全部 `mᵢ`。取 `B={p}`。随后树操作 `t` 以全部 `mᵢ` 为 parents，将 `d` 移入 TRASH。请求撤销 `p`。两个宽依赖集合各约 320 KB，符合 G9。
- **失效机制** — 原实现用 `{p}` 回放 B 的树，新实现用 `{m₁,…,m₁₀₀₀₀}`。`load()` 对每条树日志从第一个 head 开始查询。仅这 10,000 条互不覆盖的 `mᵢ` 就需要 **50,005,000 次**覆盖查询，原实现只需要 10,000 次。
- **影响** — 结果仍然正确，但合法的单头请求能使拒绝路径的工作量增加数千倍。现有新增测试只覆盖了相反方向的优化。
- **最小修复** — 单头 base 直接沿用。其他情况在原 base 和树投影中选择较窄者。已有树控制 op 时复用它的 `parents`。补一个上述反向宽度测试，同时检查 detail 和查询数量。

**S2 — `PROBES` 按可能需要的探测次数扣费，提前触发全历史遍历**

- **位置** — `command/base.rs:136–148`。
- **契约** — `2-s2.md:889` 的 stale-base 成本要求，`AGENTS.md:44` 的 768 MB 服务端目标。源码 `base.rs:105–112` 也明确将其描述为覆盖探测预算。
- **具体输入** — 10,000 个并发 Undo `uᵢ`，有一个合并操作 `j` 以它们为 parents，之后延续约 98 万个操作形成最高 head `h`。另外 9,999 个 head 各自直接依赖 `u₁`。以这 10,000 个 head 为 B，redo 全部 `uᵢ`。
- **失效机制** — 每个目标都有 10,000 个更高的 head，但排序后的第一个 `h` 就覆盖它。每次实际只查一次，却扣掉 10,000。**第七个目标就会进入 walk，此前实际只执行了六次探测**，然后必须穿过约 98 万个操作才能抵达目标所在高度。
- **影响** — 原本 10,000 次索引查询可以完成的工作变成近百万次完整 body 读取、解码和依赖遍历。
- **最小修复** — 每执行一次 `covers_l` 再扣一次预算。只有预算确实耗尽且当前查询尚未解决时才切换到 walk。同步修改宽度测试，避免固定错误的扣费行为。

**S3 — 宽度测试没有证明 walk 沿两种依赖都正确**

- **位置** — `tests/commands/control/vectors.rs:217–257`，`tests/oracle_commands/control.rs:345–355,638`。
- **契约** — `2-s2.md:613,616` 规定完整 L 闭包，`2-p5.md:334` 要求候选位于 `closure_L(B)`，`AGENTS.md:30` 要求 ledger 相关改动有 property 或 differential tests。
- **具体输入** — 当前 `N=260` 的测试中，每个需要发现的非显式 Undo 都通过一个直接 `auth_deps` 边连接到显式 head。
- **失效机制** — 将 `base.rs:158` 的 walk 改成只沿 `auth_deps` 走，仍然可以满足这个测试的全部目标、parents、正文和 `bodies == 260` 断言。随机 differential 规模也不足以触发 walk。每个场景最多有 `5+26×(3+4)=187` 个内容操作，即使每个非显式 ID 被询问三次，预算消耗也至多 `3H(187−H) ≤ 26,226`。
- **影响** — 一个会漏掉真实祖先的错误实现可以通过这部分新增验证。
- **最小修复** — 用可注入的小探测预算，覆盖仅由 `parents` 可达、跨 `parents → auth_deps → parents` 可达、不可达且同高度、先低后高、重复查询的序列，与独立 DFS 逐项比较。

另一个直接证据是，按实际 fixture OpId 复算，当前测试前 252 个非显式目标实际只需要 **33,230** 次探测，却扣除了 65,520；全部 260 个目标加最后一个 outside 只需 34,190 次。S2 的修复会使拒绝用例的 body 数降为零，现有断言反而会拒绝这个更便宜的实现。

**S4 — `the same undo of a creation again` 可以给错误的拒绝原因计数**

- **位置** — `tests/oracle_commands/control.rs:599–624,665`。
- **契约** — `2-s2.md:743` 要求按原始 DocId 顺序选择第一个两边都不 live 的文档，`2-p5.md:335` 以相同的 `OpId` 判定 duplicate。
- **具体输入** — 独立复算当前范围内的 **seed 73、step 8**。请求为 MAIN 上 `(P,2)` 的 undo，自身 intent 为 `10007`。树 Undo `91ecf7cf46…` 的确已经存在，但被拒绝的是文档 `y`，其创建 intent 为 `(P,3)`。满足 `missing.any(made)` 的却是另一个文档 `x`，其创建 intent 为 `(P,2)`。
- **失效机制** — `kept` 只比较 intent、target 和 payload，忽略 signer、author、branch、parents、grant、auth_deps。`missing` 又遍历所有文档，未绑定实际拒绝的文档。
- **影响** — facet 的存在无法证明命中了预期的重复创建撤销场景。进一步复算当前 160 个种子之外的 seed 364、step 12，还能得到新树 Undo 未曾 admitted，却被计入这个 facet 的场景。
- **最小修复** — 让 oracle 在拒绝时保留预览 op 的 ID、实际失败文档及其断点。检查该树 op 的确在请求前已 admitted，且该断点的创建操作确实属于目标 intent。

**S5 — 混合作者的 redo 覆盖要求被替换，新的标签混淆 intrinsic level 和 edge**

- **位置** — `tests/oracle_commands/control.rs:542–552,652`。
- **契约** — `1b-undo.md:195–202` 分别定义 `level(t)` 和 `edge(a,t)`，`2-s2.md:765` 要求取最高 edge。
- **具体输入** — 独立复算得到两个现有场景。
  - seed 4、step 21，P redo 一个 E 撤销 E 的 Undo 和两个 P 撤销 P 的 Undo。三个 Undo 自身都是 `UNDO_OWN`，对 P 的 edge 则有两种。
  - seed 6、step 18，P redo 两个由 P 写出的 Undo，分别针对 E 和 P。两个 edge 不同，但只有一个 Undo 作者。
- **失效机制** — 新谓词正确识别混合 edge，却不能证明存在两个 Undo 作者，也不能证明两个 Undo 自身的 level 不同。旧的混合作者必达断言已经删除。
- **影响** — 当前生成器确实能产生混合作者场景，但今后这种场景全部消失，新的断言仍可能通过。
- **最小修复** — 恢复 `both authors` 的独立断言，将新 facet 命名为 `both V3 edge levels`。若需要验证目标自身的 level，另设一个谓词。

### NICE_TO_HAVE

**N1 — 混合新旧操作的 facet 只检查第一个新操作**

- **位置** — `tests/oracle_commands/control.rs:517–524`。
- **契约** — `2-p5.md:335–336` 要求逐 DAG 判断 duplicate 和 `visible_changed`。
- **具体输入** — 按构建顺序为 `[new(false), new(true), duplicate(false)]`。独立扩展复算的 seed 779、step 14 可以生成这种排列。
- **失效机制与影响** — `find` 在第一个新操作处停止，漏记后面真正产生效果的操作。这是覆盖统计的假阴性。[Rust Iterator::find 官方文档](https://doc.rust-lang.org/std/iter/trait.Iterator.html#method.find)
- **最小修复** — 对整个 `ids.zip(flags)` 使用 `any`，同时判断 ID 为新且 flag 为真。

**N2 — 新增的 Anchor 非候选测试没有将 Anchor 放入 L 闭包**

- **位置** — `tests/commands/control/vectors.rs:131–146`。
- **契约** — `2-p5.md:334` 和 `2-s2.md:1491` 的第 (i) 项限定 Undo 候选为 Insert、Delete、Move。
- **具体输入** — 当前 Anchor `A` 依赖 `i`，后续 Undo 的 base 为 `{r,i,del}`。
- **失效机制与影响** — `A` 位于 `i` 之后，因此不在该 base 的闭包中。错误地允许闭包内 Anchor 成为候选的实现仍可通过。
- **最小修复** — 增加一个可见的已签名文本操作 `k`，使其通过 `auth_deps` 引入 `A`，然后以包含 `k` 的 base 撤销 intent 61，仍断言只有三个目标 DAG。

**N3 — 双 DAG 事件测试没有验证实际 delta 内容**

- **位置** — `tests/commands/control/trial.rs:151–184`。
- **契约** — `2-p5.md:278` 要求事件包含文本 run 变化以及树节点的 placement、parent、name、kind。
- **具体输入** — 现有 `🦀` 创建与写入的 Undo/Redo。
- **失效机制与影响** — 将 Undo 的文本事件错误地写成 `Delete { pos: 0, len: 4 }`，或者交换树变化的 `before`、`after`，仍可满足该测试的长度、节点 ID、版本及两个订阅者相等的断言。
- **最小修复** — 明确断言删除一个 Unicode scalar、Redo 插入原始 run，以及树节点的完整前后位置。顺便断言 `!event.reset` 和 delivery position。

**N4 — witness 分类改变了原有的独立健全性检查**

- **位置** — `tests/oracle_commands/main.rs:514–530`。
- **契约** — `2-s2.md:836–840` 要求最小化 `auth_deps`，`2-p5.md:341` 要求比较完整计划。
- **具体输入** — 两个 op 均选择 `gH`，第一个 op 错误携带冗余治理依赖 `{g1}`，第二个 op 正确携带 `{gH}`。
- **失效机制与影响** — 新逻辑发现任意 grant witness 后立即分类，跳过了第一个 op 原本会触发的 content witness 断言。builder 与 oracle 的精确 body 比较仍在，因此主要影响双方同时出错时的独立防线。
- **最小修复** — 将每个非空 witness 集合的健全性断言与最终统计标签分开。

---

## 六个问题的明确回答

### 1. `membership` 是否精确？最坏成本是多少？

**正确性无 finding，性能见 S2。** 前提是同一个有效 `CommandCut`、经过 containment 的 B，以及已 admitted 的查询 ID。

`store/probes.rs:20–22` 确认依赖包含两种边。`store/engine.rs:555–565` 写入的是

\[
h(v)=\max\bigl(\{0\}\cup\{h(u)+1:u\in parents(v)\cup auth\_deps(v)\}\bigr).
\]

加法检查溢出，重建也调用同一个 `project_admission`。所以严格祖先高度严格更低。包含自己时高度相等，`base.contains` 已单独处理。

| 情况 | 结论 |
|---|---|
| Probe | 降序排列后，`partition_point` 精确选出所有可能覆盖目标的 head |
| Walk | `seen` 始终包含且只包含已发现的闭包成员，每个第一次发现的依赖进入最大堆 |
| 切换 | 从完整 B 重新初始化，不依赖先前 probe 的查询顺序或中间结果 |
| 冗余 base 成员 | 初始化时全部加入 `seen` 和堆，重复边不会遗漏该成员的后续展开 |
| 空 base | 对 admitted ID 返回 false |
| 单头 | 正确，预算耗尽后同样可以进入 walk |
| 任意查询次序 | 正确，已发现集合单调增长，未展开的较低节点保留在堆中 |

核心证明是，若尚未发现的目标 `x` 可达，则从某个 base head 到 `x` 的路径上，必有一个已经发现但尚未展开、且高度严格大于 `h(x)` 的节点。因此堆顶高度不再大于 `h(x)` 时，可以安全返回 false。

Rust 的 [partition_point 前提](https://doc.rust-lang.org/std/primitive.slice.html#method.partition_point)及 [BinaryHeap 最大堆语义](https://doc.rust-lang.org/std/collections/struct.BinaryHeap.html)均满足这里的用法。

有一个边界需要明确。这个私有 helper 对任意未 admitted 的 ID 并非全定义的布尔判定，`base.rs:117–120` 会返回 `StoreCorrupt`。现有调用方在 `control.rs:40–47,65–71` 先检查 header，未发现请求能借此得到错误结果。

#### 最坏成本

设 `H` 为显式 base 宽度，`Q` 为实际调用 membership 的次数，`V` 为发现的不同闭包节点数，`E` 为展开的依赖边数，`W` 为堆的最大宽度。

| 工作 | 上界 |
|---|---|
| 初始高度读取及排序 | `H` 次高度读取，`O(H log H)` 排序 |
| 显式成员与高度筛选 | `O(Q log(H+2))` |
| membership 内的 L 索引探测 | 最多 65,536 次 |
| walk 的 body 读取 | 最多 `V` 次 |
| walk 的容器操作 | 通常为 `O(E + V log(W+2))` |
| 额外空间 | `O(H+V+W)`，另加当前解码的 body |

这里的 HashSet 成本是期望复杂度。严格理论最坏情况下，哈希冲突还会放大查找成本。完整解码、数据库读取以及索引节点查询也需要另计。[Rust 集合复杂度](https://doc.rust-lang.org/std/collections/index.html#performance)和 [BinaryHeap 操作复杂度](https://doc.rust-lang.org/std/collections/struct.BinaryHeap.html#time-complexity)

对于 **100 万 ops、10,000 heads、10,000 targets**：

- 最多可以展开接近 100 万个 body，工作量还与边数及实际编码大小有关。
- `seen` 的 ID 原始数据约 32 MB，堆若同时接近百万项，其 `(u64, OpId)` 原始数据约 40 MB，排序向量约 0.4 MB。合计约 **72.4 MB 的元素数据**，尚未计入容器容量、哈希表开销、重分配、缓存和树副本。
- 10,000 heads 全部高于查询目标时，第七个非显式查询即可进入 walk。
- 单头、10,000 次查询本身不会耗尽预算，但 `parents` 的额外查询仍可能触发切换。

**65,536 并不是整条命令的探测上限。** `store/command_cut.rs:442–450,467–475` 的 maxima 和 proposal heads 计算，以及 `store/view_replica.rs:355–369` 的物化，仍可出现平方或日志行数乘以头数的成本。100 万行乘以一万个头，在极端情况下可达 \(10^{10}\) 次覆盖查询。

### 2. `parents` 的 shortcut 是否精确？

**无 finding。**

`command/base.rs:62–80` 中，`seen` 包含所有首次访问的 ID，`met` 仅包含其中属于 B 的 ID。

只要确实发生过一次向下展开，就已存在一个属于 `seen` 而不属于 `met` 的 ID，后续无法恢复数量相等。因此 `met.len() == seen.len()` 等价于所有当前 R heads 都属于 B。

由 `B⊆C` 及 R 闭包性，两个版本在该 DAG 的操作集合相同，直接返回当前 R heads 正确。空集合也成立。

### 3. 拒绝时改用 B 的树 R heads 是否等价？

**语义无 finding，性能见 S1。**

令

\[
T_B=\{v\in closure_L(B):target(v)=Tree,\ vis(v,b)\},
\qquad F=Max_R(T_B).
\]

`1b-b5.md:314–342` 的父节点可见性保证 \(T_B\) 对 R 闭合。因此

\[
T_B=closure_R(F)
   =view(closure_L(F),b)\big|_{Tree}.
\]

第二个等号的两个方向分别来自 R 边也是 L 边，以及 \(F\subseteq closure_L(B)\)。

该论证同样适用于 proposal。`store/command_cut.rs:456–476` 合并可见 MAIN heads 和 proposal heads，回放时仍按原请求分支过滤。

`command/document.rs:31–38,65–82` 保留原始 B 写入 conflict detail，当前版本和各 DAG heads 仍从 C 计算，因此 `MovedToTrash` 的判断、断点和 detail 都保持一致。

### 4. 新增测试是否证明了声称的行为？

| 测试 | 判断 |
|---|---|
| `anchor.rs:78–104` 的 CX1/CX3 | 有效。比较了预期 ID、重开后的 body 和持久化 receipt |
| `commands/main.rs:327–341` 的共享 helper | 与原 CX2 初始化逻辑等价，未发现行为变化 |
| `vectors.rs:194–215` 的同值不同身份 | 有效。独立复算 Delete ID 前缀 `bb51e5f9`，Retype 为 `fbc3220d`，确实先询问非显式候选，六次逻辑 header 读取有依据 |
| `vectors.rs:220–258` 的宽 redo | 能检查当前特定的切换和拒绝用例，存在 S3 的缺口 |
| `multi.rs:282–318` 的拒绝成本 | 能发现按全部 12 个文档 head 回放的回归，不能证明任意宽度都更便宜 |
| `trial.rs:152–184` 的双 DAG 事件 | 能证明两个订阅者收到一个相同批次，delta 内容覆盖见 N3 |
| `oracle_commands/control.rs:802–880` 的编辑后移入垃圾箱 | 有效。明确验证了两次操作的双 DAG flags、树位置及文本，并经 `control_in` 比较完整计划 |

另已独立复核 CX1、CX2、CX3、CX4、UN1 所提供 body 的 OpId 均与向量一致。

### 5. differential 的 facets、labels 和检查强度如何？

**主体比较没有减弱，部分覆盖谓词需要修正。**

- `tests/oracle/control.rs:48–55` 的直接 `any` 与原先先收集再判断等价。
- `tests/oracle/control.rs:92–99,145–156` 的 V3 简化成立。调用 `edge` 前已经排除了所有非 Undo 目标。
- `tests/oracle_commands/edit.rs:174–197` 新增作者与 tip version 比较，增强了验证。
- `three DAGs or more`、仅有 Undo 能力的 grant、过滤坏 head 后本可成功、其他分支目标类型、仅控制操作的 intent，这些新谓词在当前生成器约束下成立。
- 并发 facet 现在要求新 op，排除了 duplicate 导致的误计。
- `committed, no witness` 和 `committed, grant witness` 现在描述整个命令，分类更准确。独立复算发现 119 个 Undo 和 19 个 Redo 场景的首个 op 无 witness，而后续 op 有 witness。

需要保留的例外是 **S4、S5、N1、N4**。特别是实际出现过某个场景，与测试断言能保证该场景今后仍被覆盖，是两件不同的事。

### 6. 有哪些不必要的复杂度？

优先处理三处。

1. `command/control.rs:131,217` 在有树控制 op 时重复计算完全相同的树 parents。
2. `command/base.rs:129–148` 切换后仍持有排序用的 `heads`，可以将其转移给 BinaryHeap，减少一份存储。
3. `tests/oracle_commands/edit.rs:176` 为校验单文档 tip 引入了对 control 测试模块的依赖。已有 `tests/oracle/edit.rs:143–151` 的 `World::doc_base` 实现相同定义，可以直接复用。

## 未覆盖范围

- 未运行 Cargo、Rust 测试、实际 mutant、clippy 或 acceptance matrix。
- 未测量真实 redb I/O、延迟、分配器峰值、VmHWM 或 768 MB 环境。上述成本是源码推导。
- 独立内存复算没有执行实际 builder、签名、Ledger admission 或持久化事务。
- 未重新审查 `85f993ea5` 的整体实现、底层 reachability 索引的全部正确性、未来 epoch/compaction 语义，以及指定基线之后的提交。
- 没有使用先前审查记录作为通过证据。

本次没有发现违反指定命令语义的 blocker。性能反例与验证缺口仍应记录，尤其是 S1、S2 和 S3。

PASS
