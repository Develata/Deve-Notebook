# B5 Op v1 encoding spec r2 — GPT-6.2 review (2026-11-24)

- **Scope:** `docs/work/1b-b5.md` draft r2 at `ffba41f8a`, together with the throwaway fixture model (session scratchpad, not in the repository).
- **Run:** `gpt-6.2-astra`, effort `xhigh`, read-only, exit 0, at most about 15 min.
- **Verdicts:** Part A not ready; Part B not ready.
- **Findings:**
  - **7 blockers:**
    - the stage 2–4 rejection records against the kept signature;
    - `held` against a permanent rejection;
    - three adoption histories: a delete-dependent edit, full merge after a pure reuse, and a sync prefix between a decline and its receipt;
    - enrolment approval;
    - fixture and model fidelity.
  - **8 should-fix items:**
    - concurrent receipts;
    - tree declines;
    - receipt size;
    - declines crossing a v2 horizon;
    - the theorem's quantifiers and the anchor note;
    - the wording on adopting control ops;
    - unknown heads and the stage-3 order;
    - the G1 and G6 options.

    The spike 4 walk also needs a start-of-paragraph variant.
  - **1 needs-verification item:** the model compares final states only.
- **Confirmed by the reviewer:**
  - **Ed25519 (§A.5):** matches the pinned sources. Only vector 3 of the 12 in "Taming the many EdDSAs" is accepted.
  - **Canonical encoding:** no field value with two encodings.
  - **The r2 walk's first history:** `ab22`, `ab23`, `ab1123`, `ab3`.
  - **The model run:** the reviewer reproduced it.
  - **G-1:** independently recomputable. The reviewer's byte counts and hashes in the verbatim text below are a cross-check target for the repository's own independent script, not spec content.
- **Claude's verification and response:**
  - **Blockers 1 and 2** were confirmed by a model extension, `model2`.
    - Its per-delivery run passes: 69 ops over 3,000 orders.
    - So does its hold case in three orders.
    - Mutation checks show that both new rules discriminate.
  - **The model's stage order** (signature before repository) was confirmed and fixed.
  - **Adoption.** Two adoption designs have now each produced new classes of blocker: r1's generated ops, and r2's reuse with declines. This is the pattern that led to D31. G8 therefore goes to the owner as a decision: reserve adoption under rules v1, keep a reduced subset, or iterate.
  - **The r3 changes so far** cover everything that does not depend on G8.

## Review, verbatim

**Part A — `not ready`。** §A.5 的 Ed25519 接受方程与固定版本源码相符。阻碍签核的是 §A.4 和 §A.7 对验签前拒绝记录的矛盾，以及 `held`、永久拒绝和重复投递之间尚未定义完整的状态转换。

**Part B — `not ready`。** G8 的示例在“修改第二段的最后一个字符”这一条历史上成立。但已有合法收据能让全量合并产生 `EmptyUndo`，已有合法提案无法用规定的 decline 操作部分采纳，而且同步 peer 可以在看到原始收据前把 decline 当作普通提案修改合入。冻结 `{source_branch, adopted}` 前需要裁定这些历史的结果。

审查基线为干净的 `main@ffba41f8a7cbe96a152175a42f5087f836444238`。仓库正文、r1 审查记录和 Git 生成的 r1→r2 diff 均与证据包逐字节相符。下文区分了实际运行结果、从规则推出的反例和仍待实现验证的项目。全程只读。

## BLOCKER

1. **BLOCKER — Part A，§A.4、§A.7 阶段 2–6 — 一类必须保存的记录不可能取得规定的签名。** 完整 frame 的 body 只有 `00 00` 时，阶段 2 必须按 `OpId` 永久拒绝。另一个例子是阶段 3 拒绝的小阶 `signer`，它在 §A.5 下根本不可能提供合格见证。但 §A.4 要求为每个 body-rejected `OpId` 保存 body 和首个验过的签名。再次投递还会先在阶段 2–4 返回，抵达不了阶段 5 所写的早期拒绝 duplicate 分支。实现者由此会得到不同的存档内容、重复响应和存储成本。**最小修复**是区分验签前的 body 拒绝记录和带见证的记录，规定各自保存、导出什么；把早期拒绝的缓存查询放到实际可达的位置，并限定到对应仓库。用 `rules=0`、小阶 signer、错误仓库各做首送和重送断言。[§A.4](<../../docs/work/1b-b5.md:136>) · [§A.7](<../../docs/work/1b-b5.md:194>)

2. **BLOCKER — Part A，§A.7 阶段 7、11–12及 parked 事件 — 同一输入同时适用 `held` 和永久拒绝两条规则。** 令 `c` 依赖 `h` 和 `r`，先送 `c` 使其 parked，再令 `h` 进入 hold，最后令 `r` 永久拒绝。事件规则把 `c` 转为 held，之后只规定了对 *parked* 子项传播拒绝。若先知 `r`，阶段 7 则直接拒绝 `c`。同一副本上也有歧义：某 DAG 已 hold 后，下一条父项齐全但位置越界的操作，按“所有后续操作都 hold”应 held，按阶段表及现有内核应先得 `OutOfRange`。限外副本可以有不同接纳前缀，这个已披露的代价并不能告诉实现者在上述状态返回什么。**最小修复**是给 held 指定记录、重送和唤醒规则，固定独立永久拒绝、DAG 停服和已能判定的错误之间的优先级；明确 hold 是否可解除及解除后的传播。缩容测试应断言上述两个顺序和一次重送。[状态转换](<../../docs/work/1b-b5.md:231>) · [内核先判有效性再报容量](<../../crates/deve-crdt/src/text/egwalker.rs:979>)

3. **BLOCKER — Part B，G8、§B.6 部分采纳 — 依赖于一次删除的修改，无法按规定保留原字符身份。** 基线为 `ab`。agent 在同一 intent 内先删除原来的 `b`，再基于该删除插入 `X`。人只想采纳插入。闭包要求把两条都带入 MAIN；批准者再签多少条 `Delete` 都不能让原来的 `b` 回来。重新插入同值 `b` 会改变 `CharId` 和作者；`Undo(agent,intent)` 又同时撤销 `X`。即便把控制操作也叫 decline，后续 `Undo(批准者,receipt-intent)` 只覆盖 primary，取消控制操作需要指名它的 `Revert`。**最小修复**是先限定 v1 可执行的部分采纳，遇到该历史在签名前给出确定结果，并让 owner 决定是否接受限制。若承诺支持该历史，收据或控制语义必须能引用精确的待恢复效果。验收比较字符 ID、作者和后续全量合并结果。[§B.6](<../../docs/work/1b-b5.md:412>) · [Undo 的覆盖与控制操作规则](<../../docs/work/1b-undo.md:90>)

4. **BLOCKER — Part B，§B.3、§B.6 全量合并 — 对规范自己的纯复用夹具，命令没有合法的第一步。** `R1` 的 intent 只属于 Repository 收据。按第 422 行在 MAIN 撤销 `(P,R1)`，没有任何同 DAG primary 可覆盖。我把该 `Undo` 加到模型，父为 `{x2}`、`auth_deps={R1}`，实得 `EmptyUndo`。第 423 行也有两个边界：全数已可见时，空 `adopted` 违反阶段 3；B 上若有合法 `Anchor`，“每个尚未可见的 B 操作”会选到 §B.6 禁止采纳的治理操作。另外，§B.3 定义的 `view` 本身不含收据。**最小修复**是规定合并读取的有限版本 `V`，从 `V` 查收据，只对确有待解除 decline 的每个文档或树 DAG 生成控制操作，父闭包覆盖其目标；仅采纳剩余文本、树操作，空步骤跳过。还要固定重复合并的效果，避免每次新增一个以后须分别 `Revert` 的 `Undo`。[全量合并](<../../docs/work/1b-b5.md:420>) · [夹具 R1](<../../docs/work/1b-b5.md:499>) · [每 DAG 一次 Undo](<../../docs/work/1b-undo.md:183>)

5. **BLOCKER — Part B，§B.6 第 412–431 行 — 一个同步前缀不足以区分临时 decline 和应永久保留的审阅修改。** 设备一签 `d` 和收据 `R2`。设备二先收到 `x1,x2,d`，尚未收到 `R2`，此时执行全量合并。它看不到需要撤销的收据，能合法地用自己的收据采纳 `{x1,x2,d}`。我在去掉 `R2` 的模型上检查了这张新收据，结果为 `admit`。随后收到原 `R2`，其冗余采纳不会恢复被删段落。设备二若把无收据的审阅删除一律跳过，又会丢失同一前缀下人有意保留的普通修改。ADR 0024 的 outbox 原子性只约束提交 host。**最小修复**是为命令规定可判定的审阅边界，使 peer 能从签名事实识别临时操作，或使它只合并已明确完成的审阅版本。补一条两存储测试，在 `d` 与 `R2` 之间执行全量合并。单纯重排本机命令不能关闭这个反例。[§B.6](<../../docs/work/1b-b5.md:418>) · [ADR 0024 决定 6](<../../docs/adr/0024-remote-client-mode.md:148>)

6. **BLOCKER — Part B，§B.5 批准步骤 2–5 — 存在的账户、已消费的 challenge 和本次认证会话没有被要求相互匹配。** 考虑认证账户为 `p`、请求内 `account=q`、两账户都存在的负例。照步骤 3 查得的是 `q` 的 ActorId；步骤 4 只问 challenge 是否已消费一次。请求签名能证明设备同意这些字段，无法证明提交会话有权代表 `q`。同样，“显示 fingerprint”少了 ADR 明定的与设备端所示值核对。错误根签 grant 在 peer 端仍然有效。**最小修复**是在批准端要求请求账户等于认证登记会话的账户，保存并核对 challenge 的签发上下文与唯一消费的请求摘要；签根钥前核对设备指纹，显示最终 actor、分支、能力和租期。用跨账户、已消费给另一摘要、指纹不符三个负例验证。peer 的离线验证规则可以保留。[§B.5](<../../docs/work/1b-b5.md:382>) · [ADR 0024 决定 4](<../../docs/adr/0024-remote-client-mode.md:77>)

7. **BLOCKER — Part A/B 的审查证据，§F、导言第 17 行 — 66 行不能独立实例化，其中部分首错与模型不符。** `04-model.py` 的文本操作没有 `pos/text/len`，树移动没有 `name`，revocation 没有 `reason`，大多数 grant 缺少标签和租期等字节。给 `ma` 填入越界位置，或给 `m6` 填入非法名字，模型结果不变，真实流水线的结果会变。另一个已实测的差异是给 `x8` 一个坏签名，模型返回 `BadSignature(copy)`，规范先在阶段 4 返回 `WrongRepository`。模型也没有 held、签名字节或文本回放。**最小修复**是补齐每行的规范输入或可复算的统一默认值，固定每项正文断言所在的版本，把模型报告限于实际建模的规则。对复制事件断言逐次返回，对语义事件用独立回放断言。G‑1 可以按已有安排在 Rust grant encoder 前发布，不必为修正文档证据而先写 `deve-ledger`。[§F](<../../docs/work/1b-b5.md:433>) · [模型的语义检查](<scratchpad:b5-r2-review/bundle/04-model.py:299>) · [模型的投递入口](<scratchpad:b5-r2-review/bundle/04-model.py:317>)

## SHOULD_FIX

8. **SHOULD_FIX — G8、§B.6 — 并发收据可以使两个批准者各自选中的内容都消失。** 对同一提案 `XY`，P 只采纳 `X` 并删除 `Y`，Q 同时只采纳 `Y` 并删除 `X`。两张闭合收据都有效；合流后两个删除都有效，MAIN 为空。顺序执行第二次部分采纳也有类似问题，重新列出已经可见的 `Y` 无法解除第一次的删除。继续写提案的 agent 还会以已包含 decline 的正文为基线。**最小修复**是请 owner 明确多次批准合并的是“所选部分的并集”还是“所有批准者的普通编辑效果”，并规定基于哪个提案版本继续写、何时要重新审阅。两张并发收据及中间一次 agent 写入应进入夹具。这里的 CRDT 可以完全收敛，争议在收敛出的产品结果。[冗余采纳及 decline](<../../docs/work/1b-b5.md:404>) · [并发删除语义](<../../docs/work/1b-undo.md:110>)

9. **SHOULD_FIX — G8、§B.6 的 tree decline — 把节点移回旧目录可能覆盖本应保留的人工移动。** 节点 `n` 原在 `P`。提案先移它到 `Q`，再做另一个依赖此移动的树修改。批准者只要后者，于是签一条 `n→P` 作 decline。同时 MAIN 上有人把 `n` 移到了 `R`。取人工移动的 Lamport 值小于 decline，排序回放后 `n` 在 `P`。仅采纳所选树修改时应保留的 `n→R` 被这条补偿移动覆盖。**最小修复**是将有竞争移动的树部分采纳列为需重新审阅的情形，或定义能过滤指定 move 的表示。夹具须比较 `(NodeId,parent,name)`，包括后来因撤销而重新有效的移动。[树撤销语义](<../../docs/work/1b-undo.md:166>) · [move-op 原论文](https://martin.kleppmann.com/papers/move-op.pdf)

10. **SHOULD_FIX — G8、G9、§B.6 — 一张收据不能承载任意大小的闭合集合。** 一条此前未采纳的 32,768 个小操作的提案链，仅 `adopted` 的 ID 就恰好占满 1 MiB，再加信封即被拒绝。拆成数张收据会使 peer 看见中间状态，改变 §B.6 用单张收据保证的可见性。**最小修复**是给命令规定可计算的上限和超限结果，或由 owner 选择一种有明确可见性语义的分批或按 frontier 表示的方案。无需改变单个普通 op 的大小上限。[G9](<../../docs/work/1b-b5.md:38>) · [收据编码](<../../docs/work/1b-b5.md:175>)

11. **SHOULD_FIX — §B.6、§A.8 的 v2 读取合同 — 全量合并依赖 decline 将来仍可撤销。** 部分采纳之后提案长期开放，若 v2 的 undo horizon 已覆盖 `d`，后来合并时的 `Undo` 不能覆盖 `d`。一个 intent 中一些 decline 已冻结、另一些未冻结时，还可能只恢复一部分。即使完整原件都在归档，D30 的冻结语义仍然生效。**最小修复**是把“开放的部分采纳跨越 horizon”加入 v2 约束，决定是阻止这类 decline 被冻结、明确使合并过期，还是用其他合并表示。若需要识别待恢复的 decline，须在 v1 收据签核前说明如何从历史识别。[D30](<../../docs/work/1b.md:34>) · [覆盖条件](<../../docs/work/1b-undo.md:62>) · [v2 对历史的要求](<../../docs/work/epochs-v2.md:49>)

12. **SHOULD_FIX — §B.3 定理及 anchors — 父闭包证明成立，创建节点所在集合及收据所在位置写错了。** 取最小历史 `c0:Tree → t0:Doc(c0)`。限制到 `Doc(c0)` 的视图不可能包含 `c0:Tree`。正确命题是：对有限、按两组依赖闭合的已接纳 v1 版本 `V`，每个 DAG 的视图对 own-DAG parents 闭合；每个可见文本操作的创建移动属于**未按 DAG 限制的** `view(V,b)`。证明分别使用本分支操作入账时的父可见性、收据的逐父与建档闭包，以及 proposal 继承 MAIN 的规则即可。另取 `F={ma}`：`R1` 是 `ma` 的祖先，锚点有效，我也在模型上得到 `admit`。第 328 行声称 frontier 要包含 receipt，实际只需 `closure(F)` 包含见证。**最小修复**是改正这两个量化范围，加入 `{ma}` 正例，并将可回放结论限定于内核可容纳的有限视图。按原文字面，定理状态为 `rejected`，证明欠缺集中在创建移动的集合类型，父闭包引理可以保留。[定理与 anchor](<../../docs/work/1b-b5.md:312>) · [内核要求的有限版本](<../../docs/work/1b-undo.md:68>)

13. **SHOULD_FIX — §B.1、§B.4、G4/G8 — 控制操作采纳权限有两种不同的描述。** 令 A 在提案上签 `Undo(target_author=P)`，P 要采纳它。P 若亲自在 MAIN 签同载荷，只需 `UNDO_OWN`；按 §B.1 的 `edge(P,c)`，由于 `c.author=A`，需要 `UNDO_ANY`。因此持 `ADOPT|UNDO_OWN` 的 P，按第 361 行的说明会预期成功，按表和模型会被拒。另一个需要签清的边界是，MAIN-only `ADOPT` 能从任意来源提案引入 primary，但不能在来源提案签部分采纳所需的文本或树 decline；替其他批准者解除 decline 还需要 MAIN 的 `UNDO_ANY`。**最小修复**是让说明直接引用 `edge` 定义，把来源分支权限和完整命令所需权限写入 G4/G8，并加入上述“采纳别人替我签的 Undo”向量。[每类权限](<../../docs/work/1b-b5.md:265>) · [存在歧义的说明](<../../docs/work/1b-b5.md:357>)

14. **SHOULD_FIX — §A.7 阶段 2–3、G10 — 未来版本重新取得和阶段内首错仍缺合同。** 一个未知版本的独立 head 若没有已知子项，升级前又未存其 hash，“按缺失 hash 重取”必须依靠 peer 再次通告 head。另一个输入是 `Move Existing(ROOT)` 且 `name=""`，阶段 3 同时适用 `ReservedNode` 与 `InvalidName`，表中没有规定哪个优先。这关系到稳定错误和断点恢复。**最小修复**是给未知 head 指定重发现来源或保留有界引用，并明确双重阶段 3 错误的顺序。frame 总长度也应规定使用 checked arithmetic，以便 32 位读取方安全处理接近 `u32::MAX` 的长度前缀。[阶段表](<../../docs/work/1b-b5.md:208>) · [未知版本重取](<../../docs/work/1b-b5.md:231>)

15. **SHOULD_FIX — G1、G6、G10 及两部分签核边界 — 部分选项被写成了必然结果。** G1 的随机 `RepoId` 也可以配合受信邀请钉住 `(RepoId,root)`。G6 的自认证 ID 可以继续承诺创世根，同时由未来规则认可旧根授权的继任钥；旧钥有计划轮换与旧钥已经丢失需要分开裁定。Part A 同样直接编码 G3、G4、G5、G8、G9 的决定。例如改变 G8 就会改变 `0x13` 的编码，而 G10 没有这一项。**最小修复**是将这两种信任与恢复选项列准，标明 Part A 对具体 G 决定的条件依赖；把五种状态、duplicate 响应与 epochs-v2 约束 3 的对应关系也列为签核内容。[owner 问题](<../../docs/work/1b-b5.md:19>) · [既有分层及投递结果](<../../docs/work/epochs-v2.md:53>)

## Spike 4 独立推演

用例中的 grant、创建移动及 receipt 都放在相应 ledger cut 中，正文位置只沿文本父解释。我按参考内核的可见性和包含墓碑的 `rightOrigin` 规则，独立计算了两条线性历史。下表是语义复算结果。FugueMax 和 Eg-walker 原文支持位置、排序和父版本模型，项目的持久撤销规则来自已签核的 undo spec。[参考内核](<../../crates/deve-crdt/src/text/reference.rs:617>) · [项目撤销语义](<../../docs/work/1b-undo.md:100>) · [FugueMax 原论文](https://arxiv.org/abs/2305.00583) · [Eg-walker 原论文](https://arxiv.org/abs/2409.14252)

| 依赖情形 `x1 → x2` | 部分采纳后 | 人改一字后 | 全量合并后 | 异机撤销 agent intent 后 |
|---|---|---|---|---|
| 改最后一个 `2`，即 `Delete(3,1)`、`Insert(3,"3")` | `ab22` | `ab23` | `ab1123` | `ab3` |
| 改第一个 `2`，即 `Delete(2,1)`、`Insert(2,"3")` | `ab22` | `ab32` | `ab3112` | `ab3` |

第一行支持 r2 的 walk。最终 `3` 是 `(e2h,0)`，作者为 P；恢复的 `11` 和仍在的 `2` 保持 A 的原 ID。r1 备选中，`x1` 与批准者生成的 `y` 同位并发，整段顺序取决于 ID；撤销 A 后，P 名下的替代文字继续存在。这一比较也成立。

**SHOULD_FIX — G8 walk 第 50–55 行、§F 的 `ua` — 当前示例只检验了修改落在段落末端的情形，且没有第二设备签发。** 第二行中，插入 `3` 时左邻是 `b`，遍历中的下一个节点是被隐藏的第一个 `1`。解除 decline 后，人的 `3` 出现在恢复的第一段前。若提案上的 agent 在同一边界继续写，也会遇到同样的定位语义。字符和作者都保住了，段落位置发生了用户能看见的变化。另外，`ua` 与批准者操作都使用 `D1/P/g1`，夹具中的 `D2` 没有 MAIN `UNDO_ANY`。**最小修复**是固定两个替换位置及预期 ID，由 owner 裁定段首结果；给第二设备适当授权，从独立存储重建后由它签 `ua`。路线图要求 Phase 4 完成双存储演习，Phase 5 才经真实同步重跑，§B.6 将命令只归入 Phase 5 应一并修正。[walk](<../../docs/work/1b-b5.md:43>) · [签发者夹具](<../../docs/work/1b-b5.md:503>) · [Phase 4 验收](<../../docs/roadmap.md:82>)

## 夹具、编码和签名的实测结果

从仓库外以 `python3 -I -B` 重跑原模型，得到 **66 条、3,000 个顺序、46 admitted、20 rejected、最终 0 parked**。两个版本用例另行运行通过。生成表与 §F 表逐字一致。我也只在内存中将吊销检查改成读取整个副本，正序与逆序立即出现差异，复现了文档所说的 mutation check。[原模型运行与比较逻辑](<scratchpad:b5-r2-review/bundle/04-model.py:358>)

以下覆盖全部 20 个预期拒绝。结论以未给出的字段均补为合法值、签名有效为前提。就这个前提下的依赖图、分支和授权而言，首错与表相符。

| 阶段 | 夹具 | 实际触发条件 |
|---|---|---|
| 4 | `x8` | 仓库不同 |
| 7 | `q2` | 父 `s2` 永久拒绝 |
| 9 | `tw`、`mb` | 分别为父目标错误、缺少使 `x2` 在 MAIN 可见的收据见证 |
| 9 | `t5a`、`t5b`、`t5c` | 创建移动不在 past、创建的是 Dir、创建的 Doc 对 MAIN 不可见 |
| 9 | `R1bad`、`AN1`、`AN4` | 分别为漏 `x1`、见证在命名 cut 外、frontier 含可比较的两项 |
| 10 | `s2`、`k3`、`k2`、`k4`、`s9` | 前两项已见吊销，后三项依次为作者、分支、签名钥与 grant 不符 |
| 10 | `v2`、`w`、`RA` | 混合目标需 ANY；同作者 revert 继承 `u` 的 ANY；采纳其他作者的控制操作需 ANY |
| 11 | `m6`、`m9` | 分别为已知 Doc 被用作目录、Existing child 未在树 replay past 创建 |

**NEEDS_VERIFICATION — §F、P3 — 模型比较的只有每个符号 ID 的最终状态。** 第 379 行丢弃 `deliver()` 的返回值；所谓 late replay 是紧跟原投递的相邻副本；未知版本没有混入 3,000 个顺序。实现即使对 duplicate 报错，最终集合也可能全绿。`s1/r3` 能证明与吊销并发，但模型没有 `LeaseExpired` 原因。S5‑1 的因果边已正确区分 ledger past 与 replay past，删除 `(t0,1)` 及最终 `Xa` 没有在此模型中执行。**最小修复**是增加逐投递返回值、隔开后重送、两个有效签名、held 与 rejected 混合依赖、明确 `LeaseExpired` 的断言。各组正文应指定自己的 cut，整张 66 行表同时还包含撤销 `t0` 等其他 MAIN 操作。[模型投递循环](<scratchpad:b5-r2-review/bundle/04-model.py:370>) · [路线图的 `Xa` 判据](<../../docs/roadmap.md:32>)

**规范编码。** 在已列的 v1 字段上，我没有找到同一已解码字段值必须接受的两种 body 编码。固定宽度、原始字节上的严格集合顺序、选项标签、严格 UTF‑8 与禁止尾字节共同支持这个结论。实现时 `authors` 是变长记录列表，预分配只能采用最小记录尺寸给出的上界，并逐项校验；`Frontier::from_iter` 的排序去重不能替代原始检查。两个不同的有效签名先后次序可以改变导出的精确 frame。G10 已经披露“首个有效见证”这个存档决定，P3 所比较的 `OpId` 集合不会检出 frame 差异。[编码义务](<../../docs/work/1b-b5.md:59>) · [实际 Frontier 实现](<../../crates/deve-model/src/frontier.rs:48>)

**Ed25519。** 已对照本机 `ed25519-dalek 2.2.0`、`curve25519-dalek 4.1.3` 和 `ed25519 2.2.3`。`Signature::from_bytes` 拆分 `R/S`；关闭 `legacy_compatibility` 后检查 `S<ℓ`；`verify_strict` 排除小阶点，使用约化后的 SHA‑512 challenge，重新压缩计算结果并逐字节比较 `R`。公钥规范性确实需要 r2 写出的 `to_edwards().compress()`。我另外取作者发布的 12 个向量，按 §A.5 四条方程独立计算，编号从 0 起，**仅 3 通过**。因此未发现 §A.5 的接受集合错误。RFC 8032 允许带余因子的检验，ZIP‑215 明确采用带余因子的规则；项目互操作依据应保留现在写出的精确方程。[dalek 2.2.0 验证源码](https://docs.rs/ed25519-dalek/2.2.0/src/ed25519_dalek/verifying.rs.html#357-379) · [curve25519-dalek 固定提交](https://raw.githubusercontent.com/dalek-cryptography/curve25519-dalek/5312a0311ec40df95be953eacfa8a11b9a34bc54/curve25519-dalek/src/edwards.rs) · [ed25519 2.2.3](https://docs.rs/ed25519/2.2.3/src/ed25519/lib.rs.html) · [作者向量](https://github.com/novifinancial/ed25519-speccheck/blob/65519336fda78a3d016e947df6d82848aca0c9da/cases.json) · [RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.7) · [ZIP‑215](https://zips.z.cash/zip-0215)

**G‑1。** 将种子解释为同一字节重复 32 次，我用独立的内存编码和 Node Ed25519 复算。request 为 **141 字节**，digest 为 `8d736e5c2b8427d0c2ea88baeca5aaaf32cbeb3e4999b1071a9724824a38199d`。`g4` body 为 **269 字节**，`OpId` 为 `aa826e2d083ace13c620ff6cafbed8d524a0e3980d54c42068b57e21b0880f03`。两个正常签名均通过，request 签名换用 op 域后失败。由此可以确认 **G‑1 的输入已足够复算**。仓库仍需按 ADR 约定在 Rust grant encoder 前发布完整向量。[G‑1 固定输入](<../../docs/work/1b-b5.md:568>) · [发布顺序合同](<../../docs/adr/0024-remote-client-mode.md:85>)

## r1 的 18 项关闭状态

下表的 `yes` 针对 r1 所指的具体缺陷。对替代设计发现的新问题已单列。[r1 原始审查](<../../docs/research/2026-11-23-b5-r1-codex-review.md>) · [r2 的关闭声明](<../../docs/work/1b-b5.md:679>)

| r1 | 关闭 | 证据 |
|---|---|---|
| 1 容量顺序依赖 | **yes** | G10、P3 明确限于容量充足历史。限外 hold 的具体状态机仍见本审查第 2 项。 |
| 2 parked 无转换 | **partly** | 接纳和永久拒绝会唤醒 parked，内部重判绕过阶段 5。转 held 后的独立拒绝、解除与递归传播未闭合。 |
| 3 副本错误污染 OpId | **yes** | 截短 frame 与坏签名都按副本拒绝；已接纳 body 上不同签名先验签。阶段 2–4 的记录与见证矛盾是剩余的另一类问题。 |
| 4 分支向下闭合反例 | **yes** | `V` 显式化，治理操作退出文本和树视图，旧 `Grant → proposal Anchor` 反例不再适用。新定理的创建移动子句见第 12 项。 |
| 5 锚点借用见证 | **yes** | `AN1` 在 `closure({x2})` 中确实没有收据；`AN2`、空 frontier 和非反链都有判别用例。 |
| 6 改写来源被再次复用 | **partly** | 移除 generated map 消除了 `x2+y1` 的旧重复路径。纯复用全量合并、拒绝删除及跨收据前缀仍使端到端要求失败。 |
| 7 请求与最终 grant 范围 | **partly** | scope/caps 缩权和显式扩权有规则，G‑2 有判别力。认证会话、挑战消费对象、设备核对及最终租期展示仍有缺口。 |
| 8 夹具不可复算 | **partly** | 依赖、grant、intent 有实质补足，G‑1 可独立复算。多数普通 payload 仍缺输入，模型无法产出其签名字节或内核首错。 |
| 9 dalek 公钥 round trip | **yes** | 换为点重压缩，明确小端、模 `ℓ` 和混合阶；独立向量结果与规定方程相符。 |
| 10 保留哪个签名 | **yes，待 owner 批准** | 首个有效签名成为该副本导出的见证，其他有效签名不保留。需按 G10 更新 D31 的精确原件合同。 |
| 11 分配和集合原始顺序 | **yes** | 明确先查原始顺序、长度与剩余字节；1 MiB 限于 rules‑1 body。外层 frame 算术见第 14 项。 |
| 12 首错与派生保留值 | **yes，就原例而言** | `WrongParentDag` 优先，ledger 与 kernel 入口有区分，`New` 检查解析后的 ID；阶段 3 内多错仍待裁定。 |
| 13 Part A 的签核范围 | **partly** | G10 和 F1/F3/F5 映射已补，A 的字节仍依赖 B 的数项选择，G10 没有列尽。 |
| 14 两张收据与原子性 | **partly** | 单张 `R2` 对仅等待它的 MAIN 读者一次引入完整集合。另一台 peer 在 `d` 与 `R2` 之间执行合法合并仍会改变结果。 |
| 15 generated map 只是声称 | **yes** | 对应字段已删除，原先任意声称 generated/source 关系的路径消失。decline 身份推断属于 G8 的新问题。 |
| 16 分支范围与采纳控制权 | **yes，就原例而言** | `{B}` 与 `k4` 区分 B/C，`RA/RB` 区分单有 ADOPT 与具备所需控制级别。解释文字与具体 grant 组合见第 13 项。 |
| 17 首次信任 | **yes** | clone、恢复、独立重放都有受信 pin 与 descriptor 输入；登记 origin 指定了 ASCII 序列化。[RFC 6454 §6.2](https://www.rfc-editor.org/rfc/rfc6454.html#section-6.2) |
| 18 投影名称 | **yes，限 B5 合同** | §A.8 指定稳定映射和反向 NodeId 绑定；ADR 0022 已要求 `a.md→a.txt` 后重建 `a.md` 的双绑定验收。具体算法仍属 Phase 3。[ADR 0022](<../../docs/adr/0022-projection-dialect-and-byte-fidelity.md:70>) · [Windows 命名规则](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file) |

**未覆盖的验收**包括真实 `deve-ledger` 编解码和持久恢复、两份 Rust 存储之间的 spike 4、实际网络乱序与重启、缩容内核上的 hold 转换、v2 封口和回收，以及 Windows 投影。该 HEAD 尚无 `deve-ledger` crate。我没有把独立字符推演、模型的最终集合或 G‑1 的内存复算计为这些验收。
