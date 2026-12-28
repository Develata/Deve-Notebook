# Narrow re-review of the design note

> 历史记录。现行范围与状态见 [work/adoption.md](../../work/adoption.md)。

Antigravity CLI, `gemini-helium-high`, read-only, 2026-12-22, on `DESIGN.md` at `ab270e078`. Verbatim, with local links shortened.

**结论：未通过，存在 2 个 `BLOCKER`（B2 树 `Move` 干扰检测漏报；B6 §7.1 第 5 条 P1(c) 的全序定义存在歧义）。** B1、B3、B4、B5 已关闭（附少量 `SHOULD_FIX`）；`ADOPT` 规则结论与 C3 视图闭包性质均经核查成立。

---

### 1. B1–B6 复审状态

- **B1（status 与 dispute detector）：已关闭**（附 1 个 `SHOULD_FIX`）。
  - `status(p, V)` 与 dispute detector（`DESIGN.md#L142-L168`）在 C1–C4 上均为全函数、单值。
  - `SHOULD_FIX`（`L71`、`L140`）：`1b-undo.md` §2 的 `effective` 仅定义于 control op；C2 的 decline 为 `Delete`/`Move`（primary op），且未说明若 `b` 上有多个同节点 `Move` 时 `m_P` 拒绝对哪个生效。最小修复：L140 补为 "effective (control ops) or not undone (primary ops)"；L71 写明针对 `d`'s past 中该节点被放置的 move。

- **B2（interference detector）：未关闭 — `BLOCKER`。**
  - **位置：** `DESIGN.md#L170-L175`、`L187`。
  - **反例：** `before(z)` 含 `P → ROOT`、`Q → ROOT`、`n → P`（同名 `f`）。分支 `b` 上 `A` 发 `mA: n → Q`（`ts = (1, idA)`），receipt `z` 采纳 `mA`（`shown(z)` 中 `n → Q`）。并发地在 `MAIN` 上，`Q` 发 `mQ: n → P`（同名 `f`，`ts = (2, idQ) > ts(mA)`）。取同时含 `z, mQ` 的 `V`。在 `MAIN(W)` 中，`mQ` 让 `n` 仍位于 `(P, f)`，与 `before(z)` 完全相同，故 bullet 3（L174）不触发；在 `MAIN(W ∪ Z(z))` 中 `mQ` 胜过 `mA`，`n` 位于 `P` 而非 `Q`，P7(b)（L187）判定 `n` broken。bullet 4（L175）仅写 `"targets, covers or cancels an op behind the hunk"`，而本文与 `1b-undo.md` 均未定义 `Move` 会 "target" 同 `NodeId` 的另一 `Move`。
  - **最小修复：** L175 补入 `"or moves the same NodeId as"`；或让 bullet 3 直接对比 `MAIN(W ∪ Z(z))` 的节点 entry 与 `shown(z)`。
  - **附 `NICE_TO_HAVE`（`L170`）：** `W` 确实是向下闭合的合法 version，但措辞 `"not after z"` 应写为 `"not in Z(z) or after Z(z)"`。

- **B3（approvers 为空）：已关闭**（附 1 个 `SHOULD_FIX`）。
  - 核查：P5 的非空性严格成立。在 C1/C2/C4 中，若 `p` acts at `V`，则存在按 `past` 极小的 receipt `R ∈ V` 含 `p ∈ adopted(R)`，它必 newly adopt（从而 release）`p`；在 C3 中，任一未 undone 的 copy `c ∈ V` 均 release `p` 且 `p` acts at `past⁺(c)`（由 L94，`c` 不会被 `past(c)` 中的 `Undo` 覆盖）。
  - `SHOULD_FIX`（`L161`、`L163`）：若 `R0` 先采纳 acting 的 `x`，`R1` 再采纳 `d_P, d_Q`，随后 `P, Q` 并发在 `MAIN` 上 `Revert` 各自 decline（`r_P, r_Q`），则 L161 返回 `{signer(R0)}`（非 `{P, Q}` joint），且 L163 dispute detector 不触发，尽管 `M(x, V) = {r_P, r_Q}` 全 refuse `x`。最小修复：写明此行为是有意为之，或仅在最近一次 `declined` 之后的 releasing ops 中取值。

- **B4（views 与 admission 对齐 B5 §B.3）：已关闭**（附 1 个 `SHOULD_FIX` 证明缺口）。
  - `view(V, b)`、own-DAG parents、`UnknownDocument` 与 B5 §B.3 一致。
  - 针对 **§1.2 闭包定理证明（`L38`）**：`"or q was already visible on MAIN"` **未指明版本**。正确说法应为 `vis_{past(p)}(q, MAIN)`（由 `p` 的 admission 得出）；因 `p ∈ closure(F(R)) ⊆ past(R) ⊆ V` 且 `V` 闭合，`q` 所在的任何旧 receipt `R' ∈ past(p)` 均在 `V` 中，故由单调性得 `vis_V(q, MAIN)`。定理本身成立，最小修复即补上版本下标与单调性一句。

- **B5（C3 linked copies）：已关闭**（附 2 个 `SHOULD_FIX`）。
  - 针对 **C3 视图规则（`L92`）**：核查**闭合性成立**。无论 `b` 的 op 是在 copy 之后还是并发写入，`vis(q, b)` 在 C3 中与版本 `V` 无关（`replay_past⁺(q)` 不可变）：若 `p` 在 `b` 上，admission 已确保 `vis(q, b)`；若 `p` 在 `MAIN` 上且 `replay_past⁺(p)` 不含 `b` 的 copy，则父节点 `q` 必有 `branch(q) = MAIN` 且 `replay_past⁺(q) ⊆ replay_past⁺(p)`，故 `q ∈ view(V, b)`。
  - `SHOULD_FIX`（`L94`）：未说明 C3 的 `Undo(k)` 在 `past(u)` 中尚无 copy、仅有 `src(o)` 时是否仍判 `EmptyUndo`。最小修复：明确 V1 在 C3 下检查的对象。
  - `SHOULD_FIX`（`L95`、`L136`）：`before(z) = MAIN(past(z) ∖ Z(z))` 仅因命令原子追加（L46）才闭合；若同一 intent 跨两次命令写入且中间夹有外部 op `x`（`c₁ ∈ past(x) ⊆ past(c₂)`），`past(z) ∖ Z(z)` 不闭合。最小修复：注明 `Z(z)` 按单次命令边界定义。

- **B6（§7.1 搜索约简）：未关闭 — `BLOCKER`（第 5 条）。**
  - **`BLOCKER`（`L249`）：** `"For P1(c), compare each such version with the total order of H, and the order of H ∖ c with that of H."` 若实现将 `"the total order of H"` 读作可见序列 `MAIN(H)`，则已在 `H` 中被删除的字符不会出现，导致两个较早版本间的顺序漏检。最小修复：写明 `"the full FugueMax traversal order of H (including hidden characters)"`。
  - **`SHOULD_FIX`（`L239`、`L245`、`L247`、`L252`）：** item 3 的 FugueMax 同侧 sibling 证明对照 `1a-semantics.md` §2 成立（但严格对应 **`replay_past`-concurrent**）；在 L239 的 minimal `auth_deps` 运行下，两 op 可 `replay_past`-concurrent 却由 `auth_deps` 排序，且 item 1 `"K(c) is the past of c's first op"` 不适用。最小修复：L247/L252 改写为 `replay_past`-concurrent，并注明 minimal-`auth_deps` 运行显式记录 `K(c)`。
  - **已核查正确：** item 2 的独立命令交换论证成立（`NICE_TO_HAVE`：L246 `"replica 1 first"` 应写为按副本编号取字典序最小的独立交换代表）；item 4 覆盖所有 version 的归纳正确。

---

### 2. rev 2 新文本补充核查

- **`ADOPT` 规则与 `rules = 2`（`L77`）：** 结论正确，论证有一处小口误（`NICE_TO_HAVE`）。`t ∈ replay_past(o) ⊆ past(o)`，`o` 在 `MAIN` 上的 admission 与对 **`past(o)`**（而非未必含 `auth_deps` 的 `replay_past(o)`）应用闭包定理得出 `t ∈ view(past(o), MAIN)`，故必有 receipt `R ∈ past(o)` 且 `rules(o) = 2`。

---

### 3. 性质过弱或过强检查

- **过弱：**
  - B2 干扰检测对同 `NodeId` 并发 `Move` 恢复 `before(z)` 状态漏报（见上）。
  - **P5（`L185`）：** `NICE_TO_HAVE`——`"only through a receipt whose src is its branch"` 需补充 C3 的 linked copy（receipt 未必先到）。
  - **P8(b)（`L188`）：** `SHOULD_FIX`——C3 copy 使用新 `CharId`，若按 `CharId` 判定会漏掉 copy；应写明按 `label` 或 `src` 对应（L192 所述 `D` 撤销 agent 的 `Delete` 属有意约束，非缺陷）。
- **过强 / 歧义：**
  - **P9（`L189`）：** `SHOULD_FIX`——两处歧义：(1) `"the order they have on the proposal"` 应明确为 `view(V, b)` 的**含隐藏字符完整遍历序**（若一字符在 `b` 上被 decline/withdraw 后在 `MAIN` 恢复，可见序中它不存在）；(2) 按 L49，重提文本与人工 delete+retype 沿用原 `label`，若某 label 重复或被用户在 `MAIN` 他处重打，P9 会误报或未定义。最小修复：限定于在 `b` 上唯一出现的 label，并注明排除人工在 `MAIN` 上的重打。另注：P9 能正确捕获 C3 并发 copy `c_X, c_Y` 因 tie-break 颠倒顺序（`c_Y < c_X`）的真实问题。

---

### 未覆盖范围

未运行任何模型或脚本（无代码），未独立复算 `L98–L103` 的 C3b FugueMax 合并序，亦未核查 `estimate.py` 与 `2-p6.md`。
