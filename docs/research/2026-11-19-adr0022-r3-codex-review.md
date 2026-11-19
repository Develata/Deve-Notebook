# ADR 0022 r3 — GPT-6.2 对抗审查（2026-11-19）

- 审查对象：`docs/adr/0022-projection-dialect-and-byte-fidelity.md` r3，提交 `afc4a62aa`；对照 r2（`560375ab0`）与 r2 增量审查的 12 项（`2026-11-19-adr0022-codex-delta-review.md`）。D23 的产品选择已由所有者确定，审查只检查其表述与可实现性。
- 运行：`codex exec -m gpt-6.2-astra`，`model_reasoning_effort=high`，`-s read-only`，`--search`，macOS 原生，退出码 0，约 9.5 分钟。
- 结论：BLOCK。新发现 13 项（3 个 BLOCKER、9 个 SHOULD_FIX、1 个 NICE_TO_HAVE）。r2 的 12 项中 4 项已解决、8 项部分解决；第 7、10 项的延期被判为自洽。
- 处理：主会话逐条核对，修订结果是 ADR 0022 r4。
  - **本机核实：**
    - comrak 0.59 基础配置与 CommonMark 0.31.2 全部 652 例的规范 HTML 逐字节一致。
    - 规范例 626：comrak 把 `<!-->`、`<!--->` 读作完整注释，其后的 ` foo -->` 是可见文本。
    - 产品配置下 `\(a=b\)2` 是公式，而 `$a=b$2` 不是，所以等号连接成功、定界符替换失败的公式会只改了一半。
    - StickyMD 的等号连接按 `'\n'` 分行（`stickymd-render/src/math_text.rs`），纯 CR 换行的公式不会被处理。
    - Enter 规则改为"首选分隔符取自编辑基线、在删除点直接插入、不吸附"后，在字母表 {a, CR, LF} 上长度 ≤5 的全部字符串和全部选区（含空选区）上，共 6,652 例，删除后都恰好多一个换行。
  - **按条文推理成立：** 其余各条，包括 `\text{a`、`=`、`b}` 在连接后改变文本参数（审查用 Pandoc 比较了 MathML）、备份路径恢复与架构 §6 发布完成条件的冲突。
  - **未核实：** StickyMD 已发布的转换动作是否同样受第 3、6 项影响。
  - **r4 的修订方式：** ADR 只保留决定、D23 的规则和可证伪的性质；恢复状态机、等号连接规则等机制改为 Phase 3、Phase 6a 工作项必须定义的清单，审查给出的反例列为必测用例。
- 正文中的文件链接是审查当时的本机绝对路径，行号指 `afc4a62aa`。

---

**裁决：BLOCK。建议 ADR 0022 r3 保持 Proposed。** 有三项阻断。暂停记录不能保证已观察到的非法字节可取回，备份恢复缺少与发布完成条件一致的状态转换，等号行连接则能改变公式含义，同时通过 r3 的字节和幂等检查。这三项都可以在保留 D23 全部产品选择的前提下修复。

我核对了提交 `afc4a62aa`、相对 `560375ab0` 的差异和上一轮审查原文。给出的两份 ADR 副本、差异文件和 r2 审查副本均与仓库内容一致。以下行号指 r3。我没有修改文件。开始时工作树干净，复查时有 7 个与本审查无关的 UI 参考 PNG 出现修改，审查基线仍是指定提交。[r3 正文](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md) · [r2 审查](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-19-adr0022-codex-delta-review.md) · [D23](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:28)

## （a）发现，按严重性排序

1. **BLOCKER | BLOCKER** — §3 L72–75 “names the path … their hash”，文件门 L223 “original bytes are retrievable”。**反例**：host 读到正式路径上的非法字节 `E`，持久化路径和哈希。编辑器在同一文件上原位保存合法 `V`，随后 host 崩溃。重启能找到 `V`，也能证明它与 `E` 不同，却无法从哈希恢复 `E`。交换后的备份也可能被旧文件描述符继续写入，单纯保留路径或硬链接同样不足。**影响**：自动恢复可以成功，而已经对用户承诺可取回的字节永久丢失。**最小修订**：进入可见的暂停状态前，将本次实际读到的 `E` 保存为不受后续写入影响的持久副本，以哈希关联暂停记录。测试应在原位改写、旧描述符再次写入及重启后逐字节读回 `E`，同时保留 D23 的自动／显式恢复分流。[ADR §3](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:69) · [架构不变量 7 及发布协议](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:93)

2. **BLOCKER | BLOCKER** — §3 L75 “if it equals the pending version, only the record advances; anything else is an external edit”。**反例**：最近成功版本为 `B`，本次交换产物为 `N`，备份是非法 `E`，正式路径仍是 `N`。显式恢复保留 `E` 后，r3 要求推进记录。架构 §6 规定，只有备份等于预期旧哈希，或其内容已作为外改入账，发布才完成；`E` 两项都不满足。另有两个实际分支：空闲的已跟踪文件可以在没有待发布版本时变为非法；暂停期间也可以确认更新的 `N₂`。若拿最新 pending 与正式路径比较，会把 host 自己的 `N` 当作外改。**影响**：同一事故可产生不同的发布记录、Frontier 和作者归属。**最小修订**：明确“显式确认且非法备份已持久保全”是该次交换的第三种完成条件，并同步改入架构 §6。记录应区分可空的待发布状态、该次交换的 `N` 和后来排队的 `N₂`。列出正式路径为 `N`、已知 `B`、新的合法 `V`、仍非法或缺失时的转移及预期 Op；零 Op 限于该次非法摄取。分别在保全、入账和推进记录之间重启。[ADR 恢复条款](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:72) · [架构 §6](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:91) · [Phase 3 崩溃门](/Users/develata/gitclone/Deve-Notebook/docs/roadmap.md:61)

3. **BLOCKER | BLOCKER** — §6 L168–170 “whitespace that TeX ignores … the rendered formula is unchanged”。**反例**：在 `\[…\]` 内放置三行 `\text{a`、`=`、`b}`。它不含列出的任一排除项。连接得到 `\text{a=b}`，被删的换行位于 `\text` 的文本参数内，空白有意义。我用 Pandoc 3.13 单独比较 TeX 内容，连接前的 MathML `mtext` 在等号两侧保留空白，连接后为 `a=b`；本机 RaTeX 0.1.14 的源码也把 `\text` 参数切到文本模式。转换后的源码可以稳定地通过第二遍检查。**影响**：命令会把改变公式内容的删除作为正常编辑提交，且现有验收可以全绿。**最小修订**：删除“这些排除项足以证明等价”的断言。仅在能确认两处都处于忽略空白的数学上下文时连接，遇文本参数或无法判定的宏则保留原文并报告。将本例与普通 `a`、`=`、`b` 成功例成对验收。上游 issue 证明了 Setext 抢占，未证明任意连接都保持 TeX 语义。[ADR §6](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:167) · [RaTeX 文本参数实现](/Users/develata/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/ratex-parser-0.1.14/src/functions/text.rs:9) · [comrak #880](https://github.com/kivikakk/comrak/issues/880)

4. **SHOULD_FIX | MAJOR** — §2 L54–60 “deletes the selection and then applies the primitive” 和 “reads the command's edit base”。**反例**：在 `\rX\n` 中只选中 `X`。删除前首选 CR，删除后首选 CRLF，删除点又恰在新形成的 CRLF 内。按原基线选分隔符得到 `\r\r\n`；按删除后文本在原始偏移插入得到 `\r\n\n`；若先按 caret 规则吸附再插入，还可得到 `\r\n\r\n`。三者的逻辑换行数相同。**影响**：换行计数门无法裁决客户端应签发哪些字节。**最小修订**：指定首选分隔符取自哪个快照，以及删除点直接交给原语还是先吸附。用这个选区断言精确字节和最终光标；原语的穷举门也应断言选择的是首个满足条件的分隔符。[ADR §2](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:53) · [CommonMark 行定义](https://spec.commonmark.org/0.31.2/#characters-and-lines)

5. **SHOULD_FIX | MAJOR** — §6 L173–177 “Every other formula is left unchanged and reported” 和 “whole command is rejected”。**反例**：输入三行 `\(a`、`=`、`b\)2`。第一步可得到 `\(a=b\)2`。我实测 comrak 将其识别为公式，而 `$a=b$2` 是普通文本，因此第二步必须跳过。若保留第一步删除，用户看到“跳过”，该公式的原字节已经改变；再跑一次也没有编辑。另一个方向，StickyMD 已有必须拒绝整个操作的样例 `$$a\n=\nc \[b\]`，r3 的门只要求成功结果第二次无编辑，没有要求这类输入第一次就零提交。**最小修订**：明确第二步失败时该公式的第一步是否回滚，以及用户收到的结果。把整命令检查定义为提交前对**映射后选区**运行一次无副作用的两步计算。复用 StickyMD 的拒绝样例，断言首次调用的正文、Op、Frontier 和撤销记录都不变；加一个选区只覆盖半个公式的用例。[ADR 转换门](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:241) · [StickyMD 选区和提交合同](/Users/develata/gitclone/StickyMD/docs/plan/07_editor_and_ime.md:93) · [已有拒绝样例](/Users/develata/gitclone/StickyMD/crates/stickymd-app/src/flow/editor.rs:1042)

6. **SHOULD_FIX | MAJOR** — §2 L46 “LF, CR or CRLF”，§6 L166 “set by the port contract”。**反例**：`\[\ra\r=\rb\r\]` 使用合法的纯 CR 换行。comrak 0.59 对它和 LF 版本都产生 Setext 标题，但 StickyMD 第一步用 `str::lines()` 筛查裸 `=`，后面还按 `'\n'` 分行。直接照搬会漏掉 CR 版本，而 r3 的转换成功门只需用 LF 就能通过。**最小修订**：要求两步共享 §2 的行边界，并将同一连接样例参数化为 LF、CR、CRLF 和混合形式，断言连接点之外的原字节、ID 和作者。[StickyMD 前置筛查](/Users/develata/gitclone/StickyMD/crates/stickymd-render/src/math_text.rs:63) · [StickyMD 分行实现](/Users/develata/gitclone/StickyMD/crates/stickymd-render/src/math_text.rs:468)

7. **SHOULD_FIX | MAJOR** — §4 L130–136 “the list has 7”，Consequences L203 “plus the listed overrides”。**七个编号有依据，验收仍缺独立期望值。** 我将本地语料的 652 组 Markdown／HTML 与官方 `0.31.2` 标签逐例核对，再用 comrak 0.59 比较。基础配置 **652/652** 与规范 HTML 精确一致；开启探针中的产品扩展后，差异恰为 **12、602、608、611、612**；按 r3 自定义首行规则扫描全部输入，另外只有 **96、98** 构成 front matter。反例是新适配器吞掉例 96 的尾部 `Baz`，或改变清单外的例 1：只测七个编号、只核对“发生了差异”，或用新实现重生成期望，都可能放行。**最小修订**：产品配置也遍历全部 652 例。645 例沿用官方期望，七例固定经审定的输出或结构和剩余正文；重新生成差异只能提出变更，语义改变按 §7 审批。命名的 GFM 样例另跑。[ADR 一致性门](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:128) · [官方测试语料](https://spec.commonmark.org/0.31.2/spec.json) · [官方 0.31.2 源文件](https://github.com/commonmark/commonmark-spec/blob/0.31.2/spec.txt) · [GFM 规范](https://github.github.com/gfm/)

8. **SHOULD_FIX | MAJOR** — §4 L117 “the whole document is parsed as ordinary CommonMark”。**反例**：首行 `---`，随后是 `# 标题` 和 `\(x\)`，没有关闭行。纯 CommonMark 保留标题并把公式读作转义括号；关闭 front matter 识别后按产品方言重解析，则保留标题和数学节点。现有“未关闭后跟标题”门对两种实现都通过。**影响**：文首一行可以改变整篇数学、任务项及其他扩展的识别，与 D21 的无条件识别承诺不一致。**最小修订**：明确仅撤销 front matter 候选，从文首按其余产品规则解析。用同时含标题、任务项和公式的输入验收。[ADR §4](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:114) · [D21](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:26)

9. **SHOULD_FIX | MAJOR** — §4 L123 “hides exactly its `<!--`…`-->` span”。**反例**：CommonMark 0.31.2 官方例 **626** 包含 `foo <!--> foo -->`。我实测 comrak 将 `<!-->` 识别为完整的行内 HTML，后面的 ` foo -->` 是可见文本。若按 r3 的起止串向后找 `-->`，会多隐藏一个 `foo`；`<!--->` 还有同类问题。**最小修订**：指定两个短注释形式在安全视图里是按自身范围隐藏，还是整段显示为源码。两种选择都应保留后续正文。用例 626 的两段分别断言可见字节、隐藏范围和键盘揭示结果。[ADR HTML 规则](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:121) · [官方例 626](https://spec.commonmark.org/0.31.2/#example-626)

10. **SHOULD_FIX | MAJOR** — §4 L106 “the adapter is corrected **or the case is listed**”。**反例**：输入 `$`、U+00A0、`x$`。本机 comrak 0.59 识别为公式；把差异登记下来即可满足这个分支，却直接违反 D23。实测 Pandoc 3.13 在开符后遇 U+00A0、U+3000 均判为文本，在闭符前遇二者均判为公式，r3 对 Pandoc 差异方向的描述成立。**最小修订**：D23 所定边界必须在产品适配层纠正；差异清单可记录原始解析器行为。门应明确四个输入的产品期望均为文本，再加普通 `$x$` 成功例，避免禁用全部美元数学也能通过。[ADR 数学规则](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:101) · [Pandoc 手册](https://pandoc.org/MANUAL.html#extension-tex_math_dollars) · [Unicode White_Space 数据](https://www.unicode.org/Public/UCD/latest/ucd/PropList.txt)

11. **SHOULD_FIX | MAJOR** — §5 L143–149 “resolves against the current file tree” 和 “a remote image … with an explicit load action”。**反例**：`notes/index.md` 链接 `x.md#t`，仓库根和 `notes/` 各有一个 `x.md`。“当前文件树”没有钉住解析起点。另一个直接冲突是 `![图](//host/a.png)`：它同时满足“远程图片提供加载动作”和“网络路径不可激活”。当前激活门只列 `javascript:`、`//host`，漏掉越出仓库的路径及片段的正向行为。**最小修订**：从来源文档的投影目录解析路径，分开处理路径和片段，按实际解析目标检查仓库边界，再为允许的目标提供相应动作。用当前文档 `#t`、子目录同名目标、仓库外目标、指向仓库外的符号链接以及 `//host` 图片验收。未绑定链接按当前树打开、未来 ID 绑定另作 R3 决定，这项延期本身自洽。[ADR 激活规则](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:142) · [R3 待决清单](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:257) · [RFC 3986 §4.2](https://www.rfc-editor.org/rfc/rfc3986#section-4.2)

12. **SHOULD_FIX | MAJOR** — Consequences L215–219、L271 将 Phase 5 的条件性发布门限定为 “the remote-request gate”。**反例**：只读 Web 首次发布时，页面打开、滚动、悬停均发出零个外部请求，但仍将 `//host` 渲染为可点击导航，或将不在允许范围内的 HTML 直接解释。它可以通过全部 Phase 5 新门。反过来，L217 的 “zero requests triggered by document content” 若按所有网络请求计数，又会把经授权读取本仓库图片的同源请求计入。**最小修订**：若采用只读 Web，将它实际暴露的安全视图、激活和只读揭示门一并前移至首次发布前。对自动请求断言目标是外部资源，分别观测浏览器和服务端；另测显式加载允许的 HTTPS 图片确实生效。原生编辑与结构化命令仍在 6a。[ADR 阶段门](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:215) · [路线图 Phase 5](/Users/develata/gitclone/Deve-Notebook/docs/roadmap.md:82)

13. **NICE_TO_HAVE | MINOR** — §5 L143 “`mailto` … only hands an address to the mail client”。**反例**：`mailto:a@example.org?subject=Review&body=Hello` 可以同时交付收件人、主题和正文。**最小修订**：改为“显式手势后将 `mailto` URI 交给邮件处理程序”。D23 的激活选择无需改变。[ADR §5](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:143) · [RFC 6068 §2、§6](https://www.rfc-editor.org/rfc/rfc6068#section-2)

### NEEDS_VERIFICATION

- **NEEDS_VERIFICATION** — Phase 3 文件门。此次没有执行真实投影发布、崩溃注入、旧描述符写入或 Windows `ReplaceFileW` 失败恢复。发现 1、2 是从状态转移推出的设计缺陷。实现验收需要同时读取恢复副本、正式文件、发布记录、签名 Op 和 Frontier。[路线图 Phase 3](/Users/develata/gitclone/Deve-Notebook/docs/roadmap.md:59)
- **NEEDS_VERIFICATION** — Phase 5／6a 产品门。已运行原始 comrak、Pandoc 和独立换行枚举；尚无完整产品适配器、浏览器请求观测、默认实时渲染、UTF-16 选区或真实同步回执。特别是七例的编号核实，不能替代自定义 front matter、Unicode 修正和安全视图组合后的全量验收。[ADR Consequences](/Users/develata/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:197)

## （b）r2 的 12 项逐项复核

“已解决”指 r3 已回答上一轮相应的设计问题。延期项分别说明本轮能确认的边界。

| r2 发现 | 状态 | r3 章节、短引文与证据 |
|---|---|---|
| 1 非 UTF-8 恢复 | 部分解决 | §3 “Only an explicit recovery resumes”。两类路径与恢复权限已确定，原字节保全和备份发布完成条件仍有反例，见 1、2。 |
| 2 Enter | 部分解决 | §2 “first of these that adds exactly one” 和 “Structural Enter”。独立穷举 **2,005** 个位置，其中 **142** 个在 CRLF 内，零计数失败。首选、CRLF 回退、LF 回退分别命中 **1,747、192、66** 次。列表退出单列正确；选区的确定字节仍待修，见 4。 |
| 3 规范冲突 | 部分解决 | §4 “Conformance has three layers”。基础配置、产品解析、安全视图已拆开，七个差异编号有依据；全量产品验收和独立期望值尚未钉住，见 7。 |
| 4 `math` 围栏 | 已解决 | §4 “first word … exactly and case-sensitively”；门要求 “no command or template emits a `math` fence”。读取、分派、生成限制一致。原始 comrak 返回 `CodeBlock`，正好说明需要产品分派。 |
| 5 数学转换 | 部分解决 | §6 “converted whenever” 和 “mid-line … in place”；门已有必须成功的例子，行中 `\[x\]` 与 `$$x$$` 在本机 comrak 均为 display math。等号行语义和两步失败结果仍不完整，见 3、5、6。 |
| 6 远程图片 | 已解决 | §5 “alt text and URL with an explicit load action”，Consequences 限定 “repository attachments”。旧的相对路径冲突已消除，显式记录了旧图片 widget 自动设置 `src` 的行为变化。新出现的规则交叉见 11、12。 |
| 7 链接身份 | 部分解决，延期自洽 | §5 “at activation time”；Consequences “once identity binding exists”。按当前路径打开给出了绑定前的答案；改名复用、目标失踪、歧义和大小写碰撞列入 R3。当前解析起点及动作优先级仍可独立修正，见 11。 |
| 8 最小编辑与作者 | 已解决 | Consequences “exact replaced bytes … actual Ops … published file”，并明确 “surviving CR keeps its identity”。已覆盖范围内错误写入、幸存换行身份和强制重扫。 |
| 9 peer 与过期 agent | 已解决 | §6 “Signed Ops … merge”；过期且重叠的 agent 请求 “is not applied”。门分别断言合并／标记和返回新基线／零 Op；通用受理留在 Phase 4，语法命令在 6a 重跑，符合路线图。 |
| 10 失去候选资格 | 部分解决，延期自洽 | §3 “Phase 3 must define … DocId, its path binding and its pending publish”，并列出改后缀、复用旧名的门。延期与投影首次实现同阶段；Phase 3 须再填写两份文件的正向预期绑定，仅断言“没有错绑”会允许两份都不跟踪。 |
| 11 可见源码范围 | 部分解决 | §4 “first one wins”“Later duplicates … literal source”，§5 “Revealing never grants write access”。重复脚注、普通闭注释尾部和只读权限已明确；未闭合 front matter 的回退方言和短注释范围仍有问题，见 8、9。 |
| 12 美元边界与版本 | 部分解决 | §4 “Unicode `White_Space`”，Consequences “pinned per release”。产品规则、版本和关键输入已列出，但 “or the case is listed” 仍允许交付违反 D23 的行为，见 10。 |

## （c）最终裁决

**BLOCK。** 阶段主线合理：文件与摄取在 Phase 3，通用 agent 冲突处理在 Phase 4，语法编辑和原生视图在 Phase 6a。若采用 Phase 5 只读 Web，它首次暴露的视图和激活行为也要在该阶段验收。

现有门中，基础 HTML、普通 Enter 的换行增量、幸存 CR 的身份、过期 agent 的零 Op 都有可判定的失败条件。暂停后的“Frontier 正确”、缺少期望输出的覆盖清单，以及只检查第二次运行的转换门，仍能让错误实现通过。接受 r3 前，至少应先解决发现 1–3，并给恢复状态和转换拒绝路径补上能区分正确与错误实现的预期结果。