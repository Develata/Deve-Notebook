> 历史记录。现行范围与状态见 [work/2-p5.md](../../work/2-p5.md)。

**结论：不通过，建议暂缓签署 r1。**

在 rules v1、日志和 R 索引正确、内核满足既有契约的前提下，我没有找到推翻 **C1、C2、C3 核心结论**的合法操作历史。分支视图可以承担判断，这个方向值得保留。

但 C4 尚未覆盖完整的事务生命周期，C5 的证据强度被高估，提交后的交接存在未解决的正确性问题。另外，可选的去掉 preview clone 方案有一个会改变持久化回执的具体反例。

以下均为对 bundle 实际文件的只读静态审查。没有联网、修改文件、构建或运行测试。文中的运行次数是作者报告的数据，我只核对了生成这些数据的代码和提供的计数文件。

为缩短引用，以下使用路径简写。

- `Spec` = `spec/2-one-replica.md`
- `K` = `code/crates/deve-crdt/src/text/egwalker.rs`
- `S/` = `code/crates/deve-ledger/src/store/`
- `C/` = `code/crates/deve-core/src/`
- `P5`、`P2d`、`S1` 等分别对应 `governing/` 下的文件。

# 一、BLOCKER

## B1 — C4 未解决同一副本先成功、后 hold、事务仍提交的报告丢失

**BLOCKER — Spec:80–112、132、153–156、188–189**

相关实现见 `S/engine.rs:210–232,306–372,517–535,671–700`，签署要求见 `P2d:180,196,203`。

构造以下历史。字符容量的首个非法值为 2，其他容量充足。

| 顺序 | 分支 | 操作 | 结果 |
|---|---|---|---|
| 既有 | MAIN | `a = Insert(0,"a")` | MAIN 文本为 `a` |
| 既有 | P | `p = Delete(0,1)`，父为 `a` | P 文本为空，MAIN 仍为 `a` |
| 本次 delivery | MAIN | `m = Delete(0,1)`，父为 `a` | admitted，MAIN 应报告一次删除 |
| 同次 delivery | MAIN | `h = Insert(0,"b")`，父为 `m` | 内核成功，store 容量检查 hold |

这里的删除不会减少累计插入字符数。`h` 正好到达首个非法值。

现有代码立即丢弃 `working.text`，但仍会提交 `m` 和 `h` 的 held 状态。此次事务具有有效的首次 admission。

草案同时规定：

- runs 与 working replica 一起丢弃。
- 同一文档第二次加载改用 union。
- union 不可用于提供分支报告。
- followed view 必须得到本次提交的报告。

本例中，union 在 `p` 后已经看不到 `a`，所以执行 `m` 时没有可见删除。重新加载 union 无法恢复 MAIN 所需的报告。

还有一个更隐蔽的变体。让 `h` 预先 parked，依赖 `m`，只提交一个产生 `m` 的命令。`m` 唤醒 `h` 并触发 hold，命令本身仍可 committed。`P2d:203` 明确指出，单独由唤醒产生的 hold 不会拒绝请求。

**影响**：Invariant O 允许副本缺席，因此即使 O 成立，已经存在的 viewer 仍可能漏掉一次真实提交。流也可能得到错误的空 step。

**最小修复**：明确第 189 行对第二次加载规则的优先级。保存每个文档的事务起始位置 `n₀`。对必须提供报告的 `(d,b)`，若其 working replica 被 hold 丢弃，提交成功后必须重新构造 `R(d,b,n₀)`，只报告 `[n₀,n₁)` 中已提交的可见行，禁止使用 union 的报告，并保证每行只报告一次。

如果第 189 行本来就打算如此处理，需要把它写进 C4 的独立事务行和证明，并相应收窄两次重放的上界。上述两个历史均应进入 T2 和 T4。

## B2 — 删除 `Reader::update_text` 会切断流的历史回放路径

**BLOCKER — Spec:226、241、245**

直接调用点为 `C/stream.rs:518–568`，尤其是第 562 行。

前置设计 `notes/live-view-design.md:74–81,117–128` 明确保留以下 fallback：

- step 被驱逐。
- stream 落后较远。
- `view_budget = 0`。
- 提交时无法计算 step 的字节数。

这些情形仍要在历史位置构造视图，执行下一次提交，得到该次提交的变化。

例如，流停在位置 `n`，之后发生：

1. `n+1` 插入 `"ab"`。
2. `n+2` 删除这两个字符。
3. 流恢复，之前的 step 均已驱逐。

当前 live text 为空，但流需要先收到插入，再收到删除。其分页还可能已经消费了插入中的第一个字符。仅有当前对象及当前可见文本不能重建下一步。

`S/view_replica.rs:281–305,321–362` 的 `update_text` 同时承担历史提交位置检查、admission 与 frame 的一致性检查，以及顺序更新。

**影响**：按第 241 行执行会留下直接的编译断点。简单改用当前 live text 则会破坏历史流的内容、offset 或版本。

**最小修复**：删除 `C/cache.rs:783` 对 live text 的重复更新，保留历史 `build_step` 所需的 `Reader::update_text`，或者明确给出保持相同历史位置和验证语义的替代调用。用上述历史在两个预算均为 0、step eviction、分页中途 eviction 下验证。

## B3 — D2 使用尚未提交的行做 trusted replay，违反已签署契约

**BLOCKER — Spec:22–27、85、114、153–156、208–224**

`S1:442–452,606` 明确限定 trusted replay 输入为 **committed, admitted logs**。

考虑已存在 MAIN 和 P 热副本的文档，执行一次 trial：

1. MAIN 操作 `m` 通过检查并写入当前写事务。
2. P 操作 `p` 以 `m` 为父。
3. D2 必须先将 `m` 应用到 P 副本。
4. 后续操作签名失败，整个 trial 恢复。

第 3 步的 `m` 已通过 admission，但尚未 committed，而且最终可能永远不会提交。

`S/engine.rs:218–231,395–432,450–486,595–604` 证实当前事务确实已经能看到该行和对应的派生索引。技术上可以设计这样的私有重放，现有签署文本却没有授权它。

此外，`P2d:186–190` 要求热命中时 trusted replay 为零，且不读取该文档的 `dag_log`。两个分支均为热命中的上述例子，按草案仍会发生 trusted apply。即使从内存提供 `m`，第一项计数也需要重新定义。

**影响**：正文第 8 行的“无需新规则”和签署修订表均不成立。按现有 A3 定义实现还可能直接触发验收失败。

**最小修复**：在修订表明确列入 S1 §9、P2d A3 和 P5 的相关计数。将例外严格限制为同一写事务中已经完成全部判断、日志写入和索引投影的行，恢复时全部作废。分别定义旧历史冷重放与本事务内分支更新的计数。网络输入、pending 和未经验证的 import 仍必须完整判断。

## B4 — 提交交接没有覆盖既有 `keep` 顺序和失败原子性

**BLOCKER — Spec:86–89、96–110、187–190、241**

现有 `C/engine.rs:217–249,269–274` 的先后顺序有正确性意义：

1. `prepare` 加载旧版本。
2. store 完成 settlement。
3. `Views::keep` 安装此前加载的视图。
4. `after_commit` 推进这些视图。
5. 全部成功后发布。

`P5:1024–1029` 甚至明确把“在 update 之后 keep”列为必须失败的负对照。

草案把更新 callback 移到 store 返回之前，同时保留 core 中的树和树的 `Loads`。没有说明这两部分如何交接。

具体风险是冷 proposal 树上的命令创建节点 `t`。`C/command/tree.rs:386–388` 和 `C/cache.rs:294–318` 会保留提交前的树。如果新 callback 已更新树、推进 `applied`，随后原有的 `keep` 再安装旧树，`C/cache.rs:349–359` 会替换刚更新的条目。下一次直接 delivery 一个以 `t` 为父的树操作，更新路径可能在旧树上缺失父节点，触发 `tree/moveop.rs:385–398` 的 materialization 错误。

另有一个独立失败窗口。处理多个 document/branch 时，第一个 viewer 已更新，第二个在 D5、读取作者、读取树或计算版本时发生 I/O 错误。D6 只规定清空缓存，未规定整个交接的发布结果。

而 `P5:254–260` 和 `C/engine.rs:80–101` 已签署明确行为：

- 提交仍然成立。
- 保留原始错误类型，停止共享 handle。
- 清除不可继续使用的状态。
- 本次提交不发布任何事件，包括此前已经更新的条目。

**影响**：可能产生旧树覆盖新树、合法输入触发停机，或者部分事件已经交付而另一些永久缺失。重发命令只能读到原回执，不能依赖重发补齐第一次提交的事件。

**最小修复**：给出一条完整的提交后顺序，保留 `keep(tree)` 在对应更新之前的要求。D5、tree update、viewer、版本和事件构造全部成功后才统一发布。明确普通存储错误、`StoreCorrupt`、reader stop、gap/reset 各自的出口和缓存处置。可选 step 字节计数失败按照前置设计单独处理。

T5 还需要覆盖进程没有退出、handle 仍然存在的故障注入。仅靠 crash barrier 无法验证这些行为。

## B5 — 可选 part 5 使用 trial 报告判定 `visible_changed` 有合法反例

**BLOCKER — Spec:179–180、243。仅阻断可选 part 5，不阻断保留 preview 的主方案。**

`P5:181,335–337,940` 要求在签名前的决策切面 `C` 计算 preview，且必须排除请求唤醒的其他操作。

构造两个按处理顺序排列的存活文档 `X < Y`：

1. 同一作者以同一 intent `I` 分别插入 `x` 和 `y`。
2. 准备一次覆盖两个文档的 `Undo(I)`，将产生 `Ux` 和 `Uy`。
3. 在该命令执行之前，收到一个合法签名的 `DeleteY(0,1)`，其 own-DAG parent 是插入 `y` 的操作，`auth_deps` 包含尚未到达的 `Ux`。该删除 parked。
4. `prepare` 在 `C` 上预览，两个文档都分别由一个字符变为空，因此两个 flag 都是 `true`。
5. trial 首先提交候选 `Ux`，它立即唤醒 `DeleteY`，删除 `y`。
6. trial 再执行 `Uy`。Undo 有合法 cover，但 `y` 已被另一个有效删除隐藏，报告为空。

这条历史的合法性可以逐项核对：

- `C/command/control.rs:21,114–158` 按 DAG 顺序生成操作并在同一 cut 预览。
- `C/command/mod.rs:306–328` 和 `S/command.rs:494–500` 显示给定请求、授权和父集后，可以预先确定 `Ux` 的 body 和 ID。
- `1b-b5.md:113–114,224,243,251` 允许跨文档 `auth_deps`。
- `S/command.rs:516–537` 在每个 frame 后执行完整 delivery。
- `S/engine.rs:228–232,450–486` 在下一 frame 前完成唤醒。
- `1b-undo.md:107–118` 保证其他有效删除仍然隐藏该字符。

因此，`Uy` 的 preview flag 是 `true`，trial 报告判据给出 `false`。

C5 即使完全成立也无法排除该反例，因为两次 apply 的起始状态不同。

**影响**：成功请求的持久化回执错误，重发仍返回错误结果。

**最小修复**：撤回第 180 行关于 trial 可以直接回答 preview 的结论，保留现有 clone。将这条历史加入控制命令的差分测试，检查回执、提交事件和重复请求。

## B6 — “every answer and error unchanged” 对损坏索引不成立

**BLOCKER — Spec:35–47、228**

这是对产品错误等价声明的反例，不推翻健康索引下的 C1。

构造以下历史：

1. MAIN 有插入 `a`，intent 为 `I₀`。
2. P 有插入 `p`，父为 `a`，同一作者，intent 为另一个 `I₁`。
3. 删除 `p` 的 R 索引行，保持其 admitted frame 和 `ops` 行存在。`S/testkit.rs:582–585` 正好提供这种故障注入点。
4. 导入一个授权正确的 MAIN `Undo(I₁)`，父为 `a`，无指向 `p` 的依赖。

现有 union 包含 `p`，所以 `K:1251–1278` 会枚举它。由于 `p` 不在 `a` 的过去中，它不可能位于本次可直接接受的 critical prefix 内。`K:1664–1672` 会向索引询问它。

查询经过：

- `S/replay.rs:24–27,100–110`
- `S/reach/frontier.rs:275–283`
- `S/reach/disk.rs:96–105,434–444`
- `S/disk.rs:180–183`

缺失的 R 行导致 `StoreCorrupt`。

新 MAIN 副本根本没有 `p` 这个候选，因此可以直接得到 `EmptyUndo`。健康存储上的答案确实是 `EmptyUndo`，但两个损坏存储上的错误结果明显不同。

`P5:988–989` 对 D78 已经采用更窄的损坏存储承诺，并要求实际探测到的缺行和存储错误不能被吞掉。

**最小修复**：把严格等价限定在正确存储和精确 membership oracle 上。明确损坏存储采用什么错误契约，保留实际读取失败的停止与传播规则，并增加上述注入对照。不要继续承诺无条件相同的错误集合。

# 二、SHOULD_FIX

## S1 — C4 的表没有穷尽现有出口，也混合了 frame 和 transaction 的结果

**SHOULD_FIX — Spec:96–110、168–172**

下表是需要补充或拆开的入口和出口。

| 缺失或含混的行 | 实际证据 | 最小修复 |
|---|---|---|
| 第一帧被拒，后续帧成功，最终整笔 trial 被拒 | `S/settlement.rs:445–458`，`S/command.rs:516–564` | 按整个 trial 的实际 apply 分类，不能以第一次拒绝分类 |
| restore 后成功提交拒绝记录或 waiting claim | `S/command.rs:223–260`，`S/settlement.rs:260–295` | 区分数据库提交成功与 trial 的操作提交成功 |
| 早期 lookup、bootstrap、Unrecorded 直接 abort | `S/command.rs:177–202`，`S/settlement.rs:210–228` | 明确哪些根本没有取副本，哪些可能已有 prepare 加载 |
| metadata-only commit，没有 `CommitInfo` | `S/command.rs:422–440`，`S/commits.rs:381–383` | 不产生事件，不重复推进 delivery 位置 |
| rebuild 提交前遇到 `StoreCorrupt`，或提交后重载树失败 | `S/rebuild.rs:40–70` | 与普通提交前错误分开，前两者必须停止 |
| 事务外取走热副本 | `S/metrics.rs:177–181` | 给 `metrics_take_replica(doc)` 定义新 key 和移除语义，或明确删除 |
| `ObservationBranch` 在判断前和判断中发生 | `S/mod.rs:655–662,588–595`，`S/engine.rs:199–209,302–305` | 前者正常 abort，后者走错误停止路径，注明删除前的差异 |
| reader 在没有活跃写事务时停止 handle | `S/stop.rs:17–26`，`S/mod.rs:576–586`，`P2d:173` | 先禁止借出，物理清空在下次可变入口或关闭时完成 |

特别是第一行，只需同一文档空文本上两个独立操作，先 `Insert(1,"x")` 越界，再 `Insert(0,"y")` 成功。signed entry 最终被拒，第二个操作仍然实际执行过。

D4 的思想可以正确处理它，但第 99 行单独看会给出错误的保留结论。

另外，`S/requests.rs:101–218`、`S/metrics_open.rs:94–106` 存在不接触文本的独立写事务。完整性声明应明确把这类事务归为不改变文本副本的一类，并明确排除故意制造损坏的测试接口。

## S2 — 第二次加载 union 的上界需要限定，B 有明确的退化负载

**SHOULD_FIX — Spec:138–158、188–194**

“一个事务至多重放同一文档两次”至多适用于特定的 judging miss 计数。

例如已有长 MAIN 历史，以及三个具有不同私有操作的 P1、P2、P3。三个分支均被订阅，文本预算为 0。一次 MAIN 插入需要判断 MAIN，并产生三个不同分支的可见变化。

`C/cache.rs:697–764` 目前就会为缺席的 watched 分支分别恢复视图。`C/engine.rs:103–109` 和 `C/events.rs:126–166` 允许上述订阅组合。

即使多个视图共用一次物理扫描，也需要分别构造其状态。union 无法提供三个分支的变化。若这些加载全部放在提交之后，事务内上界可以成立，但一次写调用的重放成本仍然超过两次。

另有一个完全不依赖订阅的退化负载。

设 MAIN 历史长度为 `N`，依次以独立 delivery 事务向 `k` 个此前未访问的 proposal 分支各导入一个操作，没有读者。预算足以容纳旧 union。

- 现有实现按 `DocId` 缓存 union，见 `S/hot.rs:7–14`、`S/engine.rs:309–329`。第一次加载后后续命中，约需处理 `N+k` 行。
- B 每次遇到新的 `(d,bᵢ)`，均须重放共同的 MAIN 前缀。总量至少为 `kN`，预算无限时还可能保留 `k` 份 MAIN 历史。

这里不会触发第二次加载 fallback，因为每笔事务只涉及一个新分支。

**最小修复**：分别列出物理扫描次数、kernel feed 次数、事务内峰值副本数和跨事务驻留数。将此 import 历史和冷 followed fan-out 纳入 A/B 比较，避免用 `k+1` 对 `k+2` 的驻留表概括所有负载。

## S3 — A 的第一次切换成本被高估

**SHOULD_FIX — Spec:143–147、160–164**

若只有 MAIN 的共享对象，首个 proposal 操作到达时并没有任何 MAIN viewer、watch 或必须保留的派生状态，可以直接将该对象继续作为 union 使用。MAIN 视图随后按需冷加载。

此时没有立即 clone 或 replay 的必要。

A 仍需要管理两种状态，未来 proposal 活跃时也确实可能节省得较少。但这个特例让 A 成为值得保留的较保守方案，特别是大量跨分支导入、很少读取 proposal 的场景。

**最小修复**：修正比较表，说明 A 何时必须额外物化，以及 B 对同一文档大量冷分支的代价。现有证据不足以证明 B 全面优于 A。

我赞同暂时保留拒绝后 drop。`P2d:180` 要求 trial 回滚的 clone 预算为零，现有内核也没有通用逆操作。主要缺口是 B1 的提交报告恢复和真实回放成本。

## S4 — `prepare` 的现状、借用及预算描述有误

**SHOULD_FIX — Spec:176–179、194**

有三处需要分开处理。

1. **stale edit 已经不重放第三份文本。** `C/command/edit/mod.rs:186–223` 从当前 `C` 调用 `diff_since` 和 `diff_since_named` 推导 `B`。`P5:351,1103–1114` 明确记录旧重放路径已删除，符合 D93。
2. **控制 preview 只有 warm 时 clone。** `C/command/control.rs:233–258` 的 cold 分支加载私有对象后直接修改它。如果要求冷控制命令在预算 0 下只加载一次，又要保留未修改的对象供 trial 使用，就必须说明何时复制和释放它。
3. **`for<'cut>` 只证明借用不能逃逸。** `S/command.rs:125–135,195–201` 将 cut 按值交给回调，`S/command_cut.rs:147–167,489–493` 显示 cut 本身会结束生命周期。简单把 slot 所有权放进 cut，不能保证 trial 取得该对象。

**影响**：可能重新引入 stale 路径重放，或者使冷控制请求的峰值和加载次数超过承诺。多文档 Undo 尤其需要说明是否保留全部原始副本直到签名开始。

**最小修复**：由 writer transaction 持有 slot，cut 只借用。分别写清 edit、stale edit、warm/cold control 的所有权与加载次数，以及 Unrecorded、SignerFailed 和 builder defect 各自如何归还或丢弃。

## S5 — C5 的规范化论证还缺少删除路径，且存在证明依赖回环

**SHOULD_FIX — Spec:29、93–94、118–128**

第 126 行诚实标出了第 3 步未证明。这一点是好的。不过欠缺的内容比“记录切分不同”更具体。

`C/stream.rs:235–264` 的 `join` **只合并插入**。删除的合并发生在：

- checked 路径 `K:978–1022`
- trusted 路径 `egwalker/reporting.rs:144–165`

两者都包含级联合并。

仅凭拆分不改变编辑语义，无法推出规范化列表相同。例如在 `abc` 上，从数学上等效的两串删除：

```text
Delete(1,1), Delete(0,2)
Delete(1,1), Delete(0,1), Delete(0,1)
```

按照现有合并规则，第一串保留两项，第二串合为 `Delete(0,3)`。

我没有证明这两种切分能由同一合法历史的两个真实 walker 产生，因此这不是一个已确认的内核反例。它说明证明必须排除该类型的切分，单独引用 `join` 不够。

此外，普通 Delete 按 prepare 文本位置取目标，见 `egwalker/walker.rs:1057–1116`。按内部字符编号遍历的是控制操作路径 `:1218–1296,1315–1368`。两者应分别论证。

最后，Spec:29 已将未来报告相等纳入状态相等，C4 的 lemma 使用这个相等，而 C5 又引用该 lemma。

**最小修复**：先证明逻辑状态的归纳不变量，然后独立证明报告规范化。对控制操作证明记录切分不改变级联删除的最终边界，或清楚保留这一项为待验证契约。

## S6 — 修订表遗漏 Invariant H 的其他组成部分和既有验收条件

**SHOULD_FIX — Spec:208–228**

除 B3 的直接冲突外，以下签署条款需要明确保留或修订。

| 已签署位置 | 缺失的处理 |
|---|---|
| `P2d:124–134,147–150` | checked reporting 改为 sink 后，拒绝和外层错误的零输出契约，以及原有等价测试 |
| `P2d:177–184` | H 还包含树、holds、retained delivery bytes、预算和 LRU。O 仅覆盖文本状态 |
| `P2d:182,197`、`P5:241` | 独立并发 Reader 不接触 hot。需要区分 writer 借用与 Reader 读快照 |
| `P5:254–260`、`architecture.md:92–97` | 精确 R heads、已消费 delivery position、gap、版本证明和提交后错误处理 |
| `P5:349–350,1295,1325` | 独立的 judging/view hit 计数以及已固定的 cold/stale replay 数 |
| `P5:1024–1029` | 命令实际加载时的联合预算判断、keep 时序、preview 私有性 |
| `P5:335–337,940` | 若实施 part 5，必须处理 preview 的签名前切面及排除 wake-up 的要求 |

另一个引用问题是 `S1:425–428` 本身仍把分支副本细节交给 P2，`P5:436` 才记录改交 P5 的勘误。Spec:220 应准确引用二者。

**最小修复**：用 O 替换 H 的文本等价子句，其余条款逐项保留。明确列出实际改变的验证和计数规则。

我倾向于接受 D79 的单一权威解释。只要 ledger 独占 live text 的写权，core 只借用，私有 preview 不作为第二个长期权威，`decision-log.md:96` 的原文可以保持。但 D86(4) 和 D109 已把这个变化交给 owner，见 `decision-log.md:89,46`，必须在签署记录中明确这个解释。

## S7 — 两个预算的设计可以成立，80 MiB 尚无对应的批准及测量依据

**SHOULD_FIX — Spec:186–196、224、285**

`decision-log.md:46` 的 D109 把 80 MiB 指定给 `view_budget`。草案改为 `replica_budget` 80 MiB，derived state 的预算待定。这是新的预算分配建议。

此外，第 193 行说 view budget 只有 viewers 和 steps，与第 187 行保留 fixed views、cuts、proposal trees 和 marks 的描述不一致。

`S/engine.rs:624–635` 的 D106 计费已经包含 `size_of::<T>()`。若新类型自身包含 totals，就不能再额外重复计入同一份 totals。拒绝的 apply 同样可能改变内存分配，归还时仍须重新计费。

**最小修复**：保留两预算方案作为候选，明确每类内存归属，分别报告驻留和瞬时峰值。将 D109 的 80 MiB 转移列为待签决定，并保持 D104 第 50 行的运行门槛，即 512,000,000 字节无 swap 容器、run A 的 `VmHWM ≤ 400,000,000` 字节。

# 三、NEEDS_VERIFICATION

## V1 — scratch 证据不能支持草案对 166,392 次比较的描述

**NEEDS_VERIFICATION — Spec:49、126、130、180、253、271**

`evidence/one_replica.rs:204–237` 中各计数的含义不同。

| 作者报告的数字 | 源码实际计数 |
|---|---|
| 121,348 | union、分支视图与独立 past 的判断比较 |
| 85,743 | 接受的操作数，也是直接比较 checked 与本分支 trusted 报告的次数 |
| 166,392 | 所有可见分支的增量 trusted 与冷重放 trusted 比较 |
| 213 | trusted 原始 runs 与已经规范化的 checked runs 不同 |
| 43,113 | union 与本分支规范化报告不同 |
| 15,629 | 接受的控制操作数量 |

关键差异在于第 223 行的 `if view == b`。其他可见分支没有执行对应的 checked reporting 对照。

第 48–62 行 `of_changes` 先把 checked 输出展开为单字符，再调用 `join`。所以第 225 行的 213 不能证明有 213 对原始 walker 报告彼此不同。

`evidence/one_control.rs:224–229,247–253` 只去掉比较右侧的 `join`，左侧继续规范化。它可以证明该不对称比较会失败，不能证明未来两个 `ChangeSink` 都省掉规范化时，T1 一定失败。

另外：

- `one_replica.rs:193–196` 在拒绝后直接继续，没有检查 sink 为空及完整状态不变。
- `:199–203` 对控制操作只累加异常计数，没有断言为零。
- `:235–237` 没有比较 frontier。
- `:250` 默认是 300 seeds。bundle 没有提供 1,800 seeds 的原始输出及 `common::replay_past::RefPast` 实现。

**最小验证**：修正计数标签，使用实际的新 checked sink 和独立的逐字符 oracle。加入不同 walker 状态、拒绝后继续操作、强制切分、交错删除与控制操作。对异常计数直接断言为零，并使负对照作用于生产规范化路径。

## V2 — 205/205 只能证明到达 settlement 计数点

**NEEDS_VERIFICATION — Spec:172**

我对原始文件做了只读计数。

| 文件 | settle | deliver | discard |
|---|---:|---:|---:|
| `evidence/count-ks.txt` | 205 | 23 | 0 |
| `evidence/count-nv1.txt` | 205 | 21 | 0 |

两组 settle 都是 `docs=1 applied=1`。

然而，`evidence/instr.py:4–20` 的计数点位于 `finish_settlement`。对照 `S/command.rs:219,254` 和 `S/settlement.rs:258,287`，它发生在真正的 `commit()` 之前，且同时用于 command 和 signed entry。

立即 hold 时的丢弃发生在 `S/engine.rs:346–355`，这个计数器没有记录它。

**最小验证**：将现有结论收窄到“205 次带成功 apply 的 settlement 完成统计，未观察到 discard 统计”。若要宣称全部持久提交且无丢弃，需要提交返回点、立即 hold 丢弃点和实际请求结果的对应证据。完整负载 driver 不在 bundle 中，不能据此独立验证完整负载的推断。

## V3 — T1–T5 仍然漏掉若干能让错误实现通过的情况

**NEEDS_VERIFICATION — Spec:249–272**

| 测试 | 仍可能通过的错误实现 | 最小补充 |
|---|---|---|
| T1 | 两个入口共享同一错误，或拒绝时已经输出部分 runs | 独立 oracle、完整错误字段、零输出及后续状态检查 |
| T2 | 永远丢弃所有副本，O 真空成立 | 断言实际 residency、LRU 顺序、charge、hit 与 replay；沿用 `S/testkit.rs:692–721` 的完整 H 检查 |
| T2 | 事务中途加载，漏报此前已 admission 的行 | 分支冷加载前已有本事务 MAIN 行，验证严格的报告区间 |
| T3 | 错用 MAIN 判断 proposal，但恰好 verdict 相同 | 构造必须依赖 proposal 私有父的操作 |
| T3 | 只测小 store limit，没有真正触及 kernel 边界 | 三个计数分别验证严格不等号、隐藏字符、跨分支累计及大于 `u32::MAX` 的配置 |
| T4 | 同内容但不同 step 划分，恢复时 `BadOffset` 或 `TooLarge` | 在插入中途分页，驱逐后从历史重建，比较 offset、字节数、版本和 runs |
| T4 | 仅依据文档 `seq` 推进，忽略 tree-only 提交 | 验证空变化提交、tree-only、其他文档提交和 proposal 的 MAIN fan-out |
| T5 | crash 后重开正确，但存活 handle 已发布部分结果 | 注入提交后的普通 I/O、`LogCorrupt`、reader stop 及第二个 viewer 更新失败 |

另外，rebuild 后日志内容可能完全相同。仅比较 O 无法发现旧副本仍在缓存。第 272 行必须真的检查缓存被清空，不能只比较冷加载结果。

这些检查可以放入现有 T1–T5，无需新增验收矩阵行。

# 四、核对后成立的部分

## C1 — 内核局部性成立于现有健康输入契约

我检查了以下路径，没有找到合法、索引正确的 verdict 或错误字段反例。

| 检查 | 源码证据 | 结论 |
|---|---|---|
| `text_parents` 与 `parents` | `S/engine.rs:913–936` | 精确复制，`auth_deps` 单独携带 |
| R 索引的过去判定 | `S/replay.rs:24–27` | 查询由 `op.parents` 构成的 R 过去 |
| Undo 候选 | `egwalker/store.rs:608–617`，`K:1251–1279` | 仅枚举相同作者和 intent 的主操作，再过滤过去 |
| Revert 候选 | `K:1281–1325` | 查不到、类型错误、在过去之外均返回相同的 `InvalidRevert(event.id)` |
| critical prefix | `K:1094–1121,1664–1672` | 前缀内直接接受，外部才询问 oracle |
| retreat/advance | `egwalker/walker.rs:854–881,2012–2063` | 逆拓扑退回、正拓扑推进，控制操作的计数顺序合理 |
| 越界及拒绝恢复 | `K:1441–1484,1513–1560,1726–1754` | fast path 和普通路径使用对应父版本的可见长度，拒绝后恢复 prepare |
| 错误优先级 | `K:1182–1250,1744–1761` | 与 `1a-semantics.md:48–55` 一致 |

这里需要两个限定。

第一，Spec:47 的描述过强。past 判定部分来自副本的 critical prefix，剩余部分才访问 R 索引。

第二，`InvalidRevert` 在 ledger 的正常路径属于 stage 9，见 `1b-b5.md:226–229`、`deve-ledger/src/views.rs:105–125`。如果 stage 9 通过而内核仍报告它，`S/engine.rs:384–391` 会将其解释为存储损坏。草案第 42 行应改正这个分层。

`1b-undo.md:54–66` 的 horizon 原本涉及 ledger past，但 `1b-b5.md:184,309` 在 rules v1 禁止 epoch manifest，因此当前结论不受这一扩展规则影响。

## C2 — 闭包及其推论成立，需要补齐量词

`deve-ledger/src/rules.rs:83–109,115–134` 确保依赖先 admitted，`views.rs:25–27,48–75` 确保 own-DAG 父的目标和分支可见性。

因此对任意 `p ∈ V(d,b,n)` 和 `q ∈ parents(p)`，

\[
\operatorname{seq}(q)<\operatorname{seq}(p)<n,\qquad
\operatorname{branch}(q)\in\{\mathrm{MAIN},b\}.
\]

闭包成立，与 `1b-b5.md:334–342` 一致。

**NICE_TO_HAVE — Spec:53、59、63**：第三个断言应显式限定 `target(e)=Doc(d)`，且 `next_seq` 是本次判断之前、包含当前写事务先前 admissions 的位置。新判断还需要 `e` 尚未 admitted，这由 `S/engine.rs:185–194,450–459` 保证。

补齐这些条件后，C1 与 C2 推出分支判断和 union 判断的非容量 verdict 一致。

## C3 — `min(limit, u32::MAX)` 正确，且必要

令 `U` 为 union 的三项累计量，`V` 为某分支对应的量，`Δ` 为本次操作增量，`M=u32::MAX`。逐分量有 `V≤U`。

现有容量条件是

\[
(U+\Delta<L)\land(U+\Delta<M).
\]

草案采用的条件是

\[
(U+\Delta<\min(L,M))\land(V+\Delta<M).
\]

前一项已经蕴含后一项，因此两者等价。

代码依据为 `egwalker/store.rs:557–566`、`S/engine.rs:671–700,738–750`、`S/mod.rs:266–296`。

成立还依赖以下现有行为继续保留。

- 累计的是全部插入 Unicode scalar，包括已隐藏的字符。
- parent links 只统计 own-DAG parents。
- 新产生的容量不足在内核有效性检查之后处理。
- 已经 held 的文档仍按 B5 在通过 stages 7–10 后直接 held，见 `S/engine.rs:306–308`、`1b-b5.md:250–252`。
- `DependsOnHeld` 不使整个 dependent 文档进入 capacity hold。
- 原始 `u64 Limits` 继续用于持久化和 open 时的 raise/lower 比较。截断只发生在容量判定，见 `S/lifecycle.rs:133–141,195–210`、`S1:367–379`。

imports 仍走逐帧完整判断和 fixpoint。固定输入顺序下，上述论证成立。不同实现的耗时可能改变软时间切片边界，`S/engine.rs:119–136` 和 `S/mod.rs:518–552` 不保证两次运行具有相同批次边界。

## C4 — 纯文本状态归纳大体成立，事件归纳尚未成立

在明确区分 trial 是否保留、引入正确的 D2 和 D5、并解决前述签署问题后，D1–D6 对纯文本状态是合理的。

特别是：

- D2 必须同样适用于 union 的再次使用。例如 MAIN `m₁`、P `p₁`、MAIN `m₂`、P `p₂`，其中 `p₂` 以 `m₂` 为父。复用 union 前漏掉 `m₂` 就会产生 `MissingParent`。
- D4 的 `seq` 检查是必要的。副本在事务中途加载，即使尚未执行自己的 checked apply，也可能已经包含待回滚的行。
- hold 后立即丢弃是必要的。成功的内核 apply 可以尚未获得日志位置。
- D5 必须覆盖留在 LRU 中、没有被本次判断取出的其他分支副本。

`S/engine.rs:395–432` 和 `S/commits.rs:334–342` 支持 admission 次序与文档 `seq` 次序一致这一归纳基础。

但 O 只约束 resident 状态。它没有约束某个必须报告的分支是否已经完整、恰好一次地交给 core。这就是 B1 所缺的独立条件。

## C5 — 同序前缀的控制报告有合理依据

`egwalker/walker.rs:1180–1205,1218–1296,1315–1368` 的控制操作确实先计算最终效果，再按内部字符编号处理触及区间。每个字符只发生净可见性变化，避免同一控制操作内部的中间状态泄漏。

这是支持 C5 的实质证据。仅有相同事件集合还不够，相同的 `seq` 应用顺序很重要。

另外，从更新后的同一分支文本中按 `(OpId,offset,len)` 读取旧字符是可行的。`egwalker/reporting.rs:66–87` 明确支持读取已隐藏字符。因此提交之后、驱逐之前进行借用交接，本身具有正确的基础。

仍须保持三种不同的位置：

- 文档日志位置 `seq`。
- 分支的精确 R heads。
- 整个 delivery 的 generation、number、fingerprint 和 scope version。

`C/version.rs:203–250` 显示文档 scope 的版本还包含树 heads。`C/cache.rs:685–695,812–830` 显示即使没有可见文本变化，也可能需要提供新的版本和空 delta。`S/commits.rs:168–188` 则要求校验 delivery 位置。

仅将这些状态合并为一个文档 `seq`，无法维持 condition V。

# 五、未覆盖范围

- 没有独立运行作者的随机历史、负对照、smoke 或 benchmark。
- 没有完整形式化证明优化 walker、任意记录切分及 control cascade 的等价性。
- 前置 P6 step 1 在 bundle 中只有设计说明，尚不能核对其最终实现。
- 没有验证新 API 能否通过 Rust 借用检查、真实的 reader/writer 竞争、进程崩溃恢复或实际内存峰值。
- 不对 rules v2、adoption 或 tree 共享方案作正确性背书。

**最终裁决 — BLOCKER**

1. **B1**　成功 admission 后发生 hold，缺少分支报告的强制恢复规则。
2. **B2**　删除历史流仍然需要的 `Reader::update_text`。
3. **B3**　D2 违反现有 trusted replay 输入及热命中验收契约。
4. **B4**　提交交接未保证树的安装顺序及失败时的原子发布。
5. **B5**　可选的 trial 替代 preview 会在合法跨文档唤醒历史上写错回执。
6. **B6**　损坏 R 索引下，产品错误完全不变的声明存在反例。
