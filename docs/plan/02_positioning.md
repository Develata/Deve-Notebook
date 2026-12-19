# 02_positioning.md - 项目定位与设计篇 (Project Positioning)

## Metadata

- `Layer`: `Foundation`
- `Status`: `Current MUST`
- `Version`: `0.0.3`
- `Last Review`: `2026-12-19`
- `Counterpart Feature`: `docs/features/02_positioning.md`
- `Counterpart Acceptance`: `docs/acceptance-cases/02_positioning.md`
- `Primary Code Areas`: `apps/cli/src/commands/`, `crates/core/src/ledger/manager/`

## 1. Meta (版本与状态)

**版本**: 0.0.3
**核心理念**: 账本为真源 + **三位一体隔离 (Trinity Isolation)** + **Git-Flow 数据主权** + 工业级内核。

## 2. Positioning (项目定位)

**项目定位**: 个人部署在服务器上，仅供自己使用的开源个人 Wiki Markdown 笔记项目（支持 LaTeX 数学公式）。

## 3. Core Boundaries (核心边界) {#core-boundaries}

以下边界用于防止核心膨胀；与任何其它章节冲突时，以本节为准。

### Phase 0: 核心验证原型 (Headless Core Verification) - [必选项]

在构建任何 UI 之前，**必须**先行构建并通过验证的纯命令行原型（Headless CLI）。

*   **目标**：验证 `Reconciliation`（和解）的鲁棒性，确保 Ledger 与大量不可靠外部写入并存时数据不丢失。
*   **功能清单**：
    1.  `init`: 初始化 Ledger、本地 repo 与 repo-scoped Projection Locator。
    2.  `watch`: 启动文件监听，能够正确处理 `vim`/`vscode`/`nano` 的保存行为（含重命名/原子写入）。
    3.  `append`: 通过 API 追加 `LedgerEntry / Ledger Facts`，验证 repo Projection Workspace 能否正确更新。
*   **验收标准**：
    *   **受控和解闭环**：`VS Code 修改 -> Watcher -> pending_fs_ops -> Stage / Commit -> Ledger -> Projection Workspace 更新` 必须稳定，无死循环。
    *   **重命名测试**：在此阶段必须解决“文件重命名被识别为删除+新建”导致的 DocId 丢失问题（实现 Inode/FileID 追踪）。

### Core MUST（核心必须）

*   **Minimal Loop (最小闭环)**: 仅提供以下核心模块，其他均为 Extension：
    *   **Authentication**: 登录与身份验证接口。
    *   **Workbench**: 标准布局容器 (Activity Bar + Side Bar + Editor + Panel)。
    *   **Command Palette**: 全局指令系统。
    *   **Editor**: Markdown 编辑器（集成 TeX 公式渲染）。
*   **Ledger Consistency (账本一致性)**: 核心 **MUST** 维护 Ledger 与 repo-scoped Projection Workspace 的一致性，覆盖写入 (Write)、同步 (Sync)、和解 (Reconciliation)、冲突处理 (Conflict Resolution) 及可恢复性。
*   **Frontend Thin Shell / Infra-Owned Decision (前端薄壳层 / 基础设施裁决)**: Web / Desktop / Mobile 前端 **MUST** 只负责显示 UI、收集用户 intent、维护局部交互状态并调用 backend/core infra 暴露的 typed API。
    *   计算、状态迁移、ledger / Source Control / External Changes / diff / commit-anchor / scope / write-readiness 裁决 **MUST** 归属 backend/core infra 或拥有该 authority 的 runtime。
    *   UI、JS、adapter、hook 与 command palette entry **MUST NOT** 为了交互便利而自行判断业务事实是否已写入、已提交、已确认或可写。
    *   DOM、CodeMirror、KaTeX、Mermaid、browser storage、clipboard、drag/drop 与 native WebView bridge 只能作为 Object Plane adapter；它们 **MUST NOT** 成为业务真值源、authority mutation 入口、pending overlay 确认者或 projection repair 执行者。
    *   连续审查 / 排查 / 修复工作流中发现的 UI 便利性问题 **MUST** 通过 typed intent 与 backend/core infra 能力修复；不得把计算、状态迁移或 authority 裁决下沉到前端以缩短实现路径。
*   **Extensibility Host**: 提供稳定的 Host Functions、Event Bus、Job Queue 与 Capability 校验机制。
*   **Linux Path Normalization (Linux 路径标准化)**:
    *   **Input Handling**: 非 Linux 平台接收到的任何路径输入 **MUST** 在第一时间转换为 Linux 风格路径（Forward Slash `/`）。
    *   **Execution**: 内部逻辑与命令执行 **MUST** 仅针对 Linux 路径格式编写。
    *   **Adapter**: 仅在最终调用 OS API 时，通过 Adapter 还原为平台原生格式。
*   **Code Modularity & Documentation (模块化与文档铁律)**：代码文件 **MUST** 按职责/API/基础设施边界保持内聚；核心模块 **SHOULD** 用中文文档注释说明架构职责与能力层；实现 plan 条款的 Rust 模块 **MUST** 遵守 `docs/plan/AGENTS.md` 的 `plan_ref` 规则。
*   **Continuous Main-Branch Work Governance (main 分支连续工作治理)**：在未发布首个正式版本前，日常工作 **MUST** 在当前 plan 合同约束下逐模块、逐功能审查、排查、修复，并完成计划内但尚未落地的局部项。
    *   小型、局部、合同内 bug **MAY** 直接修复；大型 bug、架构决策、重大行为变化、authority / ledger / protocol / Source Control / module boundary / data migration 变化 **MUST** 先停止实现，提交 USER 决策。
    *   尚无正式版本发布时，核心实现 **MAY** 不保留旧 released version 兼容层；但 **MUST NOT** 因此跳过数据安全、authority 边界、迁移/回退分析或验证。
    *   每次实现型 work item **MUST** 经过 quick gate、review、主 agent 修复、final baseline/contract checks、Chrome MCP 或明确的不适用说明，然后才能进入 commit。
*   **Cohesion / Coupling Fuse (内聚耦合熔断)**：实现 **MUST** 优先按职责、API、infra boundary 与 authority ownership 组织代码；不得为了局部 UI、测试或短期交付便利引入跨层直连、重复真值源、隐式全局状态或高耦合聚合文件。
*   **UUID-First Retrieval (UUID 优先核心约束)**:
    *   **Rule**: 后端对于任意 File/Folder/Repo 的操作，**MUST** 仅通过 UUID 完成，严禁直接使用 File Path 作为主键。
    *   **Resolution Flow**: 前端传递 `Name` -> 后端查询映射表 (`Name` -> `UUID`) -> 执行业务逻辑。
    *   **Rationale**: 确保路径变更（重命名/移动）不破坏引用一致性。
*   **Data Sovereignty (数据主权)**:
    *   **Repo Instance = File**: 明确 Repo Instance 为 `.redb` 文件。
    *   **Branch = Folder (Identity)**: 明确 Branch 为承载 Repo Instances 的文件夹 (Peer Identity)。
    *   **Constraint**: 系统 **MUST NOT** 混用 Branch 与 Repo 概念。

### Core MUST NOT（核心禁止）

*   **No Heavyweight Defaults (无默认重能力)**: 核心 **MUST NOT** 内置以下能力作为必选路径：AI 推理、Full-Text Search (全文索引)、Code Execution (代码块执行)、Batch Pipeline (批量管线)、Image Processing (图像处理)、Advanced Layout (复杂排版)。
*   **Non-Blocking Interaction (非阻塞交互)**: 核心 UI 线程 **MUST** 保持轻量。耗时操作 (Heavy Tasks) **MUST** 提交至 Job Queue，并支持 Cancel/Degrade (取消/降级)。
*   **No Proprietary Format (无私有格式)**: Projection 层（用户对于 Projection Workspace 的可见视图）**MUST NOT** 引入破坏标准 Markdown 语义的私有语法。
*   **Ignored Files Strategy (忽略策略)**：核心在外部文件摄入边界 **MUST** 先应用 `.deveignore` 与内置忽略规则；被忽略路径 **MUST NOT** 经 watcher、目录重扫或启动扫描进入 Ledger、tree projection 或 `pending_fs_ops`。受控应用内创建属于显式 authority 写入，**MUST NOT** 被 `.deveignore` 隐式拦截。

### Long-term Optional Host Composition（长期可选宿主装配）

发起人于 2026-12-19 确认可嵌入的完整 Notebook 为长期方向：独立产品定位、Ledger 权威及低资源目标不变，其他宿主可按需装配通用编辑器和 Notebook 能力，而不必强制初始化无关可选模块。Edubot Whiteboard 是预期第二个真实消费者，不向 Notebook core 引入课堂领域依赖。具体依赖边界、生命周期、持久化、写入资格和资源隔离须另行完成工程蓝图与验收；不是首发要求，不改变现行本地 repo、writer gate、Projection Locator 或同步合同。决策历史见 [ADR 0016](../adr/0016-embeddable-notebook-editor.md)。

### Plugin MAY（插件可选）

* 实现并按需启用重能力（AI、索引、可执行 fenced blocks、图像/表格/图形、批处理工具等），并通过 Capability、资源配额与队列上限进行隔离。
* 扩展 UI（面板/命令/预览器/侧栏小组件）与数据能力（资产处理、外部集成），但不得破坏 Ledger 真源与导出约束。

## 4. Related Commands (本章相关命令)

* 无。

## 5. Related Configuration (本章相关配置)

*   `.deveignore`: 用于定义核心忽略的文件规则。
