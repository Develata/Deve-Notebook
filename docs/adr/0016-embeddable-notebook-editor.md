# 0016. 可嵌入的 Deve-Notebook 与可选编辑器扩展

- Status: Accepted（发起人确认长期方向；具体工程合同、迁移和实现待审）
- Date: 2026-12-19
- Tracking: [Deve-Notebook #2](https://github.com/Develata/Deve-Notebook/issues/2), [MitosLoop/app #31](https://github.com/MitosLoop/app/issues/31), [Whiteboard #4](https://github.com/MitosLoop/whiteboard/issues/4)

## Context

Edubot Whiteboard 采用连续 Markdown 式正文、固定纸张和分阶段编辑。两项目的核心目标（轻量、自主可控、开放 Markdown、可扩展、可靠版本）无已发现的根本冲突。Deve-Notebook 由同一发起人掌握长期演进，需求可直接推动通用能力完善；相比仅移植 parser 或另造编辑器，完整 Notebook 嵌入值得优先验证。独立产品仍是低资源、自托管个人 Markdown Wiki，不变成课堂专用软件。

## Decision

1. 长期支持其他宿主直接装配完整 Notebook 功能，宿主按需选择 UI、工作区及可选能力；不要求仅抽取一个新通用库，不预先新增仓库。关闭模块应避免不必要的后台任务、连接、索引和常驻资源，具体运行期/构建期隔离由实测决定。独立 Notebook 现有核心功能和低资源目标不削弱。
2. 保持 Ledger-first、标准 Markdown 可读投影及 Source-first；保留 Source、Hybrid、只读 Reading/Preview 三种交互。无需为课堂新增独立的通用 WYSIWYG 真源或编辑引擎。用户可选 Word 式工具栏，把标题、强调、公式、表格等意图映射成合法 Markdown 编辑事务；标题命令处理已有标记与选区。MathLive 类公式编辑器以可选浮窗接入，仅回写对应 LaTeX 源码范围，不拥有第二份权威正文。
3. 长期允许显式启用的编辑器扩展（语法、解析/投影、编辑命令、工具栏、局部编辑器），与执行型 Runtime Plugin 分开。扩展关闭、缺失或渲染失败时保留原文并可按普通 Markdown 文本降级；未知扩展不得静默删除，默认解析白名单不自动扩大。固定纸张、自动分页、批注锚点作为可选通用能力研究，不强制所有笔记启用。
4. 为宿主和 Agent 提供可撤销、受控的程序化文档写入/只读接口；所有合法写入仍通过同一 Ledger 权威路径。宿主可以拥有当前实例的提交资格和生命周期；不得让其绕过 writer gate，也不得把课堂身份、教学进度、Agent 授课状态或专业组件实现编入 Deve core。活动文档的外部编辑、同步、插件和恢复等入口须明确是否可用，不能绕过宿主写入限制。
5. Edubot 专属语义留在其扩展中。几何等专业组件以静态图片及可恢复的来源引用进入正文；普通 Markdown 可将扩展引用当纯文本读取。Deve 不负责恢复专业领域状态或保存私人草稿膜。

## Consequences

本决定选择长期方向，不宣布当前 CodeMirror/Leptos/Tauri 或 Ledger 已可嵌入，不批准新的 ABI、插件语法、存储拓扑、分页算法或依赖。先审现有调用图、全部写入口、宿主生命周期及模块开销；对照独立 Notebook 与 Whiteboard 两个真实消费者，覆盖低资源（现有 768 MB 目标）、跨端 IME、分页重排、插件禁用保真、版本恢复、撤销旧写权、外部编辑和故障恢复。对 host-local authority、Projection Locator、watcher readiness 或协议的实际变更必须独立提出工程蓝图和迁移/回退分析。保留当前首发及现行 MUST，不因 Edubot 扩大首发范围。

## References

- [02_positioning](../plan/02_positioning.md)
- [10_rendering](../plan/10_rendering.md)
- [19_plugins](../plan/19_plugins.md)
- [03_storage](../plan/03_storage/index.md)
- [09_web_thin_client_ledger](../plan/09_web_thin_client_ledger.md)
- [MitosLoop/app #20](https://github.com/MitosLoop/app/pull/20), [Classroom Engine #11](https://github.com/MitosLoop/classroom-engine/issues/11)
