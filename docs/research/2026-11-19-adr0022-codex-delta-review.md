# ADR 0022 r2 — GPT-6.2 增量对抗审查（2026-11-19）

- 审查对象：`docs/adr/0022-projection-dialect-and-byte-fidelity.md` r2，提交 `560375ab0`；对照 r1（`1cad60cbd`）与 r1 审查的 19 项（`2026-11-19-adr0022-codex-review.md`）。
- 运行：`codex exec -m gpt-6.2-astra`，`model_reasoning_effort=high`，`-s read-only`，`--search`，macOS 原生，退出码 0，约 7.5 分钟。
- 结论：BLOCK。新发现 12 项（4 个 BLOCKER、8 个 SHOULD_FIX）；r1 的 19 项中 6 项已解决、13 项部分解决。
- 处理：主会话逐条核对，12 项全部采纳，修订结果是 ADR 0022 r3。
  - **本机核实：**
    - comrak 0.59 基础配置把裸 URL、裸邮箱解析为文本，产品配置解析为链接。
    - 在 CommonMark 0.31.2 的 652 个规范例中，产品配置改变 HTML 结果的有 7 个：12、602、608、611、612 由扩展引起，96、98 由 front matter 规则引起。
    - comrak 把 ```` ```math ```` 解析为 CodeBlock，公式分派由适配器负责。
    - 行中的 `$$x$$` 与 `\[x\]` 都解析为 display math，节点不记录原定界符。
    - `<!--c-->must show` 整行是一个 HtmlBlock。
    - 未闭合的 front matter 解析为分隔线加正文。
    - 重复的脚注定义：comrak 保留两个节点，Pandoc 3.13 `gfm` 取第一个。
    - Pandoc 3.13 把开符后紧跟 U+00A0 判为文本，把闭符前紧跟 U+00A0 判为公式；comrak 两种都判为公式。
    - 在字母表 {a, CR, LF} 上长度 ≤5 的全部字符串中，非 CRLF 内部的 1,863 个插入点按 r2 的 Enter 规则都恰好多一个换行；审查报告的 142 个失败都在 CRLF 内部。r3 把规则改为依次尝试"首选分隔符 → CRLF → LF"，全部 2,005 个插入点（含 CRLF 内部）都恰好多一个换行。
    - 规范例 12 在产品配置下的差异来自 `\[\\\]` 被读成 display math。
    - Pandoc 3.13 也把行中的 `$$x$$` 读成 DisplayMath；GitHub 的行为未核实。
    - 旧 RENDER-RICH-003 的第二次 Enter 把 `- [ ] \n- [ ] ` 变为 `- [ ] \n`。
  - **按条文推理成立：** 其余各条。
  - **严重性：** 第 3 项是验收定义问题，主会话认为属 MAJOR，仍按阻断修订。
  - **留给后续决定的部分：** 第 7 项的链接目标身份留给 R3，第 10 项的失去候选资格留给 Phase 3；r3 写明了这两个决定必须回答的问题。
- 正文中的文件链接是审查当时的本机绝对路径，行号指 `560375ab0`。

---

**最终裁决：BLOCK。建议 ADR 0022 r2 保持 Proposed。** 我核对了指定提交 `560375ab01f4479dcaf5a1f7d3cf63242f22da15` 的正文、r1→r2 差异和原审查的全部 19 项。四个阻断项分别涉及投影恢复、Enter、规范验收和数学围栏。前三项都有能区分正确与错误实现的具体反例。以下行号均指指定提交。[r2 正文](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md) · [r1 审查](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-19-adr0022-codex-review.md)

## 发现，按严重性排序

1. **BLOCKER | §3 L65–70、Consequences L173 — “when the file changes back to valid UTF-8” 没有指明交换后的哪份文件。** 设最近发布版本为 `B`，待发布版本为 `N`。外部编辑器写入非法字节 `E`，host 原子交换后崩溃。重启时正式路径已经是合法的 `N`，非法的 `E` 在备份路径。按正式路径判断，可以立即解除暂停；按备份路径判断，用户修复正式文件也可能永远无法解除暂停。再设用户把 `E` 修为合法且不同于 `B`、`N` 的 `V`，L173 的笼统“zero Ops”与架构要求摄取这次外改冲突。**最小修订**：持久记录暂停针对的路径、哈希、`F_B` 和待发布版本，定义修复各路径及显式恢复的结果。非法阶段新增文本 Op 为零；合法外改 `V` 相对 `F_B` 恰好摄取一次；host 自己的 `N` 不算外改。分别在恢复前后重启，断言原始字节可取回、待发布记录和 Frontier 正确。[架构 §6](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:93) · [Phase 3 崩溃门](/Users/develata/gitclone/Deve-Notebook/docs/roadmap.md:61)

2. **BLOCKER | §2 L53–56、Consequences L166、L178 — “An Enter always adds exactly one logical line break” 有两个独立反例。** 第一，文本只有 `\r\n`，插入点在两字符之间。首选分隔符为 CRLF，按 r2 插入得到 `\r\r\n\n`，逻辑换行从 1 个变成 3 个。第二，r2 明列继承的 `RENDER-RICH-003` 要求，空任务项第二次 Enter 把 `- [ ] \n- [ ] ` 变为 `- [ ] \n`，换行增量为 **0**。后一反例完全不依赖光标能否进入 CRLF。**最小修订**：把“恰增一行”限定为在编辑基线上执行普通换行插入，规定 CRLF 内部位置的吸附或拒绝规则，把选区替换、继续列表和退出列表分别验收。现有 `a\rb\nc` 例应保留。[旧任务项的精确前后值](/Users/develata/gitclone/Deve-Notebook/docs/acceptance-cases/03_rendering.md:239) · [CommonMark 行定义](https://spec.commonmark.org/0.31.2/#characters-and-lines)

3. **BLOCKER | §4 L74、L90–94、L112，Consequences L161–163 — “checked at the parse level” 仍为同一输入指定了两种答案。** CommonMark 官方例 **611** 把裸 `https://example.com` 当文本，例 **612** 对裸邮箱也如此。r2 点名引入的 GFM extended autolinks 要把它们解析成链接。本机 Pandoc 3.13 的 `commonmark` 和 `gfm` reader 分别给出 `Str` 和 `Link`。分开检查解析层与安全视图解决不了这个冲突，因为分歧已经发生在解析层。官方语料提供的是 Markdown 和预期 HTML，也没有可直接比较的标准 AST。**最小修订**：基础配置对照 CommonMark 官方 HTML；启用扩展的产品配置对照逐例列出的覆盖结果；对产品另行定义的节点、源码范围、可见性再作断言。至少将 611、612 同时放进两种配置。[CommonMark 例 611](https://spec.commonmark.org/0.31.2/#example-611) · [GFM extended autolinks](https://github.github.com/gfm/#autolinks-extension-) · [官方语料格式](https://spec.commonmark.org/0.31.2/spec.json)

4. **BLOCKER | §4 L82、L85、L95、L98 — 同一个 `math` 围栏既应成为公式，又应成为代码。** R 的数学条目明确识别 `math` 围栏，紧随其后的 Mermaid 条目却说 “Fences with other info strings are code”。给定 info string 为 `math`、正文为 `x` 的围栏，两条规则给出不同结果。G 同时允许任意 “Fenced code with an info string”，因此命令仍能借通用围栏入口生成同一字节串，绕过 D21 的美元生成限制。**最小修订**：用一条分派规则写清 `math → 显示数学`、`mermaid → 图`、其余 → 代码；约束结构化生成入口以实际产出语法为准。对同一 `math` 样例分别断言读取结果和生成限制。[D21](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:26) · [GitHub 数学语法](https://docs.github.com/en/get-started/writing-on-github/working-with-advanced-formatting/writing-mathematical-expressions)

5. **SHOULD_FIX | §6 L134–137、§7 L150、Consequences L186 — 数学转换缺少必须成功的用例，等号行处理缺少一致的比较对象。** “only if … identical content” 和两个跳过用例允许实现把所有公式都跳过，连 `\(x\)` 也不转换。对原正文 `x\n=\ny`，实际连接等号行会改变公式内容；若 comrak 已先把 `=` 解析为 setext，转换前甚至没有可比较的公式节点。另一个直接冲突是行内出现的 `前 \[x\] 后`：仅替换定界符会得到同一行的 `前 $$x$$ 后`，不满足 G 的 `$$` 独占行要求。**最小修订**：写明安全可转换者必须转换，加入行内和独立显示式的成功门；对行内出现的显示式和需要修改内部字符的等号行，明确跳过或给出经批准的特例。将“files converge”限定到符合转换条件的公式。判据同时检查输出字节、公式范围、内部字符归属及周围文本。[移植合同 L48–57](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-19-stickymd-sharing.md:48) · [comrak #880](https://github.com/kivikakk/comrak/issues/880) · [Pandoc 美元规则](https://pandoc.org/MANUAL.html#extension-tex_math_dollars)

6. **SHOULD_FIX | §4 L86、§5 L118–122、Consequences L197 — 远程图片的生成范围和无请求时的展示行为没有对齐。** `![图](https://example.org/a.png)` 在 G 中明确允许，L197 又要求 images “must be referenced by relative path”。禁止自动抓取与 ADR 0021 的实时渲染可以并存，但确实改变了旧产品行为：`legacy/v0:apps/web/js/extensions/image.js:26–29` 在构造 widget 时直接设置 `img.src`，该 widget 实际注册在 `editor_adapter.js:152`。旧 `RENDER-LINK-001` 管的是点击导航，不能证明图片加载、悬停预览或服务端取元数据时没有请求。Mermaid 又允许图中包含图片 URL；静态打包渲染库只解决了库本身的加载。**最小修订**：说明相对路径限制是否仅针对仓库附件；为外部图片规定手势前可见的 alt／源码和明确的加载动作。打开、滚动、悬停、光标进入 Mermaid、服务端渲染均应断言文档触发的外部请求为零，同时验证本地 Mermaid 仍有伴随预览。若启用 Phase 5 只读 Web，首次对外开放前就运行这组门。旧的 `RENDER-MERMAID-001` 已有零请求断言，可以直接继承。[ADR 0021](/Users/develata/gitclone/Deve-Notebook/docs/adr/0021-live-render-editor-mode.md:12) · [旧 Mermaid 验收](/Users/develata/gitclone/Deve-Notebook/docs/acceptance-cases/03_rendering.md:192) · [Phase 5 条件性 Web 入口](/Users/develata/gitclone/Deve-Notebook/docs/roadmap.md:85) · [HTML 图片加载模型](https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data) · [Mermaid 图片节点](https://mermaid.js.org/syntax/flowchart.html#image-shape)

7. **SHOULD_FIX | §5 L118–121、Consequences L198 — R3 延后在存储层自洽，在激活层缺一道前置条件。** r2 已撤掉“账本存目标 ID”的承诺，列出的改名、旧路径复用、目标消失和大小写碰撞也确属 R3。但 §5 已承诺 “relative paths activate”。A 改名、B 占用旧路径后，r2 没有告诉客户端应打开谁。另有独立的分类问题：`//example.org/a.png` 无显式 scheme，却有远程 authority，不能仅按“没有 scheme”归为本地路径。**最小修订**：允许本 ADR 决定链接的存储拼法，把需要目标身份的激活设为依赖 R3；已有 ID 失效时遵守架构禁止按路径回退的规则。区分仓库相对路径、网络路径引用、片段与外部 URL，再应用同一激活策略。另应记录本次产品取舍：survey §1.5 给公式链接的建议只含 HTTP(S) 与相对链接，r2 另准许 `mailto`。[架构不变量 4](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:19) · [survey 链接风险](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-19-competitor-survey.md:87) · [公式链接建议](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-19-competitor-survey.md:112) · [RFC 3986 §4.2](https://www.rfc-editor.org/rfc/rfc3986#section-4.2)

8. **SHOULD_FIX | §2 L49–52、§6 L126–132、Consequences L175–186 — 范围外身份不变，仍不能证明写入正确。** `a\r\nb → a\rb` 若删除整个 CRLF，再插入一个新 CR，Op 全是 CR/LF，`a`、`b` 的身份也没变，却丢掉了原 CR 的作者。类似地，把 YAML 字段设为 `新值` 的命令可以在允许范围内多写一个零宽字符；投影仍能与错误的账本文本逐字节相等，重复请求也可以无编辑。**最小修订**：用独立于实现的期望值断言目标区间的精确替换字节、实际 Op、发布文件及所有应保留字符的身份，包括残留的 CR/LF 和公式正文。文件门的“zero Ops”应从指定基线计**新增** Op，并主动完成一次 watcher／重扫摄取，避免完全跳过摄取的实现通过。[架构字符身份判据](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:84)

9. **SHOULD_FIX | §6 L133、Consequences L179–185 — “Concurrent edits … merge” 混合了已接纳的 peer Op 和仍待受理的 agent 请求。** 两台离线 peer 已经签发的修改可以合并出 `[xx]` 并标重叠；在线 agent 以旧 Frontier 提交同一标记时，Phase 4 明确要求发生重叠就返回新基线让 agent 重做。若两者只用“两位 actor 均合并且标记”验收，错误接纳旧基线请求也能通过。**最小修订**：分别测试已签发 Op 的同步合并、过期 agent 命令的返回值与零新增 Op、同一请求 ID 重发，以及连续两次真实点击。另将 Phase 4 的命令门与 roadmap 当前排在 6a 的转换命令明确排期，沿用移植合同的依赖方向。[Phase 4](/Users/develata/gitclone/Deve-Notebook/docs/roadmap.md:74) · [Phase 6a](/Users/develata/gitclone/Deve-Notebook/docs/roadmap.md:112) · [移植依赖方向](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-19-stickymd-sharing.md:59)

10. **SHOULD_FIX | §3 L60–69 — “Other files are not documents” 只解决了首次发现文件。** 外部工具把已绑定的 `a.md` 改为 `a.txt`，随后又创建新的 `a.md`。扫描器可以合理地停止跟踪、重建原投影，或把新文件当原 DocId 的外改；这些做法对作者归属和历史的影响完全不同。忽略规则后来覆盖已跟踪路径时也有同一问题。**最小修订**：在 Phase 3 明确失去候选资格时原 DocId、路径绑定及待投影任务的状态；用“改后缀再复用旧名”断言不会静默接错文档。[架构投影绑定](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:93)

11. **SHOULD_FIX | §4 L92、L99–108、§5 L116–117 — 若干可见性规则仍缺少精确的源码范围。** 对 `<!--注释-->必须显示`，CommonMark 可把整行交成一个 raw HTML block；隐藏整个节点就会连尾部正文一起隐藏。本机 Pandoc 证实尾部在同一 `RawBlock` 内。对以 `---` 开头、后接 `# 标题` 且无关闭行的文档，“shown as text”也未说明标题是否继续按 CommonMark 解析。重复脚注定义是另一个实际分歧：同一输入在本机 Pandoc `gfm` 取第一项，`markdown` 取第二项并告警。**最小修订**：定义闭注释的精确隐藏区间、未闭合 front matter 的回退范围、重复脚注的胜出与剩余源码可见性。用只读键盘揭示、diff 中的删除侧，以及 NUL／真实 U+FFFD 后同一字符的源码偏移作断言。对于只读页，L122 的 “editable source” 应解释为可查看源码，保留原有写权限。[CommonMark HTML blocks](https://spec.commonmark.org/0.31.2/#html-blocks) · [ADR 0021 源码映射](/Users/develata/gitclone/Deve-Notebook/docs/adr/0021-live-render-editor-mode.md:19)

12. **SHOULD_FIX | §4 L94、Consequences L161–170 — “under Pandoc’s … rules” 不能用 comrak 的同名选项替代验证。** 取 `$` 后紧跟 U+00A0、再接 `x$` 的输入，本机 Pandoc 3.13 将其判为文本。comrak 0.59 的 `scan_to_closing_dollar` 对开符后调用按**字节**判断的 `isspace`，其表不会将 U+00A0 的 UTF-8 首字节识别为空白。前者是运行结果，后者是对指定版本的源码推断。直接用同一适配器既生成又校验，不能发现这种分歧。**最小修订**：指定数学边界采用的空白规则和预期节点，加入 Unicode 空白、独占 `=`、美元后接数字的独立样例；保留 r1 已有、r2 删去的每次发布固定适配器版本要求，或记录等价的可复现版本依据。[Pandoc 数学规则](https://pandoc.org/MANUAL.html#extension-tex_math_dollars) · [comrak 美元扫描源码](/Users/develata/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/comrak-0.59.0/src/parser/inlines.rs:2230) · [字节分类表](/Users/develata/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/comrak-0.59.0/src/ctype.rs:22)

## r1 的 19 项复核

“已解决”指原问题在 **ADR 条文**中已得到回答。产品验收执行情况另列于表后。

| r1 # | 状态 | r2 章节、短引文与判断 |
|---|---|---|
| 1 | 部分解决 | §1 “After each successful publish”；§3 “in place or in the backup path”。已定义暂停和保全，交换后的恢复对象及合法新内容的摄取仍不确定。见发现 1。 |
| 2 | 已解决 | §2 “insertions and deletions of CR and LF characters”“Every unchanged character keeps its identity”。已修复只能增删 CR 的表达错误；验收仍漏保留下来的换行字符身份。 |
| 3 | 部分解决 | §2 “it inserts CRLF instead”。原 `b` 与 LF 之间的反例已修复；CRLF 内部位置和退出空任务项仍推翻 “always”。 |
| 4 | 部分解决 | §4 G “`$…$` inline and `$$…$$` display”，R 单列数学围栏；G 的通用 “Fenced code with an info string” 仍允许相同输出。 |
| 5 | 部分解决 | §6 “re-parses, in its original context … with identical content”。原数字、空格反例已处理；等号行、显示式生成边界及必须成功的用例仍缺。 |
| 6 | 部分解决 | §4 “named GFM extensions”“Parse layer and view layer are separate”。HTML 视图冲突已分层，基础解析与扩展解析的例 611、612 仍冲突。 |
| 7 | 已解决 | §6 “A retried request lands once”“A toggle is two different intents”；并明确允许并发结果 `[xx]`。原幂等矛盾已消除，agent 受理阶段另见发现 9。 |
| 8 | 已解决 | §5 “source of every changed range”“keyboard-accessible reveal, including in read-only views”。原来只读审阅无法发现隐藏变更的问题，在规则层已解决。 |
| 9 | 已解决 | §1 “Text the user or another tool wrote … is preserved”；§4 “with no attributes”；§5 明列 images、autolinks、数学链接。原来的用户文本与系统注入混淆已清除；新增远程策略另见发现 6–7。 |
| 10 | 部分解决，延期有条件地自洽 | Consequences “Link-to-ID binding and rewriting links on rename … That decision must define …”。独立作 R3 不违反纯文本 Op；首次依赖目标身份的激活必须等 R3，§5 目前没有该条件。 |
| 11 | 部分解决 | §4 “earliest following line”“the block may be empty”“Invalid YAML: shown as source”。最早关闭、CR 和适配器绕行已写清；未闭合时回退多大范围，以及 EOF 关闭行的验收样例仍需钉住。 |
| 12 | 部分解决 | §6 “allowed edit ranges … before it runs”；Consequences 检查范围外 `(ID, value, author)`。仍缺范围内精确输出、最小 Op 与命令后实际发布字节的联合判据。 |
| 13 | 部分解决 | §2 “maps back to the original range”“`cr_lines` … without `unicode_lines`”。规则与 Ropey 配置成立；L168、L172 的显示／文件检查尚不能验证光标、选区和 diff 的源偏移。 |
| 14 | 部分解决 | §4 “`[x]` and `[X]`”“only in a top-level blockquote”“with no definition stays literal text”，并解释了 wikilink 内标准链接。遗漏重复脚注定义。 |
| 15 | 部分解决 | §4 Mermaid “get a diagram preview”；§5 失败时 “source with an error mark”“no text Op”。原 Mermaid 义务和失败隔离已补，但“其他 info string 都是代码”给数学围栏引入了相反要求。 |
| 16 | 部分解决 | §3 “regular file whose extension is `.md` (ASCII case-insensitive)” 和 “valid UTF-8 in its entirety”。新文件分类已明确，已绑定文件改后缀／被忽略仍没有转移规则。 |
| 17 | 部分解决 | Consequences “fails with a non-zero exit”“seed inputs, not gates”。已纠正研究 bench 的证据地位；部分门无唯一预期，缺远程零请求、成功转换及条件性 Phase 5 入口。 |
| 18 | 已解决 | §7 “Any change to G or R, to parse precedence, or to visibility or activation semantics”；“History is rendered with the current dialect”。版本范围、历史解释和回滚策略均已回答。 |
| 19 | 已解决 | Context “may show as plain text”；Consequences “Markdown source export”。两处过度概括均已收紧。[Obsidian 官方说明](https://obsidian.md/help/obsidian-flavored-markdown) |

## 验收门与核查边界

**现有门部分可证伪，整体不足以验收拟新增的不变量。** 已具备明确失败条件的例子包括真实文件字节是否相等、重启是否新增 Op、两个指定公式是否跳过，以及溢出表格单元格的变更能否在 diff 中看到。最值得先补的是四组能让错误实现变红的断言：**非法备份修复后的精确状态、同一规范输入在两种配置下的各自预期、必须成功的转换及其精确 Op、所有渲染入口在手势前的零外部请求**。项目当前处于 Proposed，缺少未来阶段的实现本身没有被计为 blocker。

**本次实际运行的只读检查：**

- 用 `git rev-parse --verify` 核实 r1、r2，用 `git rev-parse HEAD` 确认工作区 HEAD 为 `d82a672ce…`。用 `git show` 读取指定提交的 ADR、原审查、架构、roadmap、决策日志、survey、移植合同、旧验收和 bench 源码；用 `git diff --unified=1 1cad60cbd 560375ab0 -- docs/adr/0022-projection-dialect-and-byte-fidelity.md` 核对差异。`git rev-parse 560375ab0:docs/adr/0022-projection-dialect-and-byte-fidelity.md` 与工作区 `git hash-object` 均得到 `a2810e875ceff9de56c7b0e263c56d505857f9d9`。
- 用 `python3 -B -c` 枚举字母表 `{a, CR, LF}` 上长度 0–5 的所有字符串及所有标量插入边界，以 `\r\n|\r|\n` 计数。共 **2,005** 次，**142** 次不满足“恰增一行”，全部位于 CRLF 内部。此结果是对 r2 算法的检查。
- 运行 `pandoc --version`，并通过标准输入调用 `pandoc -f commonmark -t native`、`pandoc -f gfm -t native` 和 `pandoc -f markdown+tex_math_single_backslash+tex_math_dollars -t native` 等对应 reader。对照了裸链接／邮箱、重复脚注、注释尾部、front matter 回退、围栏、美元与反斜杠定界符、Unicode 空白和等号行。Pandoc 结果仅用于报告中点明的对照。
- 用 `rg`、`sed` 阅读本地 crate 源码。comrak 0.59 的 front matter 搜索顺序、孤立 CR 限制，以及 1.0.0-rc.1 对段首引用定义位置的**特定修复**均有源码依据。Ropey 1.6.1 的 feature 关系也正确。RaTeX 0.1.16 解析器保存 `Href` 目标，但布局分支只把 `body` 交给 `layout_href`；由此不能推出产品已有可激活的命中区或统一过滤。外部核查使用官方规范、文档和上游 issue；本机 Exa 路由返回 `Unknown MCP server 'exa'`，随后用网页搜索取得一手来源。[comrak 修复回归例](/Users/develata/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/comrak-1.0.0-rc.1/src/tests/sourcepos.rs:800) · [Ropey 文档](https://docs.rs/ropey/1.6.1/ropey/#a-note-about-line-breaks) · [RaTeX 布局分支](/Users/develata/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/ratex-layout-0.1.16/src/engine.rs:507) · [GitHub alerts](https://docs.github.com/en/get-started/writing-on-github/getting-started-with-writing-and-formatting-on-github/basic-writing-and-formatting-syntax#alerts)

**未覆盖。** 指定提交的根 workspace 只有 `deve-model`、`deve-crdt`。本次未构建或运行 Cargo、研究 bench、三平台原子交换与旧文件描述符故障注入、双 peer 同步、浏览器／原生网络监测、真实 IME 或光标映射。报告中的数据丢失、错误激活和自动取图，分别是契约允许的失败路径或从旧代码得出的后果；没有将它们报作 r2 产品运行事故。全程未修改文件。

