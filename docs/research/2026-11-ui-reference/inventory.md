# 界面参考清单（2026-11-19）

Penpot 参考稿的文字版：每块界面有哪些控件、触发什么动作、属于哪个阶段、依据是什么。按钮名称同时是命令目录（CLI / MCP）的草稿。这是参考，不是契约；依据标记同 `docs/architecture.md`（【定】已决定、【议】提议、【开】未决）。

视觉方向：沿用 StickyMD 的暖白纸面、细线图标、克制配色；文字与底色对比度至少 4.5:1，所以弱化色 ink3（#A39E94）只用于图标、分隔线与禁用态，文字至少用次要色 ink2（#68635A，在侧栏、选中底、状态浅底、公式带上都 ≥ 4.5:1）；警告 / 成功 / 危险色为 #8A5A10 / #346B44 / #A63A28；字号层级见 `00-foundations.png`（桌面界面 14/20、次要 13/18、最小 12；正文无衬线 16/26；标题 26 / 20 / 17；Android 按 Material 3 token）；常驻界面（侧栏、编辑区、检查器、状态栏）用纯色、细线、圆角矩形；临时浮层（右键菜单、命令面板、下拉与弹出框）参照 Apple 用玻璃材质：背后内容模糊、半透明暖白、圆角 10–12、柔和阴影，模糊在浮层打开时对背后像素算一次并缓存（tiny-skia 没有内置模糊，自己做可分离盒式模糊）。选中与高亮参照 Obsidian 与 macOS：列表选中用暖灰底（#E5E0D6）配正文色，菜单与命令面板的高亮行用实心强调色配白字，被右键的行画强调色描边；菜单里的“删除”不标红，红色只用于确认对话框；冷色浅底不压在暖纸面上。Penpot 里的字体是替身：界面与正文 Noto Sans SC，代码 JetBrains Mono；实际使用各平台系统字体。

## A. 桌面主窗口（Phase 6，【定 ADR 0020】）

| 区域 | 控件 | 动作（命令名草稿） | 依据 |
|---|---|---|---|
| 顶栏 | 侧栏开关 | `view.toggle-sidebar` | 【议】 |
| 编辑区标签栏右侧 | 图标按钮：实时渲染（默认）/ 源码 / 分屏 / 预览 / 更多 | `view.mode live|source|split|preview` | 实时渲染为默认【定 D20，ADR 0021】；三态沿 StickyMD；图标式按所有者意见 |
| 标题栏 | 分支切换（main / 提案分支） | `branch.switch` | 吸收旧版；【定 D4】 |
| 标题栏 | 统一搜索：文档；`>` 命令；`@` 分支 | `palette.open` | 吸收旧版 |
| 编辑区 | 标签页：文档标签、提案 diff 标签 | `tab.open`、`tab.close` | 吸收旧版 |
| 左栏 | 大纲 | `outline.jump` | 吸收旧版 |
| 顶栏 | 面包屑：仓库 › 目录 › 文档 | 点击跳转 | 【议】；当前画板未画（标签页与文件树选中已给出位置），Android 顶栏副标题保留 |
| 顶栏 | 在场者：正在编辑本文档的人与 agent | 悬停显示 actor 与所在分支 | 【定 D3、D4】 |
| 顶栏 | 同步状态：已同步 / 追赶中 / 离线 | 点击打开同步面板 | 【定 D5】 |
| 顶栏 | 命令面板入口 | `palette.open` | 【议】 |
| 标题栏 | 仓库切换：仓库名 ⌄（显示别名，详情给完整 RepoId） | `repo.switch` | 【定，延续 ADR 0013】 |
| 左栏 | 文件树；“文件”标题右侧有新建文档 / 新建文件夹 | `doc.create`、`dir.create`、`node.rename`、`node.move`、`node.delete` | 【定 A2】 |
| 左栏 | 文件树右键菜单：在新标签页 / 新窗口打开、重命名、移动到…、复制相对 / 绝对路径、在访达中显示、导出 PDF、删除 | `tab.open`、`window.open`、`node.rename`、`node.move`、`path.copy`、`node.reveal`、`export.pdf`、`node.delete` | 吸收旧版 |
| 左栏底部 | 设置（⌘,） | `settings.open` | 吸收旧版 |
| 分隔线 | 左中右三栏可拖动调宽，悬停显示宽度，双击还原，拖到最窄即折叠且分隔线留在边缘 | — | 吸收旧版 01_web §6 |
| 左栏 | 待审阅（计数） | `review.list` | 【定 D4】 |
| 左栏 | 外部修改候选（计数） | `candidate.list` | 【定 D15 6.6】 |
| 编辑区 | 源码 / 预览（RaTeX） | 编辑 | 【定 D8】 |
| 编辑区 | 作者栏：段落左侧细竖条，按 actor 着色 | 悬停显示作者与时间；`history.blame` | 【议，签名元素】 |
| 编辑区 | 输入法组字：预编辑下划线，候选窗贴光标 | — | 【定，编辑器门槛】 |
| 编辑区 | 重叠标记：外部修改与并发编辑重叠的区域 | `review.open-overlap` | 【定 D15 6.6】 |
| 右栏 | 检查器标签：审阅 / 历史 / 归属；默认收起（D6 为收起态，标签栏右端开关），展开后宽度可拖动 | `inspector.show review|history|blame` | 【议】 |
| 状态栏 | 保存状态：已入账 / Markdown 文件待写盘 | — | 【定 架构 §6】 |
| 状态栏 | host：本机 / 服务器；peer 数；归档状态 | 点击打开同步面板 | 【定 架构 §5】 |
| 状态栏 | 时间回放：最前 / 上一步 / 下一步 / 最新 + 进度条，沿当前文档的账本历史 | `history.step first|prev|next|last` | 吸收旧版 |
| 状态栏 | 行 / 列 / 字数 / 字符 | — | 吸收旧版 |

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

数学定界符（D21）：渲染同时识别 `\(…\)` / `\[…\]`；命令 `math.normalize-delimiters` 一键转成 `$…$` / `$$…$$`（移植自 StickyMD 的 `$` 操作），放在“更多”菜单与命令面板。

## F. 其他界面

- **命令面板**：所有命令，动词开头，带快捷键。【议】
- **Android**（Phase 8）：顶栏、文档、底部工具栏（模式、撤销、审阅）、抽屉文件树、提案列表；输入法组字。【定 D14、D16】
- **浏览器只读视图**（Phase 5）：登录、文件树、渲染后的文档、只读历史。【议 决定 3】
- **AI chat 插件**（Phase 9）：独立页面，不进核心界面。【定 D9】

不出现在核心界面：stage / commit 面板、Remote Import、聊天侧栏。

## G. 快捷键（按平台，【议 ADR 0023】）

命令只定义一次，默认键位按平台给出；`Mod` 在 macOS 是 ⌘，在 Windows / Linux 是 Ctrl。显示规则：macOS 用符号，按 ⌃⌥⇧⌘ 排序；Windows / Linux 写成 `Ctrl+Alt+Shift+键`。用户可在键位文件里改。界面文案按平台变化（“在访达中显示”“在资源管理器中显示”“在文件管理器中显示”）。

| 动作 | 命令 | macOS | Windows / Linux |
|---|---|---|---|
| 统一搜索 / 命令面板 | `palette.open` | ⌘K | Ctrl+K |
| 全部命令 | `palette.commands` | ⇧⌘P | Ctrl+Shift+P |
| 全文搜索 | `search.fulltext` | ⇧⌘F | Ctrl+Shift+F |
| 切换分支 | `branch.switch` | ⇧⌘K | Ctrl+Shift+K |
| 新建文档 | `doc.create` | ⌘N | Ctrl+N |
| 在新标签页打开 | `tab.open` | ⌘↵ | Ctrl+Enter |
| 关闭标签页 | `tab.close` | ⌘W | Ctrl+W |
| 下一个 / 上一个标签页 | `tab.next`、`tab.prev` | ⌃⇥ / ⌃⇧⇥ | Ctrl+Tab / Ctrl+Shift+Tab |
| 重命名 | `node.rename` | ↵ | F2 |
| 创建副本 | `node.duplicate` | ⌘D | Ctrl+D |
| 删除 | `node.delete` | ⌘⌫ | Delete |
| 复制相对路径 / 绝对路径 | `path.copy` | ⌥⌘C / ⌥⇧⌘C | Shift+Alt+C / Ctrl+Shift+Alt+C |
| 在文件管理器中显示 | `node.reveal` | ⌥⌘R | Shift+Alt+R |
| 撤销 / 重做 | `undo`、`redo` | ⌘Z / ⇧⌘Z | Ctrl+Z / Ctrl+Y（Ctrl+Shift+Z 同效） |
| 加粗 / 斜体 | `format.bold`、`format.italic` | ⌘B / ⌘I | Ctrl+B / Ctrl+I |
| 切换到源码模式 | `view.mode source` | ⌘/ | Ctrl+/ |
| 显示 / 隐藏侧栏 | `view.toggle-sidebar` | ⌃⌘S | Ctrl+\ |
| 显示 / 隐藏检查器 | `inspector.toggle` | ⌥⌘I | Ctrl+Alt+I |
| 显示 / 隐藏终端 | `terminal.toggle` | ⌃` | Ctrl+` |
| 创建锚点 | `anchor.create` | ⇧⌘S | Ctrl+Shift+S |
| 时间回放上一步 / 下一步 | `history.step prev|next` | ⌥⌘← / ⌥⌘→ | Ctrl+Alt+← / Ctrl+Alt+→ |
| 审阅：下一块 / 上一块 | `review.next-hunk` | F7 / ⇧F7 | F7 / Shift+F7 |
| 审阅：采纳 / 拒绝此块（diff 获得焦点时） | `review.accept-hunk`、`review.reject-hunk` | A / R | A / R |
| 设置 | `settings.open` | ⌘, | Ctrl+, |
| 新窗口 | `window.new` | ⇧⌘N | Ctrl+Shift+N |
| 退出 | `app.quit` | ⌘Q | Alt+F4（Linux 另有 Ctrl+Q） |

窗口外框随平台：macOS 红绿灯在标题栏左侧；Windows 的最小化、最大化、关闭在右侧；Linux 跟随桌面环境，默认在右侧。仓库、分支、搜索的顺序在各平台相同。

## H. 多语言（【议 ADR 0023】）

先支持简体中文与英文：每种语言一份词条文件，构建时生成带类型的调用并检查缺失；命令名、错误码、CLI / MCP 字段、文档内容不翻译。英文按比中文宽 1.5–2 倍排版：按钮、胶囊随文字定宽，侧栏、标签、菜单超长时省略并悬停显示全文。语言在“设置 · 通用”里选：跟随系统 / 简体中文 / English。

## 需要逐个画出的状态

输入法预编辑与候选窗；已入账 vs 文件待写盘；追赶中；离线；外部修改重叠；基线过期、agent 重做中；host 被占用；回收暂停；能力已过期。

## 未决问题

- ~~编辑模式~~：实时渲染是默认和首要模式（D20，ADR 0021），源码 / 分屏 / 预览为次要模式。

## 参考稿导出

源文件在所有者的 Penpot 实例里，文件名 "Deve-Notebook"（页 `00 Foundations`、`01 Desktop`、`02 Android`、`03 Web`）；Penpot 只在所有者连接插件时可用，所以导出图随仓库保存。

除 D1a 外，所有画板都用同一套框架与字号（D7 第四版，2026-11-19）。旧画板在 Penpot 里改名为“（旧·v2 字号）”，移到各页下方留作对比；旧导出图在 git 历史里。

共用框架（桌面）：标题栏（仓库、分支、统一搜索、在场者、同步状态）；左栏（待审阅、外部修改候选，带图标的文件树，大纲，底部“设置”）；标签栏右端是编辑模式图标（实时渲染 / 源码 / 分屏 / 预览 / 更多）和检查器开关；右侧检查器（审阅 / 历史 / 归属）；状态栏（保存状态，host · peer · 归档，时间回放，行 / 列 / 字数 / 字符）。正文两侧只留 40px，宽度随窗口；三栏之间的分隔线可拖动。

- `00-foundations.png`：颜色及其在纸面上的对比度、作者色、字号层级（桌面与 Web，以及 Android 的 Material 3 映射）、尺寸与布局、控件（按钮、状态胶囊、文件树行三态、搜索框、编辑模式图标、开关、分隔线）。
- `D7-live-render-default.png`：**默认编辑模式：实时渲染**（D20，ADR 0021，参照 `2026-11-19-competitor-survey.md`）。
  - 渲染：标题、强调、链接、列表直接渲染并隐藏语法标记；光标所在的公式块露出源码，下方伴随预览（RaTeX 实际输出的字形轮廓）。
  - 作者竖条：只画 agent 与外部编辑器写的段落，自己写的不画。
  - 链接：标准相对链接悬停显示目标路径；外来 `[[wikilink]]` 原样显示为文字。
  - 检查器：展开到“归属”页，列出各作者字数与占比，可按作者着色正文，可撤销或只看某作者的修改。
  - 状态演示：分隔线悬停提示；文件树右键菜单（规则沿用旧版 01_web §6）。
- `D7s-live-render-states.png`：实时渲染的三个关键状态：光标在标题上（露出 `##`、保持二级标题行高）、在露出源码的行里组字、选区跨过隐藏标记（复制得到源码）。
- `D1-desktop-editor.png`：分屏（次要模式）。左边源码（`#`、`**` 等标记显示为浅色），右边实时预览；源码栏里输入法组字，候选窗贴着光标；外部编辑器的保存与 Codex 提案在同一段重叠时给出标记和“查看”入口。检查器“审阅”页按块列出提案 p-12：已采纳、待定、基线过期。
- `D2-review-diff.png`：审阅。提案以 diff 标签打开，左基线右提案，带行号和块导航（第 2 / 3 块）。第 1 块已采纳（复用原操作，可撤销采纳）；第 2 块可采纳 / 拒绝 / 编辑后采纳；第 3 块基线过期，由 agent 重做。检查器列出待审阅提案（含有歧义的外部修改候选）和提案元信息（分支、基线、能力范围、到期、采纳回执）。
- `D3-history.png`：历史。只读查看锚点时编辑区顶部有横幅（与最新比较 / 回到最新），状态栏的时间回放停在该锚点。检查器时间线：锚点、按作者分组的修改、按作者筛选；“撤销此次修改”在悬停的那一行显示；回收提示（epoch 已压缩、原件在归档、回收暂停原因）。
- `D4-settings-identity.png`：设置 · 身份与访问。设置导航带图标和“返回编辑”。内容：所有者密钥与恢复包；设备（吊销）；agent 令牌（范围、到期、编辑范围、续期、吊销、能力已过期）；MCP 接入命令。新增类按钮放在小节标题右侧。
- `D5-settings-sync.png`：设置 · 同步。本机 host（可移交），peer（已同步 / 离线 / 追赶中），添加 peer，历史回收（epoch 已封口 / 回收暂停；签发按钮禁用，旁边写明原因）。
- `D6-command-palette.png`：命令面板，检查器收起状态。直接输入搜文档，`>` 命令，`@` 分支；每条命令旁标出 CLI / MCP 命令名草稿，含 `math.normalize-delimiters`。
- `M1-android-editor.png`：Android 编辑，默认实时渲染（D20）+ 作者竖条。组字下划线与光标由我们绘制，候选栏和键盘属于输入法。键盘上方是编辑工具条与“待审阅”入口。字号按 Material 3 token：顶栏标题 22/28，文档标题 24/32，正文 16/26；触控区 48dp。
- `M2-android-review.png`：Android 审阅。上下排列的 diff，逐块采纳 / 拒绝，按钮 40dp、触控区 48dp，底部批量操作。
- `W1-web-readonly.png`：浏览器只读视图（Phase 5，【议 决定 3】）。带认证、服务器渲染；横幅说明编辑请用原生客户端；字号与桌面一致。
- `D1a-desktop-editor-first-draft.png`：初版（无标签页、无大纲、文字式模式切换），保留作对比，未按新字号修订。
