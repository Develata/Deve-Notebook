# Deve-Notebook 复制历史与并发编辑核心选型报告

## 1. 执行摘要

1. **建议采用已发表算法，自有账本格式。** 文本以 **FugueMax** 定义并发插入的顺序，以 **Eg-walker** 组织原始编辑事件、分支回放和按需合并。文件树采用 Kleppmann 等人的 movable-tree 算法。第一版无需发明新的文本 CRDT。[FugueMax，定理 9](https://arxiv.org/pdf/2305.00583) · [Eg-walker，§§2–3、附录 C](https://arxiv.org/pdf/2409.14252) · [Movable tree，§§3–4](https://martin.kleppmann.com/papers/move-op.pdf)
2. **实现上，先写小型 Rust 参考解释器，再复用固定版本的 diamond-types 回放代码。** 论文实现采用改良 Yjs 排序，作者把它的最大非交错性列为猜想。应以 FugueMax 参考模型验收优化器。**Loro 是最强的整库备选**，尤其适合做文本、树、撤销和浅快照的同机对照。[Eg-walker，§3.3、附录 C](https://arxiv.org/pdf/2409.14252) · [论文代码归档 `4fb0970`](https://zenodo.org/records/13823409) · [Loro 的算法说明](https://loro.dev/blog/v1.0)
3. **R1 与 R6 需要一项产品决定。** 若永久审计要求重放每个原始操作，至少一份可恢复归档必须保存原始载荷。建议默认“热账本压缩、签名原件冷归档”。若要求所有受控副本物理删除旧载荷，永久承诺应改为重建命名锚点、存活字符归属和压缩后的历史区间。
4. **自研价值集中在四处**：认证和授权的操作 DAG、可部分采纳的审阅、跨设备按作者撤销、可证明安全的 P2P 压缩与离线恢复。现有库分别提供了构件，仍需项目定义这四项可观察行为。
5. **先验证两个能推翻本建议的问题**：压缩后继续编辑是否与完整历史等价，以及带归属、签名和长分支的真实工作集能否在 768 MB 内运行。若 Loro 同时通过这两项和排序验收，可直接采用其物化器，省去维护优化引擎的成本。

调研截至 **2026-11-18**。下文 **实** 表示核对过论文、正式文档、源代码或作者公布的数据，**推** 表示工程判断或本文方案，**待** 表示尚缺验证。公开基准均为作者测量。本次未运行基准、编译库或重新检查证明。

## 2. R1–R11 与候选矩阵

### Rust 实现

每格末尾的字母指向该列的一手来源。**需补**表示在本文的完整需求下需要应用层工作，**待**表示没有核实到相应保证。

| 要求 | diamond-types〔D〕 | Loro〔L〕 | Automerge〔A〕 | yrs〔Y〕 | cola〔C〕 |
|---|---|---|---|---|---|
| R1 原始账本 | 实：`OpLog` 有原始位置操作、作者编号和父版本 D | 实：`OpLog`、变化依赖、peer；认证需补 L | 实：带哈希、依赖、actor 的 change，另有 author A | 实：标准删除信息缺删除者和删除时序；须另记原件 Y | 实：操作式；文本载荷、完整日志由宿主管 C |
| R2 并发源码 | 实：文本专用；论文实现的最强排序性质待证 D/F | 实：基于 Fugue，常见同点连续输入成段；Max 性质待 L/F | 实：正向连续输入成段，官方列出逆向插入例外 A | 实：YATA 系，存在多副本反向交错例 Y/F | 实：支持文本插删与并发；最大非交错待 C |
| R3 文件树 | 需补：公开稳定包只含文本 D | 实：原生 movable tree；文件名冲突策略需补 L/T | 需补：嵌套 map/list 加跨父移动规则 A/T | 需补：共享 XML、数组操作仍缺仓库树约束 Y/T | 需补：文本专用 C |
| R4 分支审阅 | 实：`Branch`、按版本 checkout/merge；审阅需补 D | 实：`forkAt`、`diff`、`applyDiff`；采纳来源需补 L | 实：`fork_at`、heads、merge、diff；部分采纳需补 A | 部分：可复制共享基线；历史快照 API 明示分叉更新的兼容限制 Y | 部分：`Replica::fork`；命名、历史和审阅需补 C |
| R5 分作者撤销 | 待：持久、跨设备的选择性撤销 D | 部分：`UndoManager` 跟踪单一 peer，切换 peer 清栈 L | 待：发布版跨设备选择撤销；作者遮罩仅改本地视图 A | 部分：按 transaction origin 跟踪；持久身份需补 Y | 待：持久的按作者撤销 C |
| R6 锚点与净压缩 | 部分：可回放、缓存和省略部分内容；离线截断协议需补 D | 部分：shallow snapshot 有明确同步下界；跨界恢复需补 L | 部分：保存完整历史，Repo 压实存储块；遗忘旧内容需补 A | 部分：GC 可丢内容，重建历史修订要求 `skip_gc` Y | 待：编码副本能否满足锚点、归属及旧引用回收 C |
| R7 P2P 与认证 | 部分：版本与差量；认证、抗同号分叉需补 D/B | 部分：版本向量、frontier、更新；PeerID 唯一性依赖宿主 L/B | 实：逐文档对称 sync、哈希、Bloom 和补缺；签名授权需补 A/B | 部分：state vector、updates、delete set；认证需补 Y/B | 部分：插删消息不绑传输；反熵、认证需补 C/B |
| R8 外部保存 | 部分：位置操作易接 diff；旧基线识别需补 D | 部分：文本 `update`、按行 diff；磁盘基线需补 L | 部分：`updateText` 转 splice；大跨度保存仍可能合并不佳 A | 部分：可提交文本事务；磁盘三方比较需补 Y | 部分：任意文本缓冲可接；差异提取和归属需补 C |
| R9 768 MB | 实：论文有稳态、峰值、加载和磁盘数据；本机待 D | 实：有普通及浅快照加载数据；多文档峰值待 L | 实：3.x 运行时列压缩显著降耗；本机待 A | 实：有压缩编码和 WASM；本负载 RSS 待 Y | 实：缓冲与 CRDT 分离，有作者基准；整机峰值待 C |
| R10 形式化 | 实：Eg-walker 有纸面强列表定理；优化 Rust 精化待 D | 实：底层树、文本家族有证明；Loro 组合精化待 L/T/S | 实：RGA 有 Isabelle 结果；Rust 整库精化待 A/I | 实：已有 Lean-Yjs 序列模型；yrs 二进制实现精化待 Y/I | 待：对应版本的机器证明 C |
| R11 工程适配 | 实：Rust、ISC；发布包与论文代码有明显代差 D | 实：Rust、MIT、发布活跃；原生 ID 和编码是耦合点 L | 实：Rust、MIT、格式规范和绑定齐全；复用协议须采用其 change 语义 A | 实：Rust、MIT、Yjs 互操作；保留其删除语义成本高 Y | 实：Rust、MIT、API 窄；宿主承担较多职责 C |

**版本和来源**。D 为 `diamond-types 1.0.0`，发布于 2022-08-25，上游明确说明 crates.io 包的 API 和性能落后于仓库。L 为 `loro 1.17.1`，2026-10-22。A 为 Rust `automerge 0.12.0`，2026-09-16，JS 的 2.x/3.x 是另一套版本号。Y 为 `yrs 0.28.1`，2026-11-04。C 为 `cola 0.5.1`。[D 发布包](https://docs.rs/crate/diamond-types/latest) · [D 上游说明](https://github.com/josephg/diamond-types) · [L 版本表](https://docs.rs/crate/loro/latest) · [A 版本表](https://docs.rs/crate/automerge/latest) · [Y 版本表](https://docs.rs/crate/yrs/latest) · [C 清单](https://github.com/noib3/cola/blob/main/Cargo.toml)

### 算法

下表用稀疏矩阵表达。中列列出该算法直接提供或支持的 R 格，右列给出影响选型的限制。其余 R 格超出该来源定义的对象。各行的引文覆盖该行判断。

| 候选 | 直接覆盖的格 | 影响选型的限制 |
|---|---|---|
| RGA / Causal Trees | R1 插入身份与因果引用，R2 文本顺序，R4 合并操作集，R7 去中心化，R10 RGA 已有 Isabelle 证明 | 实：RGA 能保持正向插入，反向插入有交错反例。插入树记录文本的来源关系，R3 文件夹移动另需算法。因果树也提供过按作者、版本寻址的设计。[Causal Trees](https://ceur-ws.org/Vol-823/dah2011_paper_3.pdf) · [RGA 验证 §6](https://www.cl.cam.ac.uk/~arb33/papers/GomesEtAl-VerifyingSEC-OOPSLA2017.pdf) · [F 表 1](https://arxiv.org/pdf/2305.00583) |
| YATA / Yjs | R2 左右 origin 和并发插入排序，R7 状态向量同步，R9 连续项合并，R10 有 Lean 序列模型 | 实：论文表 1 有多副本反向交错例。Yjs 对删除仅记录哪些元素已删，R1 的删除者无法从标准最终状态恢复。[YATA，DOI 10.1145/2957276.2957310](https://dl.eusset.eu/items/b52fa5b8-306d-4727-9769-4057262152a7/full) · [Yjs 内部表示](https://github.com/yjs/yjs/blob/main/INTERNALS.md) · [Lean-Yjs 定理](https://raw.githubusercontent.com/iasakura/lean-yjs/main/TECHNICAL.md) |
| Fugue / FugueMax〔F〕 | R1 稳定元素身份，R2 强列表及非交错，R4 因果闭合集合可合并，R7 因果交付，R9 有实测，R10 有定理及 Lean 模型 | 实：FugueMax 的定理最强；论文优化跑分对应 Fugue，两者有区别。R5 撤销和 R6 去掉仍参与排序的节点需要附加语义。[论文 §§4–6、定理 9](https://arxiv.org/pdf/2305.00583) · [作者实现](https://github.com/mweidner037/fugue) · [Sal 合同](https://github.com/fplaunchpad/sal/blob/main/public-contracts.json) |
| Eg-walker〔E〕 | R1 原始位置事件和父版本，R2 并发回放，R4 任意分支 DAG，R7 可对称复制，R8 易接位置 diff，R9 低稳态内存，R10 强列表纸证 | 实：同位置次序由嵌入的序列算法决定。当前图中的 critical version 可能被迟到事件打破，故单凭它无法满足 R6。[论文 §§2.3、3.3、3.5、4，附录 C](https://arxiv.org/pdf/2409.14252) |
| Logoot / LSEQ / ESBT | R2 稠密有序 ID，R7 可分布式分配，R6 基本序列可省文本墓碑，R9 优化标识长度 | 实：Logoot/LSEQ 在同位置连续输入中有逐字符交错反例。2026 年 ESBT 在最多 50 站点、10 万操作上对比了这两者；**待**：FugueMax 级非交错、持久选择撤销及 Rust 产品实现。[Logoot](https://doi.org/10.1109/ICDCS.2009.75) · [LSEQ，§§2–4](https://www.desmontils.net/Documents/NMMD13a.pdf) · [F 表 1](https://arxiv.org/pdf/2305.00583) · [ESBT，arXiv:2607.28101，§§6–8](https://arxiv.org/abs/2607.28101) |
| OT | R1 可保存带上下文的位置操作，R2 实时文本，R5 有协同撤销变体，R7 有去中心化算法，R8 易接编辑器位置 | 实：P2P 本身没有排除 OT。淘汰经典 OT 作为主线的依据是长分支变换成本、具体算法的交错反例，以及树、审阅和压缩仍需另做。Jupiter 和支持异步分支的 TTF 应分别比较。[去中心化 OT 原始研究](https://www.cs.cityu.edu.hk/~jia/research/reduce98.pdf) · [E §4.2–4.3](https://arxiv.org/pdf/2409.14252) · [F 表 1](https://arxiv.org/pdf/2305.00583) |
| Movable-tree〔T〕 | R3 并发移动、唯一父、无环，R4 确定性合并，R6 有条件截断移动日志，R10 Isabelle/HOL | 实：定理允许森林。仓库还须定义根、回收站、同名文件和内容可恢复性。论文的移动元数据可携带名称。[论文 §§3.1、3.7、4](https://martin.kleppmann.com/papers/move-op.pdf) |
| Peritext | R2 上方的区间标注，R4 评论或审阅跨度，R10 标注收敛和意图实例 | 推：借用稳定端点及边界扩张规则给评论定位。Markdown 标记继续作为普通字符编辑。R6 应明确被删端点如何迁移或保持可定位。[Peritext，DOI 10.1145/3555644](https://martin.kleppmann.com/2022/11/08/peritext-rich-text-crdt.html) |
| Pure op-based CRDT | R1 原始操作、偏序日志，R6 因果稳定与按类型化简，R7 带稳定通知的因果广播 | 实：PO-Log 可以丢弃对该数据类型已冗余的操作。哪些内容对字符归属、撤销和审阅冗余，需要重新定义。[Baquero 等，定义 4.1、5.1 及 §§6–8](https://arxiv.org/pdf/1710.04469) |
| Byzantine-tolerant CRDT〔B〕 | R1 内容寻址操作，R7 哈希 DAG 对账、以因果前件确定有效性 | 实：签名无法阻止同一密钥制造同号异文。诚实节点最终互通是传播条件，恶意节点可拒绝提供数据。2022 论文没有给任意 CRDT 自动附上 BFT 证明。[Kleppmann，§§2.3、3.2–3.4](https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf) |

## 3. 三个最值得投入的方案

### 3.1 FugueMax 的语义，Eg-walker 的回放，diamond-types 的工程实现

**实。** Eg-walker 的事件由唯一 ID、父 frontier 和操作组成。`Delete(12)` 的 `12` 指作者所见父版本中的字符；收件人的当前位置即使也叫 `12`，可能是另一个字符。回放器在作者版本识别目标，再得到对当前投影的编辑。历史少并发时可直接应用位置操作，并把临时合并结构释放。附录 C 的引理 C.8 处理回放顺序，定理 C.10 给出 strong list specification。附录明确把最大非交错的证明留给同位置排序算法。[E §§2.2–3.6、附录 C](https://arxiv.org/pdf/2409.14252)

**实。** FugueMax 定理 9 给出了这里缺少的性质。它约束从同一位置各自连续写入的内容怎样排列，也处理反向插入。它精确定义了多方依赖迫使某些字符分开的例外。两名代理各自写一段话，应当保住两段各自的内部顺序；两名代理各自重写同一句话，结果是否表达了正确意思，仍属审阅判断。[F 定义 6、图 6–8、定理 9](https://arxiv.org/pdf/2305.00583)

**推。** 把 FugueMax 的直接解释器作为规范。运行时可按连续字符压成 run，并复用 diamond-types 的事件图遍历、按区间编码和顺序快路。每项优化必须在相同事件 ID 下与参考解释器给出相同的**字符、顺序、身份和来源**。若固定源码无法替换同位置排序，先使用自有 Rust 解释器和 run 优化。保持这条退路比围绕旧 crate 的私有编号设计永久账本便宜。[D `OpLog`](https://docs.rs/diamond-types/latest/diamond_types/list/struct.OpLog.html) · [D 论文工件](https://zenodo.org/records/13823409)

### 3.2 Loro 是最强的整库备选

**实。** Loro 已有 `OpLog`/`DocState` 分离、版本向量与 frontiers、`forkAt`、movable tree、`diff`/`applyDiff`、浅快照。其文本状态保存存活字符的 ID，Rust 有 `get_editor_at_unicode_pos`。对本项目最有价值的是，文本归属、树移动和历史视图可以在同一版本上试验。它采用了 Eg-walker 的思想，同时保留更多当前状态元数据，并以 Fugue 为文本排序基础。[OpLog 与 DocState](https://loro.dev/docs/concepts/oplog_docstate) · [Loro 1.0 设计](https://loro.dev/blog/v1.0) · [Rust 文本 API](https://docs.rs/loro/latest/loro/struct.LoroText.html) · [树算法](https://loro.dev/docs/tutorial/tree)

**实。** 三个接口边界决定能否整库采用。`UndoManager` 同时只跟踪一个 peer，切换 peer 会清栈。浅快照截点以前分出的更新有同步限制。普通快照还会排除已经收到、正在等待因果前件的更新，崩溃恢复必须保留这些输入。另一个容易遗漏的细节是，`origin` 属于本地事件元数据，不能作为远端作者凭证。[Undo](https://loro.dev/docs/advanced/undo) · [浅快照](https://www.loro.dev/docs/concepts/shallow_snapshots) · [待处理更新持久化](https://loro.dev/docs/tutorial/persistence) · [提交与 diff API](https://loro.dev/docs/api/js)

**推。** Loro 的 `diff`/`applyDiff` 很适合演示审阅。落地前必须验证：部分采纳后，在另一台设备上能否区分原作者、采纳者和重新生成的字符；同一来源以后全量合并时会不会重复。还必须验证同一 `(peer,counter)` 对应不同签名内容时，接收顺序不会改变最终投影。给 Loro update 加一层签名只能发现问题的一部分。[Loro PeerID 约束](https://loro.dev/docs/concepts/peerid_management) · [B §2.3](https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf)

### 3.3 Automerge 3.x 是复制协议和持久化的最佳参照

**实。** Automerge change 以 SHA-256 寻址，有因果依赖、actor 和操作。Rust 0.12.0 新增跨 actor 的 `Author`，同一作者可关联多个写入实例，和“一个代理、多次会话”很接近。同步按文档在两个对等端之间进行，使用 heads、`have`、`need` 和 Bloom 摘要，已发布协议要求两端之间有可靠有序流。`automerge-repo` 则提供文档句柄、网络适配和存储管理，两层值得分别借鉴。[二进制格式](https://automerge.org/automerge-binary-format-spec/) · [Rust 0.12 变更](https://github.com/automerge/automerge/blob/main/rust/CHANGELOG.md) · [同步 API](https://docs.rs/automerge/0.12.0/automerge/sync/) · [Repo DocHandles](https://automerge.org/docs/reference/repositories/dochandles/)

**实。** 3.x 将列压缩表示带入运行时。官方单次粘贴《白鲸》的例子从 2.x 的约 700 MB 降到 3.x 的约 1.3 MB，足以推翻“Automerge 必然内存太大”的旧判断。仍有三个选型障碍：序列合并文档明示逆向插入例外；Repo compaction 合并快照和增量块，保留逻辑历史；2026 年 11 月公布的 author masking 当时在 `main`，只改变本地可见性。它有审阅价值，R5 仍需要可复制的撤销操作。[3.0 发布说明](https://automerge.org/blog/automerge-3/) · [合并规则](https://automerge.org/docs/reference/under-the-hood/merge-rules/) · [Repo 存储](https://automerge.org/docs/reference/under-the-hood/storage/) · [2026 年 11 月进展](https://automerge.org/blog/2026-november/)

### R9 的数量级

| 作者实测 | 输入与测量口径 | 结果 |
|---|---|---|
| Eg-walker，C2 | 双人并发轨迹，重复至约 60.8 万个字符事件，最终文本 516.3 kB | 全量合并 82.6 ms，缓存状态加载 0.11 ms，稳态堆约 1 MiB，全量回放峰值 **79.5 MiB**。事件图约 1.2 MiB，附末态缓存约 1.8 MiB。[E 表 1、图 8、10、11](https://arxiv.org/pdf/2409.14252) |
| Eg-walker，A2 | 从 Git 的 Makefile 历史重建的长分支轨迹，约 69.8 万事件 | 全量合并 23.5 ms，同论文的 TTF OT 为 61.1 分钟。Eg-walker 稳态 432 KiB、峰值 8 MiB。该论文比较的 Automerge 是 Rust **0.5.9**、Yjs 是 **13.6.10**。[E §§4.1–4.5](https://arxiv.org/pdf/2409.14252) |
| Fugue，约 26 万次按键 | 单副本顺序回放，最终 104,852 字符；作者的优化实现 | 堆增量 2.4 MB，约 **23 B/最终字符**，约 9.4 万 ops/s，落盘 168 kB。同表的直接版 FugueMax 为 71.9 MB、约 1.6 万 ops/s。两组数来自不同实现，直接移植伪代码的成本可见一斑。[F §6、表 2–3](https://arxiv.org/pdf/2305.00583) |
| Loro 1.0 | 官方对有数百万操作的文档测加载 | 作者报告普通格式由 16 ms 降至 1 ms，浅快照为 0.37 ms。该数字未涵盖签名验证、redb 读取和归属索引。[Loro 1.0 基准说明](https://loro.dev/blog/v1.0) |

**推。** 服务器应以**并发合并峰值**安排内存。仓库常驻目录、文档头和小索引；正文、历史分段、归属 run 按文档加载。活跃文档用有上限的缓存，长分支合并按预计字节数排队。上表中的堆、RSS、冷盘延迟和 WASM 包体是不同指标，目前缺少五库在相同原生及移动端配置下的对照值。

## 4. R6：怎样在离线 P2P 下压缩历史

### 已知条件

**实。** 设 \(e\prec m\) 表示事件 \(e\) 因果先于 \(m\)。Baquero 等人的定义是：事件 \(e\) 在副本 \(i\) 处稳定，当且仅当此后在 \(i\) 交付的每条消息 \(m\) 都满足 \(e\prec m\)。所有设备都收到过 \(e\)，仍可能有某台设备在收到它**以前**发出的并发编辑滞留网络。固定成员、诚实单调写入和因果交付下，从每个写入副本交付一条严格因果晚于 \(e\) 的消息，是保守判据。按分量取最小值的向量汇总依赖这些假设。[Pure op-based，定义 5.1、§5.2](https://arxiv.org/pdf/1710.04469)

**实。** Eg-walker 的 critical version 只针对已知事件图；Loro 的浅快照要求后续输入立足于可同步的边界；Automerge 的存储压实保留原 change。三者解决不同层次的问题。Attiya 等人的定理 8 还表明，在至少三个副本、满足其 push-based 模型和弱列表规格时，最坏情况下元数据随删除数需要线性增长。因此，“任意旧分支永久无损接入，同时元数据只依赖当前明文”不能当作免费的设计前提。[E §3.5](https://arxiv.org/pdf/2409.14252) · [Loro 同步限制](https://www.loro.dev/docs/concepts/shallow_snapshots) · [Automerge 存储](https://automerge.org/docs/reference/under-the-hood/storage/) · [Attiya 等，§§5–6](https://software.imdea.org/papers/2021-attiya-tcs.pdf)

### 建议采用的协议

以下是**推／待证**的项目设计。

1. **永久锚点保存可重建的对象。** 一个命名锚点绑定不可变仓库版本、目录树和各文档 heads。保存独立快照，或保存可从永久父锚点重放的净变化。净变化需编码字符 ID、来源、树节点 UUID 和必要的排序锚，而不仅是两份 Markdown 的行差异。分叉分别沿各自的祖先处理。若锚点恰好位于插入和删除之间，它引用的文本仍须保留。
2. **按写入成员和 epoch 封口。** 在候选 frontier \(F\) 处，登记的写入设备先持久化并交换在途操作、未发送队列和可继续编辑的分支，再签署屏障。屏障声明它接受 \(F\)，且此后的普通写入都在该边界之上。接收方核实签名、前件闭包及队列覆盖。只读镜像无需阻塞。设备离线又保有旧写权时，继续归档，暂停不可逆回收。动态成员协议可以改善加入流程，其崩溃、交付及诚实性假设仍需保留。[动态成员与稳定性研究，§§3–4](https://soft.vub.ac.be/Publications/2019/vub-soft-tr-19-22-bauwens.pdf)
3. **租约到期触发成员变更。** 建议由仓库所有者密钥签发只有一个后继的 epoch 清单，列出认可的旧头和新根。普通编辑、LAN 直连及差量交换均可在没有常驻服务器时进行；所有者缺席时，旧 epoch 可继续编辑，不能强制淘汰设备。看到同一 epoch 的冲突继任证书时，保留证据并暂停截断。按本地时钟超时、信任未核对的 ACK，均不足以证明安全。
4. **先回收载荷，再判断能否回收身份。** 插入和删除都在封口内以后，还要检查永久锚点、开放提案、撤销窗口、评论和游标。没有读取者的已删文本可从热层移除，仍参与后续排序或定位的 ID、左右关系或等价索引应保留。存活字符的 `(原始 change，批内偏移，原作者)` 按连续区间压缩。先写快照、索引、签名清单并校验重载，再原子切换根，仅回收已覆盖的段。**若 R5 要求无限期恢复被删原文，该原文也是保留根。**
5. **归队设备先保住本地工作。** 无未推送编辑的设备直接验证并安装新根。有本地编辑且存在冷归档时，在隔离分支补齐原 DAG，精确回放后提交提案。只有本机旧基线 \(B\)、本机末态 \(O\) 和新锚点 \(N\) 时，以 `B→O` 提取编辑，在 \(N\) 上生成有来源链接的新提案，重叠或歧义处交给审阅。缺 \(B\) 时保留完整本机版本供比对。旧签名和新签名分别保留，界面区分“原操作已验证”和“根据快照重建”。
6. **把物理删除作为单独的保留政策。** 默认档案仍能逐笔重放，热库只保留锚点、净变化与近期原件。若部署选择彻底删除中段载荷，则追加签名压缩记录，保存输入承诺、输出根、规则版本和归属映射；新加入设备需要信任已授权快照或取得独立验证。哈希能验证后来取得的原件，不能还原已销毁的内容，也不能迫使长期离线设备删除它的副本。[B §§3.2–3.4](https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf)

**待证的验收条件。** 设 \(K(H)\) 是历史 \(H\) 的压缩表示，`Obs` 包括正文、树、存活字符归属、承诺支持的历史查询和撤销结果。对每个合法封口 \(H\) 和每个新 epoch 允许的未来编辑序列 \(Q\)，需要证明

\[
\operatorname{Obs}(\operatorname{run}(H,Q))
=
\operatorname{Obs}(\operatorname{run}(K(H),\tau_H(Q))).
\]

这里 \(\tau_H\) 是保留 ID 或显式翻译锚点的映射。等式还须覆盖**用户在两边看到相同状态后继续生成新操作**的情形。只比较压缩前后一刻的 Markdown，会漏掉“下一次插入顺序不同”及“下一次撤销找错字符”两类错误。被排除在新 epoch 外的旧编辑走归队提案协议，另验原件保存和归属。

## 5. 哪些采用，哪些自研

| 边界 | 决定 |
|---|---|
| 存储与基础库 | **采用。** 现有 core 已声明 `redb`、`ropey`、`similar`、`dissimilar`、`ed25519-dalek`、`sha2`。可支撑第一轮原型。签名、哈希、rope 和基础 diff 均无需重写。[当前 core 依赖](/Users/develata/gitclone/Deve-Notebook/crates/core/Cargo.toml:20) · [Ed25519，RFC 8032 §5.1](https://www.rfc-editor.org/rfc/rfc8032.html) |
| 文本和树 | **采用发表的规则，自有 Rust 表示。** 文本先实现 FugueMax 参考语义，Eg-walker 遍历和 run 编码按差分结果复用。树移植 `Move(time,parent,meta,child)` 的确定性规则，重放时使会成环的移动无效。创建分配 UUID，删除移入回收站，同名路径用稳定 UUID 派生可恢复别名。树和正文分开保存，删除目录与并发编辑正文可以同时留存。[F §§4–5](https://arxiv.org/pdf/2305.00583) · [T §§3–4](https://martin.kleppmann.com/papers/move-op.pdf) |
| 账本与复制 | **自研格式和校验，借鉴 Automerge 对账。** 签名批次含 repo、文档或树 UUID、epoch、作者和设备、因果父哈希、编辑基线、有序原始操作、事务组。事件身份取规范化批次的哈希加批内偏移；存储重新分块保留该身份。人、命名代理、插件、外部编辑入口有独立授权关系。位置单位固定为 Unicode scalar；边界层显式换算 UTF-8/UTF-16。对端交换 heads 和摘要，Bloom 假阳性靠精确 `need(hash)` 补齐。授权、引用和位置合法性按签名因果上下文判定，同号异文按不同内容寻址并一致处理。服务端和 LAN 节点共用这套协议。[B §§2–3](https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf) · [Kleppmann–Howard，反熵算法](https://arxiv.org/pdf/2012.00472) |
| 分支、审阅、部分合并 | **自研。** 命名分支指向一组已采纳的 heads，提案采用独立稳定 ID。全量批准可并入源、目标两边的因果闭包。部分批准仅在依赖闭合时复用原操作；其他情况对目标基线生成新操作，保存逐段来源、原作者、批准者、审核的两边 heads。审阅记录可以引用未批准内容，该引用不会把内容纳入主分支。维护采纳回执，此后整合剩余提案按原始元素去重；目标已变化时重算审阅差异。Jujutsu 的稳定 change ID 与仓库操作日志、Pijul 的显式 patch 依赖都值得采用在这一层。[Jujutsu 操作日志](https://docs.jj-vcs.dev/latest/operation-log/) · [change ID 与 commit ID](https://docs.jj-vcs.dev/v0.46.0/faq/) · [Pijul patch 依赖](https://pijul.org/manual/theory.html) · [Patchwork 写作分支实验](https://www.inkandswitch.com/patchwork/notebook/2024-version-control/06/) |
| 分作者撤销 | **自研持久语义。** 对指定作者的事务组追加签名撤销或重做事件，目标由稳定 ID 确定。同一字符被甲乙同时删除，撤销甲的删除后仍应隐藏；撤销甲插入的段落时，乙写在段中的字符保留自身身份和相对顺序。重新显示原字符要保留原作者，撤销者另记。对树移动重新计算受影响移动的有效性。Zed 的按操作 ID 记录撤销状态值得借鉴，Eg-walker 内部的 `retreat` 只服务于遍历。2024 年 undo 论文证明和讨论的具体对象是多值寄存器。[Zed 的 Undo and redo](https://zed.dev/blog/crdts) · [Stewen–Kleppmann，2024](https://arxiv.org/abs/2404.11308) |
| 外部文件保存 | **采用 diff，自研投影基线和写入门。** 为每次落盘保留 `(doc UUID, frontier, 明文哈希, 可取回的基线)`。收到编辑器保存时先对基线做行级定位，再对变化区做字符级 diff；在该 frontier 发出外部编辑提案。与当前账本三方比较，独立修改可合并，同区重写、重复段落或不明确的删除/重命名进入审阅。文件从 `甲\n甲\n` 变为 `甲\n`，仅凭末态无法认定删的是哪位作者的那一行。外部入口签名只证明观察到该次保存。写回用基线校验及自身投影标识抑制回声。[Git 三方文件合并](https://git-scm.com/docs/git-merge-file.html) · [Automerge 的整串 diff 限制](https://automerge.org/docs/reference/documents/text/) |

**实。** 文件型产品也反映了 R8 的边界。Obsidian Sync 对 Markdown 使用 diff-match-patch，官方列出可能重复文本，并提供保留冲突文件的模式。Logseq 文件图的 Smart Merge 在块级处理大纲；其 DB 图 RTC 是另一种存储模型。2026-11-02 的 Braid Merge Types 草案列出 `braidfs`，可用于比较真实文件夹接入方式。Zed 的稳定锚点和多人撤销值得参考，其协作会话初始分配 replica ID 的做法仍需替换为适合长期离线仓库的身份机制。[Obsidian Sync](https://obsidian.md/help/Obsidian%2BSync/Troubleshoot%2BObsidian%2BSync) · [Logseq Smart Merge](https://blog.logseq.com/logseq-0-9-14-better-sidebars-and-smart-merge-for-sync/) · [Logseq DB RTC](https://github.com/logseq/docs/blob/master/db-version.md#sync) · [Braid 草案 §6](https://datatracker.ietf.org/doc/html/draft-toomim-httpbis-braid-merge-types-00) · [Zed 协作模型](https://zed.dev/blog/crdts)

**推，工作量。** 假设两名熟悉 Rust 和分布式系统的工程师，有一名能审阅 Lean 规格的人参与，范围为核心、测试工具和协议，不含完整 UI、旧数据迁移和移动端发布。

| 工作包 | 人周估算 |
|---|---:|
| 参考解释器、反例集、五库中前三名的可运行对照 | 3–5 |
| 签名账本、分段存储、逐文档加载、对称同步与恢复 | 6–10 |
| 优化文本物化、移动树、持久撤销与归属 | 8–14 |
| 分支审阅、部分采纳、外部保存及重放 | 6–10 |
| 压缩、epoch、离线归队、崩溃和资源验收 | 7–13 |
| **工程合计** | **30–52 人周** |
| Lean 参考语义与一项受限压缩定理，另计 | **8–16 人周** |

估算中最大的变数是**含撤销的文本物化与压缩精化**。把永久格式绑定于库内更新，可以缩短演示时间；一旦要改字符身份、补删除者、迁移历史签名，节省的时间可能抵不过格式迁移成本。

## 6. 形式化工作与选型实验

**实。** 可直接利用的证明比旧综述多。Gomes 等已用 Isabelle/HOL 验证 RGA 的网络模型与收敛；movable-tree 有 `apply_ops_unique_parent`、`apply_ops_acyclic`、`apply_ops_commutes`。2026 年 Sal 的公开合同要求，在受其 issuance 约束的执行上，存在**同一条操作线性化**同时见证列表规格和最大非交错。项目将 FugueMax 的数据类型状态回收列为后续工作。Lean-Yjs 则公开了在因果交付、合法操作和两边解释均成功的前提下，已交付操作集合相同推出状态相同的定理。Coq/Aneris 另有状态型 CRDT 的模块化验证可参考。[Isabelle RGA 与网络模型](https://www.cl.cam.ac.uk/~arb33/papers/GomesEtAl-VerifyingSEC-OOPSLA2017.pdf) · [Isabelle OpSets](https://isa-afp.org/entries/OpSets.html) · [树的三个定理](https://martin.kleppmann.com/papers/move-op.pdf) · [Sal 论文](https://arxiv.org/abs/2603.27202) · [Sal 的 FugueMax 合同与 GC 边界](https://github.com/fplaunchpad/sal) · [Lean-Yjs 定理前件](https://raw.githubusercontent.com/iasakura/lean-yjs/main/TECHNICAL.md) · [Coq/Aneris](https://cpv.au.dk/pdfs/2023-ecoop-crdt.pdf)

**推。** Lean 4 先定义有限、无环、父闭合的事件集 \(G\)，frontier 是其中的极大元，字符身份由原始事件确定。对任意相同的合法 \(G\) 和任意两种合法交付顺序，证明输出的有序 `(字符 ID, 字值, 作者)` 和树一致。再把公平重传、诚实节点最终连通作为独立的传播假设。最后证明第 4 节的压缩模拟关系，并从参考解释器到 Rust run 分裂、缓存和回放实现做精化。**整个组合方案的数学状态为 `plausible_but_unaccepted`，证明债务为 `serious`**。现有证书没有覆盖项目的撤销、部分采纳、epoch 和优化 Rust 实现。

| 要解决的问题 | 小实验与裁决条件 |
|---|---|
| **选定内核能否保持作者意图？** | 用论文表 1、图 6–8，加入正向打字、反向插行、三方交叉移动光标、代理整段替换、emoji/组合字符。枚举小历史的所有合法交付顺序，逐字符比较 ID 和来源。FugueMax 规范与优化器出现一次差异即保留反例；Loro 在产品要求的用例全部一致才进入替代评估。[F 的测试与原型](https://github.com/mweidner037/fugue) |
| **部分采纳和撤销能否组合？** | 代理写两段，只采纳第二段；人类再修其中一字；随后全量合并原提案、重发审批、从第二台设备撤销代理事务。要求已采纳内容只出现一次、人类修改仍在、原作与审批归属可辨。目录测试并发 `A→B`、`B→A`，以及删父目录时另一设备编辑子文档。 |
| **离线压缩是否真的正确？** | 三个写入设备，一台在旧锚上保有未发送编辑，另一台已收到子事件却缺父事件。在封口、持久化、删段各阶段模拟崩溃。完整档与压缩档执行相同后续操作，对比正文、树、归属、锚点和撤销。分别验收“精确归队”及“快照重建提案”，要求没有静默丢稿。 |
| **签名后能否一致处理坏数据？** | 输入同一密钥、同一计数的两份不同内容，以及缺父、重复、乱序、跨仓库重放和 Bloom 假阳性。诚实节点以相反顺序接收后，必须得到相同已接纳集合；未取到的依赖可重启后继续补齐。[B 的同号反例](https://martin.kleppmann.com/papers/bft-crdt-papoc22.pdf) |
| **768 MB 能承载多少实际协作？** | 用同一台限制为 768 MB 的机器跑 E 的 S1–S3、C1–C2、A1–A2，再加 1 万冷文档、8 个热文档、4 人与 8 代理的成段改写。分别报空服、每热文档增量、B/存活字符、每百万事件磁盘增长、冷加载 p95、合并峰值、签名后 ops/s、原生移动端与压缩 WASM 字节数。建议初始门槛为整服务峰值 ≤600 MB、局部按键物化 p95 ≤16 ms；它们是拟议预算。[可复现轨迹与工件](https://zenodo.org/records/13823409) |

**最先需要所有者决定的两项**是：永久原件能否进入冷归档，以及命名锚点永久支持“查看和据此提出新分支”，还是还要支持“任何旧副本携原始操作无损接入”。前一种可采用上述 epoch 协议；后一种必须长期保有足够的原始历史、身份关系或能提供它们的归档节点。这个决定对磁盘增长、撤销能力和离线体验的影响，大于选 Loro 还是 diamond-types。

## 7. 一手来源索引

- **并发文本。** Eg-walker 的有效事件图定义 C.1、定理 C.10和图 8–12；Fugue 的表 1、定理 9 和表 2–3；Attiya 等的列表规格与空间下界。[Eg-walker，EuroSys 2025，DOI 10.1145/3689031.3696076](https://doi.org/10.1145/3689031.3696076) · [Fugue，TPDS 2025，DOI 10.1109/TPDS.2025.3611880](https://doi.org/10.1109/TPDS.2025.3611880) · [Attiya 等，TCS 2021](https://software.imdea.org/papers/2021-attiya-tcs.pdf)
- **树、稳定性与拜占庭复制。** 树的形式化在 §4，因果稳定在定义 5.1，恶意同号与确定性验证在 PaPoC 2022 §§2–3。[Movable tree，DOI 10.1109/TPDS.2021.3118603](https://doi.org/10.1109/TPDS.2021.3118603) · [Pure op-based，arXiv:1710.04469](https://arxiv.org/abs/1710.04469) · [BFT CRDT，DOI 10.1145/3517209.3524042](https://doi.org/10.1145/3517209.3524042) · [Byzantine Eventual Consistency，arXiv:2012.00472](https://arxiv.org/abs/2012.00472)
- **可核查实现。** D 查论文归档与发布库的差别，L 查 fork、undo、shallow 和归属，A 查格式与 sync，Y 查删除与 GC，C 查宿主缓冲职责。[diamond-types](https://github.com/josephg/diamond-types) · [Loro](https://github.com/loro-dev/loro) · [Automerge](https://github.com/automerge/automerge) · [yrs](https://docs.rs/yrs/latest/yrs/) · [cola](https://docs.rs/cola/latest/cola/)
- **证明与近期工作。** Sal 的论文描述验证框架，代码库的公开合同给出 FugueMax 的具体命题；Lean-Yjs 给出序列集成的精确前件。2026 年 ESBT 和 Braid 分别提供稠密 ID 与文件接入的对照。[Sal 论文](https://arxiv.org/abs/2603.27202) · [Sal 合同](https://github.com/fplaunchpad/sal/blob/main/public-contracts.json) · [Lean-Yjs](https://github.com/iasakura/lean-yjs) · [ESBT](https://arxiv.org/abs/2607.28101) · [Braid Merge Types §6](https://datatracker.ietf.org/doc/html/draft-toomim-httpbis-braid-merge-types-00)