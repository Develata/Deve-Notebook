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

## r6 delta review (2026-11-24)

- **Scope:** `935ab7207..468c8bafb` (ADR and gates), effort `high`.
- **Verdict:** not ready.
  - All three r5 blockers are closed.
  - One new blocker that r6 introduced: any host could settle a request from its own deduplication record, so two honest hosts could give opposite terminal receipts (guarantee 5).
  - Three should-fix items: the arrival-order claim, the issuance crash points, and the URL snapshot.
- **Response:** r7 (`bea46c6d1`), "Changes in r7".

### Verbatim

**not ready**。r5 的三个原阻塞场景都已在规范层面关闭：迟到回执不能删错钥下的条目；先获知吊销再首次投递，不需要设备补签；同一登记摘要的批准不能再以各自的局部账本为准。但 r6 在投递证明上新增了一条会破坏 D37 **（5）一个请求一个效果**的规则：同仓库的任意 host 都可以受理，而每台 host 只查自己的去重记录。两台诚实 host 因而能对同一份、逐字节相同的冻结请求给出相反的终局回执。**应先统一请求的终局判定权，再交所有者验收**；不需要改 Op v1 格式。

**核验基线。** 已确认 `main` 为 `468c8bafb`，证据包中的范围内 diff 与 Git 对象 `935ab7207..468c8bafb` 一致，包内文档副本与 HEAD 一致。以下反例是按实际条文推演的规范反例，不是运行结果。全程只读，工作树无改动。

### 发现（按严重度）

**BLOCKER — 跨 host 重发没有唯一的终局判定者，违反（5）。**  
**证据：**`docs/adr/0024-remote-client-mode.md:95` 明许同仓库任意 host 接受证明，并指定由 *each host* 去重；同一文件决定 6 的回执表（第 193 行）、回执匹配（第 204 行）和去重事务（第 207 行）却要求终局结果固定。`docs/roadmap.md:53` 的 A1 要求重发返回原确认，不只是最终正文不重复。

- **相同内容就能触发。** 设备把同一冻结请求 `x` 交给 A；A 有容量，提交成功，回执延迟。断线后，同一证明交给服务同一仓库的 B。B 没有 A 的请求记录，并且已达该文档的副本容量上限；按决定 6，B 必须持久记录终局 `rejected:CapacityExceeded`。这里不需要伪造签名、复用 ID 或假设任一 host 撒谎。B5 明确容量是副本级判定，见 `docs/work/1b-b5.md:229`。
- **乱序改变用户得到的事实。** 两个终局回执的仓库、原设备钥、ID、整请求摘要完全一致。B 先到，设备将正文移出正常编辑视图并记为拒绝，即使 A 已经提交；A 先到，设备按成功结算。后到者找不到待件就被忽略。B5 的 `OpId` 去重能避免同一插入在合并后出现两份，**不能**让两个已持久化的请求结果变回同一个原确认。这是（5），并非声称（4）的材料已被物理删除。
- **同键异内容也没有仲裁。** 若按现有重发门向 A、B 分送同一请求键、不同摘要的两个有效请求，两端都可以作为首次提交接受，不会有一端返回规定的稳定冲突错误；若内含不同有效 Op，两组写入都能生效。见 `docs/work/remote-mode-gates.md:24`。
- **最小修复：**规定只有绑定原服务的、共享同一持久去重记录的受理方能执行请求并给出终局回执；其他 host 可以原样转交冻结请求和证明，但不能依据本地副本独立结算，联系不到受理方就保留待件。给 `docs/work/remote-mode-gates.md:18` 加一例「A 已提交、ACK 丢失、经 B 重发」，要求取得 A 的原回执；再把已有同键异内容门跑过 A/B 两个入口。无需新签名或新 wire 字段。

**SHOULD_FIX — 阶段优先级不能推出“回执与到达顺序无关”。**  
**证据：**`docs/adr/0024-remote-client-mode.md:198`；`docs/work/1b-b5.md:243`。即使只有一台 host：先送 `{有效 p，坏签名 q}`，整批拒绝，`p` 未入账。此后，若依赖 `p` 的 `c` 先到，它按“只在早先被拒条目中见过”终局拒绝；若独立有效的 `p` 先到，同一个 `c` 可提交。两次都遵守 r6。“已接纳 `OpId` 优先”的修复是对的；错的是据此承诺跨请求顺序无关。**最小修复：**把第 198 行限定为“在给定 host 当前状态下，优先级唯一决定命中哪一行”；不改回执表或 B5。

**SHOULD_FIX — 签发恢复门把两个不同的崩溃点写成了一个。**  
**证据：**`docs/adr/0024-remote-client-mode.md:130`；`docs/work/remote-mode-gates.md:108`。决定已经持久化、grant 尚未发出时，重发原 grant 有据可查；签名刚返回、决定尚未落盘时，“重发已记录的 grant”却未必有对象。反之，grant 已发出再恢复到签发前的旧备份时，一份可读、内部自洽的空记录也不能证明从未签发。**最小修复：**拆开“落盘前崩溃”和“落盘后、发出前崩溃”两例；再加“恢复到已发 grant 之前”的门，要求不能证明记录完整时暂停，不能靠空记录或局部账本重签。之所以不判阻塞：正文已禁止先发后记，并要求不确定即暂停；记录永久丢失确实可能导致批准永久暂停，但 D37 没有承诺根钥签发服务必可恢复。

**SHOULD_FIX — origin 比较已修复，但实际的 WHATWG 快照尚未指定。**  
**证据：**`docs/adr/0024-remote-client-mode.md:119`、`docs/adr/0024-remote-client-mode.md:315`、`docs/work/1b-b5.md:409`。r6 已要求只解析连接的公开 HTTPS URL，与已签 `server` 原串比较。因此 `https://127.1` 不会冒充已签的 `https://127.0.0.1`；WHATWG 的 IPv4 算法对不足四段记录 validation error 而非直接失败，随后按四段序列化，这正是不能把等号两边都重解析的原因。([url.spec.whatwg.org](https://url.spec.whatwg.org/)) 修订记录说快照由 Phase 5 规范命名，当前核验材料里没有实际日期或不可变修订。**最小修复：**要么给出所选快照，要么把修订记录明确写为“原串比较已定；固定快照待 Phase 5”。这不推翻现有 B5 正反例或批准保证。

### r5 发现逐项状态

下表的 `closed` 指**原失败场景已被条文排除**，不表示产品门已经跑通。

| r5 发现 | r6 状态 | 场景复核 |
|---|---|---|
| 阻塞：终局回执匹配（4） | `closed` | 旧钥和新钥各有 ID `7`。旧 `committed` 无论先到还是晚到，只能命中旧钥、旧摘要；已结算后再到则无动作。新件仍可由自己的回执结算。决定 6 第 204 行；`docs/work/remote-mode-gates.md:87`。同一条目收到两个矛盾终局是上述新问题，不是跨钥误匹配。 |
| 阻塞：获知吊销后才首次投递（3，关联 1、4） | `closed` | `x` 的 Op、请求标识和预签证明一起持久化。断线后先得知吊销，只转交旧字节；换钥后也不让新钥代签或改变归属。若入队写入未完成，则没有半条可发送记录。`docs/adr/0024-remote-client-mode.md:95`、决定 4 第 145 行、决定 6 第 180 行；`docs/work/remote-mode-gates.md:88`。 |
| 阻塞：同一 digest 可能签发两份 grant（2、5，关联 3） | `closed` | 两个根钥批准端必须经同一份串行记录；第二次取回原 grant。已吊销则原请求耗尽，须新请求、新挑战；局部账本不能证明未签发。先记未发可重发，先发未记不合规，记录丢失或不能确认则暂停。恢复门的不足单列于上。`docs/adr/0024-remote-client-mode.md:129`。 |
| 传递 hold | `closed` | 文档 Y 的 `y` 依赖文档 X 的 held Op，即使 Y 自身未超限，请求也以 `rejected:DependsOnHeld` 结算并保留材料；不是把 B5 的底层状态改成永久拒绝。`docs/adr/0024-remote-client-mode.md:194`；`docs/work/1b-b5.md:250`。 |
| 被拒条目中曾出现过的依赖 | `closed` | 已接纳的 `p` 随坏副本所在批次被拒，不会污染 `p`；之后的 `c` 仍可依赖它。未接纳的暂存 Op 不进入账本，不会在后续重判时暗中提交半条命令。第 198 行的顺序声明仍需修正。`docs/adr/0024-remote-client-mode.md:201`。 |
| `committed` 后的 overlay 与提案可见性 | `closed` | 逐 Op、逐查看分支判断是否已包含且可见；`MAIN` 对提案可见，反向不可见。先收 `committed` 可保留 overlay 到视图追上；`rejected` 在拒绝材料落盘后退出正常视图。`docs/adr/0024-remote-client-mode.md:71`。 |
| v1 收到 `forgotten` | `closed` | 诚实 v1 host 不返回它；意外收到时保留原条目，不视作成功或拒绝。一个持续返回异常回执的服务可让条目一直待发，但不能触发自动删除；这区分了不丢失和保证送达。`docs/adr/0024-remote-client-mode.md:213`。 |
| 签名原串的 origin 比较／实际快照 | `closed` / `open` | 原串比较及 B5 正反例已闭合；具体快照仍是 Phase 5 待办。 |
| 投递证明的绑定、新鲜性与跨 host 复用 | `new-issue` | 用途、原服务 origin、仓库、请求 ID、整请求摘要已绑定；无新挑战，因而可离线预签和重发。问题不在绑定字段缺失，而在不同 host 被授权独立决定同一证明的结果。`docs/adr/0024-remote-client-mode.md:95`。 |
| v1 重发门误要求 adoption receipt | `closed` | 门只查账本、请求记录、投影任务，不再要求 v1 产生保留且无效的 adoption 类型。`docs/work/remote-mode-gates.md:23`；`docs/work/1b-b5.md:430`。 |
| Android 修订记录；D30 仍标待定 | `closed` | Android 旧记录现写明证据待取，真机门仍在；`1b.md` 已把收窄标为 D30 已定。`docs/adr/0024-remote-client-mode.md:357`、`docs/work/remote-mode-gates.md:121`、`docs/work/1b.md:27`。 |

### 签名、吊销与架构一致性

- **（1）自签与归属：**未找到 ADR 允许设备按原样签服务器字节的路径。Op、登记请求、会话证明、投递证明分别使用独立域并由设备构造；服务器 challenge 是会话消息的一个字段，不是让服务器任选整段签名输入。新投递证明在本机写待件时生成，不是服务器收到重发后要求的新签名。服务器仍可谎报读视图，诱导用户作出非本意的真实编辑；这是 D26 明示的信任边界，不等于服务器能伪造作者。`docs/adr/0024-remote-client-mode.md:91`、`docs/adr/0024-remote-client-mode.md:158`。
- **（2）批准、（3）吊销：**批准端验请求签名和摘要，核对仓库、origin 与带外指纹，构造精确的 `grantee`、`enrolment` 和获批 `authors`；账户认证、挑战所属会话及一次消费依赖服务，扩大能力须所有者明确选择。吊销命名一份 grant，整机撤权要覆盖该钥的每份 grant。冻结证明只允许投递，不能绕过 B5：其余验证通过时，所用 grant 的吊销在 Op 因果过去中则拒绝，与之并发则 v1 仍可接纳。没有把规则 v2 的时限算进 v1。`docs/adr/0024-remote-client-mode.md:117`、`docs/adr/0024-remote-client-mode.md:143`；`docs/work/1b-b5.md:369`。
- **（4）不丢已入队材料：**无匹配回执、`waiting`、意外 `forgotten` 都不能删件；终局拒绝须先持久保存材料再删队。成功 ACK 后的耐久性仍以诚实 host 先提交再回应为前提。除上述 **（5）跨 host 受理与 A1 的冲突**外，在此次 delta 与架构 §4–§7、ADR 0017–0019、D26/D30/D31/D33/D35/D37、B5 r9 的交界处，未发现另一项 D37 保证冲突。`docs/adr/0024-remote-client-mode.md:169`、`docs/adr/0024-remote-client-mode.md:204`；`docs/architecture.md:93`。

**未覆盖：**未运行 WS、桌面、Android、真实断电、备份回滚或多批准端产品实验；未验证签名实现、平台密钥能力或备份排除。未重审已签收的 Op v1 格式；规则 v2、封口、重入及 adoption 只核对交接边界。上述阻塞由 r6 明许的两台诚实 host 的执行顺序构成，不依赖这些未验证项。

## r7 check (2026-11-24)

- **Scope:** `468c8bafb..bea46c6d1`, effort `medium`.
- **Verdict:** not ready, on one blocker: one key enrolled through two origins could have two settlers (guarantee 5). Items 2–5 are closed, and there is one nice-to-have.
- **Response:** r8 (`6ba99a859`), "Changes in r8".

### Verbatim

**结论：not ready，暂不建议按 D37 接受。** r7 关闭了 r6 最直接的反例：一份已冻结、指向 A 的请求经 B 重发，B 无权另作终局判定，即使 B 已满也一样。剩下一个阻塞点：去重键是 `(RepoId, 设备钥, 请求 ID)`，结算服务却由**每份证明中的 origin** 选定。ADR 要求一个设备只有一个结算服务，但批准表和投递规则都缺少一项检查，能确保同一仓库、同一设备钥的两份有效证明只能指向同一结算服务。因此，“同键异内容总会遇到同一条记录”仍有反例，影响保证 **（5）一个请求一个效果**。其余四项保证在本次差异中未发现新的阻塞。

已逐字节核对证据包中的 diff 与 Git 的 `468c8bafb..bea46c6d1`，包内 13 份交叉引用文档也与 `bea46c6d1` 的 Git 对象一致。以下是规范推演。未修改文件，未将后续提交 `fb8aa23a3` 纳入结论。

### 五项复核

| 项目 | 状态 | 结论 |
|---|---|---|
| 1. 唯一结算者 | **open** | 同一 origin 下，A 提交后丢 ACK，经 B 重发仍取 A 的原回执；B 的容量无关。同键异摘要由 A 的同一记录返回稳定冲突。回执按仓库、原钥、ID、整请求摘要匹配，乱序不能删错件。两份证明分别指定 A、B 的情形仍未封住。见 ADR 96、207–217 行，gate 87–88 行。 |
| 2. 服务永久消失 | **closed** | 按 ADR 209、260 行，条目可永久待发；切换可取消，也可由用户明确放弃。材料仍在，其他主机也没有执行第二次，因此属于未送达，不违反（4）或（5）。现有文字已涵盖无限等待；v1 无需提供改投服务的操作。 |
| 3. “为什么只命中一行” | **closed** | ADR 196–201 行已把结论限定在结算主机的当前状态。若父 Op 先由另一请求接纳，子请求的结果确实可以改变。gate 78–83 行也区分父 Op 是否已接纳，未发现跨请求到达顺序无关的承诺。 |
| 4. 签发崩溃与旧备份 | **closed** | 就 D37 的授权效果而言，先持久记录再发送足以防止无记录放出 grant；它**不能保证签名器只被调用一次**。签后记前崩溃可导致重签，第一份签名从未放出。恢复到早于已放出 grant 的备份必须暂停；若始终不能确认记录完整，合法批准也可永久停住。D37 未承诺签发服务必可恢复。见 ADR 127–139 行，gate 109–115 行。 |
| 5. URL 快照 | **closed** | 作为 v1 设计可接受。服务和所有者设备各自从连接 URL 导出预期 origin，直接与签名请求内的原串比较。具体快照仍是 Phase 5 交付物。批准表中只有预期 origin 的导出依赖该快照；签名、摘要、仓库、账户、挑战、指纹及 grant 字段检查没有第二处隐含的 URL 解析。见 ADR 118–127、318 行，B5 395、409 行。 |

### 发现

**BLOCKER — ADR 96、118–127、131、147、207–217 行；gate 88 行 — 结算服务的选择没有绑定到去重键的稳定主体。** 取同一仓库 `R`、设备钥 `K` 和两个提供该仓库服务的不同 origin A、B。分别用各自的合法挑战提交登记请求；两份请求的 `server` 都与各自连接相符，摘要不同，因而“每个 digest 至多一份 grant”也允许两次批准。ADR 147 行明确允许一把钥持有多份 grant。现在用 `K` 为 `(R,K,7)` 签两份不同内容的请求，各含一个不同的有效编辑，投递证明分别命名 A、B。两台诚实主机都收到以自己为结算者的证明，都能在各自空的去重记录中首次提交。**两项编辑均生效，直接违反（5）**；四字段回执匹配只能防止删错本地条目。第 207 行虽要求一个设备的所有请求归同一服务，却没有规定哪个可信记录能让第二次登记或第二个结算者识别冲突。**最小修复**是让已有的串行签发记录同时固定 `(RepoId, 设备钥) → 结算 origin`，批准同钥后续登记时拒绝不同 origin，结算时校验证明与该绑定一致。给 gate 88 增加“两次登记、两个 origin、同钥同 ID 异内容”一例。无需改动 Op v1。

**NICE_TO_HAVE — ADR 131–136、207–219 行 — 把两处保证的边界就地写明。** 签后记前崩溃时，重试可能再次调用根钥签名；可观察的承诺是“每个 digest 至多放出一份 grant”。同样，结算服务若恢复到请求事务之前，按 218–219 行应答 `unknown`，207 行“重发返回原回执”的表述却没有就地注明这项例外。最小修复是分别注明“至多放出一份”和“恢复点包含原事务时”；已有崩溃与备份门无需改变。

**签名、吊销和架构交界。** ADR 92–98、148–152、160–173、183–185 行要求设备分域构造签名输入。origin 是其中一个字段；转发主机拿到的是已冻结的请求和证明，没有让设备签任意服务器字节的入口。已知吊销后投递无需补签，Op 仍按 B5 的因果过去校验，D26 对服务器读视图和确认耐久性的信任边界也未扩大。远端请求由指定服务结算，与 ADR 0019 的对等 Op 同步可以并存。在架构 §4–7、ADR 0017–0019、D26/D30/D31/D33/D35/D37 和 B5 r9 的相关交界，未发现其他由 r7 引入的保证冲突。

**未覆盖**

- 未运行 WS、多服务、根钥签名器、断电或备份恢复实验。gate 是验收脚本，不能作为已通过的运行证据。
- 未核验 Phase 5 的实际 URL 快照、协议字节或 Phase 6–8 的平台实现。URL 判定仅依赖仓库内已签收的 B5 输入与比较规则，没有需要外部资料裁决的标准事实。
- 未重审 Op v1 格式、rules v2 或 adoption，仅核对 r7 对这些边界的依赖。

## r8 check (2026-11-24)

- **Scope:** `bea46c6d1..6ba99a859`, effort `medium`.
- **Verdict: PASS, no blocker.** The reviewer recommends owner acceptance of r8 under D37.
  - The two-origin case is closed.
  - So are a key granted first in full mode, two owner devices sharing the issuance record, the first-binding race, a lost or restored record, the settling service gone or rolled back, and moving to a new service.
- **Two should-fix items,** both applied after the check: a negative gate for a proof that names the wrong settler, and the restore condition on the "same record" sentences.

### Verbatim

**PASS / no blocker。建议所有者按 D37 接受 `6ba99a859` 的 ADR 0024 r8。** r7 的反例需要 A、B 都有权为同一把钥结算。r8 在首次远端登记时把 `(RepoId, 设备钥) → 结算 origin` 固定在唯一、持久、串行的签发记录中，后续登记和结算都受它约束。两份合法挑战可以同时存在，两份由 K 签出的投递证明也可以同时存在，但它们不能赋予两个服务结算权。按 r8 明定的备份边界，未发现新增的 D37 阻塞。最值得补的是一条负向 gate：**B 收到一份签名有效、点名 B、但与 K 的既有绑定 A 冲突的证明。**

已将证据包中的 diff 与 Git 的 `bea46c6d1..6ba99a859` 逐字节比对，13 份仓库文档也均与 `6ba99a859` 的 Git 对象一致。以下是对该提交的规范推演，未修改文件。

### r7 反例与逐项判定

| 项目 | 状态 | 判定与证据 |
|---|---|---|
| **1 · r7 双来源、同钥同 ID 异内容** | **closed** | 设 A 先获批。A、B 各自的挑战均可合法，两个登记摘要也可不同；但签发记录已固定 `(R,K) → A`，B 的批准必须拒绝。K 为编辑 `x` 签出点名 A 的证明，A 可对 `(R,K,7)` 提交。K 为另一编辑 `y` 签出点名 B 的证明，即使签名有效，B 仍不满足第 211 行的绑定条件，无权提交。若 `y` 的证明也点名 A、经 B 转发，则由 A 的同一条记录返回异内容冲突。前一种情形无需承诺某个具体错误码，只须 B 没有产生效果。ADR 128–140、211–224；gate 87–89。 |
| **2a · full 与 remote 共用 K** | **closed** | full grant 可以是 `enrolment=None`。先 full 后 remote，首次远端登记才固定 origin；先 remote 后 full，新增普通 grant 也没有改绑权限。B5 甚至给出了同一把 `D2` 同时持有 `Some(digest)` 和 `None` 的 `g4/g5`。普通 grant 可以授权其范围内的 Op，单凭它不能证明任何 host 是 K 的远端结算者。没有已确认的远端绑定时，也就没有主机满足第 211 行。B5 §B.4–B.5、461–462；ADR 129、133–135、147、211–215。 |
| **2b · 两台 owner 设备** | **closed** | 允许两个批准者，要求两者经过**同一份串行记录**。即便双方使用不同挑战、竞争不同摘要，先完成的批准已经固定 `(R,K)`；后一个批准者必须看到该决定，否则暂停。每台设备各留一份记录后独立放行，直接违反第 139–141 行。ADR 129、133–141。 |
| **2c · 首绑竞争、丢记录、旧备份** | **closed** | 已记录但尚未发出的 grant 在恢复后原样重发；签过但尚未记录的 grant 从未放出。若 A 的 grant 已放出，此后记录丢失、回滚或完整性无法确认，批准须暂停；空记录和不完整的账本视图均不能使 B 成为“首次”登记。这里允许批准长期停顿。ADR 133–141；gate 110–115。 |
| **2d · 结算服务永久消失或回滚** | **closed，限文中范围** | A 永久不可达且设备尚有待发条目时，该条目可无限期保留，B 不接管结算。A 恢复到原事务之前时，对旧请求答 `unknown`；设备若仍有条目，可重发原字节。**此时无法承诺跨回滚仍有历史上的至多一次效果。** 若设备已凭 `committed` 删件，也无法从设备恢复该编辑。这两个边界分别见 A1 的备份限定和 D26 的确认耐久性约定。ADR 175–177、214–226；gate 30–33。 |
| **2e · 换服务与旧钥 outbox** | **closed** | 新钥用于新服务上的新请求。旧条目保留旧钥、原 ID、原字节及点名 A 的冻结证明，可经授权渠道转发给 A，无须旧钥补签。A 永久消失时，旧条目仍可保留，最终送达没有保证。新钥下同为 ID 7 的回执不能删除旧条目。ADR 135、153–155、216–219、238–241、263–267；gate 87–90。 |
| **3 · 每个摘要至多放出一份 grant** | **closed** | “一份”指一份不同的 grant。签后记前崩溃可能导致再次签名，第一份从未放出；记后发前崩溃，或已发送但对方重试，都只重发记录中的同一份。若旧备份无法证明完整性，则暂停。措辞与这三个结果一致。ADR 128、133–144；B5 §B.5；gate 110–115。 |

### 发现

**SHOULD_FIX — ADR 决定 6，第 211–215 行；gate 第 88–89 行 — 补测“证明点名本机，但钥绑定别处”。** 现有 gate 分别验证 B 拒绝第二次登记、B 转发点名 A 的证明。一个错误实现即使只检查 `proof.origin == self.origin`，也能通过这两步；若再收到 K 签的、点名 B 的 `y`，它就可能在 B 的空记录中提交第二项编辑。第 211 行已经排除了这种行为，因此这是验收覆盖缺口。最小修复是在 gate 88 加上上述输入，断言 B 即使已有 K 的有效普通 grant，也不能写入 Op、结算记录或投影任务。同一断言可覆盖尚无远端绑定的 full-only 钥。[r8 决定 6](<../../docs/adr/0024-remote-client-mode.md:211>) · [r8 gate](<../../docs/work/remote-mode-gates.md:88>)

**SHOULD_FIX — ADR 决定 6，第 214、217、225–226 行 — 给“总会返回稳定冲突”加上同一个恢复条件。** A 提交 `x`，另一个 peer 已取得 `x`。A 随后恢复到该事务之前，此时同一 `(R,K,7)` 的不同编辑 `y` 到达 A。结算者仍然唯一，但 A 已没有原摘要可供比较；若接纳 `y`，同步后两项编辑都可能可见。第 225 行明确将去重保证限于包含原事务的备份，因此这没有突破已声明的保证；第 217 行的“always”单独阅读却给出了更强承诺。最小修复是在该句沿用第 214 行的状态保留条件。[r8 去重与恢复条款](<../../docs/adr/0024-remote-client-mode.md:214>)

### 与既有契约的一致性

在 architecture §4–7、ADR 0017–0019 与 B5 r9 的交界处，未发现 r8 引入的新矛盾。origin 绑定约束远端请求由谁结算。设备仍自行构造并签署 Op，作者和能力仍取决于引用的 grant，其他 peer 仍按账本事实接纳并同步 Op。绑定无需写进 Op v1，也无需 peer 查询 owner 的签发记录。撤销仍按 grant 和因果过去判定，已冻结的投递证明允许已知撤销的设备交付旧条目。D26/D30 的出队与耐久性边界、D31 的 v1 保留规则、D33 的 adoption 延后和 D35 的格式签收均未被改动。[B5 §B.5](<../../docs/work/1b-b5.md:406>) · [架构 §6](<../../docs/architecture.md:91>) · [所有者决策记录](<../../docs/research/2026-11-18-decision-log.md:38>)

**未覆盖**

- 未运行双主机 WS、双批准者竞争、崩溃注入或备份恢复实验。以上 `closed` 均指规范判定，gate 尚无执行回执。
- 未核验 Phase 5–8 的协议字节、UI、平台密钥存储或 URL 解析实现。此次结论只依赖仓库内的一手契约，无需以外部标准事实裁决，故未作网页检索。
- 未重审 rules v2、adoption 或 Op v1 格式，也未将后续 HEAD `bf8bc603f` 的内容计入结论。
