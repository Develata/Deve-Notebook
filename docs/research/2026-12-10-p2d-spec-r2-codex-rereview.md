# P2d spec r2: codex-reviewer narrow re-review

- Reviewer: Codex `gpt-6.2-sol`, xhigh, read-only, via `codex-reviewer`, 2026-12-10, on `274220254`. Exit 0, 532 s. Verdict: **BLOCK** (5 blockers in the r2 delta; per-finding status of r1: 3 fixed, 11 partly fixed).
- The report follows verbatim; only the home directory is replaced by `~`. Resolutions: `docs/work/2-p2d.md`, "Changes in r3".

---

**BLOCK**

| r1 项 | 状态 | 核对结果 |
|---|---|---|
| B1 | PARTLY FIXED | 前缀单位已改成事务，重建也有提交前后的候选。但 `deliver_queued` 在事务内才确定实际消费的帧，升限后的脏库也无法直接用 redb 只读打开。见 `store/mod.rs:320–338` 和 redb `page_manager.rs:919–925`。 |
| B2 | PARTLY FIXED | R 索引能为尚未准入的事件回答 V4、cover 和 Revert-target 查询。A3 已改为零门槛，但只统计 `apply_checked` 调用，漏掉回退到 `apply` 的路径。见 `reach/disk.rs:314–341`、`moveop.rs:405–408,519–589`。 |
| B3 | FIXED | 单事务 `deliver_slice` 恢复 64 KiB、4 ms、首帧无条件和提交后交回调度器。现有 `deliver_queued` 用 4 MiB 且会继续排空队列，确实不能直接替代。见 `store/mod.rs:320–338`、`spike2/writer.rs:311–375`。 |
| B4 | PARTLY FIXED | 同一个 redb `Database` 上的短 MVCC 读事务和 16 项读 LRU 符合 B6。新增强引用读句柄的寿命与 `Store::close` 的释放锁保证尚未协调。见 `store/reads.rs:31–37,98–102`、`store/mod.rs:343–346`、`spike2/worker.rs:293–355`。 |
| B5 | PARTLY FIXED | 无效运行已被排除在 D44 和 D41 结果之外，但正文未明确绑定 B6 的正式资格检查，也省略了初始 rope 检查。见 `spike2/harness.rs:1630–1647,2461–2478`。 |
| B6 | PARTLY FIXED | 延期已明确提交 owner 决定。r2 同时要求修订 P2c 交接和声明 P2c 文档无更新，签字计划仍把 host stop 交给 P2d。见 `2-p2d.md:310,333–335`、`2.md:137`、`2-p2c.md:281–287`。 |
| SF7 | PARTLY FIXED | 终态重发的 `abort`、固定分页预期和补依赖后重审 `waiting` 均已写入，但写入型 settlement 仍共用一组并非各自可达的屏障。见 `settlement.rs:84–166`、`requests.rs:237–279`。 |
| SF8 | FIXED | `ExclusiveWriter` 的最终 flush 成功后必须匹配新候选，后续缩容的 `set_len` 也已覆盖。两个写入后强杀的副本和正常关闭对照足以区分快速修复与全量修复。见 redb `page_manager.rs:1838–1885`、`db.rs:1761–1798,1841–1877`、`transactions.rs:2003–2008`。 |
| SF9 | PARTLY FIXED | rebuild 普通提交前失败、损坏和提交错误已分开，已获得的 `ReadView` 也纳入停机规则。新增并发读句柄后，仍须保证成功的写调用无法清除读侧设置的停止位。见 `rebuild.rs:25–37`、`store/mod.rs:375–384`、`settlement.rs:58–62`。 |
| SF10 | PARTLY FIXED | 两层错误、独立 walk、热命中和驻留顺序均有具体验收。但原 wrong-cover fixture 的前缀无法合法准入，跨文档 hold 也不会单独使请求拒绝。见 `trusted_replay.rs:1155–1177`、`settlement.rs:230–295`。 |
| SF11 | PARTLY FIXED | 在已打开句柄注入故障能绕开开库计数，严格查询也能复用主状态读取。但新增审计把 `seq` 起点写成 1，I3 的普通 probe 对照还要明确放在停机之前。见 `2-s1.md:128`、`engine.rs:483–509`、`reach/disk.rs:314–329`。 |
| SF12 | PARTLY FIXED | feature 声明前移、子进程握手、单包构建和逐名核验均已补齐。仍缺 r1 要求的无 metrics workspace 负向检查。见 `2-p2d.md:217–219,276–292`、根 `Cargo.toml:1–5`。 |
| SF13 | PARTLY FIXED | setup 与 imports 的隔离及 D44 的共同快照口径正确。索引写页归因仍待验证，生产默认预算与 P2d-3 的边界还冲突。见 `spike2/corpus.rs:1025–1078`、`2-p2b.md:281–288`、`2-p2d.md:299,311,314`。 |
| NV14 | FIXED | 规格已要求跨文档按准入顺序发布一次，覆盖拒绝、等待、hold、重复、提交失败、非 `MAIN` 和冷回放对照。现有 settlement 的 restore/commit 分叉支持这组断言。见 `2-p2d.md:194,208`、`settlement.rs:107–169`。 |

已核对 `main@274220254fc020868737b06f42572b5566d9a1f5`，工作树干净。r1 对照使用仓库内的逐字评审记录和两个提交的实际 diff。Cargo 缓存中 redb 5.0.0 的归档 SHA-256 与 `Cargo.lock` 一致。 [r1 评审记录](~/gitclone/Deve-Notebook/docs/research/2026-12-10-p2d-spec-codex-review.md:3) · [Cargo.lock](~/gitclone/Deve-Notebook/Cargo.lock:1378)

### r2 新增或改写部分的发现

1. **BLOCKER — P2d-0「The mechanism / The oracle」第 76–78、95–98 行。事务开始时无法报告实际帧集。** `deliver_queued` 每处理完一帧才按已耗时间决定是否取下一帧。同一队列 `[A,B]` 的首笔事务可能只含 `A`，也可能两帧都含。若在 commit 内强杀，`committed n` 尚未发出，父进程持有的队列输入不足以生成唯一的 `P·T`。固定种子也无法固定耗时截断。**最小修复**是保留 `begin n`，在实际帧集确定后、调用 `commit()` 前增加带确认的记录，包含帧范围、请求或升限输入以及确定性的时钟输入。终态重发和无写入批次要有独立的结束标记。双提交负控仍按原本的一笔 settlement 生成预期，避免把错误拆分吸收到 `P`。 [r2 握手](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:76) · [队列切分和提交](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/mod.rs:320) · [模型的时间输入](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/settlement/model.rs:35)

2. **BLOCKER — P2d-0「A raise」第 101 行。必须先允许 redb 恢复，才能读取升限结果。** redb 5.0.0 在可写打开时写入 `recovery_required`，在默认 `ExclusiveWriter` 模式下只读打开需要恢复的文件会返回 `RepairAborted`。升限前杀掉健康子进程已经能触发这个反例。若改用带目标 limits 的 `Store::open`，又会自动补做升限，遮住丢提交。**最小修复**是用验收专用路径在崩溃文件副本上执行正常的 redb 恢复，跳过应用层的 `Store::open` 和 `Engine::raise`。随后用同一个读事务读取 limits 与全表候选，再以读出的 limits 验证正常开库。 [r2 升限裁判](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:101) · [自动升限](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/lifecycle.rs:98) · [redb v5.0.0 `page_manager.rs:919,1474`](https://raw.githubusercontent.com/cberner/redb/v5.0.0/src/tree_store/page_store/page_manager.rs)

3. **BLOCKER — P2d-2「A3」第 187–188、211 行。零门槛能漏过要抓的回退。** 如果 `judge` 仅在长链 `Revert` 上误调普通 `apply`，按规格只累加 `apply_checked` 的计数仍会得到 0，而实际 `past_from` 会走过 \(\Theta(N)\) 个旧事件。R 索引本身没有这个障碍。`IndexedReplayPast` 把传入的 `Op` 交给 `Query::member`，后者查已准入的候选及 `op.parents` 的 R 行，从不读取当前事件自己的 R 行。`views.rs` 的 Revert 检查和 `created_in_replay` 已在准入前走同一查询。**最小修复**是在实际 kernel dispatch 两侧取累计计数的差值，覆盖普通、checked 和 reporting 调用。用刻意回退到 `apply` 的 store 负控验证门槛，再用跨叉 V4、cover、Revert 用例固定查询结果。checked 模式还需把 admission 校验与 debug 的 `reaches_all` 参考遍历分开。若 owner 拒绝新 API，第 66 行也要同步说明 A3 门槛和 D41 观测入口如何处理。 [r2 A3](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:185) · [R 查询](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/reach/disk.rs:314) · [V4 探针](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/probes.rs:319) · [Revert 遍历](~/gitclone/Deve-Notebook/crates/deve-crdt/src/tree/moveop.rs:519) · [text debug 遍历](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker.rs:867)

4. **BLOCKER — P2d-2「Integrity」第 161 行。`seq` 审计会拒绝健康库，并可能诱发格式变更。** S1 §3 规定每个 DAG 从 0 起。首个 admitted op 写入 `seq=0`，冷载也从 0 校验。按 r2 从 1 审计，健康的单帧 DAG 会失败，而把该帧及 `OpRecord.seq` 一起移到 1 的反例反而能通过。若为了迁就审计改写编号，会改变主表键和值。**最小修复**是规定连续区间为 `0..count`，保留健康单帧正控和 `0 → 1` 移行负控。 [r2 审计](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:161) · [S1 §3](~/gitclone/Deve-Notebook/docs/work/2-s1.md:128) · [写入编号](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/engine.rs:226) · [冷载编号](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/engine.rs:483)

5. **BLOCKER — P2d-2「Measurement-only store entries」第 195、209 行和停止规则第 172 行。读句柄可把独占锁留在已经关闭的 Store 之后。** P2a 承诺 `close` 释放锁，现实现通过消费 `Database` 调用 redb 的 `close(self)`。按新增的强 `Arc` 共享方式，保留一个空闲的 `metrics_reader` 再调用 `Store::close`，无法直接取出并关闭 `Database`。只丢写侧引用会留下锁，导致重开或 `recover_derived` 失败。当前写路径还有 `stopped = result.is_err()`，机械改成原子赋值会让一次成功写清除并发读发现损坏后设置的停止位。**最小修复**是规定测量读句柄如何在关闭前失效并结束在途读，确保只关闭一次数据库。停止位只允许从运行转到停止。补两个屏障测试，分别验证读句柄存在时的关闭重开，以及读侧停机与成功写返回交错。 [r2 读句柄](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:195) · [P2a 关闭契约](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:94) · [Store 关闭与写返回](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/mod.rs:343) · [redb v5.0.0 `Database::close`](https://github.com/cberner/redb/blob/v5.0.0/src/db.rs#L841)

6. **SHOULD_FIX — P2d-0「Barriers」第 82–93、110–114 行。按 settlement 大类列屏障仍会产生不可达用例。** 新请求的帧全是已准入的重复 op 时会写 receipt，却没有成功 `apply`、restore 或新的 `delivery` 行。首次 `waiting` 没有旧 claim 页可删。只含 1,025 条 op 的记录也只有两张 op 页，无法打到中间页。**最小修复**是给各子用例列实际可达的屏障，标明有无已有记录、阶段结果和事务写集。需要中间页的 fixture 用至少三页，并把恢复后的 resend 断言限定在真实请求上。 [r2 屏障表](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:82) · [settlement 分支](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/settlement.rs:84) · [无准入不写 delivery](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/commits.rs:72) · [S1 分页](~/gitclone/Deve-Notebook/docs/work/2-s1.md:190)

7. **SHOULD_FIX — P2d-2「Tests」第 201、204、207 行。几个负控仍能命中别的路径。** 请求只根据自身的 op occurrences 决定是否拒绝。请求的 A 唤醒外部 B，B 在 stage 12 被 hold，并不会单独拒绝 A 的请求。I3 若先跑严格 load，后续同句柄普通 probe 按 I5 应返回 `StoreStopped`。I1 的公开错误又只保留 `"text judgment"` 等标签，无法单凭它断言 kernel 的内部失败点。**最小修复**是在跨文档 fixture 加一条独立的请求内拒绝，先断言 B 确实走过 kernel 成功和 hold，再检查整笔回滚。I3 在严格 load 前运行普通 probe，I1 用 `testkit` 捕获原始 `LogCorrupt`。 [r2 测试](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:198) · [请求裁决](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/settlement.rs:230) · [错误映射](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/replay.rs:36)

8. **SHOULD_FIX — P2d-3「The writer / Validity first」第 243–250 行。正式资格需要复用明确的判定条件。** 一个 import 可以在下一份预定抵达之后才完成，最终五份都齐、文本都对。r2 的简述允许这种运行通过，B6 的 reporter 会判后续 import 被阻塞。B6 也要求每个按键按计划身份归属、rope 在开跑时和结束时都相等，以及全程无 swap 的证据。**最小修复**是把正式结果绑定到 B6 的资格及完整性检查，逐 import 校验准入数，按计划身份核对 receipt 和 viewer 完成事件。负载不合格的运行仍应向 owner 保留已证实的 OOM、swap 或内存越线证据。导入计时也应沿用 B6 在开始写事务前启动 4 ms 计时的口径。 [r2 有效性](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:243) · [B6 导入资格](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/harness.rs:1630) · [B6 内存证据](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/harness.rs:539) · [B6 写线程计时](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/writer.rs:342) · [Docker 内存与 swap 参数](https://docs.docker.com/engine/containers/resource_constraints/#--memory-swap-details)

9. **SHOULD_FIX —「For the owner's sign-off / Docs this item updates」第 310、333–335 行。C30 的交接写法互相冲突。** Item 4(b) 要修订计划和 P2c，文档清单却规定 P2c 无更新。按现有签字文本，Store 句柄停止也不能替代 P2d 的 host 报告和退出验收。**最小修复**是在 owner 批准拆分后，同一提交更新计划和 P2c 交接，明确 S1 §12 的 host 用例由 P6 执行，并登记报告、退出和客户端恢复的验收。P2d 只记录 store 侧完成。 [r2 签核条目](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:310) · [r2 文档清单](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:331) · [签字计划](~/gitclone/Deve-Notebook/docs/work/2.md:137) · [P2c 签字交接](~/gitclone/Deve-Notebook/docs/work/2-p2c.md:279) · [S1 §12](~/gitclone/Deve-Notebook/docs/work/2-s1.md:562)

10. **SHOULD_FIX —「Instruments / Acceptance / Boundaries」第 217–219、276–290、299、311 行。测量 feature 的隔离证据和生产默认值的归属缺一环。** 现有 `deve` 与 benchmark 都依赖 `deve-ledger`，同次选包构建会合并正常依赖 feature。当前的单包检查有用，但无法证明普通 workspace 构建没有意外开启 `store-metrics`。另外 P2d-3 仅能改测量代码，却承诺在跑完后设置生产默认预算。**最小修复**是补普通 workspace 的指标 feature 负检，明确带 `metrics` 的生产测量采用独立单包构建。把生产默认值放到 owner 明确批准的非指标改动，并用正式运行的配置和峰值支持该决定。估算预算的保证限于 charge 总和。 [r2 feature 门槛](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:276) · [r2 边界与预算](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:299) · [workspace 成员](~/gitclone/Deve-Notebook/Cargo.toml:1) · [Cargo 官方 feature 合并规则](https://doc.rust-lang.org/cargo/reference/resolver.html#features)

11. **NEEDS_VERIFICATION — P2d-1 第 149 行、P2d-2 第 207 行、P2d-3 第 234、314 行。两项证据仍待构造。** 原 wrong-cover 用例中，`Undo` 唯一匹配的 delete 不在自己的父闭包，精确查询会得到 `EmptyUndo`。它证明错误 membership 能构造坏副本，无法直接证明生产库可从合法历史进入同一失败。tree 对照还要区分开库失败、当前 R 查询失败和已驻留副本的后续结构失败。索引自身写页也不能从全文件 `write` 和当前 `Table::stats()` 推出。**最小修复**是交付可合法准入、单条可解码 R 行变异、加载成功、后续精确失败的回归用例。对 M7 用固定输入验证写页归因并与后端总数对账，无法归因的部分按 item 8 交 owner 明确处理。 [wrong-cover fixture](~/gitclone/Deve-Notebook/crates/deve-crdt/tests/trusted_replay.rs:1155) · [r2 I1 用例](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:207) · [P2b 的存量统计口径](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:281) · [r2 写页归因](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:314)

### r2 未改动的缺陷

- **SHOULD_FIX — P2d-3「Measurements」H4，第 232 行。** `a hit after eviction` 没有定义中间的装入步骤。按热缓存生命周期，驱逐后的首次访问应为 miss 并冷载，再下一次才可能 hit。把两次访问分开计时并分别断言，避免把冷载成本算进热命中。 [H4](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:232) · [副本装入与驱逐](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:176)
- **SHOULD_FIX — P2d-3「Measurements」S3，第 238 行。** 原版 P1 对抗输入只要求与历史计数并排，未规定超出 D44 时怎么判。P2b 明确把这些原始输入与 spike 2 同列为 D44 的输入。应分别写明对抗输入的判定和超线处理，保留它们只运行生产索引模块的限制。 [S3](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:238) · [P2b 的 D44 输入](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:288)

### 未覆盖

本轮是只读规格审查。提交间只有文档差异，实际代码与 manifest 无变动。未运行 Cargo 门槛、SIGKILL、热副本测试、修复计时或 D40 正式测量，也未逐一证明 I2 的 51 条残余分支不可达。仓库里未找到所述 `bundle/` 副本，因此未验证副本与仓库证据逐字一致。