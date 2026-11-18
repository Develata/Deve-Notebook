# Deve-Notebook 重建路线图

- 状态：草案，待所有者审阅（2026-11-19）；本文件随进展持续更新
- 架构：[architecture.md](architecture.md)；决定：ADR 0016–0020；依据标记同架构文档（【定】【议】【开】）

## 原则

- 每个阶段结束时都有能运行、能测试的东西；风险最高的部分最先做。
- 门槛都是可执行的命令或测试，不是文字检查。
- 每个阶段都有**文档轨道**：列出本阶段重写哪些旧文档、退役哪些。旧章节在替代文档落地的同一批提交里删除或标注退役。【定 D17】
- 一次只推进一小块，按 work item 走（见"迭代流程"）。【定 D16】

## 各阶段

### Phase 0 — 地基

- 所有者审阅本路线图、架构文档和 ADR 0016–0020。
- 决定旧代码的去留和时机（见文末决定 1）。建议做法：把旧实现保存在 `legacy/v0` 分支；在 `main` 上分批删除旧 crate、app、scripts、`tools/baseline`、旧 CI，删除前取得明确授权。
- 治理换成轻量版：根 `AGENTS.md`、`CLAUDE.md` 改为指向新文档的短文件，删除分目录的旧 AGENTS 层级；新 CI 只跑 fmt、clippy、test 和新文档的链接检查。【议 L6】
- 旧 baseline 中钉住文档文本的规则随旧 CI 一起退役，此后才能原地改写旧章节；ADR 0004、0006 的状态行也在此时改为 Superseded。
- 新建空 workspace 骨架（§4 的 crate，先只有 `deve-model`、`deve-crdt`）。
- **文档轨道**：`00_engineering_constitution`、`02_positioning`、`17_tech_stack`、`deve-note plan.md` 由 `architecture.md` 和 ADR 取代；`docs/plan/AGENTS.md` 等分目录说明随治理更换；`docs/overview/`（生成物）、`docs/registry/`、`docs/tasks/`、`coverage-matrix.md`、`acceptance-matrix.md` 退役；`docs/report/` 作为历史证据保留或移入 git 历史（见决定 2）。
- **可用**：`main` 上暂无可用应用；旧应用只在 `legacy/v0` 分支。
- **出口**：新骨架在 CI 通过；旧实现可从分支取回。

### Phase 1 — 算法内核与关键 spike（无 IO）

- `deve-model`、`deve-crdt`：FugueMax 参考解释器、Eg-walker 式回放、move-op 目录树。
- 测试：小历史的全部交付顺序枚举、反例集（Fugue 论文表 1、图 6–8、附录 A，反向插行，两 agent 同位整段写入，emoji 与组合字符）、与 Loro 差分对拍。
- Spike（来自 CRDT 报告 §8），**全部通过才能进入 Phase 2**：
  - spike 1 排序与意图：参考解释器与回放逐字符一致；
  - spike 2 多写者内存：4 人 + 8 agent 持续并发，768 MB 限制下整服务峰值与按键物化 p95；
  - spike 3 压缩等价：压缩前后对后续操作的观测一致（报告 §4.4 第 7 步）。
- **出口门槛**：spike 1–3 通过后**冻结 Op 格式 v1**（格式带规则版本号）。
- 并行可选：Lean 规格与 Sal 精化尝试（spike 7）。
- **文档轨道**：`01_terminology` → `architecture.md` §3 概念表；`05_diff_logic`、`03_storage/` 中与操作模型相关的部分 → 新 `docs/design/crdt.md`（若决定 2 保留 design 层）。
- **可用**：无应用；算法库与测试。

### Phase 2 — 账本与单机仓库引擎

- `deve-ledger`：Op 编码、签名、哈希、校验、redb 热层、去重。
- `deve-core`：物化、锚点、分支、基本撤销、Actor 与能力、命令目录 v1、事件。
- CLI：`init`、文档创建/编辑/查看、历史、锚点、检出。
- 验收：A1 中"重发只落一次""基线过期保住草稿""重命名同一文档"；A2；A3（追加耗时不随历史增长的性能测试）；A4。
- **文档轨道**：`04_repository`、`03_storage/` 其余部分、`20_operations_catalog`（并入命令目录）、`22_reliability_observability` 中账本部分。
- **可用**：无界面的单机笔记本，通过 CLI 使用。

### Phase 3 — Markdown 投影与外部编辑

- 后台投影任务；watcher；基线锚定 diff 摄取（spike 6，覆盖 vim `backupcopy` 两种设置与 VS Code）。
- 验收：A1 中"陌生内容可找回""投影失败后已确认编辑可恢复"；交错的外部保存与 CLI 编辑不丢内容，作者正确。
- **文档轨道**：`03_storage/` 的 watcher 部分、`06_backup` 中投影部分。
- **可用**：CLI + 用任意编辑器直接改 Markdown 文件，历史与作者都在账本里。

### Phase 4 — Agent 接口与审阅

- MCP server（stdio）、CLI 补全、skill 文档；agent 密钥与能力令牌；提案分支、审阅、部分采纳与 adoption receipt（spike 4）；跨设备的按作者撤销。
- **文档轨道**：`16_ai_agent`、`12_source_control_ui` 中的审阅语义、`14_commands`（命令部分）；新增 agent skill 文档。
- **可用**：第一个日常可用的里程碑——Claude Code / Codex 通过 MCP 在提案分支上写，人用 CLI 审阅合并，同时可用任意编辑器改文件。

### Phase 5 — 服务器、同步与部署

- `deve serve`：客户端 API（WS/HTTP）、MCP over HTTP、同步端点；peer 协议（heads + Bloom、分页续传，A5）；认证；坏数据一致性（spike 5）；服务器作为归档 peer；Docker Compose。
- 浏览器第一次触达服务器部署：服务器渲染的**只读 Web 视图**（Markdown → HTML，公式用 RaTeX SVG）。【议，见决定 3】
- 5b：epoch 封口、热层压缩、离线归队（ADR 0019）。
- 验收：A1"备份空目录恢复"；A6 在 768 MB 下实测；服务器 + 两台 peer 收敛；纯局域网静态 peer 列表可用。
- **文档轨道**：`07_network`、`08_auth`、`23_threat_model`、`06_backup` 其余部分、`18_release` 中服务器与 Docker 部分、`21_perf_budget`、`docs/dev-runbook.md`；`09_web_thin_client_ledger` 退役。
- **可用**：服务器部署 + 多设备同步 + 浏览器只读访问 + agent。

### Phase 6 — 编辑器内核与桌面客户端（自绘）

- 6a `deve-editor` + `deve-render`：文本视图、选区、组字协议、撤销接线、Markdown 与 RaTeX 渲染。先用 UI spike 的工具实测 StickyMD 作为基线（它的输入法与延迟都还没测过）。
- 门槛（继承 UI spike）：真实拼音组字通过；10 万字文档打字与滚动 p99 ≤ 16.7 ms。
- 6b 桌面壳：macOS → Windows（注意 TSF 缺口）→ Linux（先 Wayland，X11 XIM 较脆弱）；目录树、审阅界面。
- **文档轨道**：`10_rendering`、`11_ui_design/`（桌面部分）、`13_i18n`、`15_settings`、`14_commands` 的界面部分。
- **可用**：macOS 上可日常使用的桌面应用，连接本地 core 并与服务器同步。

### Phase 7 — 浏览器编辑

- 先做浏览器组字桥 spike（隐藏 textarea 的 composition 事件接入组字协议），再决定 O2。
- **文档轨道**：`11_ui_design/` 中 Web 部分。
- **可用**：外网浏览器可编辑。

### Phase 8 — Android

- 真机 spike：记录 Gboard 拼音（26 键、9 键）与搜狗的 `InputConnection` 调用序列；验证 ART 接受全 native 方法的 dex。
- dex 输入法桥、纯 Rust APK 打包、Android 壳。
- **文档轨道**：`11_ui_design/03_mobile`、`18_release` 中 Android 部分。
- **可用**：Android 原生客户端。

### Phase 9 — 扩展

- AI chat 插件（进程外，自配模型 API）；Git 桥（导入、导出、镜像）；搜索索引；局域网发现（mDNS）；Windows TSF。
- **文档轨道**：`19_plugins`、`docs/plan/plugins/`、`ai-chat-streaming.md`，以及 `04_repository`、`06_backup` 中 Git 部分。

### 可随时并行的轨道

- Lean 形式化：规格、Sal 精化（spike 7）、压缩等价与撤销语义。
- Android 输入法真机 spike（不依赖其他阶段）。
- 与 StickyMD 共享渲染层的决定（O6）。

## 迭代流程（agent 自迭代）

- **Work item**：目标、所属阶段、验收命令、改动边界、需要更新的文档。
- **每个 item 的门槛**：`cargo fmt --check`、`cargo clippy -- -D warnings`、相关测试；`deve-crdt`、`deve-ledger`、同步与历史相关改动另需性质测试或差分测试，并经 `codex-reviewer` 跨模型审查。
- **需要所有者批准的改动**：新增概念、改变 Op 格式、改变 crate 依赖方向、新增不变量——写 ADR。
- **棘轮**：概念表只能经 ADR 增长；每个 crate 的依赖数记录在案，只能有理由地增加；Op 格式带版本号。
- **文档**：架构文档保持短；设计细节写在对应模块旁或 `docs/design/`（若保留该层）；阶段结束时更新本路线图。

## 需要所有者决定的事项（按影响排序）

1. **旧代码的去留和时机**：建议 Phase 0 即把旧实现保存在 `legacy/v0` 分支并从 `main` 删除，代价是 Phase 2 之前 `main` 上没有可用应用；替代做法是新旧并存到 Phase 5，代价是旧 CI 与旧门禁持续拖累。
2. **长期保留哪些文档层**：建议保留 `architecture.md`、`roadmap.md`、`adr/`、`research/`，旧 `plan/` 按模块重写为短的 `docs/design/*.md`；`features/` 与 `acceptance-cases/` 由可执行测试和一份简短用户指南取代。
3. **浏览器客户端形态（O2）与早期只读 Web 视图**：建议 Phase 5 先给只读视图，Phase 7 在组字桥 spike 后再定编辑器形态。
4. **与 StickyMD 共享渲染层（O6）**：抽成独立仓库共享，或复制后各自演化。
5. **L1–L6 的确认**：命令目录生成各接口、agent 默认进提案、进程外插件、新 core 并行替换、平台无关视图模型、轻量治理。
