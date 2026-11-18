# 00_engineering_constitution.md - 工程宪法

## Metadata

- `Layer`: Foundation
- `Status`: Governing Rule
- `Version`: 0.0.2
- `Last Review`: 2026-06-24
- `Scope`: architecture, plan, operation, acceptance, and implementation work
- `Counterpart Overview`: `docs/overview/architecture.md`

本宪法约束已批准骨架判断的工程执行，防止局部功能污染主骨架或累积结构性失稳。

## 1. 总纲

1. 必须先定义总骨架与边界，再定义模块，再定义实现。
2. 局部功能只能填入既定骨架，不得反向塑造骨架。
3. 系统优先保持整体结构长期稳定，而不优先追求局部极致最优。
4. 系统允许模块替换与实现迭代，但不允许日常功能迭代以侵蚀方式改写主骨架。

## 2. 设计顺序

任一设计任务必须按以下顺序执行：

1. 定义总骨架与边界
2. 列出模块清单
3. 细化实现逻辑

禁止跳过前项直接进入后项。探索性实现可以存在，但不得伪装为正式骨架实现，也不得未经收敛直接沉淀为长期主干。

## 3. 优先级

当目标冲突时，严格按以下顺序取舍：

1. 正确性 / 功能实现
2. 可用性 / 使用体验
3. 根基兼容性
4. 可维护性 / 可诊断性
5. 性能
6. 内存占用
7. 外存占用
8. 其它次级因素

低优先级目标不得破坏高优先级目标。根基兼容性仅指 CA、网络协议、时区、Git 生态、编程语言生态等长期稳定且被广泛接受的底层外部根基。

## 4. 骨架构造

- 对长期稳定、基础性强、行业共识强、自建收益低且维护成本高的根基对象，优先兼容。
- 对尚未形成长期生态、实现简单、替代成本低的能力，优先内嵌、重构或借鉴后纳入自身系统。
- 外部环境依赖必须通过兼容层或适配层进入系统，核心逻辑不得直接绑定环境细节。
- 抽象只能建立在长期稳定的本体对象、关系与能力边界上，不得建立在首版实现、具体格式或局部技术细节上。
- 同一变化族的具体实现必须位于同一抽象下，并以平级模块存在。
- 插件机制不是架构起点，而是平级实现数量与替换需求增长后的自然承载形式。

## 5. 工程蓝图最低项

一个可施工工程蓝图至少必须明确模块职责、调用关系、输入输出、状态变化、错误处理、配置入口、生命周期、扩展点、替换点与性能关键路径。

只能说明大致分层、模块大致存在、目标大致正确，而不能继续下钻到调用逻辑与运行过程的方案，只是概念草图，不构成工程蓝图。

## 6. 默认架构模型

本项目使用四层 canonical call architecture：

1. `User Operation`
2. `Instruction Interface`
3. `Flow Coordination`
4. `Execution Domain`

`Object Plane` 是侧边对象层，用于表达 `doc::content`、`confirmed_op`、`repo::scope`、`config::runtime` 等被调用链最终触达的对象。它不是第五个主调用层。

历史“五层架构”统一解释为四层调用链 + `Object Plane`；`Ownership Axis` 只表达长期责任归属。

## 7. 一致性与可靠性

- 新增功能只能通过既定边界接入，不允许跨层直连、跨模块写入或绕过统一入口。
- 对任何核心对象、核心状态与核心配置，必须明确唯一可信来源。
- 核心流程必须先定义失败路径：失败条件、传播方式、回退策略、重试边界、用户可见结果。
- 日志、错误码、状态追踪、关键事件记录与性能指标必须作为架构内建能力进入骨架。
- 核心接口、数据模型、配置模型变化时，必须回答旧版本兼容、迁移、失败回退与验证。
- 可重复触发的核心流程必须具备幂等性或显式去重机制。
- 并发读写核心状态时，必须明确谁先、谁后、谁覆盖谁、冲突如何解决。

## 8. 变更治理

任何方向、能力轴、抽象、边界或骨架判断被证伪时，必须立即启动分析、审查与决策流程；不得绕过审查直接改主骨架。

任何骨架级变更必须先提交分析报告，并由管理员 / USER 明确批准。报告至少包含原因、证伪点、收益、风险与代价、模块/模型影响、迁移/回退/验证、不变更后果。

管理员 / USER 的骨架判断也接受反证；若判断可能失误、证据不足或忽略关键代价，必须提交复核分析报告。

## 9. AI 执行规则

AI 处理本项目时必须遵守本宪法。若局部任务、旧 report 或代码习惯与本宪法冲突，先说明冲突，再按管理员 / USER 批准路径执行。

每次 work item 必须按以下顺序执行：

1. 认真阅读 `docs/plan/00_engineering_constitution.md`。
2. 认真阅读 `docs/plan/01_terminology.md`。
3. 阅读并定位相关 `docs/plan/` 章节，确认骨架、边界、唯一真值源、失败路径与验证入口。
4. 阅读并定位相关 `docs/` 投影文档，包括 feature、acceptance、registry、overview 或 task 文档中与本次变更直接相关的部分。
5. 只在上述文档约束清楚后进入 code 实现；代码必须作为文档合同的投影，不得反向削弱 plan。
6. 实现后必须 review 一遍，重点检查高内聚、低耦合、职责边界、文件尺寸、错误路径、验证覆盖与是否引入结构性债务。

若某次 work 不需要修改代码，也仍须完成前四步，并对不修改代码的理由与剩余风险做一次简短 review。


# 10_ai_agent.md - AI 功能体验篇

本章描述当前阶段用户在产品里实际能看到的 AI 相关能力与边界。

## 功能目标

- AI 入口不能破坏 Markdown、Repo、Source Control 等核心工作流。
- 用户应明确知道哪些是当前可用能力，哪些只是外围或未来扩展。

## Operation 示例

- Native AI Chat 原子操作示例见 `docs/features/operations/ai_chat.md`。
- 该示例将 AI chat 拆为打开面板、输入 prompt、发送消息、接收流式结果四个 user operations。
- Trusted External Agent 边界示例见 `docs/features/operations/trusted_external_agent_boundary.md`。
- 该示例把 `trusted-cli` 拆成 settings 入口、后端切换、提交、disabled fallback、流式返回五个 user operations。

## 功能项

### 1. 当前 AI 入口

- 用户可以看到统一的 AI 入口或聊天面板。
- AI 能力是外围辅助，不应抢占核心工作流。
- AI Chat 消息体支持 Markdown 展示，并可把 `$...$` / `$$...$$` 公式显示为 KaTeX 结果。
- Native AI 是随应用编译携带的第一方可选能力；Android/Desktop 用户不需要另行安装
  `plugins/ai-chat` 目录。
- UI 只在配置已启用且运行时确实注册 Native AI 后显示其为可用；注册失败必须明确降级，不能在发送后才报“插件不存在”。
- Native AI Provider 可选择 OpenAI Chat Completions、OpenAI Responses 或 Anthropic Messages；切换协议
  不改变 Native/Trusted CLI 后端语义，也不扩大 Markdown 上下文或工具权限。
- 兼容 Rhai 插件的 skill lookup 只接受简单 ASCII identifier 并只读取 skills 根目录的直接 regular Markdown；插件即使声明 skill capability，也不能通过 `..`、分隔符、绝对路径或 symlink 读取目录外文件。文件不可读或不是 regular file 时，用户只看到稳定的失败分类，不会看到主机路径或系统错误细节。
- provider key 永不回显；未配置、被清除或 provider stream 返回工具/拒绝/error 时，Chat 必须结束
  loading 并显示明确错误。
- provider 长时间无数据、总时长过长、单帧/总流量/最终回答超限或 SSE framing 非法时，Chat 必须明确失败并结束 loading；不能因异常 provider 响应持续占用内存。
- Trusted CLI timeout、输出超限或读取失败时，宿主必须清理整个 CLI 进程树，不能只结束最外层进程。
- Windows 当前不会启动 Trusted CLI：在 creation-time Job Object containment 完成前，能力探测会明确显示不可用并按配置回退 Native AI；不得短暂启动一个尚未受控的进程。

### 2. 当前暴露边界

- 当前阶段允许的 AI 能力应保持最小化与可理解。
- AI 不应假装拥有未完成的自动化写入、越权读取或复杂自治能力。
- Native AI 后端默认拒绝 tools payload 与 provider tool calls；当前 BUILD 只允许后续受控 Markdown Apply 路径。
- 后端产品语义使用 `native` / `trusted-cli`；`ai-chat` / `agent-bridge` 只是当前兼容层 runtime plugin id，不应出现在 Settings 持久化语义中。
- AI 未配置、API key 缺失或 Trusted CLI policy fail-closed 时，必须显示明确文本/错误并结束 loading，不得卡住聊天面板。
- Chat 公式渲染只是展示层能力；不得扩大 AI 上下文读取范围、工具调用范围或 Markdown 写入权限。

### 3. 与核心功能的隔离

- AI 失败、不可用或未配置时，不应影响 Markdown 编辑、Repo 切换和 Source Control 基础功能。
- AI UI 只是额外入口，不是核心控制面的唯一方式。

## 非目标

- 当前阶段不把 AI 视为核心主线能力。
- 当前阶段不允许 AI 伪装成“已经完整接管编辑或 Source Control”。

## Chrome MCP 验收实例

### AI-FEAT-01: AI 入口不越权干扰核心工作流

前置条件：

- 打开应用主界面。

步骤：

1. 打开 AI 入口。
2. 观察它对编辑器、侧栏、Source Control 的影响。
3. 在 AI 面板关闭后继续正常编辑文档或切换仓库。

期望结果：

- AI 面板可以打开与关闭。
- 它不会阻断核心工作流，也不会伪装成核心控制入口。


# 03_rendering.md - Markdown 体验篇

本章描述 Markdown 编辑与阅读体验，即用户在编辑区、Outline 和相关渲染区域里实际能看到和操作到的行为。

## 功能目标

用户应获得一个 **Source-first** 的 Markdown 工作流：

- 平时面对的是可控、可预测的源码编辑体验
- 阅读时可以享受公式、图表、任务列表等增强渲染
- 光标进入时永远能回到真实源码，不被“富文本假象”困住
- 编辑块级公式、Mermaid 或表格时，可以在源码下方同时看到最新的伴随预览

## 验收边界

本功能篇只把下列用户可见行为纳入验收：

- 主编辑器默认 source-first；增强渲染只能作为源码之上的视觉投影存在。
- Markdown 正文采用论文/公文风格的内容字体栈：英文优先 Times New Roman，中文优先仿宋系列；平台缺少专有字体时使用可用的 CJK serif fallback。应用按钮、菜单等壳层字体不随之改变。
- Markdown 显示必须区分三种模式：纯源码模式、混合模式、禁止编辑的纯 preview 模式。
- 纯源码模式显示完整 Markdown 源码，但标题行仍保留标题字号和行高。
- 混合模式中，鼠标指针、光标或选区所在行及其关联块显示源码；非活动区域参与渲染，可隐藏 `#` 等 Markdown 标记。
- 混合模式中，折叠的主光标进入块级公式、Mermaid 或表格时，源码下方显示一个伴随预览；框选源码时只保留源码，多选区也只允许主光标产生一个伴随预览。
- 纯 preview 模式是只读阅读模式，参考 Obsidian reading mode，显示渲染结果，不显示 Markdown 源码。
- 标题、强调、引用、链接、frontmatter 等语法标记可以在非编辑焦点下隐藏或美化，但光标进入时必须显示真实源码。
- `**strong**` 内容必须在 Android WebView 与其它端都形成可辨识的粗体；不能只依赖 OEM 字体可能不提供的匿名 `700` 字重。光标 reveal 仍只恢复标记，不得改变源码。
- ATX 标题（`#` 到 `######`）的标题正文和空标题行都必须保持对应标题层级的整行视觉高度；隐藏 `#` 标记时不得退回普通段落行高。
- 空与非空 ATX 标题行（如 `#`、`# 标题`、`## 标题`、`### 标题`）在主编辑器与辅助 HTML Markdown 展示中应按 h1/h2/h3 层级保持可区分字号与高度；标题内的行内公式不应让整行回落到正文行高。
- `# s`、`## s`、`### s` 这类标准 Markdown 标题行，在纯源码、混合与 preview 三种模式下都不得退回正文行高；混合模式 active 行显示源码时也必须保持标题层级行高。
- 活动编辑行中的 CJK 无空格 ATX 标题候选（如 `#标题`）只作为编辑期视觉 affordance 维持标题行高，不改变保存后的 Markdown 语义。
- Math、Mermaid、task checkbox、frontmatter styling、table/image/list/blockquote/code toolbar、Ctrl/Cmd link activation 必须通过 Chrome MCP 手工走查确认具体浏览器行为。
- Outline 必须支持标题扫描、点击跳转、inline code/math/strong/em/del 的轻量显示，并把不支持语法按普通文本保留。
- 辅助 HTML 区域只承担轻量 Markdown 展示与操作入口职责；支持 tables、strikethrough、task list、code block wrapper、可选 apply button、`<br>` allowlist 与安全链接降级；AI chat 消息体额外支持 KaTeX TeX 展示；不承担主编辑器职责。
- 长文档体验只验收首屏响应、批量应用、渐进调度与重操作 gating；不宣称完整 virtual rendering。

下列能力不得作为本功能篇的已完成验收目标：

- 独立 Live Preview / Milkdown / 富文本 authority。
- 任意 HTML、`==highlight==`、完整 footnote、wikilink、emoji shortcode 语义。
- 完整 virtual render、全文 search gate、UTF-16 index cache 的端到端产品验收。
- rendering settings 的完整 GUI 持久化。

## 功能项

### 1. Source-First 编辑体验

- 文档打开后默认进入源码编辑态。
- 所有增强渲染都只是源码之上的视觉投影。
- 用户在任何时刻都可以通过移动光标看到真实 Markdown 源码。
- 纯源码模式不隐藏 Markdown 标记；但块级标题、引用、代码块等行级 projection 仍可承担可读性样式。
- 原子操作示例：[`operations/doc_edit_confirmed_op.md`](./operations/doc_edit_confirmed_op.md)

### 2. Cursor Reveal

- 当光标进入公式、Frontmatter、强调、引用、列表标记等渲染区域时，对应渲染必须立即让位给源码。
- 用户不应被只读装饰遮挡，导致无法精确编辑。
- Cursor reveal 不应改变标题行的行高；它只控制源码标记是否显示。
- 块级公式、Mermaid 和表格在主光标编辑时，源码仍是主层，紧邻下方的预览只负责反馈当前源码结果，不应抢走光标或点击行为。
- 原子操作示例：[`operations/rendering_cursor_reveal.md`](./operations/rendering_cursor_reveal.md)
- 细粒度操作示例：[`operations/rendering_inline_source_reveal.md`](./operations/rendering_inline_source_reveal.md)

### 3. 数学公式

- AI chat 消息体支持 `$...$` 行内公式与 `$$...$$` 块公式的 KaTeX 展示；其他非主编辑器 HTML 渲染路径不因此自动承诺公式渲染。
- 支持行内公式与块级公式。
- 用户输入 LaTeX 时可以看到正确渲染结果。
- 公式块在编辑与阅读之间切换时，不应破坏源码。
- 原子操作示例：[`operations/rendering_math_mermaid.md`](./operations/rendering_math_mermaid.md)
- 细粒度操作示例：[`operations/rendering_math_source_projection.md`](./operations/rendering_math_source_projection.md), [`operations/rendering_projection_refresh.md`](./operations/rendering_projection_refresh.md)

### 4. Mermaid 图表

- 只支持 fenced `mermaid` code block。
- ` ```mermaid ` 代码块应渲染成图表。
- 图表大小与源码块高度保持可预测关系。
- 用户进入源码区域时，必须能继续编辑原 Mermaid 文本。
- 编辑 Mermaid 时，伴随预览在停止输入约 200 ms 后刷新，并且不得用迟到结果覆盖更新内容。
- 原子操作示例：[`operations/rendering_math_mermaid.md`](./operations/rendering_math_mermaid.md)
- 细粒度操作示例：[`operations/rendering_mermaid_source_projection.md`](./operations/rendering_mermaid_source_projection.md), [`operations/rendering_projection_refresh.md`](./operations/rendering_projection_refresh.md)

### 4.1 活动块伴随预览

- 块级公式与表格在源码编辑后立即刷新伴随预览；Mermaid 使用短 debounce 保持输入流畅。
- 预览使用编辑器现有主题和内容宽度；表格在窄屏时只在预览内部横向滚动。
- 公式、图表或表格过大时，伴随预览显示已暂停状态，源码编辑不受影响。
- 单个预览失败不得隐藏、替换或损坏用户正在编辑的源码。

### 5. 任务列表与 Frontmatter

- 任务列表复选框可点击，点击结果会回写到源码。
- 任务项只显示 checkbox，不得同时叠加普通列表圆点；移动工具栏创建任务后，第一次 Enter 继续下一任务，第二次 Enter 立即退出并留下普通空行。
- Frontmatter 具有明显的视觉边界，但光标进入后应还原为标准 YAML 源码。
- 细粒度操作示例：[`operations/rendering_checkbox_writeback.md`](./operations/rendering_checkbox_writeback.md), [`operations/rendering_inline_source_reveal.md`](./operations/rendering_inline_source_reveal.md)

### 6. Outline

- Outline 语法支持是轻量子集。
- Outline 反映标题层级。
- Outline 应识别空与非空 ATX 标题、tab 分隔标题，并剥离可选 closing `#` 序列。
- Outline 不应错误解释非支持语法。
- 点击 Outline 项后，编辑区应跳转到对应标题位置；Outline 项应使用可键盘触发的按钮语义。
- 细粒度操作示例：[`operations/rendering_outline_navigation.md`](./operations/rendering_outline_navigation.md)

### 7. 链接激活

- 默认状态下链接不应误触跳转。
- 仅在按住 `Ctrl/Cmd` 时，链接才转为可点击状态。
- 细粒度操作示例：[`operations/rendering_link_activation_gate.md`](./operations/rendering_link_activation_gate.md)

### 7.1 移动任务项输入

- 点击移动工具栏的任务项按钮后，第一次按 Enter 应继续生成下一条空任务项，而不是删除当前行。
- 再次在未填写的新空任务项上按 Enter 时，应立即退出列表，不得残留移动到下一行的任务标记，
  也不得要求第三次 Enter。
- 该行为不得向文档写入不可见字符，也不得改变键盘输入创建的普通空任务项行为。

### 8. 长文档体验

- 本功能篇只验收批量应用与渐进调度基础设施，不宣称完整 virtual rendering。
- 打开长文档时，用户应先看到首屏内容。
- 剩余内容可以渐进加载，但编辑区不应卡死。
- 在预加载完成前，全文搜索等重操作可以被限制或延后。
- snapshot 或 replay 无法原子应用时，编辑器保持只读并显示可诊断错误；初始 snapshot
  自动重试最多一次，之后必须由用户点击 Retry 生成新的打开请求，不能永久 Loading 或无限重试。
- backend 生成 UTF-16 patch 时，超出 wire 位置范围会明确失败，不会把内容差异静默投影为空 patch。
- 细粒度操作示例：[`operations/rendering_large_doc_prefetch.md`](./operations/rendering_large_doc_prefetch.md), [`operations/rendering_large_doc_search_gate.md`](./operations/rendering_large_doc_search_gate.md)

## 细粒度操作链

- 行内源码揭示：[`operations/rendering_inline_source_reveal.md`](./operations/rendering_inline_source_reveal.md)
- 投影刷新：[`operations/rendering_projection_refresh.md`](./operations/rendering_projection_refresh.md)
- 数学源码投影：[`operations/rendering_math_source_projection.md`](./operations/rendering_math_source_projection.md)
- Mermaid 源码投影：[`operations/rendering_mermaid_source_projection.md`](./operations/rendering_mermaid_source_projection.md)
- 任务列表源码回写：[`operations/rendering_checkbox_writeback.md`](./operations/rendering_checkbox_writeback.md)
- Outline 跳转：[`operations/rendering_outline_navigation.md`](./operations/rendering_outline_navigation.md)
- 链接激活闸门：[`operations/rendering_link_activation_gate.md`](./operations/rendering_link_activation_gate.md)
- 大文档渐进预加载：[`operations/rendering_large_doc_prefetch.md`](./operations/rendering_large_doc_prefetch.md)
- 大文档搜索闸门：[`operations/rendering_large_doc_search_gate.md`](./operations/rendering_large_doc_search_gate.md)

## 非目标

- 当前阶段不把富文本编辑作为主编辑体验。
- 当前阶段不要求用户通过复杂模式切换才能完成常规 Markdown 编辑。
- 不支持把非标准高亮语法 `==...==` 当作正式渲染能力。

## Chrome MCP 验收实例

### RENDER-FEAT-01: 基础编辑与 Cursor Reveal

前置条件：

- 打开一篇包含标题、强调、引用、任务列表和 Frontmatter 的 Markdown 文档。

步骤：

1. 将光标移动到标题与强调文本区域。
2. 将光标移入 Frontmatter。
3. 观察渲染是否让位给源码。

期望结果：

- 光标进入对应范围时，源码立即可见。
- 用户可以直接编辑，而不是被装饰层阻挡。
- 若光标进入 `# s` 标题行，源码标记显示，但该行仍保持 h1 行高。

### RENDER-FEAT-01B: Markdown 三模式标题行高

前置条件：

- 文档包含 `#`、`# s`、`## s`、`### s`。

步骤：

1. 切到纯源码模式。
2. 观察四个标题行。
3. 切到混合模式，并把光标放入 `# s`。
4. 移出光标，让 `# s` 回到非活动渲染状态。
5. 切到禁止编辑的纯 preview 模式。

期望结果：

- 三种模式下 `#`、`# s`、`## s`、`### s` 都保持对应标题层级行高。
- 混合模式 active 行显示源码，但不退回正文行高。
- preview 模式不显示 Markdown 源码，不允许编辑。

### RENDER-FEAT-02: 数学公式、Mermaid 与表格伴随预览

前置条件：

- 文档中包含行内公式、块级公式、Mermaid 代码块和 Markdown 表格。

步骤：

1. 打开文档并观察公式和图表渲染。
2. 点击或移动光标进入对应源码区域。
3. 修改少量 LaTeX、Mermaid 和表格文本。
4. 框选整段源码，再测试多光标与 night 主题。

期望结果：

- 阅读时显示渲染结果。
- 编辑块级对象时显示真实源码及其下方唯一的伴随预览；框选时只显示源码。
- 数学与表格立即刷新，Mermaid 在停止输入约 200 ms 后只显示最新结果。
- night 主题与窄屏表格保持可读，光标移动和主题切换不产生文档写入。

### RENDER-FEAT-03: Outline 与链接激活

前置条件：

- 文档包含多个标题和至少一个链接。

步骤：

1. 打开 Outline。
2. 点击某个标题项。
3. 观察编辑区是否定位。
4. 普通点击链接一次。
5. 按住 `Ctrl/Cmd` 再点击链接。

期望结果：

- Outline 能正确跳转。
- 普通点击不误跳转。
- `Ctrl/Cmd` 激活后链接可跳转。


# 08_ui_design_01_web.md - Web 壳层体验篇

本章描述 Web 端作为浏览器工作台与 WebLightPeer 薄客户端时，用户能看到和操作到的功能。

## 功能目标

- 用户能在浏览器中进入稳定的 Web 工作台。
- 用户能看到 Dashboard、Web sync 状态、repo 切换与只读/重连反馈。
- Web 壳层在大屏和窄屏下都能维持清晰的控制入口。

## 功能项

### 1. Dashboard 首页

- 打开根路径且未进入具体文档时，应看到 server dashboard。
- dashboard 应显示 system health、sync status、storage stats、quick actions。

### 2. WebLightPeer 状态反馈

- 用户应能看见当前是 `Connected`、`Reconnecting` 还是 `Read-only`。
- repo 切换时应能看到 handshake / repo rebinding 的过渡状态。
- 浏览器存储缺失时，应出现只读提示而不是静默失败。

### 3. Web 壳层与主功能区

- 大屏下应提供 desktop-style workbench。
- 大屏下文件树、显示/编辑区、AI Chat 三个区域之间的分界线应可拖到边缘；普通拖拽折叠区域时分界线仍保留，可从边缘拉回。
- 大屏主编辑区顶部应显示已打开 surface 的 tab；Markdown 文档 tab 超过用户设置的上限时，应自动关闭最早访问且不是当前 active 的文档 tab。
- 大屏 tab strip 中的可见 tab 应可拖拽到任意显式可见位置，包括拖到最后一个 tab 之后的可见空白区域；拖拽只改变可见顺序，不改变后台文档访问 LRU。
- Diff tab 不参与 Markdown 文档 tab 上限；打开 diff 不应挤掉文档 tab，也不应被文档上限自动关闭。
- 大屏 tab 的选择与关闭控件应在可访问标签中同时包含 surface 类型与当前 tab 标题，避免多个 tab 在辅助技术中重名。
- 窄屏下应映射到 mobile-style shell。
- URL、刷新、打开新窗口后，页面应保持可解释的工作台状态。
- Source Control、External Changes 与 Remote Import 在大屏/窄屏下都是同级 sidebar view；切换
  surface 不得复制或迁移彼此的业务 state。

### 4. Web 特有入口

- `Home`、`Open`、`Command` 等入口应可用。
- `Open in New Window` 应保留现有 query context，并正确追加文档参数。
- 文件树右键菜单应由 Context Action registry 投影；触发时提交 action intent，并在 handler 中重新 resolve。
- 当当前后端声明 host-file capability 时，文件树右键菜单应显示 `复制绝对路径` 与 `在系统资源管理器中显示`；前者复制后端返回的 canonical absolute path，后者请求后端/native adapter 在宿主系统文件管理器中 reveal 该 projection target。
- 普通远端 Web / VPS / 不支持的 native adapter 不应显示 host-file 菜单项；即使旧客户端直接请求，后端也应 fail-closed。
- Remote Import 入口只打开独立 typed review surface。候选行只显示 backend-generated label 与
  Added/Modified/Unchanged；无 checkbox、逐文件 Apply 或 raw locator/path/digest/detail。
- B4 已删除旧 Remote Projection command 打开 Source Control 的路径；B5 继续实现独立
  Remote Import client/view，缺失期间不以其它 controller 代替。

## 非目标

- 当前阶段不要求 Web 具备 native 端完整离线 authority。
- 当前阶段不要求浏览器端承担完整本地 ledger。

## Chrome MCP 验收实例

### WEB-UI-01: Dashboard 可达且指标可见

前置条件：

- 打开应用根路径。

步骤：

1. 观察 dashboard 卡片区域。
2. 检查 system health、sync status、storage、quick actions。
3. 点击 `New Doc` 或 `Sync Now` 观察是否有响应。

期望结果：

- dashboard 结构完整。
- 指标区与操作区都可见且可交互。

### WEB-UI-02: Web sync 状态可见

前置条件：

- 页面已连接到服务端。

步骤：

1. 观察当前连接/同步状态。
2. 切换 repo 或刷新页面。
3. 观察 handshake、reconnect、readonly 提示是否变化。

期望结果：

- 用户能分辨 connected、reconnecting、readonly 等不同状态。
- repo 切换期间不会出现无语义的空白状态。

### WEB-UI-03: 文件树右键菜单来自 Context Action registry

前置条件：

- Web 端已运行并存在文件树节点。

步骤：

1. 打开文件树节点右键菜单。
2. 检查菜单动作来自 Context Action registry projection。
3. 检查本机 host-file capability 可用时菜单包含 `复制绝对路径` 与 `在系统资源管理器中显示`。
4. 在 readonly 状态、不匹配 surface/target 或不支持 host-file capability 下触发动作。

期望结果：

- 菜单只展示 resolver 允许的动作。
- handler 会重新 resolve intent；resolver miss fail-closed 且无副作用。
- external action 默认不投影、不执行。
- host-file action 不由前端拼绝对路径或执行系统命令；复制路径使用后端 canonical path，系统资源管理器 reveal 由后端/native adapter 受控执行。


# 05_network.md - 同步与连接体验篇

本章描述连接、同步、重连与只读降级的用户可见行为。

## 功能目标

用户应当能够明确感知：

- 当前是否已连接到服务端
- 当前是否可以继续编辑
- 当前看到的是哪个 repo scope 下的同步状态
- 断连、重连、会话失效分别意味着什么

## 功能项

### 1. 初次连接

- 页面打开后应建立到当前服务端的连接。
- 连接成功后，用户能看到可用的 repo、文档树与状态栏同步状态。

### 2. 断连与重连

- 网络断开后，界面必须明确进入重连状态。
- 重连期间不能伪装成“仍然可写”。
- 重连成功后，当前 repo scope 应恢复到可用状态。
- 如果服务端 broadcast lag 或浏览器本地有界消息队列发现缺口，页面必须停止处理缺口后的消息、
  立即只读并新建连接恢复；不能继续消费一个无法证明完整的消息后缀。
- 如果浏览器向连接管理器提交消息时 admission 已满/关闭，或 socket 暂存队列已满，界面必须立即
  进入可见的重连只读态；不得删除较早消息为新操作腾位，也不得继续显示该操作已经安全发出。
  编辑与 Document Create 等已有 typed pending runtime 的操作只在 fresh handshake 后按原 intent
  重放；查询、菜单动作和其它临时请求由新 generation 重新发起。
- 后端批量 authority mutation 可以发送 scoped projection recovery。只有恢复计划命中当前文档时
  才锁住编辑器；无关文档的列表刷新不应打断当前输入。

### 3. WebLightPeer 写入边界

- Web 端在线且 repo write-ready 时可以编辑。
- 断连后必须进入只读或受限状态。
- 不能把“页面还开着”误导成“仍然能安全写入”。

### 4. Repo-Scoped 同步

- 同步状态必须与当前 repo 绑定。
- 切换 repo 后，用户看到的文档、树、同步状态与错误提示都应随 repo 更新。
- 一个 repo 的异常不应污染另一个 repo 的会话状态。
- `/api/node/role` 的 workspace ingestion health 只提供 aggregate status/count；不得暴露具体 repo、路径、generation 或 watcher failure detail。

### 5. Unauthorized 与 Disconnected 分离

- 未授权不是“普通断网”。
- 用户应能从提示上区分：
  - 网络断开
- 会话失效
- 权限不足

### 6. Full Peer Mesh v1

- 多个服务端可以通过静态配置组成 P2P mesh。
- Browser/WebLightPeer 仍然只连接当前服务端；server-to-server 同步使用 FullPeer `/ws` admission。
- FullPeer Mesh v1 当前要求同一兼容协议窗口；在没有真实多版本 adapter 前，版本不匹配应显示为结构化协议错误，而不是伪装成普通断线。
- 首个公开 `DEVEWSF4` wire epoch 为 protocol v5；历史未发布的 v1/v2/v3/v4 不受支持，也不保留
  adapter。这里的 “Mesh v1” 是产品能力代号，不等于 wire protocol version。
- Remote Import 在 v5 中使用独立 nested typed request/response；用户切换 repo、branch 或重连后，
  旧 session/revision 的迟到结果不得重新出现在当前界面。
- 当前未发布F4/v6 nested Repo Control已加入ownership-aware removal与typed idempotent Document Create
  Prepare/Execute preview-token shape，并继续删除legacy/unversioned JSON fallback；显式debug JSON
  必须带v5 envelope。Prepare response携带backend `preparation_id`；Execute使用不同request_id并引用
  exact preparation_id，token绑定authenticated issuer/connection或offline authority identity。用户可在
  Prepare显式选择optional fallback，backend只返回opaque exact binding；最终RepoList与RepoBound/NoScope
  由单个typed Repo Control finalization投影，不复用Source Control error或两帧顺序。
  R3 admission已实现；R4 destructive settlement、R5完整确认UI与R6证据仍是tag blocker，历史v1/v2/v3/v4均不存在adapter。
- 用户或运维者应能看到 peer 连接是 configured、connected、reconnecting、unauthorized 还是 disabled。
- `/api/node/role` 的 P2P 摘要可用于只读诊断：展示 peer label、peer/repo id、连接状态、attempt/handshake 计数与 last error code，但不暴露 token env 内容或 token material。
- 重复 peer label 只影响显示，不得导致 `/api/node/role` 中不同 peer 的连接状态、attempt 或 last error 互相覆盖。
- 重复或同长度 peer label 也不得让不同 peer 共用相同 retry jitter 输入；重连抖动应从 peer identity tuple 派生。
- 重复的静态 peer identity tuple（`peer_id + repo_id + ws_url`）应被配置加载拒绝；同一个 tuple 不能对应多个诊断 entry。
- 普通重连尝试不应清空上一条 last error code；只有连接/同步成功或配置重新初始化后，诊断面才应清除它。
- 静态 peer 配置中的 `peer_id` 是 expected authenticated peer identity，不是显示 label；配置加载应拒绝 `peer-b` 这类 human label，并要求使用启动日志中的 canonical peer id。握手返回的 peer id 不一致时必须拒绝连接。
- FullPeer connector 必须验证对端 `SyncHello` 的 pubkey、peer id 与 signature；无效签名或 pubkey 无法推出声明 peer id 时必须拒绝连接。
- 同一个 FullPeer WebSocket exchange 中重复出现的 `SyncHello` 必须被拒绝并在诊断中保留 `duplicate_sync_hello`；重连应表现为新的连接与新的握手，而不是在已认证 exchange 内重置 source 集合。
- `peer_id` mismatch 属于确定性身份/配置错误，不应作为普通断线持续重连；诊断中应保留 last error code。
- 静态 `repo_id` / `ws_url` 无效或 outbound token env 缺失、为空、无法形成合法 `Authorization` header 时，也应停在 error/unauthorized 诊断态，而不是持续重连。
- 普通 FullPeer 断线重连应使用 `1s -> 2s -> 4s -> 8s -> 16s -> 30s` 的指数 backoff；
  `connect_interval_ms` 只控制成功 exchange 后的下一轮连接间隔，不能把首次失败重试推迟到默认 5s。
- FullPeer 收到的 request / snapshot request 只能请求本次 handshake diff 中本端向对端声明可发送的 source；请求未 offer 的 source 必须被拒绝，并在 connector 诊断中作为 `unoffered_source` 终止错误暴露。
- 静态 FullPeer v1 不 advertise 本机缓存的第三方 shadow source；这些 source 在没有 origin proof retention 前不可由当前节点重新证明。
- FullPeer 收到的 push / snapshot push 必须来自本端在本次 handshake 中请求过的 source；未请求的 source 必须被拒绝，并在 connector 诊断中作为 `unrequested_source` 终止错误暴露。
- 已请求的 push / snapshot push 只能按 authenticated peer 或有效 source proof 写入对应 shadow；伪造另一个 source peer 的 payload 必须被拒绝，并在 connector 诊断中作为 `source_proof_rejected` 终止错误暴露。
- source proof 生成端也必须拒绝错 key 签名，避免生成只能由接收端再拒绝的自失效 payload。
- FullPeer connector 与普通 Server WS sync handler 必须复用 core 的 source attribution/proof 校验规则，避免两条入站路径对同一 payload 给出不同结论。
- FullPeer exchange 的空闲期只由已经通过校验的 sync frame 推进；每 5 秒的 host-local
  `SystemMetrics`、WebSocket Ping/Pong 或其它非 sync 消息不得让一个已无同步进展的 exchange
  永久占住 connector。`SystemMetrics` 不应投递给 FullPeer，即使意外收到也只能有界忽略。
- peer A 通过 Source Control commit 确认的本地投影变更，应在下一次 FullPeer handshake/diff 后出现在 peer B 的 peer A shadow 中；peer B 本地 branch 仍保持不变，直到用户显式 merge/import。
- Mesh v1 不做自动发现、NAT 穿透或自动拓扑修复。

### 7. Shadow 与显式合并边界

- 远端 peer 写入成功同步后，必须先落到该 peer 的 shadow repo。
- 本地当前 branch 不得因为“同步成功”而被隐式污染。
- 用户必须通过显式 merge/import 流程把远端 shadow 内容合并到本地 branch。
- 断线重连后应重新握手并对齐 vector；对齐成功只说明 shadow 可读，不代表自动合并完成。
- 同一 peer 的事实若出现序号缺失，状态必须明确进入同步错误/重试；后续事实不得提前出现在 shadow 或本地投影。缺失事实恢复后，重试才能继续推进。
- `MergeAnchor` 与内容/结构事实属于同一 source 日志连续序列；同步端必须保存它以供审计和后续 merge checkpoint 验证，但 anchor 本身不得直接改变 shadow Markdown/tree 展示。
- Manual 模式跨多帧暂存时必须受累计 payload、fact 与编码字节上限保护；超过上限应明确报告 `sync_resource_limit`，并保留此前已暂存且尚未确认的全部事实。
- 用户确认 Manual 合并后，解密、连续性验证或 shadow 原子写入任一步失败都必须保留完整待确认队列，便于修复来源后重试或显式丢弃。
- 新握手或 outbound transfer 生成响应时不得复制 Manual 待确认队列；该队列始终留在当前 repo 的 registry engine 中。

## Operation 示例

- Repo-scoped sync handshake 原子操作示例见 `docs/features/operations/net_sync_handshake.md`。
- 该示例将 runtime 握手拆为恢复当前 repo runtime、发送 `SyncHello`、接收 `SyncHello Ack`、接收 `WriteReady` 四段。
- Repo-scoped sync transfer 原子操作示例见 `docs/features/operations/net_sync_transfer.md`。
- 该示例将传输链拆为请求缺失增量、接收 `SyncPush`、请求 snapshot fallback、接收 `SyncPushSnapshot` 四段。
- Repo-scoped key exchange 原子操作示例见 `docs/features/operations/net_key_exchange.md`。
- 该示例将 key 获取拆为发送 `RequestKey`、接收 `KeyProvide`、接收 `KeyDenied` 三段。

## 非目标

- 当前阶段不要求 Web 端离线可写。
- 当前阶段不要求浏览器持有完整 ledger。
- 当前阶段不通过显示层直接操控同步核心逻辑。
- 当前阶段不要求 P2P 自动发现、NAT 穿透、自动 local merge 或移动端后台长时同步。
- 当前阶段不提供压缩或分块 full snapshot；超过资源上限时明确失败。
- 独立 `deve serve` 收到 Unix SIGTERM/SIGINT 或等价平台终止事件时，会先关闭 HTTP/WebSocket transport，再有界清理后台任务、repo lifecycle 与 watcher；Docker stop 不绕过正常 runtime cleanup。

## Chrome MCP 验收实例

### NET-FEAT-01: 初次连接与状态可见性

前置条件：

- 服务端已启动，浏览器打开应用首页。

步骤：

1. 等待页面完成初始加载。
2. 观察状态栏、repo 内容与文档树。

期望结果：

- 页面显示已连接状态。
- 当前 repo 的树与文档可见。
- 没有误导性的断连提示。

### NET-FEAT-02: 断连与重连

前置条件：

- 页面已连上服务端，当前处于可编辑 repo。

步骤：

1. 模拟后端暂时不可达。
2. 观察页面状态变化。
3. 恢复服务端可达。

期望结果：

- 页面进入明确的重连/受限状态。
- 重连后状态恢复，不需要用户手动刷新才能继续。

### NET-FEAT-03: Repo-Scoped 同步隔离

前置条件：

- 存在至少两个 repo 或本地/远端两种 scope。

步骤：

1. 在当前 repo 观察同步状态。
2. 切换到另一个 repo 或远端分支。
3. 再切回原 repo。

期望结果：

- 同步状态始终跟随当前 repo scope。
- 不出现跨 repo 的脏状态继承。

### NET-FEAT-04: 多服务端 Mesh Shadow 可见

前置条件：

- 两个服务端使用同一 `RepoId` 与静态 peer 配置启动。

步骤：

1. 在 peer A 的本地 branch 创建或编辑文档。
2. 等待 peer B 的 mesh 状态进入 connected。
3. 在 peer B 查看来自 peer A 的 shadow 内容。
4. 在 peer B 执行显式 merge/import，再查看本地 branch。

期望结果：

- peer B 可以看到 peer A 的 shadow 更新。
- 显式 merge 前，peer B 的本地 branch 不被自动修改。
- 断线重连后状态重新进入 connected，vector 对齐不要求刷新页面。

### NET-FEAT-05: Peer 序列缺口阻塞与恢复

前置条件：

- 两个服务端已完成 mesh handshake，测试入口可故意遗漏 peer A 的某条事实。

步骤：

1. 让 peer A 连续产生多文档 content/structure facts。
2. 向 peer B 投递 N+1 但遗漏 N。
3. 观察 peer B 的同步诊断与 shadow 内容。
4. 恢复 N 并触发重试。

期望结果：

- peer B 报告 expected/observed/source/repo 范围的连续性错误。
- N+1 不会提前进入 shadow、vector 或用户投影。
- N 恢复后按序收敛，local branch 仍需显式 merge。


# 08_ui_design.md - 界面与控件体验篇

本章描述通用 UI 与多端壳层体验。

## 功能目标

无论在 Web、Desktop 还是 Mobile，用户都应获得一致的核心控制入口与清晰的交互反馈。

本章关注的是：

- 用户能看到什么界面结构
- 用户可以通过哪些控件完成哪些动作
- 控件如何触发应用控制，而不是直接改写底层真相

## 功能项

### 1. 主工作台

- 主界面应提供稳定的工作台布局：
  - Activity Bar / 导航入口
  - Sidebar / 功能面板
  - Editor / 主内容区
  - Bottom / Status 区

### 2. 控件与命令的一致性

- 关键能力应同时能通过控件和命令入口触发。
- 控件点击结果必须稳定，不应出现“点了没反应”或“误触发别的动作”。
- Explorer 的创建 `+` 与文档行 `...` 操作在所有端持续可见；hover 只提供视觉反馈。
- overlay/sheet 必须提供显式 `×`，并与外部点击、手势和 Escape 使用同一个关闭行为。

### 3. Web / Desktop / Mobile 壳层

- Web、Desktop、Mobile 可以有不同的壳层布局，但核心能力应一致。
- Mobile 的 drawer、top bar、bottom bar 必须服务于核心工作流，而不是引入额外状态混乱。

### 4. Source Control / External Changes / Remote Import / Explorer / Search 等核心控件

- 主侧栏功能切换必须稳定。
- `More(...)`、drawer、sheet、sidebar 切换必须语义清晰。
- 只读、错误、加载、重连等状态必须有明确可见提示。
- Source Control、External Changes 与 Remote Import 必须是三个同级入口；Remote Import review 不得
  伪装成 Source Control notice，也不得先覆盖 workspace 再进入 External Changes。
- 原子操作示例：[`operations/search_query.md`](./operations/search_query.md)

### 5. 薄显示层原则

- 控件只负责发出用户意图，不应直接操纵业务真相。
- 同一个用户动作，在不同端上应尽量收敛到同一条 application/control 路径。
- Remote Import UI 只渲染 backend-generated label、typed state/blocker/diff，并发送 whole-session
  intent；不解析 detail，不计算 diff/blocker，不持有 manifest/blob/Ledger authority。
- Web runtime 共享 request/state 类型应归属于 runtime/domain contract；`use_core` 只能作为 application-control composition root 重新导出这些类型，不得让 `runtime/*_client` 反向依赖 `hooks/use_core` 内部模块。Editor/sync 等 runtime 消费端也应直接使用 `runtime/domain` 的共享类型，而不是经由 `use_core` re-export 取回 domain state；AI backend fallback hook 应接收明确的 runtime/domain 信号而不是 import `use_core` context；repo/scope 稳定性 helper 归属于 `runtime/scope_client`，Editor/sync/chat 以及 `hooks/use_core` 之外的 hook 消费端不应直接 import `hooks/use_core::callbacks_scope`。

## 非目标

- 当前阶段不追求显示层堆叠复杂特效来替代核心控制逻辑。
- 当前阶段不允许页面组件各自维护一套独立业务真相。

## Chrome MCP 验收实例

### UI-FEAT-01: 主工作台可达性

前置条件：

- 打开应用首页。

步骤：

1. 观察 Activity Bar、Sidebar、Editor、Bottom 区。
2. 打开一个文档。
3. 切换 Source Control、External Changes、Remote Import 与 Explorer。

期望结果：

- 主工作台结构稳定。
- 用户能明确理解当前所在区域与控制入口。

### UI-FEAT-02: 控件触发语义正确

前置条件：

- 页面已进入主工作流。

步骤：

1. 点击 `More(...)`、切换主要面板、打开 drawer 或菜单。
2. 观察菜单项点击是否触发预期行为。
3. 观察 `Pin/Unpin`、关闭按钮、切换按钮的语义是否独立。

期望结果：

- 每个控件只做自己应做的事情。
- 不出现“点击项实际上改了别的状态”的情况。

### UI-FEAT-03: Mobile 壳层一致性

前置条件：

- 用移动端视口打开页面。

步骤：

1. 打开左/右 drawer。
2. 切换核心面板。
3. 打开并关闭 Outline、Source Control、External Changes、Remote Import、Search 等入口。

期望结果：

- Mobile 壳层服务于同一套核心工作流。
- 关键控件可达、可关闭、不会互相冲突。


# 13_settings.md - 设置体验篇

本章描述设置界面的分组、即时反馈和当前有效配置的用户体验。

原子操作示例：[`operations/settings_update.md`](./operations/settings_update.md)

细粒度操作链：
[`settings_surface_open.md`](./operations/settings_surface_open.md),
[`settings_value_mutation.md`](./operations/settings_value_mutation.md),
[`settings_persistence_apply.md`](./operations/settings_persistence_apply.md),
[`settings_feedback_render.md`](./operations/settings_feedback_render.md),
[`locale_surface_switch.md`](./operations/locale_surface_switch.md)

## 功能目标

- 用户应能找到主要设置入口。
- 设置变更后应得到可见反馈。
- 已生效设置与未来预留项应清楚区分。

## 功能项

### 1. 设置分组

- 设置项应按主题分组展示，如界面、语言、编辑体验、运行模式等。
- 当前 v1 分组至少覆盖主题、自动换行、编辑器密度、最大文档标签页数、语言、同步模式、AI 后端、AI Chat 面板可见性、native Backend 与运行诊断入口。
- 用户不应在设置中迷失于无结构的长列表。
- 细粒度来源链：[`settings_env_defaults.md`](./operations/settings_env_defaults.md)、[`settings_file_config.md`](./operations/settings_file_config.md)、[`settings_ui_preferences.md`](./operations/settings_ui_preferences.md)、[`settings_runtime_feedback.md`](./operations/settings_runtime_feedback.md)

### 2. 即时反馈

- 修改主题、语言、面板显示等设置后，界面应出现即时变化。
- 浏览器本地主题与编辑器基础偏好应通过根节点标记、可见按钮状态、编辑器 chrome（含行号 gutter）或数字输入反馈；不得写入 repo authority。
- 最大文档标签页数是本地 UI 偏好，只限制 Markdown 文档标签页自动淘汰，不限制 Diff 标签页，也不持久化打开文档列表；该数字输入必须在 blur / Enter / change 时提交，输入两位数的中间过程不应触发临时淘汰。
- AI Chat 面板可见性是本地 UI 偏好；关闭后应同时移除 Chat 面板和桌面 Chat 分界线，不应改变 AI 后端配置。
- Backend section 在普通浏览器和 RemoteBrowser 中必须显示 native-only unavailable；只有 typed bundled-local capability 存在时才可校验并保存 Remote Backend。Remote URL 未经 native node-role 校验成功不能保存，校验中/失败/成功都应有可见反馈。
- Native AI Provider section 通过 authenticated server API 展示 provider、Base URL、model、max tokens、
  key 是否已配置及配置来源。API key 输入是 write-only password；空白保存保留旧 key，清除必须使用独立
  显式控制。清除控制先进入可撤销的“保存时清除”状态，只有保存成功后才显示已删除，关闭 Settings 不得
  暗示服务端 key 已改变。环境变量管理时整个 section 只读并显示“由部署环境管理”；UI-managed 保存后只
  显示脱敏终态。失败时只显示固定、本地化的可恢复提示；未知响应统一显示“暂不可用”，不展示或透传
  server/runtime 诊断文本。
- 切回 Local Backend 是 native-owned lifecycle 操作，不属于 Web Settings。Desktop 原生菜单/托盘保存 host-local preference 并重启壳层；Mobile 的 Android/iOS 平台原生控件交给 native coordinator 销毁远端 WebView并建立新的 embedded runtime。该操作不写浏览器 localStorage、不写 `config.toml`、不保存或复用远端 session/token。
- Settings 模态框只保留右上角关闭按钮；底部不应再渲染大号关闭按钮。
- 设置不应表现为“点了没反应”。

### 3. 当前有效 vs 预留能力

- 当前真实可用的设置应清楚标记并生效。
- 预留或未来能力不应伪装成已经完成。
- 运行时配置写入口应复用 plan 中的类型与范围约束；例如 `p2p.connect_interval_ms = 0` 这类会破坏重连节流语义的值必须被拒绝，不能写入 `config.toml` 后再依赖运行时兜底。
- `repo_creation_projection_base` 是zero-repo host创建首个repo时的可选host配置，不要求首发Settings UI直接编辑。缺失时server仍可运行，Create界面只渲染backend的`REPO_CREATION_PROJECTION_BASE_REQUIRED`提示，不得猜测默认目录。

## 非目标

- 当前阶段不要求所有工程内部参数都暴露到用户设置界面。
- 当前阶段不允许设置页直接操控 authority 真相或绕过 runtime。
- 当前阶段不提供 arbitrary provider headers、浏览器 secret storage 或 project-root `.env` writer。

## Chrome MCP 验收实例

### SETTINGS-FEAT-01: 设置可见且有反馈

前置条件：

- 打开应用主界面。

步骤：

1. 打开 Settings。
2. 修改语言、主题或面板显示类设置。
3. 观察界面变化。
4. 检查 Backend section：普通浏览器应显示 native-only unavailable；native shell 中 remote URL 必须校验成功后才能保存。
5. 检查预留项是否被明确区分。
6. 通过 `AI: Settings` 打开同一 Settings surface；验证三种 provider 可选、key 不回显、保存反馈与
   environment-managed 只读状态。

期望结果：

- 设置入口清晰可达。
- 已生效设置有即时反馈。
- native Backend 选择不会伪装成 server-backed Settings API 或 browser-local preference。
- 预留项不会误导成已完成能力。


# 00_schema.md - User Operation 粒度标准

本目录定义面向架构蓝图的最小用户操作单元。目标不是罗列功能，而是精确描述“用户做了哪一步动作，这一步动作触发了哪条响应流”。

## 0. 权威关系

- `docs/plan/` 是系统蓝图的权威源。
- `docs/features/operations/` 必须与 plan 最终构成严格双射。
- 实现也必须与 plan 最终构成严格双射；若实现落后，以 plan 为准。
- operation 文档的职责是把 plan 中的能力拆成可观察、可追踪的原子用户动作，而不是用实现反推需求。

## 1. 建模单位

- 一个文件描述一组紧密相关的 user operations，例如“登录流”。
- 一个 operation 必须是用户可直接执行的单一步骤，不能再包含多个独立意图。
- `login`、`open settings`、`edit doc` 这类词通常太粗；应拆成输入、点击、提交、确认、关闭、跳转等原子动作。

## 2. 四层主骨架

每个 operation 都必须能映射到四层 canonical call architecture：

1. `User Operation`
2. `Instruction Interface`
3. `Flow Coordination`
4. `Execution Domain`

要求：

- 第一层只写用户动作，不写 CLI / Palette / Slash 这类入口类别。
- 入口类别属于 `surface` 或 `trigger` 属性，不属于层级节点名。
- 第二层写 handler、callback、command runner、form action、request sender；它负责把动作接成标准化内部指令。
- 第三层写承接该 flow 的协调模块；它负责组织步骤、推进状态、协调错误与后续任务。
- 第四层写最终收束到的 capability / authority / runtime domain。

补充：

- `Object Plane` 不是第五个主调用层，而是被多个 execution domain 共同读写的对象平面。
- `Ownership Axis` 不是主层级；它只表达模块或执行域长期归属到哪个根域。

## 3. 何时算一个合格 operation

一个 operation 必须同时满足：

- 用户可以独立执行。
- 执行完成后系统状态发生可观察变化。
- 能指出唯一主响应入口。
- 能写出至少一条稳定的 acceptance 检查。

不满足以上条件时，不应单独建模。

## 4. 文件模板

```md
# <domain>_<flow>.md

## Metadata
- Flow ID:
- Domain:
- Related Feature Chapters:
- Related Acceptance Cases:

## Operations
### op.<id>
- Name:
- Surface:
- Trigger:
- Preconditions:
- Immediate Result:
- Application Entry:

## Response Flows
### op.<id>
1. User Operation:
2. Instruction Interface:
3. Flow Coordination:
4. Execution Domains:

## Notes
- 仅记录用户可见行为与可追踪流向。
```

## 5. 命名规则

- `op.<domain>.<flow>.<verb>`
- 动词优先：`type-username`、`submit-login`、`open-palette`
- 避免 UI 文案耦合；名称要表达动作本身，而不是按钮皮肤。
- 若同一动作有多个 surface，用同一 operation，额外声明多个 trigger。

## 6. 与现有 docs 的关系

- `docs/features/*.md` 保留章节总览与用户体验描述。
- `docs/features/operations/*.md` 提供原子操作定义，作为架构图第一层与 plan-to-code 双射检查的数据源。
- `docs/acceptance-cases/*.md` 继续负责验收断言，不替代 operation 定义。
- `docs/plan/*.md` 继续负责 runtime contract，不下沉到 user-op 文案。

## 7. 双射要求

- 每个 operation flow 必须能追溯到至少一个明确的 plan chapter。
- 每个 plan 中声明的用户可见操作，最终都必须能在 operation 文档中找到唯一对应流。
- 不允许长期存在“plan 有、operation 没有”或“operation 有、plan 没有”的状态。
- 若某条 operation 尚未落地，文档应保留该 operation，并在 overview / diff 中显式标记缺口，而不是删除 blueprint。

## 8. 对象与归属

- 若一个 flow 会同时触达多个对象，应在 `Notes` 中明确主要对象，例如 `doc::content`、`pending_local_edit`、`confirmed_op`、`repo::scope`。
- 若一个 flow 同时落到多个 execution domain，应保留全部主落点，不得为了图干净而省略真实执行域。
- ownership 归属只用于表达长期责任边界，不得替代主调用层。


# 04_storage.md - 存储与恢复体验篇

本章描述用户可感知的保存、恢复、重建与存储异常行为。

## 功能目标

- 用户需要知道“什么时候改动真正保存成功”。
- 用户需要知道工作区异常时系统会如何恢复。
- 用户不应被误导为“文件看起来变了就等于已确认写入”。

## 功能项

### 1. 已确认保存

- 文档写入只有在系统确认后才算真正保存成功。
- 已确认写入在重新打开文档或刷新页面后仍应存在。
- 原子操作示例：[`operations/doc_edit_confirmed_op.md`](./operations/doc_edit_confirmed_op.md)

### 2. 工作区偏差

- 外部编辑器或文件系统导致的偏差，应以工作区变更形式出现。
- 用户应能区分“工作区有变化”和“已经提交到权威状态”。
- `.deveignore` 命中的外部路径不应由 watcher/scan 加入工作区变更列表，即使它们在 watcher 启动前已存在或由目录事件触发了扫描。
- 外部整目录删除与原子替换完成后，External Changes 应自动刷新到最终 pending 状态；
  这类刷新不代表变更已经写入 Ledger。

### 3. 异常恢复

- projection、workspace 或局部缓存异常时，系统应优先从权威状态重建。
- 用户不应因局部故障而看到静默丢失的数据。

### 4. 损坏与降级

- 某个 repo 损坏时，应进入明确的降级或恢复路径。
- 其它健康 repo 不应被一起拖死。
- Projection Workspace 路径若包含绝对路径、遍历段、空段、Windows 非规范尾随点/空格、内部 `.git` / `.notegit` 段，或已有符号链接 / junction 指向该 repo workspace 外部，保存、重建与 materialize 必须明确失败；系统不得在 workspace 外创建、覆盖或删除文件，Ledger 中已确认的 authority facts 保持可用于 repair。
- 缺失 ledger entry 格式信封、缺失 redb schema version 或 schema version 不匹配时，系统应明确报告该 repo 需要 reset / repair / migration，不应猜测旧格式继续打开。
- 对明确选择的 schema v2 开发库，用户可以在服务停止时运行 `deve export --allow-legacy-v2` 做只读 JSON/Markdown 导出；该入口不会打开正常写入、同步或 repair authority。
- workspace ingestion failure 与 repo/projection 损坏是两类不同状态。前者只使当前进程无法可靠接收该 repo 的外部文件变化：该 repo 保持只读可见，Ledger inspect/export 与诊断仍可用，不能被显示为 `DegradedProjection`。
- 多 repo server 中，一个 repo 的 workspace ingestion failure 不应关闭其它已 mounted repo；健康 repo 继续可写。零 local repo时watcher expected=0且host以healthy `NoScope`运行；存在local repo但零个Mounted时host保持degraded/readonly、diagnostic与Create可用。只有typed host-fatal才导致启动失败。
- 运行期 workspace ingestion failure 的首版恢复方式是重启服务；产品不提供 watcher restart endpoint，也不要求用户理解 backend/thread 细节。
- owned watcher 关闭时先停止并 join backend producer；已开始的 dispatch 完成后丢弃尚未消费的 hint，再按启动时的 exact RepoId 与 canonical root 做一次 final full reconcile，并最多发送一次 typed refresh。关闭返回后不得再产生 callback 或 pending candidate；stop/final-scan 失败只作为 typed primary/cleanup 诊断，不覆盖既有 worker 首因。

### 5. 工作区摄取健康与写入阻断

- `/api/node/role` 可以公开 `healthy / transitioning / degraded / unknown` 的 aggregate workspace ingestion health，以及 expected/running/unavailable 数量。
- aggregate 不显示 repo 名、RepoId、路径、generation 或失败原因；具体失败详情只用于 operator logs。
- 依赖当前 workspace 状态的 editor、Docs、External Changes、Source Control、merge、Remote Import Apply 与 plugin writer，在当前 repo 未 mounted 时统一返回本地化的“工作区变更暂时不可用”；Remote Import Prepare/Review 不写 workspace，不受 mount gate 阻断。
- Ledger 已提交但 Projection/workspace writeback 失败时，该 repo 跨重启保持
  `DegradedProjection`；只有后端完成精确 repair 并清除 active fault 后才恢复。
  历史 Remote Import `Degraded` receipt 不会因后续 repair 被改写为 `Written`。
- 纯读、Ledger inspect/export、remote shadow ingest 与 offline repair/export/diagnostic 不受该 blocker 影响。
- 前端只渲染后端 typed code 与 aggregate health，不解析自然语言 detail，也不自行判断何时重启或恢复写权限。

## 非目标

- 当前阶段不把 Projection Workspace 当作唯一权威真相。
- 当前阶段不允许未确认写入被显示层静默“算作成功”。

## Chrome MCP 验收实例

### STORAGE-FEAT-01: 已确认写入可复现

前置条件：

- 打开一个可写文档。

步骤：

1. 输入一段新文本。
2. 等待状态恢复到已确认。
3. 刷新页面并重新打开文档。

期望结果：

- 刷新后内容仍然存在。
- 不出现“看起来写了但实际没存”的情况。

### STORAGE-FEAT-02: 未确认写入不会被误判为成功

前置条件：

- 制造一次写入失败或显式 reject 场景。

步骤：

1. 编辑文档。
2. 观察 pending / error 状态。
3. 尝试离开当前文档。

期望结果：

- 系统明确说明该写入未确认。
- 不会把失败写入继续显示为“还在等待成功”。

### STORAGE-FEAT-03: 损坏 Repo 隔离

前置条件：

- 存在一个损坏 repo 和一个健康 repo。
- 损坏 repo 可表现为无版本 ledger entry 或无 redb schema version 的开发期旧库。

步骤：

1. 启动应用。
2. 观察默认进入的 repo 与文件树。
3. 切换到健康 repo 并打开文档。

期望结果：

- 健康 repo 正常可用。
- 损坏 repo 不会把整个应用拖入不可用状态。

### STORAGE-FEAT-04: 忽略文件不经 watcher 进入工作区变更

前置条件：

- repo 的 Projection Workspace 根目录包含 `.deveignore`，规则匹配该 repo 下的 Markdown 路径。

步骤：

1. 在 watcher 启动前创建一个被忽略的 Markdown 文件。
2. 启动应用或 watcher。
3. 再创建另一个同样被忽略的 Markdown 文件。
4. 打开 Source Control / 工作区变更列表。

期望结果：

- 两个 ignored 文件都不出现在 pending / staged / committed 变化中。
- 文件树不把 ignored 文件当作可同步笔记。

### STORAGE-FEAT-05: 外部目录删除刷新 External Changes

前置条件：

- repo 中存在一个包含多个已确认 Markdown 的目录；External Changes 面板已打开。

步骤：

1. 在外部文件管理器或终端中删除该目录。
2. 等待 watcher debounce 完成。
3. 观察当前 repo 的 External Changes 变更列表。

期望结果：

- 目录内已跟踪 Markdown 自动显示为待确认删除，无需另一个文件事件触发刷新。
- Ledger 在用户显式 Apply / Commit 前不增加对应删除事实。
- 临时 access/open 目录事件不会产生虚假的 External Changes 刷新。

### STORAGE-FEAT-06: Repo-local workspace ingestion 故障隔离

前置条件：

- server 同时管理两个健康 local repo，其中 Repo A 的 watcher 可注入 terminal failure，Repo B 保持 Mounted。

步骤：

1. 在 Repo A 触发 watcher failure，并尝试编辑、创建文档和执行 External Changes mutation。
2. 在 Repo A 打开文档、读取历史或执行只读诊断。
3. 切换到 Repo B，编辑并确认一项变更。

期望结果：

- Repo A 的新 workspace-dependent mutation 统一显示“工作区变更暂时不可用”，且没有副作用；只读能力仍可使用。
- Repo B 继续正常可写，不被 Repo A 故障拖死。
- UI 不展示 Repo A 的路径、generation 或 watcher failure detail，也不把它标成 projection 损坏。

补充 host/runtime 验收：

- bootstrap 完成后，零个 local repo 是 healthy `NoScope`；存在 local repo 但零个 Mounted 时 server 仍提供只读、诊断与 Create。只有 typed supervisor/runtime host-fatal 才清理已启动 handle 并非零退出。
- supervisor invariant、generation corruption、thread/resource exhaustion 或 runtime coordination failure 等 typed host-fatal 必须全量回滚已启动 watcher 并终止 server；不得通过字符串匹配扩大或缩小 host-fatal 集合。
- server 已运行后即使所有 watcher 后续均 Failed，也必须保留只读与诊断入口，并把 aggregate ingestion health 投影为 degraded；不得因 repo-local terminal failure 退出整个进程。

### STORAGE-FEAT-07: Aggregate ingestion health 是薄前端投影

前置条件：

- `/api/node/role` 返回至少一个 unavailable repo 的 aggregate health。

步骤：

1. 打开应用并观察 workspace ingestion blocker/health surface。
2. 捕获 `/api/node/role` 响应。
3. 检查页面 console 与 network response。

期望结果：

- 页面按 typed status/code 显示本地化只读提示与“重启服务”恢复指引。
- node-role 只包含 status/expected/running/unavailable aggregate，不泄漏 repo identity、路径或失败详情。
- 前端没有解析 detail、调用 restart endpoint 或执行业务恢复判断。


# 14_tech_stack.md - 支持矩阵体验篇

本章从产品视角描述当前支持的平台、运行边界与性能预算对用户的实际影响。

原子操作示例：[`operations/tech_stack_runtime_budget.md`](./operations/tech_stack_runtime_budget.md)

细粒度操作链：
[`tech_stack_dependency_policy.md`](./operations/tech_stack_dependency_policy.md),
[`tech_stack_runtime_budget_check.md`](./operations/tech_stack_runtime_budget_check.md),
[`tech_stack_platform_release_channel.md`](./operations/tech_stack_platform_release_channel.md)

## 功能目标

- 用户或部署者应明确知道当前主要支持哪些端。
- 用户应理解低配环境下哪些能力会收敛或不可用。

## 功能项

### 1. 当前主要支持端

- Web 是当前最直接可见的交付形态。
- CLI / Docker / Server 是系统控制与部署面的一部分。
- Desktop / Android / 后续 iOS 属于多端支持矩阵，但阶段成熟度可能不同。
- Mobile 平台 bridge 依赖仅在对应 Android/iOS target 且启用 `native-packaging` 时进入构建；默认 Mobile skeleton 不携带 JNI、Objective-C 或 Tauri packaging runtime。

### 2. 资源预算的可感知影响

- 低配环境下，用户可能看不到某些重能力或高级扩展。
- 核心功能必须优先保持稳定，而不是堆叠高消耗特性。
- 原子操作示例：[`operations/search_query.md`](./operations/search_query.md)

### 3. 兼容边界

- 产品应清楚区分“当前已稳定支持”和“未来计划支持”。
- 不应让未完成平台被误导成已正式可用。
- 开发、CI、Docker 与 native package gate 统一使用根 `rust-toolchain.toml` 钉住的 Rust 1.97.0；Cargo workspace MSRV 为 1.97，任一入口漂移必须由 release baseline fail-closed。
- Git ecosystem bridge 稳定边界是 CLI status/export/import/push 与 Web CLI-only notices；可点击 Git mirror repair UI 不得被描述为已完成。
- Git repair UI 后续边界必须保持 `.notegit` / ledger authority，`.git` 只作为 projection mirror；任何写 Git 的路径都必须显式、可审计、可失败关闭。

### 4. 自动验收与 Smoke 的关系

- 验收矩阵描述每个功能或发布旅程需要什么证据；它不是 smoke 脚本，也不会仅凭路径存在就声称功能已通过。
- Smoke 是 producer 的一种，负责在 Docker、真实浏览器、Desktop WebView 或 Android emulator/设备上执行一条具体业务旅程。
- Rust `deve_baseline acceptance-run` 根据 producer registry 选择并执行适用 evidence：`ci` 层运行明确绑定的 test/script 且不伪造 receipts，runtime 层生成绑定 HEAD、平台、surface/mode、producer contract 与完整 execution evidence 集合的 receipts；`acceptance-collect` 只聚合完整且同源的 receipt group，不修改产品数据或业务 authority。
- Windows 可以完整驱动 Android emulator 的 LocalBackend/RemoteBrowser lifecycle；最终可写结论仍由 emulator 内的 WebView provider 与 non-extractable Ed25519 WebCrypto probe 决定。
- “矩阵结构完整”“producer 已登记”“当前宿主 smoke 通过”“跨平台 tag-ready”是四个不同结论，界面和发布说明不得混用。

## 非目标

- 当前阶段不要求所有平台具备完全一致的壳层体验。
- 当前阶段不允许以重依赖堆叠来替代核心功能稳定性。
- 当前阶段不允许用后台自动 Git writer 替代显式 CLI/手动确认式 repair。
- 当前阶段不允许把结构 checker、脚本 exit 0 或不合格 Android WebView 的只读负向结果描述为完整业务验收通过。

## Chrome MCP 验收实例

### STACK-FEAT-01: 支持矩阵边界可感知

前置条件：

- 在 Web 端打开应用。

步骤：

1. 查看首页、设置或相关文档入口中是否明确当前运行形态。
2. 检查是否存在把未来平台能力误导为当前已完成的入口。

期望结果：

- 当前支持边界清楚。
- 未完成平台或能力不会伪装成正式可用。


# 11_i18n.md - 多语言体验篇

本章描述界面语言、错误文案和语言切换的用户体验。

原子操作示例：[`operations/i18n_locale_error.md`](./operations/i18n_locale_error.md)

细粒度操作链：
[`locale_surface_switch.md`](./operations/locale_surface_switch.md),
[`i18n_locale_selection.md`](./operations/i18n_locale_selection.md),
[`i18n_error_mapping.md`](./operations/i18n_error_mapping.md),
[`i18n_localized_formatting.md`](./operations/i18n_localized_formatting.md),
[`i18n_hardcoded_audit.md`](./operations/i18n_hardcoded_audit.md)

## 功能目标

- 用户应能在支持语言之间切换界面。
- 错误提示、状态提示和核心控件文案应保持一致与可理解。

## 功能项

### 1. 语言切换

- 用户可以切换当前界面语言。
- 切换后主要界面文案应立即更新。

### 2. 文案覆盖

- 核心工作流中的标题、按钮、状态、错误提示应有一致语言覆盖。
- 登录页作为认证入口，其标题、输入标签、按钮和认证错误提示也属于核心文案覆盖范围。
- 顶部 Header、底部状态栏与移动端 footer 对同一连接/同步状态应复用同一 i18n 文案来源。
- ownership-aware 移除 repo 的 destructive confirmation 必须明确说明：本机
  Ledger/Deve runtime 会永久删除且当前无受支持的 Ledger restore，workspace
  文件与 `.git` 保留。该文案必须来自显式 `remove_irreversible_warning` catalog key，
  不得由Web硬编码或拼接；不得翻译成“仅从列表移除”或“删除全部数据”。
- removal preview、confirmation expiry/stale、typed blocker、`NoScope`与首次Create缺projection base
  必须使用backend code/state对应的i18n key；前端不得解析path、manifest或detail生成控制文案。
- 状态栏加载中与加载进度文案应通过统一 i18n facade 输出，窄屏 compact 文案也应随语言切换。
- Dashboard 的运行时间、存储大小、CPU 百分比与内存数值应通过 i18n/formatting facade 输出，避免组件内手写单位格式。
- 不应出现大面积中英混杂或遗漏键。

### 3. 错误语义一致

- 同一类错误在不同位置应保持语义一致。
- 用户看到的是可理解文案，而不是后端内部错误码。
- workspace ingestion unavailable 在 HTTP、editor WS 与其它 WS mutation 中必须映射为同一能力级本地化文案；前端不得展示或解析 backend detail 来判断可写性。
- workspace ingestion health 的 healthy/transitioning/degraded/unknown 状态与“重启服务”恢复指引必须来自统一 i18n facade，不得在组件内硬编码 watcher/backend 术语。
- Remote Projection push 与 Remote Import 的 locator/provider/session/stale/blocker/limit/apply/cleanup
  错误必须按 `REMOTE_PROJECTION_*` / `REMOTE_IMPORT_*` code 映射；同一 code 在 Command Palette、
  sidebar review、diff 与 receipt notice 中语义一致。
- Remote Import UI 不显示或解析 backend raw detail，也不把 provider、watcher、blob、digest 等内部术语
  拼成用户恢复策略。Apply receipt 的 Pending/Written/Degraded outcome 必须使用后端 typed 状态：Pending
  与 Degraded 都明确说明 Ledger 已提交，不能渲染成可重试 Apply。Apply 未 Mounted 继续复用 workspace
  ingestion unavailable 文案。
- Native AI Provider Settings 失败必须映射为固定、本地化提示；环境管理、revision 冲突、非法设置与暂不可用
  的语义不得依赖或展示 server/runtime 诊断文本，未知响应统一显示暂不可用。
- B4 已激活 typed code 映射并删除旧 Source Control notice/detail-prefix 路径；B5 在独立 Remote Import
  view 中复用同一 i18n code，不新增 raw-detail 分类。

## 非目标

- 当前阶段不要求所有历史归档文档或开发文档都本地化。
- 当前阶段不允许前端直接显示后端裸自然语言错误作为稳定协议。

## Chrome MCP 验收实例

### I18N-FEAT-01: 语言切换与错误文案

前置条件：

- 打开应用并进入主工作流。

步骤：

1. 打开 Settings 或命令入口切换语言。
2. 查看 Header、Sidebar、Source Control、Remote Import、状态栏文案。
3. 再触发一个明确错误或受限状态。

期望结果：

- 主要文案同步切换。
- 错误提示可理解且与当前语言一致。


# 09_auth.md - 登录与会话体验篇

本章描述登录、会话失效、未授权与断连的用户可见行为。

## 功能目标

- 用户应能区分登录成功、登录失败、会话失效与普通断网。
- 未授权状态不能伪装成“只是暂时重连中”。

## Operation 示例

- 原子操作建模示例见 `docs/features/operations/auth_login.md`。
- 该示例将“登录”拆为用户名输入、密码输入、提交、结果接收四个 user operations，用于支撑架构蓝图的第一层。
- 会话失效 / 未授权闭环示例见 `docs/features/operations/auth_session_unauthorized.md`。
- 该示例将“session expired / unauthorized”拆为恢复工作区、发起受保护请求、收到未授权、进入重新认证界面四个 user operations。

## 功能项

### 1. 登录与登出

- 登录成功后进入受保护工作区。
- 登录失败时显示明确失败结果。
- 登出后不应继续保留受保护写态。
- 每次登录建立独立 browser auth session；即使同一用户在同一秒内重复登录，也不得复用同一个可写 session 身份。
- Web 与 RemoteBrowser 保留真实登出；bundled LocalBackend 在尚无可靠 native session rotation/lock
  恢复路径时不显示通用“退出登录”，避免清 Cookie 后把当前本地会话留在不可恢复态。
- 登出或 session expiry 卸载工作区时，页面不得因迟到监听器、timer 或异步回调访问已销毁状态而 panic。

### 2. 会话失效

- 会话过期或被撤销时，用户应看到明确的认证失效结果。
- 写态必须被撤销。

### 3. Unauthorized vs Disconnected

- 未授权与断网必须可见区分。
- 断网可以等待重连；未授权则需要重新认证。
- 两者都不得继续沿用旧连接产生的写入就绪状态。
- 当 HTTP per-IP 限流器或登录防爆破记录的 live-IP 状态已达到安全容量时，新的 IP 请求应收到
  明确 `429`；服务不得为了接纳新来源而遗忘仍在窗口内的已有计数，也不得因攻击流量无界增长内存。

### 4. Anonymous Localhost Dev Session

- 在 `DEVE_ENV=development` 中显式开启 anonymous localhost 后，浏览器仍应获得 per-session dev cookie。
- 该 cookie 只用于本地开发会话隔离，不等同于生产 JWT；cookie value 必须由 server 以 HMAC-SHA256 签名。
- 生产环境或未显式进入 development 时设置 anonymous localhost 必须 fail-closed，不能形成生产免密登录。
- 该 cookie 与 JWT auth cookie 使用同一个 `HTTPS_ENABLED` Secure 策略；除非显式关闭，否则应带 `Secure`。
- 已登录浏览器同时携带有效 JWT 与 dev cookie 时，JWT session 必须优先；dev cookie 不能把已登录 HTTP
  请求降级成另一个 anonymous dev session。
- Source Control HTTP write grant 必须绑定到同一个 dev browser session；另一个 localhost browser/profile/script
  缺少相同且签名有效的 dev session cookie 时，不应复用该 grant。

### 5. Native RemoteBrowser 会话隔离

- Desktop/Mobile RemoteBrowser 中的正常远端登录只建立远端 browser session，不开放宿主 native IPC。
- 普通 Docker 浏览器和 RemoteBrowser 即使运行环境存在 `__TAURI_INTERNALS__`，没有 typed bundled-local
  capability 时也不得注册 backend facade。
- 远端页面不能用 IPC 切回 LocalBackend。Desktop 只能通过原生菜单/托盘恢复；Mobile 只能通过
  Android/iOS 平台原生控件交给 native coordinator 恢复，不以 Web fallback 伪装。
- 切回 LocalBackend 后必须建立新 endpoint/session/scope；远端 auth cookie 与旧 authority 不得复用。

### 6. Local CLI Proxy 隔离

- repo DB 被本机 server 持有时，`remote-import` 与 `repo remove/removal-repair` CLI 只可通过
  loopback-only `LocalCliProxyAuthority` 发送各自的typed request，不能绕锁直开DB，也不能把一个
  family的capability改作另一个family。
- CLI 使用既有 operator login/JWT authority，但把 token 仅保留在当前 process；Cookie-only、anonymous
  localhost dev session、browser Source Control grant、P2P/delegated token 都不能构造该 capability。
- CLI 先尝试取得persistent owner lock；只有lock由live server持有时才使用ledger-local
  `.host/main_port` JSON owner hint匹配`/api/node/role`的`main_port + host_peer_id + runtime_incarnation`。
  stale hint不得阻止合法offline repair，missing/mismatched hint也不得绕过live owner。读取operator password前必须完成endpoint匹配。
- capability 按 family 精确绑定：Remote Import 绑定 request/scope/session/revision，Repo Removal 绑定
  Prepare/Execute/Status/RepairPrepare/RepairApply的RepoId、preparation/request/job identity；repair token
  另绑定operator principal与server lifecycle incarnation，lost response只重放同一job/result；两者不得互相 replay。server 仍负责
  blocker、Mounted、writer gate、transaction 与 publication 判断。CLI 不获得通用 Ledger、watcher 或
  Source Control authority；`removal-repair`已是独立typed surface，不复用普通Execute capability。
- proxy admission 失败时 CLI 显式报认证/代理不可用，不退回匿名访问、browser grant 或直写 DB。
- 首次启动并发触发 identity/repo key 初始化时，所有调用必须观察同一个已持久化 key；existing corrupt/non-file/link target 必须报错，不能竞态覆盖或各自返回不同密钥。

## 非目标

- 当前阶段不把 peer identity 暴露为用户层可见登录概念。
- 当前阶段不允许未授权状态继续假装可写。
- anonymous localhost dev cookie 不是远程访问凭据，也不允许扩大为生产免密登录。
- 远端 browser auth session 不是 native IPC 或本机 backend preference capability。
- Local CLI proxy 不是 browser auth surface，也不是新的持久 credential store。

## Chrome MCP 验收实例

### AUTH-FEAT-01: 登录成功与失败

前置条件：

- 应用处于登录入口或受保护页面。

步骤：

1. 使用正确凭据登录。
2. 登出。
3. 使用错误凭据再次登录。

期望结果：

- 正确凭据可进入应用。
- 错误凭据明确失败。

### AUTH-FEAT-02: 会话失效

前置条件：

- 已处于登录状态。

步骤：

1. 使当前会话过期或失效。
2. 在页面中继续触发受保护请求。

期望结果：

- 页面进入未授权状态。
- 不会继续显示普通重连。

### AUTH-FEAT-03: 未授权与断网分离

前置条件：

- 已处于受保护页面。

步骤：

1. 模拟一次普通断网。
2. 恢复网络。
3. 再模拟一次明确的 401/403。

期望结果：

- 断网表现为重连/离线提示。
- 401/403 表现为需要重新认证，而不是继续重连。

### AUTH-FEAT-04: RemoteBrowser 不获得宿主 IPC

前置条件：

- 普通 Docker 浏览器与 preference-driven Desktop RemoteBrowser 均连接同一 HTTPS 测试 origin。

步骤：

1. 分别完成登录、编辑和 commit/history。
2. 重新加载页面并采集 network/console。
3. 从 Desktop 原生菜单切回 LocalBackend。

期望结果：

- 两种远端页面都没有 native backend facade 或 `ipc.localhost` 请求，也没有相关 CSP 错误。
- Desktop 新进程建立新的 LocalBackend session/scope，旧远端 auth/authority 不复用。


# 16_web_thin_client_ledger.md - Web 写入体验篇

本章描述 Web 端作为 thin client 时，编辑、pending、ack、reject 与写入就绪的用户体验。

## 功能目标

- 用户应知道什么时候可以安全编辑。
- 用户应知道哪些改动只是暂存，哪些已经确认。
- 用户不应被假 pending、错 repo 握手或静默 reject 误导。

## 功能项

### 1. Pending Local Edits

- 本地编辑后，页面可暂时显示未确认状态。
- 这种状态必须可被确认或明确失败。
- 原子操作示例：[`operations/doc_edit_confirmed_op.md`](./operations/doc_edit_confirmed_op.md)

### 2. Ack / Reject

- 服务端确认后，pending 应消失并进入已确认状态。
- 明确 reject 后，pending 不得永久悬挂。

### 2.1 Typed Document Create

- 用户触发 Create 后，搜索面板关闭只表示意图已提交给客户端 runtime，不表示文档已创建。
- 页面为该意图生成一个稳定 UUID。服务端以该 UUID 作为提议节点身份，校验 path/scope 后写入
  Ledger；相同 UUID 与相同目标的安全重放不会生成第二篇文档。
- 新文档只有在服务端 typed `Created` 与 authority-derived DocList 中都出现同一个 `DocId + path`
  后才自动打开；两条消息先后顺序不影响结果。
- typed `Rejected` 会结束 pending 并显示本地化错误；页面不会解析原始 detail，也不会换一个 UUID
  静默重试。
- 同页、同 repo、本地 branch 的内部重连可在 fresh WriteReady 后重放一次原意图；切 repo/branch、
  RemoteBrowser 导航或刷新页面都会退休它。

### 3. Repo-Scoped Write Readiness

- 当前 repo 未握手完成时，页面不能假装可写。
- 切 repo、切 branch、重连后，写入状态必须随当前 scope 切换。
- 断线、未授权或 native session 阻塞时必须撤销旧 writer-ready，直到新连接完成当前 scope 的握手与 writer registration。
- 收到命中当前文档的后端 projection recovery 时，旧 document projection-ready generation
  必须立即失效；同一连接/scope 的 repo writer grant 保留，以允许新的 `OpenDoc` 完成恢复。
  检测到 incoming gap 时则撤销 repo writer-ready 并退休连接。页面保留 pending edits，以新
  generation 的 Snapshot/History 恢复；只有 fresh document projection-ready 后才重发一次。
- recovery plan 未命中当前文档时，仅刷新后端指定的列表投影，当前编辑器不得被无谓锁住。
- active repo remove 已提交后，发起connection与仍exact绑定removed RepoId的observer只消费backend单帧typed `RepoRemovalScopeFinalized`；它原子携带final RepoList与RepoBound/NoScope结果。fallback binding失效时发起者进入NoScope而不报删除失败，observer使用各自新scope epoch进入NoScope；已独立切离的observer不受影响。页面不得从列表自动选择其它repo，也不得解析detail或Source Control error决定结果。
- removal Prepare preview、preparation_id与confirmation token只绑定当前authenticated connection epoch并驻留内存；Execute必须使用新的request_id引用exact preparation_id。断线、刷新或scope mismatch立即丢弃未消费token，不写入URL、browser storage或telemetry，也不在前端计算TTL/blocker。
- finalization必须在一次state update中应用RepoList与scope、关闭旧writer-ready并保留editor pending overlay。F4/v6不存在旧`RepoList -> SC_REPO_NOT_SELECTED`两帧stage、10秒partial timeout或旧epoch第二帧。

### 3.1 Remote Import Thin-Client State

- Remote Import 是独立 review surface，不属于 editor pending、External Changes 或 Source Control。
- 页面只显示后端返回的 immutable session state、candidate revision、backend-generated label、typed
  change kind/blocker 与 typed diff；不会显示 locator、host/provider/blob path、digest、credential 或
  raw failure detail。
- Prepare/List 的 pending request 只绑定 `request_id + repo/branch/scope`；`Prepared` 通过该 gate 后才安装
  backend 生成的 session/revision，`Listed` 的每个 summary 自带其 session/revision。Show/Page/Diff/
  Refresh/Apply/Discard 等 session-bound response 必须再与当前 session/revision 精确匹配。
- repo、branch、scope 或已选择的 session/revision 任一变化后，不匹配的迟到 response 都会被丢弃；
  页面不会把旧 Remote Import state 迁移到新 scope。
- Refresh 只重算已封存 snapshot；Apply/Discard 作用于整个 session。首版没有 checkbox 或逐文件选择。
- Prepare 可以在当前 repo 暂时未 Mounted 时完成 review；Apply 是否可用只由后端 typed blocker
  决定。Apply receipt 的 Projection outcome 为 Pending 时，页面显示 Ledger 已提交且恢复未完成；为
  Degraded 时显示已提交与降级提示。两者都不会诱导重复 Apply。
- B4 已激活 backend typed family 并删除命令打开 Source Control 的路径；独立 client/view 在 B5
  实现，期间不以 Source Control 或 External Changes controller 代替。

### 4. 离开文档保护

- 如果当前文档仍有未确认本地写入，离开前必须明确提示。
- 但被明确 reject 的写入不应继续卡成“等待确认”。
- 原子操作示例：[`operations/doc_pending_navigation_guard.md`](./operations/doc_pending_navigation_guard.md)

## 非目标

- 当前阶段不把 Web 端视为完整离线 authority。
- 当前阶段不允许 UI 仅凭快照加载完成就认为当前可写。

## Chrome MCP 验收实例

### WEBWRITE-FEAT-00: Projection Recovery 保留 Pending

前置条件：两个客户端打开同一 repo，客户端 A 当前文档存在 pending overlay。

步骤：在客户端 B 通过 External Changes 应用一次命中 A 当前文档的批量修改；随后注入一次
浏览器 incoming gap，并恢复网络。

期望结果：A 进入只读 `Resyncing`，pending 不丢失；只处理 fresh generation 的
Snapshot/History，writer-ready 恢复后 pending 只重发一次。对无关文档执行相同 Apply 时，A 的
当前编辑器保持可写。若 adapter/replay 再次失败，页面进入可诊断 Error 并只提供显式 Retry。

### WEBWRITE-FEAT-01: Pending -> Ack

前置条件：

- 打开一个可写文档。

步骤：

1. 输入少量文本。
2. 观察 pending 状态。
3. 等待服务端确认。

期望结果：

- pending 短暂出现。
- 确认后回到已就绪状态。

### WEBWRITE-FEAT-02: Reject 不会永久悬挂

前置条件：

- 构造一次明确的 reject / persist fail 场景。

步骤：

1. 编辑文档。
2. 观察错误与 pending 状态。
3. 尝试离开页面。

期望结果：

- 页面明确说明写入失败。
- 不会永远卡在“等待服务端确认”。

### WEBWRITE-FEAT-03: Repo Scope 切换后的写入边界

前置条件：

- 存在本地与远端或多个 repo scope。

步骤：

1. 在当前 repo 进入可写状态。
2. 切换到只读或未就绪 scope。
3. 再切回健康可写 repo。

期望结果：

- 只读 scope 下不能假装可写。
- 回到健康 repo 后，写入状态与当前 scope 精确一致。

### WEBWRITE-FEAT-04: Create Typed Confirmation 与幂等恢复

前置条件：本地 writable repo 已达到 fresh WriteReady。

步骤：

1. 通过 `+notes/typed-create.md` 提交 Create。
2. 分别注入“recovery/DocList 先到、Created 后到”和“Created 先到、DocList 后到”。
3. 在首次发送后断开连接，并以同一页面、同一 repo/local branch 恢复 fresh WriteReady。
4. 以同一 UUID 重放，再以相同 UUID/不同 path 和不同 UUID/相同 path 发送冲突请求。

期望结果：

- DOM click 或面板关闭后不会提前打开文档。
- 两种消息顺序都只打开 exact `DocId + path` 一次。
- 内部重连只重放一次，Ledger 中只有一组 Create Structure Facts。
- UUID/path 任一不一致都得到 typed reject，不覆盖既有文档、不泄漏后端 detail。

### WEBNAV-FEAT-01: Pending 编辑离开提示

前置条件：

- 当前文档存在未确认本地编辑。

步骤：

1. 尝试打开其他文档、切 repo、切 branch 或返回 Home。

期望结果：

- 页面显示离开保护提示。
- 原本的 pending 编辑仍保留。

### WEBNAV-FEAT-02: Pending 编辑离开取消

前置条件：

- 离开保护提示已显示。

步骤：

1. 选择留在当前文档。

期望结果：

- 当前文档仍可见。
- pending 编辑未被丢弃。

### WEBNAV-FEAT-03: Pending 编辑确认离开

前置条件：

- 离开保护提示已显示。

步骤：

1. 明确选择继续离开。

期望结果：

- 提示关闭。
- 原先保存的导航动作执行。


# Web Runtime 带收敛 — 骨架级变更治理分析报告(§8)

> 依据 `docs/plan/00_engineering_constitution.md` §8(变更治理)提交的骨架级变更分析报告,
> 供管理员 / USER 按 §8 批准路径裁定。本报告是**非权威分析**(`docs/report/` 切片),
> 不构成 plan/ 规范,也不构成 §5 工程蓝图;结论生效以 USER 明确批准为准。

## 元信息

- `提交日期`: 2026-05-29
- `状态`: USER 已裁定(2026-05-29)—— 裁定一:接受 DEFER(暂不物理重排 `effects/`);裁定二:批准施工 §11 两件小事。经独立双 agent 评审(见 §13)。
- `变更级别`: 骨架级(改主调用架构的模块边界)
- `触发`: `docs/tasks/19_repo_refactor_blueprint.md` §3.3(apps/web 目标版图)、`docs/registry/runtime-skeleton-registry.md`(`browser_peer_runtime` / `browser_document_runtime` 仍 `部分承载`)
- `依据`: 宪法 §1.3 / §2 / §3 / §5 / §6 / §7 / §8 / §9
- `相关`: `docs/report/runtime-convergence-audit-2026-05-28.md`、`docs/plan/09_web_thin_client_ledger.md`、Phase B(写确认链 steps 1-5,commits `60d5a94d`..`c45723dd`)

## 1. 变更提案(受审对象)

把 `apps/web/src/hooks/use_core/effects/` 下 ~30 个 `message_*` 派发/路由模块,按目标版图物理迁入新的 `apps/web/src/runtime/{session,scope,document,source_control}` 带,并把 `effects_*` / `message_dispatch_*` 扁平前缀改为按带组织;同步处理 `browser_document_runtime`(`editor/sync/` + `editor/hook_runtime.rs`)的归属。

这是 §1.2 意义上的「反向塑造骨架」候选动作:它不新增功能,而是重排既有主骨架的模块边界,故按 §8 走治理。

## 2. 原因(motivation)

- `tasks/19` §3.3 的 apps/web 目标版图要求收敛为 `runtime/{session,scope,document,source_control}` + `features/`,并明确"应逐步按 runtime 切分,而不是继续扩展 `effects_*` 前缀家族"。
- registry 中头段两 runtime 仍 `部分承载`;审计 §3.3 把 apps/web 列为 delta 最高区。
- `effects/` 当前以扁平前缀(`message_dispatch_route_projection` 等)承载职责,违反 `tasks/19` §5「靠目录层级看懂职责」与宪法 §5「目录层级可读」精神。

## 3. 架构现状(事实基础)

2026-05-29 调研结论:

- `effects/message_dispatch.rs::handle_message` 是干净的**分层责任链**:`route_projection_and_sync` → `route_runtime` → `route_control` → `route_protocol_and_write` → `handle_sc_or_remaining`,每层返回 `Option<ServerMessage>`。背后 ~30 个 `message_*` 处理模块按关注点分组。
- `editor/sync/mod.rs::handle_server_message` 是同构小链(`route_doc` → `route_payload`),作用在 `SyncContext`,内聚、命名清晰。
- `editor/hook_runtime.rs::EditorRuntime` 紧绑 `EditorContext`,本质是编辑器特性状态,非 sync runtime。
- 测试网:apps/web 用原生 `#[test]`(全仓 706 个,其中 `effects/` + `editor/sync` + `runtime/document` 相关约 147 个),派发与 sync 逻辑的**纯函数/状态分类**均被覆盖。**校准(§13 评审补充):原生 `#[test]` 覆盖不到 Leptos 响应式时序、浏览器 WS 流与半迁移中间态**——这些恰是大搬迁最易出错处,故测试网不能作为"低风险"的完全背书。

**关键判断:派发逻辑已分层、能跑、有测试;`effects/` 的缺陷是命名/目录层级,不是结构混乱。** 收敛动作的本质是「物理归带 + 去前缀汤」,不是「重构逻辑」。

**registry 命名澄清:** `browser_peer_runtime` 在 registry 指 `message_runtime_sync/` + `message_dispatch_runtime/`,但二者只是派发链一环、无法单独切出(`message_dispatch_runtime` 经 `super::` reach 兄弟模块,且处理 plugin/chat/search,并非 peer)。真实「browser message dispatch + repo-scoped protocol state」边界横跨整条派发+路由+scope/protocol 处理。

## 4. 证伪点(何种证据会推翻"现状骨架可接受"的判断)

按 §8「骨架判断接受反证」,以下任一成立时,应重启本变更:

- 出现需要跨多个 `message_*` 模块追踪、且扁平结构明显延长定位时间的**真实 bug**(而非假想)。
- 扁平前缀导致**误编辑**(改错同前缀模块)造成过回归。
- 新贡献者 / agent 无法仅凭目录定位派发边界,反复问路或改错层。
- `effects/` 继续膨胀(新增 `effects_*` / `message_dispatch_*` 家族成员),逼近"靠命名才看懂"的不可维护阈值。

反之,只要上述未触发、且 `effects/` 不再新增前缀家族,现状即"丑但稳定可接受"。

## 5. 收益(benefits)

- 目录层级可读(§5)、停止 `effects_*` 前缀家族扩张(`tasks/19` §3.3)。
- runtime 带边界一级化,与 §6 四层架构的 Flow Coordination 分组对齐。
- registry 头段两行可转 `已收敛`。

**收益性质:纯属可维护性 / 可诊断性 = 宪法 §3 优先级第 4 档。**

## 6. 风险与代价(risks & costs)

- **回归风险(触及 §3 #1 正确性):** 重排一个能跑、有测试、内部分层的 30 模块派发核心,`super::` 入边改写面大;派发脊柱(`message_dispatch` + 5 个 `route_*` + `message.rs`)是全员依赖,迁移爆炸半径最大。逻辑虽不改,但大规模路径改写有引入静默错误的非零概率。
- **半成品风险(§1.3 / §1.4):** 多轮大重排若中途停下,会留下「一半在 `runtime/`、一半在 `effects/`」的持久半状态,比现在"丑但一致"更不稳定——直接违反 §1.3「优先保持整体结构长期稳定」。
- **上下文 / 工时代价:** 全量归带是多轮工作;每轮大 untangle 须在上下文窗口前段做,否则踩压力期误伤(已有 Phase B step 2 大小写误伤先例)。
- **editor/sync 迁出代价:** 若强行把 `editor/sync` 迁入 `runtime/document/`,要解 `editor/`↔`editor/sync` 的 `super::` 双向交织,纯 churn、降内聚、制造新跨边界乱麻。
- **依赖方向倒挂(§13 评审新增,比"性价比差"更硬):** `message_dispatch_route_*.rs` 大量依赖 `super::message_*`(兄弟 handler)+ `super::super::state::CoreSignals`。把它们物理迁入 `runtime/`,会使 `runtime/` **反向依赖 `hooks/use_core`**(CoreSignals 与 handler 都在 hooks 下)——这是 `runtime → hooks` 的层次倒挂,边界**更假而非更真**。即该搬迁不仅"#4 收益不抵 #1 风险",其本身就会**劣化**架构依赖方向。

## 7. 模块 / 模型影响(§6 定位)

- 受影响模块:`use_core/effects/` 全部 `message_*` / 派发脊柱;`use_core/` 的 `callbacks_*` / `effects_*` 家族(scope/sc 部分);`editor/sync/`、`editor/hook_runtime.rs`。
- §6 四层定位:派发链与 `route_*` 属 **Flow Coordination**(第 3 层);各 `message_*` 处理器最终触达 **Object Plane**(`doc::content` / `confirmed_op` / `repo::scope`)。runtime 带 = Flow Coordination 的按域分组;`editor/sync` = 文档域的 Flow Coordination,消费 `runtime/document` 合同。
- **若批准,须先补 §5 工程蓝图最低项**(模块职责/调用关系/输入输出/状态变化/错误处理/配置入口/生命周期/扩展点/替换点/性能关键路径)+ §6 四层映射,本报告**未**下钻到该层(故 `tasks/21` 草图被本报告取代,不作为蓝图)。

## 8. 迁移 / 回退 / 验证(若批准的执行约束)

- **迁移:** 叶子优先、按带逐个完整落地、绝不留半带;派发脊柱最后动;纯 `git mv` 保历史;每带迁前先验证可干净切出(§2.3 式复核)。
- **回退:** 每带独立 commit,回退 = `git revert` 该带 commit;脊柱未动前任一步可停在绿色基线。
- **验证:** 每带 `cargo test -p deve_web` + `cargo check -p deve_web` 绿才 commit;`cargo test --workspace` 保持基线;Chrome MCP 必测(`tasks/19` §7.3:repo 启动/scope 恢复、文档开/编辑/离开、文件树、SC、移动端);治理门禁 `plan-coverage.sh` / `check-architecture-registry.sh`。

## 9. 不变更后果(consequence of not changing)

- 系统照常工作:派发逻辑能跑、有测试,**正确性(#1)、可用性(#2)、根基兼容性(#3)零影响**。
- 唯一代价:`effects/` 目录命名仍扁平、不够自解释 → 可维护性(#4)略差,但**结构长期稳定**(§1.3)。
- registry 头段两行维持 `部分承载`(据实,无谎报)。
- 写确认核心链(Phase B 已收口的 #1 正确性成果)不受任何影响。

## 10. 优先级裁定(§3)

- 收益 = 可维护性(#4);最大风险 = 触及正确性(#1)的派发核心回归 + 半成品结构失稳(§1.3)。
- §3 铁律:**低优先级目标(#4 整洁)不得破坏高优先级目标(#1 正确性)**。
- §1.3:**优先保持整体结构长期稳定,而非追求局部极致最优。**
- 对比 Phase B:那是写确认链的 #1 正确性问题("未确认写入误报"),值得做;**头段是纯 #4 整洁,不在同一档**。

## 11. 建议结论

**建议:暂不执行 `effects/` 物理重排(DEFER)。** 理由见 §6/§9/§10——为 #4 整洁冒 #1 回归与 §1.3 失稳风险,不过宪法取舍门槛;且头段是 `部分承载` 而非阻塞项。仅当 §4 证伪点**实际触发**(真实 bug / 误编辑 / 定位失败 / 家族继续膨胀)时,再按 §8 重启并先补 §5+§6 蓝图。

**建议现在只做两件正确性中性 / 正向、且符合 §7 边界纪律的小事**(均非骨架级,可在批准本报告结论后直接施工):

1. **`runtime/document` typed API 形式化:** 确保 `editor/sync` 只经既定 typed 边界进入 `runtime/document` 合同(`pending` / `write_state` / `confirm`),不直接 poke 信号。这是 §7「新增功能只能通过既定边界接入,不许跨层直连」的边界**收紧**,不动派发核心。**`editor/sync` 保留在 `editor/`,不迁出**(避免 §6 风险条目)。
2. **registry / 描述据实更新:** 把 `browser_document_runtime` 边界描述为"跨切面合同在 `runtime/document`、sync 路由在 `editor/sync` 消费",而非要求物理合并;`browser_peer_runtime` 维持 `部分承载` 并注明"逻辑已分层于 `effects/` 责任链,缺口仅目录命名"。

## 12. 裁定结果(USER,2026-05-29)

- **(裁定一)已裁:** 接受"暂不物理重排 `effects/`"(DEFER)。重启条件 = §4 证伪点实际触发,届时先补 §5+§6 工程蓝图再行 §8 批准。
- **(裁定二)已裁:** 批准现在施工 §11 两件小事(`runtime/document` typed API 形式化 + registry 据实更新)。

## 13. 独立双 agent 评审记录(§8「骨架判断接受反证」)

为避免单模型确认偏误,本报告结论经独立评审:**Codex `gpt-5.5`(reasoning effort `xhigh`,read-only)**先独立读真实代码(`message_dispatch.rs`、`route_*`、`editor/sync`、`runtime/document`、宪法、本报告),再下裁决。

- **裁决:DEFER**,与本报告结论收敛。确认派发链是干净责任链、问题在扁平命名而非逻辑,宪法 §3/§1.3 支持 DEFER。
- **校准本报告一处(已并入 §3):** 原"测试网兜住绝大部分"对低风险略乐观;native `#[test]` 覆盖不到 Leptos 响应式时序 / 浏览器 WS / 半迁移态。不改变结论。
- **补强一个更硬论据(已并入 §6):** 物理迁 `route_*` 入 `runtime/` 会造成 `runtime → hooks` 依赖倒挂,边界更假——该搬迁本身有害,非仅低价值。
- **确认 §11 两件小事非 busywork**,尤其 registry 不可把"消费合同"写成"已物理收敛";并否决更便宜的替代(partial physical move / rename-in-place「换汤不换边界」)。

## 附录 A — 目标带映射(仅供批准重排后参考,非本报告结论)

| 目标带 | 当前 `effects/`(及 `use_core/`)成员 |
|---|---|
| `runtime/session/` | `handshake*`、`message_repo_bootstrap` |
| `runtime/scope/` | `message_scope`、`message_repo_scope`、`message_shadow`、`message_dispatch_shadow`、`message_runtime_sync`;(`use_core/`:`callbacks_scope`、`callbacks_switch`、`effects_switch`、`scope_prefs`、`switch_nonce`) |
| `runtime/document/`(已存在) | `message_projection/doc`、`message_dispatch_route_projection/doc`、`message_dispatch_write`、`message_dispatch_protocol` |
| `runtime/source_control/` | `message_sync`、`message_sync_dispatch`、`message_dispatch_sync`;(`use_core/`:`effects_sc*`、`callbacks_sc*`、`diff_session`) |
| 派发脊柱(最后) | `message_dispatch.rs`、`message.rs`、`message_dispatch_gate`、`route_*`、`message_dispatch_runtime`、`message_control*`、`message_runtime*` |


# 08_ui_design_03_mobile.md - Mobile 壳层体验篇

本章描述移动端壳层体验，包括窄屏 Web 视口映射到 mobile shell 时，用户能看到和操作到的功能。

## 功能目标

- 用户能在窄屏中通过 top bar、drawer、sheet、bottom bar 进入同一套核心工作流。
- 关键入口必须可达、可关闭、不会互相冲突。
- 移动端交互应服务于文档与 repo 工作流，而不是制造额外状态混乱。

## 功能项

### 1. Top Bar 与 Drawer

- 用户应能通过 top bar 打开文件树或命令入口。
- Android edge-to-edge 壳层必须把状态栏、刘海与底部系统导航区投影为共享安全区；top bar 不得抵住或进入状态栏，bottom bar/键盘工具栏不得贴住手势条或留下异色白边。Android system bar 使用透明、无强制 contrast scrim 的 Day/Night-aware 合成，主题背景连续绘制到底部手势区；普通 Web/iOS 继续使用浏览器 safe-area，不能按设备型号写固定 padding。
- 左/右 drawer 应可打开、关闭、切换，并且与主内容区配合清晰。
- 左右 Drawer 的标题栏总高必须在 48px 内容区之外再包含顶部安全区，44px 关闭按钮不得因 border-box padding 被挤回状态栏；Settings 底部 Sheet 与 Command Palette 也必须同时避开 canonical top/bottom safe area。
- 从左侧系统返回手势区的内侧向右滑应打开文件树；从右侧系统返回手势区的内侧向左滑应打开当前 Markdown 的逐级标题大纲。当前处于 Work Edit 时，用户也可在编辑内容区中部横滑：左向右打开 Work Tree，右向左打开 Outline；该中部准入不能覆盖系统保留区、改写左右安全边带的单向语义，或扩张到 Dashboard、Diff、AI、工具栏或浮层。普通移动 Web 的边缘入口仍从屏幕边缘起算；若 OEM 把标准系统手势 Insets 错报为零，Android native 使用 24 CSS px 的跨密度保守安全下限。每次页面重载或远程导航都必须重新取得当代 Android presentation hint 后才开放边缘激活带与 Work Edit 中部准入；hint 缺失时必须一并 fail-closed。绝对系统边缘继续归 Android Back，短拖动、纵向滚动、多指操作、链接、checkbox 与按钮点击不能误开 drawer，Markdown 内容、selection 与 pending 必须保持不变。
- Android target-host 在注入每次真实 Drawer swipe、首次文档 Create native touch 或用于归一化已打开 Drawer 的系统 Back 前，都必须等待当代 WebView 文档可见、持续取得页面焦点、精确应用 Activity 保持 `resumed`，并由 WindowManager `mCurrentFocus` 与 InputDispatcher 当前 focused window 形成精确、无冲突的同应用输入焦点共识；一个精确探针只可在另一个因命令失败、缺失或平台明确 `null` / `<none>` 而 soft-unavailable 时提供结论。两个可用探针冲突、两个都 soft-unavailable，以及任一探针出现历史快照替代当前状态、负 display ID、不可解析记录、package 前缀碰撞或其它 hard-invalid 格式/身份歧义都必须阻断，不能由另一条精确结果覆盖。CDP 可连接、presentation ready、writer ready、目标控件可见、仅有 `document.hasFocus()` 或仅有 resumed Activity 都不能替代 Android 当前输入目标准入。页面 reload、Activity/窗口状态冲突或采样中断后必须重新累计稳定窗口；只有 LocalBackend Drawer swipe/Back lane 的短时被动准入失败时，才可在精确 PID 保持不变的前提下执行至多一次 Launcher foreground reentry，然后从零重新准入，但不得重建业务 surface 或重发任何 swipe/Back。Create lane 与 RemoteBrowser HTTPS WebView 只能等待完整被动准入窗口，不得通过 Launcher reentry 扰动已绑定 Document。一次 missing/cancelled swipe retry 也必须重新准入，且没有完整 WebView 触摸事件时仍然失败。Drawer Back 通过页面内一次性 token observation 区分 ADB transport 与 Web 语义：只有 keyevent 完全未到达 Web 且 Drawer 仍 open 时才可重新准入并补发至多一次；一旦 Web 已看到 Back 就不得重发，也不得以重试掩盖错误 surface 消费或无效 ack。

### 2. 移动端核心面板

- Outline、External Changes、Source Control、Remote Import、Search 等入口必须在移动端可达。
- 移动端不应因为手势或边缘滑动吞掉关键按钮点击。
- 移动端 Source Control 入口应显示同一套 Source Control 面板，不应被 `ngit: Status` 这类 Git mirror CLI-only 诊断提示替代。
- 移动端 External Changes 入口应显示外部投影文件夹修改的最小操作集：Open Diff、Stage / Unstage、Discard、确认外部修改。
- 顶部当前 surface 胶囊应显示当前文档或差异；点击后通过底部面板在已打开文档和差异之间切换。
- surface 底部面板打开后焦点进入关闭按钮，Tab 不离开面板，Escape 可关闭，关闭后焦点回到触发胶囊。
- 移动端 Source Control 必须显示与桌面相同的 Source Control read surface；只读或远端视角只禁用写动作，不得用 `ngit status 只能通过 CLI 查看` 这类 ngit CLI-only 诊断替代正常变更列表。
- 移动端 Source Control、External Changes 与 Remote Import 是同级入口：Source Control 显示
  ledger/version-anchor 状态、Commit、history/graph；External Changes 显示外部投影偏差；Remote
  Import 显示 immutable session/candidate review，后二者都不显示 history/graph。
- Remote Import candidate row 只显示 backend-generated label、Added/Modified/Unchanged 与 typed
  blocker/diff；无 checkbox 或逐文件 Apply。Refresh/Apply/Discard 是 whole-session action，390×844
  viewport 不得横向溢出且动作满足 44px touch target。
- Remote Import 移动入口已由 B5 接入独立 typed client/view，B6 已登记真实 backend/provider browser
  producer；最终 candidate current-HEAD receipt仍须重跑。B4 已删除旧 command 打开 Source Control
  的路径，缺失期间不以其它 controller 代替。

### 3. Bottom Bar 与状态折叠

- 用户应能看到 branch、ready/read-only、基础统计信息。
- bottom bar 在窄屏下应可折叠/展开，不应挤压主内容区到不可用。
- 移动辅助键盘栏必须服从完整 repo write gate；只读、握手中、快照加载中、writer 未就绪或 scope switching 时不得触发编辑、撤销或重做。
- 软键盘导致 viewport resize 时，只要宽度没有跨越 mobile breakpoint，就必须保留当前编辑器 mount、projection load session 与输入焦点，不得重新发送 OpenDoc 或用 Snapshot 打断正在进行的输入。标准 `visualViewport` 始终优先；bundled Android 以同宽度、同 WebView generation 的最近隐藏态 viewport 为基线。若 `innerHeight` 与 `visualViewport.height` 同时缩小，键盘仍属于 resize presentation，但额外 offset 为 `0`；只有 viewport 相对隐藏基线未缩小时才能采用 current native inset overlay 回退，且不得与标准路径叠加。Toolbar 可见性不得依赖伪造的非零 offset。
- Android 在首次进入或从后台返回时会先恢复 WebView 的原生输入焦点，但不会自动弹键盘；键盘可见时执行系统返回只关闭键盘，不关闭当前文档，再次点击同一可写编辑器必须重新弹出键盘。
- 建立或重新建立 input connection 的真实编辑器轻触可以按触点移动 caret，但必须保持同一 editor load session；不含用户触摸的 IME Back 与纯 presentation 更新必须在稳定态同时保持 load session 和 `from / to / rangeCount` selection identity，验收不得把过渡帧误报为 editor reload。
- editor load session 由 editor host、OpenDoc request、doc、repo 与 scope 绑定；native presentation generation/epoch 由 Web 已准入的独立 marker 证明。native 发布期间临时清空 snapshot 不代表 editor reload，键盘与 IME Back 验收仍需证明 generation 不变、epoch 不倒退。
- Android 输入法若只报告 `0/1 px` bottom 或无效 geometry，壳层不猜测键盘高度，记录 `android_webview_ime_overlay_or_unavailable` 并允许再次点击；这条降级不能改变 Markdown、selection、OpenDoc、writer/session/scope 或 lifecycle。

### 4. 搜索与 Sheet

- Search / Command 入口在移动端应以适合窄屏的方式呈现。
- Settings、Search 与 Command 等移动 Sheet 的可见面板必须位于状态栏下方，末端内容与控件必须位于底部系统导航区上方。
- 打开与关闭 sheet 时，不应和滚动、drawer、outline 产生语义冲突。
- Sheet 打开时不得自动聚焦输入框或弹出软键盘；初始焦点进入面板或 44×44 的 `×` 关闭按钮。
- 用户可通过 `×`、外部点击、上滑或系统返回关闭最上层 surface。
- Android 返回键先关闭可见键盘，再关闭 overlay、drawer、outline 或受保护文档 surface；根界面返回只把任务退到后台，不结束 Activity，重新进入后恢复当前 runtime。target-host 在证明根返回前会显式收敛本场景打开的 repo switcher、菜单、dialog 与 Drawer，并拒绝用连续 Back 掩盖残留 surface；重进后的只读状态轮询会给每次采样单独设置短预算，单次无响应不会吞掉整个 rebind 窗口，但总 deadline 耗尽或无法取得 fresh native session / presentation 证据时仍然失败。
- Android target-host 兼容 AOSP 与 Android 15/OEM 的 resumed-Activity 规范字段，并按精确包组件判定前后台；未知字段、不可解析/互相冲突的规范字段或包名前缀碰撞会阻断证据，不会被当作已经后台化。

### 5. Native 双模式

- Android/Mobile native-packaging 默认以 `LocalBackend` 模式启动，包含 in-process embedded loopback service、zero-repo host registry 初始化、loopback endpoint、session handoff、foreground reprobe、readiness 展示和失败恢复；不得为启动成功而自动创建默认 repo/projection。
- `LocalBackend` 必须在主 WebView 创建前完成 native session handoff 与 bootstrap 注入。Android 因 Wry cookie API 不受支持，必须在 WebView 登记后以无参数 native command 调用系统 CookieManager 安装 HttpOnly cookie；该 command 必须使用 Tauri 随当前 IPC 注入且已通过 bundled-local origin 校验的 current WebView 句柄，不得再按 `main` 标签查询全局 window registry。document-start 必须先确认 origin-scoped bootstrap storage，再确认 `__TAURI_INTERNALS__.invoke` 为函数，并通过同插件、无副作用且校验 bundled-local origin 的 typed readiness command 证明具体 command route 已登记；storage 与 command readiness 复用同一个固定总窗口和 attempt budget，成功后 native session prepare 只提交一次。一次早期 storage 读写异常或成功写入后暂未读回当前完整 envelope、一次 browser task 延迟、累计 sleep 或仅看到 invoke 函数都不是 bridge registration/lifecycle authority；这些未确认状态只可在窗口内重试，窗口耗尽后必须 fail-closed、退休全部 probe，并阻止迟到 readiness completion 提交 prepare。初次 prepare 与 resume/replacement 共用同一个 process-local WebView handoff single-flight gate，同 generation 重复 prepare 串行复核而不并发竞争 completion registry。RemoteBrowser 恢复创建的新本地 WebView 必须额外等待 native coordinator 确认 `main` 登记、recovery anchor 退休与 `LocalWindowCreated` 记录完成；只有 backend-owned 一次性 admission 能放行 initial/resume handoff，Web 不判断 Activity lifecycle。同名 `Secure` cookie 替换必须等待系统 completion callback 成功，并以与 `setCookie` 相同的 HTTPS secure loopback origin 复核当前精确 cookie；不得用 HTTP URL 的发送资格过滤误判 retention，真实 HTTP loopback session 可用性由 reload 后的 auth/readiness 闭环证明。不能把旧进程遗留值或写入尚未完成误判为成功。防止 reload 重复 prepare 的标记必须使用当前 process/session 的非敏感安装身份；即使新进程复用同一个 loopback endpoint，也必须丢弃旧 bootstrap/安装标记并安装新 cookie。保存值必须匹配 ready bootstrap 的完整非敏感形态；同一 WebView process 的后续 generation endpoint 只允许由 native supervisor replacement source 覆写，页面 reload 必须采用它而不是 init script 中过时的首 generation fallback。窗口耗尽、install identity 语法无效或窗口内始终不能写后读确认时直接显示 session invalid，不得反复 handoff/reload。已提交的平台写入若超时，必须在迟到 callback 到达前拒绝新的写入；callback 永不到达时要求重启进程，不能让不可取消的旧写入与新 generation 竞态。该链路只输出 allowlist 中的进行中阶段或 `bootstrap-storage-failed / bridge-readiness-failed / native-prepare-failed / session-marker-failed` 终态类别，不输出 install identity、endpoint、cookie、secret 或底层异常。确认后只 reload 一次；cookie/secret 不得进入 JS、command 参数或失败诊断。
- Android release 只对精确 `127.0.0.1` / `localhost` LocalBackend destination 放行 cleartext HTTP，所有其它 destination 仍禁止明文；不得把 release manifest 改成全局 cleartext，RemoteBrowser 仍只接受 HTTPS。
- 恢复 admission timeout 覆盖平台 Activity acknowledgement 与 anchor retirement 上限并保留余量；timeout 或 supervisor shutdown 会取消 waiter 并成为不可迟到放行的 terminal failure，迟到 grant 转入 post-retirement cold restart。
- Mobile v1 不使用 child process。
- Mobile 可从可信 bundled `LocalBackend` Settings 显式切换为 `RemoteBrowser` 模式，把壳层作为浏览器连接到远端 Docker/Web 的 HTTPS origin。
- Remote Backend 必须先校验远端 HTTPS origin 的 `<origin>/api/node/role`，校验成功后才能保存；失败时 Settings 显示结构化失败反馈。
- RemoteBrowser 失联时 UI 沿用浏览器锁屏/只读语义；远端页面不注册 backend facade，也不能调用 native IPC。
- preference-driven RemoteBrowser 必须显示 Android/iOS 平台原生 “Use Local Backend” 控件；Android 在后台重进、Activity/WebView 重建或重新挂载后仍必须恢复该原生入口并保持在 WebView 之上，直到 native coordinator 明确退休它。显式 CLI/env override 必须隐藏。控件只调用 native coordinator，不进入远端 DOM，也不注册 RemoteBrowser IPC。
- 切回 local 时必须销毁远端 WebView并启动新的 embedded supervisor；bundled-local WebView 使用新的随机 endpoint/native session，远端 cookie、session、repo 与 authority 均不得复用。fresh app-private data 没有本地 repo 时，界面先显示合法的 zero-repo BootstrapUnbound，再由用户可见的普通 Create 流程建立首个本地 repo；只有此后才能宣称 non-zero ready scope，不能由壳层暗建默认 repo。
- `RemoteBrowser` 不启动 embedded service，不注入本地 endpoint/session bootstrap，不注册 Tauri commands，也不把远端 URL 保存为本地 writer authority。
- `RemoteBrowser` 主 WebView 由 native 以已校验 HTTPS `WindowConfig` 直接创建，不通过 bundled 页面或远端页面的 init-script redirect 过渡。
- `RemoteBrowser` 只接受 HTTPS origin；包含 userinfo、query、fragment 或业务子路径的 URL 必须被拒绝。
- Mobile native bundle 不应固定依赖开发期 `http://127.0.0.1:3001` devUrl；生产 shell 加载 bundled frontendDist，并由 native backend mode 决定连接 local 或 remote。
- 后台或系统暂停期间不承诺长时同步；回到前台后必须重新探测 service 与 writer gate。
- LocalBackend 由一个 lifecycle supervisor 独占 process-scoped `EmbeddedServerRuntime`、transport task、shutdown sender、随机 endpoint 与 session generation；authority runtime 每个 app 进程只初始化一次，普通退出和切换 Remote Backend 必须先有界关闭 transport 与全部 runtime tasks，RemoteBrowser 不创建 supervisor。
- 系统暂停时编辑器立即只读但不清空未确认编辑；恢复时重新验证 auth、node role、WS 与 current scope。若 transport 已退出，则在同一 authority runtime 上创建新的随机 endpoint/session，generation token 校验通过后安装新 cookie/bootstrap，再通知 Web 恢复；旧 scope 写入必须被拒绝。
- resume probe 在 native lifecycle lock 外执行，shutdown 可取消正在进行的 reprobe；固定初始 bootstrap、旧 endpoint 与迟到的旧 generation 结果不得覆盖 current generation。
- resume 使用 single-flight gate；probe 必须验证返回 endpoint 属于当前随机 listener。transport replacement 在同一 transition 内最多执行两次 admission attempt：只有 listener bind、native session handoff 之前的 health probe，或已证明没有残留 upgraded session 的候选 transport 退出可以消耗第二次 attempt；第二次必须重新分配随机 listener 与 session material。native session handoff 失败仍然 fatal，无法证明 transport retirement 时仍进入 `runtime_restart_required`。transport replacement 会关闭旧 WebSocket generation，Web 通过 typed rebind control 重新读取 session-scoped bootstrap 并连接新 endpoint，不 reload 页面或清空 pending。同一 local branch、同一 repo UUID 的内部 session restore 被服务端确认后，browser document runtime 会把保留的 pending rows 重绑到新 scope；普通 repo/branch 切换不会这样做，且 fresh writer-ready 前不会 replay。
- current-generation cookie/bootstrap 安装与 resumed 事件是一次受校验的 WebView handoff；任一步失败都会进入结构化 error。Mobile LocalBackend 关闭可选 prewarm，以保证 suspend/exit 的有界 task join；其他 runtime task 仍由唯一 authority runtime 持有并关闭。bundled Mobile bootstrap 以固定、非敏感的 `platform_lifecycle_authority = native` 标记声明由 native lifecycle handoff 承担平台真值；该模式不监听页面 visibility 或 window focus/blur。Android 输入法、搜索输入框或平台浮层因此不会触发 foreground reprobe、endpoint rebind 或 writer-ready 撤销；真实 native suspend/resume 仍会立即 fail-closed 并重新探测。普通 Web、RemoteBrowser 与 Desktop 保持各自既有页面/平台恢复语义。
- lifecycle handoff 不持 state mutex 跨 WebView 调用，且所有 resumed/suspended/error 事件使用单调 transition guard。无法证明旧 WebSocket sessions 已 retired 时进入 `runtime_restart_required`，本进程不再自动创建 transport。
- service restart、session handoff 或 foreground reprobe 失败时显示结构化 degraded/error 状态，不得恢复可写或伪装为普通网络断开。replacement attempt 只输出固定类别、transition、generation 与 attempt checkpoint，不输出 endpoint、Cookie、session material 或 secret。
- 文档、ledger、source-control、search 与 repo 写入仍必须经过 embedded service 内的 server/core writer gate。
- bundled Web shell 仍需 IndexedDB 与不可导出的 WebCrypto Ed25519 repo identity；Android System WebView 缺少该能力时保持 storage-limited 只读，LocalBackend 不得以 native session 绕过 browser identity。
- Android 正式支持/可写 evidence baseline 为 Android 10/API 29+ 与当前 WebView provider 137+；版本事实只用于 support/receipt，真实 non-extractable Ed25519 probe 仍是 writer gate 的最终判据。
- WebCrypto Ed25519 不可用时，横幅会提示更新浏览器或 Android System WebView；target-host smoke 记录 API、provider、AVD/设备标识并先验证真实 key generation，再执行创建、编辑、提交与 lifecycle 流程。低于支持基线或 probe 失败只能产生只读负向证据。
- Android target-host smoke 先构建 APK 并释放 Gradle daemon，再以 low-RAM 模式、有界 RAM 和默认 `4096 MiB`（允许 `2048..8192 MiB`）的受控 writable data partition request 启动绑定本次进程的专用 emulator serial 与 AVD；它兼容目标镜像发布的 `sys.boot_completed` / `dev.bootcomplete` 完成信号，并在同一 boot deadline 内以短时有界只读 probe 等待 package manager 与 `settings` system provider 同时 ready，且两项服务必须连续稳定至少 `10s`。package manager 每次成功样本必须只含规范 `package:<name>` 行并恰有一个 `package:android`；`settings get global device_provisioned` 只有返回规范 `0` / `1` 才允许继续解析 `/data` 和安装 APK。稳定窗口中的已准入 bootstrap 暂态会清零窗口，timeout、中断、process guard failure、混合输出或未知错误立即 fail-closed，最终准入前还必须再次通过 owned-emulator process guard。已准入的 package-service bootstrap/race failure 之后也必须在同一 absolute install deadline 内重新完成相同的连续稳定准入；带 kill grace 的 timeout probe 会先从剩余 deadline 预留该 grace，精确 provider race 只允许进入该重新准入链，不能增加 install attempt 或用固定 sleep 冒充 readiness。`/data` 总容量必须达到 request 的四分之三且安装前至少有 `1024 MiB` 可用空间。首次创建文档把 quiet window 准入的精确 `repo_id + scope_nonce` 一路绑定到 arm，并在接触前重新等待当代 WebView 文档可见、页面焦点、精确应用 Activity `resumed` 与原生输入焦点共识同时连续稳定，只向唯一稳定且 scope 完全匹配的精确 path 结果派发一次 native touch；同一触点保持固定 `50ms` 非零接触时间后才发送 `touchEnd`，随后以与 touch-transport lease 对齐的固定 `5000ms` click-settlement deadline 等待浏览器完成迟到 click，不能因超时重发 Create。arm 先安装页面侧 touch-transport lease，并以同一 observation token 和最终原子读取/清理完成结算；固定阶段诊断只投影 `touchstart / touchend / pointerdown / pointerup / click` 布尔值，不包含路径、内容或任何认证/会话材料。迟到 click 的相对延迟使用页面接收 `touchend` 与 `click` 时的 wall-clock 采样计算，不使用可能复用的 DOM event timestamp，也不输出绝对时间。宿主断连时页面也会自行封存，不会因 click 尚未到达而重发 Create。该 document 的 Create lane 是 single-use；committed-unknown 会封存通道并拦截后续迟到 click，只有新的页面 generation 才能重新准入。随后立即向当前 CodeMirror host 输入文本；Android Activity 以 manifest `adjustResize` 请求标准 IME resize，不依赖系统从 `adjustUnspecified` 猜测 pan/overlay；同 breakpoint 的有效键盘 presentation（优先 viewport resize，必要时 current native inset fallback）必须保持同一 host 与 OpenDoc request；跨 generation pending 通过暂停并丢弃旧 transport 的 outbound edit frame 证明，只有 replacement generation 的产品 replay 能让后端首次看到该文本。editor mount 以 host owner 隔离，旧 surface 的迟到 cleanup 不会销毁新 editor 或吞掉第一笔输入；提交必须在 NoteGit history 中出现对应 message 后才算成功。
- Android 正式 target-host/emulator journey 退出时仍卸载精确应用包，并要求唯一规范 `Success`，不能吞掉 uninstall 失败；两个正式 producer 都把 preserve mode 钉死为 `0`。物理设备本地诊断可显式设置 `DEVE_MOBILE_ANDROID_PRESERVE_PACKAGE=1`，但只在精确包已经安装时准入；随后使用覆盖安装，并在每次退出时停止应用、以唯一规范 `Success` 验证 `pm clear` 后保留包。该快捷模式不能产生正式 receipt，且与任何 formal evidence path 同时出现时在安装前失败；业务失败优先保留，业务成功时任何 package 清理失败都必须阻断本轮。
- Android presentation adapter 是当前生成壳中 current-generation WebView Insets listener 槽的唯一 owner，必须原样返回 root Insets，不 consume/zero 或施加 native padding，并把 `imeVisible / imeBottomPx` 放入既有 generation/epoch presentation snapshot；detach/replacement 清理 listener，独立零尺寸 sibling observer 只负责 Insets lifecycle trigger。Web 优先采用标准 viewport/隐藏态基线，只有 viewport 未缩小时采用 usable native inset，不能双重偏移。该 presentation 输入不得影响 DOM/editor、writer 或 lifecycle authority，并以固定 `android_webview_ime_insets_applied` checkpoint 仅记录 generation、IME visible、WebView/decor-root bottom inset 与 WebView height，不记录输入内容或 authority 数据；IME 可见而 `bottom <= 1px`、越界或 geometry 无效时输出 `android_webview_ime_overlay_or_unavailable` 且不猜测高度。
- Android RemoteBrowser target-host smoke 必须同时接受 native 启动路径输出的精确、无敏感信息的 `RemoteBrowser + embedded backend absent` 模式标记，并在原生恢复意图前拒绝精确的 `embedded backend supervisor started` ownership 标记；不得用任何包含 `LocalBackend` 单词的宽泛日志正则推断 runtime ownership，因为恢复控件与失败闭合诊断也会使用该模式名称。supervisor 启动标记本身不得过度声明 shell 已完成 LocalBackend cutover；最终切换仍由 typed transition snapshot 与 fresh endpoint/session/scope 共同证明。
- Android RemoteBrowser 切回 LocalBackend 时以未导出、无 command/bootstrap/writer capability 的临时 recovery Activity/WebView 维持同一进程 lifecycle；验收不得把该 `about:blank` 锚点冒充 bundled-local surface，且必须在 fresh local `main` 建立后确认锚点已退休。
- Android recovery 的 committed-unknown 或退休后失败必须在锚点仍存活时先关闭候选 runtime，再启动无 Tauri/业务 authority 的独立进程 recovery Activity；该组件连续确认旧 PID 已退休后才创建 launcher task并退出自身。helper 调度确认后，旧进程在 failure snapshot 与有界 shutdown 完成的边界直接退休，不会再被普通 graceful-exit gate 阻塞。不得在旧 Tauri 进程直接启动新 `MainActivity`、使用桌面 `current_exe` spawn，或把未确认的 Activity 创建/退休回滚成可重试 RemoteBrowser。
- guest-service probe 返回未准入的 exit `224` 时，target-host smoke 必须输出有界、非敏感的响应诊断：只截取最多 `160` 个原始字节，在该固定前缀内完成 CR 归一化，并记录前缀字节数、样本行数、截断标记与 alphanumeric run 已折叠的 ASCII structural preview；不得输出原始响应或其全量稳定指纹。该诊断只观察固定只读 package/settings probe 的失败输出，不记录成功 package 列表，不得改变 classifier、稳定窗口、absolute deadline、install attempt 或原始失败码。
- Android emulator pin 必须从有界 `-version` probe 的 canonical banner 识别精确 version/build，
  不能接受只碰巧包含两个 token 的任意文本；同一 build 的 checksum-pinned cache publication
  由有界 build lock 串行化并在锁内复核现有 binary；既存 invalid entry 保留并 fail-closed，不自动
  删除一个可能正在使用的 build。renderer 也必须从本次 owned emulator 的有界
  日志前缀内全部 selection 证明实际使用批准的 `swangle`/software path。`-gpu swangle` 当前投影出的完整
  `vulkan_mode_selected:swiftshader gles_mode_selected:swangle` 有序 pair 表示 Vulkan 由 SwiftShader、
  GLES 由 ANGLE-on-SwiftShader（SwANGLE）提供，是当前 pin 唯一批准的 swangle 证据；其它 software
  token pair 不能作为兼容回退。缺失、冲突、未批准 pair 或 `swiftshader_indirect` 证据会在安装 APK
  和执行业务 journey 前失败；未来 pin/rollback 的不同 pair 必须先由新的 target-host evidence 批准。
- in-process embedded loopback service 的 auth/session bootstrap material 必须经 typed runtime launch options 传递，不得通过进程级环境变量写入/读回。

## 非目标

- 当前阶段不要求移动端提供完整原生系统分享、推送、相机等功能说明。
- 当前阶段不要求 Chrome MCP 覆盖真正的 Android/iOS 原生容器能力。
- 当前阶段不要求移动端后台长时 P2P 同步，也不把 native packaging 解释为签名/商店/物理设备 release readiness。

## Chrome MCP 验收实例

### MOBILE-UI-01: Drawer 与核心入口可达

前置条件：

- 使用移动端视口打开页面。

步骤：

1. 从屏幕左边缘向右滑，打开文件树 drawer。
2. 关闭 drawer，再从屏幕右边缘向左滑，打开 Markdown 标题大纲。
3. 从编辑器内容区的左右边缘重复上述手势，确认两侧 drawer 仍可达。
4. 执行短拖动、纵向滚动、多指操作，并点击靠边的真实按钮。
5. 打开左侧 drawer，切换到 External Changes、Source Control、Remote Import 或 Search。

期望结果：

- 关键入口可达、可关闭、不会卡死。
- drawer、outline、主内容区之间的切换语义清晰。
- 短拖动、纵向滚动、多指操作与真实按钮点击不会误开 drawer，也不会修改 Markdown 内容或 pending 状态。
- Remote Import 可独立打开；没有 checkbox、逐文件 Apply 或横向溢出，不会显示 raw locator/path/digest/detail。

### MOBILE-UI-02: Mobile 壳层一致性

前置条件：

- 页面处于移动端视口。

步骤：

1. 观察 top bar、bottom bar、内容区。
2. 尝试打开搜索或命令入口。
3. 观察只读、连接、状态栏信息是否仍可见。
4. 在 Android edge-to-edge 壳层记录状态栏/导航栏 Insets 与页面 canonical safe-area computed style。

期望结果：

- 移动端壳层服务于同一套核心工作流。
- 关键状态与命令入口不会因为窄屏而丢失。
- top bar 位于状态栏安全区内侧，bottom bar 与浮动控件位于系统导航区内侧；系统栏下方延续当前主题背景，不出现异色白边。

### MOBILE-UI-03: Mobile 多文件与 Diff 切换

前置条件：

- 页面处于移动端视口。
- 至少打开两个文档，并从 Source Control 打开一个 diff。

步骤：

1. 点击当前 surface 胶囊。
2. 在底部面板中切换到另一个文档。
3. 再次打开底部面板并切换回 diff。
4. 关闭 active diff。

期望结果：

- 底部面板分组显示 Documents 与 Diffs。
- 选择文档走受保护的文档导航；选择 diff 只恢复已有 diff session。
- 移动端 diff 始终使用 Unified View。
- 关闭 diff 不改变 staged、pending 或 commit state。

### MOBILE-UI-05: Mobile Source Control 正常显示

前置条件：

- 页面处于移动端视口。
- 当前 Source Control scope 可读；可处于只读或远端视角。

步骤：

1. 打开左侧 drawer。
2. 切换到 Source Control。
3. 观察 Source Control panel。

期望结果：

- Source Control 显示 `Confirmed Ledger Changes` 或 clean empty state，并保留 commit/history/graph read surface。
- 只读或远端视角下写动作被禁用，但 read list / diff 仍走 Source Control read gate。
- 未显式触发 ngit 诊断命令时，不显示 `ngit status 只能通过 CLI 查看` 作为 Source Control 的替代内容。

### MOBILE-UI-06: Mobile External Changes 正常显示

前置条件：

- 页面处于移动端视口。
- 当前 repo scope 可读，Projection Workspace 中存在外部修改。

步骤：

1. 打开左侧 drawer。
2. 切换到 External Changes / 外部修改。
3. 观察外部修改列表与行级动作。

期望结果：

- External Changes 显示 external unstaged / staged external groups 或 clean empty state。
- 行级 Open Diff、Stage / Unstage、Discard 与 `确认外部修改` 触控尺寸可用。
- External Changes 不显示 Source Control history / graph，也不把 `确认外部修改` 写成普通 Commit。

### MOBILE-UI-04: Native 双模式边界

前置条件：

- 已构建 native-packaging Mobile shell。
- 准备默认 `LocalBackend` 启动与显式 `RemoteBrowser` HTTPS origin。

步骤：

1. 默认环境启动 Mobile shell。
2. 检查 embedded loopback service、session handoff 与 Web shell 可用性。
3. 模拟 foreground reprobe，并检查 writer gate 状态。
4. 在后台期间终止当前 transport generation，再恢复前台并确认唯一 authority runtime 未重建、新 endpoint/session generation 被安装、旧 scope 写入被拒绝且非零 pending 未丢失；定向测试还要证明首个 pre-handoff admission failure 只会消耗一次有界重试，而 session handoff failure 与 unproven retirement 不会重试。
5. 在 Settings 中切换到 RemoteBrowser HTTPS origin，检查壳层只加载远端 origin且旧 embedded service 已有界退出。
6. 模拟 RemoteBrowser 失联，确认远端页面没有 backend facade/native IPC；通过平台原生 “Use Local Backend” 控件切换。
7. 确认远端 WebView 被销毁，bundled-local WebView 使用新的 loopback endpoint/session；fresh app-private data 先进入 zero-repo BootstrapUnbound，再经普通 UI Create 建立首个本地 repo 与 non-zero ready scope，且切换前后没有孤儿 embedded runtime。

期望结果：

- 默认 LocalBackend 可以启动 embedded loopback service。
- RemoteBrowser 等价于浏览器连接远端 Docker/Web URL。
- Settings 保存 remote 前必须完成 node-role 校验，校验失败不能写入 preference。
- RemoteBrowser 失联时保持只读且不暴露 native IPC；native 恢复入口可在不复用远端 authority 的前提下建立全新 LocalBackend runtime。
- 前台恢复后 UI 重新探测 service；写入仍受 repo writer gate 控制。
- 后端退出后恢复使用新的随机 endpoint/session，不扫描端口；pre-handoff admission failure 最多以另一组全新 endpoint/session material 重试一次，handoff failure 仍失败闭合；stale scope 被拒绝且 pending overlay 保留。
- app exit 后 transport、metrics、prewarm、watcher 与 P2P task 不残留；RemoteBrowser 全程不创建 embedded runtime。
- 后台长时同步不可被 UI 暗示为已支持。


# 06_repository.md - 仓库与分支体验篇

本章描述 repo / branch / spectator 的用户工作流。

## 功能目标

用户应当理解并感知：

- 当前自己正在操作哪个 repo
- 当前自己位于本地还是远端分支
- 何时是可写，何时是只读
- 从远端返回本地时会回到哪个工作上下文

## Operation 示例

- 原子操作示例见 `docs/features/operations/repo_open_doc.md`。
- 该示例将打开文档拆为打开 Quick Open、输入查询、选择文档、请求 OpenDoc、接收正文五个 user operations。
- 仓库切换流示例见 `docs/features/operations/repo_switch.md`。
- 分支切换流示例见 `docs/features/operations/repo_branch_switch.md`。
- SearchBox 文件操作共享壳层见 `docs/features/operations/repo_file_op_shell_routing.md`。
- 文档结构写操作流示例见 `docs/features/operations/repo_file_operations.md`。

## 功能项

### 1. 仓库切换

- 用户可以切换当前激活 repo。
- Source Control、Explorer、当前文档作用域应随 repo 切换而同步变化。
- 界面不应同时把所有 repo 混成一个全局工作区。
- 仓库展开界面应提供新增、设置本地 alias 与移除本地 repo 的入口：顶部新增按钮用于创建 repo，每个 repo 行的更多菜单用于修改当前 host 的显示 alias 或先打开backend removal preview。
- 普通移除仓库采用Prepare → Execute：点击移除只发Prepare；backend preview返回后打开单层确认面，
  分区显示preserved/deleted categories与typed warning/blocker，确认后才消费短期token。确认面不得使用
  browser原生confirm、展示host path/digest/raw detail或自行计算TTL；无backend token时确认按钮禁用。
  它会删除本机该repo的Ledger history与Deve-owned runtime state，但保留Projection Workspace容器、
  Markdown/附件、`.git`与其它非`.notegit`文件。确认文案必须准确说明两类结果，不能写成“所有数据已删除”或“仅从列表隐藏”。
- 最后一个repo可以移除；完成后界面进入`NoScope`空状态，仍可登录、查看诊断和创建首个新repo。没有fallback不应显示为删除失败。
- create/remove 的 repo list 与 scope 结果只在 watcher mount 最终 outcome 已知后更新；页面不得先显示成功再自行补偿。
- create 已提交但 workspace ingestion mount 失败时，新 repo 保留只读可见，当前 session 不自动切换。
- alias 修改只更新当前 host 的列表/标题显示；不停止 watcher、不移动 workspace、不改变可写状态、scope 或其它 peer 的名称。
- alias 缺失时显示完整 RepoId。不同 repo 可以使用相同 alias，但此时按 alias 选择必须要求用户明确 RepoId。
- CLI 支持 deterministic JSON 导出/导入 alias。导入遇到本机不存在的 RepoId、非法 alias、重复 RepoId 或单项失败时 warning + skip，最终完整列出跳过项与原因；其它有效项仍作为一个原子 accepted batch 应用。
- remove 成功后目标 repo 不再启动 watcher；remove 尚未提交即失败时，系统才可以恢复旧 repo 的 watcher。

### 2. 本地分支

- 本地分支是默认工作分支。
- 在本地分支下，文档编辑与 Source Control 写操作可用。

### 3. 远端分支 / Spectator

- 切换到远端分支后，用户进入只读旁观者模式。
- 只读状态必须可见，且编辑/提交类操作不能假装成功。

### 4. 返回最近稳定本地 Repo

- 用户从远端切回本地时，应优先回到最近一次稳定使用的本地 repo。
- 如果这个 repo 已不可用，系统才应走 fail-closed 的回退路径。

### 5. 仓库级只读与隔离

- 远端 repo 的只读限制不能影响本地 repo 的正常可写。
- 当前 repo 损坏或失效时，系统应提示恢复或回退，而不是静默绑定到别的 repo。

### 6. Remote Projection 与 Remote Import

- Remote Projection 只负责把当前 Markdown Projection Workspace push 到 WebDAV/S3，或把远端内容 streaming 给 project-owned import sink；它不再把 remote 直接 pull/overwrite 到 workspace。
- push 与 import capture 都执行 2048 文件、单文件 4 MiB、总 payload 64 MiB 的后端预算；单个 Markdown 在枚举后并发增长时也必须在上传前被二次校验并拒绝。
- Remote Import 以不可变 manifest/blob snapshot 建立独立 session。Prepare 完成前不写 workspace；Review 只显示 backend label、Added/Modified/Unchanged、typed blocker 与 typed diff。
- 用户只能整 session Apply 或 Discard；没有 checkbox、逐文件选择和 remote Delete。任一 blocker 禁用整个 Apply。
- Apply 通过 sealed whole-session Ledger transaction提交，事务内先保存“Ledger 已提交、Projection outcome pending”的 durable receipt，随后才执行 Projection writeback。成功收敛为 Written；失败与 durable fault 一起收敛为 Degraded。崩溃/重试从 Ledger 幂等恢复，不重复导入、不回滚 Ledger。
- Refresh 只重算已封存 snapshot：在 RepoId/branch/source/locator 仍 exact 时可把新 revision 绑定到当前 Ledger head 与 ignore snapshot；source/locator/branch/membership/tamper drift 不可重绑。要读取新的远端内容必须先 Discard 后重新 Prepare。
- `Preparing / Ready / Stale / Failed` session 只产生 warning，并由已确认的 Remove Execute 通过 Remote Import owner plan 显式清理；`Applied/Pending`、`Applied/Degraded` 与 unknown/corrupt artifact 才阻止 repo remove。普通 Remote Import cleanup pending 仍须显式 Discard/repair；alias 修改不搬 RepoId-based artifacts，也不使 session stale。
- Web / Command Palette 只提交 typed intent；backend 解析 repo scope、locator/profile、credential ref、session/revision 与 blockers。S3-compatible UX 只能选择 backend-defined profile handle，不收集 endpoint URL 或 secret。
- 旧 pull→workspace→External Changes 已由 B4 一次删除，不作为兼容能力；backend/CLI Remote Import 已激活，现有 RepoId/provider lifecycle coordination已存在，ownership-aware removal owner-plan由R4补齐，独立Web review surface由B5交付。正式命令面见`14_commands#remote-import-command-contract`。

## 非目标

- 当前阶段不支持任意创建用户自定义“feature branch”。
- 当前阶段不允许在 spectator/remote 视图中直接修改远端 ledger。

## Chrome MCP 验收实例

### REPO-FEAT-01: 本地 Repo 切换

前置条件：

- 至少存在两个本地 repo。

步骤：

1. 在当前 repo 观察 Explorer 和 Source Control。
2. 切换到另一个本地 repo。
3. 观察树、标题、变更列表和当前文档上下文。

期望结果：

- 当前界面完整切换到目标 repo。
- 不残留上一个 repo 的文档与变更状态。

### REPO-FEAT-02: 远端旁观者模式

前置条件：

- 存在至少一个远端分支或 remote scope。

步骤：

1. 切换到远端分支。
2. 尝试进入 Source Control 或编辑器写操作。

期望结果：

- 页面明确显示只读/旁观者状态。
- 写操作不会假装成功。

### REPO-FEAT-03: Remote -> Local 恢复

前置条件：

- 用户已在某个本地 repo 工作过。
- 然后切到远端分支。

步骤：

1. 从远端分支切回本地。
2. 观察最终回到哪个 repo。

期望结果：

- 优先回到最近一次稳定使用的本地 repo。
- 若该 repo 已不可用，系统显式走受控回退而不是静默绑定任意 repo。

### REPO-FEAT-04: 本地 Repo 管理菜单

前置条件：

- 至少存在两个本地 repo。
- 当前处于 local writable scope。

步骤：

1. 展开仓库切换界面。
2. 点击顶部新增按钮，创建一个新 repo。
3. 点击某个 repo 行右侧更多菜单，修改本机 alias。
4. 点击非当前 repo 行右侧更多菜单，执行移除。

期望结果：

- 新增 repo 后自动切换到新 repo。
- 上述自动切换仅在新 repo 成功 mounted 时发生；若 durable create 已提交但 mount 失败，新 repo 只读可见且当前 session 保持原 repo。
- alias 修改后列表与标题显示新名称，`RepoId`、scope、writer readiness 与 workspace path 不变；修改非当前 repo 不改变当前 scope。
- Prepare必须显示Remote Import owner返回的typed状态：未Applied的session作为warning并由Execute显式discard/cleanup；Applied/Pending、Applied/Degraded或unknown/corrupt artifact作为blocker。用户不需要在正常可清理状态下先跳到另一个页面手工清空。
- 移除后目标repo从普通列表消失，本机canonical`.redb`、workspace`.notegit`、locator、alias与owner-issued Remote Import capture均已删除；watcher/provider/session slot由各runtime退休而不是作为文件删除。persistent authority lock空文件保留为host协调身份；workspace root、Markdown/附件、`.git`、remote shadow与位于reserved removal roots之外的operator恢复输入保留。
- Prepare发现active operator recovery input与`.notegit`、canonical Redb或Remote Import target重叠时必须阻断。顶层`.notegit`或DB identity replacement不能靠同RepoId文本marker自动repair；child link/reparse entry只删除entry本身且external target保留。
- Web不得显示manifest/path/digest/token binding或raw cleanup detail，也不得自行推断blocker、TTL、fallback或repair动作。confirmation token只驻留当前connection内存并绑定认证session/connection；刷新或重连后必须重新Prepare。

### REPO-FEAT-05: Repo lifecycle 的 mount partial outcome

前置条件：

- 至少存在一个 Mounted local repo。
- 测试入口可分别让 create 后 mount 或 remove 前 final reconcile 失败，并可验证 alias store failure。

步骤：

1. 创建 repo 并让新 watcher mount 失败。
2. 修改另一个 repo alias，并注入 alias store write failure。
3. 对第三个 repo 执行移除并让 final reconcile 失败。

期望结果：

- create 返回“已创建但工作区摄取不可用”，新 repo 只读可见且当前 session 未切换。
- alias store failure 不改变旧 alias；成功 alias set 只更新 display，不发生 remount、scope 切换、Projection Fault 或 Remote Import stale。
- final reconcile 失败发生在 durable remove 前时，remove 不提交并可恢复旧 watcher；任何混合事实都进入 repair，不由 UI 猜测回滚。
- Execute先原子持久化token consumption与job admission，再关闭产品写门、quiesce provider、完成watcher E2，之后才进入authority Quiescing。任一pre-cut失败不得留下“token已消费但job不存在”的不可恢复状态。
- pre-cut失败必须逆序恢复authority、watcher、exact provider generation并释放Transitioning reservation；provider resume或其它补偿失败时repo保持typed readonly/repair，不得伪装成正常Active。
- durable remove已提交但optional fallback在最终publication前失效时，不绑定失效repo、不静默选择第三个repo，也不把成功删除改报为error。发起者与所有仍绑定removed RepoId的observer session各自提交新的`NoScope` epoch并撤销writer-ready；Web只消费backend最终RepoList/lifecycle outcome，清除对应pending remove/scope-switch intent，不丢弃editor pending overlay。
- membership remove的authority cut在短`Catalog -> Repo(target)` lane内原子替换该RepoId的bounded catalog record并轮换process-local generation，且不遍历session；旧binding从cut起立即拒写。session fan-out在permit外执行，前端不得实现旧两帧partial-stage或从`SC_REPO_NOT_SELECTED`推断删除成功。
- repo list/scope publication 只出现最终一次 typed outcome。
- cleanup成功后先fsync durable terminal result并释放authority lock handle，再best-effort投递session/network publication；投递失败不得阻止same-RepoId readmission。


# 08_ui_design_02_desktop.md - Desktop 壳层体验篇

本章描述 Desktop 端在宽屏工作台语义下应呈现的用户体验。当前 Chrome MCP 可通过宽视口的共享 Web shell 验证大部分交互行为。

## 功能目标

- 用户能获得稳定的 desktop-style workbench。
- 用户能在宽屏布局下高效访问 editor、diff、outline、chat、source control。
- 桌面壳层不应因为菜单、pin、panel 切换而产生语义混乱。

## 功能项

### 1. 宽屏工作台布局

- 用户应看到清晰的多列工作区。
- sidebar、editor、outline、chat、diff 等区域应在宽屏中合理分布。

### 2. 可调整的面板

- sidebar、display/editor 区域和右侧 AI Chat 面板应通过两条分界线调整宽度。
- 普通拖拽可把任一区域折叠到边缘；折叠后分界线仍可见，并可从边缘把区域拉回。
- Settings 隐藏 AI Chat 时，AI Chat 区域和它左侧的分界线应同时消失；这不同于拖拽折叠。
- 用户设置后的布局应保持稳定，不因刷新或切换 view 而混乱。

### 3. Change Review 同级视图

- Source Control 只显示 Confirmed Ledger Changes、commit、history/graph；External Changes 独立显示
  staged/unstaged workspace drift。
- Remote Import 是第三个同级 view，显示 immutable session、candidate rows、typed blockers 与
  whole-session Refresh/Apply/Discard。
- 三个 view 的列表、菜单、颜色语义应明确；可以共享 renderer/row/button primitive，不共享
  controller、state、notice 或 authority。
- Remote Import 不显示 checkbox、locator、host/provider/blob path、digest、credential 或 raw detail。

### 4. 命令与更多菜单

- activity bar、更多菜单、repo switcher、command palette 都应能稳定工作。
- `Pin/Unpin` 与“切换视图”的语义应严格分离。

### 5. Native 双模式

- Desktop native-packaging 默认以 `LocalBackend` 模式启动，包含本地受控后端、zero-repo host registry 初始化、loopback endpoint、session handoff、健康探测和重启协调；不得为启动成功而自动创建默认 repo/projection。
- LocalBackend 的 `deve_cli serve --native-loopback` 后端应随 Desktop 父进程生命周期停止；Windows target-host 关闭或终止 Desktop 后不应留下孤儿本地后端。其它 target-host 在具备等价平台约束前不得宣称同等级别的异常终止保护。
- Desktop 可通过启动参数 `--remote-url https://host[:port]` 显式切换为 `RemoteBrowser` 模式，把壳层作为浏览器连接到远端 Docker/Web 的 HTTPS origin；脚本化/诊断启动仍可使用 `DEVE_NATIVE_REMOTE_URL`。
- Desktop bundled LocalBackend Settings 提供 Backend section，可校验并切换到 Remote Backend。默认 Local Backend 不要求用户单独启动后端。
- Remote Backend 必须先校验远端 HTTPS origin 的 `<origin>/api/node/role`，校验成功后才能保存；失败时 Settings 显示结构化失败反馈。
- RemoteBackend 失联时 UI 沿用浏览器锁屏/只读语义；远端页面不显示可调用 IPC 的恢复按钮。Desktop 原生主菜单和托盘中的 “Use Local Backend” 通过 host coordinator 保存 local preference 并重启壳层。
- `RemoteBrowser` 不启动本地后端，不注入本地 endpoint/session bootstrap，不注册 native bridge/Tauri commands，也不把远端 URL 保存为本地 writer authority。
- `RemoteBrowser` 主 WebView 由 native 以已校验 HTTPS `WindowConfig` 直接创建，不通过 bundled 页面或远端页面的 init-script redirect 过渡。
- 单独存在 `__TAURI_INTERNALS__` 不代表拥有 LocalBackend capability；普通 Docker 浏览器和 RemoteBrowser 均不注册 backend facade。
- LocalBackend 切换到 RemoteBrowser 必须在停止 sidecar 后重启壳层，不在同一 native process 中直接导航远端 origin。
- `RemoteBrowser` 只接受 HTTPS origin；包含 userinfo、query、fragment 或业务子路径的 URL 必须被拒绝。
- 文档、ledger、source-control、search 与 repo 写入仍必须经过本地 server/core writer gate。
- service 端口、session secret 与 P2P token material 不应出现在 URL、日志、Web localStorage 或可见 bootstrap payload。
- WebView native session cookie 安装失败不得让 Desktop 崩溃，也不得产生假 writer-ready；壳层只记录固定诊断，Web auth probe 收敛到 SessionInvalid/Unauthorized。
- Desktop host 优先验证显式 `DEVE_GIT_EXECUTABLE`；未配置时可从宿主绝对 PATH entries/PATHEXT 解析并 canonicalize Git。sidecar 只接收该绝对路径或互斥的 `DEVE_GIT_EXECUTABLE_UNAVAILABLE=1`，不继承完整 PATH/PATHEXT，也不在 unavailable 时回退 executable search。
- 显式 Git 路径无效时不回退；Git 缺失只让 mirror/import/export/push unavailable/out-of-sync，不阻断 LocalBackend、native session 或 NoteGit commit。
- Windows 已安装包的真实 UI smoke 使用隔离数据根、隔离 WebView2 profile 与 WebView2-assigned ephemeral CDP port 驱动 native WebView；exact diagnostic marker 由 Desktop host 以 programmatic WebView option 注入固定 `--remote-debugging-port=0`，以覆盖 elevated target-host 忽略环境 browser flags 的情况。marker 不接受任意 browser arguments，应用自身的普通启动路径不开放 CDP；该证据不声称覆盖宿主 WebView2 policy 或进程外注入。smoke 必须先证明新鲜数据根以 `BootstrapUnbound(scope_nonce=0)` 启动、没有默认 repo/projection且不声称 writer-ready，再通过 Web typed intent 完成首次 Create 并进入 backend-projected `ready`，随后完成编辑、commit/history、Settings 键盘焦点约束，并确认关闭后无孤儿 sidecar；它仍只提交 UI intent，不能绕过后端 authority。已绑定repo移除后的正式`NoScope`仍必须使用严格递增的非零scope nonce。

## 非目标

- 当前阶段不要求 Chrome MCP 覆盖真正的原生窗口管理能力。
- 快速 startup marker 只属于 entrypoint probe，不单独构成 packaged UI 可用证据。
- 当前阶段不把 Desktop native packaging 解释为签名 release readiness；LocalBackend 与 RemoteBrowser 仍需各自独立 smoke 验收。

## Chrome MCP 验收实例

### DESKTOP-UI-01: 宽屏工作台稳定

前置条件：

- 在宽视口打开应用。

步骤：

1. 观察 sidebar、editor、right panel、status 区。
2. 打开一个文档，再进入 diff、Source Control、External Changes 或 Remote Import。
3. 观察布局是否仍然清晰稳定。

期望结果：

- 宽屏工作台结构稳定。
- 用户不会失去当前区域与控制入口的上下文。

### DESKTOP-UI-02: 更多菜单与固定语义分离

前置条件：

- 宽视口下进入 activity bar 或侧栏。

步骤：

1. 打开 `More(...)` 菜单。
2. 点击某个 view 切换项。
3. 再点击 `Pin/Unpin`。

期望结果：

- view 切换只切换 view。
- `Pin/Unpin` 只修改固定状态，不会误触发其他动作。

### DESKTOP-UI-03: Native 双模式边界

前置条件：

- 已构建 native-packaging Desktop 包。
- 准备默认 `LocalBackend` 启动与显式 `RemoteBrowser` HTTPS origin。

步骤：

1. 默认环境启动 Desktop shell。
2. 检查本地 loopback service health、native session handoff 与 Web shell 可用性。
3. 切换到 RemoteBrowser HTTPS origin。
4. 确认远端页面没有 native bridge、`ipc.localhost` 请求或 CSP 错误。
5. 通过 Desktop 原生菜单/托盘切回 Local Backend。
6. 检查壳层只加载远端 origin，且不启动本地 service 或注入本地 bootstrap；切回 local 后进程重启、重新启动本地 service 并取得新 session/scope。

期望结果：

- 默认 LocalBackend 可以启动受控 local service，并且 UI 写入仍经过本地 server/core writer gate。
- RemoteBrowser 等价于浏览器连接远端 Docker/Web URL。
- Settings 保存 remote 前必须完成 node-role 校验，校验失败不能写入 preference。
- RemoteBrowser 失联时 Desktop 原生菜单/托盘入口可切回 LocalBackend；远端 DOM 不拥有该操作。
- URL、日志、localStorage 与 bootstrap payload 不暴露 service secret 或 P2P token material。


# 15_release.md - 交付与分发体验篇

本章描述用户或部署者如何获得、运行、更新和理解当前交付形态。

原子操作示例：[`operations/release_ci.md`](./operations/release_ci.md)

细粒度操作链：
[`release_tag_dispatch.md`](./operations/release_tag_dispatch.md),
[`release_quality_gates.md`](./operations/release_quality_gates.md),
[`release_artifact_publish.md`](./operations/release_artifact_publish.md),
[`release_delivery_verification.md`](./operations/release_delivery_verification.md)

相关技术栈操作链：
[`tech_stack_platform_release_channel.md`](./operations/tech_stack_platform_release_channel.md)

## 功能目标

- 部署者应知道有哪些主要分发形态。
- 用户应能理解当前运行实例来自哪种交付方式，以及升级后的预期行为。

## 功能项

### 1. 分发形态

- Web / Server / Docker 是当前主要交付面。
- Docker/Server 当前主通道是单个 `deve_cli` 二进制；当 CLI 在 `trunk build --release` 之后构建时，前端静态资源会被编译进二进制。
- 首个公开 tag 已冻结为 `v0.1.0 Public Preview`；`docs/registry/release-freeze.json` 是版本、渠道、artifact/control set 与 exact-version accepted gap 的唯一当前 authority。只有 `release.yml` 直接监听 tag；真正的构建与 target-host 验收由 tag 前手动 `release-candidate.yml` 完成。候选输入版本必须与 workspace、Desktop Tauri、Mobile Tauri 和 Android fallback 逐字节一致，所有 receipts 和制品绑定同一 HEAD。聚合器验证后封存 candidate bundle；maintainer 必须创建 annotated tag，并用唯一 `Deve-Acceptance-Aggregate-Run: <run-id>` trailer 绑定该 aggregate。tag workflow 只提升该 bundle，禁止重新 build、package、rename 或选择“最新”但未绑定的 run。Windows x64 MSI/NSIS、恰好一个真实 host architecture 的 macOS DMG、已签名 Android ARM64 APK、`linux/amd64` Docker archive、source/image SPDX 2.3、checksums 和 attestations 作为一个 allowlisted set 被复核；资产先上传到 draft，远端名称与 SHA-256 完全一致后才公开。Linux Desktop、iOS、standalone CLI 与 universal macOS 不在 first-tag artifact set。
- Docker release image 在 candidate workflow 只构建一次，并以 `org.opencontainers.image.source` 绑定公开源码仓库；runtime/login、双客户端、离线恢复、Source Control、External Changes 与 P2P gap/recovery 必须运行该 exact image。候选封存 Docker archive SHA-256 与 image ID；tag 后 load 同一 archive，成功后才 push Docker-safe version tag。stable 只有在 SemVer 与 Git ancestry 均前进时才更新 `latest`，prerelease 不更新；冻结为 `public-preview` 的 `v0.1.0` 必须发布为 GitHub prerelease，且不得更新 GitHub/GHCR `latest`。GHCR version tag 必须在空 Docker credential context 中可匿名 pull 且 image ID 不变，随后才能公开 GitHub Release；首次 package 默认 private 时 promotion 应保持 draft 并等待显式 public visibility 操作。stable 的两个远端 tag 必须解析到同一 manifest digest并生成 registry digest attestation。
- Windows/macOS public-preview packages 可以 unsigned；Android 缺 signing secret 时的 unsigned APK 只能作为非候选诊断产物，绝不能进入 candidate allowlist或替代 signed ARM64 APK。任何这些 artifacts 都不等于 notarization、store 或 physical-device readiness。
- Android GitHub target-host lifecycle 运行同一 HEAD 的 x86_64 emulator package；封存的 ARM64 APK 另经严格签名与 signer 复核。前者证明功能与 WebCrypto capability，后者证明候选字节和签名身份，不能把 x86_64 receipt 写成 ARM64 逐字节安装证据。
- Android 定向 workflow 先并行构建 exact-HEAD APK artifact 与 Rust acceptance/fixture binaries，再让 LocalBackend、RemoteBrowser 在独立 runner/emulator 上并行消费同一 SHA-256 清单；consumer 禁止重建 APK，receipt 仍按 journey 分开，最终汇总不提升证据等级。物理实机仍串行，避免共享 package/Activity/IME/WebView 状态互相污染。
- Android emulator 不稳定时使用独立手动 admission diagnostic：同一 exact HEAD 只构建一次 x86_64 debug APK，matrix 固定 pinned emulator、API 37 system image 与 `swangle` renderer，只逐级改变 gfxstream memory feature policy（默认值、仅 CLI `GLDirectMem`、CLI `GLDirectMem + HasSharedSlotsHostMemoryAllocator`），并固定重复三次 cold boot、guest-service 稳定准入、安装与 `system_server` 连续性检查。每轮都从有界 emulator 日志解析唯一的实际 Vulkan/GLES renderer pair 与内部日志键 `GlDirectMem`、`HasSharedSlotsHostMemoryAllocator` 的实际状态；summary 会拒绝 APK、system image、pinned emulator identity、renderer、feature policy、实际状态或三轮观测漂移。control 稳定时才可保留 control；control 不稳定时，只有实测 `1/1` 的完整 conjunction 三轮稳定才可推荐，`1/0` 只作为负对照。主日志单文件和 variant 总上传量均有固定预算。其日志和 JSON 只用于选择后续 gate 配置，不是 receipt、candidate、签名或 tag-ready 证据，也不会自动修改正式 release gate。
- Exact-HEAD admission run `30694491880` 已在同一 APK、pinned emulator `36.6.11.0` build `15507667`、API 37 revision 6 和实际 `swiftshader/swangle` renderer 下证明：默认 `0/0` 与仅 `GLDirectMem` 的 `1/0` 均为 0/3，完整 `GLDirectMem + HasSharedSlotsHostMemoryAllocator` 的 `1/1` 为 3/3。因此正式 Android target-host gate 固定使用完整 conjunction，并在安装前从 owned emulator 的有界日志确认实际 `1/1`；参数被忽略、状态缺失/冲突或 runtime identity 改变时均 fail-closed，且不同 pin/image/renderer 仍需新的三轮 admission 证据。
- Android target-host gate 只接受有界 canonical emulator binary identity 与实际 renderer 日志证据；
  启动参数本身不证明 renderer，松散 version/build token 也不证明 emulator binary。
- 后端不会把仍含 Trunk development live-reload 标记的 `index.html` 当作 release 前端服务。显式 `DEVE_STATIC_DIR` 命中该类文件时启动应 fail-closed；嵌入式前端命中该类文件时应退回非前端交付形态，并由浏览器 smoke 证明真实 release frontend 是否可用。
- 其它客户端交付形态可以存在，但成熟度应明确。
- 首个公开 tag 不发布 Linux GTK3/WebKitGTK 4.x native artifacts；Linux 用户使用 Web / Server / Docker 交付面。
- `v0.1.0 Public Preview` 接受一个明确的 Windows 已知限制：短时间内对 Projection
  Workspace 执行数千个外部文件变更时，目录树与 External Changes 可能暂时陈旧，极端
  情况下后续外部变化也可能要到重启后才重新出现。执行数千文件规模的 Git checkout、
  解压、批量复制、重命名、删除或同步操作后，应先重启 Deve，再继续编辑或提交。该限制
  不表示 Ledger 既有事实损坏，但未摄取的外部内容可能被后续 projection writeback 覆盖。
  官方稳定 notify family 提供等价 overflow 恢复、dependency identity 单一且三进程
  exact-HEAD Windows receipt 通过后，必须整体删除该 accepted gap。
- candidate 阶段任何 native build、signing、target-host、manifest 或 attestation 失败都发生在公开 tag 前，不得发布 GHCR 或 GitHub Release。candidate/aggregate artifact immutable，失败后必须 fresh dispatch，禁止覆盖同一 run ID。promotion 阶段仍不是跨服务强事务；若 GHCR 已 push 而后续步骤失败，Release 必须保持 draft并把状态明确报告为 partial delivery；只允许同一 sealed candidate 做幂等恢复。
- candidate / target-host 只要会触发 `native-packaging` compile-time context，就必须先用同一 HEAD 构建真实 `apps/web/dist`；不得依赖 runner 残留、空目录或占位前端绕过 `frontendDist` 校验。
- Mobile pre-package compile/test 只能读取 clean checkout 中受版本控制的输入；被忽略的 Tauri/Wry Android generated source 只能在后续 package build 中物化。仓库单元合同只校验受控 ProGuard/JNI keep rule；同一 exact-HEAD/architecture 的 minified release-variant APK 必须经 ephemeral diagnostic signer 后在 owned emulator 上真实安装，并在有界 deadline 内以同一规范 app PID 的连续两次观测证明保持启动，才能证明生成类、R8 与 JNI 的联合可用性。该准入只容忍首个 PID 后一次 Android 进程表记账空窗；PID 替换、持续缺失、探针故障或超时仍 fail-closed，禁止用固定 sleep 后的单次进程快照代替，也禁止单个 ADB probe 越过该 deadline 的剩余预算。release proof 结束时必须验证其 package、launcher 与 app process 已全部退役；随后仅由被选中的 LocalBackend 或 RemoteBrowser journey 唯一负责安装并首次启动 debug APK、继续承担 CDP writable journey。外层编排不得预装同一 debug APK 后再让 journey 执行 `adb install -r`。两类 APK 与证据不得互相冒充，也不得把诊断 signer 写成候选签名身份。
- candidate、普通 CI、Docker builder 与 native target-host jobs 必须使用根 `rust-toolchain.toml` 规定的精确 Rust 1.97.0；浮动 `stable`、minor-only pin 或与 Cargo MSRV 不一致的 job 必须在构建前失败。
- Windows packaged UI gate 必须驱动已安装 Desktop 的真实 WebView，覆盖 native session、创建/编辑、commit/history、Settings focus trap 与关闭后 sidecar 清理；快速 marker startup probe 仍保留，但不能单独证明 UI 可用。
- Windows LocalBackend、NoteGit 与安装/卸载 smoke 分别覆盖 MSI 和 NSIS；RemoteBrowser/native recovery 在共享 Desktop runtime payload 上由 NSIS 安装面执行一次，其证据不扩张为 MSI installer-engine 的 RemoteBrowser 声明。
- Windows RemoteBrowser fixture 的最终 state 必须原子发布，清理权限来自可解析且 owner/execution
  identity、lifecycle kind 和登记资源实时 owner 匹配的 state；worker 中断后的 startup ownership
  state 也必须先证明 source/resource shape、live process token 与 container label。两种预检都必须
  先于 secret 删除。主失败与
  cleanup failure 必须同时报告，stdout/stderr 退出后仍受总预算，
  pipe handle inheritanc

## 数学公式样例

$$
\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}
$$

$$
P(|X_n - \mu| > \varepsilon) \le e^{-n I(\varepsilon)}
$$

$$
\lim_{n\to\infty} \frac{1}{n}\log P(S_n/n \in A) = -\inf_{x\in A} I(x)
$$

$$
\begin{pmatrix} a & b \\ c & d \end{pmatrix}^{-1} = \frac{1}{ad-bc}\begin{pmatrix} d & -b \\ -c & a \end{pmatrix}
$$

$$
\sum_{k=1}^{n} \binom{n}{k} p^k (1-p)^{n-k}
$$

$$
\mathbb{E}\left[\sum_{v\in V} \mathbf{1}\{\deg v = k\}\right]
$$
