# B5 Op v1 encoding spec r9 — GPT-6.2 delta review (2026-11-24)

- **Scope:** the r8→r9 diff of `docs/work/1b-b5.md` (`2d6a9ca4d..c3c3a7aca`), with the full r9 text, under D34's exit bar.
- **Run:** `gpt-6.2-astra`, effort `high`, read-only, exit 0, 178 s.
- **Verdict:** Part A is ready for owner sign-off under the D34 exit bar, with no blocker.
  - **The size boundary.** The reviewer rebuilt and verified both inputs. A body of exactly 1,048,576 bytes is admitted; one more byte gives `Malformed{size}`.
  - **The two-document hold.** It was worked against the kernel's `has_room`, and Y is not held.
- **Should-fix (wording):** dependents are re-run by stage 7's order, and stage 7–10 results are kept inside a held document. **Nice-to-have:** "rules-1 body" in the limits note, a neutral group for the size pair, and a link to this record. All of them are applied after the review.

## Review, verbatim

**Part A：ready for owner sign-off under the D34 exit bar**  
**PASS / no blocker。** r8 的正文尺寸阻塞项已关闭。r9 明确了跨文档 hold 的范围。以下发现均不阻塞签署。Part B 的规则和夹具表没有变化，本次不另作裁决。

核对基线为 `c3c3a7aca2dfe6a9a4dfacee96b3d3e06b769be5`。提供的 r9 全文和 diff 的 SHA-256 分别与 `git show`、`git diff` 的输出一致。全程只读。

### 1. 1 MiB 上限是否仍有分歧？

**已关闭。全文没有一条现行规则要求完整帧 ≤ 1 MiB。** G9、A.2 和阶段 3 均指向 rules-1 **body**。A.3 与阶段 1 用 64 位运算检查帧是否完整，完整帧有 4 字节长度前缀和 64 字节签名。阶段 2 先读版本，阶段 3 才检查正文尺寸。因此，截断帧得到 `Malformed{framing}`，完整且版本非零但不受支持的帧得到 `UnsupportedRules`。B.5 的 64 KiB 单独约束 enrolment request。[G9，第 56 行](../../docs/work/1b-b5.md:56) · [A.2，第 96 行](../../docs/work/1b-b5.md:96) · [A.3，第 117–121 行](../../docs/work/1b-b5.md:117) · [A.7，第 217–219 行](../../docs/work/1b-b5.md:217) · [B.5，第 403 行](../../docs/work/1b-b5.md:403)

我按 §F 的固定种子重建了 `g1`、`c0` 和两份替换文本的 `t0`，重新签名并验签。按 `g1 → c0 → 修改后的 t0` 交付，`t0` 的 body 除文本外占 245 字节。两份输入仅差一个 ASCII `a`，结果如下。[A.3 字段，第 104–114 行](../../docs/work/1b-b5.md:104) · [A.6 Insert，第 174 行](../../docs/work/1b-b5.md:174) · [§F 夹具，第 454–460 行](../../docs/work/1b-b5.md:454) · [§F 编码向量，第 638、647–650 行](../../docs/work/1b-b5.md:638)

| ASCII 字节数 | body 字节数 | 完整帧字节数 | 按 r9 推导的结果 |
|---:|---:|---:|---|
| 1,048,331 | 1,048,576 | 1,048,644 | `admitted` |
| 1,048,332 | 1,048,577 | 1,048,645 | 阶段 3 `Malformed{size}`，不记录 |

第一份的 `OpId` 复算为 `b7e5fee17dfd83aaeac8ae670a40498e0fb25abf0c68eb090e856e7ff33820ad`，与 r8 审查记录一致。单位换算和签名宽度也分别核对了原始来源。[r8 复算记录，第 27–35 行](../../docs/research/2026-11-24-b5-r8-codex-review.md:27) · [NIST 二进制前缀定义](https://pml.nist.gov/cuu/Units/binary.html) · [RFC 8032 §5.1.6](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.6)

### 2. 跨文档 hold 会不会扣住 Y？

**`y` 得到 `DependsOnHeld`，`z` 入账，Y 没有文档级 hold。** 将首个非法总数设为 3，预先接纳 X、Y 的创建操作和所需授权。下表按 **（文本事件数，累计插入字符数，文本父链接数）** 手算。内核分别检查三个候选总数是否严格小于 3。[A.7 阶段 7、11、12，第 223–228 行](../../docs/work/1b-b5.md:223) · [r9 双文档向量，第 249–251 行](../../docs/work/1b-b5.md:249) · [内核 `has_room`，第 423–431 行](../../crates/deve-crdt/src/text/egwalker/store.rs:423)

| 交付 | 推导 |
|---|---|
| X 插入 `ab`，无文本父 | `(1,2,0)`，入账。 |
| X 的 `x` 以该操作为父，再插入 `c` | 候选 `(2,3,1)`。阶段 11 位置合法，阶段 12 返回 `CapacityExceeded`，X 进入 hold。第三个字符未写入，X 保持 `(1,2,0)`。 |
| Y 的 `y` 在 `auth_deps` 引用 `x`，其余依赖均已接纳 | 阶段 7 返回 `DependsOnHeld`。`y` 没有到达 Y 的阶段 12，也不占用 Y 的内核计数。 |
| Y 的 `z` 与 `x`、`y` 均无依赖关系，在空文本位置 0 插入一个字符 | Y 的候选总数是 `(1,1,0)`，阶段 11、12 均通过，`z` 入账。 |

没有找到从 X 设置 Y **整份文档** hold 的其他路径。若 `y` 先到，它先 `parked`；`x` 后到并变为 held 时，fixpoint 让 `y` 从阶段 7 重跑。若 `y` 另有一个已记录拒绝的依赖，结果是 `DependsOnRejected`。这些变化只会唤醒依赖它的 parked 或 held 操作。Y 只有在自己的某个操作走到阶段 12 并得到 `CapacityExceeded` 时才会整份进入 hold。[A.7 阶段 7，第 223 行](../../docs/work/1b-b5.md:223) · [fixpoint 与优先级，第 240–249 行](../../docs/work/1b-b5.md:240) · [传播范围，第 262–266 行](../../docs/work/1b-b5.md:262)

### 3. 新增文字与审查记录是否准确？

**没有新增 BLOCKER。** 状态栏所述的 r8 裁决与原记录一致。§F 第 454–528 行确有 75 个不同名称的夹具；“全部重建且 Expected 均吻合”是 r8 审查者记录的结果。Changes 表第 852 行所指章节正确，`Encoding vectors` 确在 §F 内。第 853 行所述双文档向量也确实位于 A.7 第 250 行。[r9 状态，第 3–7 行](../../docs/work/1b-b5.md:3) · [r8 原始裁决，第 5–8 行](../../docs/research/2026-11-24-b5-r8-codex-review.md:5) · [§F，第 435 行](../../docs/work/1b-b5.md:435) · [Changes，第 846–853 行](../../docs/work/1b-b5.md:846)

| 级别 | 位置、失败机制与影响 | THE TEST | 最小修复 |
|---|---|---|---|
| **SHOULD_FIX** | **A.7 第 249、251、263 行及 Changes 第 853 行。** “holds … its dependents”省略了阶段 7 的拒绝优先级；“a failure there rejects them”又把阶段 7 的所有失败都写成拒绝。具体历史：X 的 `x` 已 held，Y 的 `y` 依赖 `x`，另一个操作同时依赖 `y` 和一个已记录拒绝的操作。阶段 7 要求后者为 `DependsOnRejected`。另向已 hold 的 X 交付一个只有缺失依赖的操作，阶段 7 要求 `parked`。逐字套用概述会写出错误状态断言。[阶段 7](../../docs/work/1b-b5.md:223) · [hold 段落](../../docs/work/1b-b5.md:249) · [Changes 第 853 行](../../docs/work/1b-b5.md:853) | **否。** 这两个反例都要求先有一次容量越界。限内历史不产生初始 hold。 | 传播处写明依赖者按阶段 7 优先级重算。第 251 行保留阶段 7–10 各自的结果，仅对通过者说明跳过阶段 11 并保持 held。 |
| **NICE_TO_HAVE** | **A.7 第 265 行、§F 第 633、650 行。** “each op is at most 1 MiB”漏了 `body`；正好 1 MiB 的成功输入又列在 `Negative` 总标题下。单看容量摘要或测试分组，容易误标上表第一份输入。[容量摘要](../../docs/work/1b-b5.md:265) · [向量分组](../../docs/work/1b-b5.md:633) | **否。** 第 650 行直接规定该完整帧入账，与 G9、阶段 3 一致；摘要和标题均未规定另一项帧检查。 | 第 265 行补成 `rules-1 body`。将第 650 行这对输入置于中性的“尺寸边界”分组。 |
| **NICE_TO_HAVE** | **状态栏第 4 行。** “a delta review confirms the fix” 所附链接只证明 r8 裁决及作者对修复的说明。在固定提交处，读者无法沿该链接核验独立 r9 裁决。本次复核确认了修复本身。[状态栏](../../docs/work/1b-b5.md:4) · [所链接记录，第 14 行](../../docs/research/2026-11-24-b5-r8-codex-review.md:14) | **否。** 影响审查结论的可追溯性，不改变任何操作状态、签名或 `OpId`。 | 归档本次结果时，让该短句链接到 r9 审查记录。 |

**覆盖边界。** 本次实际重建并验签的是尺寸边界输入；双文档历史依据规范和内核源码手算。没有重跑全部 75 个旧夹具、穷举任意 DAG，或执行签署后才实施的 `deve-ledger` P1–P3。没有修改文件。
