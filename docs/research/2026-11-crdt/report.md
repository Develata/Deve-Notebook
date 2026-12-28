# 自有账本承载 FugueMax 与 Eg-walker

> 历史记录。现行范围与状态见 [adr/0025-op-v1.md](../../adr/0025-op-v1.md)。

> 调研截至 2026-11-18。证据标签统一为三档：**【实】** 表示读过一手来源（论文正文、官方文档、固定 SHA 的源码），或本地实测；**【推】** 表示由已核实事实推出的判断或设计；**【待】** 表示只见摘要、搜索片段、厂商声明或未找到来源。各笔记的 [V] 记为【实】，[I] 记为【推】，[A]/[S]/[U] 一律记为【待】，不升级。标注“本次核查”的条目，是写报告时为裁决 GPT-6.2 分歧补做的一手核对。
>
> 输入：五份调研笔记（`research_notes/CRDT 协同历史内核选型/`）、需求简报 `2026-11-18-crdt-research-brief.md`、所有者决定 `2026-11-18-decisions.md`（D1–D14）、GPT-6.2 独立报告 `2026-11-18-gpt62-crdt-research.md`。

## 1. 执行摘要

1. **建议**：不整库采用任何现有 CRDT；自有签名哈希账本，在其上实现三个已发表算法：Eg-walker 式事件图回放、FugueMax 同位排序、Kleppmann 2021 movable tree。
2. **理由一**：Eg-walker 的持久化产物本身就是 R1 的账本（原始操作 + 父 frontier + 作者），稳态内存约等于正文【实】。
3. **理由二**：FugueMax 是唯一被证明最大非交错、且顺序被唯一确定的算法；Sal 已有对应的 Lean 4 证书，源码中未见 `sorry`，但未构建、语义审计未完成【实，本次核查】。
4. **理由三**：各库都有硬伤。Loro 合并提交边界、浅快照拒收旧分叉、撤销只限本地；Automerge 不遗忘历史、加载峰值高；yrs 无因果父与删除者；diamond-types 实为单人维护的参考实现【实】。
5. **自研**：签名账本与同步、分支/审阅/部分采纳、持久的按作者撤销、P2P 压缩与离线归队、外部文件摄取。
6. **借用**：diamond-types 的因果图与编码思路、Loro 树（作差分对照）、heads + Bloom 对账设计、core 现有的 `redb`/`ed25519-dalek`/`sha2`/`ropey`/`similar`。
7. **待所有者决定**：原始操作是“热层压缩 + 冷归档”还是允许物理删除（D2 与 D6），以及无服务器时谁能封口压缩 epoch（第 6 节）。
8. **与 GPT-6.2**：主推荐一致；分歧在形式化现状、外部保存的处理方式和若干版本事实（第 7 节）。

## 2. 需求 × 候选矩阵

### 2.1 Rust 实现（R1–R11）

来源键：**DT** = [diamond-types @89ae3a0](https://github.com/josephg/diamond-types/tree/89ae3a0ab8d941a2885e6ec89d094bc9ce9d2922)；**LO** = [Loro @25ff7a4](https://github.com/loro-dev/loro/tree/25ff7a4e06c952259109c3680a5cb8be31152f8d) 与 [loro.dev 文档](https://loro.dev/docs)；**AM** = [Automerge @09b19d5](https://github.com/automerge/automerge/tree/09b19d5080a86548c72721a82747bebe272c6c31) 与 [automerge.org](https://automerge.org/docs/)；**Y** = [y-crdt @7f88891](https://github.com/y-crdt/y-crdt/tree/7f88891cdfbcdaf66d8dc13aa8c2f33bb0cd2d5e)；**C** = [cola @438efcc](https://github.com/nomad/cola/tree/438efcc8089c4eb88cf77fdc6e53717d7a0855c8)；**E** = [Eg-walker](https://arxiv.org/abs/2409.14252)；**F** = [Fugue](https://arxiv.org/abs/2305.00583)；**T** = [move-op](https://martin.kleppmann.com/papers/move-op.pdf)；**CB** = 本地实测 [crdtbench](<../research_notes/CRDT 协同历史内核选型/crdtbench/src/main.rs>)（B4 轨迹 259,778 次编辑，每键一次提交，单次运行，相差 2 倍以内不算显著）。版本：loro 1.18.0、automerge 0.12.0、yrs 0.28.1、diamond-types master（未发布的 2.0.0）、cola 0.5.1。

| | diamond-types | Loro | Automerge | yrs | cola |
|---|---|---|---|---|---|
| **R1 账本权威** | 【实】OpLog 即原始位置操作 + 父 + agent 字符串，与账本同形 DT | 【实】Change 有 deps 和 peer；默认 1000 s 合并间隔把 259,778 次提交并成 16 个 Change，提交边界丢失 LO/CB | 【实】SHA-256 寻址 change + deps + actor，0.12 起有 `Author`；操作内部形式【待】AM | 【实】无因果父，无删除者，更新是 struct-store 差量 Y | 【实】不存日志，宿主自管 C |
| **R2 并发文本** | 【实】Eg-walker；同位排序是 Yjs 变体，最大非交错仅为猜想 E §3.3 | 【实】文档称基于 Fugue 且“maximal”；是否为 FugueMax【待】LO/F | 【实，本次核查】官方合并规则承认“反向插入”时不保序 [AM 规则](https://automerge.org/docs/reference/under-the-hood/merge-rules/) | 【实】YATA；有多副本反向交错反例 F 表 1 | 【待】未评估 |
| **R3 文件树** | 无 DT | 【实】Kleppmann move + 分数索引兄弟序（Loro 自认分数索引有交错）LO/T | 无 movable tree/list（issue #352）AM | 无 Y | 无 C |
| **R4 分支审阅** | 部分：`checkout(frontier)` 0.3 ms；无命名分支 DT/CB | 【实】`fork_at`/`checkout`/`diff`/`apply_diff`；审阅与部分采纳归应用 LO | 【实】`fork_at`/`merge`/`isolate`+`integrate`；部分采纳归应用 AM | 弱：无文档级 fork/merge Y | 弱：仅 `Replica::fork` C |
| **R5 按作者撤销** | 无（issue #3）DT | 部分：只撤本地单 peer，换 peer 清栈 LO | 无撤销管理器；`mask_author` 仅在 main、仅改视图 AM | 部分：按 transaction origin；origin 不持久 Y | 无 C |
| **R6 锚点与压缩** | 部分：格式有 start branch，无工具与协议 DT | 部分：单一浅快照截点；截点前分叉的更新被拒，属有损 LO | 无：永久保留全史；`bundle` 为实验 API AM | 二选一：开 GC 丢内容，要历史须 `skip_gc` Y | 不适用 |
| **R7 P2P/完整性** | 无哈希签名；畸形输入 panic（#50）DT | 无哈希；Loro 自评不支持 BFT LO | 【实】哈希 DAG + Bloom 同步（要求可靠有序流）；无签名 AM | 无；开放 UAF、解码放大 issue（#763/#750）Y | 无 C |
| **R8 外部编辑** | 【推】`add_insert_at(agent, parents, …)` 可在旧 frontier 落操作，正合基线锚定 diff DT | 【实】`LoroText::update`（Myers，>50k 字符慢）/ `update_by_line`；能否在旧 frontier 写入【待】LO | 【实】`updateText`；调用间隔大则与并发合并差 AM | 【待】 | 【推】宿主持有缓冲，易接 diff C |
| **R9 资源（B4）** | 1.7 MiB 堆，冷载 1.0 ms（含回放到末端）CB | 2.4 MiB，冷载 0.13 ms（惰性）；`checkout` 额外 +5 MiB CB | 稳态 36 MiB，**加载峰值 241 MiB**；S3 轨迹峰值 680 MiB CB | 2.2 MiB，冷载 2 ms；逐键事务应用 1.9 s CB | 未测 |
| **R10 形式化** | 纸面证明，无机检 E App. C | 未找到实现级证明；底层 move 算法有 Isabelle 证明 T | 未找到实现级证明；RGA 家族的 Isabelle 证明不覆盖实现 [AFP](https://www.isa-afp.org/entries/CRDT.html) | Lean-Yjs 收敛定理，v0.1.0；`sorry` 状态【待】[LY](https://reservoir.lean-lang.org/@iasakura/lean-yjs) | 未找到 C |
| **R11 工程** | ISC 但仓库无 LICENSE 文件；crates.io 1.0.0（2022）已过期，2.0 未发布；2025 年仅 10 次提交，维护者 1 人 DT/[crates.io](https://crates.io/api/v1/crates/diamond-types) | MIT；1.18.0（2026-11-16），1.x 稳定承诺；核心维护者约 2 人；数据模型封闭 LO/[crates.io](https://crates.io/api/v1/crates/loro) | MIT；0.x，每个 minor 都有破坏性变化；维护者约 3–4 人 [AM CHANGELOG](https://github.com/automerge/automerge/blob/09b19d5080a86548c72721a82747bebe272c6c31/rust/CHANGELOG.md) | MIT；pre-1.0；维护者约 1 人 Y/[crates.io](https://crates.io/api/v1/crates/yrs) | MIT；0.5.1（2025-07）；维护者 1 人 C/[crates.io](https://crates.io/api/v1/crates/cola) |

**怎么读这张表**【推】：没有一列能满足“账本即权威”。无论选哪个引擎，项目都得自存 `{op_id, parents, actor+签名, 原始文本操作 / 树操作}`，库状态只是派生物。剩下的问题是哪种引擎从这种日志重建状态时锁定最少。

**浏览器端体积**（D14 仍需浏览器访问）：npm 原始 wasm 体积为 loro-crdt 1.18.0 3.70 MB、@automerge/automerge 3.5.0 3.64 MB、ywasm 0.28.1 1.00 MB、diamond-types-web 1.0.2（2023 年的旧版）253 KB【实】([jsDelivr 列表](https://data.jsdelivr.com/v1/packages/npm/loro-crdt@1.18.0?structure=flat))。若 Web 端保持瘦壳、不内嵌引擎，这一项无关；O2 若选 wasm 自绘，自研引擎的体积须单独测量。

**未评估的新包**：crates.io 上有 `abyo-crdt` 0.4.0-alpha.1（2026-05-07，自称含 “Fugue-Maximal list”，近期下载 16 次）和 `diamond-types-extended` 0.2.0（2026-02-16，diamond-types 的 fork）【待，只见 crates.io 元数据】([crates.io 搜索](https://crates.io/api/v1/crates?q=crdt&sort=recent-downloads))。前者若质量过关，可作 FugueMax 参考解释器的第二份对照。

### 2.2 算法

| 算法 | 对需求的关键结论 | 来源 |
|---|---|---|
| **FugueMax** | 【实】R2 最强：同时满足强列表规格、前向与反向非交错（带必要例外）的唯一顺序（Def. 4，Thm 9/10）。代价是右孩子须带右 origin，Simple 版保存体积 1,237 kB，Fugue 为 1,021 kB。【实，本次核查】Sal 有 Lean 4 证书（R10）。 | [F §5](https://arxiv.org/abs/2305.00583)、[Sal](https://github.com/fplaunchpad/sal) |
| **Fugue** | 【实】只保证前向非交错，可能达不到最大性。优化 TS 实现约 23 B/字符（26 万次操作的轨迹），作者认为是更实用的折中。 | [F §5.3、§6](https://arxiv.org/abs/2305.00583) |
| **Eg-walker** | 【实】R1/R4/R9 最贴合：持久化只有事件图（加可选正文缓存），合并 k+m 个分叉事件耗时 O((k+m)log(k+m))，最坏 O(n² log n)。同位排序可插拔。非拜占庭假设。critical version 只对已知图成立，迟到的并发事件会打破它，因此不能直接当 R6 的压缩依据。 | [E §2–3.7](https://arxiv.org/abs/2409.14252) |
| **RGA / Causal Trees** | 【实】前向非交错已证（OpSets），反向会交错；收敛有 Isabelle 证明。 | [F 表 1、App. A.1.8](https://arxiv.org/abs/2305.00583)、[AFP CRDT](https://www.isa-afp.org/entries/CRDT.html) |
| **YATA / Yjs** | 【实】多副本反向交错；删除只记“已删”，不记谁删、何时删，与 R1 冲突。 | [F](https://arxiv.org/abs/2305.00583)、[Yjs INTERNALS](https://github.com/yjs/yjs/blob/main/INTERNALS.md) |
| **Logoot / LSEQ / ESBT** | 【实】稠密 ID 方案在同区间并发插入时任意交错（F 表 1 三格皆为 ●）；ESBT（2026）只解决标识长度，不涉交错【待】。排除。 | [F 表 1](https://arxiv.org/abs/2305.00583)、[ESBT](https://arxiv.org/abs/2607.28101) |
| **Movable tree（Kleppmann 2021）** | 【实】R3 唯一带机检证明（唯一父、无环、收敛，约 2.5k 行 Isabelle，无 `sorry`）的方案。create/rename/delete 统一为 move，删除即移入 trash，可救回子树。日志截断需要已知副本集、FIFO 链路和单调时间戳。 | [T §3、§5.3](https://martin.kleppmann.com/papers/move-op.pdf) |
| **Peritext** | 【实】锚到字符间隙，评论是不扩张的非独占标记。只借其锚点思想，用于评论和审阅区间。 | [Peritext](https://www.inkandswitch.com/peritext/) |
| **Pure op-based / 因果稳定** | 【实】稳定性是逐副本属性，检测要求已知成员集。已发表工作只覆盖集合、寄存器、计数器，不覆盖序列。 | [Baquero 等 DAIS 2014 §4.2](https://inria.hal.science/hal-01287738v1/document)、[E §5](https://arxiv.org/abs/2409.14252) |
| **BFT CRDT（Kleppmann 2022）** | 【实】以哈希寻址操作并引用前驱哈希，可容忍任意数量的拜占庭节点而仍收敛。单靠签名挡不住同号异文（equivocation）。有效性必须只由 before(u) 确定。按算法逐一证明仍是未来工作。 | [PaPoC 2022 §2.3–3.5](https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf) |
| **OT** | 【实】P2P OT 理论上可行，“需要中心排序器”不是不可能性定理。实际排除它的理由有三：通用 DAG 合并至少 O(n²)（A2 轨迹上 61.1 分钟、6.8 GiB）、正确性屡被反例推翻、全部有前向交错。可行的“类 OT”只剩 Eg-walker。 | [E §1、§4](https://arxiv.org/abs/2409.14252)、[F 表 1](https://arxiv.org/abs/2305.00583)、[T §6.1](https://martin.kleppmann.com/papers/move-op.pdf) |

## 3. 三个候选的深入比较

### 3.1 首选：自有账本 + Eg-walker 回放 + FugueMax 排序 + Kleppmann 树

**Eg-walker 把“历史”与“合并状态”拆开，这正是 R1 的形状。** 事件 = 原始的、未经变换的位置操作 + `(replicaID, seq)` + 父集合。事件不可变，图单调增长，两副本的图取并集即合并。内部 CRDT 状态“不持久化、不复制，算法结束即丢弃”【实】([E §2.2、§3](https://arxiv.org/pdf/2409.14252))。论文实测（Ryzen 7950x，轨迹约 50 万插入字符）：稳态内存 73 KiB 至约 1 MiB，与正文同量级；全量回放峰值 4.7–79.5 MiB；从缓存正文加载 0.01–0.12 ms。同一论文测得 Automerge 0.5.9 稳态 241–848 MiB，这个旧版本数字已过时（见 3.3）【实】([E §4](https://arxiv.org/pdf/2409.14252))。作者自己也承认，库之间的性能差异多半来自实现，而非算法【实】([E §4.3](https://arxiv.org/pdf/2409.14252))。

**排序规则须换成 FugueMax，并作为带版本号的账本语义。** 论文实现用“我们猜想是最大非交错的 Yjs 变体”，附录 C 明确不证非交错【实】([E §3.3、App. C](https://arxiv.org/pdf/2409.14252))。§3.3 允许嵌入任意列表 CRDT。FugueMax Thm 10 说明，最大非交错唯一确定顺序，所以排序函数可以当作稳定规格，形式化一次即可【推】。R2 的“代理整段改写”属于同位置的前向连续插入，Fugue、FugueMax、RGA、Yjs 都能保护。反向插入（例如在列表顶部逐条插入）只有 Fugue 和 FugueMax 不交错【推，依据 F 表 1】。排序函数变化会改变历史状态，所以账本要记录算法版本，检查点要固定物化结果【推】。

**树单独一条小日志。** 移动远少于文本编辑。每个远程操作最坏 O(n·d)：n 是时间戳更大、需撤销重做的日志项，d 是树深；手写实现本地操作 1–2 µs，饱和吞吐 5,700 ops/s【实】([T §5](https://martin.kleppmann.com/papers/move-op.pdf))。同名文件两边都保留，算法本身不解决，须在物化时由状态确定性地加后缀，而不改日志【实/推】。文件树兄弟顺序按名排序，可省掉分数索引及其交错问题【推】。

**需要接受的风险**【推】：一是在“许多人类和代理持续并发”的文档上，frontier 很少收拢成单个 critical version，回放会更多停留在类 CRDT 区间。论文最大平均并发度只有 6.11，来自 Git 历史而非实时打字，这一区间没有基准。二是逐字符归属不在稳态里，要靠回放或另建 run 索引。三是 Eg-walker 不防恶意 peer，哈希和签名必须加在算法之外。

### 3.2 最强整库备选：Loro，作为派生物化器或差分预言机

Loro 是功能最全、维护最活跃的 Rust 选项：1.18.0 于 2026-11-16 发布，MIT，2026 年至今 13 个版本。文本基于 Fugue，有 movable tree、`fork_at`/`checkout`/`diff`/`apply_diff`、frontier 与版本向量、浅快照，以及逐字符编辑者查询 `get_editor_at_unicode_pos`【实】([LO lib.rs](https://github.com/loro-dev/loro/blob/25ff7a4e06c952259109c3680a5cb8be31152f8d/crates/loro/src/lib.rs))。它不宜作账本权威，原因都有一手依据：

- **默认合并提交边界。** 默认合并间隔为 1000 秒，本地实测 259,778 次逐键提交被并成 16 个 Change，代理一步或一次保存不再是独立单元【实】([LO](https://github.com/loro-dev/loro/blob/25ff7a4e06c952259109c3680a5cb8be31152f8d/crates/loro/src/lib.rs)、CB)。
- **浅快照对截点之前分叉的工作是硬切。** 这类更新报 `ImportUpdatesThatDependsOnOutdatedVersion` 后被丢弃，且以后永远无法投递。厂商文档称之为“唯一有损情形”【实】([shallow-snapshot-concurrency.md](https://github.com/loro-dev/loro/blob/25ff7a4e06c952259109c3680a5cb8be31152f8d/docs/shallow-snapshot-concurrency.md))。2026 年 1.16–1.18 的 changelog 也反复修复浅快照和撤销【实】。
- **撤销只限本地单 peer。** `UndoManager` 不能撤销其他 peer 的修改，peer id 一变就清栈【实】([undo.rs](https://github.com/loro-dev/loro/blob/25ff7a4e06c952259109c3680a5cb8be31152f8d/crates/loro-internal/src/undo.rs))。
- **内存会被展开。** 厂商自己的内存报告（基于 main，基线 1.17.1，本地未复现）称，一次 `checkout` 会把整段历史展开，增加 56–111 MB 且不归还【待】([memory-analysis.md](https://github.com/loro-dev/loro/blob/25ff7a4e06c952259109c3680a5cb8be31152f8d/context/memory-analysis.md))。本地小规模实测与此同向：0.2 MB 的文档 checkout 后多出 5.1 MiB【实，CB】。
- **无哈希完整性**；PeerID 是 u64，身份须由应用映射【实】。

**最合适的用途**【推】：把账本事件翻译成 Loro 更新，让 Loro 当派生物化器，或者只当自研引擎的差分测试预言机。可以借用它的树实现做对照。Loro 的格式不应进入账本。

### 3.3 协议与完整性参照：Automerge

Automerge 是唯一自带哈希 DAG 的引擎：change 以 SHA-256 寻址，heads 即哈希，同步走 Bloom 过滤器协议【实】([AM sync.rs](https://github.com/automerge/automerge/blob/09b19d5080a86548c72721a82747bebe272c6c31/rust/automerge/src/sync.rs))。Kleppmann–Howard 的模拟（4 副本，单进程）测得 Bloom 版平均 1.03 个往返，比最优多约 1 kB【实】([arXiv 2012.00472 §6](https://arxiv.org/pdf/2012.00472))。0.12.0 的 `Author` 可把多个 actor 归给一个身份，适合“一个代理，多次会话”【实】。

Automerge 3 的运行时列压缩确实把稳态内存降了 10–100 倍：本地在 Eg-walker 轨迹上测得稳态 1.4–30 MiB，《白鲸》1.3 MiB。**但加载峰值远高于稳态，倍数随轨迹从约 7 倍（C2：30.4 → 208.1 MiB）到约 250 倍（S3：2.7 → 680.1 MiB）**，`unsinkable` 达 3.3 GiB【实，本地 benchmark-battery】([原始 JSON](<../research_notes/CRDT 协同历史内核选型/crdtbench/automerge_battery_memory.json>))。它永不遗忘历史，无 movable tree，无撤销管理器，反向插入不保序【实】。另外 D10 已决定自有协议，所以 Automerge 的价值在于**借它的设计**：heads 哈希、`have`/`need`、按作者归并身份，而不是采用它的 change 语义。

**diamond-types 的定位**【推】：它是 Eg-walker 共同发明人写的参考实现。本地 B4 实测 4 ms 建好 oplog，堆 1.7 MiB，`checkout` 0.3 ms【实，CB】。但它只支持纯文本，crates.io 版本已停在 2022 年，仓库无 LICENSE 文件，畸形输入会 panic【实】。宜把 `causalgraph`、列式编码、retreat/advance 的思路移植进自有代码，不宜整体 fork 依赖。

**R9 小结**【推】：普通笔记文档（数千次编辑，数十 KB）在四个库里都只占 KB 级内存。768 MB 的威胁来自**瞬时峰值**：长历史文档的加载、checkout、导入，以及长分支的全量回放（Eg-walker C2 峰值 79.5 MiB）。服务器应常驻目录和文档头，正文按需加载，并发大合并按预计字节数排队。B4 这类重度编辑的完整历史约为正文的 1.2–2.2 倍（130–230 kB）【实，[Loro docsize](https://loro.dev/docs/performance/docsize)、E 表 1】。

## 4. R6：P2P 下的历史压缩

### 4.1 必须区分两种“压缩”

【推】**A 型是丢弃派生状态**：Eg-walker 在 critical version 处清掉内部状态，Yjs 的 GC 丢弃已删内容。这一类随时可通过回放恢复，不需要稳定性。**B 型是丢弃源历史**：Loro 浅快照，或在两个锚点之间把细粒度操作并成净变化。这一类不可逆，必须以因果稳定为前提。D6 说的是 B 型。

### 4.2 已知技术及其正确性条件

- **因果稳定是逐节点属性，检测要求已知成员集。** 时间戳 t 在节点 i 稳定，当且仅当此后在 i 交付的每条消息都 ≥ t。检测规则对固定索引集 I 量化：每个 j ∈ I 都已交付过时间戳 ≥ t 的消息。它比“所有节点都已收到”更强【实】([Baquero–Almeida–Shoker DAIS 2014 Def. 3、§4.2](https://inria.hal.science/hal-01287738v1/document))。Shapiro 等进一步写明，活性要求副本集已知，且无副本永久静默崩溃【实】([CRDT 2011 GC 节](http://hdl.handle.net/1822/34143))。
- **Wuu–Bernstein 矩阵时钟**：只有每个节点都确认后才能丢弃一条记录。任一节点宕机，所有节点都会把更新的记录一直留到它回来。表大小为 O(n²)【实】([PODC 1984 §4](https://sites.cs.ucsb.edu/~agrawal/spring2011/ugrad/p233-wuu.pdf))。
- **core/nebula + epoch**：只有小而固定的 core 执行提交和 GC，每次提交开启一个 epoch。nebula 节点追上时，把旧 epoch 的标识确定性地翻译到新 epoch【实】([Letia–Preguiça–Shapiro LADIS 2009 §4–5](https://www.lip6.fr/Marc.Shapiro/papers/2009/LS-consistency-ladis-2009.pdf))。这种翻译须满足**确定性、不扰动（新旧 ID 不冲突）、保序**三条证明义务【实】([Zawirski 等 CFSE 2011 §3.3](https://asc.di.fct.unl.pt/~nmp/pubs/cfse-2011.pdf))。这是唯一找到的、已发表的“离线后归队”协议。
- **基于时间的 GC 不安全**：离线超过宽限期的节点会复活已删数据。Yjs 作者也已从 Yjs 中移除时间 GC【待，二手来源】([smg PR #1686](https://github.com/lightseekorg/smg/pull/1686))。
- **树日志截断**：时间戳 ≤ t 的项在 t 稳定后可丢，trash 节点在“删除它”的操作稳定后可回收。前提是副本集已知、链路 FIFO、时间戳单调【实】([T §3.7](https://martin.kleppmann.com/papers/move-op.pdf))。离线和移动设备恰恰违反这些条件。
- **下界**：一大类列表协议的元数据至少随删除数线性增长【待，摘要级】([Attiya 等](https://www.microsoft.com/en-us/research/publication/specification-and-space-complexity-of-collaborative-text-editing/))。GPT-6.2 给出了正文定位（TCS 2021，Thm 8）。所以“任意旧分支永远能无损接入”与“元数据只依赖当前正文”不能同时免费得到。

### 4.3 D6 的“编辑群胚复合”在文献中的落点

已发表的严格基础是 **Jacobson 的逆半群模型**：补丁效果是部分单射，复合可得零映射，每个补丁有唯一逆【实】([Jacobson 2009 §1–3](https://ww3.math.ucla.edu/camreport/cam09-83.pdf))。Mimram–Di Giusto 的范畴模型把合并定义为 pushout【待，仅摘要】([arXiv 1311.3903](https://arxiv.org/abs/1311.3903))。“群胚”的提法只见于博客和 Pijul 论坛，Pijul 作者还指出含删除时的群胚化有问题【待】。【推】两点对设计有约束力。第一，**复合只在两个 critical version 之间、且该区段在压缩节点处因果稳定时才是规范的**；在并发区内，不同的线性化给出不同的操作表示。第二，**复合效果不决定逐字符归属**：映射 doc_a ↦ doc_b 忘掉了每个存活字符由哪个操作创建。所以对象必须从“正文”提升为“带来源标签的字符序列”（类似 Mimram–Di Giusto 的带标签行），并要求压缩在存活字符的来源上是恒等映射。这一点没有找到已发表的形式化。

### 4.4 具体方案【推，待证】

本方案综合了两份来源，逐步标出出处。来自笔记的部分：两类压缩的区分、成员显式化与租约、core/nebula 的翻译义务、锚点改写。第 1、3、4 步的分层、封口与回收顺序主要取自 GPT-6.2 报告第 4 节，本报告未独立验证，只做了整合。

1. **两层存储（取自 GPT-6.2 §1、§4）。** 热层保存命名锚点、锚点间净变化和近期原件。冷层保存签名原件，至少由服务器或所有者指定的归档节点持有。默认只在热层做 B 型压缩（见 6.1 的决定）。
2. **成员显式化（笔记推断）。** 写入成员集记录在账本中，成员变更本身也是签名操作。设备凭**租约**保有写成员资格。租约到期即移出稳定性判据，回来后按新副本归队。没有文献给出 CRDT GC 的租约方案，这是本设计的部分。
3. **epoch 封口（屏障与所有者签发清单取自 GPT-6.2 §4 第 2–3 步；以服务器为 core 是笔记的 core/nebula 推断）。** 在候选 frontier F，所有在册写入者先持久化在途和未发送的操作，再签署屏障，承诺此后的普通写入都在 F 之上。由所有者密钥签发唯一后继的 epoch 清单。服务器是默认 core；纯 LAN 部署时由所有者设备担任（见 6.3）。看到同一 epoch 的两个继任清单时，保留证据并暂停截断。
4. **回收顺序（取自 GPT-6.2 §4 第 4 步）。** 只有插入和删除都在封口之内的已删文本才能离开热层。被永久锚点、开放提案、撤销窗口、评论或游标引用的元素不能回收。存活字符的来源 `(原始事件, 批内偏移, 作者)` 按连续区间压缩保存。先写快照、索引和签名清单并重载校验，再原子切换根。
5. **锚点改写（笔记推断）。** 评论、审阅区间、撤销栈引用的若是被回收的元素，压缩时要改写到存活邻居（带 assoc 方向），或保留这些 ID 的墓碑【推，依据 [Yjs RelativePosition](https://docs.yjs.dev/api/relative-positions) 与 [LoroText 文档](https://docs.rs/loro/latest/loro/struct.LoroText.html)】。
6. **归队路径。** 有冷归档时**精确归队**：在隔离分支补齐原 DAG，原样回放，原签名和原 ID 都保留。没有归档时**快照重建提案**：用本机旧基线 B 到本机末态 O 的差异，在新锚点 N 上生成新操作，挂来源链接，走审阅。界面须区分“原操作已验证”和“依快照重建”【推，与 GPT-6.2 第 4 节一致】。
7. **验收定理。** 设 K 为压缩，τ 为 ID 保留或翻译映射，Obs 包括正文、树、存活字符归属与撤销结果。对每个合法封口 H 和每个合法的后续操作序列 Q，要求 Obs(run(H,Q)) = Obs(run(K(H), τ(Q)))。Q 必须包括用户看到压缩后状态**再生成**的新操作，否则会漏掉“下一次插入顺序不同”“下一次撤销找错字符”两类错误。此式取自 GPT-6.2 第 4 节，与笔记中的“压缩对后续操作可交换”一致；τ 须满足 Zawirski 的三条义务。

## 5. 采用与自研的边界

除第一行（依赖清单，【实】）外，本表各行“决定”都是【推】；“依据”列给的是所依据的一手来源。

| 部分 | 决定 | 依据 |
|---|---|---|
| 存储、哈希、签名、rope、diff | **采用**现有依赖：`redb`、`sha2`、`ed25519-dalek`、`ropey`、`similar`、`dissimilar` | 【实，本次核查】`crates/core/Cargo.toml` 第 20–45 行 |
| 文本排序 | **按论文自写** FugueMax 参考解释器；以 Sal 证书的规格作对照 | [F](https://arxiv.org/abs/2305.00583)、[Sal](https://github.com/fplaunchpad/sal) |
| 文本回放/物化 | **移植** Eg-walker（retreat/advance、critical version 清除、run 编码），参考 diamond-types 的 `causalgraph` 与编码；每项优化都要与参考解释器差分一致 | [E](https://arxiv.org/abs/2409.14252)、[DT INTERNALS](https://github.com/josephg/diamond-types/blob/89ae3a0ab8d941a2885e6ec89d094bc9ce9d2922/INTERNALS.md) |
| 文件树 | **移植** move-op（Isabelle 定义仅 59 行）；Loro 树作差分对照 | [T Fig. 4](https://martin.kleppmann.com/papers/move-op.pdf) |
| 账本格式、签名、有效性规则 | **自研**：op = {actor 公钥, 每 actor 序号, Lamport, 前驱哈希, 载荷, 能力引用, 组/意图 id}，op_id = H(op)；有效性只依 before(u) 判定；Lamport 不得超过前驱最大值加一个小窗口 | [B §3.2–3.4](https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf) |
| 同步 | **自研，借设计**：heads 哈希交换 + Bloom 对账；多文档或丢失同步状态时考虑 RBSR（Negentropy 式）；分页可续传（A5） | [KH](https://arxiv.org/pdf/2012.00472)、[Negentropy 规格](https://raw.githubusercontent.com/hoytech/negentropy/master/docs/negentropy-protocol-v1.md) |
| 分支/审阅/部分采纳 | **自研**：借 Jujutsu 的 change ID 与 commit ID 分离、操作日志、冲突即数据；借 Patchwork 的“代理即用户、在分支上提案”；借 Pijul 的原则：冲突是两个变更之间的关系，解决本身也是一个变更，但它的行图 pristine 不能替代逐字符 CRDT（[Pijul 手册](https://pijul.org/manual/why_pijul.html)）；部分采纳只在依赖闭合时复用原操作，否则生成带来源的新操作，并用“采纳回执”去重（这两条规则取自 GPT-6.2 §5）【推】 | [jj 冲突](http://docs.jj-vcs.dev/latest/technical/conflicts/)、[Patchwork 07](https://www.inkandswitch.com/patchwork/notebook/2024-version-control/07/) |
| 按作者撤销 | **自研**：按 ID 求逆（Yjs 式），作为新的签名操作追加；撤销某代理的插入时，他人写在其中的字符保留 | [Yjs UndoManager.js](https://raw.githubusercontent.com/yjs/yjs/main/src/utils/UndoManager.js) |
| 外部文件摄取 | **自研**：基线锚定 diff（行级 Histogram，再在小块替换内做词级细化，同 Zed）；操作父 = 写盘时的 frontier F_B；回写成功确认后才推进基线 | [Zed text_diff.rs](https://raw.githubusercontent.com/zed-industries/zed/main/crates/language/src/text_diff.rs)、[Relay 0.8.7](https://relay.md/releases) |
| 压缩与归队 | **自研**：第 4.4 节方案 | 见第 4 节 |

**主要风险**【推】：(1) 含撤销和压缩的文本物化器是最大技术不确定项。(2) 部分采纳与后续全量合并可能重复或丢失内容，需要“采纳回执”去重（GPT-6.2 的设计）。(3) 外部编辑器只能看到保存结果；剪切粘贴会变成删除加插入，原字符的身份和归属随之丢失。(4) 编辑器持有过期缓冲会覆盖合并结果，只能靠历史可恢复兜底。

**工作量**：笔记中没有有依据的人周数。GPT-6.2 估算工程 30–52 人周，另加 Lean 规格与一项受限压缩定理 8–16 人周，前提是两名熟悉 Rust 和分布式系统的工程师，不含 UI 与移动端【推，GPT-6.2 的判断，本报告未独立验证】。D1 定的是代理自迭代开发，人周口径对它映射不好。更有用的是把工作切成第 8 节各 spike 的验收门，按门推进。

## 6. 需要所有者决定的事项

### 6.1 原始操作永久审计 vs 物理压缩（D2 与 D6）

D2 要求“保留完整历史”，D6 要求旧锚点之间压缩成净变化。两者字面上冲突。

- **选项 a：热层压缩 + 签名原件冷归档。** 至少一份归档（服务器）永久保留，可逐笔重放；热层和客户端只保留锚点、净变化与来源 run。
- **选项 b：允许物理删除。** 追加签名的压缩记录（输入承诺、输出根、规则版本、归属映射），之后新设备只能信任授权快照。哈希能验证后来取得的原件，但不能复原已销毁的内容，也无法强制离线设备删除其副本【实，[B §3](https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf)】。
- **选项 c：从不压缩**，与 D6 冲突。

**建议 a，b 只作为逐仓库的“脱敏/遗忘”政策保留。** 这样 D2 的“完整历史”以归档形式兑现，D6 的压缩只作用于热层。代价是归档磁盘增长：B4 类编辑约为正文的 1.2–2.2 倍，高改写文档更多。

### 6.2 离线归队：精确归队 vs 快照重建提案

**建议两者都实现**：有归档时精确归队，没有时重建提案。在选项 a 下，只要归档持有者可达，精确归队就可行。纯 LAN 部署没有服务器，归档持有者是所有者设备；它不可达时，归队设备要么等待，要么走重建提案。这与 6.3 的封口权归属是同一个问题，应一起决定。

### 6.3 无服务器时谁能封口 epoch（D5 的纯 LAN 场景）

- **选项 a：所有者密钥签发 epoch 清单**（GPT-6.2 §4 第 3 步的设计）；服务器是默认执行者，纯 LAN 时由所有者设备执行。所有者缺席时，旧 epoch 照常编辑，只暂停不可逆回收。
- **选项 b：在册写入者多数签署**：需要成员投票协议，复杂度高。

**建议 a。** 压缩不影响可用性，只是推迟，安全性优先（Wuu–Bernstein 的“停滞而不出错”）。

### 6.4 FugueMax vs Fugue

**建议 FugueMax。** 它是唯一确定的最大非交错顺序（Thm 10），且已有 Lean 证书。代价是右孩子多带一个右 origin（Simple 版保存体积约多 21%），差异只在少见的多方交错并发下才显现【实，[F §5.3、表 2](https://arxiv.org/abs/2305.00583)】。

### 6.5 自研引擎 vs 以 Loro 作派生物化器

**建议自研，Loro 只作对照。** 若 spike 1–2 显示自研物化器拖期，退路是把账本事件翻译成 Loro 更新，但只有满足以下条件才走这条路：(i) 合并间隔为 0 时提交边界一一对应；(ii) Loro 的排序在第 8 节的反例集上与 FugueMax 一致；(iii) 账本始终是唯一权威，Loro 快照可随时丢弃重建。

### 6.6 外部保存：自动合并 vs 进审阅

- **选项 a：总是自动合并。** 操作父为 F_B，同步层确定性合并（D3），重叠区只打审阅标记。
- **选项 b：外部编辑器作为一个 actor 写入自己的分支**，无重叠时自动并入，有重叠时等审阅。

**建议 a。** 它符合 D3“同步层自动、冲突移到审阅层”，且历史保留使任何覆盖都可恢复。对于重复段落等歧义 diff（GPT-6.2 举的例子：“甲\n甲\n”变成“甲\n”，无法判断删的是哪一行），可在 diff 置信度低时退回 b。这是笔记与 GPT-6.2 的分歧点之一。

### 6.7 撤销后的字符身份

撤销某次删除时，有两种做法：恢复原元素（un-delete，保留原 ID 与原作者，撤销者另记），或像 Yjs 那样新建元素并链接回原元素。**建议 un-delete**：归属不漂移，锚点仍有效。并发删除须按删除操作集合计算：A、B 都删了同一字符时，只撤销 A 的删除，字符仍保持隐藏，直到对它的每个删除都被撤销。这条规则取自 GPT-6.2 §5，与笔记中“按 ID 求逆、与并发操作可交换”的要求一致。代价是被撤销窗口引用的墓碑不可回收，见 4.4 第 4 步【推】。

## 7. 与 GPT-6.2 独立调研的对照

GPT-6.2 自述“未运行基准、编译库或重新检查证明”。本报告笔记含本地实测。下表把它的说法分为三类：双方一致、双方相反、仅一方提出。“裁决”栏按“一手来源带定位者优先”判定；标“本次核查”的是写报告时补做的一手核对。

| 类别 | 主题 | 本报告笔记 | GPT-6.2 | 裁决 |
|---|---|---|---|---|
| 一致 | 总体推荐 | FugueMax 排序 + Eg-walker 事件图 + Kleppmann 树，自有账本 | 同 | 一致 |
| 一致 | Loro 定位 | 功能最全的整库备选，不宜作权威 | “最强的整库备选” | 一致 |
| 一致 | Eg-walker 非交错 | 实现用 Yjs 变体，最大性仅为猜想 | 同 | 一致，E §3.3/App. C |
| 一致 | critical version 不足以支撑 R6 | 迟到事件会打破 critical version | 同 | 一致，E §3.5 |
| 一致 | 因果稳定须已知成员，时间 GC 不安全 | 是 | 是，并给出保守判据 | 一致 |
| 一致 | OT 排除理由 | 实践排除，并非不可能 | 同 | 一致 |
| 一致 | 签名挡不住同号异文 | 是 | 是 | 一致，B §2.3 |
| 一致 | Automerge 3 内存、`mask_author` 未发布且仅改视图 | 是 | 是 | 一致 |
| 一致 | R1 与 R6 需所有者决定；建议冷归档 | 推出租约 + core/nebula | “热账本压缩、签名原件冷归档” | 一致；本报告采纳并细化（6.1） |
| 一致 | 压缩验收要覆盖后续新操作 | 压缩对后续操作可交换 | 给出 Obs 等式 | 一致；采用 GPT 的表述（4.4 第 7 步） |
| 相反 | **FugueMax 是否有机检证明** | 未找到任何非交错的机检证明；Sal 只见于 Reservoir 列表 | Sal 公开合同以同一线性化见证列表规格与最大非交错 | **支持 GPT（本次核查）**：Sal 仓库 `public-contracts.json` 有 `fugue-max` 义务 `same-witness-list-and-maximal-noninterleaving`；HEAD 223d497 的 `.lean` 文件中 `rg -w sorry` 无命中，`^axiom ` 也无命中；工具链 Lean v4.28.0。限定：未本地构建，未跑 `#print axioms`；合同文件自标 `pending-semantic-audit`；模型是 MRDT（状态合并），与 Eg-walker 回放之间还缺一层精化；数据类型状态 GC 仍在“staged” |
| 相反 | Loro 版本 | 1.18.0（2026-11-16，crates.io API） | 1.17.1（2026-10-22） | 支持笔记：版本更新 |
| 相反 | Fugue 发表处 | 仅 arXiv v3；TPDS 说法未核实 | IEEE TPDS 2025，DOI 10.1109/TPDS.2025.3611880 | **支持 GPT（本次核查）**：DOI 解析为 TPDS 36(11):2425–2437，Weidner & Kleppmann |
| 相反 | 最大非交错定义编号 | Def. 4（PDF 交叉引用印成 “Theorem 4”） | “定义 6” | 未决；笔记读过 PDF 并标注了编号错乱，倾向笔记 |
| 相反 | 外部保存处理 | 父设为 F_B，交给 CRDT 自动合并 | 发为“外部编辑提案”，同区重写进审阅 | 双方都是推断，无一手来源可裁决；列为所有者决定 6.6 |
| 相反 | cola 仓库 | nomad/cola | noib3/cola | 未决且无关紧要：两个 URL 都可访问，crates.io 登记为 nomad/cola（本次核查） |
| 相反 | R10 中 Loro、Automerge 的评级 | 无 | “底层家族有证明”记为【实】 | 措辞差异：底层算法有证明不等于实现有证明，双方实质一致 |
| 仅笔记 | 本地实测 | B4 四库对照；Automerge 加载峰值 241/680 MiB、`unsinkable` 3.3 GiB；Loro checkout +5 MiB | 未运行 | 一手实测（单次运行） |
| 仅笔记 | Loro Change 合并 | 默认 1000 s 间隔，16 个 Change | 未提 | 【实】源码 + 实测，对 R1 影响大 |
| 仅笔记 | Loro 厂商内存缺陷报告 | checkout/import 展开全史且不归还 | 未提 | 【待】厂商报告，未复现 |
| 仅笔记 | yrs 内存安全 issue | UAF #763、解码放大 #750 等 | 未提 | 【实】issue 列表 |
| 仅笔记 | diamond-types 风险 | 无 LICENSE 文件；畸形输入 panic；2025 年 10 次提交 | 只提“发布包落后” | 【实】 |
| 仅笔记 | Bloom 同步实测 | 1.03 个往返，约 1 kB 开销 | 只提机制 | 【实】KH §6 |
| 仅笔记 | 逆半群 / 归属不由复合决定 | 有 | 未提 | 【实】Jacobson + 【推】 |
| 仅 GPT | Automerge 反向插入例外 | 未查 | 官方合并规则列出该例外 | **支持 GPT（本次核查）**：merge-rules 页原文承认“reverse”插入时不保序 |
| 仅 GPT | Attiya 下界的定位 | 摘要级 | TCS 2021，Thm 8，§5–6 | GPT 给出定位，本报告未读正文 |
| 仅 GPT | Loro 快照排除待因果前件的更新 | 未读持久化教程 | 有，引持久化教程 | 有定位，未核实；崩溃恢复须保留这些输入，写入 spike |
| 仅 GPT | Isabelle OpSets（AFP） | 只见搜索摘要 | 给出 AFP 条目 | GPT 有定位 |
| 仅 GPT | Obsidian Sync diff-match-patch、Logseq Smart Merge、Braid 草案、Zed 撤销博客、Coq/Aneris | 未覆盖 | 有引用 | 均未核实；不影响主推荐 |
| 仅 GPT | 位置单位统一为 Unicode scalar，边界层换算 UTF-8/16 | 未提 | 有 | 合理的设计推断，采纳为建议 |
| 仅 GPT | 人周估算 | 无 | 30–52 + 8–16 | 推断；见第 5 节 |
| 仅 GPT | epoch 封口协议：写入者签署屏障、所有者签发唯一后继清单、冲突继任时暂停截断、回收顺序与重载校验 | 只有租约与 core/nebula 的方向性推断 | 有完整步骤 | 设计推断，无一手来源；采纳为 4.4 第 1、3、4 步，已在正文注明出处 |
| 仅 GPT | 部分采纳的“采纳回执”去重、非闭合时生成带来源的新操作 | 只指出“子集合并需因果闭包” | 有 | 设计推断；采纳并在第 5 节注明 |
| 仅 GPT | 并发删除下的撤销规则（每个删除都撤销后才重新显示） | 未提 | 有 | 设计推断；采纳为 6.7 |
| 仅 GPT | 实验集（压缩等价、部分采纳 × 撤销、坏数据一致性、768 MB 门槛） | 只有零散的 spike 建议 | 有完整实验表 | 采纳为第 8 节 spike 2–5，已注明 |
| 仅 GPT | 现有 core 依赖可直接复用 | 未提 | 引 `crates/core/Cargo.toml` | **支持 GPT（本次核查）** |

**对照小结**【推】：唯一改变论证的分歧是 Sal。它让“选 FugueMax”从“定理最强”升级为“已有 Lean 4 证书可对照”。不过证书的模型（MRDT）与本方案的回放架构不同，精化证明仍是项目自己的债务。

## 8. 待解问题与建议 spike

spike 2–5 的设计主要取自 GPT-6.2 §6 的实验表；spike 1 合并了双方的反例来源；spike 6、7 来自笔记与本次核查。

| spike | 要回答的问题 | 裁决条件 |
|---|---|---|
| 1 排序与意图 | 自写 FugueMax 解释器与 Eg-walker 式回放能否在全部反例上逐字符一致？ | 用 F 表 1、Fig. 6–8 与 App. A 的反例，加反向插行、两代理同位整段写入、emoji 与组合字符；枚举小历史的所有交付顺序，比较 (ID, 值, 作者) 序列。同时跑 Loro，判断 6.5 的退路是否可用 |
| 2 多写者内存 | 4 人 + 8 代理持续并发时，Eg-walker 峰值能否守住 768 MB？ | cgroup 限制 768 MB；跑 E 的 S1–A2 轨迹，加 1 万冷文档、8 热文档；报告整服务峰值 RSS、每热文档增量、冷载 p95、合并峰值（GPT 拟的门槛：≤600 MB，按键物化 p95 ≤16 ms） |
| 3 压缩等价 | 4.4 第 7 步的等式在随机历史上是否成立？ | 三写入者，一台在旧锚点上持有未发送编辑，一台缺父事件；在封口、持久化、删段各阶段注入崩溃；完整档与压缩档跑相同的后续操作，比较正文、树、归属、锚点、撤销 |
| 4 部分采纳 × 撤销 | 采纳回执能否防止重复？撤销能否跨设备生效？ | 代理写两段，只采纳第二段；人类改一字；再全量合并原提案、从第二台设备撤销代理事务；要求内容只出现一次、人类修改仍在、原作者与审批者可辨 |
| 5 坏数据一致性 | 同号异文、缺父、乱序、跨仓库重放下，诚实节点是否接纳相同集合？ | 两诚实节点以相反顺序接收；接纳集合相同；缺的依赖在重启后能继续补齐 |
| 6 外部保存 | 基线锚定 diff 在真实编辑器上是否可靠？ | 用 vim（`backupcopy` 取 yes/no）与 VS Code 保存；检查截断写的空文件防护、回声抑制（按哈希而非时间窗）、编辑器持有过期缓冲时的覆盖可恢复 |
| 7 Sal 精化 | Sal 的 `MaxNonInterleavingM` 是否等价于 Fugue Def. 4？能否接到事件图回放？ | 在本机 Lean 上构建 Sal（它用 v4.28.0，本机为 4.35.0），阅读该谓词定义；尝试陈述“回放输出 = Sal 规格”的精化引理 |

其他未解问题：Loro 的 `FugueSpan` 是否等价于 FugueMax【待】；多 peer 归属能否穿过 Loro 浅快照【待，只测过单 peer】；代理批量改写的历史增长没有任何轨迹【待】；纯 LAN 发现（mDNS）与 Tailscale 嵌入没有一手来源【待】；Sal README 提到的“分布式提交历史 GC 精化定理”和 TreeMove 收集器可能直接服务于 R6 的形式化，但内容未读【待】。

## 9. 结论

这次调研把问题从“选哪个 CRDT 库”改写成了“账本语义由谁定义”。五个 Rust 库都把权威放在自己的状态或格式里，而 D2/D10 要求权威在项目账本，所以“整库采用”在需求层面就被排除了；被排除的不是某个库，而是这种集成方式。剩下的选择空间很窄：已发表的三件套（Eg-walker、FugueMax、move-op）各有纸面证明，其中两件已有机检证据，且它们本来就是 Loro 内部的组成部分。自研的真实成本不在 CRDT 算法本身，而在论文都没覆盖的那一层：签名账本上的压缩、归队、部分采纳与撤销的组合语义。

这也决定了形式化的优先级。最值得投入 Lean 的不是收敛性（事件图回放是纯函数，收敛几乎是构造性的），而是 4.4 第 7 步的压缩模拟关系和撤销的按 ID 语义。这两处没有任何现成证明，又恰好是最容易出现“静默丢稿”的地方。如果 spike 3 证明该等式在随机历史上不成立，应先修改 4.4 的回收规则，再写其余代码。

## 10. 来源

**论文**：Gentle & Kleppmann, Eg-walker, EuroSys '25, [arXiv 2409.14252](https://arxiv.org/abs/2409.14252) · Weidner & Kleppmann, Fugue, [arXiv 2305.00583](https://arxiv.org/abs/2305.00583) / [TPDS 36(11) DOI](https://doi.org/10.1109/TPDS.2025.3611880) · Kleppmann 等, move-op, [PDF](https://martin.kleppmann.com/papers/move-op.pdf) · Kleppmann, BFT CRDT, [PaPoC 2022](https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf) · Kleppmann & Howard, [arXiv 2012.00472](https://arxiv.org/abs/2012.00472) · Baquero 等, [DAIS 2014](https://inria.hal.science/hal-01287738v1/document)、[arXiv 1710.04469](https://arxiv.org/abs/1710.04469) · Shapiro 等 2011, [hdl 1822/34143](http://hdl.handle.net/1822/34143) · Wuu & Bernstein, [PODC 1984](https://sites.cs.ucsb.edu/~agrawal/spring2011/ugrad/p233-wuu.pdf) · Letia 等, [LADIS 2009](https://www.lip6.fr/Marc.Shapiro/papers/2009/LS-consistency-ladis-2009.pdf) · Zawirski 等, [CFSE 2011](https://asc.di.fct.unl.pt/~nmp/pubs/cfse-2011.pdf) · Jacobson, [UCLA CAM 09-83](https://ww3.math.ucla.edu/camreport/cam09-83.pdf) · Mimram & Di Giusto, [arXiv 1311.3903](https://arxiv.org/abs/1311.3903) · Gomes 等, [arXiv 1707.01747](https://arxiv.org/abs/1707.01747) · Ramesh 等, Sal, [arXiv 2603.27202](https://arxiv.org/abs/2603.27202) · ESBT, [arXiv 2607.28101](https://arxiv.org/abs/2607.28101) · Attiya 等, [MSR 页面](https://www.microsoft.com/en-us/research/publication/specification-and-space-complexity-of-collaborative-text-editing/)。

**形式化**：[AFP CRDT](https://www.isa-afp.org/entries/CRDT.html) · [AFP WOOT](https://www.isa-afp.org/entries/WOOT_Strong_Eventual_Consistency.html) · [lean-yjs](https://reservoir.lean-lang.org/@iasakura/lean-yjs) · [Sal 仓库](https://github.com/fplaunchpad/sal)（本次核查 HEAD 223d497）。

**实现（固定 SHA）**：[Loro 25ff7a4](https://github.com/loro-dev/loro/tree/25ff7a4e06c952259109c3680a5cb8be31152f8d) · [Automerge 09b19d5](https://github.com/automerge/automerge/tree/09b19d5080a86548c72721a82747bebe272c6c31) · [y-crdt 7f88891](https://github.com/y-crdt/y-crdt/tree/7f88891cdfbcdaf66d8dc13aa8c2f33bb0cd2d5e) · [diamond-types 89ae3a0](https://github.com/josephg/diamond-types/tree/89ae3a0ab8d941a2885e6ec89d094bc9ce9d2922) · [cola 438efcc](https://github.com/nomad/cola/tree/438efcc8089c4eb88cf77fdc6e53717d7a0855c8) · [Zed buffer.rs](https://raw.githubusercontent.com/zed-industries/zed/main/crates/language/src/buffer.rs)、[action_log.rs](https://raw.githubusercontent.com/zed-industries/zed/main/crates/action_log/src/action_log.rs)。

**文档与系统**：[Loro 文档](https://loro.dev/docs) · [Automerge 合并规则](https://automerge.org/docs/reference/under-the-hood/merge-rules/)、[Automerge 3](https://automerge.org/blog/automerge-3/) · [Yjs INTERNALS](https://github.com/yjs/yjs/blob/main/INTERNALS.md) · [Jujutsu 文档](https://docs.jj-vcs.dev/latest/) · [Pijul 手册](https://pijul.org/manual/why_pijul.html) · [Upwelling](https://www.inkandswitch.com/upwelling/) · [Patchwork](https://www.inkandswitch.com/patchwork/notebook/2024-version-control/) · [Relay 发布记录](https://relay.md/releases) · [Negentropy](https://raw.githubusercontent.com/hoytech/negentropy/master/docs/negentropy-protocol-v1.md) · [Tailscale NAT 穿透](https://tailscale.com/blog/how-nat-traversal-works)。

**本地证据**：[crdtbench 源码](<../research_notes/CRDT 协同历史内核选型/crdtbench/src/main.rs>)、[Automerge 内存 JSON](<../research_notes/CRDT 协同历史内核选型/crdtbench/automerge_battery_memory.json>)、[Eg-walker 轨迹加载 JSON](<../research_notes/CRDT 协同历史内核选型/crdtbench/automerge_battery_egwalker_load.json>)。机器为 Apple Silicon、macOS 27.2；单次运行，仅冷载取 5 次中位数。
