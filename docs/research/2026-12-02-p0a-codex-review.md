# P0a kernel fix: cross-model review (2026-12-02)

- **Scope:** commit `cccb93991`, branch `p0a-climb-cache`. It caches the right-child climb in `crates/deve-crdt/src/text/egwalker/walker.rs` as (W6), and adds a backward-typing differential test.
- **Reviewer:** Codex `gpt-6.2-astra` at max, read-only. Exit 0, about 16 minutes.
- **Verdict:** PASS / no blocker. (W6) holds on every reachable path, and no change to the `(CharId, value, author)` output was found.
- **Disposition:** the SHOULD_FIX and NICE_TO_HAVE items are wording and evidence corrections, applied in the follow-up commit:
  - "linear" became "no per-step climb", with `Ω(k log k)` remaining;
  - the forward-typing cost was measured by interleaved before-and-after runs (+4.2% median);
  - the scope now includes cold loads through the walker;
  - the C2 counts are corrected;
  - the emulated tree is distinguished from the true tree;
  - `seq`'s cost is stated as `O(B·(H_w+1))`;
  - `check` names (W6) and its cost.
- **Not taken:** a test that counts lookups to guard the complexity. P0's re-run (`deve-proto-bench p0`) is that guard. Reusing the first stop computation would save one map lookup per left child; it is left as is.
- **Paths:** scratch and home paths are redacted.

## Reviewer output (verbatim)

**W6 在这个提交的可达状态上成立。我没有找到会改变 `(CharId, value, author)` 序列的反例。** 性能结论需要修正：发布构建消除了沿左边逐级查找的开销，但即使只看连续在位置 0 插入单字符的算例，整段重放仍有 \(\Omega(k\log k)\) 的工作。

已核对 `p0a-climb-cache` 的 HEAD 为 `cccb9399160604f867a06bab0a78cf2827ed9e40`，工作树干净。审阅包中的 `commit.diff` 和五份源码、文档副本均与 Git 对象逐字节一致。

### 审阅发现

| 级别 | 位置与证据 | 失效机制与影响 | 最小修正 |
|---|---|---|---|
| **SHOULD_FIX** | 提交标题、[walker.rs:233](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:233)、[seq.rs:293](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/seq.rs:293)、[seq.rs:318](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/seq.rs:318) | P0 的每个单字符编辑属于不同 op，不能合成一个记录。第 \(i\) 次插入时有 \(\Theta(i)\) 条记录，固定节点容量 \(B\) 要求树高至少为 \(\log_B i-1\)。`Seq::insert` 每次都调用 `adjust` 更新到根，仅这一步累加就有 \(\Omega(k\log_B k)\)。`BTreeMap` 的查找和插入也有对数成本。实测指数 1.04 不能作为严格线性界，旧界 `O(k² log k)` 也来自代码分析。[Rust 标准库复杂度表](https://doc.rust-lang.org/std/collections/index.html#performance) | 将结论改为“消除了随左链长度增长的逐级查找，P0 测量区间内的拟合指数为 1.04”。 |
| **SHOULD_FIX** | [研究记录:84](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p0-position0-replay.md:84)、[修复前样本:630](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p0-position0-replay.json:630)、[修复后样本:630](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p0a-after-fix.json:630) | 单字符、\(k=10^5\) 时，前向三次测量从 **19.79–20.44 ms** 变为 **22.08–24.27 ms**，中位数增加 17.3%。修复后位置 0 的中位数也比前向高 18.2%。这两组三次采样不足以把差异归因于运行间噪声。 | 保留中位数与拟合指数，删去噪声归因。若要保留该归因，需要同机交错运行两个版本的独立样本。 |
| **SHOULD_FIX** | [研究记录:56](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p0-position0-replay.md:56)、[egwalker.rs:1233](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker.rs:1233)、[egwalker.rs:1280](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker.rs:1280) | 冷加载也能触发本次优化。反例是先从空库加载一条长前插链，再加载一个无父事件的并发插入。后者的父版本落在空前缀，优化版会从那里重建，重新经过整条前插链。控制操作也有独立的 walker 路径。 | 把“不受影响”限定为在完整当前版本上连续应用普通插入或删除的快路径。 |
| **SHOULD_FIX** | [研究记录:37](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p0-position0-replay.md:37)、[C2 输入与目标:730](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p0a-after-fix.json:730)、[重放计数:749](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p0a-after-fix.json:749) | C2 原始历史有 **160,700** 个事件。160,679 是从前缀 22 开始、计入新删除、尚未加上 \(k\) 次编辑的**重放数**。原表头混淆了输入规模和重放规模。 | 表头注明“C2 共 160,700 个事件，\(k=0\) 时重放 160,679 个”。 |
| **SHOULD_FIX** | [walker.rs:63](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:63)、[walker.rs:117](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:117)、[walker.rs:672](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:672) | 既有的 “Emulation” 说明把树结构等价说得过强。设基底来自一次插入 `ab`，随后在两字之间插入 `x`。完整树中 `b` 是 `a` 的右孩子，故 `x` 是 `b` 的左孩子。基底模拟中 `b` 的父为 `Opaque`，故 `x` 是 `a` 的右孩子。两者都输出 `axb`，但 `x` 的父边不同。记录内部“右孩子属于前一字符”的说法同样需要排除 base。 | 明确 W6 针对当前 walker 的模拟树。将等价性限定到间隙内的顺序与可见输出，并注明任意 base 字符的父均为 `Opaque`。 |
| **NICE_TO_HAVE** | [walker.rs:149](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:149)、[walker.rs:220](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:220)、[seq.rs:18](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/seq.rs:18) | 模块前部给 `seq` 的位置查询写了 `O(log R)`，后部和 S2 则明确指出删除后不重平衡，实际树高没有关于当前记录数的对数上界。 | 统一写为 `O(B·(H_w+1))`。 |
| **NICE_TO_HAVE** | [egwalker_structures.rs:575](~/gitclone/Deve-Notebook/crates/deve-crdt/tests/egwalker_structures.rs:575)、[walker.rs:1225](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:1225) | `most > 50` 只断言记录数。即使保留正确的缓存内容、把计算新节点停止点的代码改回逐级爬树，这个测试仍会通过，原来的性能问题也会回来。 | 用一条固定深度的并发链断言发布路径的父查询次数，或在 P0 中保留等价的操作计数。 |
| **NICE_TO_HAVE** | [walker.rs:1368](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:1368)、[walker.rs:1425](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:1425) | `Walker::check` 的说明仍写 W1–W5。新增检查从每个左孩子的父节点独立走到停止点，长度为 \(k\) 的纯左链让**一次检查**执行 \(\Theta(k^2)\) 次 `char_parent`。显式调用此检查在 release 中也有该成本。 | 将说明更新为 W1–W6，并注明深链上的检查成本。 |

### 五个问题的结论

1. **W6 的生命周期完整。** `new` 只建立空表和可选的右侧 base 记录。`insert_rec` 移动叶内记录时只更新 `keymap`。`split_before` 保留原头，尾段一律为 `Right`，`split_after` 委托给它。`remove_rec` 只由 `coalesce` 删除一对可合并记录中的后者。普通记录要求后者为右孩子，base 例外只发生在两个 base 记录之间。退进、删除和控制操作更新 `prep`、`eff` 或计数。`Clone` 复制整张表，`retained` 移交整个 walker，重建则从空表开始。拒绝时，已保留的 walker 在 `integrate` 前移回旧版本，临时重建的 walker 在验证成功前不会安装。没有发现残留、缺失或重键路径。[记录创建](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:524) · [合并条件](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:430) · [拆分与删除](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:618) · [状态更新](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:813) · [拒绝恢复](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker.rs:1261) · [保留状态](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker.rs:1310)

2. **对所有可达的 `right`，缓存结果等于逐边攀爬。** 调用时的 `Some(r)` 一定是当时的记录头，因为扫描返回 `r.key`。它可以是**原先位于左孩子记录内部、刚经 `split_after` 切出的尾段头**。这个字符自身是右孩子，故停止点就是自己。即便直接把普通记录的内部字符传给 `climb_stop`，同一推论也成立。base 字符返回自身，`char_parent` 得到 `(Opaque, Right)`，无法匹配 `L`。`None` 直接返回 `false`，不查表。[右端点选择](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:1186) · [字符父边](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:672) · [停止判定](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:1324)

3. **插入前读取 `climb_stop(R)` 正确。** 对新左孩子 \(x\)，第一步必达 \(R\)，故 `stop(x) = stop(R)`。若 \(R\) 是左孩子头，就继承已有停止点；若是切出的普通右孩子，就取 \(R\) 自己。若 \(R\) 是 base，上一步右孩子判定已返回 `false`，根本不会创建以它为父的左孩子。`insert_rec` 不改已有字符的父边。实现对新左孩子实际读取了两次同一缓存键，一次作判定，一次作登记；复用第一次的 `stop` 可省一次树查找。参考解释器独立地从 `right_children` 检查父版本中的孩子，与 Fugue 的选边规则一致。[登记逻辑](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/walker.rs:1210) · [ReferenceText::place](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/reference.rs:629) · [Fugue 算法 1 与 §5.3](https://arxiv.org/pdf/2305.00583)

4. **新测试确实命中并发深链。** 按生成器和 RNG 推导，种子 `0x901004` 的创建顺序中，作者 2 的事件 99 在位置 0 插入。此时已有其他独立分支，右端点是事件 94 的首字符，沿 **27 条左边**才到达事件 3 的首字符。优化版此时也需要 walker，另有两个变体始终禁用快路径。若把停止点错记成直接父 `R`，debug 的逐查询 oracle 或每 20 步及末步执行的 W6 检查会发现，哪怕错误停止点恰好给出相同布尔答案。能存活的还有功能性变异，例如只在 `undone_e` 为真时漏记缓存，因为生成器只发 Insert/Delete。测试比较的是完整可见三元组。[生成器与种子](~/gitclone/Deve-Notebook/crates/deve-crdt/tests/egwalker_structures.rs:563) · [RNG](~/gitclone/Deve-Notebook/crates/deve-crdt/src/testkit/mod.rs:63) · [四种变体与检查频率](~/gitclone/Deve-Notebook/crates/deve-crdt/tests/egwalker_structures.rs:28) · [可见三元组](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/reference.rs:733)

5. **空间按左孩子头数增长，未发现确定性或断言副作用。** 每个存活 walker 最多有 \(R\) 个缓存项，隐藏字符继续占用其项。单字符、\(k=10^5\) 的位置 0 算例中，Undo 窗口的额外峰值由 9,239,044 增至 12,667,396 字节，实测差 **3.27 MiB**。生产决策按键查询，测试里的 `HashSet` 只做成员判断。`debug_assert_eq!` 的 oracle 只读，开启时仍会逐边攀爬并运行原有全扫描；默认 release 关闭这两处断言。两份 JSON 所列中位数、重放数和拟合指数均已复算。旧版剖析中的 **4,610/4,673** 也能由原始采样和同 UUID 二进制的调用地址核回。[修复前堆峰值](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p0-position0-replay.json:1904) · [修复后堆峰值](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p0a-after-fix.json:1904) · [原始采样](<scratch>/p0prof/sample.txt:33) · [Rust 断言语义](https://doc.rust-lang.org/std/macro.debug_assert_eq.html)

**NEEDS_VERIFICATION** — [新增差分测试:563](~/gitclone/Deve-Notebook/crates/deve-crdt/tests/egwalker_structures.rs:563) — 本次只读审阅没有执行构建、测试、变异测试或重新计时，也未穷举全部历史。上述种子是输入推演，耗时来自已有样本。独立复验命令如下。

```sh
export CARGO_TARGET_DIR=/tmp/deve-p0a-review-target
cargo test --locked -p deve-crdt
cargo test --locked --release -p deve-crdt --test egwalker_structures backward_typing_branches_match_the_reference -- --exact
cargo run --locked --release -p deve-proto-bench -- p0 --trace-dir crates/deve-proto-bench/traces --out /tmp/deve-p0a-review.json --reps 3
```

PASS / no blocker
