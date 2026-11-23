# B5 Op v1 encoding spec r5 — GPT-6.2 review (2026-11-24)

- **Scope:** `docs/work/1b-b5.md` draft r5 at `03525d73a`, with the throwaway fixture model (`model5`; session scratchpad, not in the repository).
- **Run:** `gpt-6.2-astra`, effort `xhigh`, read-only, exit 0, about 928 s.
- **Verdicts:** Part A not ready; Part B not ready.
- **Findings:**
  - **2 blockers:**
    - **model evidence.** Two mutations passed: a stage-3 answer that depended on local history, and a rules-0 delivery that left a kept signature;
    - **one IPv4-mapped IPv6 server** with two serializations and two digests.
  - **6 should-fix items:**
    - the default limit, one past the kernel's;
    - no `EmptyUndo` fixture;
    - head exchange read the peer's inventory;
    - the error code for `Revert` targets out of order or repeated;
    - G10 omitted the early static rejection;
    - framing edges.
  - **2 nice-to-have items:**
    - the variable-length pre-check;
    - device labels.
- **Confirmed by the reviewer:**
  - r4 items 1, 2, 4 and 8 and the missing fixtures are closed;
  - all 73 fixtures recomputed independently match;
  - §A.5, G-1 and §B.3 hold.
- **Claude's response.** `model6` reads refusals from the table and checks the whole stored state. All twelve mutations are caught, including the review's five; the run covers 74 ops over 3,000 orders. The spec answers in r6, "Changes in r6".

## Review, verbatim

| 部分 | 签核判定 | 决定性原因 |
|---|---|---|
| **Part A** | **not ready** | 两个违反 §A.7 的变异分别通过了完整的 3,000 轮测试。一个让阶段 3 的首错取决于本地历史，另一个让未记录的拒绝留下签名。默认容量边界也仍比 Rust 多放行一个事件。 |
| **Part B** | **not ready** | §B.5 要求为服务器 origin 签署唯一的规范字符串，但对同一个 IPv4 映射 IPv6 地址，仍可得到两份不同的登记请求和摘要。 |

审查基线为 `03525d73a76aec9ff716ece7aee8d11e4e49c9c9`。仓库正文与 r5 证据副本的 SHA-256 均为 `96322775371f8e3a9660bebc557ba606b800f42ea48eeaf8b0022cca9fa47220`。以下区分规范缺陷 **(a)**、模型证据缺口 **(b)** 和 owner 决策表述 **(c)**。全程只读，结束时工作树干净。

## 阻断项

1. **BLOCKER | (b) Part A，§F 的逐投递 oracle 与 P3。** 我分别在内存中注入两个错误，两次均通过全部 3,000 轮及 hold、raise、upgrade 场景。
   - 让 `rcpt` 在副本尚未接纳 `g1` 时返回 `Malformed{authors}`。空副本首次投递实得该错误，§A.7 要求仅凭保留标签就返回 `ReservedKind`。`accepted_for_storage()` 和预期响应 `final()` 都调用被测副本的 `static()`，因此会同时改变答案。
   - 让规则版本为零的投递先写入 `kept["zero"]="good1"`，随后正常返回 `rejected:Malformed{rules}`。实测 `kept` 已有记录，`snapshot()` 仍为 `{}`。它只从四个状态容器枚举 ID，漏掉了单独多出的签名键。

   这直接影响 r5 声称已验证的两项性质，即拒绝响应与到达历史无关、拒绝投递不会改变存储。**最小修复**是从夹具的独立静态预期计算阶段 2–4 的响应，逐投递直接比较完整 `kept` 映射及各状态集合，并把上述两个变异加入检查。P3 第 748 行仍指向共用状态机的 `model4`，应一并改正。[§F 的承诺](../../docs/work/1b-b5.md:612) · [snapshot 与逐投递断言](scratchpad:b5-r5-review/bundle/model/model5.py:111) · [共用的静态判定](scratchpad:b5-r5-review/bundle/model/model4.py:120)

2. **BLOCKER | (a) Part B，§B.5 `server`。** 保持 G‑1 的其余字段不变，仅把服务器设为同一个 IPv4 映射 IPv6 地址。用 `https://[::ffff:192.0.2.1]` 编码，实算请求摘要以 `a15056d3` 开头。用 `https://[::ffff:c000:201]` 编码，摘要以 `88217b08` 开头。本机 Node 的 `URL.origin` 对两者均输出后者。RFC 5952 §5 对这类地址**推荐**混合表示，也允许依赖外部前缀知识；WHATWG 的 IPv6 序列化逐段输出十六进制。RFC 6454 §6.2 要求追加 host，没有替 B5 选定这两种写法之一。于是设备和批准端可以为同一端点生成不同字节，随后在 §B.5 的自身 origin 相等检查处拒绝登记。**最小修复**是固定一种 IPv6 序列化算法，例如所有地址一律使用十六进制段，并将上述两串列为一正一反。[§B.5 字段与批准检查](../../docs/work/1b-b5.md:403) · [RFC 5952 §5](https://www.rfc-editor.org/rfc/rfc5952.html#section-5) · [RFC 6454 §6.2](https://www.rfc-editor.org/rfc/rfc6454.html#section-6.2) · [WHATWG URL §3.6](https://url.spec.whatwg.org/#concept-ipv6-serializer)

## 其余发现

3. **SHOULD_FIX | (b) Part A，§A.7 阶段 12、§F 容量模型。** 对未显式配置限额的文档，把已接纳事件数置为 `4,294,967,294`，再投递合法的 `tX`。模型实得 `new:admitted`，新总数为 `4,294,967,295`。Rust 的 `has_room` 要求新总数严格小于 `u32::MAX`，此处应为 `held:CapacityExceeded`。r5 已修正比较符，但默认值仍是 `1 << 32`。**最小修复**是把默认首个非法总数改为 `(1 << 32) - 1`，并保留一个不传 `limits` 的边界用例。现有显式限额 `3` 的测试可以继续使用。[模型默认值](scratchpad:b5-r5-review/bundle/model/model5.py:66) · [Rust 的三项严格比较](../../crates/deve-crdt/src/text/egwalker/store.rs:423)

4. **SHOULD_FIX | (b) Part A，§F 的共享阶段 8–11 判定。** 接纳 `g1,c0,t0` 后，让 `P` 在 `Doc(c0)` 上提交父为 `{t0}` 的 `Undo(P, fresh_intent)`。该 intent 从未有 primary op，原模型实得 `new:EmptyUndo`。我把共享判定器的这一结果改为接纳，反例随即得到 `new:admitted`，原有三个场景和 3,000 轮仍全部通过。表中没有一行固定 `EmptyUndo`。**最小修复**是把这条历史及 `EmptyUndo` 预期加入 §F。还可复用同一输入验证阶段边界：先让同文档的 `tX` 触发容量 hold，原模型对这个 `Undo` 实得 `new:held`。[共享判定](scratchpad:b5-r5-review/bundle/model/model.py:299) · [已签核的 undo V1](../../docs/work/1b-undo.md:183)

5. **SHOULD_FIX | (b) Part A，§F 的升级与 head exchange。** `n5` 确实没有本地 dependent，但测试用 `peer_has = set(ops)` 枚举完整夹具库存，再逐项投递本地缺少的记录。测试没有“对端实际公告的 heads”这个输入。因此即使公告漏掉孤立的 `n5`，这段代码仍会从库存中找到它。现有证据验证了升级后重送能接纳 `n5`，尚未验证重新发现它的机制。**最小修复**是让测试接收显式的远端已接纳 heads，仅从公告 ID 沿缺失依赖取回。移除 `n5` 的公告后，该项验收应失败。无需实现真实网络。[升级场景](scratchpad:b5-r5-review/bundle/model/model5.py:236) · [规范的重新发现保证](../../docs/work/1b-b5.md:263) · [架构 §6](../../docs/architecture.md:114)

6. **SHOULD_FIX | (a) Part A，§A.7 阶段 3 与 undo V1 的错误码。** 取合法 `Revert` 信封，将载荷编码为 `0x05 ‖ u32be(2) ‖ id(uP) ‖ id(uP)`。按 r5 的原始 `set` 解码规则，第二个 ID 触发 `Malformed{targets}`。已签核的 V1 要求目标互异，违反其形状规则返回 `InvalidRevert`；现有内核也明确把重复和逆序目标归入该错误。接纳集合一致，跨入口的稳定错误码不同。**最小修复**是在阶段 3 保留原始字节顺序检查，明确 `Revert.targets` 重复或逆序时的公共错误码，并为重复目标固定一个精确预期。沿用 `InvalidRevert` 即可与 V1 对齐。[阶段 3](../../docs/work/1b-b5.md:232) · [undo §5 V1](../../docs/work/1b-undo.md:183) · [ReplayError 契约](../../crates/deve-crdt/src/error.rs:55) · [实际比较](../../crates/deve-crdt/src/tree/moveop.rs:338)

7. **SHOULD_FIX | (c) Part A，G10 的签核清单不完整。** `uRoot` 的 `target_author=ROOT` 在阶段 3 被拒且不记录，故 `dURoot` 永久 `parked`。仅采用 G2 的“ROOT 只创作根签操作”和已签核的 V1，等依赖齐备后，同一 `Undo` 会因覆盖零条 primary op 得到已记录的 `EmptyUndo`，其 dependent 随后得到 `DependsOnRejected`。提前拒绝改变了可观察的状态传播。G10 声称列全超出 F-table 的规则，却没有列出这个选择。**最小修复**是在 G10 增列这项提前拒绝及其对 dependent 的后果，让 owner 对 r5 实际选择的行为签核。G9 的“大 Frontier 保留原稿并拒绝签名”已正确表述为 owner 取舍，G8 已由 D33 决定。[G10](../../docs/work/1b-b5.md:70) · [`uRoot` 和 `dURoot`](../../docs/work/1b-b5.md:527) · [V1](../../docs/work/1b-undo.md:184)

8. **SHOULD_FIX | (a) Part A，§A.3、§A.7 的 framing 边界。** 输入四个零字节的 `body_len`，后接恰好 64 个零字节。长度声明完全兑现。§A.3 说完整 frame 无论长度都进入阶段 2，阶段 1 却明确因 `body_len < 2` 返回 `copy-refused:Malformed{framing}`。另一个边界是在合法 `g4` body 内追加 `00` 并相应增加 `body_len`。此时 frame 完整，§A.1 要求阶段 3 拒绝剩余字节，但没有可供 `Malformed{field}` 指名的失败字段。**最小修复**是把 §A.3 的承诺限定为 `body_len ≥ 2`，并给 **body 内**尾随字节规定一个阶段 3 子码，例如 `Malformed{trailing}`。两条向量可区分外层 framing 与内层编码。[§A.3](../../docs/work/1b-b5.md:131) · [阶段 1–3](../../docs/work/1b-b5.md:230) · [禁止剩余字节](../../docs/work/1b-b5.md:90)

9. **NICE_TO_HAVE | (a) Part A，§A.1 的变长列表预检。** `Grant.authors` 的记录含变长 `label`，公式中的 `item_size` 没有单一的实际值。G‑1 的 `g4` 在作者计数之后还剩 92 字节。按最小记录宽度 `32+1+4=37` 预检可以通过，按最大宽度 `165` 预检会拒绝这个已发布的正例。**最小修复**是明确变长记录使用最小线编码宽度做 count 预检，再逐项检查实际长度。[§A.1](../../docs/work/1b-b5.md:89) · [作者记录](../../docs/work/1b-b5.md:369) · [G‑1](../../docs/work/1b-b5.md:660)

10. **NICE_TO_HAVE | (a) Part B，G7、§B.4 的设备显示名。** 现有夹具已包含反例。`g1` 把同一把 `D1` 钥标成 `laptop`，其因果后继 `g8` 标成 `laptop-2`。G7 承诺显示选择是确定的，B.4 的算法只规定按 `ActorId` 选择 `kind` 和 `label`。在包含两份 grant 的版本里，按操作引用的 grant 显示设备名和按该钥最新 grant 显示设备名，会给早期操作显示不同名称。**最小修复**是指定展示该操作的 `grant.label`，或把版本内的选择规则明确扩展到 `grantee`，用 `g1/g8` 固定结果。[G7](../../docs/work/1b-b5.md:67) · [§B.4 显示规则](../../docs/work/1b-b5.md:393) · [`g8`](../../docs/work/1b-b5.md:523)

## r4 逐项关闭判定

| r4 项 | r5 判定 | 核对结果 |
|---|---|---|
| 1. Grant 静态规则首错 | **已关闭** | 阶段 3 在原始字节上检查 `authors` 顺序，再依次执行 `authors → scope → caps`。原双错输入 `authors=[]、main=0、proposals=none` 唯一得到 `Malformed{authors}`。这是正文关闭，完整 Grant 解码仍待实现。[阶段 3](../../docs/work/1b-b5.md:232) |
| 2. 缩小编辑基线 | **已关闭** | 对 32,768 个并发单字符头上的全删，G9 要求签名前返回 `BaseNotRepresentable` 并保留文件变更，符合上次写盘 Frontier 的契约。[G9](../../docs/work/1b-b5.md:69) · [架构 §4](../../docs/architecture.md:53) |
| 3. Oracle 共享状态机 | **部分关闭** | 阶段 7 分类和递归已独立，r4 指定的两个变异均有捕获记录。逐投递响应及完整存储的独立性仍被发现 1 的实测反例否定。 |
| 4. Fixpoint 缺少容量前提 | **已关闭** | §A.7 明确只在容量以内承诺结果由存储集合决定，超限时按已接纳历史稳定，并恢复已记录状态。[Fixpoint 规则](../../docs/work/1b-b5.md:255) |
| 5. 模型限额与内核不符 | **部分关闭** | 文档筛选、严格小于和显式小限额已修。默认生产边界仍差一，见发现 3。 |
| 6. `server` 主机形式 | **原两条反例已关闭，规范化未完全关闭** | `notes.example` 和 `[::1]` 已明确接受。映射 IPv6 仍缺少唯一写法，见发现 2。 |
| 7. 版本分派与孤立 head | **正文已关闭，证据部分关闭** | 阶段 2 明确分派到对应版本的解码器和验证器，§F 明示模拟 v2。`n5` 经完整库存重送成功，heads 重新发现仍待验证，见发现 5。[版本分派](../../docs/work/1b-b5.md:231) |
| 8. Anchor `NotInPast` | **已关闭** | B.3 为 `F ⊄ ledger_past` 指定了 `NotInPast`，`AN5` 的独立推导与模型结果一致。[Anchor 谓词](../../docs/work/1b-b5.md:354) · [`AN5`](../../docs/work/1b-b5.md:534) |
| 附列缺失夹具 | **已关闭** | `dEmpty/dRcpt/dURoot` 均等待未记录的依赖。held 状态下重送第二个有效签名和坏签名，测试均检查响应及首签名保留。孤立 head 的证据归第 7 项。[held 重送断言](scratchpad:b5-r5-review/bundle/model/model5.py:215) |

## 验证记录与边界

- **模型与夹具。** 我重跑了原版 `python3 -I -B model5.py`，三行 `ok`、退出码 0。原有七个 mutation 的 `caught` 结果取自 `evidence/mutate5.out`。上文三个新增变异均由我分别在内存中完整重跑。`table5.py` 重生成结果、`table5.md` 和正文表格逐字节一致。我还从 Markdown 独立推导了 73 行在 v1 支持集下的终态，零处不符，共 36 个 admitted、23 个已记录拒绝、6 个未记录拒绝、6 个 parked、2 个 unsupported。[§F 表](../../docs/work/1b-b5.md:461) · [原七项变异记录](scratchpad:b5-r5-review/bundle/evidence/mutate5.out:1)
- **Ed25519。** §A.5 与指定版本源码相符。`ed25519-dalek 2.2.0` 的 `verifying.rs:120,165` 保留输入编码，`:357` 解压 `R`、排除小阶并逐字节比较重算的 `R`，`:548` 约化 challenge；关闭 `legacy_compatibility` 时 `signature.rs:91` 检查规范标量。`curve25519-dalek 4.1.3` 的 `edwards.rs:212,566,1227` 分别对应解码 `y`、重压缩、小阶判定，`field.rs:330` 明示解码接受非规范代表。因此 r5 单独重压缩公钥的步骤有实际作用。我按 §A.5 的方程独立计算作者公开的 12 个向量，从 0 编号仅第 **3** 个通过。[本机验签源码](~/.cargo/registry/src/index.crates.io-…/ed25519-dalek-2.2.0/src/verifying.rs:357) · [标量检查](~/.cargo/registry/src/index.crates.io-…/ed25519-dalek-2.2.0/src/signature.rs:91) · [曲线点重压缩](~/.cargo/registry/src/index.crates.io-…/curve25519-dalek-4.1.3/src/edwards.rs:566) · [域元素解码](~/.cargo/registry/src/index.crates.io-…/curve25519-dalek-4.1.3/src/backend/serial/u64/field.rs:330) · [RFC 8032 §5.1.3](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.3) · [RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.7) · [论文作者的固定向量](https://github.com/novifinancial/ed25519-speccheck/blob/65519336fda78a3d016e947df6d82848aca0c9da/cases.json)
- **G‑1 与分支视图。** 独立编码得到 G‑1 请求长 **141 字节**，摘要为 `8d736e5c2b8427d0c2ea88baeca5aaaf32cbeb3e4999b1071a9724824a38199d`。`g4` body 长 **269 字节**，`OpId` 为 `aa826e2d083ace13c620ff6cafbed8d524a0e3980d54c42068b57e21b0880f03`。请求签名在登记域通过，换到 op 域失败。对有限、已接纳且对两组依赖闭合的 v1 版本，§B.3 的 own-DAG 父闭包和建档可见性两项结论成立。D33 的保留标签及能力位边界一致。[G‑1](../../docs/work/1b-b5.md:649) · [分支定理及前提](../../docs/work/1b-b5.md:327) · [D33](../../docs/work/adoption.md:4)

该提交尚无 `deve-ledger`。本轮没有执行未来 Rust 编解码器的 P1–P4、全部 73 行的真实签名字节对照、真实超大文档、崩溃恢复或网络同步。容量上界使用注入计数验证。ADR 0024 r5 的批准事务、实际 rules v2 和后续采纳协议均未作实现验收。
