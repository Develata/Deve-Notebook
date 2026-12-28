# P5 spec r2: codex-reviewer's re-review

> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Verbatim (`gpt-6.3-astra`, max, read-only, 2026-12-15) of `docs/work/2-p5.md` r2 at `b33ac3959`, against r1's findings. Verdict: BLOCK (second blocker round): 3 blockers on owner items 4, 6 and 8; of r1's 21 findings, 10 resolved, 11 partly; 7 new should-fixes or nits. By the stop rule, the next step is the owner's.

**BLOCK。r2 仍不具备签署条件。** 原来的事务回滚、损坏处理和逐字符事件展开问题已经得到实质修复，但仍有三项阻塞签署，其中一项由 r2 新增的 diff 方案引入。

| 阻塞项 | 原因 |
|---|---|
| B3 · Owner 4 | 4(a) 的恢复办法会丢失 primary data，且在合法状态下根本无法重新初始化。4(b) 遗漏了现有初始化路径和契约的修改成本。 |
| B1 · Owner 6 | 两种回执的字节变化已正确说明，但推荐方案损失的信息仍被低估。 |
| S11 · Owner 8 | 新增的 diff 方案没有冻结能决定接受、拒绝和永久 OpId 的算法行为，且未纳入必要的 S2 erratum。 |

已核实审查基线为 `main@b33ac395913a2bd4e75cfc7c8ca11b9314ae78a5`。证据包中的原审查、r2 和 diff 与仓库对应内容一致。审查前后工作树均干净，全程只读。

下文 `P5` 指 `docs/work/2-p5.md`，`S1`、`S2`、`P2d`、`P2e`、`P4b`、`B5` 分别指 `docs/work/` 下对应的 `2-s1.md`、`2-s2.md`、`2-p2d.md`、`2-p2e.md`、`2-p4b.md`、`1b-b5.md`。`store/` 指 `crates/deve-ledger/src/store/`。已按要求优先采用 errata。

## 一、阻塞项及 Owner 选项审查

### B3 — PARTIALLY RESOLVED

**BLOCKER** — P5 §P5-4:176、§Boundaries:295、§Owner 4:317–320 — `docs/work/2.md:33–38`、S2:206–212,416,1482、P4b:77,107–114,126–132,144–154,338。

r2 正确识别了原来的 recoverability gap。两个选项仍未完整交代后果。

#### 4(a) 的恢复操作存在直接反例

构造以下状态。

1. `init` 已持久化 `init.request`，但首笔 Grant 尚未发送。
2. 另一配置通过产品入口提交 `[t0]`。按 B5:463–464，缺少 `c0`，留下 waiting claim。
3. 此时没有 admitted op，重新执行 `init` 会遇到 `InitLedgerNotEmpty`。
4. 按 r2 建议删除 store，再运行 `init`。

第四步得到 **`LedgerLost`**。

实际代码在 `apps/deve/src/init.rs:244–258,274–285`。只要已有冻结记录，初始化就要求原 store 存在，且只能打开，不能重新创建。`apps/deve/src/identity_tests/initialization.rs:717–735` 已有直接验证该行为的测试。

同时，`init.request` 和 pin 位于 store 外的可信配置目录。即使没有冻结记录，删除 store 也会丢失 claim、拒绝回执、`rejected_seen`，以及可能存在的非 admitted 状态。这些都属于计划明确列出的 primary data。

因此，“没有 admitted op 就没有有价值的数据”和“删除后重新 init 即可”均不成立。

#### 4(b) 的成本超过一条 S2 erratum

以下现有行为必须一并处理。

| 现有约束 | r2 的遗漏 |
|---|---|
| P4b:338；`apps/deve/src/identity_tests/entries.rs:54–76` | 两个 genesis grants 在空库的同一请求内必须提交。4(b) 会改变这一行为。 |
| P4b:148,152；`apps/deve/src/init.rs:415–420,524–531` | 冻结新请求前和发送冻结请求前都有独立的空库检查。只修改 `settle_entry` 无法解除这两道检查。 |
| `apps/deve/src/identity_store.rs:142–144,157–174`；`store/identity.rs:99–108` | 现有 `identity_empty` 检查 `Ops`、`Pending`、`Requests`，含义比“没有 admitted op”更强。 |
| `apps/deve/src/identity_tests/cuts.rs:210–248` | 首笔非 genesis 请求可以等待或拒绝，现有 seam 测试需要重新界定。 |

还有一个升级边界。旧 store 已经持有 `[g1,t0]` 的 claim 时，即使 4(b) 允许新的 `[g1]` 成功，原请求仍含 genesis，后续原样重发又会被非空库规则拦截。必须明确这一历史 claim 的处理方式。

“adopt mode 不受影响”的前提也没有完全成立。`apps/deve/src/init.rs:270–272` 保证打开现有 store，并不保证其中存在 admitted op。

**最小修复**

- 4(a) 删除无条件删库的恢复说明，分别列出有无冻结请求、有无其他 primary data 的恢复能力及限制。
- 4(b) 明确 bootstrap eligibility 与 `identity_empty` 的关系，覆盖冻结前、发送前和 writer 内的最终检查，保留 3a、4a、4b 的优先级。
- 列出 P4b 契约、现有测试、历史 claim、双配置竞争、首笔 rejected genesis 和重启的修改成本。明确 `NotInitialized` 是否也适用于 command 路径。

以上评价不替 owner 选择方案。

### B1 — PARTIALLY RESOLVED

**BLOCKER** — P5 §P5-3:142、§6b:228、§Owner 6:322–325 — S1:205–206,219–232,670,677,680、S2:849–850、`docs/research/2026-12-05-s1-record-vectors/gen_record_vectors.py:1006–1020`。

r2 对两种 detail tag、sentinel、全部目标消失和 X2 的说明已有实质改进。我从 `vectors.json:648–712` 的原始 header 和 pages 独立复算，结果吻合。

| X2 | 现行 S1 | Owner 6 erratum |
|---|---|---|
| Ranges | `[2,2), [2,3)` | `[2,3)` |
| `detail_bytes` | 34 | 21 |
| Fingerprint | `2930633821454dfe…` | `a6c25913ec3b1118…` |

剩下的问题是第 325 行仍错误描述了信息损失。

#### 成功回执会丢失内部并发插入是否存在的信息

取相同的 `B=abcde`，相同的 `--merge` 删除 `[1,4)`，固定请求、授权、构造出的 Delete 和 `new` flag。

| 当前状态 | 现行 S1 的 overlap | r2 erratum |
|---|---|---|
| `C₀=abde`，`c` 被删除 | `[2,3)` | `[2,3)` |
| `C₁=abXde`，`X` 插在 `b,c` 之间，`c` 被删除 | `[2,2), [2,3)` | `[2,3)` |

`0x0004` 只有区间和 reason，没有 `Hunk`、anchors 或 `intruding_C`。因此两个历史在新规则下可得到完全相同的成功回执和指纹。客户端甚至无法从回执判断是否存在该内部插入。

#### 拒绝回执也不能保证由该 missing run 自己列出插入

取 `B=abc`、`C=aXc`，其中 `b` 消失，`X` 原在 `b,c` 之间。请求为 `[(1,0,"Y"),(1,2,"")]`，符合 S2:664 的顺序规则。

较早的 dirty-gap hunk 已可能由 `a,c` 锚定并收录 `X`。S1:232 规定每个 intruder 只出现在第一个包围它的 hunk 中。后面的 missing-run hunk 不会再次列出它。

此外，第 323 行的 “No record ... exists anywhere” 过强。`crates/deve-ledger/tests/settlement/storage.rs:203–221,272–289` 已将 `Overlaps` 写盘、关闭并重新读取。`store/requests.rs:139–167` 和 P2d:545 也证明测试及 benchmark 路径能够持久化大详情。可以确认生产命令路径尚未建立，无法据此断言任何存储中都没有这些记录。

**最小修复**

- 分别说明成功 overlap、拒绝 hunk 的信息损失，继续遵守首次归属规则。
- 增加上述两个历史的成功回执对照向量，以及多个 hunk 共享 anchors 的拒绝向量。
- 明确已经持久化的回执按原字节返回。
- 保留 S1 的备选方案应说明隐藏顺序查询的实际触发条件。相关成本尚未测量，不能将每个无关拒绝都算作必需查询。

### S11 — PARTIALLY RESOLVED

**BLOCKER（r2 新增的确定性问题）** — P5 §P5-0:121、§6b:226–227、§Oracle:244、§P5-7:250–255、§Owner 8:327–330、§Docs:356 — S2:626–642,664–667,684–692；`docs/work/2.md:98`。

r2 放弃了原来不完整的 128 MiB 估算，提出两个有资源控制的方案。方向有改善，但两者都可能改变永久命令结果。

#### 最短编辑距离不能决定命令结果

取同一有效文档和授权，`B=ab`，whole draft 为 `ba`，当前 `C=Xab`，不使用 `--merge`。

| 最短脚本 | 在 B 回放 | 在 C 的判定 |
|---|---|---|
| `[(0,1,""),(2,0,"a")]` | `ba` | 删除 `a`，在 `b` 后插入，两个检查都通过 |
| `[(0,0,"b"),(1,1,"")]` | `ba` | 开头插入遇到 dirty gap，`BaseConflict(GapBroken)` |

我独立回放了这两组 splices。二者编辑距离均为 2，均无重复字符导致的可滑动歧义。第 227 行的合并、slide 和 replay 检查均不能区分它们。

这意味着第 244 行的 brute-force minimum edit distance oracle 无法决定唯一正确的接受结果、目标 ID 和永久操作。

#### 两个选项均低估了 fallback 的成本

- **8(a)** 计算 diagonal 和 snake steps，却没有定义计数单位、相等路径的选择、分治顺序、预算边界和确切阈值。`a zⁿ b → c zⁿ d` 的编辑距离仅为 4，仍可能因长 snake 超预算。现有文字不能保证小编辑距离一定保留中间 ID。
- **8(b)** 整个中段回退为一次 replace，会改变接受条件。例如中段存在并发插入时，两个独立的首尾修改可以通过，整段 replace 却会触发 `RunBroken`。代价包括拒绝率和历史语义变化。

另外，S2:629 明确指定 `similar` 和 pinned algorithm。Q8 允许该依赖，并未解除 S2 的具体约束。8(a) 至少需要相应的 S2 erratum，8(b) 的新 fallback 也需要明确纳入规范。P5:121,356 的 errata 清单都遗漏了第 8 项。

**最小修复**

在任何命令实现可记录结果之前，固定所选方案的算法入口、预处理、tie-break、资源计数与阈值、fallback 和版本规则。加入上述反例、阈值前后及重复字符测试。独立 oracle 必须比较最终 splices、目标 ID、决定和详情。若需 P5-7 校准，明确校准与正式冻结的先后关系。

Myers 原论文给出了最短编辑脚本和线性空间变体，但最短性本身不能消除上述多解。[Myers, *An O(ND) Difference Algorithm and Its Variations*](https://par.cse.nsysu.edu.tw/resource/lab_relative/Myer86.pdf)

#### Owner 8 的内存及测量说明

**NEEDS_VERIFICATION** — P5 §P5-7:255、§Owner 8:327–329 — S1:124、S2:982、P2d:540,545、`crates/deve-crdt/src/text/egwalker/store.rs:87–89,269–276,493–501`。

核对了本机 `similar-3.3.0` 源码及其对应的[作者发布版本](https://github.com/mitsuhiko/similar/releases/tag/3.3.0)，commit 为 `71c0b06`。

- `src/algorithms/myers.rs:17–28,80–98` 的默认 Myers 有可能给出非最短脚本，raw 入口另有定义。`src/common.rs:51–79` 又包含 Compact 和 Replace 处理。
- `src/algorithms/preflight.rs:264–359` 对调重复区段的反例仍有多个同时存活的 `usize` 数组。64 位下，五份长度为 N 的索引或值数组加两份 `char` 输入，逻辑容量达到 `48N` 字节，尚未计其他对象。RSS 与逻辑容量不能直接等同。
- `src/deadline_support.rs:13–29` 表明关闭默认 features 且没有其他 feature 启用 `std` 或 `wasm32_web_time` 时，deadline 检查恒为 false。
- 16 MiB 限制针对请求。旧基线文档 B 可以远大于 draft。若同时保留一亿个 ASCII 字符的 kernel 文本和一份连续 `char` 输入，仅这两份就约 800 MB。[Rust 官方文档确认 `char` 固定为四字节](https://doc.rust-lang.org/std/primitive.char.html#validity-and-layout)。

第 327 行的 1 M 和 4 M 数字只有文字记录，16 M 是外推。无法据此确认任一方案满足服务器目标。

**最小修复** — 提供可复现的 scratch 配置和原始测量，覆盖大 B、小 draft、稀疏编辑、重复段和 fallback。分别报告输入展开、搜索、slide、回放及完整命令的 allocator peak 和进程峰值。区分搜索预算与整个 diff 的时间上界。

## 二、其余仍有缺口的 r1 意见

### S2 — PARTIALLY RESOLVED

**SHOULD_FIX** — P5 §P5-4:157,164,176,182,195、§Owner 3(a–b):307–308 — S2:175,194–197、B5:222–224,237、P2e:81–90、`store/settlement.rs:306–339`。

command 和 signed-entry 的 claim 分流已经正确。parked 的解释仍然只检查是否同时有任意 rejection 或 hold。

反例是第一帧发生无关 copy refusal，第二帧独立依赖一个未 admitted、也不在本请求中的 M。r2 会记录第一帧拒绝，掩盖第二帧的 builder defect。直接依赖 held op 按 B5 本身应进入 held。

此外，`(OpId, flag)` 不能单独恢复一个已 admitted ID 的坏签名 occurrence 的错误。

**最小修复** — 预检每条依赖确实属于 admitted 状态或较早的 built op，保留 occurrence 的直接拒绝与最终状态。对无关失败与 unexplained parked 共存增加测试，明确恢复、无记录和停止的优先级。

### S4 — PARTIALLY RESOLVED

**SHOULD_FIX** — P5 §P5-0:80,97,104–113、§P5-1:125–126、§Owner 3(d):310 — B5:57,177,180,220、S2:136,158,950,1153–1156,1214。

四组负例、空 Anchor base、alias 自身名称和严格 decoder 已修复原来的主要混淆。

仍有两个不明确的边界。

- “a name with NUL” 范围过大。树名明确禁止 NUL，Anchor 名仅受 1–255 字节限制。`anchor.create` 的名称 `a\u0000b` 并不违反现有 G9。
- 第 109 行将另一 `method_version` 放在 legal bytes 组，第 80 行却仅有版本 1。能构造不同哈希的原始字节，不意味着当前 catalog 的 typed decoder 应接受另一版本。

**最小修复** — 按 tree name、anchor name、anchor message、alias name 分列约束和错误行。将未知方法版本的原始摘要测试与 catalog 可接受性测试分开。

### S6 — PARTIALLY RESOLVED

**SHOULD_FIX** — P5 §6b–6d:229,234,239–240、§Owner 3:310–315 — S2:739–749,777–790,817,1206–1214,1261–1270、B5:57,177。

CAS 顺序、空 splice 的检查后删除、原始 index 和普通编辑的文档状态优先级已经解决。

剩余反例包括：

- `tree.delete(ROOT)` 或以 `TRASH` 为移动对象。两者始终在 B 中，但 B5 禁止作为 Move child。
- 超过 16 KiB 的 Anchor message。规范尚未明确其参数层和记录资格。
- 一次 redo 将文档从 unplaced 恢复为 live。第 310 行先检查 C 的文档状态、最后才执行 control preview，无法在前者决定 `live(T₀) || live(T₁)`。再叠加 `ClockUnavailable`，会影响是否产生永久拒绝。

**最小修复** — 把普通编辑与 control 请求的优先级分开，对保留节点、Anchor message 和控制预览明确错误码、记录资格以及与授权失败的顺序。第 245 行所说的每行测试应有对应的实际表格。

### S7 — PARTIALLY RESOLVED

**SHOULD_FIX** — P5 §Scope R9:40、§P5-5:207–211、§Owner 12(c):337 — S2:1057,1112–1123,1141,1151–1155、B5:319–321,346–352,463–466、`crates/deve-ledger/src/views.rs:30–32,143–150`。

Owner 12(c) 对版本、类型、分支及错误的定义正确，`{g7}` 读出 `Xab` 的测试也成立。

遗漏的是返回版本如何再次使用。若 Anchor 的 payload `{g7}` 原样成为返回 Frontier 和 `frontier_ref`，普通分支读取按 S2:1123 检查时会遇到没有分支视图的治理 head。S2:854 已明确说明这一类 head 不能直接作为普通命令 base。

`anchor.list` 还需要固定 repository cut，才能保证翻页期间新增 Anchor 不改变结果。

**最小修复** — 明确原始治理 cut、分支可读 Frontier 和可重用 ref 之间的映射。增加 `{g7}` 读取后复用返回版本、Anchor 固定 cut 在追加和 rebuild 后翻页，以及无分支 `identity.grants` 的测试。将相应规则交接给 P6。

### S8 — PARTIALLY RESOLVED

**SHOULD_FIX** — P5 §P5-5:207、§Owner 12(a–b):334–338 — `docs/adr/0024-remote-client-mode.md:73–78`、S2:1030–1042,1063–1066,1106,1141,1214–1216、S1:676,687。

**12(b) 的 fingerprint 编码已经足够明确。** 原始名称排序、长度前缀、BranchId 和合成 `main` 均有定义。我独立计算的空表指纹为：

```text
7e54a354aa23c9d81b4332a239ef5595bc6a2a706b55f0d5c43879fdddf2433c
```

**12(a) 的两种选项仍未充分说明兼容性成本。**

- 集合关系可实现，但一个更早已提交、与 F 并发且不在其 closure 内的 op 也会得到 `committed_after`。ADR 0024:75 的现有文字表达了时间关系。采用集合解释也需要明确处理 ADR 的措辞和客户端承诺。
- 时间关系要求可验证的 live cut。当前 `At` 不携带 live cursor，任意 Frontier 或 Anchor 也无需对应本机提交前缀。S2:1042 说明跨 DAG 提交顺序不能从 primary data 重建。

**最小修复** — 分别列明两种选项对 ADR、参数、cursor 失效、任意历史版本和 P6 的影响。保留 branch visibility 独立返回。补充 early-concurrent、late、unknown、跨分支及 rebuild 的例子。

### S12 — PARTIALLY RESOLVED

**SHOULD_FIX** — P5 §P5-4:154,180–183,188、§P5-7:255 — S2:218,664–666,982,1150、S1:677,679、P2d:545、`store/commits.rs:23–26,41–46`。

可重复遍历的数据源、分页 section 1 和 compact occurrence 都是有效修复。

但唯一明确的一百万 splice 场景是拒绝路径。若预检即拒绝，根本没有百万帧 trial、成功 section 1、完整 first-admission IDs 和目标列表。拒绝回执的 `op_count` 为零。

一百万个同点 ASCII 插入仅约 13 MB 加请求头，符合 16 MiB 约束，且按 S2 允许同点插入。

**最小修复** — 再加成功的长操作列表场景，并覆盖大量重复 `missing`。全过程测量到回执落盘、commit info 被消费并释放，记录 B/C、临时图、occurrences、commit metadata 和 event 的同时存活峰值。

### S14 — PARTIALLY RESOLVED

**SHOULD_FIX** — P5 §Oracle:246、§P5-7:250–257、§Acceptance:286 — P2d:188–190、`crates/deve-ledger/tests/hot/a3.rs:12–30,143–148`。

新增 mutant、恢复 SHA、场景命令和部分 A3 零计数均有效。

反例是将所有 warm append 强制走 trusted cold replay。它仍可能满足第 252 行列出的历史重验证、stage 重跑和 exact walk 三个零计数，却违反 P2d 的 warm-hit 要求。

当前也只规定输出缓存配置，未冻结足以比较实现的 workload 形状、配置和采样条件。

**最小修复** — 增加 warm hit、零 trusted replay、零文档 log 读取等断言，分别固定 cold、stale 的预期读取和 feed 计数。加入强制冷加载 mutant，冻结 workload、预算、热身和样本参数。继续保留 16 ms、600 MB 的观测性质。

### V1 — PARTIALLY RESOLVED

**NEEDS_VERIFICATION** — P5 §P5-5:200、§P5-7:254–257、§Owner 9:331 — S1:427–430、P2d:183–184,540,546。

r2 已经明确 `MAIN` view tree 在预算外，零预算含义也正确。

“fixed overhead” 容易掩盖其随节点数、历史和分支增长的性质。当前测量计划仍未覆盖多分支同时更新，以及 judging tree、MAIN view、临时 preview、失败恢复在同一进程中的联合峰值。

**最小修复** — 把不可淘汰基础开销作为独立测量项。增加一次 commit 同时更新多个分支的执行场景，记录时间、分配量和全过程峰值。当前尚不能据此证明 768 MB 目标。

## 三、其余 r1 意见的裁定

以下裁定针对原意见本身。r2 新文字造成的独立问题列在下一节。级别沿用 r1，已解决项无需重复修复。

| 原项 | 裁定 | 原级别 | P5 位置、核对依据及理由 |
|---|---|---|---|
| B2 | **RESOLVED** | BLOCKER | §P5-4:149–166,195，Owner 3(c):309。延迟签名失败成为正常控制结果，完整 restore 后允许重试，真实错误停止句柄。符合 S1:333–349、`store/settlement.rs:177–205,229–236`、`store/mod.rs:457–469`。 |
| B4 | **RESOLVED** | BLOCKER | §P5-3:138–141，§P5-5:201–205,211。明确 detected corruption、共享 stop、已提交记录和禁止部分事件。符合 P2d:167–173、`store/replay.rs:48–60`。 |
| B5 | **RESOLVED** | BLOCKER | §P5-3:138–141，§P5-5:206,210，§6d:240，§P5-7:255。run sink 和 streaming walk 消除了强制构造 864 MiB `VisibleChar` 数组的要求。对照 `crates/deve-crdt/src/text/mod.rs:40–48`、`egwalker.rs:935–957,1723–1729`。实际峰值仍待测。 |
| S1 | **RESOLVED** | SHOULD_FIX | §P5-4:149–158,172，§6a:221，§6b:230。独立的高阶生命周期、禁止事务借用逃逸、临时依赖图和完整预检已明确。符合 S2:619–622,650–656,836–839。 |
| S3 | **RESOLVED** | SHOULD_FIX | §P5-0:101–103,121，§P5-1:125–126，Owner 2:305。逐方法完整字节和 SHA-256、两种 alias put、独立编码器比较和 E1–E4 均已要求。符合 S2:449–491。 |
| S5 | **RESOLVED** | SHOULD_FIX | §6d:238–240，Owner 3(i):315。限定 primary candidates、redo 仅选 Undo，已 admitted 的控制 op 不重复 apply。符合 S2:755–763、`docs/work/1b-undo.md:47–52`。 |
| S9 | **RESOLVED** | SHOULD_FIX | §Scope:28,31,36–37,49–50，§P5-5:209,211，§P5-6:245，§Not in P5:348。原审查要求的交接归属均已出现。对照 S2:250,516–517,852–855,890–892、P2e:213–216,307–310。新增 next-base 定义另见下节。 |
| S10 | **RESOLVED** | SHOULD_FIX | §P5-4:189,195。明确首帧、完整 fixpoint、软时间上限、空输入和逐帧响应。符合 P2d:198,211、`store/engine.rs:104–111`。 |
| S13 | **RESOLVED** | SHOULD_FIX | §Acceptance:280–281，§Boundaries:296。原来的直接与间接依赖误判已有修复，允许更新 bench manifest 和 lock。新增 bench 例外另见下节。 |
| N1 | **RESOLVED** | NICE_TO_HAVE | §P5-2:133。offline recovery 的调用方 reopen 与在线 rebuild 的缓存失效已分开。符合 `store/lifecycle.rs:253–277`、`store/rebuild.rs:25–54`。 |

B2 和 S1 的外部事实也与 [redb 5.0.0 `WriteTransaction` 文档](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.restore_savepoint)及 [Rust Reference 的高阶生命周期约束](https://doc.rust-lang.org/reference/trait-bounds.html#higher-ranked-trait-bounds)一致。

## 四、r2 改动引入的其他问题

以下均由本轮新增或修改的文字触发。第一节已经列出的 Owner 选项问题不重复计入。

### R2-1 · 回滚测试要求恢复完全相同的 hot 缓存

**SHOULD_FIX** — P5 §P5-4:165,195 — P2d:177–184、`store/engine.rs:298–306,496–501`、`store/hot.rs:30–34,84–91`、`crates/deve-ledger/tests/hot/lifecycle.rs:120–139`。

第 195 行要求签名失败后 `hot` 与之前完全相等。现有实现会取走热 replica，成功 apply 后遇到 hold 或 trial rollback 会丢弃它。现有 lifecycle 测试明确断言 resident 集合为空，下一次操作重新 trusted replay。

Invariant H 允许条目缺席。按字面满足新测试会迫使实现额外克隆或恢复原缓存，改变原来的资源策略。

**最小修复** — 比较 committed state、tree、holds、retained bytes 和 Invariant H。允许被 trial 修改的缓存条目缺席，增加原先已热、回滚后冷加载的测试。

### R2-2 · Undo 的输出 run 数不存在所写的一般上界

**SHOULD_FIX** — P5 §P5-3:138–141、§6d:240 — `docs/work/1b-undo.md:104–110`、`crates/deve-crdt/src/text/egwalker.rs:740–751,935–957`、`crates/deve-crdt/src/text/egwalker/doc.rs:4–9`。

一个 Insert 写入 `ab`。删除操作 D 将两者作为单个连续 run 隐藏。随后投递基于删除前版本、在两者之间插入 `X` 的并发操作。Undo D 时必须从 `X` 恢复为 `aXb`，至少需要两个不连续的插入位置。

即使没有并发插入，kernel 的一个连续 Span 也可能横跨多个来源 Insert，而新 sink 的单个 insert run 限定来自同一个 op。

**最小修复** — 将百万字符测试的上界限定于明确的无碎片 fixture，另测并发碎片和跨来源事件。比较报告结果时规范化 run 的分段，`visible_changed` 按 S2:759 的字符身份、值和作者序列判定。

### R2-3 · commit 后视图更新的三分法遗漏普通存储错误

**SHOULD_FIX** — P5 §P5-5:201–204,211 — P2d:167–173、`store/replay.rs:48–60`、`store/mod.rs:457–476`。

`replay::settle` 会优先传播底层 index read 的 `StoreError`。第二个 view 更新时发生普通存储读取失败，不能自动归为数据损坏，也不属于可安全忽略的 cache gap。

第 201 行的穷尽三分法没有规定这种情况下的返回错误、停止状态和事件处理。

**最小修复** — 增加底层存储失败分支，保留原始错误分类，明确提交仍有效、禁止部分事件，以及共享停止和重开后的回执恢复。补一次第二个 view 的普通读取错误注入。

### R2-4 · 新旧 X2 向量与现有固定数量门槛存在条件冲突

**SHOULD_FIX** — P5 §Parts:60、§P5-4:183、§Acceptance:261–265、§Boundaries:290、§Owner 6:323 — `crates/deve-ledger/tests/store_codec.rs:346–357,423–425`、P2d:260–267。

现有 Rust 测试遍历 `core` 和 `extra`，最后断言总数为 19。

如果 P5-0 按通常做法保留旧 X2 并向这些数组追加新语义向量，必然破坏现有测试。P5-0 又只允许修改 `docs/`。若另建数组，现有测试不会自动验证新向量。

**最小修复** — 明确保留当前 19 个存储向量，将语义向量单独组织，并指定新的 Rust 测试逐项验证。或者明确相应测试修改的 part 与授权边界。

### R2-5 · 新增的 next base 在跨 DAG 请求上存在歧义

**SHOULD_FIX** — P5 §Scope C8:31、§P5-5:209 — S2:250–251,608–614,852–855,1154,1156。

`heads_L(B ∪ ops) per target` 容易被实现为分别返回每个 DAG 的下一 base。跨文档 Undo 产生两个互不支配的控制 op `u₁,u₂` 时，仅保留其中一个结果会丢掉另一个 DAG 的控制历史。

同时 alias 命令没有 B，`next_base(request)` 不能对所有 command 无条件套用该表达式。

**最小修复** — 先定义请求级的完整 `heads_L(B ∪ ops)`，再定义需要时的目标投影。明确 governance、零操作和无 base 的 alias 命令各自的返回类型。增加跨 DAG 请求在其他写入和重发后的测试。

### R2-6 · 新的依赖白名单与 bench 例外不一致

**SHOULD_FIX** — P5 §Acceptance:280–286、§Boundaries:296 — `docs/work/2.md:98`、`crates/deve-proto-bench/Cargo.toml:11–22`。

我直接读取第 281 行的 `awk`，在内存中用模拟的 `cargo tree` 输出执行。

| `similar` 的直接依赖者 | 实际退出码 |
|---|---:|
| 无 | 1 |
| `deve-core` | 0 |
| `deve-core`, `deve` | 1 |
| `deve-core`, `deve-proto-bench` | 1 |
| 仅 `deve-proto-bench` | 1 |

第四行与第 286 行明确允许的例外冲突。若该边由可选 `engine` feature 才启用，默认配置的检查还可能根本看不到它。[Cargo 官方文档](https://doc.rust-lang.org/cargo/commands/cargo-tree.html)说明了反向依赖、深度和 feature 选择的行为。

**最小修复** — 将正文和可执行白名单统一，持续要求 `deve-core` 存在，并对实际启用 `engine` 的配置检查直接依赖。

### R2-7 · 新增 rebuild marker 可能破坏现有调用方

**NICE_TO_HAVE** — P5 §P5-2:133 — `store/rebuild.rs:25–40`、`crates/deve-ledger/tests/crash/cases.rs:161–170`。

现有 `rebuild_derived` 返回 `Result<()>`，crash harness 的一个 match arm 直接返回 `.unwrap()` 的值。如果 marker 是新的非 unit 类型，现有各 arm 类型将不一致。

**最小修复** — 说明成功返回本身是否就是失效通知。若确实新增返回类型，在 P5-2 同步调整相关调用方及测试。

## 五、审查边界与结论

21 条原意见的裁定合计如下。

| 裁定 | 数量 |
|---|---:|
| RESOLVED | 10 |
| PARTIALLY RESOLVED | 11 |
| NOT RESOLVED | 0 |

**本轮未覆盖**

- 未重新审查 r1 已接受且未被 r2 改动影响的设计。
- 未修改文件，未运行 Cargo 构建、测试、故障注入、真实依赖树或性能 benchmark。
- X2、空 alias 指纹、两个 diff 脚本的基线回放，以及 `awk` 的模拟输入已经独立计算。其他反例依据现有契约和代码推导，尚未在未来的 `deve-core` 上执行。
- `similar` 的固定版本源码由本机 registry 核查，并通过作者发布记录核对版本。未重现作者 scratch crate 的性能数据。
- 未替 owner 选择 4、6、8、12 的任何方案。

建议在重新提交签署前，先补足 **genesis 的非破坏性恢复边界、隐藏字符规则真实的信息损失、diff 的确定性与契约冻结**。这三项都会影响已经持久化或将来无法重新解释的结果。

VERDICT: BLOCK
