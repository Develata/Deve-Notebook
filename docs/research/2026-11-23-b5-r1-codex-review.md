# B5 Op v1 encoding spec r1 — GPT-6.2 review (2026-11-23)

- **Scope:** `docs/work/1b-b5.md` draft r1 at `bd9c99359`.
- **Run:** `gpt-6.2-astra`, effort `xhigh`, read-only, exit 0, about 525 s.
- **Verdicts:** Part A not ready; Part B not ready.
- **Findings:** 8 blockers and 10 should-fix items.
  - **Blockers:** capacity order dependence; park transitions; copy errors recorded under the `OpId`; the downward-closure counterexample; anchors borrowing adoption evidence; rewritten sources re-adopted; grant scope versus request; fixtures not reproducible.
- **Claude's verification:** every cited fact was checked against the repository and the local crate sources. That includes `VerifyingKey::to_bytes` returning the stored input bytes, `is_weak` and `to_edwards` in ed25519-dalek 2.2.0, epochs-v2 constraint 1, roadmap Phase 4 spike 4 and the 1a two-dependency case, and ADR 0024's decision numbering.
  - All findings were accepted.
  - Finding 6 led to a redesign: G8 became reuse only, after walking spike 4 under both options.
  - A throwaway model of the validation stages now checks every fixture over 3,000 arrival orders.
- **Response:** draft r2 of `docs/work/1b-b5.md`, "Changes in r2".

## Review, verbatim

**Part A — not ready。** §A.7 的停放、去重和容量规则不能保证 P3。即使两台副本运行相同版本、具有相同容量并收到完全相同的操作，最终的 `admitted` 和 `held` 集合也可以不同。

**Part B — not ready。** §B.3 的向下闭合结论只对限定后的文本和树视图成立。§B.6 能表达 A‑2 的两次收据，却不能决定下一次全量合并如何处理已改写的来源。登记批准也缺少从设备请求到最终授权的核对规则。

审查基线为 `main@bd9c993592f42bbfc240b17d26f6cbb793c003f2`。证据包的 13 个完整文件及 `egwalker.rs` 第 900–1060 行均与该提交逐行相符。以下反例是对设计规则的推演，涉及现有内核或 dalek 行为的判断另列源码依据。

## BLOCKER

1. **BLOCKER — Part A，§A.7 阶段 7、12，P3 — 最后一个容量名额由到达顺序决定。** 同一文档只剩一个事件名额时，两个并发、各自有效的操作 `a`、`b` 都可以单独放入。先收 `a` 的副本接纳 `a`、hold `b`，逆序副本恰好相反。若再有依赖 `a` 的操作，两边连进入阶段 7 后的结果也可能不同。内核的 `has_room` 读取当前 store 的事件、字符和父边总数。最小修复是明确账本接纳与本地物化容量的边界。若继续让容量阻止接纳，P3 必须限定在容量充足的历史上，另行规定容量耗尽时能对外声称什么。现有内核已有可缩小容量的测试入口。[P3](../../docs/work/1b-b5.md:441) · [实际容量判断](../../crates/deve-crdt/src/text/egwalker/store.rs:423)

2. **BLOCKER — Part A，§A.7 阶段 2、5、7 — 停放没有通向最终结果的状态转换。** 先收子操作 `c` 再收有效父操作 `p`，`c` 先被 park。按现有入口重试，阶段 5 承诺直接返回已记录的 parked；先收 `p` 再收 `c` 则两者都能接纳。若 `p` 最终被拒，同一缺口使 `c` 留在 parked，而逆序会得到 `DependsOnRejected`。未知版本还有一层问题：阶段 2 在验签前停放，同一 body 的好坏签名副本不能按“首个已验证副本”合并。最小修复是区分网络重送与内部重验，规定父项接纳、永久拒绝、解除 hold 和版本升级时的唤醒与递归传播。已知永久拒绝的依赖应优先于尚缺的依赖。未知版本的未验签副本要能在升级后重新取得或验证有效见证。[阶段表](../../docs/work/1b-b5.md:160) · [D31](../../docs/work/1b.md:75)

3. **BLOCKER — Part A，§A.3、§A.4、§A.7 阶段 1、5、6 — 传输副本的错误可以污染 body 的永久结果。** `body_len` 和 body 完整、签名被截短时，body 的 `OpId` 已可计算。若按“除 `BadSignature` 外一律记入 `OpId`”处理 framing 的 `Malformed`，随后到达的完整真件会被阶段 5 挡住。反方向也有问题：真件先接纳，随后同 body 的坏签名会得到已接纳的 duplicate 结果。这与 `epochs-v2.md` 对 v1 明定的“验签后去重”顺序相反。最小修复是把 framing 错误和签名错误记在交付副本上，只把该仓库中由完整 body 决定的永久结果记在 `OpId` 上。对不同签名字节先验签，已验证的逐字节相同副本可以走缓存。[拒绝和去重规则](../../docs/work/1b-b5.md:149) · [v1 必须保留的校验分层](../../docs/work/epochs-v2.md:53)

4. **BLOCKER — Part B，§B.1、§B.3 — “每个 DAG 的分支视图向下闭合”有直接反例。** 令提案 B 上的合法 `Anchor q` 成为一个 `MAIN Grant g` 的 Repository 父。两者 target 相同，Repository 又豁免分支父检查，故两者均可通过。按 `visible` 定义，MAIN 包含 `g`，却不包含 `q`。另外，定义本身没有要求 `p` 属于正在查询的版本，字面上未来的 MAIN 操作也满足谓词。最小修复是显式给出查询版本 `V`，在 `p ∈ V` 的前提下定义视图，把闭合定理限定为各文档的文本 DAG 和树 DAG，并单独定义治理 DAG 的读取。对该限定命题，已接纳版本的因果闭包、父检查和 receipt 的逐父闭包足以给出归纳证明。[分支定义与证明](../../docs/work/1b-b5.md:220)

5. **BLOCKER — Part B，§B.1 `Anchor`、§B.3 — 锚点可以借用其命名版本之外的采纳凭证。** 令 `x` 是提案操作，`R` 将它采纳到 MAIN。随后 MAIN 锚点把 `frontier` 写成 `{x}`，并把 `R` 放进自己的 ledger past。按锚点自身的 past 检查，`x` 可见，锚点有效。但按它命名的 `closure({x})` 重建时，后继 `R` 不在其中，`x` 在 MAIN 上不可见。两个读取方式会给出不同正文。最小修复是以所命名 frontier 的闭包计算该分支的快照，并要求采纳见证也位于该 cut。空 frontier 也须一并裁定：既有模型支持空版本，B4 要求的是被 past 覆盖的反链，A.6 新增了非空限制。[Anchor 检查](../../docs/work/1b-b5.md:205) · [B4 锚点契约](../../docs/work/1b.md:311) · [空 Frontier](../../crates/deve-model/src/frontier.rs:6)

6. **BLOCKER — Part B，G8、§B.6、A‑2 — 改写来源在后续全量合并时仍可被原样复用。** A‑2 完成后，`x1` 已在 MAIN，`y1` 已替代 `x2`。此时再签一张 `reused={x2}` 的收据，`x2` 的父 `x1` 已可见，文档也存在，§B.6 的检查全部通过。于是 MAIN 同时包含 `x2` 和 `y1`。对“只采纳同一插入中的部分字符”的情形，现有 `sources={OpId}` 更无法表示究竟哪部分已经处理。另一个设备执行 `Undo{A,a1}` 也覆盖不到批准者意图 `h1` 下的 `y1`。最小修复是先让已签表示通过路线图的完整序列，即部分采纳、人工编辑、全量合并、异机撤销，并固定来源重复时的解释。若 owner 选择把字符区间和跨作者撤销交给 v2，须明确收窄 v1 可执行的采纳，并调整 Phase 4 的验收依赖。[收据规则](../../docs/work/1b-b5.md:301) · [收据用于后续去重](../../docs/architecture.md:43) · [Phase 4 spike 4](../../docs/roadmap.md:82)

7. **BLOCKER — Part B，§B.5、G‑1 — 正确的请求摘要不能证明最终 grant 对应用户批准的权限。** G‑1 的设备只请求 MAIN 上的 `TEXT` 和 `UNDO_OWN`。一个包含相同 `device_key`、相同正确摘要，却额外授予 `ADOPT` 或其他作者的 grant，仍满足 §B.5 写出的两个字段等式。根签完后，所有 peer 都会接受它。最小修复在可信批准端：核对 repo、server/account 到 ActorId 的绑定、设备钥、最终分支、能力和期限；明确缩权、扩权及重复批准的行为，并由登记服务一次性消费 challenge。加一个“相同指纹、相同请求摘要、不同最终范围”的负例。peer 仍可仅凭根签 grant 验证。[B.5](../../docs/work/1b-b5.md:279) · [ADR 0024 决定 4](../../docs/adr/0024-remote-client-mode.md:81) · [r4 审查的同一未决项](../../docs/research/2026-11-22-adr0024-r4-codex-review.md:28)

8. **BLOCKER — Part A/B 验收，Fixtures、G‑1、P1–P4 — 承诺的签名样例目前无法独立复算，部分 fixture 会先命中别的错误。** 文档把字节生成安排在实现之后；治理合同要求在编码 grants **之前**发布规范签名的 request/grant 对。现有表没有定全 descriptor nonce、actor/intent/branch 字节、依赖和若干信封字段。最小修复是先发布独立生成的固定输入、body、摘要及签名，对每个预期错误给出完整依赖图。手推时至少有以下差异。[fixture 设置](../../docs/work/1b-b5.md:324) · [冻结输入](../../docs/work/1b.md:21) · [ADR 的样例顺序](../../docs/adr/0024-remote-client-mode.md:92)

   | Fixture | 按已写历史会发生什么 | 最小补足 |
   |---|---|---|
   | A‑1、A‑2 | 按各 grant 独立签发的合法初始历史，`t0` 的闭包只有 `c0、g1` 等已列祖先。`x1` 声明 `grant=g2` 不会自动引入因果边，先得 `GrantNotInPast`。receipt payload 中列出 `x2` 也不会使它进入 `S`。 | 给 `x1` 显式加入 `g2` 依赖。让 `R1` 的依赖覆盖 `x2`，让 `R2b` 覆盖 `y1` 和来源 `x2`。 |
   | V3‑1、V3‑3 | 基础历史里没有 A 或 U1 的 primary op 供其 own-undo 覆盖。即使授权齐全，先得 `EmptyUndo`。V3‑1 的 D2 版本若未引入 `g5`，会在能力比较之前得到 `GrantNotInPast`。 | 写出被覆盖的 primary、文本父和各版本自己的 grant 依赖。 |
   | V3‑2 | “在 `R1` 之后”不能使 `u` 在 replay past 中覆盖 `x1、x2`。若只把 `R1` 放在 `auth_deps`，`u` 仍可能是 `EmptyUndo`。若后续 `Revert` 没有 `g4`，也测不到降权。 | `u` 的文本父覆盖 `x2`，ledger past 覆盖 `R1`；`Revert` 的父覆盖 `u`，ledger past 覆盖 `g4` 和所声称已观察的吊销。 |
   | S5‑1 | 在 `hello` **末尾**追加文本，位置 0 仍是原字符。错误地使用接收端当前正文解释删除，也能通过测试。 | 使用路线图的 `ab → Xab` 判别例，断言 `X` 在新 grant 的祖先中、在文本基线之外，并检查被删 `CharId` 及结果 `Xa`。[原始判别条件](../../docs/roadmap.md:32) |
   | S5‑3 至 S5‑7、T‑4 | 未定的 grant、分支或创建边会改变首错。例如 `g2` 只准提案，S5‑7 若在 MAIN 会先得 `BranchNotGranted`；T‑4 的 Doc 创建若只在 ledger past，会先得 `UnknownNode`。 | 写出每条用例的 branch、grant 和两组边，保证它只违反预期条件。 |

## SHOULD_FIX

9. **SHOULD_FIX — Part A，§A.5 — 签名接受方程与所查 dalek 源码相符，但公钥“round trip”有一个会静默失效的实现。** 在 2.2.0 中，`VerifyingKey::from_bytes` 同时保存输入的压缩字节和解压点；`to_bytes()` 返回前者。因此 `from_bytes(A)?.to_bytes() == A` 对一切成功解析的输入都成立。应明确写出 `vk.to_edwards().compress().to_bytes() == A` 和 `!vk.is_weak()`，同样应用于 descriptor 根钥、grantee 和登记设备钥。另应明确 `S` 和 SHA‑512 摘要按小端解释，固定 `k mod ℓ`，加入能区分“小阶”和“带非零扭分量但非小阶”的向量。关闭 `legacy_compatibility` 时，dalek 确实检查 `S < ℓ`、拒绝小阶 `A/R`、按压缩字节比较重算的 `R`。RFC 8032 的通用验证器允许带余因子的方程，仅标注“RFC 8032”不足以复现本项目的接受集合。[dalek 2.2.0 公钥与验证源码](https://docs.rs/ed25519-dalek/2.2.0/src/ed25519_dalek/verifying.rs.html#118-172) · [标量检查源码](https://raw.githubusercontent.com/dalek-cryptography/curve25519-dalek/8016d6d9b9cdbaa681f24147e0b9377cc8cef934/ed25519-dalek/src/signature.rs) · [curve25519-dalek 4.1.3 点编码源码](https://raw.githubusercontent.com/dalek-cryptography/curve25519-dalek/5312a0311ec40df95be953eacfa8a11b9a34bc54/curve25519-dalek/src/edwards.rs) · [RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.7)

10. **SHOULD_FIX — Part A，§A.4 — `OpId` 可以唯一标识 body，但不能唯一标识存档的签名字节。** 两个不同的有效签名分别先到，两台副本会保留不同原件。`NodeId`、`CharId` 和正文仍一致，这部分支持把签名排除在 `OpId` 外。受影响的是按 `OpId` 导出精确原件、审计和后续归档。最小修复是保留 body 身份方案，明确“任一验证见证”和 D31 所称“保留每份签名原件”的存储合同。若两份都算原件，应能在同一 `OpId` 下保留并寻址各自字节。签名向量也应区分 RFC 的确定性签发算法和验证器可接受多个见证这一事实。[首份副本规则](../../docs/work/1b-b5.md:94) · [精确原件要求](../../docs/work/epochs-v2.md:51) · [RFC 8032 §5.1.6](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.6)

11. **SHOULD_FIX — Part A，§A.1、§A.3、§A.7 — 规范 body 的唯一性可实现，分配边界和规范化时机尚未写全。** 所列集合的严格排序、固定宽度、选项标签和严格 UTF‑8 足以区分字段值，我没有找到必须接受的同值双编码。危险在实现边界：现有 `Frontier::from_iter` 会排序去重，若先构造它，再检查输入顺序，就会接受第二种编码。短 body 里的 `str` 也可以宣告很大的长度，1 MiB frame 上限不能阻止按声明长度预分配。最小修复是对原始字节顺序先检查，每个字符串在分配前检查剩余长度和字段上限，列表用不溢出的除法或 checked arithmetic。另须说明 1 MiB 是跨版本 framing 上限还是 v1 上限，否则较大的未来版本会在读取版本号之前被永久拒绝。[编码与 framing](../../docs/work/1b-b5.md:40) · [Frontier 自动去重](../../crates/deve-model/src/frontier.rs:48)

12. **SHOULD_FIX — Part A，§A.6–A.7 — 首错优先级有相互冲突的读法。** 一个父操作既属于错误的文档、又在当前分支不可见，阶段 9 的错误列表先列 `WrongParentDag`，§B.3 的正文却先列 `BranchViolation`。带缺父的空插入在 ledger 阶段 3 得 `EmptyOperation`，直接调用内核先得 `MissingParent`。另有一处实际遗漏：`New` 从自身 `OpId` 派生出的 child 若等于 `ROOT/TRASH`，现有内核按 V4 报 `ReservedNode`，A.6 只检查 `Existing`。最小修复是列唯一的 ledger 首错顺序，标明 ledger 与内核入口的差异，按解析后的 child 做保留值检查，并加双错误向量。保留 ID 边界可用注入测试 ID 校验，无须寻找哈希原像。[阶段 9](../../docs/work/1b-b5.md:168) · [内核首错](../../crates/deve-crdt/src/text/egwalker.rs:966) · [树内核对派生 child 的检查](../../crates/deve-crdt/src/tree/moveop.rs:273)

13. **SHOULD_FIX — Part A 的签核边界，§A.2–A.7 — “不增加新决定”会让 owner 签下尚未批准的有效性变化。** 例如 §A.3 禁止 `parents ∩ auth_deps` 非空，F4/F11 只定义了两组边各自的意义。A.6 对空锚点的限制、A.5 的精确验签集合，以及 A 对 G1/G3/G5/G9 的引用，也都会改变接纳集合或签名字节。另一方面，A 没有在位置字段旁重申已批准的 Unicode 标量单位和 F5 比较顺序。最小修复是列明 Part A 的独立签核范围及依赖的 G 决定，为新增拒绝条件提供 owner 决策项，并把 F1/F3/F5 对应到实际字段和向量。[Part A 的声明](../../docs/work/1b-b5.md:13) · [已批准的 F 表](../../docs/work/1b.md:121)

14. **SHOULD_FIX — Part B，§B.6、A‑2 — 两张收据可以无环，但单个 outbox entry 只保证提交 host 的命令原子性。** 原文第一段的单张 `R2` 与 `y1` 互等：`y1` 需要先使 `x1` 可见，`R2` 又要求 `y1` 已在自己的 past。后文的 `R2a → y1 → R2b` 能解开它。同步 peer 却可以先看到 `R2a、y1`，此时 MAIN 已变，仍没有 `y1` 的来源记录。最小修复是保留一份完整的双收据历史，规定这个前缀的正文与归属，把所有命令成员列入 outbox，并修正交叉引用为 ADR 0024 **决定 6**。若产品要求一次批准才同时公开内容和来源，一个无环的单收据备选是先在提案上签改写 op，再让最终收据一次引入闭合的原件、改写件及来源映射；这需要 owner 批准修改 `generated.op` 必须在 MAIN 的条件。[A‑2](../../docs/work/1b-b5.md:388) · [outbox 原子性范围](../../docs/adr/0024-remote-client-mode.md:138)

15. **SHOULD_FIX — Part B，§B.6 — 一个有效的 generated 映射目前只证明批准者声称了关联。** 任一较早的、由同一 author 写出的 MAIN 文本或树操作都可成为 `e.op`。`sources` 甚至可以包含提案上的 `Anchor`，只要其 intent key 匹配。随后另一张收据还可以给同一 op 增加不同来源。若读取端把这些关联用于自动跳过合并，就会漏掉实际内容。最小修复是限定允许的来源种类，定义同一生成 op 的多收据、重叠来源及冲突声明如何读取，并明确哪些关系足以用于去重。若允许跨文档改写，可以保留它，但须有对应的正例。[generated 检查](../../docs/work/1b-b5.md:307)

16. **SHOULD_FIX — Part B，G4、G5、§B.4 — 分支授权和采纳权限的实际范围需要显式签核。** `PROPOSALS` 允许写入任意提案，不能签发只限提案 B 的 grant。`ADOPT` 单独即可使一个在提案上合法的 `Undo/Revert` 对 MAIN 生效，即使批准者没有 MAIN 的 `UNDO_ANY`。V3 的递归边规则本身正确：同作者继承目标控制操作已固定的 level，异作者需要 `UNDO_ANY`，新控制操作按自己的分支检查一次。这里待决定的是**采纳权是否包含把该效果带入 MAIN 的权力**。最小修复是向 owner 明示这两种权限效果，给出“写 B 后尝试写 C”和“只有 MAIN `ADOPT` 时复用控制操作”的向量。若允许单提案授权，须在 freeze 前给分支选择器留出已定义的表示。[分支及能力位](../../docs/work/1b-b5.md:245) · [已签核的 V3](../../docs/work/1b-undo.md:195)

17. **SHOULD_FIX — Part B，G1、G2、§B.2、§B.5 — 初次信任的输入不完整。** 已有可信 `RepoId` 时，核验 descriptor 哈希可绑定根钥；首次连接若由同一来源同时提供 ID 和 descriptor，哈希只能证明这对值自洽。A‑2 所称第二个 peer“只给 signed ops”也缺少重算 `RepoId` 所需的 nonce。G2 中设备间共用 opaque `ActorId` 本身可行，但登记时仍需可信的 account→ActorId 绑定。最小修复是把预期 `RepoId`、descriptor 及其来源列为 clone、恢复和独立重放的输入，测试已有 pin 与新 descriptor 不符的情况。登记请求的 `server` 若代表 origin，也应固定签名用的规范序列化，以免两端对默认端口等产生不同摘要。[descriptor](../../docs/work/1b-b5.md:212) · [登记字段](../../docs/work/1b-b5.md:273) · [RFC 6454 §6.2](https://www.rfc-editor.org/rfc/rfc6454.html#section-6.2)

18. **SHOULD_FIX — Part B，G3、G9、§A.8 — 合法树名称并不总能作为一个本地文件名投影。** `a\b.md` 和 `CON.md` 都满足 G9。Windows 把反斜杠解释为路径分隔符，并保留 `CON` 等设备名。另一方面，`Doc` 的终身节点类型与 ADR 0022 中会随改名而变化的 `.md` 文件候选资格也需要区分。最小修复是给 Phase 3 的投影读取合同写明稳定的名字映射与反向 `NodeId` 绑定，并覆盖 `a.md → a.txt` 后再建 `a.md`、保留名和分隔符。此修复可保留平台无关的账本有效性。[G3/G9](../../docs/work/1b-b5.md:26) · [ADR 0022 的改名验收](../../docs/adr/0022-projection-dialect-and-byte-fidelity.md:70) · [Microsoft 文件命名规则](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file)

## 核对通过的边界及未覆盖项

并发吊销的规则与架构一致：选定 grant 在操作自己的 `ledger_past` 中，且其吊销不在该 past 中时，先收到吊销不会改变操作的有效性。G5 的显式引用也能区分“已声明的依赖尚未送达”和“完整因果过去根本不含所称 grant”。在容量充足、依赖已接纳、只读取操作自身 past 的前提下，没有发现收据在接收端晚到就能追溯改变既有操作有效性的规则。D31 对直接依赖检查版本单调性的归纳成立，v1 无须为此增加 epoch 字段。[授权顺序](../../docs/work/1b-b5.md:253) · [D31](../../docs/work/1b.md:73)

该提交尚无 `deve-ledger`。本次做了精确提交比对、本地 dalek 与内核源码检查、外部一手资料查证及最小历史推演。未运行实际 ledger、跨语言签名向量、完整排列测试、断电恢复、真实同步、Windows 投影或 768 MB 基准；也没有把这些列为已通过。所有文件均保持只读。
