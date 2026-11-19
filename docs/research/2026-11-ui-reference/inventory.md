# 界面参考清单（2026-11-19）

Penpot 参考稿的文字版：每块界面有哪些控件、触发什么动作、属于哪个阶段、依据是什么。按钮名称同时是命令目录（CLI / MCP）的草稿。这是参考，不是契约；依据标记同 `docs/architecture.md`（【定】已决定、【议】提议、【开】未决）。

视觉方向：沿用 StickyMD 的暖白纸面、细线图标、克制配色；只用 CPU 光栅能画的元素（纯色、细线、圆角矩形），不用模糊和玻璃材质。Penpot 里的字体是替身：界面 Noto Sans SC，阅读 Noto Serif SC，代码 JetBrains Mono；实际使用各平台系统字体。

## A. 桌面主窗口（Phase 6，【定 ADR 0020】）

| 区域 | 控件 | 动作（命令名草稿） | 依据 |
|---|---|---|---|
| 顶栏 | 侧栏开关 | `view.toggle-sidebar` | 【议】 |
| 编辑区标签栏右侧 | 图标按钮：实时渲染（默认）/ 源码 / 分屏 / 预览 / 更多 | `view.mode live|source|split|preview` | 实时渲染为默认【定 D20，ADR 0021】；三态沿 StickyMD；图标式按所有者意见 |
| 标题栏 | 分支切换（main / 提案分支） | `branch.switch` | 吸收旧版；【定 D4】 |
| 标题栏 | 统一搜索：文档；`>` 命令；`@` 分支 | `palette.open` | 吸收旧版 |
| 编辑区 | 标签页：文档标签、提案 diff 标签 | `tab.open`、`tab.close` | 吸收旧版 |
| 左栏 | 大纲 | `outline.jump` | 吸收旧版 |
| 顶栏 | 面包屑：仓库 › 目录 › 文档 | 点击跳转 | 【议】 |
| 顶栏 | 在场者：正在编辑本文档的人与 agent | 悬停显示 actor 与所在分支 | 【定 D3、D4】 |
| 顶栏 | 同步状态：已同步 / 追赶中 / 离线 | 点击打开同步面板 | 【定 D5】 |
| 顶栏 | 命令面板入口 | `palette.open` | 【议】 |
| 左栏 | 仓库切换（显示别名，详情给完整 RepoId） | `repo.switch` | 【定，延续 ADR 0013】 |
| 左栏 | 文件树 | `doc.create`、`dir.create`、`node.rename`、`node.move`、`node.delete` | 【定 A2】 |
| 左栏 | 待审阅（计数） | `review.list` | 【定 D4】 |
| 左栏 | 外部修改候选（计数） | `candidate.list` | 【定 D15 6.6】 |
| 编辑区 | 源码 / 预览（RaTeX） | 编辑 | 【定 D8】 |
| 编辑区 | 作者栏：段落左侧细竖条，按 actor 着色 | 悬停显示作者与时间；`history.blame` | 【议，签名元素】 |
| 编辑区 | 输入法组字：预编辑下划线，候选窗贴光标 | — | 【定，编辑器门槛】 |
| 编辑区 | 重叠标记：外部修改与并发编辑重叠的区域 | `review.open-overlap` | 【定 D15 6.6】 |
| 右栏 | 检查器标签：审阅 / 历史 / 归属 | `inspector.show review|history|blame` | 【议】 |
| 状态栏 | 保存状态：已入账 / Markdown 文件待写盘 | — | 【定 架构 §6】 |
| 状态栏 | host：本机 / 服务器；peer 数；归档状态 | 点击打开同步面板 | 【定 架构 §5】 |

## B. 审阅（Phase 4 先有 CLI，Phase 6 进界面）

| 控件 | 动作 | 依据 |
|---|---|---|
| 提案列表：来自哪个 agent、编辑基线、状态（待审 / 基线过期、agent 重做中 / 已部分采纳） | `review.list`、`review.open` | 【定 D4、D15】 |
| 逐块 diff，标出作者 | — | 【定】 |
| 采纳此块 / 拒绝此块 | `review.accept-hunk`、`review.reject-hunk` | 【定 D15，部分采纳】 |
| 全部采纳 / 全部拒绝 | `review.accept-all`、`review.reject-all` | 【定】 |
| 请 agent 在新基线重做 | `review.request-redo` | 【定 D3】 |
| 采纳回执（哪些块复用原操作，哪些生成了新操作） | `review.receipt` | 【定 D15】 |

## C. 历史

| 控件 | 动作 | 依据 |
|---|---|---|
| 时间线：锚点 + 按 actor 分组的变更 | `history.list` | 【定 D2、D6】 |
| 按 actor 筛选 | — | 【定 D4】 |
| 比较两个版本 | `history.diff` | 【议】 |
| 只读查看某个锚点 | `anchor.checkout` | 【定】 |
| 创建锚点 | `anchor.create` | 【定 D6】 |
| 撤销某个 actor 的一次事务 | `undo.actor` | 【定 D4、D15 6.7】 |
| 回收状态：已封口 / 回收暂停（原因） | — | 【定 ADR 0019】 |

## D. 身份与访问（设置）

| 控件 | 动作 | 依据 |
|---|---|---|
| 所有者密钥指纹 | — | 【定 D15 6.3】 |
| 设备：登记、吊销 | `device.register`、`device.revoke` | 【议 架构 §7】 |
| Agent：新建令牌（范围：仓库、分支、操作；到期），吊销 | `agent.grant`、`agent.revoke` | 【定 D11】【议 字段】 |
| MCP 接入：本机 stdio 命令、服务器 HTTP 端点 | `mcp.show-config` | 【定 D11】 |

## E. 同步

| 控件 | 动作 | 依据 |
|---|---|---|
| peer 列表：服务器 / 局域网，最近同步，追赶进度 | `sync.status` | 【定 D5】 |
| 归档 peer 状态 | — | 【定 ADR 0019】 |
| epoch：等待屏障 / 已封口 / 回收暂停 | `epoch.status`、`epoch.seal`（仅所有者） | 【定 D15 6.3】 |
| host 占用提示（另一进程持有仓库） | `host.handover` | 【议 架构 §5】 |

## F. 其他界面

- **命令面板**：所有命令，动词开头，带快捷键。【议】
- **Android**（Phase 8）：顶栏、文档、底部工具栏（模式、撤销、审阅）、抽屉文件树、提案列表；输入法组字。【定 D14、D16】
- **浏览器只读视图**（Phase 5）：登录、文件树、渲染后的文档、只读历史。【议 决定 3】
- **AI chat 插件**（Phase 9）：独立页面，不进核心界面。【定 D9】

不出现在核心界面：stage / commit 面板、Remote Import、聊天侧栏。

## 需要逐个画出的状态

输入法预编辑与候选窗；已入账 vs 文件待写盘；追赶中；离线；外部修改重叠；基线过期、agent 重做中；host 被占用；回收暂停；能力已过期。

## 未决问题

- ~~编辑模式~~：实时渲染是默认和首要模式（D20，ADR 0021），源码 / 分屏 / 预览为次要模式。

## 参考稿导出

源文件在所有者的 Penpot 实例里，文件名 "Deve-Notebook"（页 `00 Foundations`、`01 Desktop`、`02 Android`、`03 Web`）；Penpot 只在所有者连接插件时可用，所以导出图随仓库保存：

- `00-foundations.png`：颜色、作者色、字体层级、控件。
- `D1-desktop-editor.png`：桌面主窗口综合版。吸收旧版工作台的标签页、侧栏大纲、统一搜索（`>` 命令、`@` 分支）、标题栏分支切换、状态栏字段、可折叠分隔线，以及 VS Code 式的编辑区图标按钮（源码 / 分屏 / 预览 / 更多）；保留初版的纸面风格、无活动栏、侧栏收件入口（待审阅、外部修改候选）、作者栏和右侧检查器（审阅 / 历史 / 归属）。
- `D2-review-diff.png`：审阅。提案以 diff 标签打开，左基线右提案；第 1 块已采纳（复用原操作），第 2 块可采纳 / 拒绝 / 编辑后采纳，第 3 块基线过期由 agent 重做；检查器列出待审阅提案（含歧义外改候选）和提案元信息（分支、基线、能力范围、到期、采纳回执）。
- `D3-history.png`：历史。锚点只读查看横幅（回到最新 / 与最新比较）；检查器时间线：锚点 + 按作者分组的修改、按作者筛选、单次“撤销此次修改”、回收提示（epoch 已压缩、原件在归档、回收暂停原因）。
- `D4-settings-identity.png`：设置 · 身份与访问。所有者密钥与恢复包、设备（吊销）、agent 令牌（范围、到期、编辑范围、续期、吊销、能力已过期）、MCP 接入命令。
- `D5-settings-sync.png`：设置 · 同步。本机 host、peer（已同步 / 离线 / 追赶中）、添加 peer、历史回收（epoch 已封口 / 等待屏障、回收暂停，签发按钮置灰并说明原因）。
- `D6-command-palette.png`：命令面板。直接输入搜文档、`>` 命令、`@` 分支；每条命令旁标出 CLI / MCP 命令名草稿。
- `M1-android-editor.png`：Android 编辑。单栏源码 + 作者栏；组字下划线与光标由我们绘制，候选栏和键盘属于输入法；键盘上方编辑工具条与“待审阅”入口。
- `M2-android-review.png`：Android 审阅。上下排列的 diff，逐块采纳 / 拒绝，按钮高 44，底部批量操作。
- `W1-web-readonly.png`：浏览器只读视图（Phase 5，【议 决定 3】）。带认证、服务器渲染，横幅说明编辑请用原生客户端。
- `D1a-desktop-editor-first-draft.png`：初版（无标签页、无大纲、文字式模式切换），保留作对比。
