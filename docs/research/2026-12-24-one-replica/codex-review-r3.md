> 历史记录。现行范围与状态见 [work/2-p5.md](../../work/2-p5.md)。

**结论：r3 仍有 1 个 BLOCKER，建议暂缓签署。**

R2-B1、B2、B3 的设计修复成立。R2-B4 的原始单行反例已经关闭，新的 frontier 检查在健康存储上也成立。但它不足以保证正文承诺的 D78 三种答案，仍有具体反例。

R2-S3、S6 尚未完全关闭。新的 `OpId` 证据确实具有区分能力。

本轮只读核对了两版正文、diff、两轮评审、关闭表、相关签署文本、源码及 evidence。提供的 diff 与两版正文的实际差异一致。没有修改文件、联网、构建或运行测试。

以下引用使用简写。

- `Spec` = `spec/2-one-replica.md`
- `L/` = `code/crates/deve-ledger/src/store/`
- `C/` = `code/crates/deve-core/src/`
- `K` = `code/crates/deve-crdt/src/text/egwalker.rs`
- `E/` = `evidence/`
- `P5`、`P2d`、`S1`、`B5` 对应 `governing/` 下的文件。

## 一、BLOCKER

### R3-B1 — 文本 frontier 正确，完整读取答案仍可能违反 D78

**BLOCKER — `Spec:270–289,318–320,363,393,404`，`review/r3-closure.md:10`**

构造以下健康历史，全部操作在 MAIN，授权依赖使用更早的共同授权。

| 操作 | 内容 | 依赖 |
|---|---|---|
| `t` | 创建文档 `d` | 更早的授权 |
| `u` | 在根目录创建一个目录 | 树 parents 为 `{t}` |
| `i` | 在 `d` 插入 `a` | 无文本 parent，`auth_deps` 包含 `t` |
| `j` | 在 `d` 的位置 1 插入 `b` | 文本 parents 为 `{i}` |

`u` 与 `j` 在 L 中不可比。这是合法历史，文档存在性只要求创建操作 `t` 在 ledger past 中，见 `B5:323–344`。

健康状态下，树头为 `{u}`，文本头为 `{j}`。

现在仅删除两行派生数据。

1. `heads(Tree, MAIN, u)`
2. `reach_L_op(i)`

保留全部 frame、操作记录、文本日志、R 索引、`reach_L_op(j)` 和 `docs.next_seq = 2`。

在冷文本缓存上调用 `view_get(MAIN, Tip, Document(d))`，分页容量充分。

| 情形 | 返回版本 | 返回内容 |
|---|---|---|
| 健康存储 | `{u,j}` | `ab` |
| 今天的代码，同一损坏 | — | `StoreCorrupt("reach_L_op")` |
| r3 的设计，同一损坏 | `{j}` | `ab` |

**第三行违反了 `Spec:289` 的承诺。**

具体调用链如下。

1. **损坏可以通过打开时的检查。** `L/disk.rs:41–49,61,93–101,167–175` 的计数检查不包括这两张派生表。`L/lifecycle.rs:139–165` 在打开时重放树，不需要文本 `i` 的 L reach 行。
2. **返回版本变为 `{j}`。** `C/version.rs:212–250,260–261` 合并树头和文本头。`L/command_cut.rs:618–622` 对 MAIN 直接取得对应前缀下的 heads。单元素集合 `{j}` 的 maxima 检查到 `L/command_cut.rs:563–574` 即可结束。
3. **current 判定仍然成功。** `C/cache.rs:570–581` 检查 `{j}` 是否包含文本头 `j`。`L/reach/frontier.rs:257–272` 的直接成员路径只需要 `j` 自己的行。
4. **今天的冷加载必然发现第二处损坏。** `C/cache.rs:483–487`、`L/reader.rs:331–362,425–433` 和 `L/view_replica.rs:450–470` 使用 L frontier 查询逐行判断成员资格。处理 `i` 时，`L/reach/frontier.rs:286–295`、`L/reach/disk.rs:434–444,397–403,96–105` 必须读取它的 L reach 行。`L/disk.rs:180–184` 返回损坏错误。
5. **r3 恰好取消了这次读取。** `Spec:12–27,279,318–320` 规定按 `seq` 加载并过滤分支。内核所需的 replay past 使用 R 索引，见 `L/replay.rs:23–28`。两个插入均能正常应用，`events == seq == 2`，应用 frontier 与磁盘文本头都是 `{j}`。
6. **版本和内容共同构成公开答案。** `C/wide.rs:195–205,258–265,320–337` 的单文档读取无需加载树视图，`C/read.rs:609–643` 返回上述组合。

这里的 `ab` 可以在 `{j}` 上重建。问题是调用者请求了 **Tip**，而健康 Tip 为 `{u,j}`。相比 R2-B4，错误已经从文本与版本不相容，收窄为完整答案偏离三种允许结果。

两处损坏都是缺行，没有修改任何操作的范围、位置、编码或内容，`S1:446–450` 的范围内损坏豁免不适用。

#### 同一问题还有一个单行故障变体

这个变体影响 `testkit` 的 `Engine::subscribe`，需要与上述产品读取分开看待。

沿用 `t,u,i` 的历史，暂未提交 `j`。MAIN 树已驻留，文档文本缺席，订阅 `Document(d)`。仅删除树头 `u`，保留全部 reach 行。

下一次产品 delivery 提交 `j`，使该提交采用 abbreviated row。

- `L/commits.rs:412–429,456–471` 令 `through = n`，同时仍能返回 `CommitInfo`。
- `L/commits.rs:168–184` 将旧位置 `n−1` 判为不可用。
- 今天 `C/cache.rs:697–740` 因订阅文本缺席而需要旧位置，返回 reset。
- r3 按 `Spec:258–259,319,407`，文本缺席不再导致 reset，可以从 `n₀` 得到正确的 `j` 的报告。文本 frontier 检查也通过。
- `C/cache.rs:812–831` 计算事件版本时，损坏存储得到 `{j}`，健康存储得到 `{u,j}`。

于是 r3 给出了带 `{j}` 的普通 delta。健康 r3 的 delta 版本不同，旧实现面对同一损坏则返回 reset。

这条历史只涉及一行缺失，说明仅把 T6 限定为逐行注入，也未必够用。

**影响。** `Spec:270` 的检查能证明所借文本的应用集合，却不能单独证明外层 scope 版本正确。取消旧成员资格读取及减少 reset，会使两层原本独立出现的错误组合成新的公开答案。

**最小修复。**

- 明确 `P5:988` 的原文约束对象是 *every changed call site*。如果 owner 接受按调用点限定保证，应相应收窄 `Spec:289,320,404`，明确完整 scope 依赖哪些额外输入正确，及订阅 reset 变化的适用边界。
- 如果保留完整答案的三选一承诺，就必须保留足够的旧检查或独立证明，无法证明时返回存储错误。将以上两条历史加入 T6，比较完整的版本、内容或事件。

`Spec:393` 已承认其余损坏情况尚未证明。现在有了具体反例，单纯将此项留给实现阶段验证已经不够。

## 二、R2 的四个 BLOCKER

| 编号 | 结论 | 本轮判断 |
|---|---|---|
| R2-B1 | **已关闭** | J 表与 D1、D2 足以保证合法判断对象和事务内唯一性。摘要仍有 S6 的问题。 |
| R2-B2 | **已关闭** | D5 明确由 Store 根据实际 admission 执行，独立于 `CommitInfo`。 |
| R2-B3 | **已关闭** | 第 5 步正确覆盖最后一次可失败工作之后的窗口，并规定了两个并发顺序。现有出口清单仍需补齐。 |
| R2-B4 | **原反例已关闭，整体部分关闭** | 文本 frontier 检查正确，健康状态下没有找到误停反例。完整三种答案承诺仍受 R3-B1 阻断。 |

### 1. J 表、定键和唯一性

`Spec:83–84,177–190,234` 的组合可以通过上一轮的反例。

| 顺序 | 判断对象 | 操作后的文本 |
|---|---|---|
| MAIN 插入 `a` | 冷加载 MAIN | MAIN 为 `a` |
| P 插入 `x`，父为 `a`，无人订阅 | 从当前事务前缀加载 All | All 为 `ax` |
| P 再插入 `y`，父为 `x` | 已有的工作对象 All | All 为 `axy` |
| 提交 | D5 推进 MAIN | MAIN 仍为 `a`，但 `seq=3` |

同一批 delivery、分两次 delivery、通过 wake-up 进入判断，结果都符合规则。`L/engine.rs:218–232,395–432,450–486` 支持每条 admission 在下一次判断前写入事务前缀。

对于 proposal `b`，可选对象只有 `b` 和 `All`。MAIN 操作可以由任意 key 判断，符合 `deve-ledger/src/views.rs:25–26`。`prepare` 的 slot 也纳入 D1。

`All` 已经在工作时，即使 `b` 必须报告，J 仍可使用 All 判断，`b` 自己的报告由 D5 或 D9 完成。

没有发现新的非法判断、重复工作对象或错误定键历史。

### 2. D5 和不返回 CommitInfo 的入口

`Spec:87,96,125,244,250` 已经明确覆盖实际提交。

`L/commits.rs:290–342,462–471` 证实 `Admissions::Ids` 和 `Admissions::Info` 都能记录 admission，前者最终返回 `None`。

因此普通 `deliver` 在 MAIN 接受一条新操作后，曾驻留的 P 必须推进。反过来，接受 P 操作时，MAIN 虽然不应用该行，仍需推进位置和 totals。

有一个实现时必须保留的条件。若 `m` 已经成功 admission，随后同文档的 `h` 被 hold，`L/engine.rs:346–355` 会清除判断文本，`L/hot.rs:91–100` 还会过滤空对象。D5 的文档集合不能从最终待归还的文本反推，必须保留实际 admission 及其 `n₀`。r3 已经有这条原则。

### 3. 最终 stop 检查

`Spec:75,241–266,362` 的逻辑顺序成立。

| stop 的位置 | 正确结果 |
|---|---|
| 最后一个可失败操作完成后，第 5 步之前 | 清空两侧缓存，不发布事件，保留提交和回执 |
| 第 5 步成功之后，归还文本之前 | 完成整批归还和发布，后续正常调用发现 `StoreStopped` |
| 两个订阅者的发布之间 | 不重新检查，完成其余有效订阅者的发布 |

`L/stop.rs:9–26` 是单向共享停止状态。`L/reader.rs:175–181,198–210` 允许已经进入的读取完成，恰好说明最终检查为何必要。

`Spec:266` 也已经把 run 查找、字节统计错误纳入检查前的失败范围。没有发现必须在第 5 步之后才执行的可恢复存储错误。

### 4. 健康存储上的版本证明

设同一文档的 MAIN 原始 R heads 为 \(H_M\)，proposal `b` 自身的原始 R heads 为 \(H_b\)，并以 \(\succeq_R\) 表示包含自身的 R 覆盖关系。

正确的合并公式为

\[
H_b^{\mathrm{view}}
=
H_b\cup
\{m\in H_M:\ \nexists p\in H_b,\ p\succeq_R m\}.
\]

`L/engine.rs:598–604` 在各自分支前缀内删除直接父并插入新头。`L/command_cut.rs:612–633`、`L/reader.rs:416–422` 实现上述合并。

根据 `B5:323–342`，MAIN 操作不能依赖 proposal 的 R 父。因此 proposal 的自身极大元不会被 MAIN 消去。每个被 proposal 压住的 MAIN 头也必然被某个 proposal 极大元覆盖。

这与 `K:1578–1583` 维护的 applied frontier 一致。`K:603–608` 的 `applied_frontier` 确实只是读取各构建均维护的字段。

| 边界 | 结果 |
|---|---|
| proposal 有自己的操作 | 合并后的 heads 与可见日志的 frontier 相同 |
| proposal 没有自己的操作 | \(H_b=\varnothing\)，继承 MAIN 的头 |
| 文档没有可见文本操作 | 两侧均为空 frontier |
| 仅有可见树操作的提交 | 文本 frontier 不变，文档 scope 版本重新计算，文本 delta 为空 |
| R2-B4 缺失唯一文本头 `i` | 应用 frontier 为 `{i}`，磁盘为 `∅`，返回 `StoreCorrupt` |

`C/version.rs:212–250` 计算的 scope 版本是 L 层面的极大元。`C/cache.rs:570–581` 检查其闭包是否包含文本 R heads。保持这两层区别时，健康存储没有误停问题。

## 三、SHOULD_FIX

### R3-S1 — rebuild 之后的下一次提交不一定 reset

**SHOULD_FIX — `Spec:117,120,258`，`review/r3-closure.md:13`**

R2-S3 要求补入 rebuild 成功后 core 重新读取 tip 失败的出口。第 120 行已经补齐，但第 117 行新增了一条错误结论。

考虑成功 rebuild 后，下一次普通提交的 delivery 记录完整保留。

- `L/commits.rs:532–550` 生成新 generation `g'`，设置 `NEXT=1`、`THROUGH=0`。
- `C/engine.rs:276–283` 调用 `views.rebuilt`。
- `C/cache.rs:468–473` 清空缓存，并将 `tip` 和 `applied` 都设置到 `(g',0)`。
- 下一次提交为 `(g',1)`，`C/cache.rs:685–695` 的 generation 不同及序号缺口条件均不成立。
- 旧位置 0 仍然有效，见 `L/commits.rs:168–184`。缺失的树可以正常重建，最终可走到 `C/cache.rs:831` 的普通事件。

**影响。** 验收若断言下一次提交必然 reset，会拒绝符合现有代码的实现。

**最小修复。** 删除必然 reset 的结论。保留 rebuild 成功本身就是通知、旧 generation 游标失效、所有缓存清空，以及后续提交按正常位置规则处理。

### R3-S2 — J 的摘要及副本数仍有反例

**SHOULD_FIX — `Spec:8,181–187,198–211,398`，`review/r3-closure.md:7,16`**

R2-S6 的详细表格已有改善，仍有以下问题。

| 位置 | 反例 |
|---|---|
| `8,398` | `b` 必须报告，且没有任何可用文本。J 第 2 行要求加载 `b`，摘要和 owner 选项却要求加载 All。 |
| `186` | 文档只有 MAIN admission，先读取 MAIN，再读取没有自身文本操作的 P。按 `279,293–298`，两个 key 都可以驻留。 |
| `204` | 今天只有 MAIN 视图驻留，判断用 union 尚未加载。首次 proposal 仍需加载 union，见 `C/cache.rs:563–623`、`L/engine.rs:309–328`。 |
| `204–205,210` | MAIN 与首次 P 已有两个副本，再来 `k` 个新分支。B 总计为 `k+2`。取 `k=1` 即有 MAIN、P、Q 三个副本。 |

还有一个不依赖额外读取的例子。MAIN 已有 `a`，无人订阅的 P 首次尝试在位置 2 插入字符，得到 `OutOfRange`。按 J 加载的 All 可以依 `Spec:108` 保留。此时依然只有 MAIN admission，却已经存在 MAIN 和 All。

**影响。** 这些错误不会破坏按详细 J 表执行时的判断安全性，但会误导 variant C 的选择及成本评估。

**最小修复。** 摘要直接引用 J 的优先级，注明必须报告的分支例外。将单副本结论限制到只发生 MAIN 请求的历史，补充旧 union 的初始状态，统一 `k` 的计数范围。

### R3-S3 — 第 5 步需要替换的现有检查多于两处

**SHOULD_FIX — `Spec:252,263`，`review/r3-closure.md:9`**

关闭表称它替换今天的两个提交后检查，但至少还存在以下路径。

- `C/engine.rs:155–168` 的产品 signed entry 调用 `settle_entry_with_commit`。
- `L/settlement.rs:287–295` 在提交后检查 active。
- `L/settlement.rs:120–122` 在 `finish_write` 后再次调用 `self.active()?`。
- `L/mod.rs:581–593` 的公共写出口同样重新读取停止状态。

假设实现只移动正文点名的 command 和 delivery slice 检查，保留 signed entry 的最后一次检查。第 5 步成功后 Reader 设置 stop，事件已经发布，signed entry 仍可能在返回时报告 `StoreStopped`。

**影响。** 这会破坏新规定的成功顺序。

**最小修复。** 明确所有上述成功出口都服从同一个最终检查，T5 对 signed entry 也覆盖检查前后两个顺序。

这里归为 SHOULD_FIX，因为 `Spec:248` 已明确禁止第 5 步后再次读取 stop，设计规则本身能够排除该历史。

### R3-S4 — frontier 证明中的量词过宽

**SHOULD_FIX — `Spec:272,277`**

令 MAIN 有两个操作 `m₀ → m₁`，P 没有操作。

没有 P 的头覆盖 `m₀`，但 `m₀` 显然不是 P 视图的极大元。第 272 行的表述对任意 MAIN 操作不成立，源码 `L/command_cut.rs:624–630` 实际遍历的是 MAIN 的头。

同样，只有其他 proposal 可见的树提交不会改变 MAIN 文档的版本。

**影响。** 文字证明超出了代码实际成立的范围，容易导致对空 proposal 和不可见提交的错误推论。

**最小修复。** 将量词限制为 `m ∈ H_MAIN`，并将第 277 行限制为对相应分支可见的树提交。

## 四、NEEDS_VERIFICATION

### R3-V1 — T2 中部分入口无法满足指定的预热条件

**NEEDS_VERIFICATION — `Spec:121,125,298,359`，`review/r3-closure.md:8`**

`L/lifecycle.rs:171–210` 在执行 open 时的 limit raise 之前创建空的 Hot。这个入口无法预先拥有 MAIN、P、All 三个驻留文本。预算 0 同样无法满足跨调用预热条件。

此外 `L/mod.rs:404–422` 的 `open` 与 `open_with_commit` 有不同的 capture 参数。`L/settlement.rs:84–122,127–172,239–241` 也区分捕获后丢弃和从不捕获。`store-metrics` 下还有 `L/metrics.rs:245–264,298–323` 的入口。

**影响。** 按字面执行 T2，会出现不可达的测试前提，或者只有部分入口真正接受 D5 检验。

**最小验证。** 将可预热入口与冷 open 分开。对两个 open 变体分别检查 raise 中产生的工作对象及后续依赖操作。明确预算 0 检查结果和无驻留，其他预算再检查复用。

### R3-V2 — 指定 eviction 测试的实际前提无法从 bundle 确认

**NEEDS_VERIFICATION — `Spec:319,361`，`review/r3-closure.md:12`**

`P5:589–593` 只列出 `views_delivery_eviction_drops_entries` 的名称。bundle 中没有这个测试的函数体。

`C/cache.rs:720–740` 表明，即使订阅文本缺席，只要 MAIN 树也缺席，仍可能需要旧位置并触发 reset。

**影响。** 无法确认这个指定测试一定应从 reset 改成 delta。R2-S2 的设计区分已经成立，具体测试的归类尚缺证据。

**最小验证。** 用 T4 分别固定“仅缺文本”和“缺少必须重建的树”两个前提，再确定原测试属于哪一类。

### R3-V3 — 每次 frontier 检查都不增加读取的结论缺少依据

**NEEDS_VERIFICATION — `Spec:270–275`，`notes/live-view-design.md:35–42,70–81,119–122`**

P6 先落地后，流可能持有较早提交的 step，并从更晚的 live text 中取字符。

今天 `C/stream.rs:434–444,457–465` 的已缓存 step 路径可以只执行 `live_cut(at, &[])`。`L/commits.rs:190–215,238–242` 在空 groups 情况下不会读取目标 heads。step 自身的 heads 也可能早于当前 live text。

**影响。** 常规快照读取和提交更新已有 heads 查询，但不能据此推出所有借用路径都没有新增存储读取。

**最小验证。** 将零额外读取限定在同一快照已经取得当前 heads 的路径。P6 的已缓存 step 命中路径单独核算。

## 五、R2-S1 至 S7、V1 至 V3 的关闭情况

| 编号 | 结论 | 核对依据 |
|---|---|---|
| S1 | 已关闭 | `Spec:85–86,109–115` 区分无错误 abort、`DiffDefect` 和其他 builder defect，符合 `L/command.rs:185–202`、`C/engine.rs:241–249`。 |
| S2 | 设计已关闭，指定测试待核实 | `Spec:258–260,281,407` 已区分 gap、旧位置失效、LRU 缺席及历史流。减少 reset 明确列为待签变更。另见 R3-B1、V2。 |
| S3 | **部分关闭** | rebuild 后读取 tip 失败的出口已补齐，下一次提交必然 reset 的结论错误。 |
| S4 | 已关闭 | `Spec:261–266` 正确传播 `C/stream.rs:266–281` 的损坏错误，并处理 `C/events.rs:228–230` 的 `expect`。P6 原文冲突已明确指出。 |
| S5 | 已关闭 | `Spec:312–313` 已定义整个 attempt、恢复后的计数、历史与 suffix、scan/feed/judge、D9 冷加载及 live tree 的 stale 情形。 |
| S6 | **部分关闭** | 见 R3-S2。 |
| S7 | 修订清单已补齐 | `Spec:314–332` 已覆盖上一轮列出的 P2d、P5、S1、architecture、D103、D109 等位置。D78 保留承诺本身仍受 R3-B1 影响。 |
| V1 | 本轮证据范围内已关闭 | 独立 reference verdict、mixed refusal sink 和状态字段已补齐。外层 `LogCorrupt` 留给 T1。 |
| V2 | 已关闭 | 固定反例、随机历史、错误排序负对照均有区分能力。 |
| V3 | 本轮证据范围内已关闭 | 有首次差分失败日志、共享 past 源码、正确的计数解释和 `min` 的有效反例条件。T3 尚未执行。 |

这里的关闭指本轮设计或已有证据已回答上一轮问题，不代表 owner 已批准签署修订，也不代表未来实现已经通过验收。

## 六、上一轮成立的部分有没有回归

**没有发现指定四项的回归。**

- **C5。** `Spec:135–142` 对 base record 的补充成立。`K:1375–1395` 的 base 可复用条件及 `egwalker/walker.rs:443–451` 的合并条件支持这一补充。原来的普通删除、控制删除及级联合并论证没有被改坏。
- **D8、D9。** `Spec:89–100` 保留了从 `n₀` 重建报告的关键条件。MAIN 有 `a`，P 已隐藏它，随后 MAIN 的删除 `m` 被接受，再由 `h` 触发 hold。直接到达和 wake-up 两种历史下，D7 丢弃受污染判断对象及 runs，D9 从正确分支重建并报告 `m` 一次。`L/engine.rs:306–308,346–355` 支持同一 held 文档不再进入内核。
- **J1 的一般条件。** `Spec:59,177–190` 保留了判断副本必须显示该操作、判断前达到当前事务位置的要求。容量仍依赖所有分支的 totals。
- **keep before update。** `Spec:245,250` 保留了这项顺序，符合 `C/engine.rs:216–249`。无 `CommitInfo` 时没有 update，因此返回时保留已加载的树也成立。

## 七、新证据能否区分 OpId 顺序与应用顺序

**能。这个问题已经解决。**

`E/one_replica3.rs:174–179` 确实产生递减、随机、递增三类 ID。`:303–304,328–338` 分别使用 admission 顺序和 `BTreeMap` 的 ID 排序计算期望报告。

固定历史见 `:388–436`。

| 顺序 | OpId | 操作 | 文本 |
|---|---:|---|---|
| 1 | 900 | intent 1 插入 `a` | `a` |
| 2 | 100 | intent 1 插入 `b` | `ab` |
| 3 | 500 | intent 2 在中间插入 `z` | `azb` |
| 4 | 700 | Undo intent 1 | `z` |

两种顺序具有相同最终文本，却产生不同的报告。

| 顺序 | 删除报告 |
|---|---|
| Application order | `D(0,1), D(1,1)` |
| OpId order | `D(2,1), D(0,1)` |

`E/r3-controls.log:17–28` 记录了固定例和 seed 3、step 67 的随机例均在差分断言失败。需要准确说明，`BY_OPID` 改变的是 oracle 的排序，见 `E/one_replica3.rs:76–82`。

其余负对照也有实际比较失败。

| 负对照 | 首次失败 | 日志 |
|---|---|---|
| `NO_COALESCE` | seed 1，step 14，五个单字符删除与一个长度 5 的删除不同 | `r3-controls.log:1–8` |
| `NO_JOIN` | seed 1，step 13，四个插入与一个长度 4 的插入不同 | `:9–16` |
| `WRONG_VIEW` | seed 1，step 18，`MissingParent` 与成功不同 | `:29–36` |

`WRONG_VIEW` 使用 MAIN 状态的 clone 判断 proposal 操作，见 `E/one_replica3.rs:251–254`，这次已经排除了重复应用同一事件触发失败的解释。

`E/r3-1000.log:13–31` 的数字内部一致。

- 判断总数为 `47,587 + 10,039 + 7,748 + 2,039 = 67,413`。
- 报告比较总数为 `47,587 + 44,859 = 92,446`。
- 有 23,276 对相邻已接受操作出现 ID 下降。
- 2,503 是可区分两种排序的**操作与视图组合数**，不能解释为 2,503 个不同的操作。
- 204 是 `fed` 与规范化 oracle 不同的列表数，符合 `E/one_replica3.rs:357`。

拒绝路径也确实增强了。`:244–250,276–300` 在跳过拒绝操作之前取得 reference verdict，并检查 mixed 的拒绝输出和状态。`:117–122` 与 `Spec:160` 对实际比较字段的限定一致。

T3 采用的条件

\[
V+\Delta<M\le U+\Delta<L
\]

能够检出遗漏 `min` 的实现。举例取事件数维度 \(V=1,U=2,\Delta=1,M=3,L=4\)，视图内核允许，union 内核应当 hold。这里仍需实际执行未来的 T3。

### 未验证范围

作者提供的日志可以支持上述静态核查。`E/one4.py` 对原有 `one_replica2.rs` 的修改也解释了日志中的旧测试文件名。我没有独立运行测试，无法确认实际运行二进制与提供源码的逐字对应关系。

外层 `LogCorrupt`、真实 Store 事务、容量调度、并发屏障、P6 落地行为及未来 T1–T6 的执行结果均未验证。此前已成立且本轮没有改变的其他主题未重新审查。

---

**最终判定：不通过。**

剩余 BLOCKER 共 1 个。

- **R3-B1** — 文本 applied frontier 与同一快照的精确 R heads 相等，仍不足以保证损坏存储上的完整答案满足 D78 三选一承诺。
