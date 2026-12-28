# Review of the design note

> 历史记录。现行范围与状态见 [work/adoption.md](../../work/adoption.md)。

Antigravity CLI, `gemini-helium-high`, read-only, 2026-12-22, on `DESIGN.md` at `a8d4652fc`. The first run ended without a report, because a command was denied; the same conversation then wrote it. Verbatim, with local links shortened.

结论：**不可直接按当前设计进入 Phase B（发现 6 个 BLOCKER、7 个 SHOULD_FIX、2 个 NICE_TO_HAVE、1 个 NEEDS_VERIFICATION）。** 问题集中在：部分性质形式化有反例或未定义（P4、P5、P6、P7）、复用可见性与 B5 §B.3 不一致、候选 C3a/C3b/C4 存在致命欠定或反例、§7 的剪枝与边界漏掉关键失败、§8 若干默认项预先偏向特定候选。

### BLOCKER

1. **P6 的三分状态与 dispute 检测器未定义/漏掉 C2、C3**
   - 位置：`DESIGN.md#L51`、`#L57#L57`。
   - 机制：`adopted` / `declined` / `pending` 从未定义（如被 `R` 引入闭包但被 `d` 拒绝的 `x1`、无 `R` 前缀下的 `d`、被 `Revert(d)` 恢复的 `x1` 各属哪类）。若把所有未显式标为 pending 的 op 归为已处理，则后半句“if pending…”空真。dispute 检测器写为 “decline concurrent with `R` whose targets meet `closure(F(R))`”：C2 的 decline 是普通 `Delete`/`Insert`/`Move`（无 `closure` 目标集合），C3 甚至没有 decline op，两者都无法触发该检测器；且检测器忽略非文本并发冲突（`Insert`/`Move`）。
   - 影响：各候选可自定义状态划分来“通过”P6，C2/C3 在对立选择场景（§8 Q3）可无告警通过。
   - 最小修复：在 §3 显式定义 `(op, V) → {adopted, declined(by), pending}` 的互斥全函数（含 `d` 无 `R`、`Revert(d)`、agent 撤回），并按候选定义 dispute 检测器覆盖 C2 的 `Delete/Insert/Move` 冲突及 C3 的并发拷贝冲突。

2. **P7 的 interference 检测器对并发控制操作与操作链无定义，且默认搜索使前半句永真**
   - 位置：`DESIGN.md#L52`、`#L58-L60#L58-L60`、`#L120#L120`。
   - 机制：S2 §2.2 只定义 `Delete`/`Insert`/`Replace` 的 run/gap 规则，未定义 `Undo`/`Revert` 和树 `Move`。反例：基线 `ab`，`z` 采纳 pos 2 插入的 `11`（`ab11`）；`MAIN` 并发 `c1 = Insert(0, "XXXX")` → `c2 = Delete(5, 1)`（删掉左邻 `b`）。在 `past(z)`（`ab`）上单独判定 `c2` 会得到 `OutOfRange`，detector 无定义/漏报，但 `b` 已消失破坏邻接。此外，§7 主搜索层把副本全部集合放入依赖，使 `K = past(z)`，P7 前半句恒真。
   - 影响：P7 既会误判也会漏检并发 `MAIN` 撤销、树移动和链式编辑；主搜索层无法检验 `reviewed MAIN heads` 缺失。
   - 最小修复：detector 改为按 ID 集合比较 `past(z) ∪ C`（或显式支持 `Undo`/`Revert`/树 `Move` 与链式 `C` 逐op前推）；明确标注主搜索层不测 P7 前半句，并在 `n ≥ 4` 的最小 `auth_deps` 运行上补齐 `spike 4`（含 `dogr` 和并发 `Undo`）。

3. **P5 在“两个并发 decline 分别恢复”下产生空 approver 集合**
   - 位置：`DESIGN.md#L50`。
   - 机制：历史（即 §6 场景 6）——`P` 和 `Q` 并发签 `d1`、`d2` 拒绝 `x1`；`R` 采纳含 `d1, d2` 的 `x1`（`x1 ∉ shown(R)`）。随后 `P` 在已知 `d1, d2` 时签 `rv1 = Revert(d1)`，`shown(rv1)` 中 `x1` 仍被 `d2` 隐藏；`Q` 并发签 `rv2 = Revert(d2)`，`shown(rv2)` 中 `x1` 仍被 `d1` 隐藏。合并后 `V` 中 `x1` 可见，但对每个 `z ∈ {R, rv1, rv2}` 都有 `x1 ∉ shown(z)`，approver 集合为空。同样，“proposal 删基线字符 `b`、此前 `b` 已被人删除且后被人撤销”也导致 `b ∉ MAIN(past(R))` 且不在 `shown(R)`，approver 集合为空。
   - 影响：合法并发恢复会被 P5 误判失败。
   - 最小修复：approver 改为“解除该效果所依赖的最后一个阻塞（或在 `past(z) ∪ {z}` 中使对应 op 的 `undone/hidden` 位发生翻转）且持有 `ADOPT` 的 `z`”，而非仅看单 op 的 `shown(z) \ MAIN(past(z))`。

4. **复用可见性未对齐 B5 §B.3，且遗漏治理操作排除与跨分支采用链**
   - 位置：`DESIGN.md#L23` vs `1b-b5.md#L314-L334`。
   - 机制：(a) 未定义 `view(V, b)`，也未限定 `vis_V` 仅适用于文本/树操作；字面上 `MAIN` 分支上的 `R`、`Grant`、`Revocation` 都满足 `branch(p) = MAIN`，违反 B5 §B.3“governance ops have no branch view”及 `model.py:34`。(b) 未说明 `closure(F(R))` 用 `replay_past` 还是 `past`（两者在跨分支依赖下结果不同）：若 `q` 在 `B2` 经 `R0` 采纳至 `MAIN`，`x1` 在 `B` 以 `q` 为父、`auth_deps={R0}`，若 `closure` 只走 `replay_past` 则漏掉 `R0`；若未要求 `R` 在 `MAIN` 且 `p ∈ V`，也与 B5 定理前提不符。(c) P1(a) 漏掉了 B5 §B.3 定理 (ii)：每个可见文本操作的创建移动须在 `view(V, b)`（整个视图）内（r2 item 12）。
   - 影响：模型可能接受 B5 拒绝的历史，或在 P1(a) 上漏检 `UnknownDocument` 违例。
   - 最小修复：显式抄录 B5 §B.3 的 `p ∈ V`、仅文本/树操作、`closure` 使用 `past`（加 `src(R)=branch(p)` 过滤）、以及 `R` 必须在 `MAIN`；在 P1(a) 补上创建移动子句并明确“各 DAG 限制后的闭包”。

5. **C3a/C3b 严重欠定，且 “C3 keeps node identity” 掩盖了与 V4 的硬冲突**
   - 位置：`DESIGN.md#L75-L76`、`#L87#L87` vs `1b-undo.md#L206`。
   - 机制：设计稿未规定：(i) 拷贝/延迟恢复的 `MAIN` 插入选哪个 `pos`/`parents`（若在 `ab32` 上恢复 `11`，放 pos 2 得 `ab1132` 而非 `ab3112`；放 `parents={t0}` 则退化为 r1 的 ID 竞态）；(ii) 拷贝 `Delete` 是复用源 `CharId` 还是在 `MAIN` 重新解释位置；(iii) C3a 跨意图撤销对并发拷贝 `c_Q ∥ u` 是否生效；(iv) C3b “copies of one source character count as one character” 的排序位置、删除叠加规则、归属合并规则。更关键的是，Op v1 V4 规定创建移动的 `NodeId = OpId`（body 的 SHA-256），`MAIN` 拷贝体的 body 不同，其 `OpId` 不可能等于源 `NodeId`；§5 轻描淡写为“places the source's `NodeId`”，隐藏了 V4 与 `DocId` 唯一性的根本变更。
   - 影响：不同实现者会写出语义完全不同的 C3a/C3b，比较结果不可复现且低估 C3 的格式代价。
   - 最小修复：逐项补齐 C3a/C3b 的位置、删除目标、并发拷贝撤销与 C3b 合并语义（否则标为“需先补规格”），并在表“New in the format”中明列 V4 破坏。

6. **§7 的“独立步骤固定顺序”与“仅检查含最新 op 的版本”剪枝不健全**
   - 位置：`DESIGN.md#L119`。
   - 机制：(a) 未证明哪些步骤独立。同副本命令互相影响；跨副本命令若按枚举顺序分配 ID，固定顺序就丢掉反转的 ID/Lamport 序（漏检 `ab1123`/`ab2311` 和 r2 item 9）；若剪枝两个投递的顺序，就预设了 P1(b)，**无法发现依赖到达顺序的 bug**。(b) “仅检查含最新 op 的版本”在纯 sync 步（不新建 op，如 r2 item 5 前缀 `x1,x2,d` 无 `R2`）和双版本性质（P1(c)、P4、P7）下会漏查未被 `(S₁, S₂)` 覆盖的子版本或同步前缀。
   - 影响：穷举搜索可能放过本应在界内找到的反例，却仍声称 “proof within the bounds”。
   - 最小修复：明确列出允许固定顺序的等价类（仅限无状态/顺序无关前提以外的对称性），保证 ID 序独立于步骤序，sync 步仍触发检查，并把 P1(b) 的到达顺序变体排除在投递剪枝外。

### SHOULD_FIX

1. **C4 存在具体反例，且对外部签名者不可行**
   - 位置：`DESIGN.md#L77-L80`、`#L86#L86`。
   - 具体反例：
     - *外部签名者/未拆分*：`A` 自己签 `Insert(2, "1122")`（单 intent `a1`），C4 的 `Undo(A, a1)` 只能得 `ab`，`ab22` 不可达（重现 `review-adoption.md#L13` B1）；Host 无法替外部签名者拆分已签名 op。
     - *权限绕过*：`D` 只有 `MAIN` 上 `UNDO_ANY`（无 `ADOPT`，`DESIGN.md#L11`）。C4 的 decline 是 v1 `Undo`，与普通 `Undo` 无字节区分；`D` 在 `MAIN` 上对 `u1` 签 `Revert([u1])` 即可无 `ADOPT` 将被拒文本放上 `MAIN`（违背 P8(b) 与 `review-adoption.md#L49` S1）。
     - *误撤销*：`Q` 在 `MAIN` 上签 `Undo(A, a1)`（撤销 agent），`Merge in full`（“Revert every live decline”）无法区分 decline 与普通 `Undo`，会把 `Q` 的撤销错误还原。
   - 修复：在 C4 描述中明示上述三项固有风险，并作为 §6 必测用例；若要求 `Revert` 拒绝 op 须持 `ADOPT`，需明确标注 C4 也必须区分 decline 与普通 `Undo`（不再是纯 v1 `Undo`）。

2. **P4 误拒 `base` 删除，且漏检 C4 多意图未全撤及未见于 `MAIN(K)` 的被拒部分**
   - 位置：`DESIGN.md#L49`。
   - 机制：“visible iff no effective op with the person's role hides it” 排除了 `role=base` 的合法删除，导致误报；“an agent label visible on `MAIN(K)` shows again only through an op with `U` in its past” 漏掉了 `K` 时被 decline 隐藏的 `x1`（在 C4 中若 `U` 只撤 `a2`，并发 `Revert(d)` 无需 `U` 在 past 就能把 `x1` 带回）；且 `U` 为集合时未区分 `U ⊆ past(o)` 与 `U ∩ past(o) ≠ ∅`。若 `K` 无可见 agent 标签，P4 空真。
   - 修复：允许 `base` 或 `person` 角色的有效删除；覆盖 `K` 中所有 agent 标签（含 declined），明确 `U ⊆ past(o)`，并断言 `K` 有 agent 标签时 `U` 非空有效。

3. **P3 `(delete)` 缺少 `m ∈ past(z)` 例外，`(move)` 漏掉 `review` 角色与环跳过**
   - 位置：`DESIGN.md#L48`。
   - 机制：(a) `(delete)` 说“no label `m` deleted is visible”，缺少 `(insert)`/`(move)` 都有的 `m ∈ past(z)` 豁免，合法的后续重采纳会误触失败。(b) `(move)` 仅说 “proposal move”，而 r2 item 9 的补偿移动 `n→P` 角色是 `review` 而非 `agent`；若提案移动导致 `m` 被环检测跳过，`m` 节点未被 proposal move 直接放置，也会漏报。
   - 修复：补上 `(delete)` 的 `m ∈ past(z)` 豁免，`(move)` 改为“只要 `m` 未生效且目标节点位置改变（含被 `review`/`control` 覆盖或因环跳过），批准该效果的 `z` 须含 `m ∈ past(z)`”。

4. **P8(a) 引用了不存在的“每个命令所需能力表”**
   - 位置：`DESIGN.md#L11`、`#L49#L49`。
   - 机制：§1 只有固定角色表，无“每候选 × 每命令 × 分支”的能力矩阵（如 C1 decline 要不要 `UNDO_ANY`、C2 restore 自撤是否只要 `UNDO_OWN`、r2 item 13 中采纳异作者 `Undo` 是否要 `MAIN` 的 `UNDO_ANY`）。
   - 修复：补一张 `candidate × command × scope → minimal caps` 表作为 P8(a) 的测试真值。

5. **§7 搜索界无法触达 §4 和 `review-adoption.md` 列出的多项失败**
   - 位置：`DESIGN.md#L105-L123`。
   - 具体不可达案例（除已声明的 Q4/长编辑外）：
     1. `review-adoption.md` S4 的跨分支 `auth_deps` 泄漏与 `B2` 重复改写（搜索只有单提案分支）；
     2. `review-adoption.md` S5 的树“拒目录 `K` 保文档 `D`”（树搜索只有 `P, Q, R, n`，无新建目录+子文档）；
     3. `review-adoption.md` S1 / r2 item 13 的权限绕过（`P, Q` 恒拥全权，`D` 只跑 undo agent）；
     4. 默认层 `n ≤ 3` 甚至无法到达 `spike 4`（需 5 步）和 `r2 item 8`（需 4 步）。
   - 修复：在“Not covered”中如实补列 (1)–(4)，标明哪些仅由 §6 场景覆盖；并将 `Q`/`D` 能否与 `A` 失同步（同在 Replica 1）写清。

6. **§8 默认项存在偏向性（Q1、Q2、Q5、Q6）**
   - 位置：`DESIGN.md#L129-L134`。
   - 机制：
     - **Q1**：“forced the rewrite” 未定义，可能放过 C1/C4 的重提重复却惩罚 r1/C2；
     - **Q2**：`b5-r2-codex-review.md#L62` 明载段首 `ab3112` 待 owner 裁定，默认为 “not a failure” 预先偏向复用方案（C1/C2/C4）；
     - **Q5**：按“段落数相等才拆”的规则隐藏了段内部分采纳，且假设 host 可替 S2 §2.2 拆分（违背外部签名者现实）；
     - **Q6**：`1b-undo.md#L43` 与 `adoption.md#L19` 都将一次 agent 事务视为单个 `intent` / 一次撤销，把 C4 称作“just reading”弱化了与目标的偏离。
   - 修复：Q1 无条件记录全部 P2 违例并附原因列；Q2 标为“待裁定/不计入总分”；Q5 增加“不等段数”与“段内”子用例；Q6 显式标为对 `adoption.md` 第 5 步单动作撤销约束的偏离。

7. **§1 角色表使场景 9 自相矛盾且 `MAIN(V)` 缺 `CharId`/`author`/`name`**
   - 位置：`DESIGN.md#L11`、`#L38#L38`、`#L94#L94`。
   - 机制：`A` 在 `MAIN` 无权限且在提案无 `UNDO_ANY`，只能撤销自己先前被采纳的 `MAIN` op，无法覆盖 `review-adoption.md` S4 所忧的“任意作用在 `MAIN` 正文的控制 op”；`MAIN(V)` 写作 `(character, value)` 和 “tree's placements”，遗漏了 `1a-semantics.md#L58` 的 `author` 与树 `(NodeId, parent, name)`。
   - 修复：明确场景 9 如何构造 `A` 的控制 op（或单独为该场景赋权），并把 `MAIN(V)` 统一为 `(CharId, value, author)` + `(NodeId, parent, name)`。

### NICE_TO_HAVE

1. **§1 显式声明 `past(o)` 是否含 `o`、`S₁/S₂` 是否只含 `admitted`**：`DESIGN.md#L13` 用 `past(z) ∪ {z}`（不含 `z`），而 `model.py` 的 `lp(id)` 含 `id`，易写反。
2. **P1(c) 与 §4 r1 的 ID 顺序对照**：`DESIGN.md#L46`、`#L63#L63` 中，P1(c) 不区分 `CharId` 与 ghost label，也未覆盖树收敛及 `undone()`/`control()` 一致性；且 r1 的 `ab1123`/`ab2311` 在 §4 未对应到任何 P 性质。

### NEEDS_VERIFICATION

1. **无 visited 集合下的 4× estimate cap 与 C1/C2/C4 性能**：`DESIGN.md#L107-L121` 称估计来自 “a small script” 但未附脚本或运行结果，无 visited 集可能因重复排列在到达目标 `n` 前触发 panic。需在 Phase B 落盘并实测。

**未覆盖：** 因沙箱限制未读取 `bd9c99359` 与 `ffba41f8a` 的原始 commit 内容，仅核对了仓库内评审记录与现行文档；未执行任何脚本，也未评估字节编码与 Rust 实现细节。
