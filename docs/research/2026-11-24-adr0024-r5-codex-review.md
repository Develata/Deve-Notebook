# ADR 0024 r5 — GPT-6.2 review (2026-11-24)

- **Scope:** `docs/adr/0024-remote-client-mode.md` r5 at `935ab7207`, with `docs/work/remote-mode-gates.md`, under D37's exit bar.
- **Run:** `gpt-6.2-astra`, effort `xhigh`, read-only, exit 0, about 8 min.
- **Verdict:** not ready, on 3 blockers:
  - a terminal receipt need not match its entry, so a late receipt could delete another entry (guarantee 4);
  - a revoked device would have to sign a delivery proof (guarantee 3);
  - one grant per digest rested on views that may be incomplete (guarantees 2 and 5).
- **Other findings:** 6 should-fix items (transitive holds, dependencies on rejected entries, overlays, `forgotten`, the URL snapshot, the delivery proof's scope) and 1 nice-to-have.
- **Closure of the r4 findings:**
  - **Closed:** B5, S4, S5, S6.
  - **Handed on with no v1 gap:** B1–B3 to rules v2, B7 to adoption.
  - **Open:** B4, B6, S1, S2, S3, N1.
- **Response:** r6, "Changes in r6".

## Review, verbatim

**Verdict — `not ready`。** 在指定提交 `935ab72070b64924633ad2c3ff0d5ff03bb394c8` 上，我发现三处达到 D37 阻塞线的缺口。真实但迟到的回执缺少删队前的匹配条件，可能删掉另一项已持久化的编辑；设备获知吊销后必须停止一切签名，却仍需签投递证明；根签端承诺同一登记请求最多产生一份 grant，却把唯一性建立在可能不完整的本地签发记录和账本视图上。这三条反例都不需要恶意服务器。审查前后工作树干净，清单中 11 份文件的证据包、工作树和提交对象 SHA-256 全部一致。以下是规格反例。

## 阻塞项

| 等级 | 位置与证据 | 失败过程与影响 | 最小修复 |
|---|---|---|---|
| **BLOCKER** | 决定 5、6。`git show 0b44281c3:docs/adr/0024-remote-client-mode.md` 第 149 行明确要求终局回执匹配请求主体、ID 和内容。r5 删除了这句话。现在客户端按终局回执删队，完整请求比较只写在 host 一侧。[r5 删队规则](../../docs/adr/0024-remote-client-mode.md:179) · [去重规则](../../docs/adr/0024-remote-client-mode.md:192) | 旧钥和新钥各有一个 ID 为 `7` 的待件，按 r5 它们是不同请求。旧件已提交，真实 `committed` 在转交或重连后迟到；若客户端只按 ID 匹配，就会删除尚未送达的新件。host 的两条去重记录都可以完全正确。违反 **（4）已入 outbox 的材料不丢失**。 | 恢复客户端约束。只有与持久条目的 `RepoId`、原设备钥、请求 ID、完整请求摘要均匹配的终局结果才允许删队或转为拒绝记录。允许由传输层提供等价关联。加一例跨钥同 ID、回执乱序。 |
| **BLOCKER** | 决定 4 把 delivery proof 列为设备钥签名，又规定获知吊销的诚实设备 *signs nothing further*。决定 6 的入队步骤只要求持久化签好的 Op 和请求 ID。[证明的定义](../../docs/adr/0024-remote-client-mode.md:88) · [吊销后的投递](../../docs/adr/0024-remote-client-mode.md:134) · [入队内容](../../docs/adr/0024-remote-client-mode.md:170) | 设备已将 `x` 入队，首次投递前断线。重连时先获知吊销，此时没有预签的 delivery proof。按停止签名的条款，它无法调用承诺的投递接口；当场签证明又违反该条款。`x` 仍在本机，破坏的是 **（3）吊销后的具体行为**。旧钥转交也不能仅靠验证内层 Op 签名来证明原请求 ID，因为 B5 的签名信封没有请求 ID。[B5 信封](../../docs/work/1b-b5.md:103) | 将原请求 ID 和完整摘要的投递证明与待件一起持久化，吊销后只转交已冻结的请求及证明。另一种可行修订是明确允许获知吊销后仅为既有待件生成这种证明，并单独说明旧钥已不可用时如何验证原请求绑定。门应让设备**先获知吊销，再首次投递**。 |
| **BLOCKER** | 决定 4 将“每个 digest 最多一份 grant”的依赖写成账本，执行者读取自己的签发记录和账本。B5 的 peer 仅验证根签 grant，吊销也只命名一份 grant。[批准表与重复批准](../../docs/adr/0024-remote-client-mode.md:123) · [B5 授权判定](../../docs/work/1b-b5.md:369) | 两个能使用同一根钥的批准端，各自在尚未看到对方签发记录时批准同一个 digest。两边都通过表中检查，却可因不同 `intent` 签出不同的 `G1`、`G2`。两份均可由 peer 接纳。只看到 `G1` 的端随后吊销它，`G2` 仍能授权，即使写入的因果过去已含对 `G1` 的吊销。违反 **（2）重复批准的含义、（5）一个登记请求一个效果**。同一台机器上的并发批准也需要串行化。 | 对同一 `(RepoId, digest)` 设一个权威、持久、串行的签发决定，对外放出根签 grant 前先固定可重取的那一份。签发状态不可确认时暂停重新签发。把这项依赖写进批准表，增加并发批准、签后崩溃和已吊销后重试三例。无需修改 Grant 格式。 |

## 其余发现

| 等级 | 位置与证据 | 失败过程与影响 | 最小修复 |
|---|---|---|---|
| **SHOULD_FIX** | 决定 6 只处理阶段 12 直接超限。B5 已给出跨文档的阶段 7 反例。[回执表](../../docs/adr/0024-remote-client-mode.md:183) · [B5 双文档向量](../../docs/work/1b-b5.md:250) | 文档 X 的操作已 `held:CapacityExceeded`。本请求只含文档 Y 的 `y`，它依赖该操作，得到 `held:DependsOnHeld`。`y` 自身未越限，依赖已在库中，也没有被拒或接纳。四行回执均不匹配，重发仍无答案。保留待件可以避免丢失，因此单凭这条不能判 D37 阻塞。 | 按 B5 的实际 `held` 结果覆盖直接和传递两种情况，明确请求级回执，同时保留各自原因。若选择终局拒绝，只记录请求结果；账本中的 hold 仍可按 B5 重判。加入阶段 7 向量和升限后重发。 |
| **SHOULD_FIX** | 决定 6 将“依赖早先被拒条目中的一个 Op”整体列为拒绝理由。[决定 6](../../docs/adr/0024-remote-client-mode.md:183) · [B5 的 copy 与 OpId 区别](../../docs/work/1b-b5.md:204) | `p` 已接纳。设备随后递交 `{p 的有效重复副本, q 的坏签名副本}`，整条请求应拒。下一请求的 `c` 仅依赖已接纳的 `p`；按 ADR 首行，`c` 也要终局拒绝。类似地，拒绝 `q` 的一个副本不能否定后来交付的有效副本。请求先后因而可以改变回执，正文第 188 行的到达顺序声明过强。 | 只用早先的请求记录解释**当前仍未满足**的依赖，已接纳的 `OpId` 优先。验收应包含上述混合条目，并检查失败事务中暂存的 Op 不会在后续 B5 fixpoint 中自行产生部分命令效果。 |
| **SHOULD_FIX** | 决定 3 对所有终局回执都保留 overlay，直到视图包含相应 Op；还排除了写于其他分支的 Op。[决定 3](../../docs/adr/0024-remote-client-mode.md:70) · [B5 分支可见性](../../docs/work/1b-b5.md:314) | 被终局拒绝的插入永远不会出现在该命令提交的视图中，普通编辑区可能一直显示它。另一个纯 v1 例子是提案视图本应包含 `MAIN` 的编辑，按“另一分支永不叠加”的规则却要等事件抵达才显示。 | 仅对 `committed` 保留等待视图追上的 overlay；`rejected` 在整条恢复材料持久化后移出普通编辑视图。按 B5 的 `vis(op, viewed_branch)` 判断可见性。 |
| **SHOULD_FIX** | 决定 6 把 `forgotten` 定为终局；D31 要求 v1 保留原件，路线图把按仓库授权的 `forget` 排在规则 v2 的 Phase 5b。[决定 6](../../docs/adr/0024-remote-client-mode.md:197) · [路线图](../../docs/roadmap.md:106) | 已提交但 ACK 丢失的待件若收到 `forgotten`，通用终局规则允许删掉本机副本；正文没有说明 v1 host 在什么授权下能给出这个结果。明确授权的物理删除本身不算意外数据丢失。 | 将 `forgotten` 标为诚实的纯 v1 host 不产生的结果，异常收到时保队。将来启用时，再规定按原请求键查询的删除记录、禁止重放和本机副本的处置。 |
| **SHOULD_FIX** | 批准表要求 WHATWG 的“dated snapshot”，没有指定日期或修订；B5 给出了必须拒绝的非规范字符串。[批准表](../../docs/adr/0024-remote-client-mode.md:116) · [B5 §B.5](../../docs/work/1b-b5.md:409) | 本机实测 `https://127.1` 的序列化 origin 是 `https://127.0.0.1`。若批准端把请求里的字符串也先解析再比较，会接受 B5 明确拒绝的前一种拼写。登记向量会在不同实现间一过一拒。WHATWG 定义了该规范化行为。[WHATWG URL Standard](https://url.spec.whatwg.org/#concept-ipv4-parser) | 指定一份实际快照，以已连接服务器的公开 HTTPS URL 导出规范 origin，直接与**已签请求中的原字符串**比较，并引用 B5 已有正反例。 |
| **SHOULD_FIX** | 签名域正文满足“本机构造”，但 delivery proof 只明确绑定用途、请求 ID 和摘要；r4 S3 还要求说明服务、仓库和新鲜性的适用范围。重发门同时要求出现 adoption receipt。[签名域](../../docs/adr/0024-remote-client-mode.md:88) · [重发门](../../docs/work/remote-mode-gates.md:18) | 一个长期可转交的投递证明可能被两台服务同仓库的 host 重复看到，本地去重只说明该 host 如何应答。现有门又无法用纯 v1 命令满足“adoption receipts 各一次”，因为 `0x13` 在 v1 无效。 | 说明投递证明可在哪里复用、摘要如何绑定原仓库和整条请求，以及重放由哪一方去重。v1 重发门只检查账本、请求记录和投影任务；采纳回执断言移到采纳工作项。 |
| **NICE_TO_HAVE** | r4 修订记录仍称 Android 密钥能力已由设备 spike 验证，当前门仍要求取得这项证据。[旧修订记录](../../docs/adr/0024-remote-client-mode.md:328) · [Android 门](../../docs/work/remote-mode-gates.md:113) | 单独引用这行会把待做真机验收误报为已通过。`1b.md` 也仍有一句说 D30 收窄待确认。[工作项](../../docs/work/1b.md:27) | 将前者标为待设备记录，后者标为已由 D30 决定。 |

## 已走通的路径与适用边界

- **普通重发与崩溃。** 全部 Op 接纳时，host 把请求键、摘要和结果与写入一起提交，架构 §6 也将待投影版本纳入同一事务。在同一持久历史中，丢 ACK 后原样重发返回既有 `committed`。缺父先 `waiting`，父到达后重发才重新判断。收到匹配的 `rejected` 后先持久化恢复材料再删队，这个顺序覆盖了两步之间的崩溃；门还明确要求恢复记录只显示一次。复合条目应以**整条命令**为恢复单位。[决定 6](../../docs/adr/0024-remote-client-mode.md:189) · [崩溃门](../../docs/work/remote-mode-gates.md:83) · [架构 §6](../../docs/architecture.md:93)
- **永久缺父与备份恢复。** B5 的 `x8` 在阶段 4 被拒且不记账，`x8d` 因而可以一直 parked。若 host 知道同设备的早先请求因 `x8` 被拒，可在请求层解释并拒绝后续待件；若 `x8` 仅从普通同步到达，host 只能答 `waiting`，设备保队直到显式放弃。恢复到早于提交的备份时，查询可返回 `unknown`，仍持有条目的设备可用原字节重发。已经收到 ACK 并删队的设备没有本机副本；D26 和决定 6 均未承诺跨这种回滚恢复已确认写入。[B5 夹具](../../docs/work/1b-b5.md:479) · [备份边界](../../docs/adr/0024-remote-client-mode.md:195)
- **批准内容与信任。** 单次批准的字段检查成立。服务核对账户、挑战所属会话及一次性消费；所有者设备验请求签名、重算摘要、核对仓库和带外指纹，并构造最终 grant。账户认证、会话绑定和账户表里的 `ActorId` 明确依赖服务器。`grantee`、`enrolment`、`authors` 不匹配应失败；G‑2 新增 `UNDO_ANY` 需要所有者明确扩大，并展示最终 actor、分支、能力和 lease。在诚实的批准设备上，我没有找到单次签发可静默超出所展示范围的路径。已知 grant 被吊销后也明确要求新请求和新挑战；未闭合的是签发历史不完整时如何执行这条规则。[批准表](../../docs/adr/0024-remote-client-mode.md:110) · [B5 负例](../../docs/work/1b-b5.md:420) · [G‑2](../../docs/work/1b-b5.md:635)
- **签名与吊销的账本语义。** 四个允许的签名入口均要求独立域和设备本机构造消息。我未找到允许按原样签服务器提供字节的入口。对提交的 G‑1 向量，我重算了请求摘要和 `g4` 的 `OpId`，验证了请求和根签 grant；同一请求签名换作 Op 域验证失败。B5 还逐项检查实际 signer、author 和所引用 grant。对 `g4` 的吊销不影响同钥的 `g5`；整机撤权须覆盖两份。对其余检查均通过的 Op，引用 grant 的吊销在因果过去中才拒绝；窃钥者在旧父上签发的并发 Op 在 v1 无期限界。这与架构 §4、§7 和 D31 一致。[签名与本地检查](../../docs/adr/0024-remote-client-mode.md:147) · [B5 §B.4](../../docs/work/1b-b5.md:369) · [G‑1 向量](../../docs/research/2026-11-24-b5-vectors/vectors.json)

## r4 逐项关闭状态

| r4 项 | 判定 | r5 正文核对结果 |
|---|---|---|
| B1、B2、B3 | **handed to v2 with no v1 gap** | v1 保留原件，没有屏障、迟到分类或归队。三个问题在 v2 工作项有明确入口。[v2 工作项](../../docs/work/epochs-v2.md:46) |
| B4 | **open** | 拒绝记录的持久交接已补；客户端终局回执匹配条件退步，回执表也漏掉传递 hold。 |
| B5 | **closed** | 原发现针对失窃钥和封口承诺。正文已明确整钥涉及全部 grant，并承认 v1 的无界窗口。吊销后如何签投递证明是另一个阻塞项。 |
| B6 | **open** | 单次批准的字段、展示和信任分工已补；同一 digest 在并发或不完整签发视图中的唯一性仍未成立。 |
| B7 | **handed to adoption with no v1 gap** | B5 禁止 v1 采纳，ADR 0018 的产品目标由后续工作项承接。残留的重发门应移走。[B5 §B.6](../../docs/work/1b-b5.md:430) · [采纳工作项](../../docs/work/adoption.md:34) |
| S1 | **open** | 原请求主体、`waiting` 重判及备份边界已补；旧钥转交的原请求绑定、客户端匹配和 `forgotten` 的 v1 处置仍有缺口。 |
| S2 | **open** | 已按 Op 对账，也覆盖提交回执先于订阅事件；拒绝后的 overlay 及 `MAIN` 在提案视图中的可见性仍有反例。 |
| S3 | **open** | 本地构造和用途隔离已关闭原样签字风险；delivery proof 的复用边界和吊销后签名规则仍待定。 |
| S4 | **closed** | B5 固定了独立的 `Tree` target；归档回执和旧锚点引用属于 v2，v1 不需要它们完成远程写入。[B5 信封](../../docs/work/1b-b5.md:105) |
| S5 | **closed** | 组字绑定原文档与基线，切换开始即停止接收新输入，持久化前的损失按窗口表述。[断线规则](../../docs/adr/0024-remote-client-mode.md:201) · [切换规则](../../docs/adr/0024-remote-client-mode.md:234) |
| S6 | **closed** | 风险段分别说明可见历史、历史新鲜性和 ACK 后的持久性。[风险段](../../docs/adr/0024-remote-client-mode.md:282) |
| N1 | **open** | 根钥段已恢复条件句；旧修订记录仍把待做 spike 写成已验证。 |

**未覆盖。** 未运行桌面、Android 或 WS 产品门，未做真实断电、备份恢复、投影或多端签发实验。Android 密钥连续性和各平台备份排除仍为 **NEEDS_VERIFICATION**。规则 v2、采纳协议仅核对了交接边界；B5 r9 的整体正确性、密码原语及 Phase 5 的 wire bytes 未重新审计。未修改文件。
