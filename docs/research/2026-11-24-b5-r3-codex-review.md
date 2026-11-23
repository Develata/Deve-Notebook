# B5 Op v1 encoding spec r3 — GPT-6.2 review (2026-11-24)

- **Scope:** `docs/work/1b-b5.md` draft r3 at `1578df646`, with the throwaway fixture model (`model3`; session scratchpad, not in the repository).
- **Run:** `gpt-6.2-astra`, effort `xhigh`, read-only, exit 0.
- **Verdicts:** Part A not ready; Part B not ready.
- **Findings:**
  - **5 blockers:**
    - state propagation after a limit is raised;
    - an incomplete stage-3 order;
    - missing enrolment equalities;
    - fixture bytes that are not unique (`g4`, `R2`, `zz`);
    - response assertions too weak to fail.
  - **7 should-fix items:**
    - large frontiers as a base;
    - the sign-off dependencies and the anchor rule;
    - co-signing sessions;
    - the display set;
    - frame arithmetic;
    - which signature an archive returns, and the stage-12 scope;
    - enrolment request bounds.
- **Confirmed by the reviewer:**
  - D33 is applied consistently;
  - the §B.3 theorem is an accepted candidate;
  - §A.5 matches the pinned sources;
  - canonical uniqueness holds for the listed fields;
  - G-1 recomputes independently.

  The reviewer's byte counts and hashes in the verbatim text are a cross-check target only.
- **Claude's verification and response.**
  - **Reproduced on the model:** findings 1 and 5. Raising the limit left `tX` held, and a resend answered a bare `duplicate`.
  - **Confirmed in the source:** the tree kernel has no capacity check.
  - **Fixed by `model4`.** It compares every delivery's response and every state with a from-scratch fixpoint oracle, and adds the review's missing fixtures.
  - **Results:** 68 ops over 3,000 orders, with all five mutation checks caught.
  - The spec answers in r4, "Changes in r4".

## Review, verbatim

**Part A — not ready。** §A.5 的验签规则与固定版本源码相符，但 §A.7 对提高容量后的状态传播和阶段 3 的首错仍有缺口。把所有新投递的返回状态改错，模型仍然全绿。

**Part B — not ready。** §B.3 的分支闭包定理成立，D33 已从 v1 规范中移除采纳语义。阻碍签核的是登记请求与最终 grant 的绑定条件没有完整交给 ADR 0024 r5，以及 G‑1 与 §F 为同一个 `g4` 指定了不同的签名字节。

审查基线为干净的 `main@1578df64635e5b63cd2cac6c8acda3489031762d`。证据包的 22 个快照文件与工作树逐字节相同。以下区分了实际运行结果、从规范推出的反例和后续实现门。

## Findings

1. **BLOCKER | Part A | §A.7，第 222–239 行 — 提高容量后，合法的事件处理顺序可以留下错误的 `held`。** 设 `h` 因容量被 hold，`p` 依赖 `h` 和始终缺失的 `m`，`c` 只依赖 `p`。起初三者均为 `held`。升级时按 `c,p,h` 重判，前两项仍见到 held 依赖。随后 `h` 获准，`p` 应变成 `parked`，但表里没有“依赖变为 parked”的事件来唤醒 `c`。按 `h,p,c` 重判则两者都成为 `parked`。这影响查询和重送返回的状态。模型还有独立缺陷：我把文本 DAG 限额从 1 提至 100 并调用 `settle()`，`tX` 仍是 `held`，因为 DAG 的 `holding` 标记没有解除。最小修复是升级时重新计算容量标记，对所有受影响依赖传播状态变化直到稳定，并测试这条三层历史。表中的“依赖被拒”也应明确只指阶段 7–11 已记录的拒绝。[状态表](../../docs/work/1b-b5.md:222) · [模型的容量标记和重判](scratchpad:b5-r3-bundle-20261123-231956/model/model2.py:65)

2. **BLOCKER | Part A | §A.1、§A.6、§A.7，第 61–65、160–169、203、209 行 — 阶段 3 的首错表没有覆盖它引用的全部规则。** 一个其余字段合法、目标为空集的 `Revert`，可以规范地解码为空集。A.6 将非空列为静态条件，阶段 3 的有序错误表没有对应项，阶段 9 又列有 `InvalidRevert`。已签核的 undo §5 V1 明定目标形状失败返回 `InvalidRevert`。类似地，`Undo.target_author=ROOT` 和若干 Grant 静态条件也没有在排序中落位。另有一个影响仓库绑定的实例：R2 的合法 Grant 可以把 R1 的根钥列为 grantee；在 R1 接收时，“grantee 不得为根钥”究竟读取哪份 descriptor，会决定是否先于阶段 4 的 `WrongRepository` 返回。最小修复是给每个静态谓词指定阶段、首错和错误码，明确哪些检查需要已匹配的 descriptor，再加空 `Revert`、跨仓库 Grant 和双错向量。[阶段顺序](../../docs/work/1b-b5.md:199) · [Grant 静态规则](../../docs/work/1b-b5.md:329) · [已签核的 V1](../../docs/work/1b-undo.md:183)

3. **BLOCKER | Part B | §B.5，第 375–395 行 — 提交给 ADR r5 的输入缺少三组必须比较的值。** 请求签名正确、摘要正确、界面显示的设备指纹正确，仍须明确要求待根签 grant 的 `grantee` 等于该请求的 `device_key`，`enrolment` 等于 `Some(重算摘要)`，登记授权的完整 `authors` 集合等于该账户获批的 actor 集合。否则，核对的是请求，签出的却可以是另一把钥或含额外作者的 grant。另一个边界是同账户的两个登记会话：第 383 行分别要求按会话签发 challenge、按摘要消费一次，却未要求消费会话等于签发会话。最小修复是将这些等式和对应负例列入 r5 交接清单。批准事务仍归 ADR，peer 仍可离线验证根签 grant。[B.5 交接清单](../../docs/work/1b-b5.md:378) · [ADR 0024 决定 4](../../docs/adr/0024-remote-client-mode.md:82)

4. **BLOCKER | Part A、Part B | §F，第 405–416、424、442–443、467、565–579 行 — 夹具表不能唯一产生它承诺的字节。** §F 的 `g4.enrolment=None`，G‑1 的同名、同 intent 的 `g4.enrolment=Some(digest)`。我独立编码并签名，前者 body **237 字节**，`OpId` 为 `8aa83eb46e435f6ae1d036e145bc954b424f74c1455fb2a85495b444296e7f2a`；后者 **269 字节**，`OpId` 为 `aa826e2d083ace13c620ff6cafbed8d524a0e3980d54c42068b57e21b0880f03`。两者签名均有效。`R2` 也没有固定 32 字节值，因而 `x8` 和引用其哈希的 `x8d` 无唯一字节。`m9.child=zz` 同样没有字节定义，若取保留 ID，还会改变首错。最小修复是统一 `g4` 或给两个向量不同名称，并固定 `R2` 和一个非保留、未创建的 `zz`。G‑1 仍可按既定顺序在 Rust grant encoder 之前发布。[§F 输入](../../docs/work/1b-b5.md:405) · [G‑1 输入](../../docs/work/1b-b5.md:554)

5. **BLOCKER | Part A | 导言第 19–22 行、§F 第 523–550 行、P3 第 640 行 — “逐次断言每个返回值”的证据不成立。** 对新的有效副本，harness 只检查返回字符串以 `new:` 开头。我在内存中把每一个此类返回都换成 `new:WRONG`，保留内部状态，原来的 3,000 个顺序、hold 和版本三组检查全部通过。重复投递也只返回裸 `duplicate`，没有返回阶段 5 要求的已记录状态，故无法区分重复的是 parked、admitted 还是 rejected。最小修复是由独立预期值检查每个投递前缀的确切响应，包括 duplicate 携带的状态，并要求上述变异失败。在此之前，应把报告中的“逐次状态已验证”收窄到实际断言的范围。[P3](../../docs/work/1b-b5.md:636) · [实际断言](scratchpad:b5-r3-bundle-20261123-231956/model/model2.py:165)

6. **SHOULD_FIX | Part A、Part B | G9、§A.3、§B.3，第 44、100、319–325 行 — 1 MiB 上限会使合法版本无法作为下一次编辑的精确基线。** 一个文档可以有 32,768 个并发、已接纳的文本头。只编码这些 `OpId` 就占满 1 MiB。一个持有 `TEXT` 权限的客户端能读到这份正文，却无法针对完整 Frontier 签出一个单字符插入；删去父项会改变解释位置的版本。树、授权或锚点操作也不能充当该文档的文本父。这直接影响 Phase 3 从最近写盘 Frontier 摄取外部编辑。最小修复是在 G9 把这个产品边界交给 owner：规定不能表示基线时的可检测结果及草稿保全；若要求这类版本仍可编辑，则在冻结前确定表示方式。这条反例完全发生在普通 v1 文本历史中。[G9](../../docs/work/1b-b5.md:44) · [编辑基线合同](../../docs/architecture.md:53)

7. **SHOULD_FIX | Part A、Part B | G1–G10、第 24–45 行及 §B.3 第 319–325 行 — owner 签核范围列得不全。** A 明列依赖 G3/G4/G5/G9，但 G1 决定仓库和根钥检查，G2 决定 `author` 与 ROOT 的有效组合，G7 决定 Grant 的签名字节；G8 则是已由 D33 固定的输入。还有一项直接改变接纳集合：B4 规定 frontier 是 past 覆盖的反链，B.3 额外要求其中的文本、树头对该分支可见。`AN1` 正好区分两份合同，G10 却只列了空 frontier。最小修复是列全条件依赖，在 G4 或 G10 明列 `AN1` 这项新增拒绝并指明要修订 B4。G5 的显式 grant 引用与授权顺序相符；G6 已正确区分计划轮换和丢钥；G8 无须重新表决。[签核声明与 G 表](../../docs/work/1b-b5.md:24) · [B4 现行条件](../../docs/work/1b.md:308)

8. **SHOULD_FIX | Part B | G2、§B.4、§F，第 37、333–352、423、435 行 — 服务器代签能证明 actor，但现有例子不能标识代签会话。** 同一用户的两个浏览器会话都用 `S/U1/g3`，账本里没有事实能说明一次写入经过哪个会话。架构 §7 和决策日志 O8 明写保留“经某会话代表某人”的选项。最小修复是让 owner 明确 `grant` 能否充当受约束的会话引用，或将 v1 的承诺收窄为 signer/author 归属并更新 O8 的措辞。无需现在选定浏览器签名方案。[G2](../../docs/work/1b-b5.md:37) · [架构 §7](../../docs/architecture.md:123) · [O8](../../docs/research/2026-11-18-decision-log.md:84)

9. **SHOULD_FIX | Part B | §B.3–B.4，第 292–305、358 行 — 两个读取规则使用了不同的集合。** `view(V,b)` 仅含文本和树操作，G7 却要求从“grants in view”选择 actor 的显示信息。含一个有效 Grant 的最小历史按字面会选不到任何标签。另一个实例是先创建文档，再签一项以创建操作为祖先的 grant；文档的首条文本操作只把该 grant 放进 `auth_deps`。它满足第 300–303 行的存在性规则，模型也实际接纳，但第 305 行说首条操作直接命名创建操作。最小修复是让 G7 从指定 `V` 的治理操作中选取 grant，写清吊销后的显示策略，并说明直接引用创建操作究竟是构造示例还是额外有效性规则。G7 的备选项也可写准：离账名称无法仅凭账本重建，peer 仍可显示本地名称。[视图定义](../../docs/work/1b-b5.md:292) · [显示规则](../../docs/work/1b-b5.md:354)

10. **SHOULD_FIX | Part A | §A.3、§A.7、编码负例，第 106、187–207、233、596 行 — framing 的结果仍可能随整数宽度而变。** 对一个完整 frame，若 `body_len=u32::MAX`，总长可用 `u64` 表示。按正文，完整的未知版本应到阶段 2 得 `UnsupportedRules`；按负例“接近 `u32::MAX` 即拒绝”和 32 位 `usize.checked_add(64)` 的实现，则会在阶段 1 得 `Malformed{framing}`。最小修复是规定在足够宽的整数上比较实际剩余长度，分别测试截短、完整未知版本、完整但超过 v1 上限，并将接收资源限制单列。阶段 2 也应按支持的版本集合判断，或明定支持版本从 1 连续无缺口。另应改正第 187 行的计数：表内只有 `copy-refused` 标为 copy-scoped，`duplicate` 是另一个投递响应。升级后重新交换 heads 的责任已经写出，实际同步阶段是路线图 **Phase 5**。[阶段 1–2](../../docs/work/1b-b5.md:199) · [负例](../../docs/work/1b-b5.md:596) · [同步阶段](../../docs/roadmap.md:89)

11. **SHOULD_FIX | Part A | §A.4、§A.7–A.8，第 126–130、212、235–253 行 — 两项后续读取合同需要限定。** 第一，副本甲先保留 `σ1`，归档 peer 乙先保留 `σ2`。乙收到甲的副本会按阶段 5 丢弃 `σ1`。按 `OpId` 可恢复一致的 body 和有效签名，却不能据此承诺恢复甲原有的 frame。G10 应明确冷归档允许返回哪一种见证；若要恢复指定见证，归档确认也须区分它。第二，现有内核对**单个文本文档**检查事件、累计插入字符和父链接三项，且任一总量达到 `u32::MAX` 即超限；树内核没有这套检查。应给第 212 行标明适用的内核，并在 Phase 2 的交接中保留“有效性之后分类”的 v2 接口。这里未发现必须新增的 v1 epoch 字段。[保留见证](../../docs/work/1b-b5.md:126) · [实际容量判断](../../crates/deve-crdt/src/text/egwalker/store.rs:423) · [Phases 2–4 约束](../../docs/work/epochs-v2.md:49)

12. **SHOULD_FIX | Part B | §B.5，第 364–376 行 — 请求编码的输入边界比 Grant 少。** `requested.proposals` 可带 `u32` 个数前缀，但 G9 的 1 MiB 写给了 rules‑1 op body，登记请求位于 DAG 外。两个实现可能对同一超长分支列表采取不同的接受或分配策略。`server` 引用的 RFC 6454 §6.2 还把非元组 origin 序列化为 `null`，它不能标识一个登记服务器。最小修复是写明请求的总字节上限、复用 A.1 的预分配检查，并把 server 的输入域限定为部署支持的网络 origin，要求收到的 ASCII 串已是规范形式。[请求布局](../../docs/work/1b-b5.md:364) · [RFC 6454 §6.2]〈https://www.rfc-editor.org/rfc/rfc6454.html#section-6.2〉

## r2 逐项关闭核对

`CLOSED` 对 D33 项表示该路径已退出 **v1**。未来采纳协议仍须通过其独立工作项。[r2 原始审查](../../docs/research/2026-11-24-b5-r2-codex-review.md:48) · [r3 关闭声明](../../docs/work/1b-b5.md:696)

| r2 项 | 判定 | 对 r3 正文的核对 |
|---|---|---|
| 1．阶段 2–4 无法保存已验签见证 | **CLOSED** | A.4 明定不留记录，每次重新判断。`x8d` 明定保持 parked。模型验证了阶段 4；阶段 2 的零版本和阶段 3 尚无对应运行证据。 |
| 2．held 与永久拒绝 | **PARTIAL** | 原来的“held 父加 rejected 父”三种顺序通过，已 hold 的 DAG 仍执行阶段 7–10。升级后的 `held→parked` 传播未闭合，见 finding 1。 |
| 3．依赖删除的部分采纳 | **CLOSED** | D33 禁用 `0x13`；`adoption.md` 第 45 行保留原反例。 |
| 4．纯复用之后全量合并 | **CLOSED** | v1 无此命令或收据；后续工作项第 46 行保留 `EmptyUndo` 历史。 |
| 5．decline 先于收据的同步前缀 | **CLOSED** | v1 无 decline/receipt 有效性规则；后续工作项第 47 行保留该前缀。 |
| 6．登记批准缺口 | **PARTIAL** | 已列账户与提交会话相等、一次消费、指纹对照、最终租期展示及负例。缺失的会话比较和最终 grant 字段比较见 finding 3。 |
| 7．夹具和模型可信度 | **PARTIAL** | `pos/text/len/name/reason` 已补；仓库先于签名。`g4`、`R2`、`zz` 及新投递断言仍有实证缺口。 |
| 8．并发收据 | **CLOSED** | v1 无有效收据；后续工作项第 48 行保留双批准者情形。 |
| 9．树 decline | **CLOSED** | v1 无采纳补偿移动规则；第 49 行保留竞争移动。 |
| 10．大收据 | **CLOSED** | 收据大小在后续工作项第 50 行。普通文本 Frontier 的大小问题另见 finding 6。 |
| 11．decline 跨 horizon | **CLOSED** | 第 51 行已交接；v1 的 undo horizon 为空。 |
| 12．定理量词和锚点见证 | **CLOSED** | B.3 显式量化有限、按两组依赖闭合的 `V`。创建移动属于完整视图。锚点命名 `view(closure(F),b)`，不再借用收据。 |
| 13．采纳控制操作的授权措辞 | **CLOSED** | 规范的能力位已无 `ADOPT`，`0x0020` 非法；普通 `Revert` 保留 V3。 |
| 14．未知 head、阶段 3、frame 算术 | **PARTIAL** | 已写全量 head 重交换、checked arithmetic、`InvalidName` 先于 `ReservedNode`。其他静态条件和跨字宽边界见 findings 2、10。 |
| 15．G1/G6 选项与 A 的条件签核 | **PARTIAL** | 随机 ID 加可信 pair pin 的选项已写准，轮换与丢钥已分开，G10 已列新增投递结果。签核依赖及新增锚点限制仍不全。 |
| Spike 4 段首编辑变体 | **CLOSED** | `adoption.md` 第 13–21、52 行保留段首情形、双存储和另一设备撤销。 |
| 逐次返回值、迟到重送、`LeaseExpired` | **PARTIAL** | 流中确有延后重送、第二签名、坏副本和未知版本，`r3` 也有正确 reason；新投递的确切状态及 duplicate 携带的状态没有被检查。 |

D33 的正文边界相符：`0x13` 保留且非法，`0x0020` 是未知能力位，提案操作只在自己的提案分支可见，后续版本可依赖 v1。旧收据规则仍存在于**实际被导入的 Python judge**，这影响模型证据，未发现它重新进入 r3 的规范性可见性定义。[D33 工作项](../../docs/work/adoption.md:43) · [r3 可见性](../../docs/work/1b-b5.md:285)

## 模型、夹具与独立复算

从证据包的 `model/` 目录运行 `python3 -I -B model3.py`，退出码为 0，三行输出与保存的输出一致。§F 的 **54 个名字及 Expected 列**与 `model3.EXPECT` 逐项相同。按表中合法的其余字段和有效签名核对，结果为 **33 admitted、17 已记录拒绝、1 个未记录的 `WrongRepository`、2 parked、1 个 `UnsupportedRules` 副本拒绝**。各非接纳行的首个决定点如下。[夹具表](../../docs/work/1b-b5.md:419) · [模型预期](scratchpad:b5-r3-bundle-20261123-231956/model/model3.py:108)

| 阶段 | 夹具 | 首个决定点 |
|---|---|---|
| 2 | `n2` | v1 副本不支持 rules 2，copy-refused。 |
| 4 | `x8` | 在 `R2 ≠ R1` 前提下为 `WrongRepository`，不记录。 |
| 7 | `x8d`、`n3`、`q2` | 前两者各缺一个未记录的依赖，保持 parked。`q2` 的父 `s2` 有已记录的拒绝，故为 `DependsOnRejected`。 |
| 9 | `tw`、`mb` | 分别为错误的父 DAG、MAIN 上不可见的提案父。 |
| 9 | `t5a`、`t5b`、`t5c` | 创建操作不在 ledger past、创建的是 Dir、创建的 Doc 对 MAIN 不可见。 |
| 9 | `AN1`、`AN4` | 指定的提案头对 MAIN 不可见；`t0` 与 `tX` 可比较。`AN2` 的同一提案头在 B 上有效，`AN3` 的空版本有效。 |
| 10 | `s2`、`k3`、`k2`、`k4`、`s9` | 前两者的自身 past 含指定 grant 的吊销；后三者依次为作者不符、分支不符、签名钥与 grantee 不符。 |
| 10 | `v2`、`w` | 混合目标要求 `UNDO_ANY`；同作者 `Revert` 继承 `u` 已固定的 ANY。`w` 使用 `g5`，观察到旧 `g1` 被吊销不会把首错改成 `Revoked`。 |
| 11 | `m6`、`m9` | `m6` 的父目录引用确实是已创建的 Doc。`m9` 得 `UnknownNode` 取决于补入合法、非保留、未创建的 `zz`。 |

**模型实际区分出的错误。** 我复算了 §F 声称的两项变异。让吊销查询读取整个副本，第二个顺序即出现不同结果；停止重判 held 项，原 hold 夹具的 `c` 留在 held，没有转成 `DependsOnRejected`。这两项检查有判别力。反向检查也找到了明确边界：输入 `rules=0` 的符号 Grant 得到 `new:admitted`；输入旧 Receipt 得到阶段 10 的 `Unauthorized:CapabilityNotGranted`，规范要求阶段 3 的 `ReservedKind`。独立版本测试用的是旧 `model.Replica`，没有在同一个 `Replica2` 上执行升级和重发现。缩容 harness 只数操作，不数字符和父链接，新增的 hold 操作还省略了文本载荷和树名。[投递与 hold harness](scratchpad:b5-r3-bundle-20261123-231956/model/model2.py:104) · [旧 judge 与版本测试](scratchpad:b5-r3-bundle-20261123-231956/model/model.py:395)

**规范编码与 Ed25519。** 对已列的合法 v1 字段值，我没有找到两个可接受的 body 编码。固定宽度、严格 UTF‑8、按原始 ID 字节检查严格递增、枚举及 option 判别字节、禁止尾字节，足以区分各字段；`Frontier::from_iter` 确实会排序去重，因此 A.1 要求先查原始顺序是必要的。变长 `authors` 的 count 预检应使用最小记录尺寸，再逐项校验。验签方面，固定版本 dalek 源码与 A.5 的四项规则一致：公钥须解压后重压缩，关闭 `legacy_compatibility` 才检查 `S < ℓ`，拒绝小阶 A/R，按约化 challenge 计算无余因子方程并比较 R 字节。混合阶点仍由方程裁定。我按这四项独立计算作者的 12 个公开向量，**从 0 编号仅第 3 个通过**。RFC 8032 §5.1.7 允许带余因子的验证式，因此项目保留精确方程是必要的。[Frontier 实现](../../crates/deve-model/src/frontier.rs:48) · [dalek 2.2.0 验证源码](https://docs.rs/ed25519-dalek/2.2.0/src/ed25519_dalek/verifying.rs.html#357-379) · [标量检查源码](https://raw.githubusercontent.com/dalek-cryptography/curve25519-dalek/8016d6d9b9cdbaa681f24147e0b9377cc8cef934/ed25519-dalek/src/signature.rs) · [曲线库的阶判定](https://raw.githubusercontent.com/dalek-cryptography/curve25519-dalek/5312a0311ec40df95be953eacfa8a11b9a34bc54/curve25519-dalek/src/edwards.rs) · [作者固定向量](https://github.com/novifinancial/ed25519-speccheck/blob/65519336fda78a3d016e947df6d82848aca0c9da/cases.json) · [RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.7)

**分支定理、锚点与 V3。** 对 B.3 第 307–315 行的两个命题，审查状态为 `accepted_candidate`。取任一对两组依赖闭合的有限已接纳 v1 版本 `V` 和分支 `b`。可见操作 `p` 的 own-DAG 父 `q` 属于 `V`，且其分支属于 `{branch(p), MAIN} ⊆ {b, MAIN}`。文档创建移动同理属于完整 `view(V,b)`。这给出逐 DAG 的父闭包和整个视图的建档闭包；可回放结论保留容量前提。锚点在 `closure(F)` 上取视图，空 `F` 也有确定结果。授权检查先验证 `Revert` 目标形状，再以自己的 author、grant、branch 检查最大 `edge`，与已签核 V3 一致。[B.3 证明与 anchor 规则](../../docs/work/1b-b5.md:307) · [V3 原文](../../docs/work/1b-undo.md:195)

**G‑1 与 S5‑1。** 独立编码所得登记 request 为 **141 字节**，digest 为 `8d736e5c2b8427d0c2ea88baeca5aaaf32cbeb3e4999b1071a9724824a38199d`。用固定种子的设备钥签名，在 enrolment 域验证成功，换 op 域失败。G‑1 自身可复算，与 §F 的 `g4` 冲突见 finding 4。S5‑1 的图也正确：`tX` 在 `g7` 的过去中，`e1` 的文本父只有 `t0`，故删 `(t0,1)`，指定文本 cut 得 `Xa`。仓库已有 1a `Xa` 内核夹具；其中 `g` 是符号 ID，没有运行 B5 的 grant 验证。`model3` 本身不回放正文。[G‑1](../../docs/work/1b-b5.md:554) · [现有内核夹具](../../crates/deve-crdt/tests/common/text_fixtures.rs:84)

**优先补的夹具**是扩容后 `held→parked` 的多层传播、各记录状态的三种签名重送及保留见证、阶段 2–3 的拒绝与子项、空 `Revert` 等静态双错、同一副本升级后重取孤立 head，以及只经间接 `auth_deps` 取得创建操作的首条文本操作。符号授权表还缺 `RootOnly`、`RootCannotWrite`、`GrantNotInPast`、`NotAGrant`、非法 Revocation 和 `Revert` 再引用 `Revert` 的区分用例。

## 未覆盖

- 本提交没有 `deve-ledger`。未运行未来 Rust 编解码器的 P1–P4、真实 frame 收发、持久化重启、归档恢复、跨平台容量边界或 768 MB 基准。
- 3,000 个顺序是固定种子的抽样。没有穷举 54 项的全部排列，也没有将缺少固定输入的夹具计为已通过的签名字节向量。
- ADR 0024 r5 的批准事务、真实双设备同步、v2 epoch 协议和未来采纳算法均未验收。此次只核对了它们对 v1 的输入与约束。全程只读，工作树保持干净。
