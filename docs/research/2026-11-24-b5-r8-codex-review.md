# B5 Op v1 encoding spec r8 — GPT-6.2 scoped review (2026-11-24)

- **Scope:** `docs/work/1b-b5.md` draft r8 at `2d6a9ca4d`, scoped by D34's exit bar. A finding blocks only if two honest implementations would compute different `OpId`s, accept different signatures, or admit different sets.
- **Run:** `gpt-6.2-astra`, effort `xhigh`, read-only, exit 0, 532 s.
- **Verdicts:**
  - **Part B:** ready for owner sign-off under the D34 exit bar. The reviewer rebuilt all 75 fixtures, with 75 distinct `OpId`s, and every Expected outcome matched.
  - **Part A:** not ready, on one blocker. A §F vector put the 1 MiB bound on the frame, while G9 and stage 3 put it on the body. An op whose body is exactly 1 MiB is admitted under one reading and rejected under the other.
- **Should-fix:** whether a cross-document `DependsOnHeld` holds the target document.
- **Also checked by the reviewer:**
  - the 12 published Ed25519 vectors under §A.5;
  - dalek's checks;
  - all 720 orders of a six-delivery scenario;
  - G-1 and `g4`, which recompute.
- **Claude's response:** both items were fixed in r9. The body bound now has a pair of vectors, and only stage 12 holds a document.

## Review, verbatim

| 部分 | 裁决 | D34 结论 |
|---|---|---|
| Part A · A.1–A.8 与编码向量 | not ready | 发现 1 阻塞签署。一个合法 `Insert` 在正文大小规则与负向编码向量下得到相反结果。 |
| Part B · B.1–B.6 与 §F 夹具表 | ready for owner sign-off under the D34 exit bar | **PASS / no blocker**。75 行夹具的 Expected 均与规则推导一致。 |

### 1. BLOCKER — Part A，§F 编码向量把 1 MiB 上限写在了完整帧上

G9 和 A.7 阶段 3 将上限施于 **body**，允许恰好 1 MiB。A.3 规定完整帧另有 4 字节长度前缀和 64 字节签名。§F 的负向向量却写成完整 rules-1 **frame** 超过 1 MiB 就返回 `Malformed{size}`。[G9](../../docs/work/1b-b5.md:55) · [A.3 帧定义](../../docs/work/1b-b5.md:117) · [A.7 阶段 3](../../docs/work/1b-b5.md:218) · [§F 负向向量](../../docs/work/1b-b5.md:647)

**THE TEST：通过。** 先交付 `g1`、`c0`，再交付一个沿用 `t0` 全部字段、仅将正文改成 1,048,331 个 ASCII `a` 并由 `D1` 重新签名的 `Insert`。我重建并验签得到：

| body 固定开销 | body 长度 | 完整帧长度 | `OpId` |
|---:|---:|---:|---|
| 245 | 1,048,576 | 1,048,644 | `b7e5fee17dfd83aaeac8ae670a40498e0fb25abf0c68eb090e856e7ff33820ad` |

按阶段 3，该操作入账。按 §F 的整帧阈值，它在阶段 3 被拒绝且不留记录。此时再交付一个以它为唯一父节点、其余字段合法的编辑，前者入账，后者 `parked`。两边收到相同的完整帧，均支持 rules 1，文档也远低于副本容量上限。

**最小修复：** 将第 647 行的判据明确为 `body_len > 1_048_576`，并配对固定两个结果：合法正文恰好 1,048,576 字节时入账，多一字节时 `Malformed{size}`。这落实已经决定的 G9。

### 2. SHOULD_FIX — Part A，A.7 未明确跨文档的 `DependsOnHeld` 是否暂停整个目标文档

阶段 7 可以让一个操作因其他文档的依赖而 `held`。后文又规定，一旦某文档进入 hold，该文档后续通过阶段 7–10 的操作也要 `held`。正文没有明说哪个阶段的 `held` 会设置这个文档级状态。[阶段 7、12](../../docs/work/1b-b5.md:222) · [文档级 hold](../../docs/work/1b-b5.md:248) · [内核容量计数](../../crates/deve-crdt/src/text/egwalker/store.rs:423)

**THE TEST：未通过。** 用规范允许的缩小容量测试，把首个非法总数设为 3。文档 X 已插入两个字符，再插入一个得到 `CapacityExceeded`。文档 Y 的编辑 `y` 通过 `auth_deps` 引用该操作，因此得到 `DependsOnHeld`。随后向空文档 Y 交付一个与 `y` 无依赖关系、只插入一个字符的合法编辑 `z`。若只有阶段 12 设置文档级 hold，`z` 入账；若任一 `held` 都设置它，`z` 也被扣留。分歧以 X 已触及容量上限为前提，故不阻塞 D34。

**最小修复：** 在 A.7 明定只有本文件的阶段 12 `CapacityExceeded` 才设置该文档的 hold。阶段 7 `DependsOnHeld` 只影响当前操作及其依赖者。用上述两文档历史固定 `z` 的结果。

### 核验结果与范围

- **基线。** 核对了提交 `2d6a9ca4d6aeaaa4b49e05f517b034252efb2cc2`。清单中的 19 份仓库文件均与该提交的 Git blob 逐字节相同，4 份依赖源码同时匹配清单 SHA-256 和本机对应版本的 Cargo 源码。全程只读。
- **Part A。** 按 A.5 的四条规则独立计算了论文作者发布的 12 个 Ed25519 向量，按从零编号仅第 3 项通过。核对了固定版本 dalek 的公钥重压缩、小阶点检查、`S < ℓ` 及重算 `R` 后的字节比较。另对一个同时含已记录拒绝、未记录拒绝和依赖者的六项交付场景检查了全部 720 种顺序。[RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.7) · [dalek 2.2.0 验签源码](https://docs.rs/ed25519-dalek/2.2.0/src/ed25519_dalek/verifying.rs.html#357-378) · [dalek 标量检查](https://raw.githubusercontent.com/dalek-cryptography/curve25519-dalek/ed25519-2.2.0/ed25519-dalek/src/signature.rs) · [作者的固定向量](https://raw.githubusercontent.com/novifinancial/ed25519-speccheck/65519336fda78a3d016e947df6d82848aca0c9da/cases.json)
- **Part B。** 独立重建了 75 个夹具正文和签名，得到 75 个不同的 `OpId`。在仅支持 rules 1、容量充足时，36 项入账，其余各项均得到表列结果，包括 `rvL` 的 `InvalidRevert`、`w` 的能力拒绝，以及静态拒绝的依赖者停车。G-1 请求为 141 字节，摘要为 `8d736e5c2b8427d0c2ea88baeca5aaaf32cbeb3e4999b1071a9724824a38199d`。`g4` 正文为 269 字节，`OpId` 为 `aa826e2d083ace13c620ff6cafbed8d524a0e3980d54c42068b57e21b0880f03`。两份签名在各自的域验证通过，交换域后均失败。[§F 夹具表](../../docs/work/1b-b5.md:449) · [G-1 固定输入](../../docs/work/1b-b5.md:598)
- **未覆盖。** 本次是规格审查，未运行后续 Rust `deve-ledger` 的 P1–P3，也未穷举任意 DAG。Part B 的结论覆盖请求编码与摘要、分支、锚点和授权规则；主机审批、`server` 派生、显示、采纳及 Phase 5 同步依题意排除。
