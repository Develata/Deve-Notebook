# Deve-Notebook 自动化验收矩阵设计研究

**建议建立一份按使用流程维护的矩阵。每行说明谁从哪个入口做什么、应看到什么、重新读取或重启后还应得到什么。只有指定测试在规定环境中实际执行并通过，这一行才算通过。** A1–A6 用来关联跨阶段义务。工作项继续拥有规格、命令和负对照。既有测试直接绑定，避免为了填矩阵再写一份相同的测试。

首批可以从已合并的库行为开始，同时登记 P5-5 至 P8 的待办。**最值得先验收的纵向流程是 agent 从 CLI 读取 Frontier、提交编辑、丢失回执、重启 CLI 并重发，最后读到同一回执和唯一一次持久效果。** 这条流程把 P2 的事务、P5 的引擎、P6 的传输和 P7 的 journal 连在一起。任何一层单独通过，都不足以关闭它。[Phase 2 gate map](../../../docs/work/2.md:599)

研究基线为 `main@a8ac2456813ad60a5abf27f6782351e82db52b10`，旧实现为 `legacy/v0@85e6554f1`。以下“有测试”表示在该提交核见了测试或明确标出的实施记录。本次只读，未运行会产生构建产物的 Cargo 命令，未查看并行工作树，也未修改、提交或推送文件。下文新路径、行 ID 和命令均为设计提案。

## Q1　已经承担哪些验收义务

**建议以这张表作为种子。** ★ 表示 agent 直接使用或依赖该行为。表中合并展示同一阶段的相关流程，实际立项时按可独立失败的结果拆行。

| 阶段与入口 | 使用流程与必须观察到的结果 | 指定提交上的覆盖与依据 |
|---|---|---|
| 0 · 工作区、CI ★ | 新骨架能构建、测试，旧实现可从固定分支取回。路线图还记有补文档链接检查的承诺。 | 已有 Ubuntu 上的 fmt、clippy、workspace test。工作流中未见链接检查。[路线图 Phase 0](../../../docs/roadmap.md:15) · [CI](../../../.github/workflows/check.yml:10) |
| 1a · CRDT 库 ★ | **spike 1**。参考解释器、优化回放逐事件比较字符 `(ID, 值, 作者)`，枚举小历史交付顺序，覆盖 move tree、反向插行、同位 agent 段落、Unicode、两组依赖的 `Xa` 反例。**spike 7** 是可选的 Sal/Lean 精化。 | W0–W4 有固定种子、固定枚举规模、差分和 mutant 记录。W5 的 Loro 差异有记录。spike 7 未做。[1a W0–W5](../../../docs/work/1a.md:9) · [spike 1–7 原表](../../../docs/research/2026-11-crdt/report.md:237) |
| 1b · model、ledger、原型 ★ | B1 轨迹、B2 结构触发条件、B3 按作者/intent 撤销与 redo、B4 的 v1 锚点、B5 编码签名和确定性接纳、B6 **spike 2**、B7 冻结。**spike 5 的格式部分**覆盖旧基线、代签归属、并发与因果吊销、迟到和跨仓库拒绝。 | 有独立字节向量、76 个 fixture 行、性质测试、到达顺序 oracle、原型正式回执。v1 保留签名原件，epoch 与 adoption 的保留载荷无效。冻结也约束旧历史的物化结果。[1b 实施记录](../../../docs/work/1b.md:9) · [B5 验收](../../../docs/work/1b-b5.md:705) · [ADR 0025 §5](../../../docs/adr/0025-op-v1.md:192) |
| 2 · store、身份库 ★ | 创建及重开仓库，校验版本和 pin；签名 entry 的 `waiting/rejected/committed`、去重、分页回执、崩溃后的原子性；从 primary tables 重建；**A3** 历史重新校验计数。创建/恢复根密钥和设备密钥、并发 init、登记第二设备、grant/revoke、卡片恢复。 | P2a–e、P4a/b 有实现记录。测试含真实 redb、杀子进程、身份库内测试、并发设备密钥发布。P5-4 的 store 测试明确使用**合成的引擎调用方**。这些证据可直接绑定库行。[P2/P4 状态](../../../docs/work/2.md:118) · [store 重发测试](../../../crates/deve-ledger/tests/command/transaction.rs:184) · [进程测试](../../../apps/deve/tests/processes.rs:46) |
| 2 · 引擎 API ★ | 固定 Frontier 读取、分支视图、历史分页、锚点、重建前后相等、提交后事件；命令签名、编辑、别名、undo/redo。**A1** 重发、旧基线、改名保 `DocId`；**A2** 替换同路径目录后旧删除不伤新 `NodeId`；**A3** 经过引擎仍满足计数门。 | 已有命令编码、派生表、可信回放及 store 事务。`Command::method` 只涵盖 12 个持久命令。基线尚无 `deve-core`。视图归 P5-5，命令归 P5-6，规模证据归 P5-7。[命令枚举](../../../crates/deve-model/src/request/command.rs:214) · [P5 义务逐项归属](../../../docs/work/2-p5.md:23) |
| 2 · host、本机 IPC ★ | 多 CLI 争用只启动一个 host；数据库实例与端点绑定；UID、版本、握手、分片限额、背压；快照转订阅、断线恢复、分页不漏不重。**A1** 在提交前、耐久提交后尚未回字节、部分回复后三处杀进程并重发。C30 要求损坏时报告、停写、退出及客户端恢复。 | P6 待实现。传输是本机 Unix socket 上的 WebSocket。P6 要求 Linux 和 macOS 均有证据。远程 WSS、Windows named pipe 各有后续阶段。[P6 验收](../../../docs/work/2.md:514) · [S2 会话方法](../../../docs/work/2-s2.md:1159) |
| 2 · CLI ★ | `init/status`；建目录和文档、列出/解析/改名/移动/删除/恢复；两种编辑输入、读回、历史、锚点、检出、别名、undo/redo；身份操作、journal 的 list/resend/abandon；`--help` 无副作用，裸命令给提示，`--json` 可解析。**A2** 走真实路径竞态，**A4** 比较 CLI/raw IPC。 | P7 待实现。当前 `main()` 只打印占位消息。已有密钥、初始化和编码测试不能关闭 CLI 行。Phase 2 的“可用”还要求一条真实无界面笔记本脚本。[应用入口](../../../apps/deve/src/main.rs:1) · [S2 命令目录](../../../docs/work/2-s2.md:1135) · [P7](../../../docs/work/2.md:554) |
| 3 · CLI、文件系统、外部编辑器 ★ | **spike 6** 走真实 Vim 两种 `backupcopy` 和 VS Code 保存；漏通知、截断、旧缓冲、交换前后杀进程、Windows 1177、另写路径、同名/大小写冲突、候选分支可列出并看 diff。**A1** 两边版本及作者均可恢复，**A3** 单文档投影阻塞时其他文档可提交。 | 待实现。ADR 0022 另要求真实文件的任意合法 UTF-8 往返、仅换行时最小 CR/LF 编辑且保留字符身份、非 UTF-8 新建/已跟踪/备份路径/旧 fd/重启、失去 `.md` 资格和首次发布路径已占用。[Phase 3](../../../docs/roadmap.md:59) · [ADR 0022 文件字节门](../../../docs/adr/0022-projection-dialect-and-byte-fidelity.md:287) |
| 4 · stdio MCP、CLI 审阅 ★ | agent 凭据签发、限域、期限与吊销；读版本、写提案、重叠后按新基线重做；人审阅、部分采纳、完整合并、另一设备按作者撤销；MCP 会话与 CLI 审阅、真实文件保存并行。**A4** 扩至 MCP。另有 CLI 补全、工具/资源和 agent skill。 | 待实现。**spike 4** 先做有界模型和新规则版本审查，再用两个独立 store 核对“只出现一次、人的改动仍在、原作者与批准者可辨”。L2 默认写入策略仍待定。[Phase 4](../../../docs/roadmap.md:78) · [adoption 工作项](../../../docs/work/adoption.md:11) |
| 5 · 服务、peer、WS、HTTP MCP、条件性只读浏览器 ★ | **A5** 单来源同时超过 16,384 条和 16 MiB，断线分页续传、Bloom 假阳性仍补齐，纯 LAN/经服务器中继都收敛；补 **spike 5** 同号异文、缺父、乱序、重启追赶；**spike 4** 经真实同步复跑。外网 HTTPS 代理、令牌范围、host 移交；**A4** 扩至 WS；**A1** 卷外备份恢复到空目录再重发；**A6** 测完整服务。 | 待实现。API 还须提供绑定 Frontier 的快照、历史、审阅、订阅、逐 Op 对账、回执及 delivery-only。恢复含未决候选、采纳收据及保留的非法字节。若采用只读 Web，对外开放前跑远程请求、安全视图、激活、源码揭示四组门。[Phase 5](../../../docs/roadmap.md:89) · [ADR 0024 §Consequences](../../../docs/adr/0024-remote-client-mode.md:279) |
| 5b · peer、归档、离线归队 ★ | **spike 3**。三写者、旧锚点未发送编辑、缺父；在封口、持久化、删段、切根两侧崩溃；完整档与回收档继续操作，比较正文、树、归属、锚点、撤销。再测双后继暂停、所有者缺席、精确归队/转提案及按仓库授权的 `forget`。 | 先作协议模型，后作规格、原型、真实同步；规则 v2 是首次发布前置门。已有草案和反例属于输入。[Phase 5b](../../../docs/roadmap.md:106) · [epochs-v2 验收](../../../docs/work/epochs-v2.md:82) |
| 6a/6b · editor、桌面完整模式 | 固定组字接口前，桌面测真实拼音、候选窗、10 万字延迟，Windows/Linux 留记录；浏览器测 textarea 提交/取消、emoji 选区、组字中远端插入；Android 真机测 Gboard 26/9 键、搜狗、ART/dex。实时渲染 spike 测源码位置映射。桌面接入 CLI 已起的 host，真实拼音，实时/源码两模式打字与滚动 p99 ≤ 16.7 ms，RaTeX 公式集。 | 设计稿、技术原型已有，产品验收待做。ADR 0022 还要求 CommonMark 652 个基础例、产品 646 个官方结果加 6 个固定结果及 GFM、视图/请求、Enter 原语 6,652 例、UTF-16/emoji 语法命令、重复意图与定界符转换。[输入探针及 Phase 6](../../../docs/roadmap.md:112) · [ADR 0022 解析与视图](../../../docs/adr/0022-projection-dialect-and-byte-fidelity.md:237) · [Enter 及命令](../../../docs/adr/0022-projection-dialect-and-byte-fidelity.md:299) |
| 6、8 · 桌面/Android 远程模式 ★ | 设备签名及作者；远程窗口及子进程只写 outbox、无本地后端；复合请求只凭匹配的整条终局回执出队；备份点两侧、写失败、进程死亡、断线组字；A4、快照订阅对账、限额；吊销、登记、模式交接、全模式/远程模式占用比较。 | 待实现。ADR 0024 decision 6 的**每个回执行**要有独立用例，还包括旧新设备同号、错误 settler、跨 host 转发、吊销后转交已冻结请求、签发记录崩溃/旧备份。规则 v2 屏障下界与晚到 Op 归 epochs。远程断线仅收尾已开始的组字。[远程门逐步脚本](../../../docs/work/remote-mode-gates.md:8) · [回执及登记](../../../docs/work/remote-mode-gates.md:71) |
| 7 · 浏览器；8 · Android；iOS | 浏览器从真实外网编辑、断线重连、读回并核对作者。Android 完整模式真机输入及同步，远程模式复用上行，还要系统后台杀进程后恰好补发一次、真机及最低支持配置的密钥重启签验、恢复旧系统备份不带回队列或旁路文件。 | 浏览器 O2/O8 待定；Android 缺产品和设备执行证据。**iOS 已由 D14 排除**，旧 iOS Simulator 行进入退役处理。Android 验收设备是所有者真机。[Phase 7–8](../../../docs/roadmap.md:144) · [Android 专项](../../../docs/work/remote-mode-gates.md:126) · [D14](../../../docs/research/2026-11-18-decision-log.md:19) |
| 9 · 插件、Git、搜索、发现 ★ | AI chat 插件以自己的 Actor 向提案写入并接受审阅；Git 导入、导出、镜像失败后账本仍可回放、导出可重试；搜索、mDNS、Windows TSF 各待所属工作项细化。 | 待实现。前两项有明确阶段门，其余目前只有交付方向。[Phase 9](../../../docs/roadmap.md:155) |

还有三类必须保留的来源：

- **工作项自己的验收。** 1a 有 wasm、固定种子、反例和有界枚举。1b 的 undo、L0–L4、B6 各有独立 oracle 或运行条件。Phase 2 的 P0/P0a 是位置零回放与修复，P1 是可达索引实测，S1 §12 和 S2 §§1.11、2.9 把要求交给后继。P2a 是建库/打开/差分，P2e 是 entry 整体结算，P2b 是索引/重建，P2c 是可信冷回放，P2d 是崩溃、完整性、热路径及正式重跑；P4a/b 是密钥、互操作、恢复演练及构建隔离。各自的 `Acceptance commands` 和 `Implementation record` 应可从矩阵定位。P5 已有 C1–C8、R1–R9、V1、K1、T1–T8，适合直接引用。P8 还有启用 store 的 workspace、单独调用的无 redb 轻客户端、model wasm 和跨模型证据审查。[1a 通用门](../../../docs/work/1a.md:38) · [S1 §12](../../../docs/work/2-s1.md:544) · [S2 §1.11](../../../docs/work/2-s2.md:493) · [P5 命令](../../../docs/work/2-p5.md:358) · [P8](../../../docs/work/2.md:576)
- **ADR 的效力。** 0016 管旧能力退役与阶段可用性，0017/0019 管格式冻结、分页续传与回收等价，0018 管具名作者、代理入口、按作者撤销和审阅。0020/0021 管真实输入和上屏，0022、0024 的逐项门见上表，0025 冻结 v1 的字节、判定及物化语义。**0023 的状态是 Proposed**；中英目录完整性、参数/复数/平台形式以及英文 Windows 布局可列条件行，尚无据把 `deve-i18n` 或其生成器列为已批准依赖。[ADR 0016 Consequences](../../../docs/adr/0016-rebuild-on-a-new-core.md:17) · [0017](../../../docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md:20) · [0018](../../../docs/adr/0018-agents-as-first-class-actors.md:10) · [0019](../../../docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md:18) · [0020](../../../docs/adr/0020-self-drawn-native-clients.md:18) · [0021](../../../docs/adr/0021-live-render-editor-mode.md:16) · [0023 状态](../../../docs/adr/0023-localization-and-platform-conventions.md:3)
- **旧库存。** 当前 TSV 有 **461 行、262 个非空 case ID、82 个非空 flow ID**。按证据类型分，文档 289、源码引用 69、receipt 39、测试 35、gap 25、脚本 4。`coverage-matrix.md` 映射章节，`features/operation-coverage.md` 映射流与 case，`acceptance-cases/` 保留步骤。阶段归属覆盖存储、外改、审阅、网络认证、发布、桌面渲染/设置/i18n、移动壳、插件及搜索。保留旧 ID 可追溯到具体行为；照搬 461 行会把大批文档引用带成虚假的自动化覆盖。[旧 TSV](../../../docs/registry/acceptance-matrix.tsv:1) · [章节映射](../../../docs/coverage-matrix.md:13) · [操作覆盖](../../../docs/features/operation-coverage.md:4) · [逐阶段去向](../../../docs/roadmap.md:176)

**取舍与风险。** 不采用“每个 crate 一行”或“每个 A 编号一行”。前者会漏掉 CLI 重启后恢复草稿这类跨进程行为，后者会让 store 层的一次成功重发掩盖 CLI、WS、备份恢复各自的失败。

**Verified / inferred** — 基线、测试入口、历史记录、旧表计数及 ADR 状态已核。表中的流程分组和 ★ 是本研究的归纳。  
**Needs the owner: no —** 已签义务可以据此盘点。条件性产品选择见 Q8。

## Q2　一行是什么

**一行是一项可以独立判定成败的流程承诺。** 写成“起始条件 → 使用者动作 → 可观察结果”。涉及持久化时，结果必须包含重开、重连或独立读取后的断言。同一承诺的输入变体放入参数化测试；入口故障、预期结果或关闭阶段独立，就拆行。例如，store 的重开重发、IPC 的回复丢失、CLI 的 journal 恢复各占一行，三者均可标 A1。

建议手工维护这些字段：

| 字段 | 用途 |
|---|---|
| `id`、`outcome` | 稳定的流程 ID；一句可判真的结果。改测试函数名不必改流程 ID。 |
| `surface`、`audience`、`phase`、`due` | 调用边界、使用者、阶段，以及最晚由哪个工作项交付。平台有不同证据要求时显式列出。 |
| `spec`、`covers` | 权威条款的路径和稳定锚点，以及实际覆盖的命令、case 或 A 编号。 |
| `state`、`condition` | `planned`、`required`、`conditional`。条件行写出触发决定；到期时 `planned` 会阻止关闭工作项。 |
| `lane`、`tests` 或 `external` | OS、feature、profile 和运行时机；精确测试键，或外部运行及其证据契约。多个必需键全部满足。 |
| `control`、`legacy` | 对易出现假阳性的行，引用工作项里“改错什么应由谁抓住”；需要迁移时记录旧 requirement/case ID。 |

举例，`store_resend` 可以绑定 `deve-ledger::command` 二进制中的 `transaction::command_rows_commit_refuse_retry_already_achieved_and_alias`。它在重开后重发，若重发再次进入 `prepare` 会直接 panic。`cli_draft_recovery` 则先列 `planned / P7`，写明 whole 文件和 positional splices 都须完整找回并能重做。后者今天没有测试键，也没有通过状态。[store 的实际断言](../../../crates/deve-ledger/tests/command/transaction.rs:239) · [P7 草稿验收](../../../docs/work/2.md:566)

**取舍与风险。** `passed/failed/blocked` 从一次运行导出，不手填。CommonMark 652 例留在上游 fixture 集，矩阵以测试验证完整 case 集及结果；ADR 0024 明定“每个回执行一个 case”，则须能指出具体失败的 case。这样既避免几千行清单，也避免用一个“端到端通过”吞掉失败分支。[ADR 0022 例集](../../../docs/adr/0022-projection-dialect-and-byte-fidelity.md:239) · [远程回执表](../../../docs/work/remote-mode-gates.md:71)

**Verified / inferred** — 两种粒度都能在现有规格找到实例；字段、状态和 ID 是建议。  
**Needs the owner: yes —** 请确认流程粒度和到期规则。它们属于工程治理，毋须加入架构概念表。

## Q3　唯一来源及机械检查

**选择一份 `docs/acceptance/flows.toml`，加一个小型仓库 xtask `tools/acceptance.py`。** Python 3.11 标准库即可读 TOML、JSON 和 XML。测试仍用普通 Rust `#[test]`。建议采用固定版本的预编译 `cargo-nextest` 取得编译后的发现清单与逐例 JUnit 结果。引入成本是一项开发/CI 工具，产品 Cargo 图不增加 crate。TOML 容得下测试数组和平台条件，也可直接审阅；不另行提交生成的 Markdown 矩阵。

检查分三步，分别防三种漏检：

1. **从承诺查行。** 在原有权威条款旁使用稳定 ID，优先沿用 P5 的 `T1`、S2 的命令名、远程回执表行等。以“条款或方法 × 已承诺入口”为键，检查每个到期键都有 `required` 行覆盖。库里现有 12 个持久方法可先用 P5-0 独立向量和无通配分支的 Rust 穷尽匹配守住。P6/P7 再从实际 dispatch、CLI 命令树和共享 wire examples 取集合，Phase 4 加 MCP `tools/list`、资源。对于“杀进程后重发”“候选窗位置”等非命令行为，在所属规格的原门上标键。**机械保证限于这个独立列举的集合。** 自然语言里新增但未登记的承诺，仍需工作项评审发现。不能让矩阵拿自己的 ID 集证明自己完整。[现有 12 个方法](../../../crates/deve-model/src/request/command.rs:216) · [19 个独立向量的测试](../../../crates/deve-model/tests/command_form.rs:243) · [D43 的穷尽 dispatch 和共享样例](../../../docs/research/2026-11-18-decision-log.md:179)
2. **从行查实际测试，再反查。** 每个 Rust 绑定存二元组 `(binary-id, 完整模块::函数名)`。同一 lane 下先做一次无 ID 过滤的 `cargo nextest list --locked --workspace --message-format json`，带该 lane 的精确 target/features。必需键缺失、重复、编译后被 `cfg` 去掉或 `ignored=true` 均失败。新流程测试使用 `acc__<行ID>__<case>`；发现的每个此类测试必须反查到该行及其绑定。既有测试允许沿用原名。对受 `cfg` 控制的新声明，再对受版本控制源码中的保留命名做孤儿 ID 检查；源码命中本身不给通过。普通单元测试无需全体登记。[nextest 发现清单](https://nexte.st/docs/machine-readable/list/)（链接由 Claude 修正：原报告此处为失效占位）
3. **从实际执行查结果。** 按精确 `binary_id(=…) & test(=…)` 合并选择器，运行 `cargo nextest run --locked --profile acceptance --no-tests=fail` 加相同的 workspace/feature 参数及选择器。每次使用新的运行目录或先确保结果文件不存在。要求进程成功，且本次 JUnit 的成功键集覆盖全部预期键；跳过、漏一例、重复结果、超时、空报告、旧报告均失败。关闭阶段还要收齐所需 OS 和外部运行证据。单项调试只报告该行。nextest 的 JUnit 默认可以省略 skipped 项，所以必须从预期集合做差。[发现格式](https://nexte.st/docs/machine-readable/list/) · [精确过滤语法](https://nexte.st/docs/filtersets/reference/) · [JUnit 行与跳过规则](https://nexte.st/docs/machine-readable/junit/)

对测试体还有一个边界。即便 runner 确认执行了函数，也不能判断该函数是否提前 `return` 或是否断言了正确结果。必需环境缺失应让该行报告 `blocked` 并阻止所在门通过。像现有 `crash_child` 这样的辅助入口应绑定其父场景；子入口单独运行时可以什么也不做。[真实辅助入口](../../../crates/deve-ledger/tests/crash/protocol.rs:69)

**取舍与风险。** 单一 Rust 集成测试很适合检查自己的 fixture，无法给出“同批其他测试都实际运行”的独立证据。`cargo test` 的字符串过滤和源码正则都可能匹配错误对象，稳定版 libtest 的 JSON 输出仍标为不稳定。Mantra 的 `req_test` 是成熟的追溯方案，但当前需求用一份映射和结果比对即可满足。旧工具确实做了 case/flow 反向完整性检查，值得继承；其 selector 会接受包含过滤串的函数或模块名，且 `acceptance_matrix/` 单目录已有 59 个文件，不宜复建这套基础设施。旧代码位置为 `legacy/v0:tools/baseline/src/acceptance_matrix/{validate.rs:103,test_selector.rs:72,mod.rs:21}`。[Rust 测试选项](https://doc.rust-lang.org/rustc/tests/index.html) · [Mantra 的追溯模型](https://docs.rs/crate/mantra/latest)

**Verified / inferred** — 已核对 Cargo、nextest、Mantra 的公开接口和旧工具源码；拟议 xtask 尚未实现。  
**Needs the owner: yes —** 批准新增矩阵路径、Python 版本要求、固定的开发工具和 CI 检查。若日后需要产品 crate 暴露新公共接口来枚举命令，应单独审议。

## Q4　agent 应如何运行和验证一个流程

**公共入口测试集中在建议的 `apps/deve/tests/flows/`，使用一个 Cargo integration target。** `support` 只负责临时仓库和身份、启动/回收进程、真实 CLI 调用、原始 IPC 请求、确定性屏障及诊断。预期的正文、ID、作者、回执和错误码写在各场景里。CLI 走 `CARGO_BIN_EXE_deve`，IPC 走真实 socket。Cargo 自身也用隔离项目启动真实 `cargo` 检查结果，这个组织方式可以直接借鉴。[Cargo 集成测试入口](https://doc.rust-lang.org/cargo/reference/cargo-targets.html#integration-tests) · [Cargo 自身如何写测试](https://doc.crates.io/contrib/tests/writing.html)

| 优先场景 | 执行与判定 |
|---|---|
| A1 · 已提交、回执丢失 | 固定请求 ID 和原始输入，在 durable commit 后首个回复字节前杀 host。更改原文件或路径，重启真实 CLI，从持久 journal 重发。比对原回执、唯一 Op/事务效果、作者和重开后的内容。另走提交前、部分回复、`rejected` 已记录、signed entry 缺父后 `waiting → committed`、备份点前后 `unknown/waiting/terminal`。同 ID 改摘要须得 `RequestConflict`。 |
| A1 · 旧基线与草稿 | 两客户端读同一 Frontier，一方写入；另一方分别提交 whole 与 splices，覆盖无重叠成功、有重叠 `BaseConflict`、`BaseNotRepresentable`。读回完整草稿或恢复文件，重做成功；拒绝时没有新增编辑 Op。拒绝回执本身可以持久化。 |
| A2 · 路径解析竞态 | CLI 解析旧目录后暂停；第二客户端替换同路径目录并创建子项；释放原删除。重新按 ID 读取新目录和子项。测试须能抓住事务内偷偷按路径再解析的实现。 |
| A4 · 跨入口一致性 | 从相同初始状态、相同权限分别走 CLI `--json` 和手写的 raw IPC 客户端，避免首次调用改变第二次的前置状态。核对双方实际提交的 typed request、与独立 wire example 的一致性、稳定 code/subcode，以及它位于 domain receipt 还是 `error.data.code`。H 比 host 命令，E 比签名 entry 的提交，L 的参数、文件和密钥错误只在本地断言。P4 阶段扩到 MCP，Phase 5 扩到远程 WS。 |
| 可用性 · 完整工作流 | 空目录 `init` → 建目录/文档 → 读 Frontier → 编辑 → 重命名后按原 `DocId` 读取 → 查作者历史 → 建锚点、继续编辑 → 检出旧版本到新文件 → 重启后读回。额外验证 checkout 拒绝已有目标和数据目录、导出字节正确、源账本不变。 |

进程竞态使用管道或显式 barrier，超时仅用于报告卡在哪一步。每例拥有独立数据、socket、journal、输入和凭据。真实崩溃用子进程实现，持久化结论限定在 `Durability::Immediate` 下的进程死亡。需注入内部故障时走测试构建专用入口，同时跑产品 feature 隔离检查。[P6 屏障、提交错误与恢复](../../../docs/work/2.md:522) · [S2 回执与错误边界](../../../docs/work/2-s2.md:921) · [P5 产品 feature 检查](../../../docs/work/2-p5.md:379)

今天即可用现有库覆盖 “请求字节 → store 结算 → 重开后查回执”，并保留 reference/differential。P5-5 合入后增加固定 cut、`k1` 的 `abM` 及字符 ID、缓存热/冷/陈旧视图一致、重建后逐页历史相等、失败时无事件。P5-6 才能从引擎入口验证命令到签名、撤销和 A2。agent 的拟议入口为：

```sh
python3 tools/acceptance.py list --phase 2
python3 tools/acceptance.py run --lane pr
python3 tools/acceptance.py run --id cli_draft_recovery --json
```

输出包含行 ID、调用入口、具体 case、预期/实际差异、运行环境和证据路径。未实现的 ID 应说明 `planned` 和所属工作项；请求实际运行却没有运行时返回非零。

**取舍与风险。** `trycmd`/`snapbox` 很适合 `--help`、参数、退出状态和少量文件示例；`insta` 适合审阅稳定的展示输出。它们不能单凭一份输出快照证明事务原子性、恢复草稿或签名归属。首批使用 `std::process`、现有 `tempfile` 和结构化断言就足够。[trycmd](https://docs.rs/trycmd/latest/trycmd/) · [snapbox Command](https://docs.rs/snapbox/latest/snapbox/cmd/struct.Command.html) · [Insta 快照审阅](https://insta.rs/docs/quickstart/)

**Verified / inferred** — 场景依据 P6、P7、S2 和 P5-5 的验收条款；共享 harness 与三个 agent 命令是建议。  
**Needs the owner: yes —** P6 的真实 CLI 重发与 P7 的 journal 交付边界需先定，见 Q8。库测试绑定不依赖这个决定。

## Q5　如何接入工作项、旧文档和 CI

**规格拥有行为，矩阵拥有“用什么验证它”的绑定，执行回执拥有本次结果。** 工作项继续写 runnable commands、负对照、测量和实施记录。矩阵引用这些条款；P8 汇集它们，不再造一份手填通过表。现有三条 workspace gate 继续执行。涉及 `deve-crdt`、`deve-ledger`、同步、历史的变更仍需性质或差分测试及跨模型审查。[AGENTS.md 工作项与 gates](../../../AGENTS.md:13) · [P8 证据收集](../../../docs/work/2.md:576)

旧行用基线加旧 requirement/case ID 定位。每个旧 case 在所属阶段记录三个去向之一：

| 去向 | 关闭条件 |
|---|---|
| 已替代 | 指向新行和精确测试，在对应入口实际通过。同批处理旧 TSV、覆盖索引、case 中已接手的部分。一个旧 case 混有多种行为时逐项勾销。 |
| 后移 | 写明后继阶段、工作项和理由，旧行为行继续保留。`STORE-005` 的重建、顺序与格式归 Phase 2；`STORE-007` 起的 watcher 行留至 Phase 3；`flow.ai.chat` 留至 Phase 9。 |
| 退役 | 引用明确所有者决定。Remote Import/Remote Projection 已有路线图直接退役依据。其他失去替代物的行为须取得相应批准。 |

旧系统的优点是能找出没绑定的 case/flow，并在 tag-ready 核对候选和目标环境。代价是 TSV、生成 MD、章节索引、操作映射、impact 和 producer 目录多处联动。当前 impact 文件仍是 `shadow-only`，列有 5 个 profile、14 个 shard；producer 表有 27 项。首批 CI 跑全量快速流程即可，按变更路径跳过用例会增加一条更难验证的路径。旧生成页可标明冻结来源，逐行退役时同步处理相应投影；原始全文始终可在固定旧提交读取。[旧生成页声明](../../../docs/acceptance-matrix.md:1) · [impact](../../../docs/registry/acceptance-impact.json:1) · [producers](../../../docs/registry/acceptance-producers.json:1) · [文档轨道](../../../docs/roadmap.md:176)

建议 `AGENTS.md` 增加这段：

> Update the acceptance row in the same change as an observable flow. Run the named tests through the required surfaces. Record negative controls and unavailable environments in the work item. An item closes only when its due rows have execution evidence.

路线图“文档轨道”增加一句：“重建流程的测试绑定维护于 `docs/acceptance/flows.toml`。替代旧行时登记旧 ID、替代范围及执行证据；后移行保留至指定阶段。”

**取舍与风险。** 只在 P8 回填，往往已经失去对应提交、故障注入点和负对照上下文。强制重跑所有历史实验也会偏离原合同。P5-7 明定同一 merged SHA；早期冻结门保留其历史 SHA。P8 应明确哪些是历史验收事实，哪些是当前候选必须重跑的回归。[P5-7 证据约束](../../../docs/work/2-p5.md:345)

**Verified / inferred** — P8 的三种去向和文档轨道均已明定。新增常设索引和两段治理文字属于提议。  
**Needs the owner: yes —** 涉及 `AGENTS.md`、路线图、docs track、CI 和旧行退役规则。

## Q6　CI 时间、性能与内存

**将每 PR 的功能门、规定工作量下的性能门、只记录的性能观测分开判定。** 三者都可登记在矩阵，但关闭条件不同。

| 项目 | 应怎样判 |
|---|---|
| 矩阵检查与快速场景 | 同一 OS/feature/profile 发现一次，精确测试合批运行一次。若有 \(R\) 个绑定、\(T\) 个发现的测试，集合比对预期为 \(O(R+T)\)，另计每个测试二进制的发现和启动成本。首版保留 `cargo test --locked --workspace`，因此进入快速矩阵的那部分测试会多执行一次。限定首批集合并实测这笔重复成本。 |
| Spike 2 与 A3 | 1b 正式门是 768,000,000 B、无 swap/OOM，进程 `VmHWM ≤ 600,000,000 B`，按键到耐久提交并更新 viewer 的 p95 ≤ 16 ms。1b 记录为 **8.14 ms、412,643,328 B**。Phase 2 生产 store 重跑为 **8.40 ms、462,663,680 B**；这里两数是观测，D44 的索引行数和字节才有绑定判定。A3 硬判实际重验/遍历计数；warm 命中和 stale 确实发生还需正向计数防止全零假绿。 |
| P5–P8 | P5-7 在同一 merged SHA 跑 `a3 / nv1 / charge / peaks / diff / hidden_order / tables / keystroke`。保留固定输入、冷热配置、峰值和分位数。P6 测真实 host 尾延迟、混合传输、慢订阅、host 加解锁的联合峰值，以及两平台 reopen。P7 才能测 `owner` 对成品二进制体积的影响。 |
| 后续阶段 | Phase 5 **A6** 在 768 MB 完整服务上测冷启动、长历史、连续编辑、追赶的 P50/P99 和峰值 RSS；规格未给统一的服务 p99 数值红线。Phase 6 的 **10 万字、打字和滚动、事件到上屏 p99 ≤ 16.7 ms** 是硬门。远程模式和完整模式在同一文档集上比较 RSS、磁盘，计入子进程。 |

性能回执需含 source SHA、二进制/输入摘要、命令、OS/硬件、构建 profile、seed、负载、缓存/内存配置、样本数、正确性与退出码。区分进程 `VmHWM` 和含页缓存的 cgroup `memory.peak`。设备、容器或正式工作量缺失时，记录 `blocked` 或 `diagnostic`。仓库已有正式/诊断区分，可以直接沿用。D40 的生产 store 正式运行含 120 秒预热和 30 分钟采样，显然不适合放进每个 PR。[B6 门定义](../../../docs/work/1b-b6.md:142) · [生产重跑及 D44](../../../docs/work/2-p2d.md:535) · [P5-7](../../../docs/work/2-p5.md:345) · [尚待 P6/P7 的测量](../../../docs/work/2-p4b.md:299)

**成本估计及风险。** Python 和 nextest 在开发/CI 侧运行，服务器无新增常驻进程或产品链接依赖。CI 仍有工具下载、发现、编译缓存、测试子进程和磁盘开销。已有 P4b 的 25 条逐例时间合计约 **45.6 秒**，其中一条进程恢复约 **14.3 秒**；这是旧机器上逐例运行的量级，不能外推成 GitHub Actions 的墙钟时间。试点需分别记录冷/热构建、发现时间、所选测试数、额外墙钟、峰值和缓存体积。重型 host/解锁用例初始串行，轻量用例再按实测调并行度。[P4b 逐例原始时间](../../../docs/research/2026-12-07-p4b-evidence/codex/test-times.json:1)

**Verified / inferred** — 引用的性能数字是仓库有来源的历史测量。新检查器的实际 CI 开销尚未测量。  
**Needs the owner: yes —** 需要批准 CI 工具、运行环境及以后新增的硬阈值；原有阈值和观测的性质已经确定。

## Q7　逐件实施与负对照

每一件独立审查、合并。下列命令为实施后的验收入口。既有工作项命令照常执行。

| 件次 | 交付与可交给 Codex 的部分 | 验收命令与必须抓住的负对照 |
|---|---|---|
| 1 · 现在 | 建 TOML、标准库 `lint`、少量既有库行及后续 planned 行。在原验收条款标稳定键，登记旧 ID。只动矩阵、工具及约定文档。 | `python3 tools/acceptance.py lint` 和工具自身测试。重复 ID、未知来源、到期行无绑定、条件行无触发决定均失败；未来 planned 行允许存在，输出不计通过。 |
| 2 · 现在 | Codex 实现发现与执行比对、单行查询、文本/JSON 结果。先绑 model 向量、CRDT 差分、P5-4 store 重发、设备密钥发布各一例，直接复用既有名字。 | `python3 tools/acceptance.py run --lane pr` 及单 ID 运行。在一次性测试夹具里删除、改名、加 `#[ignore]`、用 feature 编译掉、同名换 binary、增加孤儿测试；删掉 JUnit 的一条成功项、传旧报告、返回空集合，即使 runner 退出 0 也必须红。 |
| 3 · 现在，须 CI 批准 | CI 接入前两件，采样开销；落实义务到行的反查。增加一个公开方法或非命令门而漏写行时需失败。同步治理文字。 | 原三门、`lint`、`run --lane pr`。删除“行及其测试”但保留规范条款，应报未覆盖键；把已到期行改回 planned 也应失败。保留负对照输出。 |
| 4 · 随 P5-5/6/7 | **P5-5** 合入实际 `views_*` 名称后绑定视图/分页/事件行。**P5-6** 绑定授权、A1/A2、undo、独立命令 oracle。**P5-7** 绑定 A3 和外部测量，冻结 diff 常量依原签字流程。Codex 可实现测试和绑定，独立 oracle 仍按原分工。 | `cargo test --locked -p deve-core --features testkit -- --include-ignored` 及 release 同命令，另执行 P5 已签完整命令。去掉 branch filter 应把 `abM` 污染为 `zabM`；过早发事件、warm 强制走 cold、错源 SHA 或以诊断报告冒充正式报告均应被抓住。[P5 分件与边界](../../../docs/work/2-p5.md:55) · [原验收命令](../../../docs/work/2-p5.md:358) |
| 5 · P6 | Codex 写共享进程 harness、真实 socket、三处崩溃、两个实例、背压、恢复和 C30 场景。按 Q8 决议接入最小真实 CLI。 | 拟议 `run --id ipc_resend`，再跑 P6 的全部 Linux/macOS 行。负对照包括提交前发回执、从“收到”而非“已应用”游标恢复、第二个 CLI 启第二个 host。必须从客户端与重开后的状态观察到差异。 |
| 6 · P7 | 完成头到尾的 CLI 可用流程、H/E 的 A4、L 的本地失败、两类草稿、A2 竞态、checkout、journal 和首次 genesis 拒绝后的恢复。每个 ingress 有真实调用记录。 | `run --id cli_draft_recovery`、A4 行及 `run --lane pr`。交换一端 code/subcode、让 CLI 发错 typed method、丢草稿、按复用路径重新选目标、让 checkout 写回源账本，各自应使对应行失败。[P7 的原始断言](../../../docs/work/2.md:554) |
| 7 · P8 及以后 | P8 收各工作项证据、完成旧 case 三向映射、构建检查、`docs/design/core.md` 和跨模型证据审查。后续阶段按同一办法添加 MCP、WSS、设备和性能执行入口。 | 拟议 `python3 tools/acceptance.py close --item P8`，另跑启用 store 的 workspace、独立轻客户端依赖树、`cargo build --locked -p deve-model --target wasm32-unknown-unknown`。漏 macOS 回执、只给源码链接、遗失 STORE-005 子义务、误删后移项、轻客户端带入 redb 均不能关闭。 |

**现在能并行的是第 1–3 件。** 它们无需改 `crates/deve-core`、`crates/deve-ledger`、workspace `Cargo.toml` 或 `Cargo.lock`。矩阵里可以先引用旧测试。P5-5 的真实名字与结果等其合入后由同一集成人填写，避免两个工作树同时修改根清单或虚填测试名。

**取舍与风险。** 不安排一次性重命名现有测试、改写全部 work item 或搬迁全部旧行。每一件都用故意失败的夹具证明检查有效；正式产品 mutant 的独立审查和来源恢复沿用项目已有实践。[P2c 负对照与恢复记录](../../../docs/research/2026-12-07-p2c0-evidence/README.md:3)

**Verified / inferred** — P5-4 已合并、P5-5 是下一件；当前并行工作的具体触点采用题给范围。上表前 3 件是独立设计，尚未实施。  
**Needs the owner: yes —** 请授权首批范围和 CI 接入。D56 已授权的 P5/P6 依原顺序，P7/P8 仍遵守后续批次授权。

## Q9　需要提前处理的缺口

| 优先级 | 缺口及建议 |
|---|---|
| 高 | **P6 要真实 CLI，完整 journal 又归 P7。** P6 要求丢回复后改路径/输入，重启真实 CLI 取回原回执；P5 的交接明确把 CLI、journal 与草稿交给 P7。建议批准将实际生产 CLI 的最小提交、持久 journal、自动拉起及 resend 切片提前到 P6，P7 扩全命令。另一可行选择是正式把联合门的关闭日期写到 P7；不能用测试客户端给“真实 CLI”记通过。[P6 条款](../../../docs/work/2.md:522) · [P5 交接](../../../docs/work/2-p5.md:450) |
| 高 | **默认绿灯可能只执行了子集。** `command` 整个 target 受 `store` 和 `testkit` 控制，A3 的 100k 用例显式 `#[ignore]`。P2d 某次 workspace 记录是 821 passed、13 ignored。快速必需测试应拒绝 `ignore`；已有长测保留单独的规定运行，要求记录具体测试实际执行。当前 CI 也是单 Ubuntu，不能独自满足 P6 两平台。[command 配置](../../../crates/deve-ledger/tests/command/main.rs:1) · [100k 用例](../../../crates/deve-ledger/tests/hot/a3.rs:41) · [历史运行](../../../docs/work/2-p2d.md:532) |
| 高 | **负对照和审查也有范围。** P5-4 记录的 29 条命令、合并后三门、14 个负对照并非全在同一 SHA；其中一个 mutant 存活，被判为等价，审查者没有重跑负对照。P5 还明确留下 descriptor-relative open 的归属、自洽但错误的 membership index 等问题。矩阵应保留这些限定，给未归属项指定负责人或提交所有者决定。[P5-4 实施记录](../../../docs/work/2-p5.md:495) · [明确未覆盖项](../../../docs/work/2-p5.md:450) |
| 中 | **历史叙述有先后效力。** `2-p5.md` 同时保留“batch 3 尚未授权”的早期说明和 D56 签字；`2.md` 的旧说明写 `similar`，D56 已选有预算的 Myers。架构仍将 L1 标为提议，D43 已接受类型目录、手写适配器。绑定应指向最新签字条款和 errata。Phase 0 的文档链接检查可登记独立欠项。[P5 状态与决定](../../../docs/work/2-p5.md:3) · [旧 diff 说明](../../../docs/work/2.md:373) · [D43](../../../docs/research/2026-11-18-decision-log.md:179) |
| 中 | **真实外网、真实 IME 和设备密钥需要目标环境。** 可以自动安装、驱动、收集可见状态与回执；若某个输入法动作仍需所有者在真机操作，就标“有人参与”，留下尚未自动化的步骤。另把可全自动的协议回放列成自己的行。模拟输入或截图不能关闭真实拼音、签名验证或事件到上屏的门。[输入探针](../../../docs/roadmap.md:112) · [真机与最低配置](../../../docs/work/remote-mode-gates.md:126) |

**取舍与风险。** 不因建设矩阵重开 Op v1、引入遥测或设定新产品阈值。最直接的风险是团队为了让报表变绿，把一个应由真实客户端关闭的行，悄悄降格为库测试；因此 `surface`、`due`、环境和弱化既有行的变更都应是审查重点。

**Verified / inferred** — 上述交接张力、条件编译、运行数量和保留项均可定位；提前交付最小 CLI 是建议。  
**Needs the owner: yes —** 请决定 P6/P7 联合门的归属，以及硬件证据的提供方式。已有决定仅需修正文档时无需重新表决产品方向。

## Q8　所有者决策，按顺序

**建议先批 1–3，让 Codex 在独立范围内做出第一批可验证结果；第 4 项在 P6 开工前定。** 把后续产品未决项一并设为当前前置，会阻塞已经可以验收的库行为。把它们默认视为通过，又会改变已签的阶段边界。

**Verified / inferred** — 项目已要求不变量、一等概念、Op 格式、crate 方向和特定旧文档删除由所有者批准。下列措辞是供签字的提案。[所有者批准清单](../../../AGENTS.md:27)  
**Needs the owner: yes —** 以下为本研究建议的决策原文。

1. **批准矩阵的范围与唯一来源。** “同意以 `docs/acceptance/flows.toml` 维护流程与验证的唯一绑定。一行对应一个入口上的可观察承诺。实际通过由执行证据产生。未来、条件及未验证项保留其真实状态。矩阵属于工程治理。”
2. **批准首批工具与治理变更。** “同意采用小型 Python 3.11 标准库 xtask 和固定版本的预编译 cargo-nextest，作为开发/CI 工具。保留现有 fmt、clippy、workspace test，增加快速矩阵检查与实测成本记录。同意按 Q5 更新 `AGENTS.md`、路线图和文档轨道。本批不需要新增 Rust workspace crate 或产品依赖。”
3. **批准独立实施边界。** “授权 Codex 分件实施 Q7 第 1–3 件，先绑定已合并库测试并验证漏跑、孤儿、忽略和空报告等负对照。避开 P5-5 的 core、ledger、根 manifest 与 lockfile。P5-5 之后的行随各工作项实际合入再关闭，沿用既有独立审查与合并授权。”
4. **在 P6 前决定真实 CLI 联合门。** “同意把生产 CLI 的最小提交、持久 journal、自动拉起与 resend 切片提前至 P6，以履行 P6 的真实恢复门；P7 完成完整 CLI 和 journal 合同。若选择后移，明确改为 P7 关闭并保留该项待验。P6 的 Linux CI 与 macOS 本地证据均须绑定同一候选。”
5. **批准外部证据与旧行处置。** “D40、真实服务器、桌面输入法及 Android 真机按所属工作项登记。规定环境缺失就报告阻塞；诊断运行、人工参与和历史回执各如实标记。P8 对每个旧 case 逐项给出替代测试、后继阶段或已批准退役。任何数值硬门的增改另行批准。”
6. **把后续产品决定留在相应阶段。** “Phase 4 决定 L2 及 adoption 规则版本；Phase 5 决定是否对外提供只读 Web；Phase 7 前决定 O2/O8；ADR 0023 的 crate、构建依赖及本地化门随该 ADR 单独审批。iOS 沿用 D14。新一等概念、产品不变量、新 crate/依赖、格式或依赖方向变化，按项目原规则提交决定。”