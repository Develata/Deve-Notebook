> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Narrow re-review of P5-6 step 3's fixes (`42510fc2a..87ac9f808`, Claude's: `61a9b37c2` what a stale edit reads, `87dd099ec` the oracle after review, the record) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). PASS, no blocker. Claude fixed F1, F2, F4, F7 and the tests of F3, F5 and F6 in `ae749bd73`, and the statements of F3, F5, F6, F8 and F9 in the rows and the record; F2's reduction of a wide base on a refusal or an edit is stated there, not changed. F10's shared encoders and F11's acceptance run are answered in 2-p5.md's step 3 record. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

# 审查结论 — PASS / no blocker

在指定提交 `87ac9f808679f6b4fef1d4692f8717fb8af6974e` 上，**没有发现新生产代码导致错误决策、错误父集或错误签名依赖的反例。上次 Codex 审查的 B1 已修复。**

但我发现了两个新的平方级性能问题，以及若干验收和记录缺口。最重要的是，**即使 base 只有一个 ID，且文档在这个 base 之后仅发生一次编辑，新算法仍可执行 899,970,000 次 `covers_r` 查询。**

因此，我不认可 step 3 记录中除 S1 外其余问题均已解决的结论，也不能确认本候选的完整验收已经通过。

已核对分支、HEAD、三笔提交及 bundle。`diff.patch` 与指定 Git diff 逐字节一致。审查期间工作树出现了外部修改，仅涉及 `docs/work/2-p5.md` 的一行，以下结论固定在指定 HEAD。我没有修改任何文件。

下文 Rust 路径默认相对 `crates/deve-core/`，`flows.toml` 指 `docs/acceptance/flows.toml`。

---

## 一、发现

### SHOULD_FIX — F1　`Heads::parents` 新增了与 stale 距离无关的平方级开销

**位置与证据**

- `src/command/edit/mod.rs:138–169,341–346`
- `crates/deve-ledger/src/store/command_cut.rs:237–246,380–389`
- `docs/work/1b-b5.md:113–114,220–229,323–343`
- `docs/work/2-s2.md:620–648`

`met` 中每个候选都与其他候选进行 R 可达性比较。

```rust
'met: for &id in &met {
    for &head in &met {
        if head != id && cut.covers_r(head, id)? == Some(true) {
            continue 'met;
        }
    }
    heads.push(id);
}
```

当所有候选在 R 下互不可达时，查询次数恰好为 \(m(m-1)\)。

**反例**

构造一个有效的 MAIN 文档历史，授权始终有效，各操作使用不同 intent。

1. `t` 插入 `"a"`，已经覆盖创建操作和授权。
2. 构造 30,000 个操作 \(h_i\)，均以 `{t}` 为 `parents`，在位置 1 插入一个字符。
3. 从第二个开始，令 `hᵢ.auth_deps = {hᵢ₋₁}`。
4. 取 `B = {h₃₀₀₀₀}`。
5. 再加入一个操作 `v`，其 `parents` 为全部 \(h_i\)，在文档末尾插入一个字符。
6. 提交基于 B 的位置 0 插入请求。

这些 \(h_i\) 在 L 下构成链，在 R 下互不可达。B5 允许这样的依赖关系，`parents` 与 `auth_deps` 不相交，文本坐标合法，容量也没有接近 `u32::MAX`。

`v` 的 body，以及新请求需要构建的单字符 Insert body，均可控制为：

\[
213+32\times30\,000+1=960\,214
<1\,048\,576.
\]

所以 G9 不会挡住这个输入。

| 参数 | 数值 |
|---|---:|
| 显式 base 成员 | 1 |
| 当前文档 heads | 1 |
| B 之后新增操作 | 1 |
| `met` 成员 | 30,000 |
| `covers_r` 查询 | **899,970,000** |

这是由代码和有效历史推导出的精确查询次数，未实测墙钟时间。

**影响**

旧算法在这个历史上只需要线性数量的操作和依赖遍历。新算法在单写者内产生近九亿次索引查询，每次还包含 admitted 状态检查。`mod.rs:141–142` 所称成本随 base 之后的编辑量变化，缺少必要的宽度条件。

**最小修复**

为宽 `met` 增加有界的替代路径。可以从全部候选沿 R 父边做一次去重遍历，标记被其他候选覆盖的成员，避免候选两两查询。更彻底的方案是在已经进行的 B 文本物化过程中同步维护精确 R heads，但这涉及现有 ledger 接口边界。

增加固定 `|B|=1`、固定 `|C\B|=1`、逐步扩大 R 宽度的计数测试。

### SHOULD_FIX — F2　`create` 无条件归约 base，引入原本不需要的平方级工作

**位置与证据**

- `src/command/tree.rs:40–69,80–122,138–146`
- `crates/deve-ledger/src/store/command_cut.rs:392–421`
- `docs/work/2-s2.md:982`
- `docs/work/2-p5.md:773`

`create` 完成 containment 后，立即执行：

```rust
let known = maxima(self.cut, &base.base)?;
```

但成功创建的路径可能根本不需要恢复 B 的树。尤其是 `parent = ROOT` 时，`in_base` 直接返回目录类型。

**反例**

构造两个不同 L 高度的树操作集合：

- 集合 A 有 15,000 个操作，共同 parent 为 `t`。
- 集合 B 有 15,000 个操作，共同 parent 为 `x`，其中 `x.parents={t}`。
- 两组之间没有 L 可达关系，均使用合法且互异的节点。
- 历史 base 列出 A 与 B 的全部成员。随后用一个合法 Move 汇合，令 C 只有一个树 head。

现在对 ROOT 发起一个名称空闲的 `doc.create` 或 `dir.create`。

`maximal_l` 先处理较高的一组，再将较低的一组逐个与较高的一组比较。同高度提前终止对此无效。

因此，仅归约就需要：

\[
15\,000\times15\,000=\mathbf{225\,000\,000}
\]

次 L 查询。

base 的 ID 部分只占 960,000 字节，明显低于 16 MiB 请求边界。

**影响**

即使 MAIN 树常驻、创建位置无需从 B 查询，旧实现可直接完成的路径也会承受这一开销。归约还发生在授权选择之前。

**最小修复**

保留逐成员 containment。成功创建时直接使用原始 base 做必要的单节点 membership 查询。将归约延迟到确实需要恢复 B 树位置的拒绝路径，并为大宽度设置有效的算法切换条件。

### SHOULD_FIX — F3　新增性能测试没有证明记录所称的读取成本

**位置与证据**

- `src/command/edit/tests.rs:140–207`
- `src/engine.rs:301–304`
- `crates/deve-ledger/src/store/command_cut.rs:164–199,231–258`
- `crates/deve-ledger/src/store/view_replica.rs:328–374`
- `docs/work/2-p5.md:773–774,807`

第一个断言只比较 `.bodies`：

```rust
assert_eq!(reads(5, 4, false).0, reads(17, 16, false).0);
```

它没有比较 R 查询数量。F1 中恰恰可以保持读取的 `cut.op()` 数量不变，同时让 `membership` 平方增长。

第二组断言检查了加入两个冗余成员后的 membership 增量，能够捕获 N7，但没有覆盖：

- 真正宽的 L frontier。
- L 宽度很小、R 宽度很大的历史。
- `doc.create` 和 `dir.create`。
- `.scanned` 记录的实际日志解码量。

此外，`view_replica::load` 对非空 frontier 扫描目标 DAG 的整个日志，随后判断 membership 和分支可见性。这部分开销仍然存在。

**影响**

两项有限的回归测试被扩大解释成了整体成本保证。记录中“每次查询对每个成员探测一次”也不够准确，命中后会短路，`known.contains()` 还可能完全免除索引查询。

**最小修复**

分别断言 `bodies`、`membership`、`scanned`，覆盖 F1、F2 的历史，并将记录限定为实际测量的指标。

---

### SHOULD_FIX — F4　原审查 S1 仍有实质缺口，调整验收句子没有满足签署规范

**位置与证据**

- `docs/work/2-p5.md:341,789–790,808`
- `flows.toml:1926–1944,3162–3179`
- `tests/oracle/command.rs:38–46`
- `tests/oracle/edit.rs:219–298`
- `tests/oracle_commands/main.rs:426–481`

oracle 的决策类型仍然只有：

```rust
Unrecorded(&'static str)
Refused(&'static str, Detail)
Plan(Vec<Op>, Detail)
```

成功路径的完整 body 比较能够约束实际位置、文本、grant、`parents`、`auth_deps` 和操作顺序。拒绝路径只比较拒绝码和 detail 等可见结果。

**反例**

沿用此次修复的混合冲突案例：

- B 为 `aab`。
- 草稿为 `baba`。
- C 为 `aaab`，位置 0 有并发插入。

我用仓库冻结的 Python reference 复算得到归一化 hunks：

```text
(0, 0, "b")
(0, 1, "")
(3, 0, "a")
```

第二个 hunk 的候选起点为 `[0,1]`。在两个 merge 模式下，该请求都拒绝。

如果命令层在归一化后错误地把最后一个插入文本 `"a"` 改为 `"z"`，保持请求 digest、前两个冲突及其范围不变，现有命令差分仍可以通过。最后一个 splice 没有进入拒绝详情，也没有被签名。

**影响**

`2-p5.md:790` 已披露拒绝路径限制，这一点是准确的。但 `:341` 仍要求 whole 命令比较完整决策。`engine_diff_oracle` 缩小 outcome 的范围，不能代替这一承诺。

`engine_replace_model` 的拒绝路径能够通过 `surviving_C` 和 `missing` 间接约束目标身份，仍然缺少独立的目标解析结果。

**最小修复**

在 testkit 下为归一化后的交换结果增加观察点，包括 splice index、位置、删除长度、插入文本、候选起点和目标 ID。oracle 返回相应结果，在已经进入该阶段的命令上直接比较。

---

### SHOULD_FIX — F5　`whole_vectors` 和记录仍有不一致，S6 只部分解决

**位置与证据**

- `tests/oracle_commands/models.rs:41–63,264–322`
- `tests/commands/edit/text.rs:187–207,315–327`
- `tests/diff/diff_v1.rs:149–158,169–193,204–258`
- `docs/research/2026-12-15-p5-diff/diff_v1.py:335–368`
- `docs/work/2-p5.md:306,342,797,808`

| 案例 | 实际情况 |
|---|---|
| `a → b⁵⁰⁰`，`W_max=10000` | 已加入 |
| 预检查 `D_max=3,4,6` | 已加入 |
| 当前版本两种 merge | 已加入 |
| stale 版本两种 merge | 已加入 |
| `ab → ba`，`C=Xab` | 单独的 `diff_counterexample` 覆盖，命令 oracle 使用 `Q` |
| 400,000 字符 | 纯 diff 测试覆盖，命令模型使用 400 |
| 1,000,000 字符 | **未找到记录所称的纯 diff 测试** |

还有一个容易忽略的细节。`models.rs:303–313` 两轮插入共用同一份 `Case`，第二次插入并不会移除第一次插入。以 `ab` 为例，两种 stale 状态是 `Qab` 和 `QaQb`。注释所暗示的独立中间插入 `aQb` 没有由该循环构造。

阈值也有可观察性限制。我复算了 `xaaaaay → xby`：

| D 上限 | 停止原因 | W | 最终 splice |
|---:|---|---:|---|
| 6 | `myers` | 18 | `(1,5,"b")` |
| 4 | `d_max` | 11 | `(1,5,"b")` |
| 3 | `precheck` | 0 | `(1,5,"b")` |

命令 body 比较无法区分这三个执行过程。纯 diff 测试确实检查了 trace，应明确保留两层证据的区别。

**影响**

`2-p5.md:797` 对百万字符测试的陈述没有依据。命令模型对指定 stale 输入和阈值的证明范围也比记录窄。

**最小修复**

删除百万字符的错误陈述或加入实际测试。使用独立历史构造两个 stale 状态，直接包含规范中的 `Xab`，并明确哪些阈值由纯 diff trace 证明。

---

### SHOULD_FIX — F6　负控制记录与实际日志矛盾，S10 的“合法”还需限定

**位置与证据**

- `docs/work/2-p5.md:800–802,808`
- `src/command/edit/compare.rs:285–321`
- `docs/work/2-s2.md:1249`
- bundle 相邻目录的 `p56c-controls-final.txt:70–73,92`
- 同目录 `p56c_controls.py:37–40`、`p56c_controls2.py:29–34`

指定 HEAD 的第 802 行声称 N1 同时被 `edit_against_oracle` 和 `slide_model` 捕获。

我在同一任务目录找到的控制日志明确写着：

```text
edit::edit_against_oracle: PASSED (not caught)
models::slide_model: failed (...main.rs:430:17...)
```

日志末尾为 `PROBLEMS`。这些是 bundle 外的辅助证据，不能冒充随包提交的原始回执。

审查期间工作树第 802 行已经被外部修改为只列 `slide_model`。该修正还没有进入指定 HEAD。

另外，旧 O10 把 `slides_only` 强制设为 false，会使 `Changes::refusal()` 直接放行，未隔离“合法拒绝详情中混入普通 overlap”这一故障。

新 N1 保持了拒绝和 `0x0010` 编码，证据明显更强。不过在两个既有混合案例中，额外列入的 `GapBroken` 位于 `AmbiguousSlide` 之前，mutant 又强制返回 `AmbiguousSlide`。这违反 S2 §8 的首个 hunk 决定子码规则。

**影响**

记录高估了随机历史捕获该故障的能力。N1 能证明 receipt 比较发现了变异，尚不能据此声称子码与变异后的详情保持了完整语义一致。

**最小修复**

修正第 802、808 行的归因。再加一个普通冲突位于 slide 之后的负控制。

我已用冻结 reference 验证可采用 `B=aab`、草稿 `abX`、`C=QaabQ`。归一化结果为删除 `[0,1)` 和位置 3 插入 `"X"`，首个 hunk 是歧义 slide。这样加入后一个普通冲突仍能保持首个子码正确。

---

### SHOULD_FIX — F7　T3 已补上精确故障，但 subscription 断言仍不足

**位置与证据**

- `flows.toml:1687–1706`
- `tests/commands/edit/trial.rs:147–172,220–269`
- `src/events.rs:12–30,44–86`
- `src/engine.rs:207–227`

新测试 `late_out_of_range` 正确地构造了：

1. `ab → abc` 的第一帧。
2. 第二帧引用第一帧作为 parent，在位置 9 插入而失败。
3. 同一 engine 的读取、下一次成功写入及重启检查。

这解决了原 S9 对精确故障场景的要求。

但新测试对下一次订阅事件只检查 admission ID 和 `views[0].version`。没有检查 `delta`、额外 view、`reset` 或后续事件。其他三个 trial 测试虽然检查部分结构，同样没有比较完整文本 delta。

**反例**

失败的 `"c"` 被错误保留在订阅的 `ViewDelta::Text` 中，下一次提交同时发送 `"c"` 和正确的 `"Z"`，实际数据库和事件 version 均正确。

当前断言可以通过，订阅者却可能显示 `abcZ`。

**影响**

`engine_trial_isolation` 所承诺的订阅端只暴露 committed state 尚未完整证明。

**最小修复**

复用一个事件检查辅助函数，断言唯一 view、正确 branch 和 scope、无 reset、唯一 `Insert` 的位置 2、文本 `"Z"`、对应 op ID 和 offset，以及队列没有额外事件。

---

### SHOULD_FIX — F8　提交记录的新增测试数量错误

**位置与证据**

`docs/work/2-p5.md:768` 将 `87dd099ec` 描述为新增三个测试。

实际 `git show 87dd099ec` 新增了四个 `#[test]`：

- `decode::splices_out_of_order_on_a_used_key`
- `edit::trial::late_out_of_range`
- `edit::parents_below_by_auth_deps`
- `edit::one_intent_in_several_requests`

`61a9b37c2` 另新增一个性能测试。

**影响**

提交摘要失真。最终测试清单和绑定数量是正确的。

**最小修复**

将 `three more tests` 改为 `four more tests`。

---

### NICE_TO_HAVE — F9　已占用 key 的测试证明了优先级，不能证明完全没有 lookup

**位置与证据**

- `flows.toml:2130–2146`
- `tests/commands/decode.rs:4–37,83–146`
- `src/engine.rs:163–184`

新的测试证明了字段错误优先于已有 key 的结果，也证明了旧 receipt 保持不变。panic clock 能证明没有读取时钟。

如果实现先做一次 lookup、丢弃结果，再返回完全相同的字段错误，这些测试仍会通过。

当前生产代码确实在 clock 和 store 之前执行字段检查，未发现实际顺序错误。

**影响**

验收句子中的 `before ... any lookup` 比测试可观察到的事实更强。

**最小修复**

若要求验证零 lookup，增加 request lookup 计数器。否则将 outcome 限定为字段错误优先和已存在的 receipt 保持不变。

---

### NICE_TO_HAVE — F10　独立 fingerprint 构造仍共享部分输入编码

**位置与证据**

- `tests/oracle_commands/main.rs:412,429,458,610–664`
- `tests/commands/edit/detail.rs:36–106`
- `crates/deve-ledger/src/store/requests.rs:17–38,389–437`
- `crates/deve-ledger/src/store/codec/{detail,streamed}.rs`

新的 `expected()` 自行构造 S1 §3 及 U1–U3 规定的哈希输入，明确写入域标签、版本、digest、状态、数量、detail tag 和长度、op 列表以及 detail。这个计算过程独立于产品 receipt writer。

但仍共享：

- `request.digest()`
- `encode()` 和 `op_id()`
- `codec::encode_detail()`

因此，共享输入编码中的一致性错误仍可能让两边同时得到相同的错误结果。

另外，`expected()` 显式限定至 1,024 个 op 和 65,536 字节 detail，只覆盖单页结果。

**影响**

可以声称 receipt 哈希算法被独立重算。不能把这一点扩展为请求、op、detail 到 fingerprint 的整条编码链都独立。

**最小修复**

保留当前完整 `Receipt` 比较，为少量固定请求增加独立编码的完整字节向量，特别是拒绝详情和重复 op 的 `new` 标志。

我另外使用 Python `hashlib` 和 `struct`，从规范布局独立复算了 item 6 的六个 fixture fingerprint，**6/6 一致**。其中前五个还由 ranges 重建了 detail bytes。第六个使用 fixture 提供的 detail bytes。

---

### NEEDS_VERIFICATION — F11　没有能够绑定指定 HEAD 的完整执行证据

**位置与证据**

- bundle 的 `verification-reported-by-author.txt`
- `docs/acceptance/README.md:128–131,413–419`
- `docs/work/2-p5.md:343,365–386`
- `flows.toml:2235–2309`

作者声明的完整测试运行早于最后一个测试加入。bundle 没有原始输出或负控制日志。

我检查到的本地已有二进制能列出全部新增测试，但没有来源证明将这些产物绑定到 `87ac9f808`。`target/acceptance/` 也没有该 SHA 的执行目录。

相邻控制日志的 29 条恢复哈希涉及 10 个源文件，全部与指定 HEAD 的对应文件吻合，包括 O18。N4 也确实在 LF 测试的删除位置断言处失败。

这些结果支持恢复正确和部分控制有效，仍缺少恢复之后的完整执行回执。

**影响**

原审查 V1 的哈希不一致已有解释和较强补证。V2 的 LF 负控制已有补证。完整候选验收仍然没有闭合。

**最小修复**

在固定候选上补交完整 `deve-core`、Clippy 和矩阵执行回执，至少包括 `check --no-reuse --row commands_step3_tests`，并保留负控制失败、恢复哈希和恢复后通过的原始结果。

---

## 二、生产代码的正确性与复杂度

### 1. `Heads::parents` 是否与原算法等价

**是，在有限、合法、投影与索引完整的 admitted 历史上成立。**

记：

- \(F\) 为请求显式 base。
- \(L\) 使用 `parents ∪ auth_deps`。
- \(R\) 只使用 `parents`。
- \(D_B\) 为 `closure_L(F)` 中对指定分支可见、属于目标文档的操作。
- \(D_C\) 为当前所有对此分支可见、属于目标文档的操作。

由 B5 §B.3 和 S2 §2.1：

\[
D_B\subseteq D_C,
\qquad D_B,D_C\text{ 都是 R 向下闭集。}
\]

令 \(M\) 为新算法收集的 `met`。

取任意 \(x\in\max_R(D_B)\)。由于 \(D_C\) 有限，存在某个 \(c\in\max_R(D_C)\)，沿 R 父边可以从 \(c\) 到达 \(x\)。

这条路径上严格位于 \(x\) 之前的节点均不属于 \(D_B\)，否则 \(x\) 就不是 \(D_B\) 的极大元。因此新算法必然到达 \(x\)。全局 `seen` 去重不会丢失它，因为成员资格只依赖操作 ID 与固定 cut。

从而：

\[
\max_R(D_B)\subseteq M\subseteq D_B
\quad\Longrightarrow\quad
\max_R(M)=\max_R(D_B).
\]

原算法在完整可见闭包内删除所有直接 R 父节点，由 R 向下闭性，得到的也是同一集合。

边界情况也成立：

| 情况 | 判断 |
|---|---|
| MAIN 与 proposal | B5 的父可见性保证沿 R 下降不会进入其他 proposal |
| 仅经 `auth_deps` 到达 | L membership 能识别它，最终仍按 R 取极大元 |
| 多个当前 heads | 从全部当前 heads 起步，证明仍成立 |
| 首次命中的节点互相支配 | 最终 R 极大化不可省略 |
| B 中没有任何文本操作 | `met` 为空，文档首个编辑可得到空父集 |
| 当前文档没有文本操作 | `current_in_base` 空真，直接返回空 heads |
| 显式空 base | 缺少创建操作，先收到 `NodeNotInBase` |

我另外建立了一个独立的四节点 DAG 模型，枚举 MAIN、两个 proposal、树、文档、治理操作、两类依赖边及可见 base。

| 独立枚举项目 | 数量 |
|---|---:|
| 标记后的 DAG | 298,075 |
| 分支与 base 组合 | 4,906,243 |
| 包含仅经 auth 路径可达的目标 head | 663,404 |
| 含冗余 base 成员 | 1,685,250 |
| `met` 仍需删除非极大元 | 43,784 |
| 新旧结果不同 | **0** |

该枚举验证的是图结构和集合算法，包含比实际可签名历史更宽的结构域。没有模拟完整 B5 签名与授权流程。

### 2. base 归约是否改变决策或字节

**对同一份输入请求，新旧实现的语义等价。**

有限 DAG 上有：

\[
\operatorname{closure}_L(F)
=
\operatorname{closure}_L(\max_L(F)).
\]

`command_cut.rs:392–421` 的高度排序正确，因为 `store/engine.rs:549–565` 在两种依赖边上都严格增加高度。同高度节点无需互相检查。

关键实现边界均正确：

- 显式 ID 的 admitted 和 visibility 检查发生在归约之前。
- `BaseConflict.base` 仍取原始输入，见 `edit/mod.rs:123–135`。
- B 的 tree position、文档存在性和字符身份取决于闭包。
- create 构造的 `parents` 仍来自 C 的 Tree R heads。
- 编辑的 `parents` 与上述证明一致，见证集合不变。
- 零操作结果继续保留原始 B 作为 `next_base`。
- `Frontier` 通过 `BTreeSet` 保证确定性顺序，符合 [Rust 标准库的有序集合定义](https://doc.rust-lang.org/std/collections/struct.BTreeSet.html)。

需要区分另一种操作。如果调用方主动将请求中的 F 替换为归约后的集合，原始请求字节、digest、某些拒绝详情以及零操作的 `next_base` 都可能变化。此次代码没有这样改写请求。

### 3. 最坏成本

定义：

- \(b=|F|\)，\(w=|\max_L(F)|\)。
- \(c=|\max_R(D_C)|\)。
- \(x=|D_C\setminus D_B|\)。
- \(m=|M|\)。
- \(e\) 为下降过程中访问的 R 边数。
- \(n\) 为目标 DAG 日志长度。

| 阶段 | 最坏主要成本 |
|---|---|
| 原始 containment | \(O(b)\) 次 header 查询 |
| base 极大化 | \(O(b\log b)\) 排序，\(O(bw)\) 次 L 查询 |
| `current_in_base` | \(O(cw)\) 次 L 查询 |
| stale 下降 | \(x\) 次 body 读取，\(O(e)\) 边处理 |
| 下降中的 B membership | \(O((x+m)w)\) 次 L 查询 |
| `met` 的 R 极大化 | \(O(m^2)\) 次 R 查询 |
| 非空 B 的冷物化 | \(O(n)\) 日志扫描，最多 \(O(nw)\) 次 L 查询 |

proposal 的当前 heads 合并还可能产生 proposal heads 数量与 MAIN heads 数量的乘积次查询。

这里计数的是逻辑探测次数。每次探测还需要访问对应索引行和 PATRICIA trie。`reach/trie.rs` 的 bit 顺序严格下降，64 位键给出有限路径上界。

归约额外空间为 \(O(b)\)。新下降过程的 `seen` 和 `met` 为 \(O(x+m)\)，栈在弹出时才去重，最坏可累计 \(O(c+e)\) 个 ID。还需另计已物化文本、树与当前解码 body。

**结论是常见窄 frontier 的成本确实改善了，但最坏情况仍可由单个合法请求显著放大。**

### 4. 删除的 `build.rs` 检查是否可能失败

**在当前构造不变量下不能失败。**

最初的 `auth_deps` 由 working heads 和 `{grant, creating_move}` 计算。

- 第一个 replace 的 Delete 与首个 Insert 共用原始 H，二者都保留最初见证。
- `Cursor::advance` 在等待同一 replace 的 Insert 时提前返回，避免错误切换继承状态。
- 一旦 `inherited=true`，后续工作 frontier 至少包含一个已经构建、覆盖两个见证的操作。
- `Graph::advance_text` 保留仍可用作 parent 的已构建操作，并直接将其依赖收缩为两个见证。

所以原检查重新查询这些见证时必然得到空集合。`Graph::build_bounded` 仍执行 G9 和依赖存在性检查。

删除合理。若要验证继承不变量，应使用不做上述收缩的独立图作差分。

---

## 三、第一次 Codex 审查逐项复核

| 原编号 | 结论 | 本次判断 |
|---|---|---|
| B1 | 已修复 | 在 `told.insert` 之前过滤未列出的 hunks |
| S1 | 部分修复，已披露 | 拒绝路径的完整 splices 和目标 ID 仍没有独立观察点 |
| S2 | 已修复 | 分别比较完整 ID 向量和完整文本，并读取 tip 与成功后的 next base |
| S3 | 已修复主要问题 | 完整 receipt 和独立哈希已加入，共享输入编码的边界见 F10 |
| S4 | 部分修复 | 两种顺序的范围描述已纠正，未补同一接受输入的 MAIN/proposal 对照 |
| S5 | 已修复 | 明确区分 1,296 次命令差分与 864 次跨分块比较，每组验证分块数量 |
| S6 | 部分修复 | 阈值覆盖改进，仍有 F5 所述差异 |
| S7 | 已修复 | 区分 live receipt 与 fixture 各自的 fingerprint |
| S8 | 主要修复 | overflow、no-op、混合原因正确，零 lookup 的证明仍有限 |
| S9 | 精确场景已补 | subscription 的完整状态还缺 F7 的断言 |
| S10 | 部分修复 | 新控制能触发 receipt 比较，捕获归因与合法性描述仍有问题 |
| N1 | 已修复 | 同一 intent 重复提交实际新增数量依次为 2、0、1，随后一次 Undo |
| V1 | 已有补证 | 相邻日志的恢复哈希与候选一致，缺完整执行链 |
| V2 | 部分补证 | LF mutant 有失败记录，完整候选执行仍待核实 |

### B1 的独立复核

`tests/oracle/text_rule.rs:162–178` 现在先执行 `.filter(&listed)`，再分配 intruder。成功 merge 的普通 overlap 由 `oracle/edit.rs:292–297` 独立重新收集。

我使用仓库 reference 枚举了 1,488 个输入，独立统计得到：

| 非 merge 决策类型 | 数量 |
|---|---:|
| 无冲突 | 998 |
| 仅 slide | 202 |
| 仅 gap | 198 |
| 仅 run | 88 |
| gap 与 slide 同时存在 | 2 |

仅有的两个混合案例是 `aab → baba` 和 `bba → abab`，均在位置 0 存在并发插入。新增测试对这两个案例均直接断言单个保留 hunk 和单个 intruder。

同时核对了 [Myers 原论文 Figure 2](https://par.cse.nsysu.edu.tw/resource/lab_relative/Myer86.pdf#page=6) 的严格比较规则，以及 [FugueMax 原论文 §5.3 Definition 6](https://api.repository.cam.ac.uk/server/api/core/bitstreams/e922b928-82cc-4460-80dd-30812283e117/content#page=8) 对右侧兄弟按 right origin 逆序、相同 origin 再按 ID 排序的定义。相关测试与这两处原始定义一致。

---

## 四、新断言和十条变更矩阵行

原 `zip` 截断风险已经消除。[Rust `Iterator::zip` 官方文档](https://doc.rust-lang.org/std/iter/trait.Iterator.html#method.zip)明确规定任意一侧结束会使配对结束。现在 `oracle_commands/edit.rs:151–157` 分别比较完整向量与字符串，正确修复了这个漏洞。

`oracle_commands/main.rs:436–481` 先比较完整 signed bodies，再进行 frame 配对，因此这里的 `zip` 不存在同样的静默尾部遗漏。`expected()` 使用的增量哈希接口也符合 [sha2 0.10.9 官方 API](https://docs.rs/sha2/0.10.9/sha2/)。

以下结论区分静态断言充分性与实际执行结果。

| 变更行 | 静态判断 | 依据或缺口 |
|---|---|---|
| `engine_trial_isolation` | 不完整 | 精确 T3 已有，缺 subscription delta，见 F7 |
| `engine_diff_oracle` | 不完整 | F4、F5，拒绝结果和指定向量覆盖仍有边界 |
| `engine_decode_splices_out_of_order` | 基本成立 | 已占用 key、时钟、重启均覆盖，零 lookup 未直接观察 |
| `engine_merge_ambiguous_slide` | 成立 | 边界、anchor、候选起点及混合原因均有覆盖 |
| `engine_edit_differential` | 在生成域内成立 | 完整 receipt、body、参考 Ledger、tip 和 next base，限单页及生成器支持的历史 |
| `commands_step3_tests` | 名单成立，执行待证 | 62 个绑定与记录完全一致 |
| `engine_replace_model` | 基本成立 | 5,992/943 正确，拒绝路径目标身份来自详情的间接约束 |
| `engine_noop_splice` | 成立 | 顺序、范围、冲突前删除、原始索引均有覆盖 |
| `engine_hidden_x2` | 成立 | 重启 receipt、detail bytes、两个各自的 fingerprint |
| `engine_hidden_mirror` | 成立 | 同上，反向位置有独立用例 |

我独立复算的模型数量如下。

| 模型 | 结果 |
|---|---:|
| replace 输入 | 5,992 |
| replace 接受 | 943 |
| replace 拒绝 | 5,049 |
| chunk 基础配置与范围 | 216 |
| 单块基准 | 432 |
| 非平凡跨分块比较 | 864 |
| chunk 命令差分 | 1,296 |
| slide 输入 | 1,488 |
| slide 两种 merge 的命令数量 | 2,976 |
| 随机编辑循环 | 64 × 28 |
| 随机文本循环 | 24 × 30 |

原研究的 1,434 次 chunk 比较仍无法由当前生成器复现。记录对此已有明确说明，`engine_chunk_model` 保持 planned 是正确的。

---

## 五、step 3 记录真实性

| `docs/work/2-p5.md` 行号 | 复核结果 |
|---|---|
| 766–767 | 提交内容相符 |
| 768 | **错误，新增四个测试** |
| 773–774 | 实现方向正确，复杂度和计数证据表述过强。旧 Opus 记录为 242–249 ms，245 ms 是近似值 |
| 784–786 | 3 + 49 + 10，正确 |
| 789 | 生成器和 19 个 outcome、8 个 facet 断言存在。文本检查仅针对有效文档 ID，目录 ID 请求跳过该检查 |
| 790 | 已说明拒绝路径限制。普通拒绝并不一定具有索引、范围和候选起点 |
| 791–793 | 测试内容相符 |
| 794–796 | 枚举数量与独立复算相符 |
| 797 | **百万字符测试无依据，stale 输入描述需收窄** |
| 801 | K1、K3、K4、N4 均有相邻日志支持 |
| 802 | **N1 捕获测试名称错误** |
| 803–805 | 27 条 planned 转 required，新增六条，T3 精确测试，均核实 |
| 807 | 旧性能数字与 Opus 记录基本一致。称性能问题已解决过于宽泛 |
| 808 | **仅 S1 未解决的总结不成立** |

旧报告中的 3,247 个随机结果数量可由其分类表加总得到。946 MB 与 37.6 s 也能追溯到原报告。这些性能数字没有在本次独立重测。

---

## 六、实际验证结果与未覆盖范围

| 检查 | 本次结果 |
|---|---|
| 指定 HEAD、分支、提交范围 | 相符 |
| bundle `diff.patch` 与 Git diff | 逐字节相同 |
| `git diff --check` | 通过 |
| `cargo fmt --all --check` | 通过 |
| acceptance lint | 通过，`execution_checked=false` |
| 已有二进制测试发现 | library 3、commands 95、oracle_commands 16、views 46、diff 19 |
| step 3 清单与矩阵绑定 | 62/62 完全匹配 |
| 已有二进制 `edit::item6_ranges` | 1/1 通过 |
| 已有二进制纯 diff 测试 | 19/19 通过，包括 reference digests |
| 冻结 Python diff reference | 通过 |
| 独立 DAG 枚举 | 4,906,243 个组合，零差异 |
| 独立 fixture fingerprint | 6/6 一致 |
| 相邻日志恢复哈希 | 29/29 与指定 HEAD 相符 |

**未覆盖**

遵守只读要求，没有执行需要创建数据库、编译产物或修改源文件的完整 Cargo 测试、Clippy、负控制变异和验收矩阵 `check`。已有二进制的通过结果不能证明其来源恰好是指定 SHA。格式检查和 lint 使用了当时的工作树，存在前述单行文档外部修改。

没有实测 F1、F2 的墙钟时间、内存和 I/O，没有执行 release、Linux、768 MB 环境或 P5-7 校准。没有对旧 builder、FugueMax 内核、ledger 持久化实现进行范围外的全面重审。

---

## 七、使用的文件与命令

以下使用花括号合并同目录文件，行号筛选和重复读取合并列出。

### 仓库文件

```text
AGENTS.md
Cargo.toml
Cargo.lock
rust-toolchain.toml

docs/{architecture,roadmap}.md
docs/acceptance/{README.md,flows.toml}
docs/adr/0016-rebuild-on-a-new-core.md
docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md
docs/adr/0018-agents-as-first-class-actors.md
docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md
docs/adr/0020-self-drawn-native-clients.md
docs/work/{1a-semantics,1b-b5,2-s1,2-s2,2-p5}.md
docs/research/2026-12-19-p5-6c-{codex,opus}-review.md
docs/research/2026-12-15-p5-vectors/{vectors,vectors_item6}.json
docs/research/2026-12-15-p5-diff/{diff_v1.py,trace_digests.json}

crates/deve-core/Cargo.toml
crates/deve-core/src/{engine,events,read,cache,version,diff}.rs
crates/deve-core/src/command/{mod,tree,graph}.rs
crates/deve-core/src/command/edit/{mod,build,compare,detail,tests}.rs
crates/deve-core/tests/commands/{main,decode}.rs
crates/deve-core/tests/commands/edit/{mod,detail,state,text,trial}.rs
crates/deve-core/tests/oracle/{command,edit,text_rule,fugue,diff_v1}.rs
crates/deve-core/tests/oracle_commands/{main,edit,models}.rs
crates/deve-core/tests/diff/{main,corpus,diff_v1,diff_v1_oracle}.rs

crates/deve-ledger/src/state.rs
crates/deve-ledger/src/store/{engine,command_cut,probes,requests}.rs
crates/deve-ledger/src/store/{view_replica,reader,reads,metrics,commits,testkit}.rs
crates/deve-ledger/src/store/codec/{detail,streamed}.rs
crates/deve-ledger/src/store/reach/{disk,mod,trie,tests,scale}.rs
crates/deve-model/src/{frontier,request,request/command}.rs
tools/acceptance/src/{main,check,inputs}.rs
```

### Bundle 与辅助证据

目录 `S` 为：

```text
<scratch>/p5
```

读取了：

```text
S/rev-p56c-fixes-20261219-223415/diff.patch
S/rev-p56c-fixes-20261219-223415/diffstat.txt
S/rev-p56c-fixes-20261219-223415/commits.txt
S/rev-p56c-fixes-20261219-223415/head.txt
S/rev-p56c-fixes-20261219-223415/status-at-review.txt
S/rev-p56c-fixes-20261219-223415/verification-reported-by-author.txt

S/p56c-controls-final.txt
S/p56c_controls.py
S/p56c_controls2.py
```

另外检查了 `.codegraph`、`target/acceptance/` 及旧 SHA 下的 `p5-6/`、`target/debug/deps/`、`tools/acceptance/target/debug/` 和固定 Rust 工具链目录。对 `~/.codex/memories/MEMORY.md` 与 `extensions/ad_hoc/notes/` 进行了关键词检索，没有匹配的历史记录。

### 命令

Git 与只读定位命令如下。重复调用及路径、正则表达式和行号参数按命令族合并。

```bash
pwd
ls
cat
rg -n
rg -l
wc -l
nl -ba
sed -n
awk
cut
head
tail
printf
echo
cmp

git --no-optional-locks status --short --branch
git --no-optional-locks status -sb
git status --short --branch --untracked-files=no --porcelain=v1
git rev-parse HEAD 42510fc2a
git rev-parse HEAD
git log --oneline 42510fc2a..HEAD
git log --oneline -7
git diff --stat 42510fc2a HEAD
git diff --stat HEAD
git diff --stat 87ac9f808
git diff --name-only 42510fc2a 87ac9f808
git diff 42510fc2a HEAD
git diff 42510fc2a 87ac9f808
git diff 87ac9f808 -- docs/work/2-p5.md
git diff --check 42510fc2a HEAD
git diff --check 42510fc2a 87ac9f808
git diff 42510fc2a HEAD | cmp - "$B/diff.patch"
git diff 42510fc2a 87ac9f808 | cmp - "$B/diff.patch"
git show --format=oneline eff5a7862
git show --format=oneline 61a9b37c2
git show --format=oneline 87dd099ec
git show <revision>:<path>
git grep -n -E <pattern> 87ac9f808 -- <paths>
git grep -l -E <pattern> 87ac9f808 -- <paths>
```

其中 `B` 为用户提供的 bundle 目录。`git show` 的文件读取使用了 `87ac9f808`、`42510fc2a`、`42510fc2a^` 和 `eff5a7862`。

实际执行的检查与已有二进制如下：

```bash
~/.rustup/toolchains/1.97.0-aarch64-apple-darwin/bin/cargo fmt --all --check
tools/acceptance/target/debug/deve-acceptance lint --json

target/debug/deps/deve_core-ddd8dc230bfcb383 --list
target/debug/deps/commands-db82df7319bf5b41 --list
target/debug/deps/oracle_commands-f39ba7b585d7877e --list
target/debug/deps/views-7bb6f4a351ae509b --list
target/debug/deps/diff-1f7379c3bae0a0db --list

target/debug/deps/oracle_commands-f39ba7b585d7877e --exact edit::item6_ranges
target/debug/deps/diff-1f7379c3bae0a0db --skip trace_matches_reference_digests
TMPDIR=/dev/null target/debug/deps/diff-1f7379c3bae0a0db --exact diff_v1::trace_matches_reference_digests

git show 87ac9f808:docs/research/2026-12-15-p5-diff/diff_v1.py | python3 -IB -
python3 -IB -c '<只读恢复哈希核对>'
python3 -IB -c '<独立 item 6 字节和 fingerprint 复算>'
python3 -IB -c '<replace、chunk、slide、矩阵与测试清单枚举>'
python3 -IB -c '<阈值及混合冲突反例复算>'
```

还使用了 CodeGraph `codegraph_explore` 查询结构，未获得可用索引，没有执行索引更新。独立 DAG 枚举使用内存中的 JavaScript，外部事实使用 Web 搜索及原始论文、官方文档核对，引用已放在对应判断处。

**最终判断：父集算法和依赖继承的语义可以接受。建议优先处理 F1、F2，然后补足验收断言、修正记录，并取得指定候选的完整执行证据。**
