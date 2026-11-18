## 执行摘要

1. **建议先把 Deve-Notebook 收敛为单一权威服务器上的个人 Markdown 笔记本。** 多设备访问、历史恢复和外部编辑值得保留。多人同文共编、离线节点合并、原生客户端应分别立项。当前定位文档写的是个人 Wiki，README 承诺的是协作笔记本。[产品定位](/Users/develata/gitclone/Deve-Notebook/docs/plan/02_positioning.md:18) · [README](/Users/develata/gitclone/Deve-Notebook/README.md:9)
2. **当前最值得修的是丢稿风险。** 工作区写回会直接覆盖 Markdown，外部变更候选只持有内容指纹。仓库自己的 Windows 已知问题也记录了未摄取内容被覆盖的风险。[投影写回](/Users/develata/gitclone/Deve-Notebook/crates/core/src/sync/projection_io.rs:26) · [已知限制](/Users/develata/gitclone/Deve-Notebook/docs/registry/release-freeze.json:11)
3. **协作承诺需要缩窄或补实现。** 浏览器知道编辑基于哪个版本，却没有把版本发给服务器。仓库级串行写能确定先后，不能判断过期位置是否仍指向用户想改的文字。[浏览器编辑发送](/Users/develata/gitclone/Deve-Notebook/apps/web/src/editor/delta_input_forward.rs:40) · [现行并发契约](/Users/develata/gitclone/Deve-Notebook/docs/plan/09_web_thin_client_ledger.md:77)
4. **最明确的性能问题在正常保存路径。** 每次内容追加都在 Redb 写事务里读取、排序并验证该文档的既有操作，随后在仓库写锁内重建并写回整份文件。[追加校验](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/append_validate/content.rs:13) · [编辑落账与写回](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/handlers/document/edit_apply.rs:86)
5. **规模实测为 340,255 行 Rust。** 扣除测试命名路径和开发检查器，产品 Rust 为 208,874 行。按上述个人笔记本范围，我估计必要实现约 **5.5 万至 8.5 万行，占 26%–41%**。这是重构后的规模估算，口径见第 1 节。
6. **保留 Redb 事务、稳定 ID、写入去重和投影故障后的确认语义。** 这些设计已经保护了用户数据。应把它们集中到少数可调用的接口里。[事务与去重索引](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/ops/write_generated.rs:50) · [写回失败仍确认提交的测试](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/tests/edit/edit_projection_ack_test.rs:8)
7. **最大的结构性耦合藏在小文件之间。** `RepoManager` 的固有实现在 48 个非测试命名文件中出现，Web 的 `CoreSignals` 有 118 个公开字段。继续拆文件很难降低改一项功能要理解的状态量。[Ledger manager](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/manager) · [CoreSignals](/Users/develata/gitclone/Deve-Notebook/apps/web/src/hooks/use_core/state/core_signals.rs:28)
8. **治理成本已经挤占重构空间。** 38 份 baseline TSV 有 7,095 条规则，其中 6,458 条要求指定文本出现。一次 WebSocket 模块拆分之后，仓库专门提交了 `61f7562c7` 去修两份 TSV。[规则目录](/Users/develata/gitclone/Deve-Notebook/tools/baseline/src/specs) · [规则执行器](/Users/develata/gitclone/Deve-Notebook/tools/baseline/src/spec.rs:24)
9. **原生交付是最适合先冻结的成本中心。** 最近 100 个提交标题中有 64 个含 `Android`。首发清单已涵盖 Windows 安装包、macOS DMG 和签名 APK，而这些产物是否解决用户必须在本地完成的任务，仍是产品决定。[首发产物清单](/Users/develata/gitclone/Deve-Notebook/docs/registry/release-freeze.json:27)
10. **重启顺序应从恢复演练开始。** 先证明旧数据能在另一份目录完整打开，再固定并发、外部写回和长历史三个场景，随后精简协议、UI 和发布流程。现有 JSONL 导出主要遍历 `LEDGER_OPS`，完整恢复还涉及其他持久状态。[导出实现](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/export_entries.rs:13) · [历史锚点存储](/Users/develata/gitclone/Deve-Notebook/crates/core/src/source_control/commits/mod.rs:53)

## 1. 产品本质与必要复杂度

**已核实。** 审计对象为干净的 `main@85e6554f1`，本地历史有 3,752 个提交，本地 tag 数为 0。全程只读。当前 checkout 的 `.codegraph/` 只有 `.gitignore`，因此用 `git ls-files`、`git show`、`rg` 和源码追踪调用。下面的代码行为来自静态阅读。测试通过率、实际延迟、RSS、浏览器体验和真机行为均待运行验证。

现有产品最有辨识度的能力，是**让一篇普通 Markdown 同时拥有稳定身份、可追溯历史和可供外部工具使用的文件形态**。打开笔记时，服务端从指定仓库取快照与增量。浏览器编辑进入带去重键的事务。磁盘编辑则先成为待审候选。重命名还要维持文档身份。这几件事构成了真正困难、也值得保留的部分。[打开文档](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/handlers/document/open.rs:30) · [编辑事务](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/ops/write_generated.rs:42) · [外部内容摄取](/Users/develata/gitclone/Deve-Notebook/crates/core/src/sync/pending_content.rs:36) · [重命名身份测试](/Users/develata/gitclone/Deve-Notebook/crates/core/tests/watcher_rename_pairing.rs:13)

| 已跟踪 Rust | 文件数 | 总行数 | 其中测试命名路径行数 |
|---|---:|---:|---:|
| `crates/core` | 674 | 103,374 | 38,423 |
| `apps/cli` | 762 | 106,534 | 44,069 |
| `apps/web` | 760 | 88,538 | 18,454 |
| `apps/desktop`、`apps/mobile` | 112 | 17,095 | 5,721 |
| `tools/baseline` | 147 | 24,714 | 3,575 |
| **合计** | **2,455** | **340,255** | **110,242** |

统计按 Git 跟踪的 `.rs` 物理行，含注释、空行。测试命名口径含 `tests`、`*_test`、`test_support`、`benches`、`fixtures` 等路径。内联单测仍计入所在实现文件。因此 208,874 行是产品实现规模的近似上界。仓库另有 631 个 `docs/` 文件、97 个 `AGENTS.md`、280 个 `scripts/` 文件及 8 个 workflow。`scripts/` 顶层有 186 个文件，另有 94 个在 `scripts/lib/`。

**估算与假设。** 假设首要用户是一人，多台设备在线连接同一服务器，需要目录树、Markdown/TeX 编辑、文档历史、外部文件冲突保护、鉴权及可恢复的导出。我的粗估分配是存储与投影 2 万至 3 万行，服务器与 CLI 1 万至 2 万行，编辑器与 Web 交互 2.5 万至 3.5 万行。作为参照，现有 `core/src/ledger` 单独就有 22,835 行非测试命名代码，Web 的 `components` 和 `hooks/use_core` 分别有 30,598 和 14,960 行。**26%–41% 不能当删行指标。** 若不同设备必须独立写并在日后合并，副本身份、因果顺序和冲突历史都会成为必要成本。[Ledger](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger) · [Web components](/Users/develata/gitclone/Deve-Notebook/apps/web/src/components) · [Web 全局协调](/Users/develata/gitclone/Deve-Notebook/apps/web/src/hooks/use_core)

## 2. 按杠杆排序的设计问题

1. **产品把三种不同的“协作”放在一个承诺里。** 已核实，`RegisterWriter` 将写者绑定到 WebSocket 会话。客户端 pending 记录含 `base_version`，实际 `Edit` 消息只有位置操作、文档、客户端键和 scope。双客户端 smoke 等 B 收到 A 的内容后才让 B 编辑。**推断**是两端基于同一旧文本发出的操作可能都合法入账，却改变了不同于用户预期的文字。先给单服务器多设备编辑加文档版本前置条件和冲突草稿。实时同文共编与独立节点离线合并，各自需要单独的产品验收。[写者注册](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/handlers/sync/writer/mod.rs:28) · [本地版本与发送字段](/Users/develata/gitclone/Deve-Notebook/apps/web/src/editor/delta_input_forward.rs:40) · [双客户端 smoke](/Users/develata/gitclone/Deve-Notebook/scripts/smoke-docker-multiclient.mjs:375)

2. **同一 Markdown 路径同时承担输出和未提交输入，丢稿窗口位于两者交界。** 已核实，watcher 对磁盘正文计算 hash，pending 行存路径、身份、hash 和冲突标志。浏览器保存后的投影直接调用 `std::fs::write`。仓库也登记了 Windows 丢通知后可能覆盖外部正文的情况。修复方向是让待审版本持有可恢复的原文，并记录最后一次成功投影的版本。发现磁盘分歧时保留两份正文。若平台无法为任意外部编辑器提供可靠的原子交接，就另存新投影供合并。只在写前比较 hash，仍有检查与替换之间的窗口。[pending 持久化](/Users/develata/gitclone/Deve-Notebook/crates/core/src/sync/pending.rs:93) · [直接写文件](/Users/develata/gitclone/Deve-Notebook/crates/core/src/sync/projection_io.rs:32) · [已登记的覆盖风险](/Users/develata/gitclone/Deve-Notebook/docs/registry/release-freeze.json:19)

3. **UUID-first 在破坏性操作上没有贯彻到底。** `DeleteDoc` 收到路径。`resolve_node_target` 实际查出了 `NodeId`，随后丢弃它。获取写许可后，删除处理器只复核 `kind` 和 `Option<DocId>`，目录的 `DocId` 为空，最后又按路径查一次目录身份。**静态推断**是同路径同类型的替代目录可能通过复核，尚未运行复现。应让树返回的 `NodeId` 随删除、移动、改名命令一路进入事务，并在事务内核对目标和父节点版本。这比再加一层路径检查更直接。[目标解析](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/handlers/docs/node_target.rs:21) · [锁内复核](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/handlers/docs/delete.rs:69) · [目录删除计划](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/manager/dir_structure_plan.rs:75)

4. **普通保存承担了历史审计和文件发布的成本。** 追加校验每次收集该文档全部序号、排序、逐条反序列化。连续追加 \(n\) 个操作，仅既有记录访问就至少有 \(n(n-1)/2\) 次。投影虽使用快照加增量，整份文件写回仍在 repo permit 内，其他文档也共享这把锁。建议在同一 Redb 事务维护文档当前版本和校验所需状态，把全量回放用于恢复、审计及抽样校验。提交时持久登记待投影版本，由后台按序写回。实际节省的延迟和内存需用长历史样本测量。[全历史校验](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/append_validate/content.rs:31) · [快照与增量重建](/Users/develata/gitclone/Deve-Notebook/crates/core/src/sync/rebuild.rs:27) · [锁的持有范围](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/repo_mutation/gate.rs:391)

5. **“保存、采纳外改、命名版本、推送 Git”缺少清楚的用户层次。** README 将外部修改概括为 stage/commit。实际 CLI 有三个独立动作 `Stage`、`Apply`、`Commit`。普通 Apply 写入事实，Commit 覆盖已确认区间。已解决冲突还有“外改已入账、锚点创建失败”的部分成功结果。每增加一个状态，UI、重试和恢复都要解释它。建议日常界面只展示保存状态、待审外改和可恢复历史。有用户需要时再提供命名检查点，Git 发布作为独立导出动作。[README 权威模型](/Users/develata/gitclone/Deve-Notebook/README.md:75) · [CLI 实际命令](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/commands/sc.rs:17) · [部分提交结果](/Users/develata/gitclone/Deve-Notebook/crates/core/src/source_control/commit_authority.rs:9)

6. **文档与 baseline 把可替换的实现写成了必须保留的接口。** 例如下拉菜单的检查直接要求源码出现 `fn viewport_height() -> f64` 和一段指定的 `window.inner_height()` 调用。架构图的“代码视图”生成器从维护好的 fragments 拼接输出。两者都能发现文本漂移，重构后却要人工重新告诉检查器代码在哪里。对视图保留遮挡、焦点和触屏行为测试，对依赖边界保留编译约束。第 5 节给出可直接退出的治理层。[UI baseline](/Users/develata/gitclone/Deve-Notebook/tools/baseline/src/specs/ui_z_index.tsv:14) · [架构视图生成器](/Users/develata/gitclone/Deve-Notebook/scripts/generate-architecture-lisp.sh:12) · [三层文档映射规则](/Users/develata/gitclone/Deve-Notebook/docs/coverage-matrix.md:74)

7. **crate 边界按运行位置划分，业务用例仍散落在 handler、manager 和多层转发里。** Web 整体依赖 `deve_core`。该 crate 无条件声明 Rhai、Argon2、AES-GCM 等依赖，Redb 则有 native 条件门。这里只能确认构建依赖，实际 WASM 体积待测。另一端，`SourceControlApi` 转发给 scoped runtime，再解析执行名称并转给下层 runtime。服务端还用英文错误子串决定 `NothingToCommit` 或 `StorageConflict`。一次重命名或改错误文案都可能波及远端行为。应抽出小型共享协议，按业务用例收拢写入，以有类型的错误穿过应用边界。[Web manifest](/Users/develata/gitclone/Deve-Notebook/apps/web/Cargo.toml:26) · [Core manifest](/Users/develata/gitclone/Deve-Notebook/crates/core/Cargo.toml:23) · [转发入口](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/manager/source_control_api.rs:17) · [错误字符串映射](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/handlers/source_control/errors/map/op_specific.rs:30)

8. **前端“薄壳”规则没有给客户端自身的状态划出好边界。** `use_core` 有 222 个 Rust 文件、20,827 行。一个 `CoreSignals` 同时持有当前文档、编辑 pending、握手、插件响应、树和系统指标。根 hook 既发布整个 state，又发布子 context。光标、撤销、未确认输入和重连确实需要客户端负责。建议把编辑会话、连接订阅、目录导航各自变为一处状态转换，UI 消费其结果；持久写权限和提交结果继续由服务端裁决。默认界面围绕目录、当前笔记和保存反馈组织，历史及冲突按需打开。[全局字段](/Users/develata/gitclone/Deve-Notebook/apps/web/src/hooks/use_core/state/core_signals.rs:28) · [根 hook 装配](/Users/develata/gitclone/Deve-Notebook/apps/web/src/hooks/use_core/mod.rs:104) · [CodeMirror 生命周期](/Users/develata/gitclone/Deve-Notebook/apps/web/js/editor_lifecycle.js:50)

9. **FullPeer 的大跨度追赶在长期使用后存在确定的容量边界。** 序号差超过 1,000 时请求 snapshot。该 snapshot 从源节点事实 1 读取到当前水位。单 payload 上限为 16,384 条事实和 16 MiB。因此一个源超过条数上限后，新节点从零走这条 fallback 会被拒绝。资源上限值得保留。若 P2P 是核心，就实现分页、可恢复游标和同一检查点验证。若用户只是多设备访问同一服务器，可以先退出整个 FullPeer 交付面。[选择 snapshot](/Users/develata/gitclone/Deve-Notebook/crates/core/src/sync/protocol.rs:101) · [全前缀读取](/Users/develata/gitclone/Deve-Notebook/crates/core/src/sync/engine/transfer/snapshot.rs:60) · [载荷上限](/Users/develata/gitclone/Deve-Notebook/crates/core/src/protocol/frame.rs:12) · [范围拒绝](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/range.rs:93)

10. **低配目标缺少和真实负载相连的反馈。** LowSpec 会将 `mem_cache_mb` 预设为 32。核查到的 Redb 打开路径使用默认 builder/open，仓内 Rust 引用未显示这个值传给存储缓存。`PERF-001` 检查预算条目和配置。Criterion 的 `sync_bench` 主要衡量字符串创建、复制和模拟条目复制。建议保留 768 MB 作为部署验收条件，给冷启动、打开长历史、连续编辑和投影积压实际采集 P50/P99、峰值 RSS 和恢复时间。先有测量，再决定缓存大小和数据库选型。[预设](/Users/develata/gitclone/Deve-Notebook/crates/core/src/config/profile.rs:9) · [Redb 打开路径](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/manager/authority_storage_runtime/local_authority/resource.rs:65) · [PERF-001](/Users/develata/gitclone/Deve-Notebook/docs/acceptance-cases/12_tech_release.md:25) · [现有 bench](/Users/develata/gitclone/Deve-Notebook/crates/core/benches/sync_bench.rs:3)

11. **测试有相当价值，但部分测试运行的是另一种装配。** 生产 `AppState` 直接保存 mutation gate 和 watcher。单元测试版通过对象地址查询全局 `HashMap`，并可按需创建 permissive watcher。这样构造 fixture 很方便，却降低了这些测试发现生产装配错误的能力。改为同一个构造器、显式注入测试时钟或故障点。已有真实文件系统 watcher 测试及通过 WS 写后读回的用例应作为重构护栏。[生产与测试 gate](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/state.rs:350) · [测试 watcher](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/state.rs:381) · [真实文件系统测试](/Users/develata/gitclone/Deve-Notebook/crates/core/tests/watcher_platform_fs.rs:23) · [WS 写后读回](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/tests/ws_acceptance/ws_edit_readback_acceptance_test.rs:22)

12. **原生客户端和在线删除仓库，都让低频操作拥有了高昂的常驻成本。** Desktop 管理独立 `deve_cli` 进程，Mobile 的 native feature 嵌入 CLI 服务。在线删除仓库则要跨 catalog、authority、locator、alias、`.notegit` 和 Remote Import 完成交接。相关 ADR 明确记录工作区正文保留、本机 Ledger 历史永久移除、首版缺少受支持的 Ledger 恢复。建议分别用实际原生任务和实际销毁需求决定是否保留。个人笔记本可以先支持“解除挂载”和离线归档。[Desktop 启动](/Users/develata/gitclone/Deve-Notebook/apps/desktop/src/service_entrypoint/spawn_spec.rs:95) · [Mobile 依赖](/Users/develata/gitclone/Deve-Notebook/apps/mobile/Cargo.toml:10) · [删除协调器](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/runtime/repo_lifecycle_runtime/owned_removal.rs:30) · [删除语义 ADR](/Users/develata/gitclone/Deve-Notebook/docs/adr/0014-ownership-aware-local-repo-removal.md:82)

## 3. 删除与冻结候选

以下为建议的退出范围。“冻结”指停止新增能力、移出默认交付，保留读取既有数据的办法。

| 候选 | 已核实的依赖或使用者 | 风险与替代 |
|---|---|---|
| **先删仓内未接入的 Tantivy `SearchService`** | `search` feature 拉入 Tantivy。实际查询逐文档取 ops、重建、匹配、排序。`SearchService` 的构造调用仅见于自身测试。[查询路径](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/handlers/search.rs:99) · [索引实现](/Users/develata/gitclone/Deve-Notebook/crates/core/src/search/mod.rs:43) | **低。** 保留搜索入口和排序语义，解除扫描与 Tantivy feature 的捆绑。将来用语料和延迟数据决定是否加持久索引。仓外库调用方待确认。 |
| **删默认 repo 的兼容转发方法** | `source_control_default_api.rs` 先取当前库名，再进 scoped 方法。Git bridge 测试和 CLI smoke 有直接调用。[兼容入口](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/manager/source_control_default_api.rs:13) · [smoke 调用方](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/commands/git_import_smoke_support.rs:96) | **低至中。** 先迁移到显式 repo handle，再删转发。单库 CLI 的默认选择只在命令入口解析一次。 |
| **归档架构图 fragments、历史报告的文本门禁，合并 AGENTS 层级** | `docs/overview` 有 324 个文件，含 205 个 `.dotfrag`、112 个 `.lispfrag`。baseline 甚至要求一份五月的 graph 报告含指定句子。[生成器](/Users/develata/gitclone/Deve-Notebook/scripts/generate-architecture-lisp.sh:23) · [历史报告断言](/Users/develata/gitclone/Deve-Notebook/tools/baseline/src/specs/graph.tsv:42) | **运行风险低，CI 依赖高。** 先撤对应检查，保留一张当前架构图、根级约定和确有平台差异的局部说明。旧报告可从 Git 历史追溯。 |
| **分批退役 `tools/baseline` 的源码拼写检查与包装脚本** | `check.yml`、candidate 和 release 链均调用检查器。`acceptance_matrix/` 单目录占 12,360 行 Rust。[PR 检查](/Users/develata/gitclone/Deve-Notebook/.github/workflows/check.yml:64) · [检查器](/Users/develata/gitclone/Deve-Notebook/tools/baseline/src/acceptance_matrix) | **中。** 先提取真正运行测试、验证产物及迁移数据的部分，再删 `contains`、源路径镜像和一层命令包装。 |
| **冻结 Desktop/Mobile 本地后端与原生发布矩阵** | 两个 crate、Web native bridge、`native-target-host.yml`、`release-native.yml` 和首发产物清单相连。仅名称含 Android 的 `scripts/` 文件就有 92 个、20,815 行。[原生工作流](/Users/develata/gitclone/Deve-Notebook/.github/workflows/native-target-host.yml:3) · [发布清单](/Users/develata/gitclone/Deve-Notebook/docs/registry/release-freeze.json:27) | **已有本地库时风险高。** 先提供 app-private 数据导出。默认交付响应式 Web 与 Docker。只有离线、文件关联或系统集成有明确需求的平台再恢复。 |
| **冻结 FullPeer mesh、shadow merge 及代理写入** | connector、sync engine、shadow 存储和合并 UI 都依赖它。浏览器编辑还共享握手消息，配置示例则默认关闭 P2P。[P2P 配置](/Users/develata/gitclone/Deve-Notebook/config.example.toml:28) · [共享协议](/Users/develata/gitclone/Deve-Notebook/crates/core/src/protocol/client.rs:23) | **高。** 先分开浏览器会话与 peer 复制。保留既有 shadow 的读取、比较和导出。集中部署用服务器订阅通知其他设备。 |
| **冻结 Git 双向桥、WebDAV/S3 Remote Import 工作流** | Deve checkpoint 可触发 Git 镜像排队。远程导入有独立 artifact、receipt 和恢复状态，还参与 repo 删除。仅 `core/src/remote_import` 就有 10,015 行 Rust。[Git 排队入口](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/manager/commit_runtime.rs:34) · [Remote Import](/Users/develata/gitclone/Deve-Notebook/crates/core/src/remote_import/mod.rs:5) · [删除时的导入交接](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/runtime/repo_lifecycle_runtime/owned_removal.rs:222) | **中至高。** 先结清或导出待处理记录。普通发布用独立目录的 Markdown 导出，灾备使用可恢复的仓库备份。需要远端审核导入时再保留对应适配器。 |
| **冻结通用 Rhai host、Agent Bridge 和 AI 设置面** | 仓内产品插件目录只有 `ai-chat`。启动器严格加载外部插件，识别内置源码目录时移除同名项，再装配内置 AI。聊天还接入 HTTP 设置和 Web 状态。[插件目录](/Users/develata/gitclone/Deve-Notebook/plugins) · [实际加载顺序](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/commands/serve/support.rs:36) · [设置路由](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/router.rs:83) | **编辑主链风险低，外部插件兼容性待核。** 若聊天必需，保留一个可选后端服务。等出现第二个真实扩展需求，再决定通用 host 的接口。 |
| **冻结在线永久删除 repo** | 生命周期协调器、后台 job、目录所有权证明与中断恢复依赖这项语义。[协调器依赖](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/runtime/repo_lifecycle_runtime.rs:46) · [数据后果](/Users/develata/gitclone/Deve-Notebook/docs/adr/0014-ownership-aware-local-repo-removal.md:82) | **高。** 首先提供解除挂载和归档。已有删除 job 保留恢复入口，直到能证明每个 job 都已结束。 |

## 4. 目标架构

**建议采用四个编译边界，继续用 Rust、Redb、Axum、Leptos 和 CodeMirror。** 目前值得改变的是依赖方向、事务长度和用户操作语义。仓库已有这些技术的可工作实现，审计没有得出必须更换技术栈的证据。[Workspace](/Users/develata/gitclone/Deve-Notebook/Cargo.toml:1) · [Redb 决策](/Users/develata/gitclone/Deve-Notebook/docs/adr/0002-redb-over-sled.md) · [Web 编辑器](/Users/develata/gitclone/Deve-Notebook/apps/web/src/editor/mod.rs)

| 边界 | 职责 |
|---|---|
| `deve_types`，从现有 core 提取 | 共享 `RepoId`、`NodeId`、文档版本、命令、结果和错误码。依赖限于传输所需类型。浏览器命令与 peer 复制协议各有自己的消息集合。 |
| `deve_core`，原生库 | 在一个 crate 内按 `document`、`history`、`store`、`workspace` 组织。通过已绑定身份的 repo handle 打开、提交、移动、读取历史、审核外改。Redb 表、文件路径和锁留在内部。 |
| `deve_cli`，服务器及命令入口 | Axum 做鉴权、请求转换和订阅。Clap 调用同一批用例。挂载中的库由服务持有 writer，离线维护取得独占权。宿主负责后台投影、关停和可观测性。 |
| `deve_web`，浏览器客户端 | 只依赖共享类型。编辑会话拥有本地草稿、光标、撤销、已读版本和待确认批次。连接层拥有订阅及重连。目录和编辑器消费各自的状态。 |

**一条保存路径就应能讲清楚系统。**

1. 打开文档返回稳定 ID、正文和文档版本。客户端以一次编辑批次提交 `doc_id`、`expected_revision`、稳定请求 ID 和变更内容。
2. 服务端绑定仓库和写权限。事务先处理已成功的相同请求，再核对文档版本，原子写入事实、当前文档状态、去重结果和待投影版本。过期请求返回冲突；客户端保留草稿。
3. 事务持久化后确认保存。投影 worker 按文档顺序发布最新版本，故障可以从持久任务恢复。界面能分别显示“已保存”和“Markdown 文件待同步”。订阅事件携带仓库、文档和版本，客户端丢弃旧订阅结果。
4. 外部编辑通过“捕获原文 → 比较上次投影 → 审核或合并 → 同一提交入口”进入历史。每个可恢复候选都有正文。后台积压和磁盘冲突有独立状态。

这个方向延续了现有“账本提交成功后，即使文件写回失败也要 Ack”的正确语义，并消除了普通编辑必须等待整份文件发布的依赖。[现行确认边界](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/handlers/document/write_confirmation.rs:44)

**唯一会推翻这个主方案的决定，是普通 Markdown 文件必须在任何时刻都拥有最终写权。** 若这是产品承诺，我会改选文件为权威，Redb 保存可重建索引和版本历史，并单独设计重命名身份恢复。若多个离线节点都要独立写，则保留按源复制和合并基线，先解决第 2 节的追赶上限。两种选择都比让用户自己推断“这次到底以哪份为准”清楚。[当前三库与身份定义](/Users/develata/gitclone/Deve-Notebook/docs/plan/01_terminology.md) · [外部编辑原始目标](/Users/develata/gitclone/Deve-Notebook/docs/plan/02_positioning.md:26)

## 5. 治理与测试是否回本

**判断：数据边界和真实行为测试值得保留；逐章节映射、源码拼写检查、历史报告门禁和全平台首发证据链，应大幅缩减。**

| 已核实的证据 | 能回答的问题 |
|---|---|
| `acceptance-matrix.tsv` 有 461 个数据行。其中 `document` 289、`source-ref` 69、`receipt` 39、`test` 35、`gap` 25、`script` 4。[验收矩阵](/Users/develata/gitclone/Deve-Notebook/docs/registry/acceptance-matrix.tsv) | 能定位规范、证据和已知缺口。判断功能是否工作，还要读对应的运行断言。 |
| `PERF-001` 对 open、edit、mount、RSS 的断言是预算条目存在。其 TSV 最后调用的是 LowSpec 配置预设测试。[验收用例](/Users/develata/gitclone/Deve-Notebook/docs/acceptance-cases/12_tech_release.md:25) · [对应规则](/Users/develata/gitclone/Deve-Notebook/tools/baseline/src/specs/perf_budget.tsv:25) | 能发现预算文档和预设漂移。运行性能需要另一份测量。 |
| CI 也有真正的整套 `cargo test --locked`，并在真实文件系统上测 watcher 替换、重命名和写回抑制。[workspace tests](/Users/develata/gitclone/Deve-Notebook/.github/workflows/check.yml:136) · [watcher CI](/Users/develata/gitclone/Deve-Notebook/.github/workflows/check.yml:283) | 这些能捕获数据和平台回归，重构时应优先继承。 |
| 8 个 workflow 共 4,336 行。`native-target-host`、`release-native`、`release-candidate` 三个合计 3,091 行。发布 tag 还要绑定特定 aggregate run。[发布绑定](/Users/develata/gitclone/Deve-Notebook/.github/workflows/release.yml:42) | 能证明特定交付物从哪次运行产生。收益取决于对应平台是否真的发布。 |

**建议的最小替代。** 保留一份产品范围及非目标、一份数据与恢复契约、一份运行部署说明。只有改变文件格式、并发语义或权限边界的决定写 ADR。根 `AGENTS.md` 指向这些入口。PR 门禁保留格式、Clippy、目标平台编译、领域测试和一个真实浏览器主流程。文件系统矩阵按已支持的平台跑。发布流程只验证实际发行的产物、哈希和安装启动。现有 97 份 agent 说明和 114 份历史报告可先解除 CI 引用，再按维护价值归档。[现行工作项流程](/Users/develata/gitclone/Deve-Notebook/AGENTS.md:63) · [文档映射要求](/Users/develata/gitclone/Deve-Notebook/docs/coverage-matrix.md:74)

回归测试优先回答六件事：**重发只落一次、过期编辑保住草稿、重命名后仍是同一文档、陌生磁盘正文能找回、投影失败后已确认的编辑可恢复、备份在空目录能恢复。** 再给长历史和受限内存设实际观测。这样即使替换模块名、表布局和 UI 结构，测试仍有用。[已有幂等用例](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/tests/edit/edit_idempotency_test.rs) · [已有故障用例](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/tests/edit/edit_projection_ack_test.rs)

## 6. 分阶段迁移顺序

| 阶段 | 可交付的改动 | 离开这一阶段的条件 |
|---|---|---|
| **0・建立旧版恢复基线** | 明确旧库、原生 app-private 库、shadow 和外改是否有真实数据。在停写副本上保存 Redb、host 身份与 locator、工作区原文及待处理状态，另做可读 Markdown 导出。 | 在空目录恢复，核对文档 ID、路径、正文、历史锚点及待审外改。现有 JSONL 和 Markdown 导出分别验证用途。[导出入口](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/commands/export.rs:32) |
| **1・收窄首发和 CI** | 保留当前可运行版本。把计划冻结的平台移出必过矩阵，把纯文本检查逐批降级。先保住真实 WS、watcher、鉴权和浏览器主流程。 | 同一提交能由简化 CI 构建 Web/Server/Docker；已选行为测试仍可独立失败并指出原因。[当前 Docker 的前后端装配](/Users/develata/gitclone/Deve-Notebook/Dockerfile:14) |
| **2・先修数据风险，高风险** | 目录命令绑定稳定 `NodeId`。外改先保留正文，写回发现分歧时保留两版。为已有数据加只读检查。 | 同路径替换不会作用于错误节点；外部保存与 Web 保存交错时两份内容都可找回；中断后可继续恢复。[现有删除路径](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/server/handlers/docs/delete.rs:69) |
| **3・统一编辑事务与协议，高风险** | 在现有服务后加入按文档版本提交的用例。新旧读取结果可并行比对，写入始终只有一个入口。Web 与 CLI 依次迁移。 | 双标签页过期写入得到明确结果，重复请求返回同一确认，切库后的旧响应失效。旧客户端收到明确的协议版本提示。[当前协议版本入口](/Users/develata/gitclone/Deve-Notebook/crates/core/src/protocol/frame.rs:12) |
| **4・缩短事务并移出投影，高风险** | 新增事务内派生状态与持久投影任务。用旧账本回放校验派生状态，再切换正常保存路径。 | 比对所有样本的正文和版本。在提交前、提交后、文件替换前后中断均可恢复。记录 768 MB 条件下的延迟、RSS 和积压。切换后的新写入也要能随回退恢复。[现有追加事务](/Users/develata/gitclone/Deve-Notebook/crates/core/src/ledger/ops/write_generated.rs:50) |
| **5・缩小 API 和前端** | 提取共享类型，按文档、目录、连接拆状态所有权。移除隐式 repo wrapper、未使用索引和无调用方的转发。 | 日常编辑不加载插件或 peer 业务依赖。浏览器完成打开、编辑、重连、外改审核和历史恢复；实现改名无需同步修改文本门禁。[当前 Web 依赖](/Users/develata/gitclone/Deve-Notebook/apps/web/Cargo.toml:26) |
| **6・退役外围** | 依据所有者决定退役 native、mesh、双向 Git 或远端导入。先停新任务，再结清队列，最后移除代码及对应 workflow。 | 真实使用中的数据已导出或仍有独立读取器。每个已承诺平台能从空环境安装并恢复数据。 |

## 7. 只有所有者能回答的问题

1. **你说的“协作”具体是哪一种经历？** 在手机上接着电脑写、两个人同时改同一段、两台离线设备几天后合并，分别对应集中式版本检查、实时协作算法和副本合并协议。[当前并发边界](/Users/develata/gitclone/Deve-Notebook/docs/plan/09_web_thin_client_ledger.md:77)
2. **用 VS Code 保存 Markdown 后，你期望 Deve 立即承认这次修改，还是先让你审核？** 如果正文在任何外部工具中保存就应生效，文件权威值得认真选择。若外改必须可审核，账本与不可丢失的候选正文值得投入。[最初的外部编辑验收](/Users/develata/gitclone/Deve-Notebook/docs/plan/02_positioning.md:30)
3. **历史要恢复到什么粒度？** 上一次保存、任意一次编辑、命名检查点、逐设备操作来源、Git 可发布提交，哪几项你实际会用？这个回答决定是否值得长期维护逐操作账本、commit anchor 和 Git 映射。[现行历史语义](/Users/develata/gitclone/Deve-Notebook/docs/plan/05_diff_logic.md:294)
4. **现在哪些机器上有必须保住的旧数据？** 尤其是桌面或手机私有目录、已删除文档的历史、未合并 shadow、尚未 Apply 的外改。允许破坏 API 兼容，与能否丢弃这些状态是两项决定。[旧格式离线导出](/Users/develata/gitclone/Deve-Notebook/apps/cli/src/commands/export/legacy_v2.rs) · [本地库删除后果](/Users/develata/gitclone/Deve-Notebook/docs/adr/0014-ownership-aware-local-repo-removal.md:82)
5. **哪个原生平台有浏览器完成不了的日常任务？** 请按具体任务选，例如无服务器时本地打开库、系统文件关联、后台同步。答案决定 Desktop 子进程和 Mobile 嵌入服务各自是否值得维护。[现行原生模式](/Users/develata/gitclone/Deve-Notebook/README.md:179)
6. **你的真实笔记库和部署预算有多大？** 文档数、最大单篇、最长编辑历史、同时在线设备、可接受的保存延迟，比单独给出“768 MB VPS”更能决定索引、缓存和复制策略。[现行性能预算](/Users/develata/gitclone/Deve-Notebook/docs/plan/21_perf_budget.md:24)
7. **如果下个版本只能交付三项让你每天打开它的能力，你会选哪三项？** 编辑与检索、外部工具往返、历史恢复、离线、AI 对话、Git 发布和多库管理目前都能产生首发工作。这个排序应决定下一轮工程投入。[当前能力清单](/Users/develata/gitclone/Deve-Notebook/README.md:19)