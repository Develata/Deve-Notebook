# B3 U1 (undo in ReferenceText) — GPT-6.2 review (2026-11-23)

- **Scope:** `git diff a2cd0efe8..dd91dec50 -- crates/` on `work/1b-b3-integration`. That is U1 plus fixture E20.
- **Run:** `codex exec -m gpt-6.2-astra`, `model_reasoning_effort=xhigh`, `-s read-only`, `--search`, exit 0.
- **Verdict:** PASS, no blocker. There are 3 should-fix items, all of them missing tests, and 1 wording item in a proof comment.
- **Independent check by the reviewer:** a separate in-memory model checked 39 positive text fixtures, 64 causal-delivery end states and 78 checkpoints. All matched.
- **Claude:** all three should-fix items are added as shared fixtures, so U2 must pass them too:
  - E21, a hidden right origin orders concurrent siblings;
  - two `auth_deps`-only control-op error fixtures;
  - a batch `Revert` with a valid head and an invalid tail.

  `ReferenceText` passes all of them. The proof-wording item stays open for the U2/U1 docs pass.

## Review, verbatim

**PASS / no blocker。** 在 `work/1b-b3-integration` 的 `a2cd0efe8..dd91dec50 -- crates/` 中，我没有找到 `ReferenceText` 违反 rules v1 的执行历史，也没有找到 1a 行为回归或错误的 fixture 期望值。证据包中的补丁、三个 Rust 文件和四份规范均与指定 Git 对象逐字节一致。

作为 U2 的 oracle，最值得补的是一个**隐藏右原点改变并发兄弟顺序**的共享 fixture。我构造了一个错误实现，它能通过现有全部手算 fixture，却会在七个事件后删除错误的字符。

## 审查发现

**SHOULD_FIX 1 · 随机测试缺少对 undo 后合并顺序的独立判定。** `spec_undo_output` 从 `ReferenceText` 重放得到删除父版本的字符顺序，最终只独立比较可见 `CharId` 的集合。其余交付顺序与同一实现比较。一个在所有交付顺序下都排错的实现可以满足这些断言。E20 覆盖了左原点**已有**隐藏右孩子的分支。下面的历史区分了左原点**没有**右孩子时，是否仍记录正确的隐藏右原点。[随机测试取删除目标](crates/deve-crdt/tests/text_reference.rs:1595) · [可见集合断言](crates/deve-crdt/tests/text_reference.rs:1631) · [E20](crates/deve-crdt/tests/common/undo_fixtures.rs:664)

| ID | 操作 | `text_parents` |
|---|---|---|
| 1、2 | 从空文档分别插入 `a`、`b`，两个 intent 不同 | 各为 `∅` |
| 3 | Undo 插入 `b` 的 intent | `{2}` |
| 6 | 在位置 1 插入 `x` | `{1}` |
| 5 | 在位置 1 插入 `y` | `{1,3}` |
| 7 | `Revert([3])` | `{5,6}` |
| 8 | 从位置 1 删除一个字符 | `{7}` |

手推时，`x` 和 `y` 都是 `a` 的右孩子。`x` 的右原点是 `end`，`y` 的右原点是隐藏的 `b`。按右原点逆序，`x` 排在 `y` 前，事件 7 后是 **`axyb`**，事件 8 删除 `(6,0)`，留下 **`ayb`**。若仅在创建右孩子时跳过被 Undo 的右原点，两个排序键都会变成 `end`，再按 `5 < 6` 排序，结果依次是 `ayxb`、`axb`。当前 Rust 代码手推得到正确结果。我也在独立内存模型中检查了这段历史的全部 9 种因果交付顺序。**最小修复**是加入这个共享 fixture，固定事件 7 和 8 的有序 `VisibleChar`。[右原点和分支选择](crates/deve-crdt/src/text/reference.rs:622) · [右兄弟排序](crates/deve-crdt/src/text/reference.rs:452)

**SHOULD_FIX 2 · 控制操作缺少 `auth_deps` 与 `text_parents` 分离的反例。** 共享 undo fixture 和随机控制事件都将 `auth_deps` 固定为空。已有非空依赖测试覆盖普通编辑。若实现只在 Undo/Revert 路径误用 ledger 因果过去，它会把旁支操作当作合法目标。两个最小探针如下，当前实现均已按代码手推。[共享事件构造器](crates/deve-crdt/tests/common/undo_fixtures.rs:109) · [随机事件构造器](crates/deve-crdt/tests/text_reference.rs:1461) · [两种 past 的规范](docs/work/1b-undo.md:54)

- 已应用 `1=Insert(x,K)`。`2=Undo(K)` 取 `text_parents=∅`、`auth_deps={1}`，应返回 `EmptyUndo(2)`，`x` 仍可见。
- 已应用 `1` 和合法的 `2=Undo(K)`。`3=Revert([2])` 取 `text_parents={1}`、`auth_deps={2}`，应返回 `InvalidRevert(3)`，`x` 仍隐藏。

最小修复是把这两个探针接入现有 `check_rejected`，再以相同 ID、补正的 `text_parents` 重试。这样同时锁定目标范围、失败原子性和 ID 可复用性。[现有断言助手](crates/deve-crdt/tests/text_reference.rs:61)

**SHOULD_FIX 3 · 非法批量 Revert 缺少“首项合法、尾项非法”的用例。** 现有混合列表 `[1,2]` 的第一项就是 primary。保留严格排序检查、只验证第一个目标类型的实现仍能通过这些负例。具体历史为 `1=Insert(x) → 2=Undo(intent(1)) → 3=Insert(y@0) → 4=Revert([2,3])`。正确结果是 `InvalidRevert(4)`，状态仍是仅 `y` 可见。漏检会把 primary `3` 记入 Revert 边，之后查询 `control()` 可在 `reach()` 遇到 `unreachable!`。当前实现用 `.all(...)` 正确拒绝。最小修复是加这一个负例，再用同一 ID 重试 `Revert([2])`，应得到 `yx`。[现有负例](crates/deve-crdt/tests/text_reference.rs:1092) · [逐目标验证](crates/deve-crdt/src/text/reference.rs:565) · [reach 的前置条件](crates/deve-crdt/src/text/reference.rs:332)

**NICE_TO_HAVE · 固定点唯一性的文字证明缺一个归纳步骤。** 原证明要求取一个因果极大事件 `e`，再取它的最后一个字符。在 `Insert(x) → Undo(x)` 中，唯一极大事件是 Undo，没有最后一个字符。这个表述继承自 1a，末尾为 Delete 时已有同样问题；本次新增注释继续引用了它。最小修复是先剥去极大的非插入事件，它们不改变已建树，再对剩余插入字符作归纳。同时明确，树序由插入及其**已经解析的 origins** 决定，解析后续位置时仍须使用父版本的 undo-aware 可见性。这个缺口影响证明表述，未发现相应执行错误。[归纳步骤](crates/deve-crdt/src/text/reference.rs:44) · [新增注释](crates/deve-crdt/src/text/reference.rs:101)

## 语义与 fixture 核验

- **有效性、覆盖与 U9。** 降序闭包大小是合法的逆拓扑序。对每条已接受的 `r → target c`，V1 保证 `c ∈ past(r)`。闭包具传递性，且新 ID `r` 不在任何已接受祖先的闭包中，故 `closure(c) ⊊ closure(r)`。有限性给出严格的大小差，同大小时按 ID 打破平局不影响依赖。`covered` 同时检查 primary 类型和完整 `(author,intent)`。`reach` 对所有目标取传递并集，`control()` 保留已取消的控制操作并给出空集。手推 E18，`s=Revert([u,r])` 有效，`r` 和 `u` 都被 `s` 直接取消，所以 `x` 可见，三个 `effective_on` 依次为 `∅、∅、{i}`。[覆盖](crates/deve-crdt/src/text/reference.rs:300) · [有效性计算](crates/deve-crdt/src/text/reference.rs:346) · [U9 输出](crates/deve-crdt/src/text/reference.rs:751) · [E18](crates/deve-crdt/tests/common/undo_fixtures.rs:396)
- **删除目标与并发删除。** 手推 `abc → aXbc → Undo(X) → Delete(0,2) → Revert(Undo(X))`，删除在父版本锁定原插入的 `a、b`，恢复后为 `Xc`。手推 E1，两个并发 Delete 各自锁定原来的 `(1,1)`；只撤销第一个时仍为 `a`，两个都撤销后为 `ab`，`b` 的 ID 和作者均保持。两组期望正确。[删除目标固定处](crates/deve-crdt/src/text/reference.rs:527) · [跨隐藏字符的删除测试](crates/deve-crdt/tests/text_reference.rs:1178) · [E1](crates/deve-crdt/tests/common/undo_fixtures.rs:455)
- **插入位置与 E20。** 手推 `x → Undo(x) → Insert(y@0) → Revert`，插入 `y` 时左原点是根，隐藏的 `x` 仍是根的右孩子和遍历后继，故 `y` 成为 `x` 的左孩子，恢复后为 `yx`。Fugue 原论文 Algorithm 1 第 24–28 行确认后继遍历计入 tombstone；FugueMax §5.3 确认右兄弟按右原点逆序。把被 Undo 的插入也计入遍历，依据是本项目 r5 §3.2。[E20 的期望](crates/deve-crdt/tests/common/undo_fixtures.rs:672) · [r5 §3.2](docs/work/1b-undo.md:122) · [Weidner、Kleppmann 原论文](https://arxiv.org/pdf/2305.00583v3)
- **V1、错误优先级与原子性。** `prepare(&self)` 先查重复 ID，再按升序找最小缺失父节点，最后检查操作形状。Revert 必须非空、严格递增、每个目标都在文本过去且属于控制操作；严格递增也符合 §10 的编码约束。手推“重复 ID＋缺父＋空覆盖”返回 `DuplicateEvent`，“新 ID＋缺父 50、60＋逆序 targets”返回 `MissingParent(50)`。所有 `ReplayError` 返回点都在第一次修改 `self` 之前。[验证入口](crates/deve-crdt/src/text/reference.rs:484) · [首次写入](crates/deve-crdt/src/text/reference.rs:689) · [编码约束](docs/work/1b-undo.md:394)
- **1a 回归。** 对只含 Insert/Delete 的历史，`effective` 和 `undone` 恒空，`deleted` 退化为父版本内所有 Delete 固定目标的并集，与基线相同。逐段比对后，字符偏移、位置检查、左右原点、树遍历及作者输出均保持原语义。[可见性计算](crates/deve-crdt/src/text/reference.rs:381) · [父版本遍历](crates/deve-crdt/src/text/reference.rs:589) · [1a 合同](docs/work/1a-semantics.md:21)

**验证边界。** 除上述端到端手推外，我从该提交的 Rust fixture 定义读取了 **39 个文本正例**，用独立内存模型核对其合计 **64 个因果交付终态、78 个声明的检查点**，三项 U9 输出全部吻合。发现 1 的错误变体也吻合这些既有期望。没有修改文件。沙箱中未运行 Cargo，因此编译、Clippy、Rust 测试、固定种子 proptest 及真实 Rust 变异测试均未验证。U2/U4 三方差分和 rules v2 的 E16/E17 不在本次范围。
