# P2d-0: Codex's implementation and acceptance report

- Written by Codex (`gpt-6.2-sol`, xhigh) at the end of its continuation run on branch `p2d-crash`, before the Opus review and its fixes (`d032a9d55`). Kept verbatim, in Chinese as written; only the home directory is replaced by `~`. Its links to `/private/tmp/...` logs point to files outside the repository that are not kept. Claude's verification is in `docs/work/2-p2d.md`, "Implementation record".

---

# Deve-Notebook P2d-0 实施与验收

P2d-0 已在工作树实现。独立 crash 目标的 debug 和 release 各通过 31 项，每个 profile 各记录 832 次信号 9。交接中的正向 Cargo feature 检查原样退出 1，反向和已解析 feature 查询均确认功能开关生效。

工作树为 `~/gitclone/Deve-Notebook-p2d`，分支 `p2d-crash`，基线 `8617a0b70fd7c0f595b6b6a83693c5187a75f3ec`。验证环境为 macOS arm64、Rust/Cargo 1.97.0。修改留在工作树，涉及范围为 `deve-ledger/Cargo.toml`、`deve-ledger/src/store/` 和 `deve-ledger/tests/crash/`。验收覆盖 `Durability::Immediate` 下的真实进程崩溃。断电、Linux 和 P2d-3 生产规模计时未验证。

## 1. 交接状态与实现选择

上一轮已接入 feature 声明、文件后端代理、同线程观察器、创建和各写入路径上的大部分钩子、修复回调入口、raise 副本检查，以及子协议和参考模型的框架。起始工作树无法编译，缺少随机模块，使用了无效的 `deve_model::MAIN` 引用，测试也缺少执行矩阵。此次保留这些入口和钩子，完成父进程状态机、确定性执行、模型比较、K5/K6、负控和验收。文档和证据写在仓库外的临时目录。

`src/store/crash.rs` 负责仅在 `testkit` 构建中存在的同步观察和事务编号，`backend.rs` 负责代理和计数。独立测试目标使用 Cargo 的目录自动发现。目标中的 `protocol.rs` 负责进程和管道，`cases.rs` 保存可重放夹具，`oracle.rs` 计算整事务候选，`tests.rs` 驱动确定性矩阵和负控，`random.rs` 生成 K5 工作负载。复用 P2a/P2e 的夹具、原始表读取和独立模型。确定性重建每次从固定序列取得不同 generation。大型等待夹具用 2,048 个已有签名的不同获准操作和一个等待操作，整个 claim 仍有 2,049 个不同 OpId，补依赖后的重试会做真实的接纳或拒绝。保留了已有的 settlement 和 rebuild Rust 错误注入点。

### 每处 store 改动及其影响

| 文件 | 改动与原因 |
|---|---|
| `backend.rs` | 新增由 `testkit` 或 `store-metrics` 编译的代理。将两条 feature 路径接到相同 FileBackend，统计 read/write 调用及字节、sync 和 resize。只有 `testkit` 启用物理探针与主槽追踪。 |
| `crash.rs` | 新增 `testkit` 同线程作用域观察器、事务协议事件、发布判断、quick-repair 事务选项、修复回调和 disposable 副本的原始表检查。 |
| `lifecycle.rs` | 创建及打开保留原文件、锁探测、路径操作、64 MiB 缓存、open/错误映射的顺序。为启用 feature 的构建包装同一 FileBackend、接入 repair callback，与临时文件创建、目录 fsync、redb open、建表事务、关闭、link/unlink、目录 fsync、打开树副本的钩子。模块内复用 `CACHE_BYTES` 和 `binding` 做检查。 |
| `mod.rs` | 有 feature 时保存计数句柄和公开测试/度量入口。交付路径用 `begin/content/committed/ended` 描述真实事务，`deliver_queued` 返回实际消费下标给测试钩子。共用 commit 包装在 plain `store` 中仍原样调用 `txn.commit().map_err(StoreError::Commit)`。 |
| `engine.rs` | 增加真实 apply、fixpoint、日志行和 judge 文本副本装入的测试钩子。保留判断、装入、唤醒和写表顺序。 |
| `commits.rs` | 在已写入 `delivery` 行后、更新计数器前观察，现有行编码和指纹计算沿用。 |
| `reads.rs` | 测试读取文本副本交付前的钩子，公开模块内已有原始表行类型供副本检查。 |
| `replay.rs` | 在 R 索引 membership 查询前观察。错误映射、`ReplayError` 和 probe 答案沿用。 |
| `settlement.rs` | 观察 savepoint、lookup、abort、restore、重放树装入、`rejected_seen` 和唯一的提交。局部变量拆开 lookup 和树装入以安置钩子，plain `store` 的顺序及结果等同。 |
| `requests.rs` | 观察共享记录写入器中的旧 claim 清理、Ops/Detail/Claim 页写入两侧、`claim_ops` 及记录写完，并将 `write_test_record` 纳入事务协议。 |
| `rebuild.rs` | 观察 drop 派生表、逐条重投影、claims、generation 和同一个重建提交。 |
| `testkit.rs` | 现有测试导入入口补充实际帧区间，以适配交付观察器。 |
| `tests.rs` | 手工构造 Store 的旧单测在有代理 feature 时初始化新增计数句柄，原有注入后端和断言沿用。 |

`store-metrics = ["store", "redb/cache_metrics"]`，默认关闭。无新增 crate 或依赖。最终改动未改 Op v1、应用 wire/hash、存储编码、P2b 索引布局或不变量。

## 2. 子协议与发布点

父进程启动同一测试二进制的 `--exact protocol::crash_child --ignored --nocapture`，在环境中传入唯一握手 token、名称、种子输入、临时路径、计划和可选 quick repair。无 token 的 ignored 入口立即返回。子进程每行写入 `TOKEN <事件>` 并 flush，阻塞读取 stdin 中的一行原 token。事件为 `ready`、`step i`、`begin n`、`content n <clock> <input>`、`committed n`、`ended n` 和 `barrier site.phase.ordinal <pre|in|post>`。输入是 `frames start end`、`request hex`、`record hex`、`raise events chars parent_links`、`meta` 或 `rebuild`。数字是十进制，帧区间是从零起的半开区间，key 是 48 字节的十六进制，`-` 表示时钟 `None`。一个应用事务始终用同一个时钟读值。编号包含正常 abort/无写入的应用事务。redb 内部 open/repair 的提交不进入该序列。

父进程在接收和校验后才回 ACK。`committed` 在 ACK 后推进确认前缀，`ended` 清除无写入事务。命中确定屏障时，父进程保留该行不回 ACK，调用 `Child::kill`，再由 Unix `ExitStatusExt::signal()` 断言 `Some(9)`。每个子进程有 90 秒单调时钟截止。漏过屏障、正常退出或超时会失败。计划可选具体 ordinal、逗号分隔的多个屏障、全部、无屏障或按语义选择首个已发布的 `sync_data.after`。

`lifecycle::connect` 先对 `FileBackend` 做原有全范围锁探测，随后将同一已打开文件原样交给 redb，或用测试/度量代理之后交给 redb。代理直接转发 length、read、write、sync、resize、close、共享和独占锁、查询及 unlock 的参数和结果。初始化用 redb 5.0.0 `src/tree_store/page_store/page_manager.rs:1232–1242` 的两次 header 写，第一遍缺少 magic。该源码在第 1855 行翻转 primary slot，第 1867 行写 header，第 1869 行执行决定发布的 flush。`cached_file.rs:724–727` 排空写缓存后调用物理 `sync_data`。代理从 redb 已有的 offset 0 读写解析 primary bit，无额外文件读写。增长、普通写、旧主槽和新主槽 header 两侧，以及最终 sync 入口仍在发布前。检测到翻转后的第一笔成功 sync 返回即跨过发布点。后续 I/O，包括源代码第 1884 行的可选 shrink，归发布后。布置的写入里实际取得了 commit 内的 `set_len` 两侧；逐条证据标明其分类。 [发布判断](~/gitclone/Deve-Notebook-p2d/crates/deve-ledger/src/store/backend.rs:138) · [事务观察](~/gitclone/Deve-Notebook-p2d/crates/deve-ledger/src/store/crash.rs:147)

## 3. 整事务 oracle

预先根据 ACK 建立持久前缀 `P`，只在知道 `content` 时建立 `P·T`。进入 commit 前仅允许 `P`，commit 内发布前允许完整的 `P` 或完整的 `P·T`，发布后要求 `P·T`。`commit.after` 已 ACK 时当前 `P` 已包含刚提交的事务。允许状态相同的候选共用一份全表快照。定时 kill 在没有看到发布行的窗口按两个可能的完整候选判定。

每个候选按事务把帧区间、请求、时钟和限额喂给 reference `Ledger` 与 P2e 的独立 `Model`，在正常提交的控制文件上核对待定、held、拒绝、接纳、保留签名、received、可见内容、派生表、L/R membership、计数和 delivery。小历史对所有候选 ID 逐对查询，大分页历史使用全祖先加固定间距采样。随后固定该候选的全部原始表行。重开时整份排序快照与一个候选比较，包含索引原始行、请求头、所有分页、指纹、claims 和 `claim_ops`。共享 writer 夹具的 Ops 和 Detail 页与测试固定输入编码得到的对应页逐一比对。

重开后有终态收据的重发直接核验回执，逐表确认无变化。有请求冲突时确认同样平稳。缺少请求记录时验证一次正常结算。确定性的 waiting 夹具先供给缺失帧，再比较结算回执、完整新分页和旧 claim 页及 `claim_ops` 清除后的快照。K5 沿用 P2e 的跨仓库依赖夹具，依赖本身无法接纳时允许模型预测继续 waiting。普通重开保留 generation。

限额上调先复制被杀的文件，以 redb 普通可写打开让它自己修复，再在同一读事务取得 meta limits 和所有表。之后以观察到的 limits 正常打开原文件。重建比较旧派生表或完整新派生表，核对 primary/receipts 的字节相等、generation 换代、`delivery` 排空且 `next_commit = 1`。创建在 link 前验证 `StoreMissing`，link 后核对完整 meta、原 pin 和 limits，重跑 init 验证只有一个最终文件、临时文件清理及 generation 稳定。独立用例覆盖零字节和数据文件锁占用，竞态用例让普通 open 与持有 publication lock 的 init 同时进行。

## 4. K5 和 K6

K5 按 P2a 的交付批次/reopen proptest 与 P2e 的混合 delivery、settlement、rebuild、reopen proptest 生成固定种子序列。交付起始种子为 `0x5032a001`，混合为 `0x5032e001`。每套默认 64 次 kill，另有 ignored 的 64 次，种子连续取值。每组 64 次中 32 次按 seed 选择屏障和 ordinal，32 次在目标 `begin n` 后按 seed 等待 25–10,024 微秒。日志逐次保留 seed、计划、最后一行、ACK 前缀、在途输入和信号。

K6 在相同关闭基准文件的两个拷贝上各做一次有写入的 `Immediate` 提交，在 `commit.after` 杀进程。一份通过 `WriteTransaction::set_quick_repair(true)` 保存 allocator 状态，另一份保持默认。以 `Store::open` 到可用 Store 的区间测时并记录 repair callback。正常关闭的同种提交作为对照。恢复后的三份库都比对同一完整候选。微型夹具的计时仅作机制证据。

## 5. 屏障清单和 K6 实测

每行记录 profile、用例、路径、实际 site/phase/ordinal、分类、允许的整事务候选、退出信号和具体前缀。 [逐屏障明细](/private/tmp/deve-p2d-0.IHJseGdj/barriers.tsv) · [逐 seed 明细](/private/tmp/deve-p2d-0.IHJseGdj/random-kills.tsv)

| 路径 | 测试 | Debug kill | Release kill |
|---|---|---:|---:|
| `create` | `crash_create` | 28 | 28 |
| `init-before-link` | `crash_open_racing_init` | 1 | 1 |
| `init-after-link` | `crash_open_racing_init` | 5 | 5 |
| `open-racing-init` | `crash_open_racing_init` | 5 | 5 |
| `delivery` | `crash_delivery` | 44 | 44 |
| `queued` | `crash_queued_between_transactions` | 1 | 1 |
| `raise` | `crash_raise` | 41 | 41 |
| `committed` | `crash_settle_committed` | 47 | 47 |
| `rejected` | `crash_settle_rejected` | 23 | 23 |
| `waiting` | `crash_settle_waiting` | 25 | 25 |
| `waiting-committed` | `crash_settle_waiting_to_committed` | 64 | 64 |
| `waiting-rejected` | `crash_settle_waiting_to_rejected` | 24 | 24 |
| `duplicate` | `crash_settle_all_duplicate` | 19 | 19 |
| `terminal` | `crash_settle_terminal_resend` | 1 | 1 |
| `signed-pages` | `crash_signed_entry_pages` | 26 | 26 |
| `record-pages` | `crash_test_record_pages` | 40 | 40 |
| `claim-pages` | `crash_waiting_claim_pages` | 119 | 119 |
| `rebuild` | `crash_rebuild` | 36 | 36 |
| `load-open` | `crash_load_open_tree` | 6 | 6 |
| `load-judge` | `crash_load_judge_text` | 6 | 6 |
| `load-read` | `crash_load_read_text` | 6 | 6 |
| `load-restore` | `crash_load_restore_tree` | 6 | 6 |
| `full-repair` | `crash_repair_modes` | 1 | 1 |
| `quick-repair` | `crash_repair_modes` | 1 | 1 |
| `split-control` | `crash_oracle_rejects_split_commit` | 1 | 1 |

确定性 kill 合计 debug 576 次、release 576 次。K5 在每个 profile 都另有 256 次（每套默认 64 和 ignored 64），退出信号均为 9。上述清单收录实际被杀的 ordinal，分页首/中/末和物理 commit 调用两侧均可直接查阅。两个 profile 的限额上调和 committed settlement 都在发布前 commit 内实际命中 set_len 的两侧。发布后 shrink 的分类来自 redb 源码。

结算的写集由两个无故障候选的全表差异得出。终态重发的写集为空。

| 路径 | 实际变更的表 |
|---|---|
| `committed` | `["counters", "dag_log", "delivery", "docs", "heads", "ops", "reach_L_chain", "reach_L_node", "reach_L_op", "reach_R_chain", "reach_R_op", "request_chunks", "requests"]` |
| `rejected` | `["rejected_seen", "requests"]` |
| `waiting` | `["claim_ops", "request_chunks", "requests"]` |
| `waiting-committed` | `["claim_ops", "counters", "dag_log", "delivery", "docs", "heads", "ops", "reach_L_chain", "reach_L_op", "reach_R_chain", "reach_R_op", "request_chunks", "requests"]` |
| `waiting-rejected` | `["claim_ops", "rejected_seen", "request_chunks", "requests"]` |
| `duplicate` | `["request_chunks", "requests"]` |
| `terminal` | `[]` |

debug 的 repair callback 与计时，依次为默认杀进程、quick repair 杀进程、正常关闭。

```text
Store::open to handle 95.526708ms, repair callback [0.0, 0.6, 0.9]
Store::open to handle 141.118583ms, repair callback []
Store::open to handle 48.922584ms, repair callback []
```

release 的 repair callback 与计时，依次为默认杀进程、quick repair 杀进程、正常关闭。

```text
Store::open to handle 132.481584ms, repair callback [0.0, 0.6, 0.9]
Store::open to handle 61.163875ms, repair callback []
Store::open to handle 23.170166ms, repair callback []
```


## 6. 负控与 SHA-256 复核

- 在 `settle_signed_entry` 的 testkit 分支先提交完整的 ledger、derived 和 delivery，再写独立收据事务。只对选择最终发布 flush 的被杀子进程启用。 `tests::crash_settle_committed` 在 `crates/deve-ledger/tests/crash/oracle.rs:372:9` 失败，退出 101。
  失败位置的原文为 `no whole transaction candidate: [(1, Limits { events: 4294967295, chars: 4294967295, parent_links: 4294967295 }, ["request_chunks", "requests"])]`。
  `crates/deve-ledger/src/store/settlement.rs` 前后 SHA-256 均为 `9cead80b423215c442c7278999e239654e2581879722cd733b19a52f1ed4270c`。[差异及完整输出](/private/tmp/deve-p2d-0.IHJseGdj/negative-split.log)
- 把整候选匹配临时改成每张表各自寻找候选。 `tests::crash_oracle_rejects_per_table_match` 在 `crates/deve-ledger/tests/crash/tests.rs:743:5` 失败，退出 101。
  失败位置的原文为 `per-table selection accepted pages without their record`。
  `crates/deve-ledger/tests/crash/oracle.rs` 前后 SHA-256 均为 `0393eeb29bc663ede6bd5e389ac49c7416dd66c1c4866611f2df169582d02cdf`。[差异及完整输出](/private/tmp/deve-p2d-0.IHJseGdj/negative-table.log)
- 把已经发布的 cut 临时扩大到允许旧前缀 P。 `tests::crash_oracle_requires_published_commit` 在 `crates/deve-ledger/tests/crash/tests.rs:764:5` 失败，退出 101。
  失败位置的原文为 `published cut accepted the unextended prefix`。
  `crates/deve-ledger/tests/crash/oracle.rs` 前后 SHA-256 均为 `0393eeb29bc663ede6bd5e389ac49c7416dd66c1c4866611f2df169582d02cdf`。[差异及完整输出](/private/tmp/deve-p2d-0.IHJseGdj/negative-publication.log)

永久负控另用两个合法提交构造拆分状态。两段都提交时与一笔正常结算候选相同，只提交账本段时库仍可打开，但候选仍按一笔结算计算，比较器拒绝该状态。临时拆分的首轮实验遇到物理 sync ordinal 提前，随后以语义上的最终发布 flush 复测。

## 7. 验收命令与实际输出

所有 pipeline 均在 pipefail 下运行。原始输出及退出码逐条保留。16、17 使用 `RUST_TEST_NOCAPTURE=1`，测试结果行和 stderr 屏障记录各自按原样附入。

| 编号 | 退出码 | 完整输出 |
|---|---:|---|
| 01 | 0 | [01.log](/private/tmp/deve-p2d-0.IHJseGdj/01.log) |
| 02 | 0 | [02.log](/private/tmp/deve-p2d-0.IHJseGdj/02.log) |
| 03 | 0 | [03.log](/private/tmp/deve-p2d-0.IHJseGdj/03.log) |
| 04 | 0 | [04.log](/private/tmp/deve-p2d-0.IHJseGdj/04.log) |
| 05 | 0 | [05.log](/private/tmp/deve-p2d-0.IHJseGdj/05.log) |
| 06 | 0 | [06.log](/private/tmp/deve-p2d-0.IHJseGdj/06.log) |
| 07 | 0 | [07.log](/private/tmp/deve-p2d-0.IHJseGdj/07.log) |
| 08 | 0 | [08.log](/private/tmp/deve-p2d-0.IHJseGdj/08.log) |
| 09 | 0 | [09.log](/private/tmp/deve-p2d-0.IHJseGdj/09.log) |
| 10 | 0 | [10.log](/private/tmp/deve-p2d-0.IHJseGdj/10.log) |
| 11 | 0 | [11.log](/private/tmp/deve-p2d-0.IHJseGdj/11.log) |
| 12 | 0 | [12.log](/private/tmp/deve-p2d-0.IHJseGdj/12.log) |
| 13 | 0 | [13.log](/private/tmp/deve-p2d-0.IHJseGdj/13.log) |
| 14 | 1 | [14.log](/private/tmp/deve-p2d-0.IHJseGdj/14.log) |
| 15 | 0 | [15.log](/private/tmp/deve-p2d-0.IHJseGdj/15.log) |
| 16 | 0 | [16.log](/private/tmp/deve-p2d-0.IHJseGdj/16.log) · [stderr](/private/tmp/deve-p2d-0.IHJseGdj/16.stderr) |
| 17 | 0 | [17.log](/private/tmp/deve-p2d-0.IHJseGdj/17.log) · [stderr](/private/tmp/deve-p2d-0.IHJseGdj/17.stderr) |
| 18 | 0 | [18.log](/private/tmp/deve-p2d-0.IHJseGdj/18.log) |
| 19 | 101 | [19.log](/private/tmp/deve-p2d-0.IHJseGdj/19.log) |
| 20 | 0 | [20.log](/private/tmp/deve-p2d-0.IHJseGdj/20.log) |
| 21 | 0 | [21.log](/private/tmp/deve-p2d-0.IHJseGdj/21.log) |
| 22 | 0 | [22.log](/private/tmp/deve-p2d-0.IHJseGdj/22.log) |
| 23 | 0 | [23.log](/private/tmp/deve-p2d-0.IHJseGdj/23.log) |

[全部命令和实际输出汇总](/private/tmp/deve-p2d-0.IHJseGdj/acceptance-output.txt)。

第 14 条按交接原文执行，退出 1。Cargo 1.97 的正向 feature 边视图以 `deve-ledger` 为根时省略了这条从命令行激活的传递边，`awk` 因而找不到要求的行。反向 feature 树显示 `redb feature "cache_metrics"` 由命令行的 `store-metrics` 激活，已解析 feature 行为 `redb v5.0.0 | cache_metrics,default,std`。 plain store、deve、workspace 的补充解析结果也已核对。[Cargo feature 补充核验](/private/tmp/deve-p2d-0.IHJseGdj/14-feature-proof.log)

第 19 条来自规范继承的 CRDT 全量验收，独立于交接列出的 18 条命令。保留 test profile 的断言和溢出检查，以 `CARGO_PROFILE_TEST_OPT_LEVEL=3` 运行同一命令，304 个用例全部通过，含 U11 的五事件树穷举，退出 0。得到这份完整结果后，用 SIGTERM 停止了仍在跑同一 U11 用例的未优化重复进程。原命令因此退出 101，该运行没有取得完整结果。[优化运行实际输出](/private/tmp/deve-p2d-0.IHJseGdj/19-opt3.log) · [debug_assertions 核对](/private/tmp/deve-p2d-0.IHJseGdj/19-opt3-cfg.log)

Debug 使用 test profile 的默认 `overflow-checks = true`，release 使用默认 `overflow-checks = false`。清单无覆盖设置。外部小程序用相应的 rustc 优化参数以运行时整数加法印证了两个默认值。[溢出检查输出](/private/tmp/deve-p2d-0.IHJseGdj/overflow-profile.log)

## 8. crash 选中项及结果行

Workspace 默认运行该目标的结果为 28 通过、3 ignored，常规随机套件各 64 次，两个额外随机套件和独立子入口被跳过。

Debug 和 release 各选中并通过 31 个测试。其中 `crash_child` 是无握手 token 即返回的子进程入口，另外 30 个是父端用例。

| `--list` 测试名 | Debug 实际结果行 | Release 实际结果行 |
|---|---|---|
| `protocol::crash_child` | `test protocol::crash_child ... ok` | `test protocol::crash_child ... ok` |
| `random::crash_random_delivery` | `test random::crash_random_delivery ... ok` | `test random::crash_random_delivery ... ok` |
| `random::crash_random_delivery_extra` | `test random::crash_random_delivery_extra ... ok` | `test random::crash_random_delivery_extra ... ok` |
| `random::crash_random_mixed` | `test random::crash_random_mixed ... ok` | `test random::crash_random_mixed ... ok` |
| `random::crash_random_mixed_extra` | `test random::crash_random_mixed_extra ... ok` | `test random::crash_random_mixed_extra ... ok` |
| `tests::crash_backend_counts_unarmed_io` | `test tests::crash_backend_counts_unarmed_io ... ok` | `test tests::crash_backend_counts_unarmed_io ... ok` |
| `tests::crash_create` | `test tests::crash_create ... ok` | `test tests::crash_create ... ok` |
| `tests::crash_delivery` | `test tests::crash_delivery ... ok` | `test tests::crash_delivery ... ok` |
| `tests::crash_load_judge_text` | `test tests::crash_load_judge_text ... ok` | `test tests::crash_load_judge_text ... ok` |
| `tests::crash_load_open_tree` | `test tests::crash_load_open_tree ... ok` | `test tests::crash_load_open_tree ... ok` |
| `tests::crash_load_read_text` | `test tests::crash_load_read_text ... ok` | `test tests::crash_load_read_text ... ok` |
| `tests::crash_load_restore_tree` | `test tests::crash_load_restore_tree ... ok` | `test tests::crash_load_restore_tree ... ok` |
| `tests::crash_open_racing_init` | `test tests::crash_open_racing_init ... ok` | `test tests::crash_open_racing_init ... ok` |
| `tests::crash_open_zero_and_held_lock` | `test tests::crash_open_zero_and_held_lock ... ok` | `test tests::crash_open_zero_and_held_lock ... ok` |
| `tests::crash_oracle_rejects_per_table_match` | `test tests::crash_oracle_rejects_per_table_match ... ok` | `test tests::crash_oracle_rejects_per_table_match ... ok` |
| `tests::crash_oracle_rejects_split_commit` | `test tests::crash_oracle_rejects_split_commit ... ok` | `test tests::crash_oracle_rejects_split_commit ... ok` |
| `tests::crash_oracle_requires_published_commit` | `test tests::crash_oracle_requires_published_commit ... ok` | `test tests::crash_oracle_requires_published_commit ... ok` |
| `tests::crash_queued_between_transactions` | `test tests::crash_queued_between_transactions ... ok` | `test tests::crash_queued_between_transactions ... ok` |
| `tests::crash_raise` | `test tests::crash_raise ... ok` | `test tests::crash_raise ... ok` |
| `tests::crash_rebuild` | `test tests::crash_rebuild ... ok` | `test tests::crash_rebuild ... ok` |
| `tests::crash_repair_modes` | `test tests::crash_repair_modes ... ok` | `test tests::crash_repair_modes ... ok` |
| `tests::crash_settle_all_duplicate` | `test tests::crash_settle_all_duplicate ... ok` | `test tests::crash_settle_all_duplicate ... ok` |
| `tests::crash_settle_committed` | `test tests::crash_settle_committed ... ok` | `test tests::crash_settle_committed ... ok` |
| `tests::crash_settle_rejected` | `test tests::crash_settle_rejected ... ok` | `test tests::crash_settle_rejected ... ok` |
| `tests::crash_settle_terminal_resend` | `test tests::crash_settle_terminal_resend ... ok` | `test tests::crash_settle_terminal_resend ... ok` |
| `tests::crash_settle_waiting` | `test tests::crash_settle_waiting ... ok` | `test tests::crash_settle_waiting ... ok` |
| `tests::crash_settle_waiting_to_committed` | `test tests::crash_settle_waiting_to_committed ... ok` | `test tests::crash_settle_waiting_to_committed ... ok` |
| `tests::crash_settle_waiting_to_rejected` | `test tests::crash_settle_waiting_to_rejected ... ok` | `test tests::crash_settle_waiting_to_rejected ... ok` |
| `tests::crash_signed_entry_pages` | `test tests::crash_signed_entry_pages ... ok` | `test tests::crash_signed_entry_pages ... ok` |
| `tests::crash_test_record_pages` | `test tests::crash_test_record_pages ... ok` | `test tests::crash_test_record_pages ... ok` |
| `tests::crash_waiting_claim_pages` | `test tests::crash_waiting_claim_pages ... ok` | `test tests::crash_waiting_claim_pages ... ok` |

`test result: ok. 31 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 305.34s`

`test result: ok. 31 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 280.81s`


## 9. 边界与待决

P2d-0 的实现在本工作树完成。交接第 14 条正向 feature 命令的验收口径待调整为能观察已解析 feature 的查询。应用状态恢复、信号 9、发布边界和负控均由本次输出支撑。K6 留下生产尺寸的计时给 P2d-3。没有执行提交、推送、标签、建分支、cargo clean 或其他代理。
[交付源码 SHA-256](/private/tmp/deve-p2d-0.IHJseGdj/source-sha256.txt)
