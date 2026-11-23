# B5 Op v1 encoding spec r6 — GPT-6.2 review (2026-11-24)

- **Scope:** `docs/work/1b-b5.md` draft r6 at `36cda0ca4`, with the throwaway fixture model (`model6`; session scratchpad, not in the repository).
- **Run:** `gpt-6.2-astra`, effort `xhigh`, read-only, exit 0, about 678 s.
- **Verdicts:** Part A not ready; Part B not ready.
- **Closure of r5's findings:** 7 closed, 3 partly closed.
- **New findings:**
  - **3 blockers:**
    - **rediscovery after an upgrade.** A supported op under an unparseable newer head is lost;
    - **numeric IPv4 hosts.** `0x7f000001` has two canonical forms;
    - **model containers.** A union of containers was compared, and counts and levels were missed.
  - **3 should-fix items:**
    - advertised heads were taken from the inventory;
    - a `Revert` target in the ledger past only;
    - G10's wording.
  - **1 nice-to-have item:** the root author's display.
- **Claude's verification:**
  - Node's WHATWG URL parser gives `https://0x7f000001` and `https://127.1` an origin of `https://127.0.0.1`, and gives `[::ffff:192.0.2.1]` an origin of `[::ffff:c000:201]`.
  - `model7` covers 75 ops over 3,000 orders, and all fifteen mutations are caught, including the review's four.
- **Response:** the spec answers in r7, "Changes in r7".

## Review, verbatim

r5 的 10 项发现中，**7 项的原始反例已关闭，3 项部分关闭**。部分关闭的是 **#1 完整存储状态、#5 已接纳 heads、#7 静态拒绝对 dependent 的影响**。两部分的签核结论均为 **NOT READY**，理由分别列在文末。

审查基线为 `36cda0ca4e09d25abb5dd8a6380d5ea2a279e831`。仓库正文与指定副本的 SHA-256 均为 `4868caef801251ee175dc73a2cbd0e7d5264671dcc3e8aa8b52f1c4b44eaad31`。全程只读，结束时工作树干净。

## 1. r5 逐项关闭判定

| r5 项 | 分类 | r6 判定与核对结果 |
|---|---|---|
| 1. 拒绝响应和完整存储状态 | (b) | **部分关闭。** `rcpt` 的预期现取自夹具，`zero` 单独留下 `kept` 键也会被发现。原来两个变异均已捕获。但成功投递后仍只比较状态集合的并集，拒绝前后的快照又遗漏容量计数。两个新变异均通过完整套件，见发现 3。[§F](../../docs/work/1b-b5.md:616) |
| 2. IPv4 映射 IPv6 的两种表示 | (a) | **原反例已关闭。** `https://[::ffff:c000:201]` 是唯一接受的那一串，混合写法 `https://[::ffff:192.0.2.1]` 明确拒绝。该选择与 WHATWG 的 IPv6 序列化一致。发现 2 涉及另一条输入路径。[§B.5](../../docs/work/1b-b5.md:405) · [WHATWG IPv6 serializer](https://url.spec.whatwg.org/#concept-ipv6-serializer) · [RFC 5952 §5](https://www.rfc-editor.org/rfc/rfc5952.html#section-5) |
| 3. 默认容量差一 | (b) | **已关闭。** 无显式限额时，已有 `u32::MAX − 1` 个事件再加一个会 hold，已有 `u32::MAX − 2` 个再加一个可接纳。恢复旧默认值的变异被捕获。Rust 对事件、插入字符和父链接均作严格小于比较。[§A.7 阶段 12](../../docs/work/1b-b5.md:243) · [Rust `has_room`](../../crates/deve-crdt/src/text/egwalker/store.rs:423) |
| 4. 缺 `EmptyUndo` 夹具 | (b) | **已关闭。** `uE` 在正常文档得到已记录的 `EmptyUndo`，在已经 hold 的文档得到 `held`。将空 undo 改成接纳的变异被捕获。修订摘要第 871 行的 “admitted as `EmptyUndo`” 应改为 “rejected with `EmptyUndo`”，正文、表和模型的预期一致。[`uE`](../../docs/work/1b-b5.md:538) · [修订摘要](../../docs/work/1b-b5.md:871) |
| 5. Head exchange 读取对端库存 | (b) | **部分关闭。** `exchange` 现在以公告为入口，移除孤立 `n5` 确实会令它消失。但公告仍由包含 rejected 和 parked 的库存生成。声称“经本地 dependent 找回 `n2`”的测试走的是对端错误公告的 `n3`，见发现 4。[§F 升级场景](../../docs/work/1b-b5.md:600) |
| 6. `Revert.targets` 重复或逆序的错误码 | (a) | **已关闭。** 阶段 3 在构建集合前检查原始顺序。重复、逆序和空集都有明确预期 `InvalidRevert`，与已签核的 undo V1 及内核一致。[阶段 3](../../docs/work/1b-b5.md:234) · [负向量](../../docs/work/1b-b5.md:716) · [内核检查](../../crates/deve-crdt/src/tree/moveop.rs:338) |
| 7. G10 漏列提前拒绝 | (c) | **部分关闭。** G10 已列出这个决定，`uRoot → dURoot` 的例子正确。但“其 dependents 永远 parked”写成了无条件结论，与阶段 7 的优先级冲突，见发现 6。[G10](../../docs/work/1b-b5.md:72) · [阶段 7](../../docs/work/1b-b5.md:238) |
| 8. Framing 与 body 内尾字节 | (a) | **已关闭。** `body_len=0` 加足 64 字节在阶段 1 得 `copy-refused:Malformed{framing}`。合法 body 内追加 `00` 并同步增大长度，在阶段 3 得 `Malformed{trailing}`。两例已有分别的向量。[§A.3](../../docs/work/1b-b5.md:133) · [边界向量](../../docs/work/1b-b5.md:700) |
| 9. 变长记录的列表预检 | (a) | **已关闭。** `authors` 明定以最小线宽 `32+1+4=37` 做计数预检，之后逐项检查实际长度；G‑1 的短标签可通过。[§A.1](../../docs/work/1b-b5.md:91) |
| 10. 同一设备密钥的显示名 | (a) | **原反例已关闭。** 同一版本中，引用 `g1` 的 op 显示 `laptop`，引用 `g8` 的 op 显示 `laptop-2`。后授予的名称不会改写早期操作的设备名。[G7](../../docs/work/1b-b5.md:69) · [§B.4](../../docs/work/1b-b5.md:395) |

下文分类沿用题意：**(a) a defect in the spec**，**(b) a gap in the throwaway model's evidence**，**(c) an owner decision already framed in the spec's G1–G10**。

## 2. 剩余发现

**1. BLOCKER | (a) | Part A，§A.7 升级后的重新发现。**  
取一个已经接纳 `g1 → c0 → t0 → n5 → h3` 的对端。`n5` 用规则 2，`h3` 用规则 3，其余用规则 1。接收端已有 `t0`，曾因只支持规则 1 而拒收 `n5`，本地没有指向 `n5` 的 dependent。现在它升级到 `{1,2}`。对端诚实地重新公告**全部**已接纳 heads，公告中只有 `h3`。接收端能读出规则号 3，却没有该版本的解码器来提取父 ID。按 §F 的拉取算法，交换在这里结束。我用两个模拟版本在内存中重跑，结果是对端五项全接纳、公告 `{'h3'}`、接收端 `n5=absent`。

这使 §A.7 对升级后重新发现的承诺失效，即使对端在线、持有原件且公告完整。**最小修复**是给 Phase 5 写明一个必要条件，例如对端须公告接收端可验证前缀的 heads，或者由对端分页提供闭包，使接收端无需解析未知子节点便能取得已支持的祖先。把上述三级历史作为验收例即可，无须现在设计规则 3 的载荷。[§A.3 的跨版本前缀](../../docs/work/1b-b5.md:119) · [§A.7 的重新发现承诺](../../docs/work/1b-b5.md:265) · [§F 拉取步骤](../../docs/work/1b-b5.md:603) · [同步的闭包分页约束](../../docs/work/epochs-v2.md:65)

**2. BLOCKER | (a) | Part B，§B.5 `server` 的 DNS 与 IPv4 分流。**  
让设备连接 `https://0x7f000001`，保留 G‑1 其他字段。字面 host `0x7f000001` 符合小写 ASCII LDH 标签语法。按 RFC 6454 取 URI 的小写 host 并执行 §6.2，可保留这串字符。WHATWG 的 HTTP(S) host parser 则将它识别为 IPv4，本机 `URL.origin` 实得 `https://127.0.0.1`。我分别编码同一组 G‑1 字段，两个请求摘要分别以 `a5af0b37` 和 `65fa0fe9` 开头。设备和批准端因此可从同一连接输入生成不同的签名字节，最终在 §B.5 的自身 origin 相等检查处拒绝登记。r6 只为 IPv6 指定了共同算法。

**最小修复**是也固定数字型 HTTP(S) host 的分类。例如沿用 WHATWG host parser，对解析为 IPv4 的输入只接受其四段最短十进制序列化，再加上上述一负一正两个向量。这里不需要 DNS 查询。[§B.5 字段](../../docs/work/1b-b5.md:405) · [批准端相等检查](../../docs/work/1b-b5.md:419) · [RFC 5890 的 LDH 定义](https://www.rfc-editor.org/rfc/rfc5890.html#section-2.3.1) · [RFC 6454 §4](https://www.rfc-editor.org/rfc/rfc6454.html#section-4) · [WHATWG host parser](https://url.spec.whatwg.org/#concept-host-parser)

**3. BLOCKER | (b) | Part A，§F 声称逐投递核对完整存储状态。**  
我独立注入了两个变异。每个都通过 3,000 轮以及 hold、raise、boundary、exchange 全套场景，退出码均为 0。

- **同一 ID 同时已接纳、已拒绝。** 接纳 `g1, AN3` 后，同时写入 `rejected[AN3]=DependsOnRejected`。成功投递路径只比较四个状态集合的**并集**，`state(AN3)` 又优先返回 `admitted`，两项断言都通过。随后投递一个以 `AN3` 为父的合法空前沿锚点，正常模型接纳，双重登记的副本实得 `new:DependsOnRejected`。
- **未记录拒绝改变下一条合法写入。** 让投递 `zero` 仍返回 `rejected:Malformed{rules}`，同时把文档事件计数加一。拒绝前后的 `full_state()` 均未包含 `count`。将首个非法总数设为 3，投递 `g1,c0,t0,zero,tX`，原模型对 `tX` 返回 `new:admitted`，变异模型返回 `new:held`。

**最小修复**是把 oracle 的结果拆成互斥的预期集合，分别直接比较四个容器及拒绝原因；拒绝投递的前后快照还应包括影响以后判定的 `count` 和已保存的控制级别 `level`。保留这两个变异作为回归检查。这是 r6 签核证据的阻断项，§A.7 对两段历史的正确结果已经明确。[§F 的声明](../../docs/work/1b-b5.md:616) · [模型快照](<scratchpad:b5-r6-codex-20261124-002607/model/model6.py:72>) · [成功投递断言](<scratchpad:b5-r6-codex-20261124-002607/model/model6.py:111>)

**4. SHOULD_FIX | (b) | Part A，§F 的升级场景使用了对端不会公告的 heads。**  
`run_versions()` 将通过静态筛选的记录放入 `peer_set`，再从中求 heads。模型得到 **68 条记录、41 个 heads**。我把同一批夹具实际投给支持 `{1,2}` 的对端，得到 **38 条已接纳记录、19 个已接纳 heads**。原公告中有 **29 个**属于 rejected 或 parked。其中 `n3` 是 `RulesVersionRegression`，原测试却从公告的 `n3` 沿父边找到 `n2`。以真实已接纳集合计算时，`n2` 自己就是 head。移除它的公告、保留本地 parked 的 `n3`，实得 `n2=absent, n3=parked`。

**最小修复**是从第二个实际运行的副本生成 `heads(remote.admitted)`。保留省略 `n5` 的负例。如果还要声称能经本地 `n3` 找回 `n2`，就将本地 parked 项缺少的依赖显式加入请求队列，并单独断言这条路径。[§F 对两条路径的说明](../../docs/work/1b-b5.md:603) · [公告和交换的实现](<scratchpad:b5-r6-codex-20261124-002607/model/model6.py:194>)

**5. SHOULD_FIX | (b) | Part A §F 共享判定器，Part B §B.1 的 `Revert` 引用规则。**  
依次接纳 `g1,c0,t0,uP`。再由 `D1/P/g1` 在同一文档和 `MAIN` 提交 `Revert{uP}`，取 `parents={t0}`、`auth_deps={uP}`。`uP` 在 `ledger_past`，却不在 `replay_past`。原模型给出阶段 9 的 `new:InvalidRevert`。我仅将共享判定器的成员检查从 `replay_past` 改成 `ledger_past`，该输入便得到 `new:admitted`，完整 3,000 轮及补充场景仍全部通过。

**最小修复**是把这条历史加入 §F，预期为**已记录**的 `InvalidRevert`。它与阶段 3 对重复、逆序、空目标的**未记录**拒绝分别覆盖两条规则。已签核的 undo V1 给出了唯一答案，规范语义无需改动。[§B.1](../../docs/work/1b-b5.md:303) · [undo V1](../../docs/work/1b-undo.md:183) · [共享判定器](<scratchpad:b5-r6-codex-20261124-002607/model/model.py:215>)

**6. SHOULD_FIX | (c) | Part A，G10 对“永久 parked”的签核表述。**  
取合法文本 op `d`，`parents={t0}`、`auth_deps={zero,s2}`。依次投递 `g1,c0,t0,zero,d`，模型返回 `new:parked`。再投递 `g3,r3,s2`，`s2` 成为已记录的 `Unauthorized:Revoked`，`d` 转为 `DependsOnRejected`。即使 `zero` 永远没有记录，`d` 也不会永久 parked。阶段 7 在这段历史上给出的结果明确，错在请 owner 签署的概括。

**最小修复**是将 G10 限定为“该依赖始终按缺失处理；其他依赖均已接纳时，dependent 持续 parked”，并保留阶段 7 对 rejected、held、missing 的优先级。现有 `uRoot/dURoot` 例子可以原样保留。[G10](../../docs/work/1b-b5.md:72) · [阶段 7 与重判规则](../../docs/work/1b-b5.md:238)

**7. NICE_TO_HAVE | (a) | Part B，§B.4 的 ROOT 作者显示。**  
只接纳 `g1` 就能遇到这个边界。`g1.author=ActorId::ROOT`，而所有 grant 的 `authors` 都禁止包含 ROOT。因此 §B.4 为作者选择 `kind` 和 `label` 时，候选集为空。普通设备的 `g1/g8` 显示规则已解决；首条治理操作的作者仍缺显示结果。

**最小修复**是明确 ROOT 使用固定的根身份显示，或明确它没有 grant 派生的 `kind/label`。这可以只改显示规则，无需增加线上标签。[根签名组合](../../docs/work/1b-b5.md:209) · [grant 的作者约束](../../docs/work/1b-b5.md:371) · [显示选择](../../docs/work/1b-b5.md:395)

## 3. 分别签核

| 部分 | 判定 | 决定性理由 |
|---|---|---|
| **Part A** | **NOT READY** | §A.7 承诺的升级重新发现，在诚实对端只公告一个更高版本 head 时会遗漏可验证的祖先。另有两个能改变后续公开结果的存储错误通过了全部签核模型检查。 |
| **Part B** | **NOT READY** | §B.5 仍允许设备和批准端对同一数字型 host 输入生成不同的登记请求摘要。该差异直接进入签名和批准时的相等检查。 |

**已验证。** 原版 `model6.py` 的 74 个 op、3,000 个顺序及全部补充场景通过。`table6.py` 重生成的表与正文逐字节一致。`mutate6.py` 列出的 12 个变异均在内存中独立重跑并被捕获。G‑1 请求独立编码为 141 字节，摘要以 `8d736e5c` 开头；`g4` body 为 269 字节，`OpId` 以 `aa826e2d` 开头。请求签名在登记域通过，在 op 域失败。[G‑1 固定输入](../../docs/work/1b-b5.md:657)

**验签边界。** §A.5 的公钥重压缩、排除小阶、规范标量及重算 `R` 的逐字节比较，与指定版本的本地源码一致。我按 §A.5 的方程独立计算了论文作者的 12 个公开向量，从 0 编号仅第 **3** 个通过。[ed25519-dalek 2.2.0 验签源码](https://github.com/dalek-cryptography/curve25519-dalek/blob/8016d6d9b9cdbaa681f24147e0b9377cc8cef934/ed25519-dalek/src/verifying.rs#L357-L379) · [curve25519-dalek 4.1.3 点编码](https://github.com/dalek-cryptography/curve25519-dalek/blob/5312a0311ec40df95be953eacfa8a11b9a34bc54/curve25519-dalek/src/edwards.rs#L565-L575) · [RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.7) · [作者的固定向量](https://github.com/novifinancial/ed25519-speccheck/blob/65519336fda78a3d016e947df6d82848aca0c9da/cases.json)

**IMPLEMENTATION GATES。** 当前提交尚无 `deve-ledger`。Rust 的 P1–P4、全部夹具的真实签名字节、S5‑1 的 `CharId` 回放、真实字符数及父链接容量边界、重启恢复和网络同步均未作实现验收。G9 的超大精确基线取舍仍交 owner；D33 已决定的采纳收据范围没有重开。[实现验收清单](../../docs/work/1b-b5.md:755)
