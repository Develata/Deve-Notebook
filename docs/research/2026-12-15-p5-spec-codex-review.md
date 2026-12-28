# P5 spec r1: codex-reviewer's review

> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Verbatim (`gpt-6.3-astra`, max, read-only, 2026-12-15) of `docs/work/2-p5.md` r1 at `636c05ad9`. Verdict: BLOCK, 5 blockers, 14 should-fixes, 1 nit, 1 to verify. The answers are in the spec's "Changes in r2".

**BLOCK。建议暂缓签署 r1。** 我发现 5 个阻塞项，其中包括一个可以直接用已冻结向量证明的回执变更、两个涉及事务隔离和故障恢复的问题，以及一个超过服务器内存目标的合法输入。

审查基线已核实为 `main@636c05ad9ec1e02c3e89c6abd7aa974fb10cc9c8`。开始和结束时工作树均干净。全程只读，没有修改文件，没有运行拟议的 Cargo 验收或性能测试。

以下 `P5` 均指 `docs/work/2-p5.md`，行号与用户嵌入稿一致。严重程度中的 `SHOULD_FIX` 为应修复项，`NICE_TO_HAVE` 为 nit。

## 一、阻塞项

### B1. Owner 6 错误估计了隐藏字符规则的持久化影响

**BLOCKER** -- P5 §P5-6 6b:200–202、§Owner 6:288–291 -- `docs/work/2-s1.md:205–206,219–225,670,680`、`docs/work/2-s2.md:849–850`、`docs/research/2026-12-05-s1-record-vectors/gen_record_vectors.py:1006–1020`

**失败机制**

S1 明确规定，成功的 `--merge` 详情 `0x0004` 和拒绝的 `BaseConflict` 详情 `0x0010` 共用区间拆分规则。

仓库已有成功回执向量 `X2-committed-merge-overlaps`，正好就是 owner 6 讨论的案例。我读取原始向量，独立复算了修改前后的指纹。

| 项目 | 现行 S1 | Owner 6 推荐方案 |
|---|---|---|
| 重叠区间 | `[2,2), [2,3)` | `[2,3)` |
| `detail_bytes` | 34 | 21 |
| Receipt fingerprint | `2930633821454dfe…` | `a6c25913ec3b1118…` |

原始指纹与仓库向量完全一致。修改后的指纹来自保持其他字段不变、按 S1 errata 重新计算的结果。

**影响**

“只改变拒绝详情”的签署依据错误。成功回执的内容、指纹及分页身份都会改变。推荐规则还没有定义文首、文末，以及两个幸存字符之间的锚点全部消失时如何归属新字符。

**最小修复**

将 owner 6 明确改成同时涉及两种详情的语义变更，补齐 sentinel、全部目标消失、多个缺失区间等情况。保留旧 X2 作为存储兼容性向量，新增语义变更后的成功和拒绝向量，明确旧回执不得重新解释。或者保留 S1，实施隐藏字符顺序查询。

在补足这些信息前，不建议接受当前推荐。

### B2. 流式签名在第二帧失败时没有完整的回滚路径

**BLOCKER** -- P5 §P5-4 Seam:136–151、Tests:175、§Owner 3(c):276 -- `docs/work/2.md:269–283,501–505`、`docs/work/2-s1.md:321,333–349`、`docs/work/2-p2d.md:167–184`、`crates/deve-ledger/src/store/engine.rs:298–306`、`crates/deve-ledger/src/store/settlement.rs:177–205,229–236`、`crates/deve-ledger/src/store/mod.rs:464–469`

**失败机制**

第 3 步把 signer failure 归入 `prepare` 返回的未记录结果，第 4 步却规定在 trial 请求下一帧时才签名。两者之间存在实际的失败窗口。

构造以下执行序列。

1. 第一帧签名并进入 trial，修改了驻留树，或者唤醒另一个文档的 pending op。
2. 被唤醒的 op 在 stage 12 进入 hold，修改 `self.held`。
3. 第二次签名返回 `DeviceKeyUnavailable`。
4. 事务直接 abort，或者签名错误经 `?` 离开 settlement。

redb 的 abort 不会回滚 Rust 对象。直接 abort 会留下错误的驻留树、hold 或 replica。沿用当前 `finish_write` 的错误传播则会停止句柄，与 owner 3(c) 的可重试语义冲突。

现有 signed settlement 已经显式恢复树、撤销 `new_holds`，并在 commit 后发布缓存和 retained delivery bytes。r1 第 6 步遗漏了这些必要效果，甚至写成了 `update nothing else`。

**影响**

未记录的请求仍可能改变同一存活引擎下一次判断的结果，违反 trial isolation 和 Invariant H。

**最小修复**

将延迟签名失败建模为 settlement 内部的独立结果，统一经过清理路径。

- 释放 table guard，恢复 savepoint，丢弃所有受 trial 影响的 replica，撤销新增 hold，必要时重载树。
- 签名失败不写 record、`rejected_seen` 或 event。成功清理后允许同一句柄重试。
- row 8 的签名前拒绝也明确经过成功 restore 后再写记录，`failing=None`。
- restore、commit 或真实存储错误继续停止句柄。

增加第 2 帧和末帧签名故障注入，覆盖跨文档 wake、hold、树变化，以及原句柄上的下一次读、写、订阅和 reopen。

### B3. Genesis 的 own-claim 例外不能保证等待请求恢复

**BLOCKER** -- P5 §P5-4 Product signed entry:159、§Owner 4:283–286 -- `docs/work/2-s2.md:175,212,416,1482`、`docs/work/2-p4b.md:100,126–132`、`docs/work/1b-b5.md:458,463–464`、`apps/deve/src/identity_store.rs:157–174`、`crates/deve-ledger/src/store/identity.rs:99–108`

**失败机制**

使用仓库中的 B5 fixture，在空 store 上执行：

| 步骤 | 请求 | 结果 |
|---|---|---|
| 1 | `[g1,t0]` | `t0` 缺少 `c0`，整个 trial 回滚，留下 claim A |
| 2 | 重发 A | 即使忽略自己的 claim，仍然缺少 `c0` |
| 3 | 用新请求提交 `[c0]` | `c0` 依赖尚未提交的 `g1`，留下 claim B |
| 4 | 再重发 A | B 使 store 非空，得到 `InitLedgerNotEmpty` |
| 5 | 新请求 `[g1,c0,t0]` | 同样因已有 claim 被拒绝 |

`request abandon` 不删除服务端 claim。类似地，首笔包含 genesis 和坏帧的请求留下 rejected record，也能阻止后续初始化。

这是继承自 Q-P4b-7 的可恢复性缺口。Owner 4(b) 只解决了其中一次重发的入口检查。

**影响**

仅通过合法的产品提交接口，就可能进入无法完成初始化的持久状态。

**最小修复**

要求 owner 明确 bootstrap 的产品规则。最小范围的候选方案是，在没有完成 genesis 前，仅允许符合 P4b 首笔形状的单帧请求进入 settlement，其他请求在产生 claim 或 rejected record 前返回未记录结果。同时定义已经存在孤立记录时的恢复办法。

保留匹配终态回执和 `RequestConflict` 的优先级。补充上述序列、首次 rejection、进程重启以及两套配置竞争的测试。这需要 S2 erratum，不应修改 B5 的 admission 规则。

### B4. 视图更新失败被错误地归入普通缓存失效

**BLOCKER** -- P5 §P5-3:126–128、§P5-4:167,171、§P5-5:180,184 -- `docs/work/2-s1.md:449–450,562`、`docs/work/2-p2d.md:167–173`、`docs/work/2.md:517`、`crates/deve-ledger/src/store/replay.rs:48–60`、`crates/deve-ledger/src/store/mod.rs:457–478`

**失败机制**

r1 把 gap、generation 变化和 failed update 统一处理为丢弃缓存项。然而 proposed `apply_admitted_reporting` 自身会返回 `LogCorrupt`，现有 store 将这种可检测的 replay 失败映射为 `StoreCorrupt`。

反例是一个已经成功提交的事务，先更新 `MAIN` 的 view，再更新 proposal view 时出现可检测的损坏。如果仅丢弃后一个缓存项，引擎仍可能继续接受命令和发布不完整事件。

**影响**

违反 P2d 已签署的共享停止语义，并影响 P6 的 C30。成功提交的持久回执和失败的视图更新还可能被错误地当成同一种事务失败。

**最小修复**

明确区分三种结果。

- 缓存缺口、淘汰和 generation 变化允许重新物化。
- 可检测的日志、索引或物化损坏必须设置共享 stop，首次返回 `StoreCorrupt`，后续返回 `StoreStopped`。
- 已成功提交的记录保持有效，不发布部分事件，重新打开后通过原请求恢复回执。

增加 commit 后第二个 view 更新失败的测试。P5-3 的错误测试也应只要求可检测的不一致返回错误，不能声称任意错误 membership 布尔值都能被识别。

### B5. 一次合法 Undo 的事件输出即可突破 768 MB

**BLOCKER** -- P5 §P5-3:126、§P5-5:180–184、§P5-6 6d:211、§Owner 9–10:294–295 -- `AGENTS.md:38`、`docs/work/1b-undo.md:104–110`、`docs/work/2-s1.md:124`、`crates/deve-crdt/src/text/mod.rs:22–28,40–48,72`、`crates/deve-crdt/src/text/egwalker.rs:935–957,1723–1729`、`crates/deve-model/src/id.rs:9,17,58–62`

**失败机制**

现有 `apply_reporting` 会把重新出现的字符展开为 `Vec<VisibleChar>`。每个元素至少包含：

- `OpId` 32 B 和 offset 4 B。
- `char` 4 B。
- `ActorId` 32 B。

合计至少 72 B。`char` 的大小也可由 [Rust 官方布局说明](https://doc.rust-lang.org/std/primitive.char.html#validity-and-layout)核实。

构造一个合法文档，分块写入 12 MiB ASCII，随后用一个 Delete 隐藏全部字符，再 Undo 这个 Delete。

仅重新出现的字符载荷就需要

\[
12\times2^{20}\times72
=905\,969\,664\ \mathrm B
=864\ \mathrm{MiB}.
\]

尚未计入 kernel、redb、rope、view cache 和分配器开销。`visible()` 全量比较有相同风险。

**影响**

即使缓存预算为零、每次只构造一个签名帧，仍可能因一次合法控制操作耗尽服务器内存。事后将事件压缩为 rope runs 无法消除已经产生的峰值。

**最小修复**

在批准 owner 10 前，明确支持按 run、区间或有界 sink 报告变化，以及按流比较可见内容。保留成功前不公开事件的保证。增加上述大删除的 undo/redo、冷加载和 `visible_changed` 对照测试，实际测量峰值。

这里给出的是现有表示下的载荷下界，尚未运行内存实验。

---

## 二、应修复项

### S1. `CommandCut` 的生命周期可实现，但缺少完整预检和请求内部依赖模型

**SHOULD_FIX** -- P5 §P5-4:136–155、§P5-6 6a–6b:195–203 -- `docs/work/2-s2.md:619–622,650–656,836–840`、`crates/deve-ledger/src/store/disk.rs:146–164`、`crates/deve-ledger/src/store/reach/disk.rs:509–513`、`docs/research/2026-12-15-p5-study-codex.md:1172`

单 writer 和同一 write transaction 足以排除另一个 writer 插入提交的竞争。[redb 5.0.0 的官方契约](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.restore_savepoint)也确认了独占 write transaction、savepoint 的 dirty 限制及 restore 所需的可变借用。

仍有两个缺口。

1. `Prepared` 不能持有 `CommandCut`、`AccessGuard`、迭代器或依赖事务行的惰性计算，否则 trial 写入和 restore 无法安全进行。
2. 第二个 Insert chunk 的 parent 是第一个尚未 admission 的临时 op。直接对数据库调用 `covers_L` 无法证明它已经覆盖 grant 和 creating Move。

**影响** -- 实现可能把后续检查推迟到第一次签名之后，或者重复记录 `auth_deps`，改变永久 OpId。

**最小修复** -- 规定 `prepare` 用独立于返回计划的短生命周期，采用等价于 `for<'cut> FnOnce(CommandCut<'cut>) -> Result<Prepared<P>>` 的约束。先在紧凑的临时依赖图上完成整批 body、OpId、G9 和 preview，再按冻结输入重新生成并签名。`P` 可以借用外部请求和 signer，不能借用事务行。参见 [Rust 高阶生命周期约束](https://doc.rust-lang.org/reference/trait-bounds.html#higher-ranked-trait-bounds)。

### S2. Parked 的两个判定规则互相冲突

**SHOULD_FIX** -- P5 §P5-4:141,148,175、§Owner 3(a–b):274–275 -- `docs/work/2-s2.md:163,175,181–197`、`docs/work/1b-b5.md:58,223–224`、`crates/deve-ledger/src/store/settlement.rs:306–318`

第一帧 copy-refused，第二帧引用第一帧时，第二帧可以停在 parked。正文要求记录第一帧拒绝，owner 3(b) 的绝对表述却要求整个句柄停止且不记录。

仅检查前面是否恰好有一个 rejection 或 hold 也不够，它可能与 parked op 没有任何依赖关系。

**影响** -- 同一个输入可能得到永久拒绝或无记录停止两种结果。

**最小修复** -- 固定按 occurrence 保留早期拒绝，再检查最终状态。明确由失败前置 op 解释的 parked 与缺少外部依赖的 builder defect 的区别。两类均不得进入 waiting。另将第 141 行的 `any claim` 限定于 command 路径，共享入口必须保留 signed entry 同摘要 claim 的重判。

### S3. 永久字节的独立一致性门槛目前无法执行

**SHOULD_FIX** -- P5 §P5-0 Vectors:98–102、§Owner 2:272 -- `docs/research/2026-12-15-p5-study-codex.md:269–288,329–349,356–359`、`docs/work/2-s2.md:485–491`

旧研究的大部分方法只公开了长度和摘要前 12 个十六进制字符。部分样例还明确说明不具备可执行的 base。

48 位摘要前缀不能完成规范规定的完整字节和完整摘要比较。`one valid vector per method row` 还可能使同一行的 `doc.create` 与 `dir.create` 只覆盖其中一个。

**影响** -- 实现者可能在实际没有完成独立全量核对时冻结永久格式。

**最小修复** -- 为每个方法分别提供原始字段、完整请求十六进制、完整 SHA-256 和预期结果。两种 alias put 分开覆盖。用第二个独立编码器重算全部向量，以 Rust 和独立生成器的逐字节比较作为可执行门槛。

同时统一 P5 第 57、108、314 行的 errata 范围，当前分别写成 3–5 和 2–7。

### S4. 编码负例混合了合法输入、语义错误与无法由 encoder 表达的坏字节

**SHOULD_FIX** -- P5 §P5-0:89–94,102、§P5-1:114–115、§Owner 3(h):281 -- `docs/work/1b-b5.md:57,68–72`、`docs/work/2-s2.md:138,950–955,978,1153–1156`

具体反例包括：

- 空 base 对 `anchor.create` 合法。空 `redo.ops.targets` 按 owner 3(h) 是记录型语义拒绝。
- NUL 对树节点名违反 G9。组合字符必须原样保留。
- alias 拼写在普通命令解析后不进入摘要，但 alias 修改命令的 `name` 本身必须进入摘要。
- 非法 option tag、trailing bytes 无法通过只有合法 variant 的 typed emitter 构造。

**影响** -- 两个实现可能对同一输入分别返回协议错误、持久拒绝或成功，甚至计算不同的摘要。

**最小修复** -- 将测试拆分为合法编码、非法二进制、协议参数拒绝和 settlement 拒绝四组。指定每例的负责 part 和预期 row。P5-1 增加严格逆向解码测试，或者把坏字节明确交给 P6，保留 P5-0 原始向量。

### S5. Undo/redo 的候选集与重复控制操作没有定义完整

**SHOULD_FIX** -- P5 §P5-2:119、§P5-6 6d:211 -- `docs/work/2-s1.md:297,679`、`docs/work/2-s2.md:755–763`、`docs/work/1b-undo.md:43–49`、`crates/deve-crdt/src/text/egwalker.rs:1139–1143`

`intents` 索引包括每个 admitted op。仅按 `B` 的 closure 和 branch 过滤，仍会留下控制操作和治理操作。

另一个反例是使用新的 request ID，重复已有控制操作的 base、intent 和授权。构造出的 OpId 可能已经在 `C` 中。直接对 preview replica 再 apply 会得到 `DuplicateEvent`。

**影响** -- 产生多余控制 DAG、错误的 `EmptyUndo` 判断、错误的 `visible_changed`，甚至把合法重复操作误诊为损坏。

**最小修复** -- Undo 仅选择 `Insert/Delete/Move`，redo 仅接受 `Undo`，明确排除 `Revert`。控制 preview 采用集合并语义，已经存在的控制 OpId 不再 apply，正确返回 `duplicate` 和无新增可见效果。

### S6. 多重拒绝的优先级仍未冻结

**SHOULD_FIX** -- P5 §P5-6:200–207、§Owner 3(d,e,h):277–281 -- `docs/work/2-s2.md:664–668,730–734,777–790,1206–1214,1261–1270`、`docs/work/1b-b5.md:57`

至少还有以下可区分结果的输入。

| 输入 | 未确定的行为 |
|---|---|
| Alias CAS 已失效，同时缺少授权或时钟 | `AliasChanged`、`AliasNotAuthorized` 或 `ClockUnavailable` |
| `B=ab`，`C=aXb`，splices 为 `[(1,0,""),(2,0,"!")]` | 空 splice 是否参与 dirty-gap 判断 |
| 文档已进入 TRASH，同时文本目标被并发删除 | `MovedToTrash` 或 `RunBroken` |
| 非法树名、超长 anchor message、保留节点作为移动对象 | 参数层拒绝或签名前记录拒绝 |

**影响** -- 特别是 CAS 与时钟冲突时，结果直接决定请求是否永久占用 request ID。

**最小修复** -- 在 owner 3 的 erratum 中增加多错误优先级表。建议先 CAS 比较，再按旧分支、目标分支顺序检查授权。混合空 splice 在完整顺序和范围检查后移除，保留原始 `splice_index`。参数层限制与语义拒绝分别冻结。

### S7. `At=anchor` 缺少产品读取规则

**SHOULD_FIX** -- P5 §P5-5 Reads:183–185、§Owner 3(g):280 -- `docs/work/2-s2.md:1123,1141,1151–1153`、`docs/work/1b-b5.md:346–352,465–466`、`crates/deve-ledger/src/views.rs:30–32,135–150`

B5 允许 Anchor 的 Frontier 包含治理 op。构造一个合法 Anchor，payload 为 `{g7}`。`g7` 通过 `auth_deps` 引入 `tX`，其 MAIN 视图包含 `Xab`。

把 `anchor(id)` 直接转换成普通 `frontier({g7})` 的分支 containment 检查，会遇到治理 op 没有 branch view 的问题。

**影响** -- Peer 或 signed entry 已经合法提交的 Anchor，可能无法由产品 API 读取。`anchor.list` 的 repository cut 也不能仅从文档和树的 heads 构造。

**最小修复** -- 独立规定 Anchor ID 的解析、类型检查、分支不匹配及不存在时的错误。对已验证的 Anchor 使用 B5 的 `view(closure(payload), anchor.branch)`，增加治理 head、空 Frontier、跨分支和固定 cut 翻页测试。

### S8. 两个公开读取决策没有进入 owner 清单

**SHOULD_FIX** -- P5 §P5-5:183、§Boundaries:264、§Owner:267–296 -- `docs/adr/0024-remote-client-mode.md:73–78`、`docs/work/2-s1.md:687`、`docs/work/2-s2.md:1106,1216`、`docs/research/2026-12-15-p5-study-codex.md:906–915`

- `committed_after` 被定义为 admitted 且在 cut 外。对于任意 Frontier，一个操作可能更早提交但处于并发分支，时间意义上的 after 并不成立。
- alias fingerprint 采用带长度的 `str(name)`，而存储 key 是裸 UTF-8。合成 `main` 是否计入 hash 输入也没有明确到字节级。

研究已经把这些标成需要 owner 的公开合同决策，r1 将其直接写入正文。

**影响** -- P6 的 cursor 兼容性和后续客户端 overlay 判断可能依赖未经确认的语义。

**最小修复** -- 增加 owner 项，明确 inclusion 是集合关系还是提交时间关系，独立返回 branch visibility。固定 alias hash 的行边界、排序及合成 `main` 的参与规则，提供空表和多行向量。若改变 ADR 0024 的语义，同步提交 ADR。

### S9. Scope 的交接表缺少几个可验收的具体归属

**SHOULD_FIX** -- P5 §Scope R5–R7、T7–T8:34–37,46–47、§P5-5:185、§P5-6:216、§Not in P5:306 -- `docs/work/2.md:508`、`docs/work/2-p2b.md:361`、`docs/work/2-p2e.md:213–216,307–310`、`docs/work/2-s2.md:250,516–517,852–855,890–892`

主要交接职责均能在 Scope 找到。以下事项只有总括引用，或仅在后文交给下一阶段，尚缺少明确的实现与验收归属。

| 来源 | 缺口 | 最小修复 |
|---|---|---|
| S2:250,852–855,891 | 重发时从原始 `B` 和回执重建 next base | P5-5/6 增加 API 和测试，治理命令保持原 base |
| Plan:508、P2b:361 | 同一 store 重建前后完整 `k1` 视图和历史页相等 | P5-5 明列逐 ID、逐页比较，包含真实 alias 写入 |
| S2:516–517 | 大拒绝详情、inline、旧 fingerprint、waiting judgment 的完整验收 | P5 验证真实命令生成的存储内容，P6 明确承接 wire 和过期行为 |
| S2:890–892 | `k1` stale delete 确实选中 `a`，以及 lease 重启和过期后投递 | P5-6 增加具名测试 |

其中 next base 尤为重要。Receipt 不保存原始 base，不能从当前 tip 或单独的 `request.status` 重建。

### S10. Delivery slice 的硬上限表述与现有行为冲突

**SHOULD_FIX** -- P5 §P5-4:169,175 -- `docs/work/2-p2d.md:198,211`、`docs/work/2-s1.md:330`、`crates/deve-ledger/src/store/engine.rs:104–110`、`crates/deve-ledger/src/store/mod.rs:401–407`

配置 64 KiB slice，首帧为一个合法的 100 KiB Insert。现有实现必须单独处理它。一次 fixpoint 也可能耗时超过 4 ms。

**影响** -- “至少一帧”与“至多配置的字节和时间上限”不能同时成立。错误实现可能永远无法消费队首帧。

**最小修复** -- 明确首帧不可分割，后续帧才检查预算，时间为软上限，单帧 fixpoint 必须完成。规定空输入，以及返回每帧 response、consumed 和 commit info 的关系。

### S11. `similar` 的 128 MiB 估算遗漏主要工作区

**SHOULD_FIX** -- P5 §P5-6:201、§P5-7:224–227、§Owner 8:293 -- `AGENTS.md:38`、`docs/work/2.md:98`、`docs/work/2-s2.md:629,982`、`docs/work/2-s1.md:124`

我核对了本机 Cargo registry 中 `similar-3.3.0/src/algorithms/preflight.rs:160–215,260–359`，以及官方 [Myers 实现](https://docs.rs/similar/latest/src/similar/algorithms/myers.rs.html#80-95)和 [算法说明](https://docs.rs/similar/latest/similar/algorithms/index.html)。

在 64 位平台上，取 \(N=16\,500\,000\)，构造：

\[
B=a^{N/2}b^{N/2},\qquad
draft=b^{N/2}a^{N/2}.
\]

Draft 可以放进 16 MiB 的请求，双方没有共同前后缀。默认 Myers 的预处理路径会保留这些记录。在第二次 reduction 循环结束前，存在五个长度为 \(N\) 的 `usize` 向量，加上两份 `char` 输入。

仅这些逻辑载荷就达到

\[
(5\times8+2\times4)N=792\,000\,000\ \mathrm B.
\]

这是源码推导的分配量，实际 RSS 尚未测量。原始 base 还可以大于请求上限。

另外，[`capture_diff_slices` 的源码](https://docs.rs/similar/latest/src/similar/common.rs.html#51-79)包含 Compact 和 Replace 等处理。`Myers` 在没有 deadline 时仍可能使用启发式算法，不能仅凭名称推导精确 hunk 边界。

**影响** -- 依赖的内存理由明显不足。不同 Myers 入口还可能选择不同的目标字符和永久操作历史。

**最小修复** -- 固定具体 API、算法 variant、预处理及相邻 hunk 规则。增加上述反例、多 hunk、重复字符和大幅改写测试。给出可控制的工作区方案。若需要引入内容限制或资源拒绝，交 owner 决定其行为和记录资格。

### S12. 流式详情写入没有解决整个命令的峰值

**SHOULD_FIX** -- P5 §P5-4:147,163,168、§P5-7:225 -- `docs/work/2-p2d.md:545`、`crates/deve-ledger/src/store/codec/detail.rs:89–96,355–365,508`、`crates/deve-ledger/src/store/settlement.rs:271–293`、`crates/deve-ledger/src/store/commits.rs:23–25,41–45`

现有详情对象已经持有完整的 splice、hunk 和 missing 列表，排序还会创建额外索引。现有 trial 保存 occurrences 和 ID 集合，commit 另外保存首次 admission IDs。

16 MiB 请求可容纳约 129 万个单字符插入 splice。即使逐帧生成，以上结构仍可能随展开后的操作数增长。

P2d 的 M1 已经观察到 117 MB 的 `BaseConflict` 对应 706 MB `VmHWM`，且当时还没有真实冲突计算。

**影响** -- 只改最后的编码器不足以支持 owner 对峰值的判断。

**最小修复** -- 规定详情的可重复遍历来源、section 1 的逐页输出、紧凑 occurrence 表示和 commit 元数据的保留期限。P5-7 增加大量短 splice、重复 missing、超长操作列表和大 TreePositions 的全过程峰值测量。

### S13. `cargo tree` 的反向依赖检查会误放行和误拦截

**SHOULD_FIX** -- P5 §Acceptance commands:238,247,250、§Boundaries:263 -- `docs/work/2.md:98`、`crates/deve-proto-bench/Cargo.toml:11–22`、`Cargo.lock:478–490`

我对三条 `awk` 逻辑做了合成输入检查。第 238、247 行对对应违规样例可以返回失败。第 250 行存在问题。

| 依赖图 | 第 250 行结果 | 应有结果 |
|---|---|---|
| `deve → similar` | 通过 | 拒绝 |
| `deve → deve-core → similar` | 通过 | 通过 |
| `deve-proto-bench → deve-core → similar` | 拒绝 | 通过 |

原因是反向树被展平后失去了直接依赖关系。[Cargo 官方文档](https://doc.rust-lang.org/cargo/commands/cargo-tree.html)明确区分 `--invert` 和 `--depth`。

**最小修复** -- 只检查直接反向依赖，并要求至少找到一个 `deve-core`。

```bash
set -o pipefail
cargo tree --locked --workspace -e normal \
  --prefix none --depth 1 -i similar |
awk '
  NR == 1 { if ($1 != "similar") bad = 1; next }
  $1 == "deve-core" { seen = 1; next }
  { bad = 1 }
  END { exit (bad || !seen) }
'
```

还应允许 P5-7 更新引入 engine benchmark 依赖所需的 `Cargo.lock`，或者在 P5-5 预先加入对应的可选依赖。目前 bench 不依赖 `deve-core`，P5-7 的文件边界却排除了 lockfile。

### S14. A3、负控和 P5-7 缺少可重复执行的验收闭环

**SHOULD_FIX** -- P5 §P5-6 Tests:215–217、§P5-7:221–227、§Acceptance:231–253 -- `docs/work/2-s1.md:442–455`、`docs/work/2-p2d.md:188–190,293–295`、`docs/work/2.md:73–75`、`docs/research/2026-12-15-p5-study-codex.md:1369,1379–1380,1390`

r1 引用了 Q7 的负控清单，但没有完整保留其中的区分能力。尤其缺少：

- 用 signer 代替 creating key，两个命名空间使用同一 request ID。
- LF 删除仅比较最终字符串，忽略幸存 LF 的 ID。
- 隐藏目标两侧 gap 的不同历史。
- 故意在 commit 前发布事件，随后注入 commit failure。

P5-7 也没有具体 benchmark 命令、固定 workload 参数或 A3 零计数的判定式。

**影响** -- 测试全部通过仍可能遗漏这些错误。仅记录 A3 计数不能证明满足 A3。

**最小修复** -- 明列上述 mutant、对应失败测试和恢复结果。对历史重验证、过去集合遍历和错误冷加载规定硬失败条件。给出 P5-7 的实际命令、固定输入、缓存配置、来源标识和输出字段。16 ms 与 600 MB 继续作为观测值，保持计划现有门槛。

---

## 三、其他问题与待验证项

### N1. 离线恢复和运行中 rebuild 的生命周期混在一起

**NICE_TO_HAVE** -- P5 §P5-2:121–122、§Owner 7:292 -- `crates/deve-ledger/src/store/mod.rs:342–346`、`crates/deve-ledger/src/store/lifecycle.rs:253–277`、`crates/deve-ledger/src/store/rebuild.rs:25–54`

`recover_derived` 是离线恢复，返回 `Result<()>` 并关闭数据库。`rebuild_derived(&mut self)` 才涉及运行中句柄、树和 hot cache。

**影响** -- 容易误读为离线恢复本身负责重新打开并清除 `deve-core` 的缓存。

**最小修复** -- 拆成两条生命周期描述，明确离线恢复后由调用方 reopen，运行中 rebuild 才通知 engine 失效所有 view。

### V1. 驻留 MAIN 树和联合缓存预算的关系尚未证明

**NEEDS_VERIFICATION** -- P5 §P5-3:127、§P5-5:180–182、§P5-7:224–227 -- `docs/work/2-s1.md:430`、`docs/work/2-p2d.md:183–184,540,546`、`docs/work/2.md:506`

r1 同时规定 MAIN tree 常驻和 view budget 可以为零。尚未规定常驻树是否计入预算，以及逐次比较完整 placement 的成本。

**影响** -- 即使缓存的计费满足上限，judging tree、MAIN view tree、临时 preview 和重建期间的峰值仍可能远高于预算。

**最小修复** -- 单列不可淘汰的基础开销，明确零预算语义。测量大树上的单次 Move、不可见 Move、Undo、trial rollback 和多分支同时更新，记录耗时、分配量及峰值，再决定是否增加 tree reporting API。

## 四、已核实没有发现冲突的部分

| 审查事项 | 结论 |
|---|---|
| Batch 3 授权 | D53 仍要求 owner 授权，r1 正确识别了这一点。见 `docs/research/2026-11-18-decision-log.md:44,61`。 |
| Crate 方向 | `deve-core`、同步单 writer、`ropey` 和 `similar` 已有 Q3/Q8 的依据。见 `docs/work/2.md:93,98`。 |
| 12 个命令的 args | 字段顺序与 S2 §6 一致，未发现少字段、错序或额外编码 `kind`、`TRASH` 的问题。 |
| C1–C5 | 独立内存编码，五个请求均逐字节匹配，完整 SHA-256 匹配。 |
| C6 | 199 B 请求，摘要 `3ea2133caeb39c81…`。独立构造的 277 B body 和 `95f490dbeac3e4df…` OpId 与 B5 `e1` 完全一致。 |
| C7 | 按 `R1/c0/MAIN`、无 merge 复算得到 203 B，摘要 `e8778a668e9666e1…`，与研究一致。 |
| 其余编码样例 | 已复算的方法长度和公开摘要前缀全部匹配。旧研究未提供完整字节，不能据此判为完整一致。 |
| 三张派生表 | 布局及高度同时覆盖 `parents` 和 `auth_deps` 的定义符合 `docs/work/2-s1.md:295–297,676`。 |
| 基本事务顺序 | Savepoint 早于任何开表和 lookup、终态回执早于重新授权、事件晚于持久提交，方向正确。 |
| `e1` / `e1b` erratum | 推荐修正正确，原始 fixture 见 `docs/work/1b-b5.md:467–468`。 |

## 五、签署建议

保留八个 part 的总体拆分。当前没有证据要求重新设计 Op v1、修改 B5 admission 或改变已接受的 crate 方向。

签署前优先完成以下四组修订。

1. **恢复语义**。补齐延迟签名失败、parked 判定、genesis 恢复及 commit 后的损坏处理。
2. **永久合同**。重新提交 owner 6，补齐 alias fingerprint、Anchor 读取、inclusion 和多错误优先级。
3. **资源边界**。先解决逐字符事件展开与 Myers 工作区，再批准具体 reporting API 和预算方案。
4. **验收**。补全独立向量、Scope 归属、负控及可执行的 P5-7 测量命令。

本次审查验证了当前仓库契约、现有实现、原始字节向量、部分外部依赖源码及验收脚本逻辑。尚未验证未来 Rust 实现的借用检查、实际 redb 故障注入、真实进程重启、跨模型 oracle、性能和 RSS。这些均不能计为已通过。

Overall verdict: BLOCK
