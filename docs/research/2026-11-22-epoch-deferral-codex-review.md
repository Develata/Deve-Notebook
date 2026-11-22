# Deferring epochs out of Op v1 — GPT-6.2 assessment (2026-11-22)

- **Question.** Claude asked the B4 reviewer whether Op v1 could be frozen without the epoch protocol. The five-part proposal, as sent:
  1. `Barrier`, `EpochManifest` and `ArchiveReceipt` are reserved and invalid under rules v1.
  2. Rules v1 has no hot-layer reclaim.
  3. The undo horizon is empty in v1.
  4. Spike 3 and the compaction protocol move to a later rules version.
  5. `Anchor` stays in v1.
- **Run.** `codex exec -m gpt-6.2-astra`, `model_reasoning_effort=xhigh`, `-s read-only`, `--search`, exit 0, about 6 min, at commit `9282c1336`.
- **Verdict.** Unsound as written, for two independent reasons:
  - **Governance.** ADR 0017 (Accepted) freezes the format "only after the Phase 1b gates pass: spikes 1–3", and F12 lists the epoch kinds in v1.
  - **Technical.** There is no cross-version admission rule. A control op labelled v1 could see a v2 manifest through `auth_deps`.
- **Narrow positive conclusion.** Suppose the signed originals are kept and the identity, causality, authorization and provenance semantics already in F4–F12, D30 and undo r4 are fixed. Then no v1 op needs an epoch, barrier, horizon or Lamport field for a later rules version to compact v1 histories correctly.
- **Must-have-now items.** They are mostly already in place. The new ones are:
  - a version-monotonic dependency rule: no dependency may carry a rules version higher than the op;
  - unknown-version handling: stop admitting and materializing anything above it;
  - `AdoptionReceipt` field contents with examples;
  - a product statement that a phase without seals has no bound on stolen-key concurrent writes.
- **Claude's check.** The governance point is correct: ADR 0017, line 23. The cross-version counterexample (`r₁`) is correct. Deferral therefore needs the owner to amend ADR 0017 and the roadmap's Phase 1b gate.

## Assessment, verbatim

**BLOCKER｜裁决为 unsound。按提交 `9282c1336` 的现行契约，不能按此提案冻结 Op v1。** 有两个独立理由。第一，已接受的 ADR 0017 明定 spike 3 必须在冻结前通过，F12 也把三种 epoch 操作列入 v1。第二，提案第 9 行只证明了**纯 v1 因果历史**的撤销期限为空，却把它写成了所有标记为 v1 的操作都享有的语义。跨版本后，这两个命题有不同的可观察结果。[提案 L7–13](#proposal:7) · [ADR 0017 L23](docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md:23) · [F12](docs/work/1b.md:89) · [undo r4 L45–58](docs/work/1b-undo.md:45)

**技术判断有一个较窄的肯定结论。** 如果完整保留签名原件，并固定下文列出的因果、身份、授权和来源语义，我没有找到要求给**每一笔旧编辑**预埋 epoch 号、屏障号、撤销期限或 Lamport 时间戳的反例。未来的 v2 可以引用原有 v1 `OpId`，从原件建首个切口和索引。这个结论不包含“任意旧客户端都能继续写压缩后的主线”，也不保证一定能腾出空间。比如，每个历史版本都已被永久锚定时，这些视图仍须可读。[F4–F11](docs/work/1b.md:81) · [永久锚点](docs/work/1b-compaction.md:69)

### C．与治理契约的冲突

| 等级与位置 | 原文、失效机制与影响 | 最小处置 |
|---|---|---|
| **BLOCKER** · 提案 L7、L10；ADR 0017 L23；路线图 L39–44、105–108 | ADR 原文是 “**frozen only after the Phase 1b gates pass: spikes 1–3**”。路线图写“**验收门（全部通过才冻结 Op v1）**”，Phase 5b 则要求“**spike 3 的场景在真实同步上重跑**”。把第一次验证移到 v2，会在等价性尚未受检时永久固定旧写入。令压缩函数等于恒等、比较两份完整日志，也没有执行删段、重载和后续编辑这一门。 | B7 保持未通过。无回收原型可以继续，生产封口可以后置。F12 明列 `barrier, epoch manifest and ArchiveReceipt`，D30 明确加入 `ArchiveReceipt`；保留三个永远无效的标签不能交付这项已接受的范围。B7 的 “After it, the format changes only through a new rules version” 约束的是**冻结以后**。[ADR 0017 L23](docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md:23) · [路线图 L39–44](docs/roadmap.md:39) · [Phase 5b](docs/roadmap.md:105) · [B7](docs/work/1b.md:278) · [D29–D30](docs/research/2026-11-18-decision-log.md:41) |
| **BLOCKER** · 提案 L9；架构 §4 L51–59 | 架构写“**Op v1 在 roadmap Phase 1b 通过后冻结**”，又写“**撤销期限由账本从控制 Op 的完整因果过去（含 `auth_deps`）解析一次**”及“**Op 是否有效只由其因果过去决定，不看接收时间**”。据此，纯 v1 历史没有清单，期限自然为空。若允许带 v2 祖先的 v1 控制操作，再仅凭自身版本置空期限，就会产生下节反例。 | 冻结前写清能接纳哪些跨版本因果边、未知版本的处理，以及控制操作使用哪份过去。不能由接收节点当前运行的软件或它最后收到的清单决定。[架构 §4](docs/architecture.md:49) · [r4 E16–E17](docs/work/1b-undo.md:273) |

**ADR 0019 自身没有指定“rules version 1”这个期限。** 它要求 “Named anchors are first-class and are the compaction boundaries”，要求 “Compaction epochs are sealed by the owner key”，并将等价性规定为 “an acceptance gate and a formalization target”。因此，一个暂时只追加、完全保留原件的实现，与它的回收安全条件相容。真正触发回收时，根钥封口、显式写成员和租约、冷档原件、两条归队路径仍然适用。**把这道门明确排在 Op v1 冻结之前的是 ADR 0017。** D26 后置的是可验证快照的状态承诺，ADR 0024 r4 甚至写着 “Op v1 manifests carry no such commitment”；这一条不能用来后置清单本身。[ADR 0019 L13–22](docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md:13) · [架构 §6–7](docs/architecture.md:115) · [D6、D15](docs/research/2026-11-18-decision-log.md:12) · [ADR 0024 L130–132，状态为 Proposed](docs/adr/0024-remote-client-mode.md:130)

### B．一笔 v1 `Revert` 能否触及 v2 已冻结的状态

设 v1 的 `i` 插入 `x`，`u=Undo(intent(i))` 隐藏 `x`，后来有效的 v2 清单 `M` 将 `i` 纳入期限。`Revert` 列名的目标是**控制操作 `u`**，被冻结的是它触及的 **primary op `i`**。假定签名、授权以及本 DAG 的目标可达性均满足。以下三种情况足以区分规则。[r4 L164–189](docs/work/1b-undo.md:164)

| 输入 | 应有裁决 |
|---|---|
| `r₀=Revert([u])` 的完整因果过去全为 v1，接收方在收到 `M` 后才收到 `r₀` | `H(r₀)=∅`，原操作可有效。若它已在切口内，其效果已经计入封存状态。若它在切口外，须另判主线资格；不满足切口下界时，有效原件进入 `late`／隔离归队。接收较晚本身既不能产生 `InvalidRevert`，也不足以判 `late`。热层缺历史证据时可以待验。[r4 L344–350](docs/work/1b-undo.md:344) · [设计表 L12–25](docs/work/1b-compaction-tables.md:12) |
| `r₁=Revert([u])` 自称 v1，但经 `auth_deps → grant → M` 看见清单，本 DAG 的父仍与 `r₀` 相同 | 这就是提案的缺口。若接纳这种版本组合并按 r4 解释，它的全部 reach 已冻结，结果是 `InvalidRevert`。若按标签强制 `H=∅`，它会复显 `x`，违反 D30，且压缩热档可能已经没有 `x` 的值。若采用因果版本单调规则，则应在版本校验处拒绝这笔降版本操作。同一份签名字节必须有唯一裁决。[架构 L53](docs/architecture.md:53) · [r4 E17，尤其 L285](docs/work/1b-undo.md:278) |
| 合法 v2 `Revert([u_old,u_live])` 同时列出全冻和未冻目标 | 对整批目标的 reach 取并集。尚有未冻项便通过形状检查，只改变未冻 primary；权限仍覆盖**全部列名目标**。若旧目标要求 `undo-any`，调用者只有 `undo-own`，整单拒绝。旧压缩表 B6 的逐目标禁止和单一全冻位都会算错。[r4 L168–188](docs/work/1b-undo.md:168) · [旧表 B5–B6](docs/work/1b-compaction-tables.md:86) |

**BLOCKER｜提案 L7–9、L13 缺跨版本接纳规则。** 最小且容易检验的一种修补是，在签名规则中约定每条因果依赖的版本不得高于子操作版本，覆盖本 DAG 父和 `auth_deps`；v2 可以引用 v1。这让“v1 的 `H` 恒空”成为可证明的推论。激活 v2 后，纯旧基线仍可能产生有效并发原件，v2 必须用切口、逐 DAG 下界与回收滞后决定其主线资格。尤其是经本轮屏障覆盖 `F_k` 仍可能看不见 `M_k`，所以不能立即按 `U_k` 释放内容。版本单调是本审查提出的一种修补，仓库目前只冻结了版本字段的方向。[F11–F12](docs/work/1b.md:88) · [回收滞后](docs/work/1b-compaction.md:181) · [已有反例夹具 L373](docs/work/1b-compaction.md:373)

仅懂 v1 的验证器须能区分两种结果。`version=1` 携带禁用标签，在这项提案下是确定无效，升级后也不能复活相同字节。`version=2` 则超出它能验证的规则集。它应报告版本不受支持，停止接纳和物化依赖该操作的历史，只能对已验证的 v1 前缀作答。若把不认识的清单当成空操作再确认其后继，两个节点会对同一历史给出不同正文。远程握手拒绝不兼容写会话可以落实这条边界，但本地回放和 peer 导入也需要同一规则。[架构 L53–59](docs/architecture.md:53) · [ADR 0024 L41–49](docs/adr/0024-remote-client-mode.md:41)

### A．冻结普通 v1 操作时必须固定什么

以下各行区分两种情况：跨版本规则确实缺失；多数普通操作所需的信息已经写在 F 表、D30 或 r4 中，提案引用 F11/F12 时必须一并保留其约束。表中 `BLOCKER` 指**遗漏该项就不能冻结**，不表示当前提交已经丢失数据。

| 等级与位置 | 省略后的具体失败 | v1 最小要求 |
|---|---|---|
| **BLOCKER** · 签名信封、目标与两组父；F4、F8–F11 | 基线 `ab` 上删除 `b`，grant 的祖先另含在开头插入的 `X`。把两组边合并解释位置，会删掉 `a`。反过来只保留文本边，又看不到授权、吊销和未来清单。单凭仓库 head 也推不出文档已越过哪个文本 head。 | 签名及规范哈希绑定版本、`RepoId`、signer、author、目标/DAG、分支、intent、两组依赖与 payload。文档父限同文档，树有明确 DAG 目标，仓库事实可承载跨 DAG 因果。位置沿本 DAG，授权沿完整闭包。规范切口用极大 heads，比较用闭包包含；当前普通 op 父集允许冗余祖先，后续压缩器必须能读。[F4–F11](docs/work/1b.md:81) · [`Xa` 夹具](docs/roadmap.md:32) · [Frontier 实际类型 L6–11、26–29](crates/deve-model/src/frontier.rs:6) |
| **BLOCKER** · 文本 insert/delete、F1–F5 | 两个并发删除都命中同一字符，只撤销一个时字符仍隐藏。只留正文差分，之后即使知道“恢复一个字符”，也不能恢复正确的 ID、作者或另一个有效删除。不可见右邻居还会改变下一次插入位置。 | 固定 Unicode 标量位置、`u32` 偏移、`CharId=(插入 OpId,offset)`、FugueMax 排序及原作者。删除目标在其父版本的 undo-aware 可见序列上固定。原始插入值和签名事件保全后，精确删除范围、树结构和冻结删除计数可在首次压缩时派生。[1a 文本 L25–58](docs/work/1a-semantics.md:25) · [r4 L94–119](docs/work/1b-undo.md:94) |
| **BLOCKER** · 树 move、F6/F7、V4 | `New` 被撤销后，节点可能未放置，后续 `Existing(id)` 仍可合法引用它。若凭当前节点表判断创建，热档会误拒。若从过滤后的树派生高度，两个重命名甚至会交换胜负。 | `New` 哈希后派生节点 ID，创建信封不能反过来要求预填该 ID；`Existing` 及非保留父须有本树 replay past 中的创建事实。顺序为完整树 DAG 上的 `(1+max(parent heights), OpId)`，含控制及被过滤事件。创建索引、边界高度、含跳过 move 的日志以后可重建，无需给旧 move 增加时钟。[F6–F7](docs/work/1b.md:83) · [V4](docs/work/1b-undo.md:191) · [高度反例 L332](docs/work/1b-undo.md:332) |
| **BLOCKER** · `Undo`、`Revert`、V1–V3、U9 | 同一作者同一 intent 的 `i₁`、`i₂`，`u` 只看见 `i₁`。先取消 `u`，封存后再取消那次 `Revert`，只应重新隐藏 `i₁`。事后按 intent 扫描会误藏 `i₂`。把一个控制操作压成一个布尔位，还会丢失混合冻结结果及降权后的授权依据。 | 强制 `(author,16-byte intent)`；`Undo` 在本 DAG 的原 replay past 取覆盖；`Revert` 签入非空、排序、无重复的具体控制 ID。冻结 V3 的递归权限规则。完整原件须足以重建实际覆盖、竞争 `Revert`、作者及 `level(c)`，并得到 U9 的 `(控制, primary)` 有效关系。这些派生集合无需写入每笔旧 op。[r4 定义 L35–78](docs/work/1b-undo.md:35) · [V3](docs/work/1b-undo.md:180) · [U9 与保留义务](docs/work/1b-undo.md:299) |
| **BLOCKER** · grant、revocation、`lease_term` | 同一 signer 为人和 agent 持两项写 grant。只吊销其一，若记录只写“这把钥过期”，未来封口可能漏掉仍有写权的成员。按接收机墙钟判断，又会让同一切口产生不同成员表。 | 根签 grant 明定受权 signer、author 范围、仓库、分支、操作范围、term；登记 grant 承诺请求摘要。以 grant `OpId` 标识代次，吊销或 `lease-expired` 点名具体 grant，写 op 的授权引用须可唯一判定。在切口闭包内，signer 尚有任一活跃写 grant 就仍是成员。B5 所需登记请求和 grant 的规范签名样例仍须交付。[1b 冻结输入 L20–24](docs/work/1b.md:20) · [grant 规则 L77–85](docs/work/1b-compaction.md:77) · [ADR 0024 L77–88](docs/adr/0024-remote-client-mode.md:77) |
| **BLOCKER** · `AdoptionReceipt`、分支与来源 | 人批准完全依赖闭合的提案 `p`，只复用原件，没有新文本 op。若批准只在服务器 ACK 中，“已批准”和“仅看过”具有相同的签名历史。另一个反例是 `p` 在切口内但从未显示于主线，切根后的一笔纯复用回执才首次需要它的原文。 | 回执签名绑定确定的源 op/范围、来源及目标分支、批准者、复用项与新建项的映射，引用可从签名事实验证。复用保持原 ID、作者及原字节。未来保留根须覆盖仍可采纳的内容和归属；切口成员资格本身不能使提案上主线。应给出纯复用和混合采纳两组向量。[架构 L43、111](docs/architecture.md:111) · [ADR 0018 L12–13](docs/adr/0018-agents-as-first-class-actors.md:12) · [冻结输入 L23](docs/work/1b.md:23) |
| **BLOCKER** · 永久 `Anchor`；提案 L11 | 同名锚点可指向不同版本。只按名称或接收方当前 heads 查找，v2 无法确定原永久视图。另一例是封存后才收到的 v1 首次命名，不能因本地已有清单就追溯判它无效。 | v1 锚点有不可变 `OpId`，签入名称、消息、确定 frontier 及信封归属；frontier 须被自己的 `ledger_past` 覆盖。首次回收前，保住所有既有永久锚点的正文、树和名称视图。低于封口的新别名须有原 `AnchorId`、相同 frontier 和因果见证。若这项操作只由 v2 发出，**v1 不必预留 `alias_of` 字段**。[锚点 L69–75](docs/work/1b-compaction.md:69) · [D30](docs/research/2026-11-18-decision-log.md:42) |
| **SHOULD_FIX** · 被盗钥窗口；提案 L8–10 | 无封口的 v1 中，吊销已传播后仍可能收到基于旧父、与吊销因果并发的有效写。此时不存在“下一次 v1 封口”将切口外旧写隔离，撤销会话或墙钟到期也提供不了这个账本保障。 | 如发布无封口阶段，产品说明须明确该阶段没有按封口进度计算的暴露上界。将来含吊销的有效封口只能隔离**尚未纳入切口**的旧授权写入。1b 已将这项产品承诺列为冻结输入。[1b L24](docs/work/1b.md:24) · [B4 L174–179](docs/work/1b-compaction.md:174) · [ADR 0024 L107–115](docs/adr/0024-remote-client-mode.md:107) |

### 哪些内容可以后置

下列判断回答“以后增加是否需要重写 v1 签名”。它们不豁免当前的 B7 门。

- **v2 专用的消息及执行协议。** 屏障轮次、换签与持久下界，所有者在命名锚点签发的清单、前驱与 horizon，归档回执对切口及 `late`／缺父旁路库存的独立承诺、库存换手，都可以引用既有 ID。旧设备没有签过屏障，不能推定它已承诺下界；首封必须等活跃写者升级并签署，或将其相关 grant 显式吊销并纳入切口。旁路库存引用也不应自动变成清单必须纳入主线的因果父。[架构 §6](docs/architecture.md:115) · [B4 工作清单 L32–47](docs/work/1b-compaction.md:32) · [ADR 0024 L92–105](docs/adr/0024-remote-client-mode.md:92)
- **快照表示及物理回收。** 每 DAG 的 `low_X(F)` 可由双边闭包及本 DAG 父关系求出。字符来源区间、树高度、控制权限摘要、永久锚点视图、采纳内容索引，都能从保全的原件构建。快照布局、归档交接、重载校验、原子切根、逐批删段和崩溃恢复可以后做。Eg-walker 论文 §§3.5–3.6 的清理依赖事件图仍可回放；move-op 论文 §3.7 的日志截断则要求未来操作时间戳都越过阈值。两篇论文均未证明本项目带持久撤销、离线写者和采纳的压缩等价性。[Eg-walker 原论文](https://arxiv.org/html/2409.14252v1#S3.SS5) · [move-op 原论文 §3.7](https://martin.kleppmann.com/papers/move-op.pdf#page=7) · [r4 重建基线要求](docs/work/1b-undo.md:141)
- **后续强化与证明。** D26 的可验证快照承诺、v2 锚点别名编码、完整协议模型检查及真实同步重跑，都可后置而保持旧签名不变。现行契约仍要求冻结前做有实际回收的 spike 3，并把等价性保留为形式化目标。[D26](docs/research/2026-11-18-decision-log.md:38) · [ADR 0019 L22](docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md:22) · [1b L52–64](docs/work/1b.md:52)

**NEEDS_VERIFICATION｜证据边界。** 我以 `git show 9282c1336:<path>` 核对了指定文件，bundle 中 12 份 `docs/` 文件及 `AGENTS.md` 均与完整提交 `9282c13369199f6765fec6532b085c368bfcfd89` 逐字节相同。`prior-reviews/` 实有三份报告；另核对了该提交中的 undo r3 复审，并以 r4 正文裁决旧表冲突。在内存中复算了纯旧、经 grant 看见清单、混合冻结目标三种控制案例。未运行签名互操作、完整协议模型检查、归档交接、断电恢复或 768 MB 测试，未证明任意 v1 历史的压缩等价性。该提交的 B3 r4 仍待复审与所有者签核，workspace 也尚无 `deve-ledger` 成员。全程未修改文件。[r4 状态](docs/work/1b-undo.md:3) · [workspace 成员](Cargo.toml:2)
