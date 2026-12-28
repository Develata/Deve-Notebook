# P5 spec r4: codex-reviewer's narrow re-review

> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Verbatim (`gpt-6.3-astra`, max, read-only, 2026-12-16) of `docs/work/2-p5.md` r4 at `544c650ec` (`e4cf90400` + corrections), limited to the r3 re-review's two blockers' fixes, the new work-bound proof and `W`, and owner item 4's additions. Verdict: BLOCK: 4 blockers (`view.inclusion` and version reuse; the P5-6 negative control that needs P5-7's `engine` feature; the feature check passing on a failed here-string redirect; the first-request recovery's crash window); the work bound accepted as a candidate with minor gaps; 12 in-scope r4 rows: 5 resolved, 7 partly. The next step is the owner's.

# BLOCK — 4 项 BLOCKER

**不建议按 `544c650ec` 原文签署。** r3 的 `{g7}`、`AN3` 反例已经得到修复，新的工作量上界也成立。但读取版本的复用契约仍有例外，feature 验收存在两处可复现的失败，首笔请求恢复存在永久标记丢失窗口。

替换证明的裁定为 **gaps（局部缺口）**。我独立推导并验证了目标不等式，未发现推翻上界的反例。

## 一、BLOCKER

### B1. `view.inclusion` 无法满足统一的版本复用承诺

**BLOCKER** — `docs/work/2-p5.md:262–273,277,431,433`，`docs/work/2-s2.md:1104–1106,1120–1123`，`docs/adr/0024-remote-client-mode.md:73–78`。

**证据与反例**

P5:267 把 `view.inclusion` 放入普通分支读取，P5:273 承诺返回版本可以复用且答案相同。P5:431 又要求根据操作是否已经 admitted、是否属于 cut 的闭包，区分 `included`、`committed_after` 和 `unknown`。

取 B5 的 `AN3`，其 payload 为空。

1. `tX` 尚未提交时，查询 `view.inclusion(MAIN, anchor(AN3), [tX])`，得到 `unknown`，返回版本 `∅`。
2. 提交 `tX`。
3. 复用完全相同的 `frontier(∅)` 查询，按 P5:431 必须得到 `committed_after`。

即使排除两次调用之间的提交，闭包的选择也需要明确。设 Anchor 的 payload 为 `{g7}`，返回的分支版本为 `{tX}`。

| 判断依据 | `g7` 的包含状态 |
|---|---|
| `closure_L({g7})` | `included` |
| `closure_L({tX})` | `committed_after` |

两个闭包不同，分支可见性作为独立字段也不能消除这个差异。P5:277 没有覆盖这一组合。

**影响**

一个返回的 Frontier 无法同时冻结历史快照和后续的 admission 状态。不同实现可以给同一份快照返回不同的 reconciliation 结果。

**最小修复**

- 明确 `view.inclusion` 的包含判断使用返回的分支 Frontier `R` 的 `closure_L(R)`。
- 独立规定 admission 状态来自本次调用的读取事务。
- 将“复用得到相同答案”限定为快照内容及其闭包成员关系。允许 `unknown` 随后变为 `committed_after`。
- 增加上述两个反例以及跨分支不可见操作的测试。

### B2. P5-6 必须通过一个直到 P5-7 才能运行的负控

**BLOCKER** — `docs/work/2-p5.md:57,67–70,357,376–388,400–401`，`crates/deve-proto-bench/Cargo.toml:11–15`。

P5 明确要求每部分单独审查、合并，验收命令从指定部分开始执行。

但 P5:386 已在 P5-6 要求：

```bash
scripts/check-product-features.sh -p deve -p deve-proto-bench --features deve-proto-bench/engine
```

且断言退出码为 `4`。`engine` feature 的声明及 bench manifest 修改却属于 P5-7。

我用当前工作区和 `CRATE=deve-ledger` 执行了这条选择，实际结果为：

```text
error: none of the selected packages contains this feature: deve-proto-bench/engine
FAIL(2): cargo tree ... exited 101
```

**退出码为 `2`。** 使用现有的 `measurement-fixtures` 替代才得到 `4`。

**影响**

即使 P5-6 的实现完全正确，也无法在规定的文件边界内通过全部验收。P5-7 又必须等待 P5-6 合并。

**最小修复**

把联合构建负控移至 `# from P5-7`。P5-6 保留未知 package 和直接启用 `testkit` 两个负控。另一个可行方案是像 P2d-0 那样提前声明 feature，并同步修改 P5-6 的文件边界。

### B3. feature 检查在输入重定向失败时会误报通过

**BLOCKER** — `docs/research/2026-12-15-p5-diff/check-product-features.sh:22–27,32–45,47–54`，`docs/work/2-p5.md:319,391`。

问题位于：

```bash
grep -q -- "$1" <<<"$2" || rc=$?
[ "$rc" -le 1 ] || { echo "FAIL(5): grep exited $rc" >&2; exit 5; }
```

这里把退出码 `1` 一律解释成“没有匹配”。

**实际复现**

使用 Bash 5.3.20、Cargo 1.97.0 和真实 `deve-ledger/testkit` 依赖树，在隔离子进程内，仅在第二次 `grep` 前注入文件描述符耗尽。

| 条件 | 退出码 |
|---|---:|
| 正常启用 `testkit` | 4 |
| 同样的依赖树，第二次检查输入失败 | **0** |
| 三种产品选择均注入 `testkit`，正常检查 | 4 |
| 三种选择的特性检查均发生输入失败 | **0** |

失败时出现：

```text
line 24: cannot create temp file for here-document: Too many open files
ok
```

Bash 在启动 `grep` 前就可能因重定向失败返回非零状态。本机返回 `1`，`has` 将其解释为特性不存在。

另外，注入第二次 Cargo 调用返回成功但输出为空时，脚本也返回 `0`，因为没有确认反向树自身包含目标 crate。

相关语义见 [Bash 的命令展开和重定向规则](https://www.gnu.org/software/bash/manual/bash.pdf#page=52)及 [GNU grep 的退出状态说明](https://www.gnu.org/s/grep/manual/grep.pdf#page=15)。后者还明确指出 `-q` 找到匹配时可以掩盖错误。

**影响**

验收脚本会在检查根本没有成功执行时报告产品构建通过。该反例直接推翻了 fail-closed 的承诺。它没有证明当前产品已经使用候选常量。

**最小修复**

对已经完整捕获的 Cargo 输出使用 Bash 内建字符串或正则匹配，消除 here-string 和外部 `grep`。同时要求反向树具有目标 crate 的实际节点。

如果保留 `grep`，应完整消费输入，分别检查输入生产和匹配进程的状态，并增加重定向失败、第二次 Cargo 失败、空反向树三个负控。

### B4. 首笔拒绝恢复会在崩溃后绕过永久标记

**BLOCKER** — `docs/work/2-p5.md:210,222,230,422`，`docs/work/2-p4b.md:83,102–114,136–154,173–181`，`apps/deve/src/init.rs:274–296,322,342–367,407–424`。

r4 的三个条件能确认旧请求在当前账本中已经被拒绝，但未保证恢复动作自身的崩溃一致性。

**反例**

1. 三个条件全部成立。
2. 恢复动作将 `init.request` 改名为 `init.request.rejected-<request ID>`。
3. 在新 `init.request` 发布前进程被终止，也可以是生成随机数、签名或文件发布失败。
4. 普通 `init` 重启。

现有代码只在 `init.rs:342` 查找 `init.request`。旧记录虽然仍在目录中，却不会被识别。

随后有两条真实代码路径：

- 原账本仍在。按 P5 的新 `empty()` 语义，只有拒绝记录的账本仍然未初始化。普通 `init` 可在 `:415–420` 直接生成另一笔请求，绕过专用恢复动作。
- 原账本在此期间丢失。`open_store` 进入 `:287–295` 的创建路径，无法执行有记录时 `:274–285` 的 `LedgerLost` 和实例检查。

第二条直接破坏 P4b:181 的保护。第一条即使没有账本丢失也会发生。

此外，普通 `rename` 可以覆盖已经存在的归档目标，见 [Rust `std::fs::rename` 文档](https://doc.rust-lang.org/std/fs/fn.rename.html)。P4b:102 仍要求发布不覆盖已有文件。

**影响**

专用恢复动作可以留下一个既像新配置、又已经发送过首笔请求的状态。现有三条件不足以保护中断恢复、实例绑定和证据保留。

**最小修复**

保留原始 `init.request` 作为永久标记。通过现有 §A.2 的不覆盖发布协议，另行发布绑定旧记录摘要的新恢复记录，并让普通 `init` 明确识别恢复状态。

如果坚持沿用原文件名，则必须明确修订 P4b:102 的发布规则，先持久化旧记录的归档，再原子切换新记录，保证规范名称不存在的窗口不可达。

恢复全过程继承 `.init.lock`、完整记录验证、设备检查、实例检查和 writer 的最终判断。增加每个持久化边界的终止测试，以及恢复中途账本丢失、移位和另一配置抢先提交的测试。

## 二、SHOULD_FIX

### S1. 分支版本与 S2 的目标范围 base 仍需区分

**SHOULD_FIX** — `docs/work/2-p5.md:267,273–275,433`，`docs/work/2-s2.md:608–616,1063–1066,1149–1151`。

B5 的 `t0` 属于 `c0`，`tm` 属于另一文档 `m1`。取合法的显式 Frontier：

```text
F = {t0, tm}
```

在只读取 `c0` 的情况下：

| 规则 | 结果 |
|---|---|
| P5 的完整分支投影 | `{t0, tm}` |
| S2 的 `heads_L(D ∪ T)` | `{t0, m1}` |

我从 B5:463–465、490–491 提取依赖关系独立计算，得到了这两个不同集合。

两者都能重建所读文档，但会产生不同的 command base 和请求摘要。`tip` 所说的 branch heads 也缺少 scope 限定。

**最小修复** — 区分完整读取版本 `R` 和由该版本导出的目标范围 command base。明确 `tree.resolve`、单文档 `view.get` 和多文档读取分别返回什么。`identity.grants` 同样应区分原始版本 `F` 和 S2:1155 要求返回的 governance heads。

### S2. “每个 Anchor 都是 repository head”错误

**SHOULD_FIX** — `docs/work/2-p5.md:269–271,418`，`docs/work/1b-b5.md:294–296,319–325,346–352`，`docs/work/2-p4b.md:207–218`。

B5 允许 Anchor 具有 Repository 类型的 parents。P4b:218 甚至已有实例。

即使某个 Anchor 自己没有 parent，后来者仍能引用它。例如：

```text
g1 → AN3 → A2
A2.parents = {AN3}
```

令 `A2` 继续由 `g1` 授权、payload 为空，就符合 B5。此时 `AN3` 已经不是 Repository DAG 的 head。

另一个问题是 `g1`、`AN3` 两个操作本身就足以区分两种 heads：

- 按 L 极大元取得 `{AN3}`。
- 按 Repository DAG 的 parents 取得 `{g1, AN3}`。

**影响** — 都能列出相同 Anchor，却返回不同的版本集合和 `frontier_ref`。

**最小修复** — 明确采用 P4b:211–213 中哪一种 repository cut，并写出集合公式。宽度反例改为大量并发 Anchor，删除“每个 Anchor 都是 head”的推论。

### S3. 替换证明遗漏末轮提前结束，并混用了对角线下标

**SHOULD_FIX** — `docs/work/2-p5.md:306–311`，`diff_v1.py:69–99`。

`I_i` 的证明声称满足范围条件的下一条对角线一定被访问。取：

```text
a = azb
b = czd
Δ = 0
D = 4
```

参考实现实际存在 `P(3,3)=(3,0)`，下一条同组候选对角线为 `k=2`，满足 `2>Δ`。

但第 4 轮在 `k=0` 已到达终点，`k=2` 没有被访问。

另有 `J_j` 的下标问题。从旧对角线 `k` 转到 `k+1`，比较应为 `V[k] < V[k+2]`。原文的 `V[k−1] < V[k+1]` 使用了新旧两种 `k` 的含义。

**影响** — 原文存在不成立的存在性断言。目标上界仍可证明。

**最小修复** — 把存在性限定为搜索确实继续至该候选位置。`I_i` 的链只须证明到第 `D−1` 轮，最后一轮在 `Δ` 结束。统一使用旧对角线 `k` 和新对角线 `k'`。

### S4. Python 参考的 slide 存在二次时间成本

**SHOULD_FIX** — `docs/work/2-p5.md:293,302,313`，`diff_v1.py:145–168`。

令 `B=aⁿ`，draft 为 `aⁿ⁺¹`。这是单侧中段，Myers 完全不运行，`W=0`。

参考脚本仍然枚举 `n+1` 个位置，反复切片比较前后缀。我用独立的字符串切片计数器复核：

| `n` | 累计切片长度 |
|---:|---:|
| 500 | 502,002 |
| 1,000 | 2,004,002 |
| 2,000 | 8,008,002 |
| 4,000 | 32,016,002 |

增长为 `Θ(n²)`。[CPython 3.13 的字符串实现](https://github.com/python/cpython/blob/3.13/Objects/unicodeobject.c#L11467-L11492)会为一般的 ASCII 子串创建并复制内容。

**影响** — `O(N+M+W_max)` 对现有 Python 参考整体不成立。Rust 产品实现可以达到该目标，但需要给出线性 slide 的实现约束。

**最小修复** — 对每个窗口计算一次最长公共前缀和最长公共后缀。设原窗口为 `U`，替换后的窗口为 `V`，删除长度为 `l`，则所有合法相对起点恰为

\[
\left[
\max(0,|U|-l-\operatorname{LCSuffix}(U,V)),
\quad
\min(|U|-l,\operatorname{LCP}(U,V))
\right].
\]

每段未修改文本至多被两个相邻窗口访问，因而可实现总线性扫描。Python 穷举可以保留作为独立正确性 oracle，并明确其复杂度例外。

### S5. r3 的内存压力样例被缩小了十倍

**SHOULD_FIX** — `docs/work/2-p5.md:313–314,350,526`，`docs/research/2026-12-15-p5-spec-r3-codex-rereview.md:213–229`。

r3 使用的是每侧 **16,000,000** 个字符。r4 改成了 **1,600,000**。

在 `D_max=16,384`、`W_max` 足以填满轮次表、两份独立副本同时驻留的前提下，按四份 `char` 数组计算：

| 样例 | 轮次表 | 四份字符数据 | 合计 |
|---|---:|---:|---:|
| r4，1.6M | 536,969,220 | 25,600,000 | 562,569,220 B |
| r3，16M | 536,969,220 | 256,000,000 | **792,969,220 B** |

Rust [`char` 固定占用 4 字节](https://doc.rust-lang.org/std/primitive.char.html#validity-and-layout)，当前 kernel 在 `crates/deve-crdt/src/text/egwalker/store.rs:268–276` 使用 `Chunked<char>`。

r3 样例仍能装入真实请求。单个 base head 的 `doc.edit` whole 编码开销为 187 字节，16,000,187 字节低于 S2:982 的 16 MiB 上限。

**影响** — r4 样例仍可填满轮次表，但没有复现先前仅上述数据就超过 768,000,000 B 的压力场景。该容量线见 `docs/work/2-p2d.md:540`。

**最小修复** — 恢复 16M 联合样例，1.6M 保留为对照。把“16 MiB draft”改成扣除完整请求开销后的最大合法 draft。

### S6. 历史 claim 的 D51 结论漏了 creating key 限定

**SHOULD_FIX** — `docs/work/2-p5.md:214,422`，`crates/deve-ledger/src/store/codec.rs:47–50`，`store/requests.rs:387–403`，`store/settlement.rs:388–416`。

相同 creating key 下，r4 给出的历史序列成立。但原文没有保留 r3 反例明确要求的同一 key 条件。

反例：

1. `K1` 留下 `[g1,t0]` 的历史 claim。
2. 初始化成功。
3. `K2` 提交 `[t0, malformed_frame]`，整笔拒绝。
4. `K2` 提交 `[tX]`。

`rejected_seen` 和 `claim_ops` 都以 creating key 隔离。`K1` 的 claim 不会保护 `K2`，第 4 步得到 `DependsOnRejectedRequest`。

**最小修复** — 明确历史 claim、后来的拒绝和依赖请求使用相同 creating key、不同 request ID，且不存在其他优先失败原因。加入不同 key 的反向测试。

### S7. `admit` 的调用路径引用错误

**SHOULD_FIX** — `docs/work/2-p5.md:203,209,422`，`crates/deve-ledger/src/store/engine.rs:182–195,350–388,426–440`。

`dag_log` 的实际写入点确实是 `:385`。但 `admit` 有两个调用点：

| 路径 | 实际位置 |
|---|---|
| 首次接收即 admitted | `deliver_bound` 的 `:184–185` |
| 待处理操作被唤醒后 admitted | `settle` 的 `:436–437` |

P5:203 声称所有 admission 都经过 `:437`，与源码不符。

两处均有 `State::Admitted` 守卫，因此 `initialized` 的定义仍然成立。

此外，owner item 4 的 `:422` 仍把两个早期检查写在 rows 3a、4a、4b 之后，与 `:209` 和实际 `init.rs:415` 冲突。

**最小修复** — 列出两个 admission 调用点。明确只有 writer 受 `3a → 4a → 4b → 4c → 5` 顺序约束。

## 三、新工作量证明的独立复核

**原文裁定为 gaps（minor）。目标上界经独立复核达到 `accepted_candidate`。**

[Myers 1986 原论文 §3、图 2](https://gi.cebitec.uni-bielefeld.de/_media/teaching/2013summer/818myers-1986-difference-algorithm.pdf#page=6)的边界处理允许路径延伸到原网格之外。以下论证直接使用 P5 的 in-grid move rule。

令

\[
n=N'\ge1,\qquad m=M'\ge1,\qquad
\Delta=n-m,\qquad
i=\frac{d+k}{2},\quad j=\frac{d-k}{2}.
\]

对实际产生点的对角线，记 snake 起点为 \(S\)，终点为 \(P=(x,y)\)，故 \(x-y=k\)。

### 1. 固定 \(j\) 的 \(J_j\) 组

当 \(k<\Delta\) 时，

\[
x=y+k\le m+k<n.
\]

所以进入下一轮的 \(k'=k+1\) 时，右移前驱可用。选择右移的起点恰为 \((x+1,y)\)。

若选择下移，因 \(k'\ne-(d+1)\)，必须满足

\[
V_d[k+2]>V_d[k]=x.
\]

由整数性，

\[
x'\ge x+1,\qquad y'=x'-(k+1)\ge y.
\]

范围也成立，因为 \(k+1\le\Delta<n\)，且奇偶性和轮次上下界符合要求。

### 2. 固定 \(i\) 的 \(I_i\) 组

当 \(k-1>\Delta\) 时，

\[
y=x-k\le n-k<m.
\]

下移前驱可用，选择下移得到 \((x,y+1)\)。

若选择右移，`k−1=d+1` 不可能，move rule 要求

\[
V_d[k-2]\ge V_d[k]=x.
\]

因此

\[
x'\ge x+1,\qquad y'=x'-(k-1)\ge y+2.
\]

两种选择均保证 \(x'\ge x,\ y'\ge y+1\)。

只要下一轮仍然执行到该位置，\(k-1>\Delta\ge1-m\) 就保证它在网格内。最后一轮在 \(k=\Delta\) 停止，不再要求访问右侧的 \(I_i\) 成员。

### 3. 链、组数与上界

可用前驱保证每个组在其实际执行区间内没有中间断点。终止只会截短链。

因此组内的 snake 匹配步在两个坐标上的半开区间分别不重叠，每组最多消耗 \(\min(n,m)\) 个匹配步。

又有 \(0\le i,j\le D\)。

- \(\Delta\ge0\) 时，\(i=0\) 强制 \(k=-d\le0\)，所以 \(I_0\) 为空。
- \(\Delta<0\) 时，\(j=0\) 强制 \(k=d\ge0\)，所以 \(J_0\) 为空。

总组数不超过 \(2D+1\)。所有访问过的对角线，包括没有产生点的对角线，合计不超过 \(\sum_{d=0}^{D}(d+1)\)。

故

\[
\boxed{
W\le\frac{(D+1)(D+2)}2+(2D+1)\min(n,m)
}.
\]

证明适用于 \(\Delta=0\)、负值、单字符中段和网格边缘。r3 的 `abbaab → bba` 虽然重复经过同一匹配边，但两次匹配属于不同组。

### 4. `W_max` 与实际成本

`diff_v1.py:55–98` 对每次对角线访问及每个成功 snake 步分别计费，计费前检查上限。没有产生点的对角线同样计费。**搜索循环的硬上限成立。**

对 `a → bᵐ` 还可以得到精确值：

\[
D=m+1,\qquad
W=m+2+\left\lfloor\frac{(m+1)^2}{4}\right\rfloor.
\]

`m=500` 时实测 `W=63252`。设置 `W_max=10000` 后，在 `(d,k)=(198,-196)` 停止，实际计费恰为 10000。

轮次表的有效数据上界成立：

\[
4\min\left\{\frac{(D_{\max}+1)(D_{\max}+2)}2,W_{\max}\right\}.
\]

`D_max=4096` 和 `16384` 时，两段中间数组加满表分别为 167,813,124 B 和 671,252,484 B。容器容量、索引、其他副本及进程开销仍须另外计算。

还有一个小限定。`W_max=0` 或预算恰在轮次边界耗尽时，最后一次进入的轮次可以没有成功计费的单位。因此搜索时间应写为 `O(1+W)`，不影响整体的渐近结论。

## 四、实际执行与外部事实核查

### Cargo 与隔离

Cargo 官方文档明确说明：

- 单独指定 `-e features` 会自动包含其他依赖边，包括 dev。
- `-e normal,build` 接近普通构建的依赖图，但官方不保证完全等价。
- 同一次调用构建多个 workspace package 会合并依赖特性。需要隔离时，应分开调用 Cargo。

依据见 [cargo tree 官方文档](https://doc.rust-lang.org/cargo/commands/cargo-tree.html#feature-unification)、[Cargo resolver](https://doc.rust-lang.org/cargo/reference/resolver.html#features) 和 [Feature resolver version 2](https://doc.rust-lang.org/cargo/reference/features.html#feature-resolver-version-2)。

本机使用 Cargo 1.97.0，离线、`--locked`，实际结果如下。

| 检查 | 结果 |
|---|---|
| `-p deve-ledger -e features -i deve-crdt` | 出现 `testkit` |
| 改为 `normal,build,features` | 不出现 `testkit` |
| `CRATE=deve-ledger`，三种产品选择 | 0 |
| 未知 package | 2 |
| 直接启用 `deve-ledger/testkit` | 4 |
| 联合选择并启用 `measurement-fixtures` | 4 |
| 联合选择但不开启该 feature | 0 |
| 联合选择尚未声明的 `engine` | 2 |
| 注入第一或第二次 Cargo 返回 101 | 2 |
| 注入缺失 crate | 3 |
| 注入任一次 `grep` 返回 2 | 5 |
| 注入特性检查输入重定向失败 | **0，误通过** |

后三类故障注入在子进程内完成。

反向树的选择合理，两个 `testkit` 负控分别覆盖直接启用和联合启用。实际退出码序列是 `2/4/4`，后两项共享特性违规码。

**产品构造器的设计原则可以接受。** 如果实现严格遵守 P5:317，`Engine::new` 在常量冻结前始终拒绝 `whole`，即使编译进 `testkit`，特性合并本身也不会令这个构造器自动使用候选参数。当前没有 `deve-core` 实现，无法据此证明将来的所有调用路径。

### Python 参考与独立验证

已从 `/private/tmp` 执行指定命令，退出码 `0`：

```text
named cases
binary <= 7: 65025
ternary <= 5: 132496
random (seed 182): 20000
```

独立检查代码从仓库外以内存方式运行，另行使用 LCS 动态规划、以插入删除次数枚举状态的搜索和两端公共长度的 slide 公式。

| 独立检查 | 结果 |
|---|---:|
| 搜索输入 | 17,959 对 |
| `Δ<0`、`Δ=0`、`Δ>0` | 6,236 / 5,510 / 6,213 |
| 单字符边界 | 962 对 |
| 未产生点的对角线 | 1,112,048 次 |
| 逐单位预算停止检查 | 34,152 次 |
| `D_max` 停止检查 | 336 次 |
| 独立 slide、裁剪、回放检查 | 43,923 组 |

均未发现距离、路径回放、两个工作量上界或硬预算计数的反例。

两个指定 mutant 均可观察：

| 情形 | 参考 | mutant |
|---|---|---|
| `W_max=5`，`z¹⁰⁰⁰` | `(2,0,5)` | `(2,2,1005)` |
| fallback 跳过 slide | `[(0,0)]` | `[None]` |

注意第二个差异位于返回元组的 `ranges`，即 `[1]`。只比较 Python 的 `trace` 字典 `[2]` 仍然检不出它。Rust 差分测试应包含两者。

### Bootstrap 及代码引用

| 核对项 | 裁定 |
|---|---|
| `crates/deve-ledger/src/store/settlement.rs:388–416`、`requests.rs:397–403` | D51 的同一 creating key 序列成立 |
| `requests.rs:345–363`、`rebuild.rs:86` | rebuild 会从 waiting 记录恢复 claim 索引 |
| `store/engine.rs:350–388,385,437` | 写入点正确，遗漏首次 admission 的 `:185` |
| `apps/deve/src/root_signer.rs:92–134` | 路径和检查成立 |
| `apps/deve/src/init/record.rs:109–149` | 路径和完整首笔记录检查成立 |
| `apps/deve/src/init.rs:415,465–468,524` | 两次早期检查、随机 request ID 的引用正确 |
| `apps/deve/src/identity_store.rs:178–191` | genesis 判定成立，P5:204 的引用终点 `194` 超出实际函数 |
| `apps/deve/src/identity_tests/initialization.rs:963–1000` | 通过底层接口注入拒绝，不能证明正常 `init` 会产生该拒绝 |

`gRoot` 的区分正确。`crates/deve-ledger/src/check.rs:142–149` 会在 binding 检查时拒绝 root 作为 grantee。B5 不保存该 op，但请求层可以保留其拒绝回执。

两配置竞争的 writer 结论也成立，前提是请求身份不同、无其他中间写入、第一笔的提交结果已确定。同一请求重发由 4a 优先处理。

Row 4c 关于 S2:173、1251 的例外、journal 保留并报告，以及取代 S2:1482 旧条件的正文均已补齐。

## 五、`Changes in r4` 逐行裁定

| P5 行号 | 项目 | 裁定 | 依据 |
|---|---|---|---|
| 521 | Owner 12(c) | **PARTIALLY RESOLVED** | `{g7}`、`AN3` 已修复，B1、S1、S2 仍在 |
| 522 | Owner 8 隔离 | **PARTIALLY RESOLVED** | 构造器方案成立，验收被 B2、B3 阻塞 |
| 523 | 工作量上界证明 | **PARTIALLY RESOLVED** | 不等式成立，存在 S3 的局部缺口 |
| 524 | `O(W)` 与预算 | **PARTIALLY RESOLVED** | 搜索硬上限成立，整体复杂度须处理 S4 |
| 525 | 两个 diff mutant | **RESOLVED** | 实测可区分，须比较 ranges |
| 526 | 768 MB | **PARTIALLY RESOLVED** | 联合测量方案合理，压力输入缩小十倍 |
| 527 | 流式后缀与阈值 | **RESOLVED** | 公式和阈值行为通过复核 |
| 528 | 历史 claim 与 D51 | **PARTIALLY RESOLVED** | 同一 key 成立，缺少命名空间限定 |
| 529 | 被拒绝的首笔请求 | **PARTIALLY RESOLVED** | 永久记录例外已明确，B4 尚未解决 |
| 530 | 竞争条件 | **RESOLVED** | writer 的三种序列已区分 |
| 531 | S2 row 4c | **RESOLVED** | 正文已覆盖两个例外、journal 和旧条件替换 |
| 532 | `Settlement` 路径 | **RESOLVED** | `store/mod.rs:58` 的导出和 P5:175 的包装关系一致 |

其余 r4 表格项目未纳入本轮复审。

## 六、未验证范围

**NEEDS_VERIFICATION** — `docs/work/2-p5.md:317–319,344–350,426–427`。

- `deve-core`、实际产品构造器、bench 的 `engine` feature 与恢复函数尚未实现。
- 未进行真实 Rust 构建、持久化恢复、进程终止、跨页并发及 RSS 测量。768 MB 目标仍待 P5-7 验证。
- 未执行 `cargo build`、`cargo clean` 或其他写入 `target/` 的命令。
- 已核对 `main` 的 HEAD、基线、两笔提交及三份候选文件。仓库生成的 diff 与审查包副本 SHA-256 一致。审查结束时工作区仍然干净。

**签署建议：先解决 B1–B4，再针对修改点复审。新的 Myers 工作量上界可以保留，无需重新选择算法。**
