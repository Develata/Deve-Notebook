# StickyMD 共享模块评估（O6，2026-11-19）

> 历史记录。现行范围与状态见 [README.md](../README.md)。

- 问题：StickyMD 有哪些模块值得抽成独立 GitHub 仓库，供 Deve-Notebook 与 StickyMD 共用（O6）。
- 判据（所有者，2026-11-19）：只有两边**设计完全一致**的模块才抽出共享；否则为 Deve-Notebook 的笔记形态单独定制。
- 依据：StickyMD `main`（`1fb1894`）的 workspace、各 crate 源码与 `docs/plan/`；Deve-Notebook 的 `architecture.md`、ADR 0017、0020、0021。
- 标记：[V] 已在源码或文档中核对；[I] 推断。

## 结论

没有一个模块满足"设计完全一致"，所以不建共享仓库。需要的部分按旧代码复用的同一规则逐项移植：带出处、带测试，此后各自演化【定 D22】。

最值得移植的是两块：

- **数学引擎**：RaTeX 适配、两级缓存、tiny-skia 画笔。
- **AI 公式定界符一键转换**：语义规则与测试用例。

两块都要按 Deve-Notebook 的需求改接口。

## 逐模块对照

| StickyMD 模块 | 在 StickyMD 中的设计 [V] | Deve-Notebook 的不同需求 | 结论 |
|---|---|---|---|
| `stickymd-core`（约 2.8k 行） | 单文档运行时权威 `DocumentState`；文本存储 v1 是 `String`，接口含 `replace_all`；generation 校验；UTF-8 `TextDelta`；有界撤销 | 账本加 CRDT、Frontier、按作者的持久撤销、rope、多文档（ADR 0017） | 不用 |
| `stickymd-render/source`（约 3.6k 行，含测试） | 整篇一个 cosmic-text `Buffer`，用 `shape_until_scroll` 只排到可见区 | 实时渲染是默认模式（ADR 0021）；10 万字文档要文档级高度索引；作者栏、重叠标记、在场者 | 参考，不移植 |
| `stickymd-render/preview`（约 14.8k 行，含测试；不含下面的语义转换） | 整篇 Comrak 解析成 `OwnedDocumentTree`，再到 `RenderTree`、排版、绘制；单线程 worker；源码大小有上限 | 块级增量；与实时渲染共用源码与渲染位置的映射；链接按 ID；Phase 5 只读 Web 视图要服务器端渲染 | 参考；表格布局、复制选区、本地图片边界可逐项移植 |
| `stickymd-render/math`（约 1.6k 行） | RaTeX 0.1.14 → `DisplayList` → 自研 tiny-skia 画笔；布局与光栅两级按字节 LRU；单文档上限 2000 个公式、单式 64 KiB；接口为 `pub(crate)` | 仓库级宏预载（RaTeX 0.1.16 的 `Parser.gullet.set_macro`）；文档级连续编号；`\href` 白名单；Phase 5 只读视图要 SVG；缓存键要含宏哈希 | 最接近，但不一致；**首选移植对象** |
| `math_action`、`preview/semantic_conversion`、`math_text`（约 1.6k 行） | `$` 一键动作：先连接等号行，再把 `\(…\)`、`\[…\]` 转成 `$`、`$$`；产出整篇新文本加位置映射 | 需要最小编辑列表并生成 Op，公式内部字符保留原作者；解析选项随本仓库方言 | 移植语义与测试用例，接口重写 |
| `stickymd-app`（约 22.7k 行） | intent、coordinator、配置、I/O worker、保存、恢复、冲突 | host 进程、命令目录、投影任务（architecture §5、§6） | 不用 |
| `stickymd-desktop`（约 21.4k 行） | 便签形态的控件、壳、滚动、搜索 | 多文档、标签页、审阅、检查器 | 参考键位表与滚动手感 |
| `stickymd-posix` | 原子替换写文件、单实例锁 | 投影用原子交换加备份哈希核对（architecture §6）；单 host 由 redb 文件锁与 IPC 决定 | 不用 |
| 字体（`system_fonts`、`preview/fonts`、`glyph_cache`） | Windows、macOS 的字体发现与回退 | 另需 Android 与 Linux | 参考 |

为什么连最接近的数学引擎也不共享 [I]：

- 共享仓库的成本是持续的：两边要对齐依赖版本（StickyMD 钉住 RaTeX 0.1.14、comrak 0.59），要对齐发布节奏，接口还要冻结。
- 复制的成本是一次性的。
- 而两边需求正在分叉：宏、编号、SVG 输出、实时渲染下的增量。

重新评估的触发条件：将来某一层在两边的接口与依赖版本都已冻结且相同（例如纯 `TeX → DisplayList` 层）时，再考虑抽出。

## 数学定界符：渲染与一键转换【定 D21】

所有者决定（2026-11-19）：数学是第一优先级。AI 生成内容里大量使用 `\(…\)` 与 `\[…\]`，所以必须渲染它们，并像 StickyMD 一样提供一键转换，让文件收敛到 `$` 语法。下面的落地方式是【议】。

- **渲染**：
  - 识别四种定界符：`$…$`、`$$…$$`、`` $`…`$ ``（及 ```` ```math ````）、`\(…\)`、`\[…\]`，即 comrak 的 `math_dollars`、`math_code`、`math_latex`。
  - 代价：CommonMark 中 `\(` 原义是转义括号，开启后这类文本会被当作公式。所有者接受这一代价。
- **一键转换命令**（命令名草稿 `math.convert-delimiters`）：
  - 范围：选区，或整篇。
  - 语义沿用 StickyMD `docs/plan/07_editor_and_ime.md` 的"AI 数学分隔符语义转换"合同 [V]：
    - 先连接等号行，再转换定界符；
    - `\(SOURCE\)` 变为 `$SOURCE$`，`\[SOURCE\]` 变为 `$$SOURCE$$`，只替换定界符字节；
    - 只认 Comrak 识别出的公式节点；已有 `$` 公式、行内与围栏代码、普通文本、残缺定界符都不变。
  - 等号行连接是 comrak 按块解析 display math 之前的补丁（kivikakk/comrak#880），升级 comrak 后重新评估。
- **账本语义** [I]：
  - 命令输出最小编辑列表，而不是整篇新文本。
  - 每处只改定界符字节，公式内部字符保留原作者。
  - 执行者记为本次编辑的作者；审阅者也可以在 agent 的提案分支上执行。
- **适配面**：桌面工具栏按钮、命令面板、CLI、MCP 调用同一条命令（L1）。agent 的 skill 文档要求新写的公式用 `$` 形式。
- **依赖方向** [I]：语义分析需要 comrak，所以在 `deve-render` 一侧算出编辑列表，再经普通编辑命令提交。`deve-core` 不因此依赖 comrak；若实现中发现需要 core 直接依赖 comrak，属于依赖方向变更，需另行批准。
- **comrak 版本**：StickyMD 记录 comrak 0.59 删除段首链接引用定义后不调整该段的起始行，导致段内行内位置上移，1.0.0-rc.1 起修复 [V，StickyMD 合同文本]。实时渲染依赖源码位置的精确映射，所以 O5 选型时优先考虑 comrak 1.0 稳定版【议】。
- **StickyMD `$` 按钮的两个已知限制**：2026-11-19 在 StickyMD `1fb1894` 上核实。方法是在临时 crate 里直接调用 `join_math_equals_lines` 和 `run_math_action`。所有者判定两者都作为已知限制保留，StickyMD 不改行为；这两条已写入 StickyMD plan 07，并加了锁定测试（分支 `docs/math-action-known-limits`，提交 `8f8a4e3`，基于 `feat/phase-17-copy-notices`）。Deve-Notebook 是独立项目，移植时按 ADR 0022 只取所需逻辑，这两处不照搬。
  - **文本参数内的等号行** [V]：等号连接不区分 `\text{…}`、`\mbox{…}` 参数，例如 `\[\text{a`、`=`、`b}\]` 会变为 `\text{a=b}`，渲染从"a = b"变为"a=b"。所有者认为这种写法罕见、语义未变，可以接受。Deve-Notebook 的 ADR 0022 §6 更严：不能确认含义不变的连接一律不做，并把这个例子列为必须保持原样的验收用例。
  - **以孤立 CR 分行的文档** [V]：StickyMD plan 05 把孤立 CR 当普通字符，编辑器和预览的源码映射只按 `\n` 分行，comrak 却把 CR 读作换行。所以这类文档上整个 `$` 按钮都不生效，不只是等号连接，连普通 `\(x\)` 也不转换，字节保持不变。Deve-Notebook 不规范化字节，按 ADR 0022 §2 三种换行都要识别。

## 移植规则

与 roadmap"旧代码复用"相同：

- 读 StickyMD 源码，把逻辑移植进本仓库对应 crate；
- 在模块头注明出处（StickyMD 提交号与路径）；
- 移植对应测试，再补上 Deve-Notebook 需求的测试；
- 不整体搬运。

两边都是 MIT 许可，同一所有者。
