> 历史记录。现行范围与状态见 [work/2-p6.md](../../work/2-p6.md)。

**建议采用 Q1(c)、Q2(a)、Q3 字面宽度的真实 IPC heavy test、Q4 的混合方案、Q5(c)。** 当前设计最大的风险是续页位置的可信边界、宽版本的重复分配，以及 N2 已实现的计时语义与 H10 验收要求不一致。

已核对 `main` 的 `32854d58ea23361ccdf732451f41aaee828ed698`，工作区干净。以下均为只读审查，没有编辑、构建或运行测试。G19 是经过代码核对的候选构造，尚未执行。

下文用 **〔签署〕** 表示已有决定，**〔实现〕** 表示授权范围内的实现选择，**〔Owner〕** 表示需要改变合同或补充决定。

引用简写如下。P6、W、S1、S2、P4b 分别指 `docs/work/2-p6.md`、`2-p6-wire.md`、`2-s1.md`、`2-s2.md`、`2-p4b.md`，F 指 `docs/acceptance/flows.toml`。C、L、M、P 分别指 `crates/deve-{core,ledger,model,protocol}/src`，A 指 `apps/deve/src`。

---

## Q1　Core 如何接受从 wire 返回的续页位置

**〔实现〕采用 (c)。内部实现 (a) 的借用式分页接口，保留现有 `PageCursor` API 作为进程内适配层。不要增加未经验证的公开恢复构造器。**

### 职责划分

| 层 | 唯一负责的判断 |
|---|---|
| Host | token 编解码、校验和、kind、order、规范化查询指纹、版本指纹、ref 解析、实际 JSON 字节预算 |
| Core | 版本计算、containment、查询范围、行是否属于该结果集、位置是否合法、下一位置 |
| Ledger | 同一个短事务内的历史顺序、依赖关系、记录和视图读取 |

〔签署〕P6:49–53、217–218、254–272，W:1747–1768。

建议 core 的分页入口区分首次读取和 `Continue(&Frontier, TypedPosition)`，在一次 `ReadCut` 内完成判断和取页。续页借用固定版本，返回下一位置。首次读取产生的新版本交给 registry。

**现有 cursor 不能直接公开恢复。** 已核实四处差异。

- `PageCursor` 持有完整版本、查询和位置。`cursor_version` 只检查头是否存在，随后复制版本，`page()` 在有下一页时再复制一次。`identity_grants` 还复制 governance heads。C/read.rs:143–179、280–312、671–715。
- 现有树和 Repository 列表保存最后发送的键，wire 保存下一项。W:1756–1768，C/read.rs:397–425、915–942。
- History 恢复时直接访问提交的位置，缺少目标文档和真实高度验证。`slice_history` 对 `Revert` 使用 `targets.len() - offset`。C/read.rs:581–626、883–909。
- Alias cursor 只支持行号，现有实现还会收集整张表。wire 支持名字内部的 scalar offset。C/read.rs:721–754，W:1042–1057。

〔实现〕N7 应验证**该 listing 确实能够产生这个位置**。包括真实 `(height, OpId)`、DAG、分支、筛选条件、切片字段、元素或 scalar offset，以及第一处歧义的候选 ID。行首统一为 `(field=0, offset=0)`，字段结束必须前进到规范的下一位置。

可利用 `ReadCut::visit_history` 在同一个 cut 内核对实际历史键。不要把未验证的客户端 ID 传给 `require_history`，后者把缺失视为存储损坏。L/store/reader.rs:390–401、447–480。

### 宽版本的每页成本

令 \(w\) 为头数。

- 现有非末页续读额外产生两份完整 `Frontier`，仅 ID 在 \(w=524287\) 时就接近 32 MiB，另有 B-tree 节点。
- 建议接口消除这两份 cursor 所有权复制。采用 Q2(a) 时仍需一次临时 `Frontier` 重建和 \(O(w)\) 次头检查，另加视图读取、投影和位置判断。
- Host 应按实际转义后的编码大小决定截断点，core 提供可停止的有序遍历或受限片段输出。不能用固定行数推断 2 MiB，也不能把事务留到下一次 socket 调用。W:712–723、1789–1796。

### 现有调用方

〔实现〕保留现有方法签名、`PageCursor::version()`、`position()` 和原先的 query mismatch 行为。底层共享分页逻辑，两个入口分别转换位置。

这能保留 `crates/deve-core/tests/views/pages.rs:63–75、191–245、332–355` 的既有语义，也无需改动 `crates/deve-proto-bench/src/p5/charge.rs:149、fixture.rs:277`。后者尤其重要，P6:420 没有授权修改 bench crate。

**最强反对理由**是两套入口可能逐渐形成两套分页规则。若无法让它们共享同一套遍历、筛选和切片实现，我会改选一次性迁移到 (a)，由 **〔Owner〕** 批准公开 API 和 bench 的范围变更。

---

## Q2　Registry 应怎样保存集合

**〔实现〕优先选 (a)，排序、去重后的 `Box<[OpId]>`，配固定容量的 slot 数组和按下标连接的 LRU。**

`Frontier` 目前是私有 `BTreeSet<OpId>`，公开 API 没有节点数、容量或分配大小。M/frontier.rs:12–54。

### 内存和时间

| 形式 | 常驻空间 | 每次消费版本的额外成本 | 计费 |
|---|---|---|---|
| (a) Box slice | \(32w\) 字节加 slot | 重建一次树，临时 \(O(w)\) 空间，保守按 \(O(w\log w)\) 比较估计 | 可精确计算请求的分配大小 |
| (b) Frontier | \(32w\) 加节点、空位和链接 | 可直接借用，仍需 containment | 标准库公开接口无法精确计费 |
| (c) 共享紧凑表示 | \(32w\) 加共享控制信息 | 可消除重建，二分查询 | 可以设计为精确计费，但涉及更多现有接口 |

字面宽度的 payload 可直接推导。

| 头数 | ID 存储 |
|---:|---:|
| 524,287 | 16,777,184 B |
| 524,288 | 16,777,216 B |
| 同时持有二者 | 33,554,400 B |

〔签署〕预算至少同时容纳后两种宽度，另计全部 slot、索引、LRU、容量和分配取整。空集合也占一个 slot。分配请求大小可精确计算，allocator 实际保留的内存和 RSS 仍要测量。P6:72、77–80、446、502。

`frontier.heads` 直接切片，每页最多 1,024 个 ID，无需重建树。524,288 个头正好 512 页。

### Core 中真正消耗资源的地方

- **共享同一个借用。** `for_frontier_l` 的查询复用使用指针相等。每个文档分别 clone 或 rebuild 会丢失复用。L/store/reader.rs:331–363，L/store/reach/frontier.rs:67–92。
- **固定视图缓存。** 非当前版本在缓存开启时使用 `Arc::new(frontier.clone())`，查缓存也会先复制。当前计费仅加 `32w`。C/cache.rs:234–248、266–317。Host 当前把可选视图预算设为零，A/host/boot.rs:154–172。Part 6 可以保持它，避免一个宽查询留下成千上万份相同版本。
- **`maximal_l`。** 先检查所有成员，再创建高度数组。64 位机器上 `524288 × 40` 约为 20 MiB。同高度直接 clone，其他情况可能进入 32 MiB 的共享查询池，再退回精确比较，最坏有二次成本。L/store/command_cut.rs:549–609，L/store/reach/map.rs:9–10。
- **投影。** 现有 `scope_heads` 会遍历历史，repository 还要枚举可见的创建操作。每页成本不能只算 registry 查找。C/version.rs:182–248。

〔实现〕注册时先验证上传，再为保留的紧凑集合计费。使用时一项工作只重建一次，所有目标共享借用。临时树及收集时可能产生的另一份约 16 MiB 数组应单独计入 engine 工作内存。不能借 O10 的回答构造例外，放宽已知大小的输入和排队数据。

〔签署〕同集合复用原 ref 并更新 LRU。指纹相同后比较实际集合。一次响应的所有 ref 必须同时存活，包括每个 anchor payload，以及 `identity.grants` 的 `version` 和 `governance`。容不下下一行就提前结束，首行或响应自身容不下才报 `ResourceExhausted:Versions`。W:152–154、1848。

**最强反对理由**是对连续大版本读取反复重建 B-tree，尤其是每页只返回少量数据时。若测量显示重建主导延迟或峰值，我会转向 (c)，优先让 `Frontier` 自身具有紧凑不可变表示。**〔Owner〕** 需要明确扩展 P6:420 的 model 改动范围，并重新核对 D78 和缓存计费。现阶段不接受 (b) 的经验系数充当上界。

---

## Q3　G19 的字面宽度构造

**〔签署〕Part 6 应做实际 524,288 头的 release heavy IPC 测试。〔实现〕推荐用 524,282 个显式头，加一次产生六个独立控制操作的 `undo.intent`。**

这是我找到的、同时兼顾操作数、事务数和回放成本的构造。尚未证明它在所有成本维度全局最优。

### 为什么其他直观方案吃亏

1. **注册 524,287 个头，再写一个普通命令不可行。** S2:1112 明确写请求不接受 ref。写请求必须重新携带显式 base，16 MiB 还要容纳请求头、方法和参数。树命令最多产生一个新头。`doc.edit` 的 replace 可以留下两个兄弟头，但后续 splice 会再以它们为父，仍不足以跨过该门槛。C/command/tree.rs:423–437，C/command/edit/build.rs:45–100。
2. **单头 base 撤销 524,287 个文档的共同 intent 在语义上成立。** 需要另一个保留头覆盖这些编辑，例如用跨文档 `auth_deps` 串起编辑，最后接一个其他 intent 的头。不能让一帧列出全部依赖。仅创建、编辑、撤销就约 157 万个操作，还有巨大常驻树和一次展开 52 万份控制计划的代价。P6:282，S2:753–763。
3. **把并发头集中在一个文档，操作数很省，回放很贵。** `EgWalkerText` 每次提交都对当前 frontier 做 `retain`。524,282 个并发操作仅这一处就约有 1,374 亿次检查。若对该文档本身再编辑或撤销，精确 parents 还会突破 G9。`crates/deve-crdt/src/text/egwalker.rs:1538–1549`，`docs/work/1b-b5.md:57`。

### 推荐构造

`undo.intent` 的规范请求固定部分为

\[
35+(4+11)+2+32+16+4+16+32+16=168\text{ B}.
\]

因此

\[
k=\left\lfloor\frac{16\,777\,216-168}{32}\right\rfloor
=524\,282.
\]

请求为 **16,777,192 B**，余 24 B。依据 M/request.rs:70–97、151–158，M/request/command.rs:184–189、251、363–371、491–502。

全部经真实 `entry.submit` 或 multipart `write.*`，最后经正式 `Engine::command`。

| 步骤 | 构造 | 高度 |
|---|---|---:|
| 1 | 独立提交 genesis grant，授予 host key 唯一 person、MAIN、TREE、TEXT、UNDO_OWN，随后重新 `hello` | 0 |
| 2 | 256 个独立的文档创建 Move，ROOT 下短且不同的名字，`auth_deps={grant}` | 1 |
| 3 | 每个文档一个 `Insert(0,"x")`，`auth_deps={创建操作}`。其中六个目标文档共用 `(author,I)`，其余 intent 均避开 I | 2 |
| 4 | 其余 250 个文档各产生 2,097 或 2,098 个并发 `Delete(0,1)`，共 524,282 个。每个只以本文件的 Insert 为 parent，使用不同 intent。每个文件选一个 Delete，额外以六个目标 Insert 为 `auth_deps` | 3 |
| 5 | 以全部 Delete 的有序集合为显式 B，用新 intent 发 `undo.intent(B, author, I)` | 3 |

**为什么合法。**

- Genesis 必须与普通帧分开。`hello` 固定 author，故授权生效后重新连接。L/store/settlement.rs:365–396，P6:241–243，C/command/mod.rs:225–247。
- 每个 Delete 在自己的 parent version 看到一个字符。并发删除同一字符合法。额外六条跨 DAG 边走 `auth_deps`，与 parents 不相交。L/views.rs:43–74，`docs/work/1b-b5.md:58、332、540`。
- 所有显式头均已 admitted 且在 MAIN 可见。六个目标 Insert 均在 B 的 ledger closure 内，共同 intent 只命中这六个 DAG。S2:614–622、753–763，C/command/base.rs:7–16、45–71，C/command/control.rs:35–60、114–139。
- 每个 Undo 的唯一 parent 是相应目标 Insert，已经覆盖 grant 和创建操作，额外 `auth_deps` 为空。控制操作无需列出 52 万个 filler 头。C/command/control.rs:101–105、207–258，C/command/graph.rs:39–74。
- `next_base` 计算 `maximal_l(B ∪ receipt.ops)`。Delete 与 Undo 全部高度为 3，互不可达，恰好得到 **524,288 个头**。这个同高度设计还命中现有快速路径。C/read.rs:829–856，L/store/engine.rs:573–598，L/store/command_cut.rs:563–574。

### 成本

以下数字由编码和代码推导。

| 项目 | 数量 |
|---|---:|
| 总操作数 | 524,801 |
| Signed entries | 1 个 genesis，10 个数据 entry |
| 最后命令 | 1 个 multipart undo |
| 正常成功路径的写事务 | 12 |
| 普通 Delete 的 body / 含帧及 entry 长度前缀 | 245 / 317 B |
| 携带六条额外依赖的 Delete body | 437 B |
| 单个 Undo body | 285 B |
| 250 文档的 frontier `retain` 检查总数 | 约 5.49 亿 |

每个数据 entry 放 25 个 filler 文档的完整历史，第一份还放全部创建及六个目标 Insert。名字不超过 8 B 时，第一份的保守上界为

\[
39+52\,450\times317+25\times192+256\times323+31\times318
=16\,724\,035\text{ B}.
\]

符合 16 MiB、64 个 256 KiB part 和单操作 1 MiB 的约束。签署 entry 不受 delivery 的 256 帧/4 MiB 限制。大 commit 的 delivery row 可以 abbreviated，仍正常提交。

依据 L/encode.rs:13、29–59、112–128，L/frame.rs:4–5，L/store/settlement.rs:435–458，L/store/commits.rs:412–430，`docs/work/2-p2e.md:39`，P/limits.rs:52–58。

**资源估计，未经运行。**

- 最大数据 entry 的 working texts 按 ledger 公式约 7.54 MiB，帧引用约 0.8 MiB。L/store/engine.rs:308–344、628–635。
- 最后命令包含约 16 MiB assembly，B、combined、结果树各有约 16 MiB ID，另有节点和约 20 MiB 高度数组。redb 配置缓存为 64 MiB。L/store/lifecycle.rs:26、344。
- `docs/work/2-p2d.md:541` 的不同工作负载曾达到 4,808 frames/s，直接外推约 109 秒。**我猜本构造在本地 SSD release 环境约 2–8 分钟，host 峰值约 200–450 MiB**，不含生成签名的测试客户端。这只是排期估算，不能用来证明 O10 或 768 MB 达标。

### 验收怎么做

〔签署〕F:6534–6545、P6:475 要求字面宽度和 engine 构造。应同时验证：

1. 首发和重发返回 committed receipt 与完整版本。
2. 用 live ref 经 `frontier.heads` 读取 512 页，逐 ID 与 `B ∪ 六个 receipt ID` 比较并核对 fingerprint。再用 `identity.grants(at=ref)` 验证实际消费者能解析整个集合。
3. 发送 `frontier.begin(total_bytes=16777220, part_count=65)`，得到 `FrontierTooWide`。`UploadPlan::frontier` 会在客户端提前拒绝，必须直接发 begin。P/parts.rs:82–88，W:500–504。
4. 小预算另测 `unavailable`、LRU、空集合和注册边界，分别覆盖 F:6990、7102 等行。

**最强反对理由**是 CI 成本。现有 `apps/deve/tests/common/mod.rs:137–140、369` 的整次测试限制为 60 秒，需要单独的 heavy guard。外层 nextest 已允许 1,800 秒，`tools/acceptance/src/nextest.rs:189–194`。

如果实际测量显示成本过高，我会先调分片和文档数。**〔Owner〕** 若仍要延期，可以保留该行 planned 并修改 part 分工。用注入小上限替代字面测试并宣布通过，会改变签署承诺。`docs/acceptance/README.md:25–27、44–48、110–113`。

---

## Q4　IdentityStore 的类型归属

**〔实现〕选混合方案。保留可无损复用的 ledger 值类型，为身份切面和跨进程失败建立很小的应用层词汇。**

### Receipt 可以完整还原

逐字段核对结果如下。

| Ledger 字段 | Wire 来源 |
|---|---|
| `repo` | `repo` |
| `key` | `creating_key` 与 `request_id` |
| `digest` | `digest` |
| `state` | committed，或 `code.name()` 与完整的 `failing.index/op` |
| `op_count` | `op_count` |
| `detail_tag` | `detail_tag`，直接复制 |
| `detail_bytes` | `detail_bytes`，直接复制 |
| `inline_ops` | `ops` 的原顺序、重复项、`op → id` 和 `new` |
| `inline_detail` | `detail.map(Bytes.0)`，保留 `Some(empty)` 和 `None` 的区别 |
| `fingerprint` | `fingerprint`，直接复制 |

依据 M/wire/write.rs:29–61，L/store/requests.rs:19–40、232–272，A/host/receipt.rs:63–105，M/code.rs:30–58。

无需猜测任何字段。超过 65,536 B 的 detail 不内联，ops 最多内联 1,024 项。不能仅凭内联页重新计算完整 fingerprint。现有协议客户端已经检查一部分对应关系，P/client/check.rs:67–121。

`RequestStatus` 的四种结果也可无损复用。

### 真正无法直接映射的部分

| 情况 | 建议表示 |
|---|---|
| 连接断开 | Transport failure，已发送且未得到结论的写保留 outcome unknown |
| Host 无法启动 | 保留 `launch::StartError` 及原始启动原因 |
| 协议或 capability 不支持 | `IncompatibleClient` 或 `FinalError::{Version,Capability}` |
| 已记录拒绝 | 正常的 `ReceiptState::Rejected` |
| 未记录拒绝 | 对应的协议业务错误 |
| `IdentityCut` 的两个计数器 | 留在 ledger 测量接口 |
| `IdentityError::UnknownBase(OpId)` | IPC 只能诚实返回 `UnknownBase` |
| `Settlement::Waiting { missing }` | wire 只即时返回 count 和 judgment，需要全部 ID 时另取 missing pages |

上述前三项没有准确的通用 `StoreError` 映射。尤其 `NoDecoder` 表示 ledger rules version，不能表示 IPC 版本。L/store/mod.rs:175–210，L/store/identity.rs:33–54、115–122，L/store/settlement.rs:45–63，A/launch/run.rs:96–153，P/client.rs:16–34。

### 调用方实际读取什么

| 调用方 | 需要的信息 |
|---|---|
| `A/entries.rs:112–155、187–197、218–244` | repo、governance heads、指定 grant 是否存在、按 ID 排序的 grant 和是否撤销 |
| `A/entries/batch.rs:109–126、150–172、203–245、315–324` | 原始 heads、有效 grant ID、四种 status、receipt 身份与状态、完整拒绝回执、提交结果 |
| `A/init.rs:80–114、238–308、393–450、490–535` | 是否为空、author、请求状态、匹配的完整 receipt、设备变化后的 admission |
| `A/init/record.rs:67–148` | 记录结构、digest、签名、pin 和首个 grant 的完整形状，不读取 store |
| `A/identity_tests/` | 回执相等、操作 ID、拒绝字段、重发、恢复、原始 ledger 统计 |

最后一行可见 `entries.rs:38–61、176`，`initialization.rs:695、744–752、1066–1070`，`scale.rs:28–62`。

### 建议改动范围

- 保留 `Entry`、`Receipt`、`RequestStatus`、`AuthorRead`、`Cut`、`Grants`。应用层 cut 结果保留 `heads` 和有序 `GrantAtCut`，移除存储统计，满足 P4b:233。
- 为 transport、启动、协议、提交结果提供应用层错误及结果类型。不要继续用空 `missing` 假装已取得等待列表，A/init.rs:509–513 当前就有这个问题。
- 将 create/open 移至持有 device 和 runtime 路径的 factory。产品只走同步 IPC adapter，独立线程拥有 current-thread runtime。直接 Store adapter 留给测试。P6:298–306。
- 沿用 N9 的 `AuthorGrants`。按固定版本读完所有页，拼好分片，匹配跨页 revocation，再求 author。`Grants::Key` 恢复 raw OpId 顺序，否则 `DevicePlan::final_check` 的二分查找失效。L/store/identity.rs:65–104、368–399。

**改动量判断。** (a) 看似最小，仍须处理 factory、错误、等待页和统计缺口。(b) 全部自定义会传播到四个主要生产文件和多组身份测试。上述混合方案主要集中在一个 factory、一个 IPC adapter、切面结果与错误类型，以及 `init` 的 O4 改动，保留大部分现有回执断言。

**最强反对理由**是应用层继续耦合 ledger 类型。现有依赖方向已经允许这样做，且 receipt 是冻结的数据合同。若未来 IPC 有不同的回执语义或应用需要脱离 ledger 编译，我会改选完整 (b)。

**〔Owner〕** `IdentityStore` 及调用者目前公开导出，A/lib.rs:21–30。O4 已授权设备变化结果的改变，除此以外若要收窄公开 `Settlement`、错误或 cut 合同，应明确批准具体接口。不能靠填零或合成 `StoreError` 保持表面兼容。

---

## Q5　Anchor check 报告

**〔签署〕(a) 不满足现有文字。建议 (c)，保留 N2 总计时，同时逐次报告严格超过 2 秒的检查。**

S1:522–530、P6:159、F:7074–7085 都写的是单次检查及其 duration。

当前实现确实在每次 `check_anchor` 外计时，但只累加到 settlement total。L/views.rs:95，L/store/probes.rs:224–229，L/store/settlement.rs:21–36、65–81。P6:791 的实现记录建议 host 记录总计时，和上面的观察要求有差距。

| 单次检查耗时 | 正确日志 | 仅总计时的问题 |
|---|---|---|
| 1.1 s、1.1 s | 无 | 误报 2.2 s |
| 2.1 s、0.4 s | 2.1 s | 报成 2.5 s |
| 2.1 s、2.3 s | 两条 | 合并为一条 |

(b) 最长单次能够解决前两例，第三例仍漏报。

〔实现〕在现有 timer 上增加逐次观察能力，携带当前 settlement 的 request ID 和 duration，通过有界日志写出。包括 wake-up 和回滚试算中的检查，不保留无界 `Vec<Duration>`，不影响结算结果。保留原有总计时 API。

还要接通 host。当前 `Engine` 持有私有 Store，启动时没有启用计时，日志事件也没有这一项。C/engine.rs:132–144、169–214，A/host/boot.rs:143–181，A/host/log.rs:45–56、87–117。

**最强反对理由**是增加观察接口会扩大 N2 的公开面。若 **〔Owner〕** 接受每个 settlement 最多报告一次，可以选择 (b) 并修订验收文字。若接受总耗时阈值，才选择 (a)。现有实现记录本身不足以完成这项改约。

---

## 五问之外，Part 6 仍需处理的阻塞点

### 1. 读错误顺序和重启恢复　〔签署〕

W:45–59、715–721、1863 已确定顺序。完成参数解码后：

1. `tree.resolve` 检查全部路径组件。
2. 带 page 的 `tip` 或 `anchor` 拒绝为 `at/Value`。
3. 解析 `at`，包括 `FrontierRefExpired`。
4. 校验 token 的结构、查询和版本指纹。
5. 检查头的 admission 与适用的可见性。
6. 判断位置语义。

因此旧 ref 和损坏 token 同时出现时，合法 base64 的情况下先报 ref 过期。重新注册相同集合后旧 token 仍有效。恢复旧备份丢失头时，有 token 返回 `FrontierUnknown`，无 token 返回 `UnknownBase`。Alias 则先验 token，再验表指纹，再验位置，表改回原样应允许继续。F:6196、6238、6252、6266。

当前 `ReadError` 也缺少部分 wire 必需信息，包括实际 anchor branch、首个错误组件、失败位置的版本和 parent。应由 core 返回结构化事实，避免 host 重走路径。C/read.rs:19–49、435–484，W:771、1599–1629。

### 2. 宽范围版本和分页　〔签署〕

严格遵守 S2:1499 的读类型例外。`anchor.list` 的 branch 是过滤条件，和 `identity.grants` 一样只要求显式头已 admitted。普通 branch read 要在任何过滤前检查所有显式头。

Repository 文档枚举也必须属于固定版本。不能每页重新读 tip，不能只枚举当前树上仍有 placement 的文档。空文档集合具有树版本且没有 parts，W:171、1853 明确覆盖这个边界。

### 3. 一个客户端的内存放大　〔实现〕

P/limits.rs:6–19、53–68、99–120 只为 I/O 解码预留一次 9 MiB，默认每连接 8 个 call、4 MiB 原始调用、约三分之一额外编码空间及一个回复槽。

`tree.resolve` 可以携带近 70 万个空组件。`TextList` 的 packed offsets 约 2.66 MiB，若转换成 `Vec<&str>` 则仅引用就约 10.65 MiB。M/wire/text.rs:7–54。

建议排队保留有界的原始字节或经过证明的紧凑表示，engine 单独核算解码工作区。不要排队保留展开的 `Frontier`、整张 alias 表、多页候选或完整编码回复。D81 的 64 MiB frame 引用特例只覆盖 multipart settlement，P6:947。

当前回复出口还有 `expect("bounded reply")`。分页必须在到达这里前处理超长响应，包括路径错误和长 alias。A/host/engine.rs:495–502，P/server/session.rs:116–129。

### 4. `init` 的真实启动及恢复　〔签署〕

当前 host 启动只调用 `Store::open`，`Config` 没有 descriptor。必须补上仅允许创建时传入公开 descriptor 的路径。A/host/mod.rs:29–50，A/host/boot.rs:121–145，P6:145–147。

已有记录先做完整校验。设备丢失或变化时不得再用原 key 查询 status，也不得生成替代 key。可在正确 instance 上用 `view.inclusion(MAIN, frontier(∅), [grant])` 判断 admission，避免读取巨大 tip。`committed_after` 也代表已 admitted。正常恢复则必须先绑定原 creating key。P6:189–193、300–306，C/read.rs:798–823。

保持两次客户端 empty 检查，最终原子判断仍归 writer 的 row 4c。不要在客户端复制 genesis 裁决。P4b:129、149–160，L/store/settlement.rs:365–396。

### 5. Part 6 与 Part 7 的验收依赖　〔Owner〕

这是我认为需要提前处理的交付安排问题。

P6:319–320、336 把 `ipc_wide_scope_stream_refused` 和 `ipc_token_damaged` 分给 part 6。F:7046–7061 要求其他活跃流继续运行，并验证 cursor。完整 stream 实现却在 part 7，当前 A/host/answer.rs:84–88 仍走未实现分支。

建议 part 6 完成宽范围拒绝和 read token 部分，保留依赖真实流的验收行开放，由 owner 明确其最终执行归属。仅证明拒绝返回正确错误，无法证明其他流继续运行。

同理，D2 的临时 `Unavailable` 必须同时替换首发和重发路径，保留全量 receipt ops 页检查及损坏页 fatal 行为。A/host/settle.rs:100–155、A/host/engine/tests.rs:317–320、702–715，P6:278–280、851。

---

**建议优先定下两个决定。** 第一，N2 扩展为逐次观察还是正式改变 H10。第二，依赖活跃流的两行如何跨 part 6/7 结项。其余大部分设计可以沿现有授权推进，尤其 G19 暂无充分理由降低字面验收要求。
