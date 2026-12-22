**结论：不通过（存在 3 个 `BLOCKER`）。** 模型主体数值与结果文件一致，但格式节（`What the format gains`）在多处存在可导致双实现分歧或授权绕过的缺口；`C1ru` 的 rule 3 会拒绝普通用户撤销自己对可见文本的删除，且第 4 问低估了代价并遗漏关键取舍。建议暂缓冻结格式，先修补下列问题。

---

### 1. Findings

#### `BLOCKER` 1 — `Decline` 作用在控制 op 上时的 `reach` 漏掉传递闭包（授权绕过）
- **证据：** [judge.rs](experiments/adoption-model/src/judge.rs#L355-L365)、[rights.rs](experiments/adoption-model/src/rights.rs#L70-L95)、[README.md](docs/research/2026-12-22-adoption-model/README.md#L23)
- **反例：**
  1. `P` 在 `MAIN` 写 `x`；`A₂` 在 proposal `b` 上写 `u = Undo(P, intent(x))`（触及 `MAIN`）。
  2. `R1`（有 `ADOPT + UNDO_ANY`）采纳 `{u}`。
  3. `Q` 在 `b` 上写 `d = Decline(u)`（取消 `u`）。
  4. `R`（仅有 `ADOPT`，**无 `UNDO_ANY`**）签发 `R2` 采纳 `{u, d}`（若 `u` 已在 `R1` 中采纳，则按 `adopted(R2)` 仍会算入 `u`；若改由格式实现按 `newly_adopted` 计算，则仅看 `d`）。`judge.rs:362` 对 `Kind::Decline` 直接返回 `{u}`（不递归 `self.reach(p.op)`），`u.branch == b` 使 `outside(d) == false`，从而绕过 `UNDO_ANY`。
- **影响：** 格式节未定义 `Decline` 的 `reach`、也未明确 `edge` 遍历 `adopted(R)` 还是 `newly_adopted(R)`；若按模型实现，取消 `MAIN` 上撤销的 `Decline` 在单测 `newly_adopted` 语义下会绕过 `UNDO_ANY`。
- **最小修复：** 在格式节明确 `reach(Decline)` 对其中控制 op 递归展开（同 `Revert`），并明确 `E` 遍历 `adopted(R)` 还是 `newly_adopted(R)`。

#### `BLOCKER` 2 — 格式节 `What the format gains` 多处欠定义，双实现无法一致判决
- **证据：** [README.md](docs/research/2026-12-22-adoption-model/README.md#L20-L43)、[judge.rs](experiments/adoption-model/src/judge.rs#L369-L382)、[judge.rs](experiments/adoption-model/src/judge.rs#L765-L770)、[judge.rs](experiments/adoption-model/src/judge.rs#L897-L915)
- **缺失项（均影响有效性或重放）：**
  1. **`Decline.pieces`：** `set<{op, from, to}>` 只排重完全相等元组，未规定是否禁止重叠/相邻区间；未定义半开 `[from, to)` 与字符计数单位（Unicode scalar）；未规定 `Move`/control op 的 `(from, to)` 编码与排序规则；模型 `judge.rs:766` 既未查区间越界/非空，也未查 `op.dag == p.op.dag`（跨 DAG 的 `Decline` 在 `state()` 中仍直接取消控制 op）。
  2. **`Decline` of `Decline` / `control op`：** 未说明 `Decline` 能否作用于 `Decline`/`Undo`/`Revert`，也未明确 `README.md:34` 中 `"its level is UNDO_ANY"` 的 `its` 指向 `Decline` 还是 `Revert`。
  3. **`AdoptionReceipt`：** 未规定 `frontier` 能否为空、`closure(frontier)` 是否自反（含 `frontier` 本身）及是否过滤非 text/tree op（`DESIGN.md:27` 有过滤，`README.md:27` 未写）；未规定 `reviewed` 是否须为 `MAIN` op/反链/可空；未规定 `ADOPT` grant 是否需匹配 `source` 分支选择器。
  4. **Stage 10/11 与规则 3 的判决口径：** 未规定 `"had shown c"` 是按单 op 的 `past⁺(z)`（`closing.rs:62`）还是按命令末尾（`P8(b)`、`properties.rs:665-668`）——两者在 `merge_in_full` 的逆序测试中结果相反（`release_causes.rs:94-113`）。也未规定规则 3 是否递归计入“因规则 3 需要 `ADOPT` 的历史 op”、失败归入哪一 stage 错误及是否记账、以及 `MAIN` op 引用 proposal 父节点时 `auth_deps` 须带 receipt witness。
  5. **跨边界与 horizon：** 未明文禁止对 `AdoptionReceipt` 发 `Undo`/`Revert`；未明确 proposal 依赖另一已采纳 proposal 时的 `closure` 行为；未说明 `D30` horizon 下规则 3 的检查依据。
- **影响：** 两个独立实现会在有效性、错误码与权限上直接分叉。
- **最小修复：** 在格式规范中补齐上述每项的精确谓词与错误码。

#### `BLOCKER` 3 — Rule 3 会拒绝普通用户撤销自己对可见 `MAIN` 文本的删除
- **证据：** [closing.rs](experiments/adoption-model/src/closing.rs#L38-L64)、[README.md](docs/research/2026-12-22-adoption-model/README.md#L38-L40)、[README.md](docs/research/2026-12-22-adoption-model/README.md#L112-L114)
- **反例（并发取消后普通编辑撤销）：**
  1. `A` 在 `b` 写 `o1 = Insert(2, "12")`（intent 1）和 `o2 = Delete(2, 1)` 删 `"1"`（intent 2）。
  2. `Q` 写 `d = Decline(o1.0)` 并采纳 `{o2, d}`（`R1` 显示 `"ab2"`）。
  3. `P`（有 `ADOPT`）在 `MAIN` 写 `r = Revert(d)`（此时 `o2` 仍隐藏 `"1"`，`r` 显示 `"ab2"`）。
  4. 并发地，`D`（无 `ADOPT`）在 `MAIN` 写 `u = Undo(o2)`（此时 `d` 仍隐藏 `"1"`，`u` 显示 `"ab2"`）。
  5. 双方合并后 `MAIN` 显示 `"ab12"`，但 `R1`、`r` 均未显示过 `"1"`。
  6. 普通用户 `P`（仅有 `TEXT + UNDO_OWN`，无 `ADOPT`）删除可见的 `"1"`（`m`），再执行 `up = Undo(m)` 撤销自己的删除。
  7. 核查 `uncovered(h, up)`：条件 1（`"1"` 在 `past⁺(up)` 可见、`past(up)` 不可见）、条件 2（`o2` 在 `past⁺(up)` 被撤销且未 declined）、条件 3（`R1`、`r` 均未在 `past⁺` 显示 `"1"`）**全部为真**，`up` 被 `Unauthorized` 拒绝。
- **影响：** `closing.rs` 的判定只取决于 `past(o)`（在各副本一致、后续 receipt 不改变既有判决），但 rule 3 漏掉了“op 本身是否导致 `o2` 被撤销”的条件，把无辜的 `UNDO_OWN` 锁死，且 owner 问题 4 只提“授权需读文本”，未披露此副作用及 48/2,160/73,670 等仍未关闭的缺口。
- **最小修复：** 在 owner 问题 4 中如实补充上述代价与限制；若保留 rule 3，需评估是否仅约束撤销/恢复 proposal `Delete` 或其覆盖链上的 op，并补充对应场景测试。

---

#### `SHOULD_FIX` 1 — 搜索静默遗漏多类与推荐直接相关的历史
- **证据：** [search.rs](experiments/adoption-model/src/search.rs#L302-L358)、[findings.rs](experiments/adoption-model/src/findings.rs#L51-L85)、[tests/reductions.rs](experiments/adoption-model/tests/reductions.rs#L107-L160)
- **遗漏项：**
  1. `commands()` 的 `UndoOne`/`RedoOne` 仅枚举 agent op（`search.rs:322-327`），永远不让用户撤销自己的 `Person` 编辑，因而无法发现 `BLOCKER 3`。
  2. `Decline` 仅枚举 `t.parts()` 中的 primary op（`search.rs:343-348`），永远不生成对 `Undo`/`Revert`/`Decline` 的 `Decline`，因而无法发现 `BLOCKER 1`。
  3. 所有 4 个 `RELEASE` tier 均为 `Deps::Full`（`findings.rs:51-85`），无 `Deps::Minimal`，因此 `P7(a)` 在 release tier 空转，witness 缺陷不可见。
  4. `Q` 与 `D` 固定在 replica 0 与 `AGENT` 同机，无法出现 `Q`/`D` 看不见 `AGENT` 最新 op 的状态；仅 2 个副本且无多 proposal（`A₂` 只在 scenario 9）。
- **影响：** `C1ru` 在 release tier 呈现的“干净”边界窄于真实系统。
- **最小修复：** 补充上述场景的定向测试，并在 `README.md` 的 `Not covered` 中显式列出。

#### `SHOULD_FIX` 2 — 设计对比表原始计数缺少分母，且两处概括略微过强
- **证据：** [README.md](docs/research/2026-12-22-adoption-model/README.md#L54-L62)、[README.md](docs/research/2026-12-22-adoption-model/README.md#L70)、[README.md](docs/research/2026-12-22-adoption-model/README.md#L101)、[tests/closing_rules.rs](experiments/adoption-model/tests/closing_rules.rs#L193-L216)、[tests/default_tiers.rs](experiments/adoption-model/tests/default_tiers.rs#L91-L108)
- **问题：**
  1. 对比表直接并列 `C3` 的 `1,842,566` / `368,782` 与 `C1ru` 的 `1,400`，未标出总历史数差异（`C3` 在 default tier 的 `SPIKE_4` 为 `1,456,256`，约为 `C1ru` `38,019` 的 38 倍）；第 2 行混用 `P4(a)`（C1: 176）与 `P2`（C2: 288, C4: 176）而未注明。
  2. `"Rule 3 without its condition on deletes would stop these redos too, and nothing else"` 仅在 `SEEDS[0]`（`RESTORE_UNDER_UNDO` 与 `TWO_ADOPTIONS`）上断言（`closing_rules.rs:193-216`），未覆盖全部 6 个文本 seed 或 release tier。
  3. `"every seed at 2 commands, one at 3"` 中，除 `SEEDS[2]`/`SEEDS[5]` 外均仅测 `Deps::Full`；`v1 kernels` 在 `C3` 上只跑到 `EVERYTHING, n = 2`（非 `SPIKE_4, n = 3`）。
- **最小修复：** 表头补注总历史数与统计的性质名；按实际验证范围收窄两句全称表述。

#### `SHOULD_FIX` 3 — 遗漏两项应由 owner 决定的问题
- **证据：** [README.md](docs/research/2026-12-22-adoption-model/README.md#L42)、[README.md](docs/research/2026-12-22-adoption-model/README.md#L75)、[README.md](docs/research/2026-12-22-adoption-model/README.md#L94)
- **缺失项：** (1) 是否接受 **tree place 无对等 rule 3**（73,670 次 `P8(b)` + 432 次 `P3 move`）；(2) `D30` **undo horizon 能否越过仍含 pending/declined 的 proposal**（否则需关闭机制）。另建议将“问题 1 若选 *approval wins* 会撞上 `C3↓` 的 P9 乱序”写入选项说明。

#### `NEEDS_VERIFICATION` — `967` / `112` 增量与测试重跑未复核
- [README.md](docs/research/2026-12-22-adoption-model/README.md#L88) 的 `"967 more broken histories ... 112 more false reports"` 在当前 `results/` 中无修改前后对照文件。受只读且禁运行 `cargo`/`git`/脚本限制，无法验证 `0a76c6544` 的 diff，也无法重跑确认全部 `results/*.md` 与当前代码逐字节一致。

---

### 2. 已核查且确认正确的部分
- **数值核对：** `C1ru` 默认层 `9299 + 38019 + 39131 = 86,449`；release 层 `2896872 + 7565696 + 4607277 + 4664107 = 19,733,952`（约 19.7M）；`C1r` 文本未授权 `29,672`；对比表与 limits 中其余全部计数字面与 `results/*.md`、`false-alarms.md` 一致（`432 = 72 + 360`）；`mutants.py` 确为 61 项。
- **Receipt 字节公式：** `BranchId` 为 16 字节（`crates/deve-model/src/id.rs:33`），`213 - 9 - 32 + 25 = 197` 算术正确。
- **Rule 3 的因果纯函数性：** `closing::uncovered` 仅读取 `past(o)` 及严格更小过去上的递归 `needs(z)`，在所有副本上确定且后续无关 receipt 不能改变既有 op 的判决。
- **§8 变更公平性：** 各改动（除仅适用于 `C1ru` 的 rule 3 外）统一作用于所有适用候选，未发现专门为让 `C1ru` 通过而放宽其它候选仍受严规约束的不公变更；`default-*.md` 中 `C1: 1952`、`r1: 896`、`r2: 1648`、`C3: 864` 均反映 §8 更新后数值。
- **Owner 问题 2、3、5：** `scenarios.md` 完全支持其表述（`spike 4` 两变体六设计全过，`C3` 仅多 dispute 提示）。

### 3. 未覆盖范围
未执行 `cargo`、`git` 或任何脚本，因此未验证测试是否实际通过、`mutants.py` 是否全部被捕获、以及 `results/*.md` 是否与当前代码完全一致；未逐行审计 `src/story.rs`、`src/cases.rs` 与 `tests/agreement.rs`、`tests/judge.rs`、`tests/rights.rs`、`tests/candidates.rs`、`tests/tripwires.rs`。

