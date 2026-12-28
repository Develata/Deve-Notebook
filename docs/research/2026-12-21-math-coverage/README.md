# 数学公式覆盖实测（2026-12-21）

> 历史记录。现行范围与状态见 [work/6a-render.md](../../work/6a-render.md)。

问题：所有者以数学为专业，公式支持必须足够好（D87）。RaTeX 现在离这个要求有多远，缺口怎样补？

方法：[`corpus.txt`](corpus.txt) 共 115 条，每行 `类别|公式`，编号从 000 起；按概率论、大偏差、随机图与渗流的写法，加上 amsmath、mathtools、amssymb 等常用命令手写，不取自任何论文。同一条分别交给 RaTeX 0.1.16（解析、布局、输出 PNG）、KaTeX 0.19.1（只看是否报错）和 TeX Live 2026 的 pdfLaTeX（参考图），再由 Claude 把 RaTeX 与 LaTeX 的图逐条并排目视比较。

局限：样例只有 115 条，不代表全部用法；对错由目视判断，没有像素或度量比较；没有人复核。LaTeX 参考图在 067、088、090、108 四条上因缺少宏包或编码设置而无效，其中 RaTeX 接受的 067、090、108 只看了 RaTeX 的图。

## 结果

| | 条数 |
|---|---:|
| RaTeX 接受 | 90 |
| RaTeX 拒绝 | 25 |
| KaTeX 接受 | 88 |

RaTeX 接受的 90 条里，大多数与 LaTeX 的图一致或只差细小间距。上下标、分式、根号、可变定界符、矩阵、`cases`、`aligned`、`substack`、可伸缩箭头、大运算符和常用符号都在其中。

### 接受了但画错

比报错更危险，因为没有任何提示：

| 编号 | 写法 | 现象 |
|---|---|---|
| 009 | `\mathbb{1}`、直接写 `𝟙` | 前者画成普通的 1；后者完全空白 |
| 062 | `\mathop{\mathrm{ess\,sup}}_{x}` | 下标在右侧，应在正下方；加 `\limits` 或改用 `\operatorname*` 时正确 |
| 069 | `\boldsymbol{\nabla}`、`\boldsymbol{\mathcal{A}}` | 没有加粗；`\mathbf{\nabla}` 会加粗 |
| 075 | `\textsc{…}` | 不是小型大写 |
| 096 | `\newcommand{\PP}[2][p]{…}` | 带默认值的可选参数没有被识别，画出 `#1` 之类的残片；KaTeX 对此报错 |
| 032 | `\tag` 用在环境外 | 编号紧贴公式，没有靠右；各编号环境里的编号也只是紧跟在公式后面 |

### 拒绝的 25 条

| 补法 | 编号与写法 |
|---|---|
| 预置宏即可，已看图确认 | 054 `\sfrac`、057 `\fint`（下标偏远，待微调）、060 `\sideset{}{'}`、093 `\DeclareMathOperator`（含 `*`）、095 `\DeclarePairedDelimiter`（含 `*`）、098 `\ensuremath`、099 `\mspace`、103 `\prescript`、109 `\dv` `\pdv` `\dd`、111 `\norm` `\abs` `\order`、112 `\ev` `\comm` `\grad`（∇ 未加粗，同 069） |
| 宏可能够用，未确认 | 061 四角都有的 `\sideset`；088 `\iddots`（用 `⋰` 代替时只画出两点） |
| 缺字形 | 007 `\mathbbm{1}`、008 `\mathds{1}`：字体里没有空心 1 |
| 要改引擎 | 025 `multline`、027 `flalign`、031 `\intertext`、041 `@{…}` 列格式、042 `\cline` 与 `\multicolumn`、104 `\tensor`、110 `\qty(…)` |
| 要文档级信息 | 022 `\label`、034 `\eqref` |
| 另一类功能 | 091 `tikzcd`；`CD` 环境可用 |

宏表用 `Parser.gullet.set_text_macro` 预置，不改 RaTeX。

## 建议

1. **宏层**：上面能用宏补的，做成一张内置宏表，每条配测试。用户自己的宏走仓库级宏文件（`2026-11-19-competitor-survey.md` 的建议，格式待批准）。
2. **空心 1**：概率论里到处都用，优先补。需要一个许可证合适的字形，或自己画一个轮廓。
3. **改引擎的部分**：先向 RaTeX 上游提交；合并之前钉住带补丁的版本。向上游提交前须所有者同意。
4. **不许静默画错**：缺字形时画出可见的占位并给错误标记，不能留白；引擎不支持的写法要报错，再按 D84 部分渲染。
5. **验收**：以 LaTeX 为参考，样例集随仓库保存并持续增加；每条标明“正确、部分渲染、暂不支持”，状态变差即失败。画错的每一条都要有回归用例。

## 上游现状（2026-12-21）

RaTeX 上游活跃，当天仍有合并；MIT 许可，已支持几项 KaTeX 没有的语法。在 `main`（`e907689a9`）上重跑样例集，接受与拒绝的结果和 0.1.16 相同，画错的六条图也逐字节相同。

- 容错解析已有 issue [#199](https://github.com/erweixin/RaTeX/issues/199) 和未合并的 PR [#200](https://github.com/erweixin/RaTeX/pull/200)：一遍解析，未知或写坏的部分标色，并返回带字节范围的诊断。它若合并，D84 的“能渲染多少就渲染多少”可以直接用它，不必自己反复解析。只读了说明与接口，没有运行。
- `\tag` 的位置已有 issue [#175](https://github.com/erweixin/RaTeX/issues/175)。
- `main` 新增 `layout_with_fallback_provider`，宿主可以自己提供缺失的字形，空心 1 或许能走这条路，未试。
- 其余几条没有查到重复，经所有者同意，当天已发布为 [#207](https://github.com/erweixin/RaTeX/issues/207)（`\newcommand` 可选参数）、[#208](https://github.com/erweixin/RaTeX/issues/208)（`\boldsymbol`）、[#209](https://github.com/erweixin/RaTeX/issues/209)（缺字形留白）、[#210](https://github.com/erweixin/RaTeX/issues/210)（功能请求）。原文在 [`upstream-drafts.md`](upstream-drafts.md)。

## 未决

- 样例集是否按所有者实际用到的命令扩充；
- 文档级公式编号与 `\label`、`\eqref`（竞品调研当时建议暂不做）；
- `tikzcd` 做不做；
- 仓库级宏文件的位置与格式；
- 改引擎走上游补丁还是自己维护分支。
