# B5 Op v1 encoding spec r4 — GPT-6.2 review (2026-11-24)

- **Scope:** `docs/work/1b-b5.md` draft r4 at `55a880cc3`, with the throwaway fixture model (`model4`; session scratchpad, not in the repository).
- **Run:** `gpt-6.2-astra`, effort `xhigh`, read-only, exit 0, about 698 s.
- **Verdicts:** Part A not ready; Part B not ready.
- **Findings:**
  - **3 blockers:**
    - grant statics without a first error;
    - G9's smaller base, which changes an edit's meaning;
    - an oracle that shared the state machine it checked. The reviewer's mutation, which holds a root op with a missing dependency, passed the whole suite.
  - **5 should-fix items:**
    - the fixpoint claim's capacity premise;
    - the model's limits against the kernel's;
    - the server host forms;
    - version dispatch and isolated heads;
    - the anchor's `NotInPast`.
- **Confirmed by the reviewer:**
  - r3 items 1, 3, 4, 7, 8, 9, 10 and 11 are closed;
  - all 68 fixtures recomputed independently from the Markdown table match;
  - §A.5, G-1 and the §B.3 theorem hold.
- **Claude's verification and response.**
  - **Confirmed against the source:**
    - the kernel's capacity rule in `store.rs` (`has_room`): the new total must stay strictly below the limit, and the test limit is the first illegal total;
    - the model's use of "at most" instead, and its counting of the tree.
  - **`model5`'s oracle** has its own dependency classification and recursion. Both of the reviewer's mutations are now caught, with five others. The run covers 73 ops over 3,000 orders.
  - The spec answers in r5, "Changes in r5".

## Review, verbatim

| 部分 | 签核判定 | 决定性原因 |
|---|---|---|
| **Part A** | **not ready** | 阶段 3 的 Grant 首错仍不完整。模型把缺依赖误报为 `held` 后，完整的 3,000 轮检查仍然通过。 |
| **Part B** | **not ready** | G9 要求外部编辑摄取改用较小基线，会改变一次合法删除所作用的字符集合。B.4 的 Grant 约束也尚未完整落实到验证流程。 |

审查基线为干净的 `main@55a880cc3dbd2700724989b7af37e5ad10a96401`。证据包清单的 18 项全部通过校验，13 份 Markdown 快照与仓库原文逐字节相同。原版 `python3 -I -B model4.py` 退出码为 0，输出三行 `ok`。以下变异均只在内存中运行。结束时工作树仍干净，证据包校验仍通过。

## 发现

1. **BLOCKER | Part A、B，§A.7 阶段 3 与 §B.4 — Grant 的静态规则仍没有唯一首错。** B.4 要求 `authors` 非空并按 actor 严格递增，显式 proposal 列表非空且排除 `MAIN`，`caps` 非零。阶段 3 的 Grant 谓词只列了 ROOT 作者、两种分支范围同时为空，以及 ANY 缺少 OWN。具体输入是一份其余字段合法的根签 Grant，取 `authors=[]`、`main=0`、`proposals=none`、`caps=TEXT`。按 B.4 字段顺序应先报作者错误，照阶段 3 的显式清单实现却先报 `Malformed{scope}`。再把 `main` 改为 1，清单甚至没有剩余拒绝项。`authors` 的类型还是 `list`，A.1 对 `set` 的排序检查不能自动覆盖它。最小修复是把这些谓词逐项放入“原始字节解码”或“解码后谓词”的确定位置，指定错误码，并加上述单错、双错向量。B.5 的 `requested` 可直接复用其中的范围和能力规则。[阶段 3](<../../docs/work/1b-b5.md:223>) · [Grant 字段契约](<../../docs/work/1b-b5.md:356>)

2. **BLOCKER | Part A、B，G9 — 缩小 Frontier 会改变已写盘编辑的含义。** 设一个文档有 32,768 个并发文本头，每个头独立插入一个字符，完整版本已经写盘。用户随后清空文件。在该基线上编辑是 `Delete{0,32768}`。仅父 ID 就用完 1 MiB，无法签出这条操作。在任一可表示的真子集上沿用删除长度都会越界，在子集上重新计算删除则至少留下一个用户已删除的字符。这个反例不依赖接收顺序、签名或内核容量。G9 写的“侦测后选择更小版本”与架构 §4、ADR 0017 的上次写盘基线契约直接冲突。最小修复是，精确基线放不进 body 时保留原始草稿或文件变更，返回可检测的“基线不可表示”，不自动改基线签名。若 owner 要求这类编辑也能自动提交，就需要另行决定表示方式或批准摄取契约变更。[G9](<../../docs/work/1b-b5.md:60>) · [架构 §4](<../../docs/architecture.md:53>) · [ADR 0017](<../../docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md:19>)

3. **BLOCKER | Part A，§F、P3、`model4.batch` — oracle 会与验证器一起给出同一个错误答案。** `batch()` 新建的仍是 `Replica4`，双方共用 `settle()`、`stage7()`、`judge()` 和 `state()`。我把共享的阶段 7 改为“没有 own-DAG 父且缺依赖时返回 `held`”。空副本首次收到 `t0` 就实际返回了 `new:held`，此时没有任何文档触及容量，唯一缺项是 `c0`，规范要求 `new:parked`。**完整 3,000 轮、hold/raise 和 upgrade 三组仍全部通过。** 另一次独立变异让第二个有效签名覆盖首个保留签名，同样全部通过。源码还显示，坏签名和阶段 2–4 拒绝的分支只比响应，不比较投递后的全部存储状态。最小修复是用独立的依赖分类逻辑计算前缀预期，逐次比较实际记录的 ID、状态和首个有效签名，并要求这两个变异失败。r4 已声明的五项变异，我分别复现，确实都会被抓住。[独立性声明](<../../docs/work/1b-b5.md:585>) · [batch 实现](<scratchpad:b5-r4-review/bundle/model/model4.py:125>) · [逐投递断言](<scratchpad:b5-r4-review/bundle/model/model4.py:176>)

4. **SHOULD_FIX | Part A，§A.7 fixpoint — “结果只由 stored set 决定”缺少容量前提。** 我用模型把文档限额设为一个事件，交换两个合法、并发的首条插入 `left`、`right` 的顺序。相同的存储集合分别得到 `(admitted, held)` 和 `(held, admitted)`。第 264 行已经允许这个结果，第 246 行却无条件声称可以只从集合重建。读取该句实现恢复逻辑，会有机会改变重启前某个 ID 的状态。最小修复是给第 246 行加上 P3 的容量前提，超限时只承诺相对于本副本已接纳历史达到稳定状态。r3 指出的 `held→parked` 唤醒问题本身已修好。[fixpoint 规则](<../../docs/work/1b-b5.md:244>) · [容量保证的边界](<../../docs/work/1b-b5.md:260>)

5. **SHOULD_FIX | Part A，§A.7 阶段 12、§F hold 模型 — 已建模的事件限额也与内核不同。** Rust 要求加入后的事件总数严格小于 `u32::MAX`。我把符号模型的已有事件数置为 `4,294,967,294`，下一条合法插入仍得到 `new:admitted`，Rust 的 `has_room` 在同一边界会返回 false。模型还把 Tree 列入可限额 DAG，给 Tree 设限为 1 后，合法的 `m1` 实际变成 `new:held`。这两处差异独立于 §F 已披露的字符数和父链接数省略。最小修复是让事件模型复用相同的严格边界，只对 `Doc` 计数，并明确缩容测试参数表示“首个非法总数”还是“最大允许总数”。[Rust 容量判断](<../../crates/deve-crdt/src/text/egwalker/store.rs:423>) · [模型的 DAG 选择](<scratchpad:b5-r4-review/bundle/model/model2.py:43>) · [模型的容量判断](<scratchpad:b5-r4-review/bundle/model/model2.py:65>)

6. **SHOULD_FIX | Part B，§B.5 `server` — 主机名规则按字面会排除 G‑1 自己的输入。** `https://notes.example` 的两个标签都是普通 ASCII DNS 标签。RFC 5890 定义的 A-label 必须以 `xn--` 开头。`https://[::1]` 又是合法的 IPv6 字面地址 origin，无法套用 A-label 条件。于是严格执行“IDNA A-label host”的实现和执行 RFC 6454 origin 序列化的实现，可以对同一登记请求给出不同结果。最小修复是分别规定普通 ASCII 标签、国际化标签和受支持 IP 字面地址的规范形式，保留已有的默认端口和 `null` 规则，并以 G‑1 和一个 IPv6 环回地址作正例。[B.5 字段定义](<../../docs/work/1b-b5.md:393>) · [RFC 5890 §2.3.2.1](https://www.rfc-editor.org/rfc/rfc5890.html#section-2.3.2.1) · [RFC 3986 §3.2.2](https://www.rfc-editor.org/rfc/rfc3986.html#section-3.2.2) · [RFC 6454 §6.2](https://www.rfc-editor.org/rfc/rfc6454.html#section-6.2)

7. **SHOULD_FIX | Part A，§A.7 升级、§F `n2/n3` — 版本分派与测试替身的界线不清。** “升级只改变阶段 2”适用于解释旧记录为何无需整体重验，但不能作为新投递的完整执行规则。D31 明定 v2 将引入 `EpochManifest`，原样执行 v1 阶段 3 会对 `0x21` 返回 `ReservedKind`。当前升级测试只扩大支持集合并直接重送 `n2`，而 `n3` 已经在等待它。这证明了同一副本上的重判，没有验证“没有本地 dependent 的未知 head”能被重新发现。最小修复是指定阶段 2 向对应版本的解码器和验证器分派，将 `n2` 标为固定测试语法及字节的模拟 v2，再加一个本地没有任何引用、仅由重新交换 heads 发现的用例。[升级与重发现](<../../docs/work/1b-b5.md:248>) · [实际升级测试](<scratchpad:b5-r4-review/bundle/model/model4.py:256>) · [D31](<../../docs/work/1b.md:72>)

8. **SHOULD_FIX | Part B，§B.3 Anchors — frontier 不在 past 时缺少模型已经使用的子错误。** 在 `g1` 已接纳后，提交一个有 `ANCHOR` 权限的锚点，`auth_deps={g1}`，frontier 只含一个与它并发的已接纳文本头。锚点应在阶段 9 拒绝。正文为另外两个谓词分别命名了 `NotAntichain`、`NotVisible`，对 `F ⊄ L` 只留下通用 `InvalidAnchor`，模型却返回 `InvalidAnchor:NotInPast`。这会使精确响应产生差异。最小修复是给第一项补上 `NotInPast` 并固定这条负例。[锚点谓词](<../../docs/work/1b-b5.md:344>) · [模型首错](<scratchpad:b5-r4-review/bundle/model/model.py:224>)

## r3 逐项关闭核对

| r3 项 | 判定 | r4 正文或实测证据 |
|---|---|---|
| 1．扩容、`held→parked` 传播 | **closed** | A.7 要求清除所有 DAG hold，并传播每次状态变化。三层历史在三个顺序中扩容后均得到 `h=admitted`、`p=q=parked`。 |
| 2．阶段 3 全序、根钥 grantee | **not closed** | 空 `Revert`、ROOT undo target、先比 repo 再比根钥均已落实。B.4 剩余 Grant 谓词见发现 1。 |
| 3．登记字段与会话等式 | **closed** | B.5 第 406–416 行明确了签发会话、一次消费、设备钥、重算 digest、完整获批作者集合及重复批准。此项是给 ADR r5 的输入。 |
| 4．`g4`、`R2`、`zz` 字节 | **closed** | §F 固定了两仓库的 descriptor 和 `zz=0x5a×32`。按 G‑1 列出的 origin 字节独立编码，表中 `g4` 与 G‑1 得到相同的 269 字节 body。 |
| 5．逐投递返回与 oracle | **not closed** | 裸 `duplicate` 和只检查 `new:` 前缀的问题已修。共享错误状态仍能通过完整套件，见发现 3。 |
| 6．大 Frontier 的编辑基线 | **not closed** | G9 已披露大小限制；新增的缩基线处置违反精确编辑基线契约，见发现 2。 |
| 7．A 的条件签核与 Anchor 对 B4 的修订 | **closed** | 第 33–42 行列出 G1/G2/G3/G4/G5/G7/G9 和固定输入 D33。G10 明列 `NotVisible` 会修改 B4。 |
| 8．代签会话可辨识性 | **closed** | G2 明说共用 signer、author、grant 的两个会话不可区分，并给出每会话独立 key/grant 的可表达方案。 |
| 9．显示集合、间接建档 | **closed** | B.4 从版本 `V` 中选 grant，保留已吊销 grant 的显示作用。B.3 允许经任意过去路径到达创建操作，`g8→t7` 实际获准。 |
| 10．frame 字宽、支持集合、结果计数、同步阶段 | **closed** | A.3/A.7 明定 64 位长度运算、按支持集合分派，`duplicate` 单列为投递响应，重交换归 Phase 5。§F 列出三类长度向量。 |
| 11．归档返回的签名、容量适用内核 | **closed** | A.4 明定归档返回自己的首个有效签名，A.7 将三项限额限定为单文档文本内核。模型与这两个已明确合同的差距见发现 3、5。 |
| 12．登记请求边界与 origin | **not closed** | 64 KiB、分配前检查、tuple-only、拒绝 `null` 已写明。受支持主机的规范输入仍有冲突，见发现 6。 |
| 附列．缺失夹具 | **not closed** | 新增授权错误、非法 revocation、`rr`、`t7`、同副本升级及三层扩容均已找到。68 行里阶段 2 有 `zd`、阶段 4 有 `x8d`，三个阶段 3 拒绝均无 dependent。held 重送只检查首签名，未检查另一个有效签名、坏签名及保留见证。孤立 head 也只落实到文字。 |

## 夹具、外部事实与覆盖边界

**68 行夹具的终态和首个决定阶段均与表中 Expected 吻合。** 我从仓库 Markdown 表另行计算两种 past、分支可见性、建档条件、授权和控制操作所需级别，并与模型夹具名和 Expected 逐行对照。按表给定的有效签名及 v1 支持集，结果为 36 个 admitted、22 个已记录拒绝、6 个未记录拒绝、3 个 parked、1 个 unsupported。所有非接纳行的首个决定点如下。[§F 原表](<../../docs/work/1b-b5.md:451>)

| 阶段 | 夹具及原因 |
|---|---|
| 2 | `n2` 版本未支持，`zero` 版本为 0。 |
| 3 | `emptyRv` 空目标，`rcpt` 保留种类，`uRoot` 的目标作者是 ROOT。 |
| 4 | `x8` 仓库不符，`gRoot` 以本仓库根钥为 grantee。 |
| 7 | `q2` 依赖已记录拒绝；`x8d`、`n3`、`zd` 各缺一个未存储的依赖。 |
| 9 | `tw` 父 DAG 错误；`t5a/b/c` 依次为创建操作不在过去、创建的是 Dir、创建对 MAIN 不可见；`mb` 父不可见；`AN1` 头不可见；`AN4` 两头可比；`rvt` 指向非 Grant。 |
| 10 | `s2/k3` 已吊销，`k2` 作者不符，`k4` 分支不符，`s9` 签名钥不符，`v2/w` 权限级别不足，`gB/rw` 违反各自的根签规则，`gp` 的 grant 不在过去，`ng` 引用非 Grant。 |
| 11 | `m6` 把 Doc 作为目录，`m9` 引用未创建的非保留节点。 |

**密码学与编码。** §A.5 的公钥重压缩、小阶检查、`S < ℓ`、约化 challenge 及按字节比较重算的 `R`，与本机固定版本 dalek 源码一致。我按该方程独立计算论文作者的 12 个公开向量，从 0 编号仅第 **3** 个通过。G‑1 请求为 **141 字节**，digest 为 `8d736e5c2b8427d0c2ea88baeca5aaaf32cbeb3e4999b1071a9724824a38199d`，`g4` 的 `OpId` 为 `aa826e2d083ace13c620ff6cafbed8d524a0e3980d54c42068b57e21b0880f03`。请求签名在登记域通过，换到 op 域失败。对已列合法字段，未发现一值两种 body 编码。RFC 8949 §4.2 是确定性编码的对照，本项目的固定宽度格式由 F9 自行定义。[dalek 2.2.0 验证源码](https://docs.rs/ed25519-dalek/2.2.0/src/ed25519_dalek/verifying.rs.html#357-379) · [RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.7) · [原论文](https://eprint.iacr.org/2020/1244) · [作者向量](https://github.com/novifinancial/ed25519-speccheck/blob/65519336fda78a3d016e947df6d82848aca0c9da/cases.json) · [RFC 8949 §4.2](https://www.rfc-editor.org/rfc/rfc8949.html#section-4.2)

**分支与回放。** 对按两种依赖闭合的有限已接纳 v1 版本 `V`，B.3 的两条闭包结论成立。可见操作的父分支属于 `{branch(p), MAIN}`，创建其文档的 Move 也在 `V` 且可见。D33 的 `0x13`、能力位和可见性边界一致。S5‑1 中 `e1` 的文本父只有 `t0`，故删除 `(t0,1)`，指定 cut 的正文为 `Xa`。仓库已有对应的内核夹具。[B.3 定理](<../../docs/work/1b-b5.md:317>) · [已有 `Xa` 夹具](<../../crates/deve-crdt/tests/common/text_fixtures.rs:84>)

**未覆盖。** 该提交尚无 `deve-ledger`。本次没有运行未来 Rust 编解码器的 P1–P4、全部 68 行的真实签名向量、真实超大 frame、跨平台恢复或真实同步。3,000 个顺序是固定种子抽样。`model4` 未实现完整阶段 3、`OutOfRange`、正文回放及字符数和父链接数限额。ADR 0024 r5 的批准事务、v2 epoch 协议及后续采纳协议也未做实现验收。
