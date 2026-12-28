# 竞品调研：Obsidian 与开源 Markdown 笔记（2026-11-19）

> 历史记录。现行范围与状态见 [README.md](../README.md)。

- 状态：研究证据，不是契约。被采纳的建议另以 ADR 或 `architecture.md` 记录；本文所有建议都是【议】。
- 范围：Obsidian（重点）；开源的 Logseq、SilverBullet、Joplin、Zettlr（次重点），Foam、TriliumNext、HedgeDoc、Anytype、MarkText（简查）；编辑器架构参照 CodeMirror 6、Zed、Xi、cosmic-text、ropey。选择规则：本地或自托管的 Markdown 笔记，或在我们三层优先级之一上有可借鉴的公开实现。同步与 CRDT 已在 `2026-11-crdt/` 覆盖，本文只引作旁证。
- 方法：只用一手来源（官方文档、源码、官方博客与更新日志），抓取日期均为 2026-11-19；另在本机做了解析基准与退化实验，代码在 `2026-11-19-competitor-bench/`（独立 crate，不属于根 workspace）。四份子调研由 Sonnet / Haiku 子代理完成，综合与排序在主会话。
- 复核范围：主会话亲自核对了 comrak 0.59 与 RaTeX 0.1.16 的源码、全部本机测量与退化实验、KaTeX 与 MathJax 的功能页，并抽查了子代理引用的五处源码（Logseq 正则改链注释、Joplin 放弃词级合并、Zettlr 文件缓存注释、Zettlr 重命名改链、SilverBullet 链接解析）。其余 [V] 由子代理在抓取的页面或源码上核对。
- 标记：**[V]** 已在抓取的页面、源码或本机实测中核对；**[I]** 推断；**[U]** 未核实。
- 优先级按所有者要求：①范式与标准 → ②体验（性能、内存、架构） → ③功能。

## 0. 结论

1. **范式层最值得学的是 Obsidian 的立场，不是它的方言。** "File over app" 主张数据活在用户掌控、日后易开的文件里 [V]；但 Obsidian 自己的帮助页承认 wikilink、注释、高亮在别的应用里可能显示成纯文本，块引用在 Obsidian 之外不工作 [V]。建议把投影文件的方言收紧为"CommonMark + GFM + 一小组在 GitHub/Pandoc 有文档、且在不支持的渲染器里退化后语义不变的扩展"，并给新增语法定五条判据（§1.2）。
2. **机器状态不进文件，是我们相对竞品的结构性优势。** Logseq 的 `id::`、Obsidian 的 `^block-id`、Joplin 附在正文后的元数据、SilverBullet 的 baked sections 都把应用状态写进用户文本 [V]。我们的 DocId、字符 ID、作者都在账本里，投影文件不需要任何 ID。应把"投影字节等于账本正文、不写机器状态"写进契约。
3. **链接用标准相对路径，重命名时由 core 改写入链。** agent 拿到相对路径能直接用文件工具打开；Obsidian 默认开启的"自动更新内部链接"值得借，实现上要用 ID 级反向索引，而不是 Logseq 式的正则替换 [V]。
4. **数学：引擎都能做宏和编号，但竞品没有把"仓库级共享宏"做成用户可见的约定。** KaTeX 支持 `\newcommand`、`\tag` 和渲染选项里的预定义宏，MathJax 还支持 `\label`/`\eqref` [V]；Obsidian 帮助、API、更新日志都没提宏、preamble 或编号 [V，缺失]，其余竞品同样未见 [I/U]。RaTeX 0.1.16 支持 `\tag`、自动编号、`\newcommand` 和可预载的宏表，不支持 `\label`/`\eqref` [V 源码]。仓库级宏文件（普通文本、agent 可读）成本低、价值高。
5. **性能：解析本身很便宜，瓶颈在解析之后。** 本机 comrak 0.59 全量解析 10 万字 p50 约 1 ms；同版本再拷成 StickyMD 式的 owned 树，总耗时约为纯解析的 2.7 倍；同一 StickyMD 基准在其 Windows 机器上 p50 16.98 ms，比本机慢约 4.8 倍 [V，数字]。由此推断，在慢机上"每键全量解析加整树处理"就会吃满 16.7 ms 预算，增量应做在投影与排版层：块级脏区、视口排版、文档级高度索引、公式缓存（§2）[I]。
6. **克制清单比功能清单更重要**（§4）：不做 wikilink 生成、块 ID、可执行或查询块、DB 权威加单向 Markdown 镜像、进程内全权限插件、默认语义搜索。

## 1. 范式与标准

### 1.1 竞品写进文件的非标准语法

"GFM 渲染器中"指不认识该语法的普通 GFM 渲染器的表现；comrak 列为 0.59.0 的选项名 [V 源码 `src/parser/options.rs`]。

| 语法 | 谁写进文件 | 规范地位 | 普通 GFM 渲染器中 | comrak 0.59 | 建议 |
|---|---|---|---|---|---|
| `[[Note]]`、`[[Note\|alias]]` | Obsidian（可关）、Logseq、SilverBullet、Foam、Zettlr | 无；Pandoc 有 `wikilinks_title_*` 扩展 | 原样文字；目标须按各应用私有规则解析 | `wikilinks_title_after_pipe` / `_before_pipe` | 不生成；读到原样保留 |
| `![[x]]` 嵌入 | Obsidian | 无 | 原样文字 | `wikilinks_ignore_embeds` | 不生成 |
| `^block-id` 与 `[[N#^id]]` | Obsidian | 无 | 行尾噪声；官方称 Obsidian 外不工作 | 无 | 不生成 |
| `id:: <uuid>`、`key:: value`、整文件按大纲重写 | Logseq OG；Logseq DB 版的 Markdown 镜像也写 `id::` | 无 | 列表项里的文字 | 无 | 不做 |
| `%%注释%%` | Obsidian | 无 | 注释内容直接显示出来 | `ofm_comments` | 不生成；需要注释时用 HTML 注释 `<!-- -->`（CommonMark HTML 块） |
| `==高亮==` | Obsidian | 无 | 原样 `==` | `highlight` | 不生成 |
| `> [!type]` 任意类型、`+`/`-` 折叠 | Obsidian | GitHub、GitLab alerts 只定义 5 类 | 5 类在 GitHub 渲染为提示；其余是普通引用块 | `alerts`（5 类，实测 `[!theorem]` 退化为引用块）、`ofm_callouts` | 只用 GitHub 的 5 类 |
| YAML front matter | 几乎全部 | Pandoc `yaml_metadata_block`；GFM 未定义；GitHub 显示方式 [U] | 纯 CommonMark 下变成分隔线加一个 setext 二级标题 [V 本机] | `front_matter_delimiter`，回写与输入逐字节相同（文档测试） | 采用（例外，见 §1.2）；不重排 |
| `$…$`、`$$…$$` | 全部 | Pandoc `tex_math_dollars`；GitHub 文档未写开闭规则 | GitHub 用 MathJax 渲染；纯 CommonMark 下 `$x*y*z$` 里的 `*` 被当成强调 [V 本机] | `math_dollars`，按 Pandoc 规则（实测见 §1.5） | 采用 |
| `` $`…`$ ``、```` ```math ```` | GitHub、GitLab | 两家文档 | 两家渲染；纯 CommonMark 下退化为代码，内容不变 [V 本机] | `math_code` | 采用 |
| `\(…\)`、`\[…\]` | Pandoc 扩展；StickyMD 开启 | Pandoc `tex_math_single_backslash` | 反斜杠被当作转义吃掉，变成普通括号 [V 本机] | `math_latex` | 渲染，不生成；提供一键转为 `$` 的命令（所有者决定 D21，见 §1.5） |
| `[^1]` 脚注 | Obsidian、GitHub | GitHub 文档（不在 GFM 规范内） | GitHub 渲染；纯 CommonMark 下单个词的定义会变成链接引用定义，内容藏进链接地址 [V 本机] | `footnotes` | 采用（例外，见 §1.2）；不用行内 `^[…]` |
| ```` ```mermaid ```` | Obsidian、GitHub | GitHub 文档 | GitHub 渲染 | 普通代码块 | 保留为代码块；是否渲染属第三优先 |
| `[@key]` 引文 | Zettlr | Pandoc `citations` | 原样文字 | 无 | 第三优先（§3） |
| `[name: value]`、`${…}`、```` ```space-lua ````、baked sections | SilverBullet | 无 | 文字或代码块 | 无 | 不做 |
| ```` ```query ````、```` ```base ```` | Obsidian | 无 | 代码块 | 代码块 | 不做 |
| 正文后附 `key: value` 元数据、`[t](:/<id>)` 链接 | Joplin 同步文件 | 无 | 链接不可解析 | — | 不做 |

另：Obsidian 有意不渲染 HTML 标签内的 Markdown，理由是性能和解析器简单 [V]；StickyMD 的验证也让原始 HTML 保持字面、无执行路径 [V]。沿用。

### 1.2 投影方言契约（提议，需 ADR）

- **应用生成的文本**（模板、链接改写、工具栏、命令、agent 经命令写入的结构）只用集合 S：CommonMark 0.31.2（2024-01-28）、GFM 0.29 的表格、任务列表、删除线、自动链接 [V]，加上脚注、`$`/`$$` 数学、5 类 alerts、YAML front matter、带 info string 的围栏代码块。`` $`…`$ `` 与 ```` ```math ```` 只识别、不生成（D21；ADR 0022 r2 的生成集 G）。
- **用户或外部编辑器写进来的其他语法**原样入账、原样投影，渲染为普通文本；不报错、不改写。
- **新增语法进入 S 的判据**，五条都要满足：
  1. **有文档**：有公开规范，或 GitHub、GitLab、Pandoc 中至少两家有文档；
  2. **兼容**：不改变 CommonMark 已有构造的含义，在不支持它的渲染器里内容仍然可见；
  3. **原文自明**：读源码不需要应用私有的解析规则（例如按名称查找文件）；
  4. **comrak 支持**：有对应选项，并通过 §1.6 的一致性语料；
  5. **无机器状态**：不在文件里保存应用状态。
- **S 本身逐条过判据**（✓ 满足，⚠ 部分满足，✗ 不满足；依据见 §1.1）：

  | 成员 | 1 有文档 | 2 兼容 | 3 自明 | 4 comrak | 5 无机器状态 |
  |---|---|---|---|---|---|
  | `$…$`、`$$…$$` | ✓ Pandoc、GitHub、GitLab | ⚠ 纯 CommonMark 下 `_`、`*` 可能被当强调 | ✓ | ✓ | ✓ |
  | `` $`…`$ ``、```` ```math ```` | ✓ GitHub、GitLab | ✓ | ✓ | ✓ | ✓ |
  | 5 类 alerts | ✓ GitHub、GitLab | ✓ 退化为引用块 | ✓ | ✓ | ✓ |
  | 脚注 | ⚠ 只核实了 GitHub；Pandoc 未抓取 | ⚠ 单词定义被当作链接引用定义 | ✓ | ✓ | ✓ |
  | YAML front matter | ⚠ 只核实了 Pandoc | ⚠ 退化为分隔线加标题 | ✓ | ✓ | ✓ 是用户元数据 |
  | 对照：`\(…\)` | ✓ Pandoc | ✗ 改变了 CommonMark 的转义含义 | ✓ | ✓ | ✓ |
  | 对照：wikilink | ✓ Pandoc 扩展 | ✓ 字面文字 | ✗ 需按名称解析 | ✓ | ✓ |

  `\(…\)` 不进生成集合，但按所有者决定（D21）进入渲染集合：AI 生成内容大量使用它，渲染后再用一键转换命令收敛到 `$` 形式，磁盘上的文件最终仍落在 S 内。

  `$` 数学、脚注、front matter 都是"按普及程度破例收入"，而不是干净地满足判据。是否接受这三项破例，由所有者在 ADR 里定。书写建议：公式含 `*` 或 `_` 而又在意 GitHub 显示时，用 `` $`…`$ ``。
- **字节保真**：投影文件字节等于账本正文；不规范化换行、不重排 YAML、不改列表符号。外部编辑摄取同理。注意 ropey 1.6.1 默认开启 `unicode_lines`，会把 CommonMark 不认的 Unicode 换行算作行 [V]，行号约定必须显式统一。

### 1.3 机器状态不进文件

[V] 证据：Logseq 文件图会在块被引用时插入 `id:: <uuid>`，并按块树整文件重写 Markdown；2026-04-24 宣布拆分，文件图（OG）只做安全与 Electron 维护，不再加功能，权威迁到 SQLite（官方理由：性能、同步可靠、完整性检查）；DB 版 2.0.x 仍标 beta，README 写着可能丢数据；它的 Markdown 镜像仍写 `id::`，双向同步"仍在研究"。Joplin 以 SQLite 为权威，同步文件按 ID 命名、正文后附元数据。

[I] 推论：要么把机器状态写进文件（Logseq OG），要么让 Markdown 退化为导出物（Logseq DB、Joplin、Anytype、Trilium、HedgeDoc）。我们的设计走第三条：账本权威，投影是完整、双向、字节保真的工作副本（不变量 7、Phase 3 摄取）。Logseq 至今没做成双向，说明 Phase 3 既是差异化所在，也是主要风险。

### 1.4 链接

- **生成**：标准相对链接 `[标题](../dir/note.md)`，agent 不需要任何解析规则就能打开。标题锚点的 slug 规则未调研 [U]。Obsidian 关闭 "Use [[Wikilinks]]" 后生成 Markdown 链接，再把 "New link format" 设为相对路径时就是这种形式 [V]。
- **重命名与移动**：由 core 依据派生的入链索引，在同一次命令里改写入链文本；作者记为执行重命名的 actor，agent 发起的进提案。可借鉴的点：
  - Obsidian 默认开启自动更新，CLI 的 `move`、`rename` 同样遵守 [V]；
  - Zettlr 改写前先确认，并用 AST 改写、预筛不含旧目标的文件 [V]。
  - 不学 Logseq 的正则替换（源码注释自己写着 "TODO: parse via mldoc"）[V]。
- **风险**（决定 R3 前需要所有者权衡）：
  - **跨文档原子性** [I]：改写会在多个文档上生成 Op，要和 Phase 2 的事务模型对齐。
  - **并发改写** [I]：两台 peer 并发重命名同一文档，或一边重命名一边有人改这条链接，会在同一段链接文本上产生并发编辑；CRDT 合并后可能出现重复或拼接的路径。旁证：Relay（Obsidian 上基于 Yjs 的同步插件）的发布说明把"两台设备上自动修复链接时输入的文字可能丢失"列为已知问题 [V，见 `2026-11-crdt/notes/file_ingest_and_agent_collab.md`]。候选缓解办法：只由执行重命名的那一个 actor 生成改写，并在审阅层标出与改写重叠的编辑；需要设计，未验证。
  - **消歧文件名** [I]：architecture §6 对同名节点和大小写不敏感文件系统上的碰撞生成消歧文件名。链接文本里的路径可能与某台机器上的实际文件名不一致，例如只在 macOS / Windows 上发生的大小写碰撞。链接文本应按哪种路径写、碰撞时谁改写，需要和投影规则一起定。
- **解析**：写入类命令永远不按模糊名称解析（不变量 4）。反例是 Obsidian CLI 的 `file=` 按 wikilink 规则解析，`path=` 才精确 [V]。若日后在预览中只读地解析外来 wikilink，规则须确定，并标出歧义。可参照 SilverBullet：ADR 011 规定精确路径优先，其次不区分大小写的名称或后缀匹配，多个命中时仍解析但标为歧义；`plug-api/lib/resolve_path.ts` 的 `rankCandidates` 在平手时按共享目录最深、路径最浅、字典序依次决出 [V]。不学 Zettlr 的"首个匹配、不提示歧义"[V]。

### 1.5 数学

- **竞品**：
  - Obsidian 用 MathJax，1.14（2026-10-05）升到 MathJax 4.1.3 [V]；1.15.1 限制公式内 `\href` 的协议 [U，只经抓取摘要]。
  - 开源侧几乎都用 KaTeX：Joplin 0.16.23 + mhchem、Zettlr、Logseq + mhchem、MarkText、Anytype、Trilium、HedgeDoc 2；HedgeDoc 1.x 用 MathJax 2.7.9 [V]。
  - 宏、preamble、公式编号：Obsidian 帮助、API 与更新日志均未提及 [V，缺失]；Joplin 只在渲染器源码里处理宏 [U]；Logseq、Zettlr 未见 [I]；SilverBullet 未查到 [U]。
- **引擎能力** [V]：
  - KaTeX 支持页列出 `\newcommand`、`\renewcommand`、`\def`；`\tag` 可用于顶层环境的单行；宏可在渲染选项里预定义，`\gdef` 定义的宏在公式之间保留。支持页未列 `\label`、`\ref`、`\eqref`。
  - MathJax 支持自动编号（`tags` 配置，默认关闭）、`\tag`、`\label`、`\ref`、`\eqref`。
  - 所以缺的不是引擎能力，而是一个让用户和 agent 都看得见、可共享的仓库级约定。
- **`$` 规则**：Pandoc 规定开 `$` 右侧紧邻非空白，闭 `$` 左侧紧邻非空白且后面不能紧跟数字 [V]。GitHub 文档没写规则 [V，缺失]。comrak 源码注明采用 Pandoc 启发式。本机实测：`costs $5 and $6` 不成公式，`$ x$`、`$x $` 不成公式，`$x$5` 不成公式，`$x$` 成公式 [V]。
- **RaTeX 0.1.16** [V 源码]：
  - 环境：`equation`、`align`、`gather`、`split`、`alignat`、`cases`、各类 `matrix`、`CD` 等。
  - `\tag`；`equation` 等自动编号用 `parser.equation_counter`，调用方可设置，所以文档内连续编号可行。
  - `\newcommand`、`\renewcommand`、`\def`、`\gdef`、`\let`；`Parser.gullet.set_macro` 公开，可预载宏表。
  - 没有 `\label`、`\ref`、`\eqref`。
- **建议**：
  - **所有者决定（2026-11-19，D21）**：数学是第一优先级。生成只用 `$…$`、`$$…$$`；渲染识别 `math_code` 的两种形式，另外识别 `\(…\)`、`\[…\]`，因为 AI 生成内容里大量使用它们。同时移植 StickyMD 的一键转换，把它们转为 `$`/`$$`，让文件收敛到标准形式。开启 `math_latex` 的代价是 CommonMark 中作转义括号用的 `\(` 会被当作公式（§1.2 判据 2），所有者接受。落地方式见 `2026-11-19-stickymd-sharing.md`。agent 的 skill 文档要求新写的公式用 `$` 形式。
  - 宏放在仓库级的普通文本宏文件里，渲染器预载，公式缓存键包含宏文件哈希。文件位置与格式是一条格式约定，需批准。
  - `\href`、`\url` 只放行 http(s) 与相对链接。
  - 交叉引用暂不做；需要时手写 `\tag`。

### 1.6 工程标准：一致性语料

[I] 建议在 Phase 3 / 6a 加两类可执行门：

- **方言一致性语料**：CommonMark 0.31.2 规范用例、GFM 0.29 用例、§1.1 表中每一行的正反例，跑在每一个用到的解析器上（原生 comrak；若 O2 选 DOM，再加浏览器端解析器）。
- **字节往返性质测试**：对任意正文，投影后再摄取，生成零个 Op。

Logseq 增量镜像渲染的验收方式值得照搬：增量输出与全量输出逐字节相同 [V，PR #13943]。Foam 在核心包里有性能回归比较 `bench:compare` [V]。

## 2. 体验：性能、内存与架构

### 2.1 本机实测

环境：Apple M6，release 构建。

**A. comrak 0.59，同版本、同机器**。3 次预热后取 60 次；"+ owned"指再拷成 StickyMD 式的 owned 树，每个节点分配若干 `String`，是诊断用拷贝，不是渲染投影 [V]。复现：在 `2026-11-19-competitor-bench/` 下运行 `cargo run --release -- bench`。

| 语料 | 选项 | 解析 p50 | 解析 + owned p50 | 解析 + owned p95 |
|---|---|---:|---:|---:|
| 混合：100,033 字符，134 KB，279 个块（标题、行内与块公式、任务、表格、代码、脚注） | 本文 S | 1.02 ms | 2.12 ms | 2.49 ms |
| 同上 | StickyMD 选项 | 0.93 ms | 1.98 ms | 2.25 ms |
| 稠密：StickyMD 合成样本 100 KiB | 本文 S | 1.38 ms | 3.30 ms | 3.80 ms |
| 同上 | StickyMD 选项 | 1.22 ms | 3.26 ms | 3.60 ms |

**B. StickyMD 自带基准**（`experiments/phase-01/markdown-math`，comrak 0.54，解析 + owned 树，3 次预热后取 20 次）[V]：

| 机器 | 100 KiB p50 | p95 |
|---|---:|---:|
| 本机重跑 | 3.57 ms | 4.05 ms |
| StickyMD 2026-08-20 记录，Windows 11 x64 | 16.98 ms | 17.73 ms |

同一基准本机测得 RaTeX 0.1.14 单公式 parse / layout / PNG 的 p50 为 0.15 ms [V]。

[I] 推论：

- 同版本下，稠密样本的 owned 拷贝约是解析本身的 1.7 倍，合计约 2.7 倍。0.59 的结果与 0.54 的本机结果接近。
- 同一基准两台机器相差约 4.8 倍。在较慢的机器上，"每键全量解析加整树处理"就会吃满 16.7 ms，还没算排版与光栅。Android 未测。
- 全量 comrak 解析可以保留；解析之后的投影、排版和公式渲染必须只处理脏块和可见区，并避免每键分配整棵树。只有在最慢目标上实测超标时，才考虑自研增量解析器。

### 2.2 编辑器架构借鉴

| 做法 | 来源 [V] | 对我们 [I] |
|---|---|---|
| 只排版可见区加边距；全文高度用估计值，绘制后以实测替换；控件自报估计高度 | CM6 视口与 height map，边距 1000 px | `deve-editor` 需要自己的文档级高度索引（Fenwick 树或带汇总的树）。cosmic-text 0.19 只按 `(行, 偏移)` 滚动，没有全文高度索引 |
| 行排版缓存按（文本、字体、样式、换行宽度）为键，跨帧复用，只取可见行 | Zed GPUI `LineLayoutCache`、编辑器 prepaint | 按块内容哈希缓存排版结果，只把可见块交给 cosmic-text。避免它的 `BufferLine` 再存一份全文：每行持有 `String`，裁剪循环要遍历所有行 |
| 在块边界复用旧树，用容器上下文哈希判定能否复用；可跨空行延续的块单独处理 | `@lezer/markdown` 的 `reuseFragment`、`contextHash`、`NotLast` | 块级脏区判定照此做：未闭合围栏、HTML 块 1–5 型、链接引用定义、setext 标题、懒续行、松散列表会影响远处（CommonMark §4.3、4.5–4.7、5.1、5.3）。引用定义变化时，重新解析依赖它的段落 |
| 同步解析先试 1 ms，超时转后台，期间显示旧但有效的样式 | Zed `sync_parse_timeout`；CM6 的 `Work.Apply` 为 20 ms | 预算必须低于 16.7 ms；CM6 的 20 ms 不能照搬 |
| rope 每个节点汇总字节、字符、UTF-16、换行数，换算 O(log n) | Zed SumTree；ropey 1.6.1 的 `char_to_utf16_cu` 等文档标 O(log N) | ropey 够用；只需统一换行约定（§1.2） |
| tree-sitter-markdown 自称在要求正确性的场合"不推荐"，目标只是高亮 | 其 README | 排除出 O5 候选 |
| 拆分前端与核心进程、走异步协议是错误；CRDT 的复杂度渗进了缩进、选区和撤销 | Xi 回顾（Raph Levien，2020） | `deve-editor` 保持同步、进程内；编辑器只见 rope 与锚点，CRDT 留在 core API 之后（与 L5 一致） |

**行内实时预览**（inventory 未决问题）：

- [V] Obsidian 的默认模式就是 Live Preview：同一个 CM6 文档上加装饰，光标进入时露出语法；Source 模式按原文显示。第三方 rich-markdoc 的实现是只隐藏光标所在块以外的标记，块级替换必须进入高度计算。
- [I] 它不需要富文本模型，成本在高度索引、命中测试和光标进出时的重排。
- 后续（同日）：所有者已把实时渲染定为默认和首要模式（D20，ADR 0021）。本节建议的"先过三态再叠加"不再适用；上面的实现证据仍可用于 Phase 6 的实时渲染 spike。

### 2.3 派生元数据索引

[V] 各家做法：

- Obsidian `MetadataCache` 按文件缓存标题、链接、嵌入、标签、根级块、front matter、块 ID，存在 IndexedDB；官方承认可能不同步，并提供重建按钮。
- Zettlr 的文件缓存按修改时间为键；源码注释记录约 6000 个文件时启动提速 25% 到 90% 以上。
- SilverBullet 在客户端的 IndexedDB 里建对象索引。

[I] 我们的版本：每文档元数据（标题、链接、front matter 键、公式块）按 `(DocId, Frontier)` 为键存 redb，可随时重建。以 Frontier 为键，过期就能被检测到，而不会悄悄出错。门槛是增量结果等于全量重建。它是派生物，不是新的一等概念。

### 2.4 插件、agent 接口与内存

- **插件** [V]：Obsidian 的插件安全页说插件继承应用全部权限，能读文件、联网、装程序，且应用无法可靠限制；补救措施是默认 Restricted Mode、每版自动扫描、政策约束。这直接支持 L3（插件作为进程外 Actor 并受能力约束），也说明进程内插件生态的长期代价。
- **agent 接入已是标配** [V]：
  - Obsidian 1.12.7 起有官方 CLI，需要桌面应用在运行；其中 `eval`、`dev:cdp` 明说面向 agentic coding tools。本机 1.15.0 的安装包里带 `obsidian-cli`，默认未启用。
  - Obsidian Headless 处于开放 beta，需要 Sync 订阅，定位是让 agent 访问 vault。
  - Foam 有 MCP 库，分只读和读写两种模式；Joplin 有 MCP 规格，实现状态 [U]。
  - [I] 我们的差异不在"有 MCP"，而在签名归属、能力范围、提案与部分采纳。
- **内存**：
  - 除 SilverBullet 外，没有一家公布内存数字 [V，缺失]。SilverBullet 未发布的 3.0（edge）文档写着可选语义搜索模型默认约需 490 MB [V，未发布版本]，在 768 MB 服务器目标下不可接受。
  - Joplin 用 SQLite FTS4 做全文索引 [V]；SilverBullet 的 edge 分支用 tantivy [V，未发布版本]。我们维持"默认无全文索引"；日后要加时，须先说明内存代价。
  - Obsidian 是 Electron 应用 [V，本机安装包]，其内存未测，本文不给数字。

### 2.5 合并：已有结论的旁证

[V] 各家做法：

- Joplin 试过词级三方合并，因为会静默重复文本而放弃，退回行级合并加冲突笔记。
- Obsidian Sync 用 diff-match-patch 合并 Markdown，可能重复文本；自 1.9.7 起每台设备可改选"生成冲突文件"。
- SilverBullet 用三方合并，失败时写 Git 式冲突标记，文档标为实验性。
- Trilium 后写者胜，旧版本留在修订历史里。

[I] 这些做法都支持 D3 与 D15 6.6："有歧义就转候选分支走审阅"。不需要改动。

## 3. 功能（第三优先，只列值得排队的）

| 功能 | 来源 | 建议 | 阶段 |
|---|---|---|---|
| 反向链接面板 | Obsidian、Foam、Logseq | 由 §2.3 索引免费附带 | 6 |
| front matter 属性面板 | Obsidian Properties | 写回只做最小文本编辑，不重排 YAML。Obsidian 的 `processFrontMatter` 会把 YAML 统一成固定布局，JSON 也会重存为 YAML [V] | 6 之后 |
| Pandoc 引文 `[@key]` + 仓库内 `.bib` | Zettlr | 研究向的首选候选。在此之前按纯文字保留，不影响任何东西 | 9 |
| `deve://` URI | Obsidian `obsidian://` | 命令目录的又一个适配层 | 6 |
| JSON Canvas | Obsidian，规范 1.0 为 MIT [V] | 远期可选，不进核心 | 9 之后 |
| 日记与模板 | Obsidian、Logseq | 模板是普通文件，加一条命令即可 | 9 |

## 4. 有意不借鉴

1. wikilink 与嵌入的生成、块 ID、`%%` 注释、`==` 高亮、自定义 callout 类型、Logseq 属性与大纲重写（§1.1）。
2. 在文件里存机器状态：ID、附尾元数据、自动追加链接引用定义（§1.3）。
3. 可执行代码块、查询块、baked sections、Bases 视图文件。Bases 未见规范或许可声明 [U]。
4. 以正则改写链接；按"首个匹配"解析且不提示歧义（§1.4）。
5. 为了编辑元数据而重新序列化 front matter 或全文（§3）。
6. DB 权威、Markdown 只作导出或单向镜像（§1.3）。
7. 进程内、全权限插件（§2.4）。
8. 词级自动合并文件内容（§2.5）。
9. 默认语义搜索或大模型索引（§2.4）。
10. 异步拆分的编辑器前后端（§2.2）。
11. 关系图谱视图：投入大，对写作与审阅无直接价值 [I]。

## 5. 落点

"批准"指按 AGENTS.md 需要所有者批准的事项（新不变量或概念、格式契约、依赖方向），或属于产品取舍。

| 编号 | 建议 | 阶段 | 关联 | 证据 | 需批准 |
|---|---|---|---|---|---|
| R1 | 投影方言契约：生成子集 S、新语法五条判据、S 内三项破例 | 3、6a | O5 | V + I | 是：已起草 ADR 0022（Proposed） |
| R2 | 文件中无机器状态；投影字节保真；统一换行约定 | 3 | 不变量 4、7 | V + I | 是：并入 ADR 0022 |
| R3 | 标准相对链接；重命名时改写入链。风险：并发改写、消歧文件名（§1.4） | 3–4 | L1 | V + I | 是：重命名会跨文档写入，是新行为 |
| R4 | 数学：Pandoc `$` 规则、`math_code`；渲染 `\(…\)`、`\[…\]` 并提供一键转换（D21）；仓库宏文件、`\href` 白名单；暂不做交叉引用 | 6a | D8、D21 | V | 定界符已定（D21）；宏文件约定需要；其余不需要 |
| R5 | 方言一致性语料与字节往返性质测试 | 3、6a | 验收门 | I | 否 |
| R6 | 块级脏区、视口排版、高度索引、公式缓存 | 6a | 编辑器门槛、O6 | V（实测） + I | 否 |
| R7 | 编辑器同步、进程内；CRDT 不进编辑器模型 | 6a | L5 | V（Xi） + I | L5 待确认 |
| R8 | 派生元数据索引以 `(DocId, Frontier)` 为键，增量与全量对拍 | 3、9 | 不变量 1 | V + I | 否 |
| R9 | ~~行内实时预览排在三态过门之后~~：已由 ADR 0021 改定为默认和首要模式；本文 §2.2 的实现证据（只隐藏光标块以外的标记、块级替换进入高度索引）仍适用 | 6 | D20、ADR 0021 | V + I | 已定 |
| R10 | 插件走进程外 Actor | 9 | L3、O4 | V | L3 待确认 |
| R11 | O2 若选 DOM，浏览器端解析器跑同一套一致性语料 | 7 | O2 | I | 是（O2） |

## 6. 缺口

- Obsidian：
  - 同名链接的平手规则、标题改名是否更新 `#heading` 链接、属性类型的存放位置、元数据缓存的磁盘格式：均无文档。
  - Live Preview 是否逐字节保留源码：无官方表述，本文按 [I] 处理。
  - 内存未测。
- Logseq 数学定界符、SilverBullet 社区数学库的定界符、Joplin 用户宏的入口：未核实。
- 没有在 Android 或低端 Windows 上测；§2.1 的推论依赖 StickyMD 那台 Windows 机器的单次记录。
- 竞品内存一项都没有实测。若所有者在测试 vault 上打开 Obsidian，可以用 `footprint` 按 `experiments/ui-spike/SPEC.md` M3 的口径测一次。
- 脚注在 Pandoc 中的规则、front matter 在 GitHub / GitLab 上的显示：未抓取。
- comrak 能否对子区间解析或复用旧解析状态：未调查。
- GitHub 如何显示 YAML front matter：只有二手来源 [U]。

## 来源

抓取日期均为 2026-11-19。

- Obsidian：
  - 帮助页与源仓库：https://obsidian.md/help/obsidian-flavored-markdown 、`/links`、`/callouts`、`/properties`、`/data-storage`、`/plugin-security`、`/cli`、`/uri`、`/sync/troubleshoot`、`/plugins/canvas`；源仓库 https://github.com/obsidianmd/obsidian-help （`en/`）
  - 开发者文档：https://github.com/obsidianmd/obsidian-developer-docs （`Plugins/Editor/Editor extensions.md`、`Community directory/Developer policies.md`）
  - API 定义：https://github.com/obsidianmd/obsidian-api （`obsidian.d.ts` 中的 `CachedMetadata`、`MetadataCache`、`FileManager`）
  - 更新日志：https://obsidian.md/changelog
  - 其他：https://jsoncanvas.org/spec/1.0/ 、https://stephango.com/file-over-app
- Logseq：
  - 文件图源码：https://github.com/logseq/og （`src/main/frontend/modules/file/core.cljs`、`handler/page.cljs`、`extensions/latex.cljs`）
  - DB 版源码：https://github.com/logseq/logseq （`src/main/frontend/worker/markdown_mirror.cljs`、`deps/db/src/logseq/db/common/sqlite.cljs`）
  - 拆分公告：https://logseq.io/p/e3YDyX5AYr
  - DB 版文档：https://github.com/logseq/docs （`db-version.md`、`db-version-changes.md`）
- SilverBullet：https://github.com/silverbulletmd/silverbullet （`docs/ADR/011 Link Resolution by Name.md`、`plug-api/lib/resolve_path.ts`、`docs/Baked Sections.md`、`docs/Collaboration.md`、`docs/Search.md`、`CHANGELOG.md`）
- Joplin：https://github.com/laurent22/joplin （`readme/apps/markdown.md`、`readme/dev/spec/conflict_auto_merge.md`、`packages/lib/models/BaseItem.ts`、`packages/lib/JoplinDatabase.ts`）
- Zettlr：
  - 源码：https://github.com/Zettlr/Zettlr （`source/app/service-providers/fsal/fsal-cache.ts`、`source/app/service-providers/commands/file-rename.ts`、`source/common/util/replace-links.ts`、`source/common/util/mathtex-to-html.ts`）
  - 文档：https://docs.zettlr.com/en/editor/citations
- 其他开源笔记：
  - Foam：https://github.com/foambubble/foam
  - TriliumNext：https://github.com/TriliumNext/Trilium
  - HedgeDoc：https://github.com/hedgedoc/hedgedoc
  - Anytype：https://github.com/anyproto/any-sync 、https://doc.anytype.io/anytype/data/import-and-export
  - MarkText：https://github.com/marktext/marktext
- 规范：
  - https://spec.commonmark.org/0.31.2/ 、https://github.github.com/gfm/
  - GitHub 数学与 alerts：https://docs.github.com/en/get-started/writing-on-github/working-with-advanced-formatting/writing-mathematical-expressions ，以及同站 basic-writing-and-formatting-syntax（Alerts、Footnotes 节）
  - Pandoc 与 GitLab：https://pandoc.org/MANUAL.html 、https://docs.gitlab.com/user/markdown/
  - 数学引擎：https://katex.org/docs/supported.html 、https://docs.mathjax.org/en/latest/input/tex/eqnumbers.html
- 编辑器架构：
  - CodeMirror：https://codemirror.net/docs/guide/ 、https://github.com/codemirror/view （`src/heightmap.ts`、`src/viewstate.ts`）、https://github.com/lezer-parser/markdown
  - Zed：https://zed.dev/blog/zed-decoded-rope-sumtree 、https://zed.dev/blog/videogame 、https://github.com/zed-industries/zed （`crates/gpui/src/text_system/line_layout.rs`、`crates/language/src/buffer.rs`）
  - 其他：https://github.com/tree-sitter-grammars/tree-sitter-markdown 、https://github.com/pop-os/cosmic-text 、https://raphlinus.github.io/xi/2020/06/27/xi-retrospective.html 、https://github.com/cessen/ropey
- 本地源码与实测：
  - comrak 0.59.0（`src/parser/options.rs`、`src/parser/inlines.rs` 的 `handle_dollars`）
  - RaTeX 0.1.16（`ratex-parser` 的 `environments.rs`、`parser.rs`、`functions/`）
  - StickyMD `experiments/phase-01/markdown-math/`（`RESULTS.md` 与本机重跑）
  - 本文的测量与退化实验：`2026-11-19-competitor-bench/`（`cargo run --release -- cases`、`-- bench`）
