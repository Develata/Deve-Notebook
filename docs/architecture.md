# Deve-Notebook 目标架构

- 状态：草案，待所有者审阅（2026-11-19）
- 范围：正在建设的新系统。`docs/plan/`、`docs/features/`、`docs/acceptance-cases/`、`docs/registry/`、`docs/overview/` 仍描述旧实现，按 [roadmap](roadmap.md) 的文档轨道逐章重写或退役。
- 依据标记：**【定】** 已由所有者决定（ADR 0016–0020，决策编号见 [决策日志](research/2026-11-18-decision-log.md)）；**【议】** 提议、未确认；**【开】** 未决问题，见 §10。

## 1. 产品

自托管的协作 Markdown 笔记本。多个人和多个 AI agent 可以几乎同时编辑同一批文档；完整历史保留；设备之间点对点同步，部署以服务器优先。【定 D1–D5】

- 平台：Windows、macOS、Linux、Android 原生客户端；服务器部署后可从外网浏览器访问；Docker Compose 部署。不做 iOS。【定 D14】
- 暂不做：托管多租户 SaaS、插件市场、默认全文索引、Markdown 源码之外的富文本模型。【议】

## 2. 不变量

新增或修改不变量须写 ADR。

1. **账本是唯一权威。** 签名、哈希串链、带因果父的操作 DAG；正文、目录树、Markdown 文件、索引都是派生物，可随时重建。【定 D2，ADR 0017】
2. **同步层自动且确定地合并，冲突在审阅层处理。** 同步不弹冲突框；语义冲突由审阅、rebase 或重做解决。【定 D3】
3. **每个操作都有已认证的作者。** 作者是人、具名 agent、外部编辑器、插件或 peer 之一；没有匿名写入。【定 D4】
4. **身份靠 ID，路径只是派生视图。** `RepoId`、`DocId`/`NodeId`、`ActorId`、`OpId`；身份解析失败即失败，不回退到按路径查找。【定，延续 ADR 0005】
5. **协议对等。** 服务器是多几项职责的常在线 peer。【定 D5】
6. **历史压缩只发生在所有者封口的、因果稳定的 epoch 上**；签名原件留在冷归档。【定 D6、D15，ADR 0019】
7. **一份命令目录。** 客户端 UI、CLI、MCP、插件和同步都是它的适配层，适配层不含业务判断。【议 L1】
8. **逻辑与平台无关，平台壳只做适配。** core 作为库在每台设备上进程内运行，本地使用不需要进程边界。【议 L4、L5】

## 3. 概念表

这是系统的全部一等概念。新增概念须写 ADR；旧实现中不在此表的概念（如 pending overlay、`pending_fs_ops`、commit anchor 与 staging 的组合、shadow repo、Remote Import session）不再存在。

| 概念 | 含义 |
|---|---|
| Repo | 一组文档和目录的账本；`RepoId` 不可变 |
| Actor | 写入者身份：公钥、类型（人/agent/外部编辑器/插件/peer）、能力 |
| Capability | Actor 被授予的操作范围，由所有者签发 |
| Op | 账本里的一条签名操作：作者、父、载荷、能力引用、组/意图 id；`OpId = H(op)` |
| Frontier | 一组 OpId，表示一个版本；读返回它，写声明它作为基线 |
| Branch | 一条命名的操作线；主线与提案都是分支 |
| Anchor | 命名检查点（一个 Frontier 加消息与作者）；压缩边界 |
| Proposal | 等待审阅的分支，带审阅状态 |
| Adoption receipt | 部分采纳的记录，用于后续合并去重 |
| Epoch | 所有者签发的压缩封口 |
| Archive | 保存全部签名原件的冷存储 |
| Projection | 某个 Repo 的 Markdown 工作目录，派生自账本 |
| Command / Event | 命令目录中的一条命令及其结果；可订阅的变更事件 |

## 4. 分层与 crate

依赖只能自下而上。【议，crate 划分可随实现调整，但依赖方向是硬约束】

```text
apps/deve            CLI + serve（客户端 API、MCP、同步端点、Web 资源）
apps/deve-desktop    自绘桌面壳（Windows / macOS / Linux）
apps/deve-android    Android 壳（dex 输入法桥 + 纯 Rust 打包）
web client           形态未定【开 O2】
plugins/*            进程外插件，作为 Actor 走客户端协议
        │
deve-sync            peer 协议：握手认证、heads + Bloom 对账、分页续传、传输
deve-core            仓库引擎：物化、分支/锚点/提案/审阅/撤销、epoch 与压缩、
                     能力检查、命令目录执行、事件；Markdown 投影与外部编辑摄取
deve-ledger          Op 编码、哈希、签名、校验；DAG 查询；redb 热层；归档段
deve-crdt            纯算法：Eg-walker 回放 + FugueMax 排序；move-op 目录树
deve-model           ID、Op、Frontier、命令与事件类型；无 IO，可编译到 wasm
──────────────
deve-editor          平台无关的编辑器模型：文本视图、选区、组字状态机、撤销接线、排版接口
deve-render          Markdown（comrak）+ 数学（RaTeX）→ 显示列表；cosmic-text 排版，tiny-skia 光栅
```

- `deve-crdt` 是形式化目标：参考解释器与优化实现并存，优化实现必须与参考解释器差分一致。【定 ADR 0017】
- `deve-editor`、`deve-render` 只依赖 `deve-model` 和 core 暴露的 API；是否与 StickyMD 共享这两层【开 O6】。
- 依赖沿用已有选择：`redb`、`ed25519-dalek`、`sha2`、`ropey`、`similar`。每个新依赖都要说明内存代价（768 MB 目标）。

## 5. 数据流

**写入**：命令 → 能力检查 → 以声明的基线 Frontier 构造 Op → 签名 → 校验（只依据其因果过去）→ 在一个 redb 事务里写入 Op、派生状态和去重键 → 确认 → 发出事件。投影任务随后在后台把 Markdown 写到磁盘；同步把 Op 推给其他 peer。投影失败不影响已确认的写入。

**外部编辑**：watcher 发现文件变化 → 读文件 → 相对最近一次写盘的文本 B 与其 Frontier F_B 做 diff（行级 Histogram，小块内细化）→ 生成作者为外部编辑器、父为 F_B 的 Op → 走同一写入路径；与他人并发编辑重叠的区域打审阅标记，diff 有歧义时改为进审阅分支。【定 D15 6.6】

**Agent**：MCP 或 CLI → 命令。读返回 Frontier 作为版本令牌，写携带基线 Frontier；agent 写入默认进提案分支 → 人审阅（可部分采纳，生成 adoption receipt）→ 合并。【定 D4；默认进提案为【议 L2】】

**同步**：peer 交换 heads 与 Bloom 摘要 → 分页拉取缺失 Op → 校验后入账。服务器默认是归档 peer。

**压缩**：所有者签发 epoch 清单 → 热层把旧锚点之间的操作并为净变化，保留存活字符的来源区间 → 先写新快照并重载校验，再原子切换；原件留在归档。离线 peer 回来时，归档可达则精确归队，否则生成快照重建提案走审阅。【定 ADR 0019】

## 6. Agent 与扩展接口

- 命令目录是唯一来源：CLI（JSON 输出）、MCP 工具与资源、客户端协议都由它生成或直接映射；agent 用的 skill 文档部分由它生成，另附工作流说明。【定 D11；生成方式为【议 L1】】
- MCP：本地 `deve mcp` 走 stdio；`deve serve` 时同时提供 HTTP 端点。
- Agent 身份：每个 agent 一把密钥和一份能力令牌，由所有者签发。
- AI chat 是进程外插件：自己配置模型 API，以 Actor 身份通过协议读写，和外部 Claude Code / Codex 走同一条路。【定 D9；进程外形态为【议 L3】】
- 进程内插件（钩子、转换）暂不提供，等出现真实需求再定。【开 O4】

## 7. 平台与部署

- **服务器**：`deve serve` 单二进制；Docker Compose 一个服务加一个数据卷（账本、归档、投影目录）。TLS 交给反向代理。768 MB 预算由 spike 2 实测确认后才冻结格式。【定 D14】
- **桌面**：自绘壳。输入法经 winit `Ime` 进入 `deve-editor` 的组字协议；已知缺口：Windows 只有 IMM32（无 TSF），X11 只有 XIM。【定 ADR 0020】
- **Android**：NativeActivity + 约 2.6 KB 的 dex 输入法桥（Rust 构建步骤生成，`InMemoryDexClassLoader` 加载）；尽量不用 Gradle 打包。真机行为未验证。【定方向 D16；可行性未验证】
- **浏览器**：服务器部署须能从外网浏览器访问。客户端形态【开 O2】；见 roadmap Phase 5 与 Phase 7。
- **组字协议**：`deve-editor` 定义一套与平台无关的组字语义（组字区间、提交、设置选区，语义上接近 Android `InputConnection`），各平台只写桥接。【议】

## 8. 验收不变量

来自旧实现审计，作为新 core 的可执行测试。各条所属阶段见 roadmap。

- **A1**：重发的请求只落账一次；基线过期的编辑保住用户草稿；重命名后仍是同一文档；磁盘上的陌生内容总能找回；投影失败后已确认的编辑可恢复；备份能在空目录恢复。
- **A2**：目录类破坏性命令把解析得到的 `NodeId` 带进事务，不在事务内按路径重新解析。
- **A3**：追加操作不随文档历史长度重新校验全部历史；投影是持久的后台任务，不占仓库写锁。
- **A4**：跨边界的错误都有类型，不靠错误文案判断。
- **A5**：peer 追赶分页、可续传，没有总量上限。
- **A6**：在 768 MB 条件下实测 P50/P99 延迟和峰值内存后再调优。
- **编辑器门槛**（来自 UI spike）：真实拼音组字通过；10 万字文档上打字和滚动的事件到上屏 p99 ≤ 16.7 ms。

## 9. 从旧实现保留的东西

- 思路：redb、UUID 优先、身份解析失败即失败、幂等请求 ID、"账本提交成功后即使写回失败也确认"。
- 经验：watcher 对 vim / VS Code 等保存方式的处理、鉴权、i18n 文案。旧代码保存在旧分支上，按需查阅，不直接搬运。

## 10. 未决问题

| 编号 | 问题 | 当前倾向 |
|---|---|---|
| O2 | 浏览器客户端：自绘 UI 编译到 wasm + canvas，还是 DOM 渲染同一视图模型 | 倾向同一套自绘 UI（一份 UI 代码），前提是浏览器组字桥 spike 通过；否则 DOM |
| O4 | 进程内插件运行时 | 暂不做 |
| O5 | Markdown 解析器 | comrak（与 StickyMD 一致） |
| O6 | 与 StickyMD 共享 render / text 层 | 待定：抽成独立仓库共享，或复制后各自演化；StickyMD 正由另一会话开发中 |
| L1–L6 | 见决策日志"Leaning" | 待所有者确认 |
