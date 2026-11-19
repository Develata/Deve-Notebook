# ADR 0022 r4 — GPT-6.2 对抗审查（2026-11-19）

- 审查对象：`docs/adr/0022-projection-dialect-and-byte-fidelity.md` r4，提交 `b5a9fb709`；对照 r3（`afc4a62aa`）与 r3 审查的 13 项（`2026-11-19-adr0022-r3-codex-review.md`）。审查按 r4 的新写法进行：机制未写进 ADR 本身不算问题。
- 运行：`codex exec -m gpt-6.2-astra`，`model_reasoning_effort=high`，`-s read-only`，`--search`，macOS 原生，退出码 0，约 11 分钟。
- 结论：BLOCK。新发现 11 项（3 个 BLOCKER、7 个 MAJOR、1 个 MINOR）。r3 的 13 项中 8 项已解决、5 项部分解决。
- 处理：主会话逐条核对，修订结果是 ADR 0022 r5。
  - **本机核实：**
    - GFM 规范 §6.9 写明扩展自动链接只能出现在行首、空白之后，或 `*`、`_`、`~`、`(` 之后，所以例 602 在 GFM 下不应生成链接。comrak 0.59 和 1.0.0-rc.1 都会生成。
    - 用 Pandoc 3.13 交叉核对全部 652 例：`commonmark` 与 `gfm`（去掉 `gfm_auto_identifiers`、`emoji`）结果不同的是 98、608、611、612。其中 98 来自 Pandoc 的 YAML 元数据规则，不含 602。
    - 缩进四格的 `\[\text{a`、`    =`、`b}\]`，comrak 0.59 读作 display math。
    - `$$`、`1`、`=`、`2`、`$$`：comrak 0.59 和 1.0.0-rc.1 都读作 H1 加段落，Pandoc 3.13 读作 display math。
    - Enter 的插入结果：在字母表 {a, CR, LF} 上长度 ≤5 的全部字符串和全部选区中，共 6,652 例，插入的字符恰好落在一个逻辑换行里，紧随其后的位置都不在 CRLF 内部。
  - **按条文推理成立：** 其余各条。
  - **r5 的修订方式：** 删去 r4 的三处机制性断言，即"先复制""首次读取的字节""第三个发布完成条件"，改为性质加 Phase 3 必须定义的清单。
- 正文中的文件链接是审查当时的本机绝对路径，行号指 `b5a9fb709`。

---

**最终判定：BLOCK。** r4 可以把恢复状态机和等号行连接算法留给 Phase 3、6a，但有三件事必须在接受 ADR 前定清楚：保全非法备份何时允许完成一次发布、CommonMark 例 602 究竟应不应该生成链接，以及公式的“必须转换”和“必须保留原文”谁优先。这三处都能构造出具体反例。修复均不需要改变 D21、D23 的产品选择。

审查固定在 `b5a9fb7095bcbe546979f638566cb7b60e03028c`。提供的 r4 副本与 Git blob `c58e7c85d2603e2d76ef648cdbb7120f5b2ca908` 一致，提供的 diff 与从 `afc4a62aa` 重新取得的 diff 一致。三份 StickyMD 材料也与其 `1fb1894` 提交逐字节一致。以下 ADR 行号均指固定版本。全程未修改文件。

## 发现，按严重性排序

1. **BLOCKER · BLOCKER — 保全了旧字节，仍可能把一次未完成的发布记成成功。** §3 L79–90、Consequences L318–320 写的是 “third completion condition: explicit recovery with the recovery file kept”。设交换把 host 版本 `N` 放到正式路径，换出的非法 `E` 已完整保全。用户显式恢复前，正式路径又被写成合法 `V`，或者已经缺失。此时第三条件成立，却不能据此把正式路径记为 `N`。Windows 还有无需并发写入的反例：`ReplaceFileW` 返回 1177 时，旧文件可以已在备份名下，而替换文件仍在它原来的名字下。**影响**是错误推进 `F_B`，进而漏收外改、覆盖 `V` 或错记作者。例如 `B=a`、`N=aH`、`V=aHv`，若把基于 `N` 的保存按 `B` 摄取，`H` 可能再次作为外部字符进入账本。**最小修订**是把第三条件限定为“本次交换的非法旧内容已处置”，保留架构原有的正式路径核对。Phase 3 必须分别验收正式路径为本次 `N`、已知 `B`、新 `V`、非法、缺失，以及已有 `N₂` 的情况。断言实际文件、推进的是哪次记录、外改基线和作者；现有合法 `E` 恰好入账一次、host 的 `N` 零额外 Op、1177 恢复三道门继续独立成立。[架构 §6](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:93) · [路线图 Phase 3](/Users/develata/gitclone/Deve-Notebook/docs/roadmap.md:59) · [Microsoft 对错误 1177 的定义](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-replacefilew)

2. **BLOCKER · BLOCKER — 第一次恢复副本正确，不能证明旧文件描述符后来写入的版本也被保全。** §3 L80 写 “bytes as first read”，文件门 L261–265 在旧描述符写入后检查的仍是第一次读到的 `E₀`。反例是先保全 `E₀`，随后旧描述符把交换出来的文件改成 `E₁`，host 在显式恢复时只核对 `E₀` 的副本并释放备份。现有副本断言仍可全绿，`E₁` 却随投影清理丢失。另一个边界是已经读到 `E₀`、副本和暂停记录尚未共同持久化时进程终止；此时外部编辑器原位改写原件，重启无法从哈希还原首次读取。**最小修订**是明确可承诺恢复的持久化时点，以及复制失败、记录缺失或落盘失败时禁止哪些推进。显式恢复应绑定本次交换和所确认的副本，并保留架构 §6 对原备份的再次核对；在核对时发现 `E₁`，须按其有效性另行保全或摄取。测试应分别读回 `E₀` 和后续观察到的 `E₁`，并覆盖副本与记录之间的故障。Phase 5 空目录恢复也应核对尚未显式丢弃的副本与记录。Linux 上仅同步文件本身，并不能证明其目录项已持久化。[架构不变量 7 与 A1](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:22) · [Linux `rename(2)`](https://man7.org/linux/man-pages/man2/rename.2.html) · [Linux `fsync(2)`](https://man7.org/linux/man-pages/man2/fsync.2.html)

3. **BLOCKER · BLOCKER — 例 602 的固定期望与选定的 GFM 规则冲突。** §4 L94、L145–153 一方面写 “defined by specifications”，另一方面把 602 固定为 “extended autolinks”。官方输入是 `<https://foo.bar/baz bim>`。内部空格使整个尖括号形式无法成为 CommonMark autolink，而裸 `https` 前紧邻 `<`，也不满足 GFM §6.9 对扩展链接起点的限制。GFM 官方例 611 对相同结构的 `http` 输入明确输出纯文本。我重跑 comrak 0.59，确实得到一个以 `/baz` 结束的链接。**影响**是实现若正确执行 GFM 边界，反而不能通过 r4 的固定门。**最小修订**是把 602 归回官方 HTML，在适配器回归用例里记录 comrak 的偏差；重算清单。仅修正这一例时，计数是 **646/6**。608 中 URL 前有空格，不应随 602 一并移除。[CommonMark 例 602](https://spec.commonmark.org/0.31.2/#example-602) · [GFM §6.9](https://github.github.com/gfm/#autolinks-extension-) · [GFM 例 611](https://github.github.com/gfm/#example-611)

4. **MAJOR · SHOULD_FIX — 同一公式同时满足“保留整式”和“必须转换”。** §6 L188–192 同时写 “Otherwise the formula is left as it is and reported” 和 “is converted whenever the result re-parses”。取 `\[\text{a\n    =\nb}\]`，其中 `\n` 表示实际换行，等号前有四个空格。这个缩进避开了 Setext 抢占。我实测 comrak 将原文及**仅更换定界符**的版本都解析为 display math，公式内容相同；若把等号两侧接起来，`\text` 的文字空白则改变。前一条要求整式原样，后一条要求转换。**最小修订**是明定优先级，例如先排除不能安全连接的整式，再对其余候选执行 “whenever”，整命令拒绝优先于各式提交。并恢复 r3 中可独立检查的字节边界：连接步骤只可删除裸 `=` 两侧接缝处的换行与空白。否则，顺手删除同一公式远处 `a + b` 中的空格也可能满足“含义不变”，却改了用户源码。[StickyMD 转换合同](/Users/develata/gitclone/StickyMD/docs/plan/07_editor_and_ime.md:54) · [StickyMD 已有四空格成功样例](/Users/develata/gitclone/StickyMD/crates/stickymd-app/src/flow/editor.rs:841) · [comrak 的 Setext 问题](https://github.com/kivikakk/comrak/issues/880)

5. **MAJOR · SHOULD_FIX — Enter 的枚举数正确，但混合了两个入口，且没有最终光标断言。** §2 L59–64 要求空光标在 CRLF 内部时先吸附到 CR 前，非空选区删除后则 “without snapping”。L271–275 把 142 个 CRLF 内部的空选区也列入同一门。我独立枚举得到 **6,652 个区间、142 个内部空点**；其中 **108 个**在“先吸附”和“原偏移直接插入”下的输出字节不同。最短输入 `\r\n`、偏移 1，前者得到 `\r\n\r\n`，后者得到 `\r\n\n`，两者都多一个逻辑换行。命名例 `\rX\n` 选 `X` 的结果 `\r\r\n` 正确，但插入字节之后的偏移 2 又落在 CRLF 内。**最小修订**是保留全部枚举，标清哪些调用原始插入原语、哪些调用编辑器 Enter；分别断言实际插入点、首个合格分隔符、完整字节及最终合法 caret。非空选区仍从原 edit base 取首选分隔符。[CommonMark 行定义](https://spec.commonmark.org/0.31.2/#characters-and-lines)

6. **MAJOR · SHOULD_FIX — 远程请求门把同一部署内未经手势的请求漏掉了。** §5 L160–171 按目标和手势授权，L254 实际只数 “resources outside the deployment”。例如文档引用与只读 Web 同源的绝对 HTTPS 图片；错误实现可以后台预取图片，同时仍显示 alt、URL 和加载按钮。用户点击后图片正常显示，部署外请求仍为零，全部表面断言都能通过。**最小修订**是按文档目标及其授权方式计数：对要求手势的 URL，点击前客户端和服务端都应为零，点击后才允许指定加载。经仓库边界和权限核验的相对附件单列。至少使用同部署绝对 HTTPS、部署外 HTTPS、仓库内相对资源、`//host` 图片四个对照；最后一项应展示 alt 与 URL、无加载动作、无实际请求。该门随只读 Web 的首次暴露进入 Phase 5 是正确的。[D23 原文](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:28) · [RFC 3986 §4.2](https://www.rfc-editor.org/rfc/rfc3986#section-4.2)

7. **MAJOR · SHOULD_FIX — Phase 3 没有要求定义缺少 `F_B` 时的恢复。** §3 L80、L83 要求暂停记录含 `F_B`，恢复时 `V` 必须针对 `F_B` 摄取；L86–90 要求定义“没有待发布版本”，但这和“没有上一次成功发布”是两个不同状态。反例是 CLI 已创建 DocId、首个投影尚待发布，其他程序在正式路径上创建了非法文件。此时有待发布版本，按架构定义却没有“最近一次成功写盘”的 Frontier。若猜一个空基线，或把当前路径上的文件直接绑定到已有 DocId，都会影响来源归属。**最小修订**是在 must-define 清单加入“首次成功发布前的路径占用、基线与绑定”，并以该交错断言双方字节可取回、DocId 不误绑、不会构造虚假的 `edit_base`。具体状态表示可继续留给 Phase 3。[架构 §6 的基线定义](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:93)

8. **MAJOR · SHOULD_FIX — “固定期望”有些仍只是差异类别，另有一项解析门只有输入。** §4 L147–151 对剩余链接只写 “extended autolinks”，对 96 只写 “a heading `Bar`”；L229 对裸等号只写 “a lone `=` line inside display math”。实现若把 612 的目标写错但仍生成链接，或把 96 的 `Bar` 渲染为 H1，均符合这些简述。对于 `$$\n1\n=\n2\n$$`，原始 comrak 实测产生 H1 和段落；产品解析门没有说打开文档时预期什么，显式转换成功也不能代答。**最小修订**是为每个例外固定完整结构或 HTML，包括链接目标、周围文本和公式内容。96 的期望应为 front matter `Foo`、**H2** `Bar`、段落 `Baz`；98 的“空 front matter、空正文”成立。另给裸等号输入写明普通打开时的节点和范围，并独立测试显式转换。自定义 front matter 再加一个混合换行、较早 `...` 与较晚 `---` 同在的正例；96、98 都只测 LF 和 `---`。[CommonMark 官方语料](https://spec.commonmark.org/0.31.2/spec.json) · [comrak 上游例及解析结果](https://github.com/kivikakk/comrak/issues/880)

9. **MAJOR · SHOULD_FIX — 逐公式跳过和整命令拒绝尚缺一个能区分二者的批量门。** §6 L196–197 和 L283–292 已明确映射选区、无副作用重跑，以及拒绝时无 Op、无 Frontier 变化、无撤销项。现有两个 StickyMD 拒绝样例却没有再带一个**一定可以独立提交**的公式；原测试的可观察结果也是 `NoOp`。错误实现可以把“整批拒绝”做成“跳过问题式，提交同批其余公式”。反过来，碰到普通跳过式就拒绝全批，也可能通过各个单式样例。**最小修订**是加一对批量测试：将 `\(ok\)` 与 `\(x\)2` 分段，要求只转换前者、报告后者；再将 `\(ok\)` 与一个要求整批拒绝的样例分段，要求首次调用整篇正文、Op、Frontier、撤销均不变。再将选区缩到只含 `\(ok\)`，验证第二遍确实只检查映射后的范围。[StickyMD 拒绝样例及断言](/Users/develata/gitclone/StickyMD/crates/stickymd-app/src/flow/editor.rs:1042)

10. **MAJOR · SHOULD_FIX — 激活门只验证静态符号链接，没有把通过检查的对象与实际打开的对象绑定。** §5 L163–166 写 “checked after symbolic links are followed”。若实现先解析并检查路径，随后按原路径重新打开，两次操作之间目录项变化时，实际打开对象可能已在仓库外。L248–251 的静态用例仍会通过。另一个较小的缺口是 `notes/index.md` 中的 `x.md#t`：打开正确的 `notes/x.md` 却丢失 `#t`，也能同时通过“同名文件”和“当前文档 fragment”两项门。**最小修订**是对实际打开对象断言仓库边界，目标变化时允许安全失败；增加受控路径变化，以及同名目标带 fragment 的组合用例。无需提前决定未来的链接 ID 绑定。[RFC 3986 §5.2](https://www.rfc-editor.org/rfc/rfc3986#section-5.2) · [Linux 对受约束路径解析的接口说明](https://man7.org/linux/man-pages/man2/openat2.2.html)

11. **MINOR · NICE_TO_HAVE — 652/652 可以复现，但需要记录渲染配置。** §4 L144 写 “With no extensions … comrak 0.59 does so for all 652 examples”。我将本地 652 对输入与期望逐项对照官方 `0.31.2` 标签，再运行只读探针，结果确为 **652/652 HTML 精确相等**。条件是关闭语法扩展，并设置 `render.r#unsafe = true` 以输出规范要求的原始 HTML。仅用 `Options::default()` 会过滤原始 HTML，例如例 626。**最小修订**是把该选项写在 conformance 配置旁，并注明它仅供规范 HTML 比较；安全视图继续按自身期望验收。[官方带标签语料](https://github.com/commonmark/commonmark-spec/blob/0.31.2/spec.txt) · [comrak 上游对默认 HTML 过滤的说明](https://docs.rs/crate/comrak/latest#security)

## r3 的 13 条意见逐项裁定

“已解决”指 r3 所举反例在 r4 中已有明确裁决，不代表对应产品实现已经通过。

| r3 编号 | 状态 | r4 位置、短引文与裁定依据 |
|---|---|---|
| 1 | 已解决 | §3 L80 “Before the pause is reported”；L262 “byte-identical to the bytes first read”。可见暂停后原位重写或写旧描述符，仍须读回首次副本。发现 2 涉及其后的第二个版本及持久化边界。 |
| 2 | 部分解决 | §3 L87–90 “the version that swap wrote (`N`) differs from a later pending version (`N₂`)”。空闲、排队和重启均进入 Phase 3，延期合理；第三条件仍不能单独裁定正式路径、基线和作者，见发现 1、7。 |
| 3 | 已解决 | §6 L189、L198 “Otherwise the formula is left as it is and reported”；“not a proof”。L288 要求原 `\text` 反例逐字节不变。可安全连接的上下文留给 6a 合理；缩进后出现的规则重叠见发现 4。 |
| 4 | 部分解决 | §2 L64 “without snapping” 和 “still read from the edit base” 已唯一确定命名选区的结果；L272–274 未区分内部空点的两种入口，也未断言最终光标。 |
| 5 | 已解决 | §6 L188、L196–197 “left byte-identical and reported”“again on the mapped scope, without side effects”；L289–290 纳入半选公式和两个首次拒绝样例。原反例已被接住；批量事务的区分见发现 9。 |
| 6 | 已解决 | §6 L195 “Both steps use §2’s line breaks”；L284 明列 “LF, CR, CRLF and mixed line endings”。移植若继续只按 `\n` 分行，将无法通过。 |
| 7 | 部分解决 | §4 L145–153 “runs all 652” 和 “only proposes changes” 解决了只跑差异编号、用新实现自行批准期望的问题。602 的规范归因错误，部分固定期望仍不完整，见发现 3、8。 |
| 8 | 已解决 | §4 L131 “only the front-matter candidate is withdrawn”；L239 要求标题、任务项和公式三者都被识别。 |
| 9 | 已解决 | §4 L137 “including `<!-->` and `<!--->`”；L238 明确断言可见字节、隐藏范围和 reveal，足以裁决原反例。[官方例 626](https://spec.commonmark.org/0.31.2/#example-626) |
| 10 | 已解决 | §4 L120 “The product adapter enforces this”；L225–228 包含四个反例和 `$x$` 正例。独立实测 comrak 对四例都认作公式；Pandoc 3.13 对两种空白均在开符侧拒绝、闭符侧接受，与 r4 对差异方向的描述一致。[Pandoc 手册](https://pandoc.org/MANUAL.html#extension-tex_math_dollars) · [Unicode `White_Space` 数据](https://www.unicode.org/Public/17.0.0/ucd/PropList.txt) |
| 11 | 部分解决 | §5 L163–166 “directory of the document that contains it”“no load action either” 解决了解析起点与 `//host` 图片的冲突。原意见中的 `x.md#t` 尚无验证文件和片段均正确的组合断言。 |
| 12 | 部分解决 | L253 “before the view is first exposed, together with the safe-view, activation and reveal gates” 解决了首次发布阶段错误。L254 “outside the deployment” 仍遗漏同部署绝对 URL，见发现 6。 |
| 13 | 已解决 | §5 L161 “A `mailto` URI is handed to the mail handler”。能覆盖带主题或正文的完整 URI，且保留显式手势要求。[RFC 6068](https://www.rfc-editor.org/rfc/rfc6068#section-2) |

**阶段与验收结论。** Phase 3 负责真实文件、发布和恢复，Phase 6a 负责语法编辑与 Enter，采用只读 Web 时由 Phase 5 在首次暴露前负责其安全视图、激活、揭示及请求观测，这些归属与固定路线图一致。ADR 仍为 Proposed，架构和路线图尚未改写本身不构成缺陷。接受时应把第三条件的适用范围和旧崩溃门一起写入架构 §6、路线图 Phase 3，并把恢复副本纳入 Phase 5 的备份恢复断言。按现文移抄，“在 Phase 3 自行定义的点得到该阶段自行规定的结果”不足以独立验证不变量 7。

**未覆盖。** 本次运行了原始 comrak 探针、Pandoc 3.13 和独立 Enter 枚举；验证了原始扩展配置产生的五个差异编号，以及按 r4 首行规则只有 96、98 构成 front matter。没有运行完整产品适配器或完整 GFM 扩展套件，没有执行真实文件交换、断电、Windows 1177、跨平台符号链接竞争、浏览器与服务端请求观测、UTF-16 编辑器或 CRDT 撤销。上述恢复与激活问题是可复核的设计反例，不能记作已复现的产品事故。