# P5 spec r3: codex-reviewer's narrow re-review

> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Verbatim (`gpt-6.3-astra`, max, read-only, 2026-12-15) of `docs/work/2-p5.md` r3 at `dd0b33987` (`42427b359` + corrections), against the r2 re-review's findings and the owner's decisions on items 4, 6 and 8. Verdict: BLOCK: 2 blockers (owner item 12 (c)'s returned versions and `anchor.list`; the diff's two-step freeze isolation and its acceptance check); 19 r2 findings: 8 resolved, 11 partly. By the stop rule, the next step is the owner's.

# P5 spec r3 独立对抗性复审

**结论：BLOCK。发现 2 项 BLOCKER。**

三项 owner 决定均已落实到 r3 的主要设计中。保留 S1 原规则是可行的，bootstrap 的基本判定也成立。当前阻塞签署的是两处契约缺口。

1. `At = anchor` 的返回版本存在直接矛盾，特别是 `anchor.list`，无法同时满足 r3 和现有 S2。
2. 两阶段冻结 diff 的验收命令可以误报通过，尚不能保证正式常量冻结前的产品构建隔离。

另外，Myers 工作量上界的原证明存在确定反例，`O(W)` 时间声明不成立，两项指定负控也存在可观测性问题。总工作量不等式本身有可修复的证明思路。

## 一、审查基线与实际验证

已核对以下基线。

| 项目 | 结果 |
|---|---|
| 分支及 HEAD | `main`，`dd0b339870e7641247ff0f55808eb897a39c3d10` |
| r2 基线 | `b33ac395913a2bd4e75cfc7c8ca11b9314ae78a5` |
| 工作树 | 审查前后均干净 |
| 指定 diff | 2 个文件，383 行新增，70 行删除 |
| bundle | r3、参考脚本、实际补丁及两份既往审查记录均逐字节一致 |
| 参考脚本 | 从 `/` 使用 `python3 -I` 执行，退出码 0 |
| 独立检查 | 212,162 对输入，其中 195,344 对进入 Myers，未发现原始路径、流式裁剪、`D/W` 或阈值结果与参考脚本不一致 |

下文 `P5` 指 `docs/work/2-p5.md`，`S1`、`S2`、`P4b`、`P2d`、`P2e`、`B5` 指题目指定的对应工作项。`py` 指 `docs/research/2026-12-15-p5-diff/diff_v1.py`。`store/` 和 `text/` 分别相对于 `crates/deve-ledger/src/` 和 `crates/deve-crdt/src/`。

---

## 二、阻塞项

### BLOCKER — S7 / Owner 12(c) 的返回版本不自洽

**位置与依据** — P5:255–259、397、465；S2:1112–1126、1141、1151–1155；B5:319–321、346–352、463–466、508；`crates/deve-ledger/src/views.rs:30–32,135–150`。

r3 同时规定了三件互相冲突的事情。

- P5:256 规定读取永远返回分支投影后的 Frontier。
- P5:397 规定 repository read 返回原始 payload，并将 `identity.grants`、`anchor.list` 都列为无分支读取。
- S2:1153 明确规定 `anchor.list(branch, at, name?, P?)`。S2:1123 仅对 `identity.grants` 豁免分支可见性检查。

**反例一。** Anchor 的 payload 为 `{g7}`。按 B5，`g7` 经 `auth_deps` 引入 `tX`。

| 读取 | 应有结果 |
|---|---|
| `view.get(MAIN, anchor(A), …)` | `Xab`，分支可重用 Frontier 为 `{tX}` |
| `identity.grants(anchor(A), …)` | 必须仍能看到 `g7`，保留 `{g7}` |

统一返回 `{tX}` 会丢失治理操作。统一返回 `{g7}` 又会让分支读取和普通 command base 的复用失败。

**反例二。** 取 B5 的 `AN3`，其 payload 为空。`anchor.list(MAIN, anchor(AN3))` 按指定版本应列出空集。P5:255 却要求第一页取得 repository DAG 当前 heads。若此时已经有 `AN3`，两个解释给出不同结果。即使第一页正确使用 repository cut，该 cut 含治理 head 时，按现有 S2:1123 复用 `frontier_ref` 仍可能得到 `UnknownBase`。

**影响** — 同一读取的分页、返回 Frontier、重用及重建后的结果无法唯一确定。该差异直接进入 P6 的公开协议。

**最小修复**

- 明确分支读取返回 `heads_L(view(closure_L(F), branch))`，先做闭包和可见性投影，再取极大元。
- 明确 `identity.grants` 和 `anchor.list` 使用 repository cut。后者保留 `branch` 参数，说明它是 Anchor 的过滤条件，并相应修订 S2:1123。
- 只有 `At = tip` 才在第一页取得当前 repository heads。其他 `At` 固定其解析出的版本。
- 明确 repository cut 的 `frontier_ref`、Anchor 分支不匹配规则及 `view.inclusion` 所使用的闭包。
- 增加 `{g7}`、`AN3`、第一页后追加 Anchor、重建及返回版本再次使用的联合测试。

### BLOCKER — S11 / Owner 8 的两阶段冻结缺少有效隔离

**位置与依据** — P5:68、288–289、319、332–352、365、390、416；`Cargo.toml:1–6`；`apps/deve/Cargo.toml:13–19`。

算法先签署、常量经 P5-7 校准后再签署，这个顺序合理。问题在于 P5:350 的验收命令无法证明其声称的性质。

```bash
! cargo tree --locked -p deve -e features --prefix none |
  grep -q '^deve-core feature "testkit"'
```

有三个独立缺口。

1. 开启 `pipefail` 后，`cargo tree` 自身失败也会被外层 `!` 反转成成功。
2. `grep -q` 找到匹配后提前关闭管道，生产者可能以 `SIGPIPE` 退出，整个管道再次可能被反转成成功。
3. 单独检查默认配置的 `-p deve` 无法覆盖实际联合构建。P5-7 明确要求 bench 启用 `deve-core/testkit`。Cargo 在同一次构建多个 workspace package 时会合并普通依赖的 features。

我用本机 zsh 在内存中模拟了前两种管道，生产者退出 101，以及持续输出匹配内容，都得到验收退出码 0。这里没有伪称已经构建尚不存在的 `deve-core`。

相关行为见 [zsh 的管道与 PIPE_FAIL 规则](https://zsh.sourceforge.io/Doc/Release/Options.html#Scripts-and-Functions)、[Cargo 的 feature 合并规则](https://doc.rust-lang.org/cargo/reference/resolver.html#features)和 [cargo tree 的官方说明](https://doc.rust-lang.org/cargo/commands/cargo-tree.html#feature-unification)。

**影响** — `#[cfg(feature = "testkit")]` 只控制该 API 是否被编译，无法限制调用方身份。若候选常量能通过产品入口产生持久回执，同一个 `method_version` 可能对应不同的永久结果。当前没有证据表明这种错误回执已经存在。

**最小修复**

- 产品构建与校准构建分别调用 Cargo，明确允许的产品构建组合，至少覆盖默认配置及 `--no-default-features`。
- 验收检查必须在 Cargo 失败时失败，完整消费输出，同时确认 `deve-core` 存在且其实际 features 不含 `testkit`。
- 正式常量提交前，产品的 `whole` 入口即使发生 feature 合并也不能使用候选参数。注入参数的路径明确限定为测试和校准路径。
- 增加主动启用 `testkit`、依赖图命令失败、联合构建三个负控。

`method_version` 升级、owner 批准、S2 erratum 和旧回执原样返回的规则本身成立。

---

## 三、Owner 8(a) 的算法与资源边界

### SHOULD_FIX — 工作量上界的原证明被网格边界反例推翻

**位置与依据** — P5:280、285；py:41–70、175–181。

r3 断言同一对角线上，轮次 \(d\) 的起点一定超过轮次 \(d-2\) 的最远点，因此不同轮次的 snake 不重叠。

**确定反例**

```text
a = abbaab
b = bba
p = s = 0
```

直接追踪原脚本得到：

| d | k | snake 起点 | 终点 |
|---:|---:|---|---|
| 1 | 1 | `(1,0)` | `(4,3)` |
| 2 | 0 | — | `(2,2)` |
| 2 | 2 | — | `(5,3)` |
| 3 | 1 | `(3,2)` | `(4,3)` |

第 1 轮与第 3 轮重复匹配了 `(3,2) → (4,3)`。

原因是第 2 轮的 `k=2` 已抵达 `y=M′`，不能继续向下。下一轮只剩较短的另一条前驱路径。

此例仍然得到 `D=3, W=15`，满足所写上界 31。

**原证明状态为 `rejected`。** [Myers 1986，§3、图 2 及其边界处理](https://gi.cebitec.uni-bielefeld.de/_media/teaching/2013summer/818myers-1986-difference-algorithm.pdf#page=6)允许搜索进入原编辑网格外的区域，并在那里禁止匹配。r3 的 in-grid 规则改变了这个边界条件。

**最小修复** — 保留不等式，替换证明。以下是候选论证，仍应独立复核。

令 \(n=N'\)、\(m=M'\)、\(\Delta=n-m\)，并令

\[
i=(d+k)/2,\qquad j=(d-k)/2
\]

分别表示删除数和插入数。

- 对 \(k\leq\Delta\) 的点，按固定 \(j\) 分组。只要 \(k<\Delta\)，就有 \(x\leq m+k<n\)，因此向右前驱必可用。下一点的 greedy 起点至少达到该前驱右移后的位置。
- 对 \(k>\Delta\) 的点，按固定 \(i\) 分组。此时 \(y\leq n-k<m\)，向下前驱必可用，得到对称的单调性。
- 每组内两个坐标沿处理次序单调，整个组的匹配步数至多 \(\min(n,m)\)。
- 两侧合计最多 \(2D+1\) 组。若 \(\Delta\geq0\)，右侧没有 \(i=0\) 的组。若 \(\Delta<0\)，左侧没有 \(j=0\) 的组。

再加上每轮至多 \(d+1\) 个有点的 diagonal，就得到

\[
W\leq \frac{(D+1)(D+2)}2+(2D+1)\min(n,m).
\]

空中段不运行 Myers，最后一轮提前终止也不会增加计数。我的独立枚举同时检查了该分组的单调性，未发现反例。

另须将 `a zⁿ b → c zⁿ d` 的 `W=2n+11` 限定为 \(n\geq1\)。`n=0` 时脚本实际给出 `D=4, W=9`。

### SHOULD_FIX — `O(W)` 时间声明错误，预算也不是实际工作的硬上限

**位置与依据** — P5:280、285–286、319；py:39–70、121–132。

取 `a → bᵐ`，两边无匹配，令预算允许搜索完成。

\[
D=m+1,\qquad W=2m+2.
\]

实际运行 `m=500` 得到 `D=501, W=1002`。

但脚本仍枚举每轮的所有候选 diagonal，并保存完整轮次。大量没有可用前驱的 diagonal 没有计入 `W`。总循环及轮次保存成本为 \(\Theta(m^2)\)。

此外，`W` 在整条 snake 之后检查。对于 `a z¹⁰⁰⁰ b → c z¹⁰⁰⁰ d`，设置 `W_max=4`，实际可在 `d=2,k=0` 时累积到 `W=1005` 才退出。

**影响** — 根据 `W_max` 推算 CPU 上限和单次 writer 占用时间会低估成本。

**最小修复**

- 搜索及保存轮次按 \(O((d_{\rm stop}+1)^2+W)\) 给出安全上界。
- 分开说明裁剪、中段展开、回溯、slide 和回放成本。
- 保留现有计数语义，注明检查点允许最多一条 snake 加当前点的超额工作。
- P5-7 记录 `d_stop`、实际 `W_used` 和 fallback 原因。退化输入的返回 `D=0` 不能充当真实编辑距离，fallback 的 `None,None` 也无法支持测量。

### SHOULD_FIX — 两个指定 diff 负控无法通过现有输出可靠检出

**位置与依据** — P5:283、307–309、404；py:16–23、59–69、121–132；S2:684–692、1478；`docs/research/2026-12-15-p5-study-codex.md:946–965`。

**负控一：fallback 跳过 slide。**

真正进入 fallback 时，两段都非空。最长公共前缀和后缀已经移除，因此两段的首字符不同，尾字符也不同。

向右滑动要求首字符相等，向左滑动要求尾字符相等。这个 fallback hunk 没有其他合法起点。

所以跳过 fallback 的 slide 不会改变最终 splice、目标 ID、决定或详情。独立枚举的 13,314 个强制 fallback 小样例均符合这一结论。

**负控二：把 `W` 检查移到 snake 前。**

若仍然先计当前点，snake 中发生的超额可能直到下一次检查才被发现。由于裁剪后末字符不同，终点也不会由非空 snake 抵达。两种实现可以返回完全相同的 fallback 结果。

我检查了 2,946 对非退化二元输入、76,308 组预算组合，没有发现参考脚本返回值可以区分这个 mutant。

**影响** — P5:404 要求每个负控都有失败测试。现有验收条件可能迫使实现人为改变正确行为，或者使用没有验证实际差异的测试。

**最小修复**

- 在测试接口暴露 fallback 原因、触发轮次、`k`、实际 `W`，必要时记录 slide 阶段是否执行。
- 用跳过可滑动的普通 hunk 替代无效的 fallback 输出负控。例如 `aab → aaab` 的原始位置为 2，规范化位置为 0。
- 保留 LF 的目标 ID 测试。

### NEEDS_VERIFICATION — 内存数字成立，768 MB 目标仍未证明

**位置与依据** — P5:286、317–322、391；S2:982；P2d:540、545；`text/egwalker/store.rs:268–276`。

[Rust 官方文档](https://doc.rust-lang.org/std/primitive.char.html#validity-and-layout)确认 `char` 固定占 4 字节。按照 r3 的密集轮次表计算，使用十进制 MB。

| 项目 | `D_max=4096` | `D_max=16384` |
|---|---:|---:|
| 轮次表 `4(D+1)(D+2)/2` | 33,579,012 B | 536,969,220 B |
| 两段 `char` 数组保守上界 | 134,234,112 B | 134,283,264 B |
| 合计 | 167,813,124 B | 671,252,484 B |
| 距 768,000,000 B 余量 | 600,186,876 B | 96,747,516 B |

因此 r3 的约 34 MB、537 MB、135 MB 均正确。这里还没有计算容器开销、回溯、原始 draft、两个版本的 replica、缓存、树、redb 和事务。

一个具体压力场景是 `a¹⁶⁰⁰⁰⁰⁰⁰ → b¹⁶⁰⁰⁰⁰⁰⁰`。若 `D_max=16384` 且 `W_max` 足够大，能够填满该轮次表。若同时持有两份独立的 kernel `char` 文本及两个中段，仅这几项就达到 **792,969,220 B**。

这是条件性容量反例，尚无 P5 实现的 RSS 实测。

**最小修复** — P5-7 增加无匹配、两份副本同时驻留、轮次表接近填满的联合场景。16 MiB 是整个请求的界限，正式命令样例应给其他字段留空间。按阶段测峰值时使用隔离进程或明确的分阶段计量，因为 [Linux 的 `VmHWM`](https://docs.kernel.org/filesystems/proc.html) 是进程生命周期内的峰值。

### 已确认的 diff 行为

在给定 `D_max/W_max` 后，6b 的原始 diff 步骤具有确定性。

| 步骤 | 核查结果 |
|---|---|
| Unicode scalar 输入、先前缀后后缀 | 成立 |
| 空中段、单侧为空 | 与脚本一致 |
| `abs(N′−M′)>D_max` | 正确，等号允许继续 |
| in-grid 前驱、搜索顺序 | 与脚本一致 |
| tie-break | 前驱 `V[k−1]=V[k+1]` 时删除。须注意移动后横坐标相等时可能选择插入 |
| `W` 检查 | 当前点和 snake 均计数，严格 `>`，在终点检查之前 |
| 回溯与 hunk 合并 | 与脚本一致 |
| fallback | 替换整个中段，会丢失中间 ID，也会改变冲突判定 |
| S2 slide | 规范要求存在，Python 参考未执行 |

`ab → ba` 确实得到 `[(0,1,""),(2,0,"a")]`，在 `C=Xab` 时通过 S2 的两个检查。`aa → bab` 的 tie 反例也成立。

**流式后缀裁剪的数学含义正确。** 建议把 P5:277 实现公式明确写为

\[
r=\min(N-p,M-p),
\]

从 `B[N-r:]` 和 `draft[M-r:]` 同步正向扫描，相等时累计连续长度，不等时清零。最终累计值即为 `s`。这样也避免 Rust 无符号计算 `N-(M-p)` 时在 `N<M-p` 下溢。

py:123 会在 pre-check 之前切出中段。它可以作为结果参考，不能证明 Rust 的流式内存性质。py:205–224 的阈值例子目前也只是打印，建议改为断言。

---

## 四、Owner 4(b) 的 bootstrap 契约

### SHOULD_FIX — 历史 claim 的“blocks nothing”与 D51 冲突

**位置与依据** — P5:208、386；S2:187、199–212、409–416；P2e:81–97；`store/settlement.rs:388–416`、`store/requests.rs:397–403`。

r3 对旧 `[g1,t0]` 请求本身的状态转换写对了，但低估了这个遗留 claim 的后续影响。

取相同 creating key、不同 request ID。

1. P5 之前，A 提交 `[g1,t0]`，缺少 `c0`，留下 claim。
2. 升级后，A 重发得到 `NotInitialized`。
3. 新请求 `[g1]` 初始化成功。
4. A 再次重发得到 `InitLedgerNotEmpty`，旧 claim 仍然存在。
5. 请求 B 提交 `[t0, malformed_frame]`，整笔拒绝，`t0` 进入 `rejected_seen`。
6. 请求 C 提交依赖 `t0` 的 `[tX]`。

B5:463–465 给出了这些依赖关系。由于 A 的 `claim_ops` 仍包含 `t0`，D51 的 `!requests::claimed(...)` 条件不成立，C 仍可得到 `waiting`。没有这个遗留 claim 时，此处可以得到 `DependsOnRejectedRequest`。

旧 claim 还会继续占用 `(key, ID)`，其 `request.status` 保持 `waiting`。`request abandon` 只移除客户端材料。

**影响** — 历史 claim 可以永久改变其他请求的判断。

**最小修复** — 将“blocks nothing”限定为“不阻止新的合格 bootstrap”。保留 D51 的既有语义，明确其长期影响，并增加上述序列在重启及 `rebuild_derived` 后的测试。

### SHOULD_FIX — 首笔拒绝后的恢复需要明确修改 P4b 的永久记录契约

**位置与依据** — P5:204、209–223、386、417；P4b:83、103、114、148–154、181；`apps/deve/src/init.rs:406–439,499–535`；`identity_tests/initialization.rs:672–705,963–1000`。

P4b 规定 `init.request` 是永久标记，匹配的拒绝回执保留原记录，`init` 不会重新生成首笔请求。第 181 行对丢失账本情形下删除记录还有独立证据要求。

r3 把删除记录后生成新请求作为拒绝恢复路径，但其 amendment 只承诺修改 store rule 和 genesis rule。

现有测试也不能证明这条恢复路径。

- `initialization.rs:672–705` 两个分支均先成功初始化，随后删除记录，验证不能重新授予。
- `:963–1000` 使用低层接口在冻结请求的 digest 下塞入其他坏帧，验证已存在拒绝回执的处理。
- `init` 自己构造并验证的首笔 grant 经过 `root_signer.rs:92–134`、`init/record.rs:109–149` 的约束。尚未发现正常构造过程可自然产生上述坏帧。

B5 的 `gRoot` 则提供了真实产品 signed-entry 层反例。它符合 genesis 的外形与签名检查，随后因 `Malformed{grantee}` 被拒绝。这里应区分 B5 不记录该 op 和请求层记录拒绝回执。

**影响** — 实现者可能把测试注入误当作正常 `init` 的可达路径，或者错误放宽已有恢复保护。

**最小修复**

- 将 P4b 永久标记、terminal refusal 和恢复例外一并列入 dated amendment。
- 明确仅在核实同一实例、同一冻结请求的 terminal rejection 且仍未 initialized 后，才允许专门的恢复动作生成新 request ID。
- 分开测试真实产品入口的 rejected genesis，以及通过注入验证的 `init` 冻结回执恢复。
- 补充恢复后成功提交、重启后旧请求仍返回原拒绝的断言。

### SHOULD_FIX — 双配置竞争的结论少了成立条件

**位置与依据** — P5:209、220、386；P4b:124、317；`identity_tests/initialization.rs:541–612`。

当前测试实际覆盖两个序列。

- A 持有独占 store 时，另一配置先得到 `StoreLocked`。
- A 发布冻结记录后被终止，B 初始化成功，A 恢复时得到 `InitLedgerNotEmpty`。

它没有验证两个已冻结请求同时交给 host writer 的行为。

另外，首个 bootstrap 请求若被拒绝，`dag_log` 仍为空，第二个不同请求仍然有资格结算。r3:209 的无条件“第二个得到 `InitLedgerNotEmpty`”不成立。

**最小修复** — 将结论限定为首个请求成功提交且两个请求 ID 不同。加入 writer 串行处理的成功/成功、拒绝/成功，以及相同请求重发三个序列，分别检查重启后的持久状态。

### SHOULD_FIX — S2 row 4c 需要同步修订状态分类和既有 erratum

**位置与依据** — P5:175–176、195–206、386、416；S2:158–175、1251、1479–1482。

writer 的新优先级正确：

```text
3a → 4a → 4b → 4c → 5
```

但 S2:173 明确说 rows 1–5 不依赖状态，第 1251 行又规定根据状态作出的拒绝应记录为 terminal。新的两个 bootstrap 拒绝都依赖 `dag_log`，同时要求不记录。

此外，S2:1482 仍保留旧的“没有 op、request record 或 claim”条件。

**最小修复** — 在同一份 S2 erratum 中明确 supersede Q-P4b-7 的旧条件，并把 row 4c 标成依赖状态、非 terminal、不记录、每次重判的例外。补齐该行的 journal 行为。

P5:386 也应区分 writer 的顺序与 `init` 的早期检查。`init.rs:415` 发生时首笔请求甚至尚未生成，无法位于该请求的 4a/4b 之后。

### NICE_TO_HAVE — `Settlement` 的路径和包装类型需要统一

**位置与依据** — P5:168、205、242；`crates/deve-ledger/src/lib.rs:44–78`、`store/mod.rs:58`、`tests/settlement/random.rs:38–48`。

实际公开类型为 `deve_ledger::store::Settlement`。P5:168 同时给出 `Result<CommandSettlement>`，尚未说明它如何携带新增的两个 `Settlement` 变体。

建议明确包装关系，并将“P2e suite unchanged”限定为原有行为和断言不变。新增枚举变体确实需要修改穷尽匹配。

`InitLedgerNotEmpty` 经 `SubmitError` 映射、`NotInitialized` 经 `init.rs:534` 的其他结果分支返回 `InitError::Settlement`，这一方案能够保持 `init.rs:527–531` 不变。

### 已逐项核对 P4b 测试表

| 契约或测试 | 裁定 |
|---|---|
| `initialized()` | 成立。S1:130、`store/engine.rs:350–387,436–437` 证明首次 admission 与 wake admission 都写入 `dag_log` |
| `identity_empty()` | 应保留原含义。`store/identity.rs:99–108` 及 `tests/integrity/checks.rs:198,266` 支持这一点 |
| bootstrap eligibility | 成立。非空、每帧均为有效根签名 Grant、两个依赖集为空，与 `identity_store.rs:178–191` 一致 |
| `entries.rs:54–76` | 结果不变。两个 genesis 同笔提交、重发、digest 冲突、新 ID 的非空库拒绝均成立 |
| `cuts.rs:210–248` | 必须按 r3 改写。parked delivery 仍会令旧 `identity_empty` 为假，另两个被 4c 拒绝的请求不会留下记录 |
| `initialization.rs:222–248` | 结果不变。已投递并 admitted 的 genesis 足以初始化 |
| `initialization.rs:560–612` | 原测试结果不变，不能替代新的 writer 竞争测试 |
| `initialization.rs:690–705` | 结果不变。两个分支已有 admitted op |
| `initialization.rs:618–650` | 结果不变。`LedgerLost`、`InitInstanceMismatch` 在空库判定前发生 |
| `initialization.rs:91–92` | test double 必须同步改用新谓词 |
| adopt mode | `init.rs:270–272,394–401` 仍只打开并读取身份。没有 admitted op 的 adopted store 应继续受 4c 约束，peer delivery 保留原 B5 路径 |

---

## 五、Owner 6：保留 S1 的隐藏顺序

### SHOULD_FIX — `order_in_slot` 的触发条件覆盖正确，但“精确且绝不多调用”过强

**位置与依据** — P5:154–161、290、308–309、388；S1:219–232、677、680、684；`text/reference.rs:226–235,257–264,650–663,716–746`。

设 \(V_B,V_C\) 为两个版本的可见 `CharId` 集合。对每个 \(x\in V_C\setminus V_B\)，需要确定它位于 B 的哪个 gap。按 C 完整顺序，在 \(x\) 前出现的 B 可见字符数即为该 gap 的坐标。

这里的“新字符”必须包括被 Undo 恢复、在 B 不可见而在 C 可见的旧 ID。

按照仅使用可见序列确定位置的模型，r3 的 mixed-slot 条件成立。

- 没有新可见字符，无须分配内部 gap。
- 没有隐藏目标，相关内部 gap 的两个旧端点仍可见。
- 只有外部 gap，无须按内部插入位置拆分。
- 同时有隐藏目标和新可见字符，内部 gap 的归属可能依赖完整顺序。

但该条件不能证明每次调用都在信息上必需。

**反例** — 同一个 `Insert` 写入 `aXb`。隐藏 `X` 后得到 B=`ab`，随后恢复 `X` 并隐藏 `b`，得到 C=`aX`。请求删除 B 的 `[0,2)`。

该 slot 符合 r3 的触发条件。然而 `X` 和 `b` 是同一个 insert 的连续 offset，`X` 必然在 `b` 前，可以直接判定内部 gap 为 1。

[原始 FugueMax 论文 §5.3](https://arxiv.org/pdf/2305.00583#page=8)的完整顺序及仓库 `ReferenceText` 的实现支持保留隐藏字符的相对顺序。

**影响** — 若把“精确”理解为理论上最少调用，负控会约束过度。多个 splice 共享 slot 时，还可能重复支付完整顺序重建成本。

**最小修复** — 将条件定为规范规定的充分、保守调用范围。明确新字符按可见 ID 差集定义，按 slot 去重，并将同一 insert offset 优化留给实现。增加 Undo 恢复旧 ID 的反例向量。

### NICE_TO_HAVE — `ReferenceText` 比较契约可测试，但现有生成器不包含镜像

**位置与依据** — P5:158–159、308、359、459；`docs/research/2026-12-05-s1-record-vectors/gen_record_vectors.py:1006–1020`。

`ReferenceText` 内部确实保存包括隐藏字符的 `order`，也提供内部可见性判定。通过同模块单元测试或仅测试用途的访问器，可以独立验证 slot 中的 `(CharId, visible)`。无需向生产接口公开参考实现的内部结构。

但 S1 的现有生成器只写出了 X2，不能直接提供 r3 所说的镜像向量。P5:359 又要求新向量使用独立集合。

**最小修复** — 明确 X2 继续由既有集合提供，镜像、成功对和共享锚点拒绝由 P5-0 新生成器产生。新生成器应从完整顺序计算范围，避免手填预期范围。

### 回执字节复核

保持 X2 的其他字段及 ops 不变，我独立重算了三种 overlap 详情。

| 情形 | overlaps | `detail_bytes` | fingerprint 前缀 |
|---|---|---:|---|
| `C₀=abde` | `[2,3)` | 21 | `a6c25913ec3b1118` |
| X2，`C₁=abXde` | `[2,2), [2,3)` | 34 | `2930633821454dfe` |
| 镜像 | `[2,3), [3,3)` | 34 | `433d01350e28c5f4` |

这验证了 r3 保留原规则所要保留的信息。共享锚点时，`intruding_C` 仍按 S1:232 仅归属第一个包围它的 hunk。

`tests/store_codec.rs:346–357,423–425` 的现有 19 条向量门槛可以保持，已有持久回执应继续通过 4a 返回原字节。

---

## 六、其他 r2 遗留项及新增契约

### SHOULD_FIX — S2 的 parked 解释仍可能掩盖实现缺陷

**位置与依据** — P5:177、183、229、242、377；B5:222–224；`crates/deve-ledger/src/rules.rs:106–129`；`store/settlement.rs:306–340`。

r3 增加了签名前完整依赖检查，解决了 r2 的主要反例。但第 183 行将“存在失败祖先”当作 parked 的充分解释，仍然过宽。

**反例** — A 的某个 occurrence 被 copy-refused，但该 `OpId` 已经 admitted。B 只依赖 A。若实现缺陷令 B 被留在 parked，r3 可以用前面的 copy refusal 解释它，尽管 B 的依赖实际上已满足。

同样，直接依赖已记录 rejection 应为 `DependsOnRejected`，直接依赖 held 应为 `DependsOnHeld`。两者都不能直接解释 `MissingDependency`。

**影响** — 应停止 handle 的缺陷可能被结算为普通永久拒绝。

**最小修复** — 在 fixpoint 后沿实际 missing/parked 依赖反查，直到真正缺失且由失败 occurrence 导致的 ID。已 admitted 的同 ID、已有记录的 rejection 和 held 不得充当缺失原因。补上无关失败、已有 admitted 副本及错误 parked 三个注入测试。

另将 P5:229 的“仅保存第一个失败详情”与第 183 行的按 occurrence 判断统一，区分首个 hold 和后续优先级更高的直接拒绝。

### SHOULD_FIX — S6 的位置与记录资格已明确，Anchor message 的稳定错误码仍未冻结

**位置与依据** — P5:109–126、296、303、379；S2:817、931、1279–1281；B5:57、177、180；`crates/deve-ledger/src/decode.rs:214–218`。

已确认以下新增规则符合现有约束。

- `ROOT`、`TRASH` 作为四类 tree command 的 `node`，在 decode 返回 `ReservedNode`，不记录。不能扩展为禁止它们作为所有 `dst`。
- Anchor name 允许 U+0000，message 上限为 16,384 个 UTF-8 字节。
- control 请求先检查 containment 和 B 的目标，再做授权、G9 和 preview。符合条件的 `ClockUnavailable` 优先于 preview refusal。
- `ClockUnavailable` 仍须满足 S2:817 的候选条件。存在可用零期限 grant 时不能仅因缺时钟而拒绝。
- redo 从 unplaced 恢复到 live 的测试符合 S2:883–887。

剩余问题是超长 Anchor message 在 command 参数层究竟返回哪个稳定错误码。B5 的 frame decoder 有 `Malformed{message}`，S2 的参数错误则有 `InvalidParams`。二者对应不同层级。

**最小修复** — 直接指定 command 层的稳定 code、JSON-RPC code 和 field detail。建议采用 `InvalidParams`、`-32602`，保留 B5 的原始 frame 规则。补齐第 303 行引用的实际优先级表，并明确 `tree.rename(ROOT, invalid_name)` 等同时有两个参数错误的选择顺序。

### SHOULD_FIX — `next_base` 的请求级返回已明确，目标投影需要精确定义

**位置与依据** — P5:32、257、259；S2:608–621、852–855、1154。

请求级契约已解决 r2 的主要问题。

| 方法 | 返回值 |
|---|---|
| 文本、树、跨 DAG control | 完整 `heads_L(B ∪ ops)` |
| `anchor.create` | 原 `B` |
| 零操作成功 | 原 `B` |
| alias put/remove | `None` |

跨 DAG undo 的 `u₁,u₂` 都保留，重发也从原始请求及 receipt 重建。

但 P5:257 的“restricted to one DAG”可能被实现为直接过滤最终 Frontier。例如 `{e1}` 通过闭包包含创建文档的树操作 `c0`，直接过滤 `{e1}` 得到的树投影却为空。

**最小修复** — 明确目标投影先恢复完整闭包及分支视图，再限制目标 DAG，最后按调用目的取相应的 L heads 或 R heads。保留 `e1` 的下一组文本 parents 为 `{e1,tX}` 的测试。

### NICE_TO_HAVE — ADR 0024 的措辞修订应进入 P5-0 文件清单

**位置与依据** — P5:61、359、395、418；`docs/adr/0024-remote-client-mode.md:73–78`。

r3 对 `committed_after` 的集合解释及时间解释的代价已经充分说明。早于快照提交、与快照并发且不在闭包中的 op 仍会归入该集合，branch visibility 另行判断。

剩下的是交付清单不一致。P5:418 要求修改 ADR，P5:61 的 P5-0 文件列表没有列出它。

**最小修复** — 将有条件的 ADR 0024 wording erratum 加入 P5-0，并在客户端契约里保留独立的 branch visibility 条件。

### SHOULD_FIX — S14 的 warm 与 stale 验收仍不足以证明指定路径实际发生

**位置与依据** — P5:247–249、313–315；P2d:188–190；`crates/deve-ledger/tests/hot/a3.rs:12–30,143–148`。

warm 检查新增零 trusted replay 和零 log read，已经能抓住指定的 forced-cold mutant。

但当前测试没有明确要求 `hot_hits` 或对应的 engine view hit。冷路径的错误实现若直接绕过计数，仍可能得到两个零值。

此外，P5:248 要求每次 commit 后更新相关 entry。仅在两次 append 之间增加一次 foreign commit，不能保证产生 stale entry。它有可能已被正常更新。

**最小修复** — 加入正向命中计数，明确区分 judging 与 view 的计数。stale 场景使用保存的旧 B 或明确制造版本不匹配，并断言确实走了预期路径。首次固定 cold/stale 计数前先检查计数与预期输入规模的关系。

---

## 七、r3「Changes in r3」逐项裁定

以下按 P5:458–476 的全部 19 行评价。`RESOLVED` 表示本次规范层面的既往问题已解决，不代表未来 Rust 实现已经验收。

| r2 finding | 裁定 | 依据 |
|---|---|---|
| B3 / Owner 4 | **PARTIALLY RESOLVED** | 初始化谓词、入口和优先级成立。历史 claim、拒绝恢复及竞争仍需修正 |
| B1 / Owner 6 | **PARTIALLY RESOLVED** | S1、X2、持久字节问题已解决。精确触发声明和向量来源仍需收紧 |
| S11 / Owner 8 | **PARTIALLY RESOLVED** | 原始 diff 的确定性已落实。冻结隔离、证明、时间声明与负控仍有缺口 |
| S11 measurement | **PARTIALLY RESOLVED** | 测量计划已加入，峰值、常量和 fallback 工作量尚未验证 |
| S2 | **PARTIALLY RESOLVED** | 签名前依赖检查正确，失败祖先仍不足以解释实际 parked 状态 |
| S4 | **RESOLVED** | P5:109–122 已分离字段边界、原始 digest 与严格版本解码 |
| S6 | **PARTIALLY RESOLVED** | 保留节点和控制顺序已解决，Anchor 参数错误码及实际优先级表仍缺 |
| S7 | **PARTIALLY RESOLVED** | 分支读取复用示例成立，repository read 与 `anchor.list` 契约冲突 |
| S8 | **RESOLVED** | 集合与时间语义的成本、ADR 修订及测试均已列明 |
| S12 | **PARTIALLY RESOLVED** | P5:230、318 已包含百万次成功插入、重复 missing 和释放边界，缺 P5-7 证据 |
| S14 | **PARTIALLY RESOLVED** | 主要零计数及负控已补，命中和 stale 路径证明仍不足 |
| V1 | **PARTIALLY RESOLVED** | 驻留树明确为增长成本，联合峰值及多分支测量仍待执行 |
| R2-1 | **RESOLVED** | P5:242 允许 trial touched hot entry 缺失，符合 `tests/hot/lifecycle.rs:120–139` |
| R2-2 | **RESOLVED** | P5:150、302 将单 run 限定到无碎片样例，其他结果规范化后比较 ID、值和作者 |
| R2-3 | **RESOLVED** | P5:248–252、259 保留普通存储错误类别、共享停止、已提交回执以及不发布事件 |
| R2-4 | **RESOLVED** | P5:359 保留 19 个旧向量，新集合独立测试 |
| R2-5 | **PARTIALLY RESOLVED** | 请求级返回类型和跨 DAG 保留已解决，派生投影仍有两种解释 |
| R2-6 | **RESOLVED** | `Cargo.lock` 全局排除 `similar` 消除了原 bench 例外冲突。正常读取失败仍应单独处理 |
| R2-7 | **RESOLVED** | P5:142 保留 `rebuild_derived -> Result<()>`，兼容 `store/rebuild.rs:25–54` 和 `tests/crash/cases.rs:161–170` |

**合计：8 项 RESOLVED，11 项 PARTIALLY RESOLVED，0 项 NOT RESOLVED。**

## 八、审查边界与签署建议

本次没有重新审查 r1/r2 已通过且 r3 未触及的架构决定，也没有重新选择 owner items 4、6、8 的方案。

以下内容仍未验证。

- 尚未实现的 Rust `deve-core`、`order_in_slot`、独立 command oracle 及真实产品构建图。
- P5-7 的实际校准、完整命令峰值、Linux cgroup、吞吐、时延及 768 MB 目标。
- 新 bootstrap writer 的真实竞争、重启及故障注入。现有代码的对应路径已静态核对。
- Python 参考以外的完整多 hunk slide、CRDT 目标 ID、最终 conflict detail 和签名回执差分。
- 工作量上界替代证明的独立数学复核。

建议 r4 首先消除 S7 的公开版本矛盾，并让正式 diff 的冻结隔离具备真正会失败的验收条件。其余修复可在不改变三项 owner 决定、S1 原规则和既有持久化格式的前提下完成。

全程只读，未修改仓库或 bundle。

VERDICT: BLOCK
