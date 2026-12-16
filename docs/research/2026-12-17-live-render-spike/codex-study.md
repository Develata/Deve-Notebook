# Deve-Notebook 实时渲染 Spike · Stage A 设计研究

**建议先做全量 comrak 解析、块级增量投影、可视区排版、全文高度索引。暂不自研增量 Markdown 解析器。分页视图现在就测。**

我认为最值得在 6a 之前验证的是三个问题，按风险排序如下。

1. **源码、临时组字文本、渲染几何之间能否建立可靠的双向映射。** 尤其是公式、隐藏标记、双向文字和跨页组字。
2. **cosmic-text 能否在同一套排版度量中容纳行内公式等替换对象。** 这决定了能否保留现有技术栈和简单的排版接口。
3. **全量解析之后的工作能否控制在一帧内。** 包括语义变化传播、排版、分页、光栅化和实际 `present`。

这三个问题都可以用一个独立的小型桌面程序回答。没有必要提前实现完整编辑器、协同引擎或 Markdown 命令系统。

下文用 **[核实]** 表示本次核对过的源码、文档或已有测量记录，**[建议]** 表示设计判断，**[待测]** 表示必须由 Stage B 或后续阶段验证的假设。

---

## 一、基线与已有证据

本次研究使用的版本如下。

| 项目 | 基线 |
|---|---|
| Deve-Notebook | `0a74f0089609bb848ba29a6e1720d66461cd1820` |
| StickyMD | `7264efc68b994d59d3f0671571b5f629ee2f21ec` |
| StickyMD 的 comrak | `1.2.0` |
| cosmic-text | `0.19.0` |
| RaTeX | `0.1.14` |
| winit / softbuffer / tiny-skia | `0.30.13` / `0.4.8` / `0.12.0` |

**[核实]** Deve 当前 HEAD 比指定基线多一个提交。项目材料均从指定提交读取。没有读取被排除的对照稿，没有构建或修改任何仓库，两边工作区均保持干净。

设计遵循 [ADR 0021](docs/adr/0021-live-render-editor-mode.md)、[ADR 0022](docs/adr/0022-projection-dialect-and-byte-fidelity.md)、[ADR 0026](docs/adr/0026-embeddable-editor-and-renderer.md)、[架构 §5、§9](docs/architecture.md) 和 [Phase 6 路线图](docs/roadmap.md#L125)。旧版 [Hybrid Decoration](docs/plan/10_rendering.md#L221) 用作行为起点。

### 1.1 全量解析到底有多贵

**[核实]** [竞品调研 §2.1](docs/research/2026-11-19-competitor-survey.md#L126) 的测量需要分开解读。

| 工作负载 | 构建与机器 | p50 | p95 |
|---|---|---:|---:|
| 混合 100,033 字符，纯解析 | comrak 0.59，M6 | 1.02 ms | — |
| 同上，解析加 owned 树 | 同上 | 2.12 ms | 2.49 ms |
| 稠密 100 KiB，纯解析 | 同上 | 1.38 ms | — |
| 同上，解析加 owned 树 | 同上 | 3.30 ms | 3.80 ms |
| StickyMD 100 KiB，解析加 owned 树 | comrak 0.54，M6 | 3.57 ms | 4.05 ms |
| 同一基准 | Windows 11 | 16.98 ms | 17.73 ms |

这里有三个重要限制。

- 4.8 倍来自旧版本的**解析加整树转换**，没有测出 Windows 纯解析的倍率。
- 1.02 ms 是中位数，语料也不同于 UI spike 的正式语料。
- 竞品基准的 `own()` 是诊断性分配，不包含真正的编辑器投影、映射和排版。

StickyMD 后来升级到了 comrak 1.2.0。[升级报告](../StickyMD/docs/report/2026-11-24-comrak-1.2-upgrade.md#L83) 记录了部分工作负载的改善，也记录了复杂输入对解析时间的显著影响。

因此，**现有证据足以支持把全量解析作为第一个候选方案，尚不足以证明每键同步全量解析满足门槛。**

### 1.2 StickyMD 留给实时渲染的实际预算

**[核实]** [桌面探针 Step 1 §4](docs/research/2026-12-17-desktop-probe/step1-stickymd-evidence.md#L138) 给出的 macOS VM 数据如下。每格保留 AB / BA 两种运行顺序。

| Source 模式，文末输入 | 持续输入 p99 | 空闲 3 秒后首键 p99 |
|---|---:|---:|
| 100 KiB | 9.452 / 10.839 ms | 24.913 / 26.099 ms |
| 1 MiB | 11.297 / 20.960 ms | 27.062 / 26.296 ms |

当前正式测量所用的 Mac 呈现路径是 IOSurface。StickyMD 的 [`render.rs`](../StickyMD/crates/stickymd-desktop/src/shell/render.rs#L221) 在宿主呈现与 softbuffer 之间分派，Mac 的 [`host.rs`](../StickyMD/apps/stickymd-mac/src/host.rs#L270) 选择前者。

此前的[绘制采样](../StickyMD/docs/report/2026-11-13-macos-memory-optimization.md#L384) 中，softbuffer 的 CoreAnimation 同步提交约占绘制样本的 66%–70%。

**[推断]** 除了 Markdown 和排版，窗口像素搬运及呈现后端可能直接决定结果。不能拿 16.7 ms 减去 1 ms 就认为还有 15.7 ms 可以排版，也不能把不同基准的 p99 直接相加。

---

## 二、推荐管线

### 2.1 总体结构

```text
宿主提供的文档版本、文本变化、作者信息、权限及回执
                         │
                         ▼
              Editor 的本地文本视图
              Rope + selection + composition
                         │
                 正文实际变化时
                         ▼
             comrak → 紧凑的块与行内索引
                         │
           源码范围 + 语义 + 当前 reveal 状态
                         ▼
                 BlockProjection
       文字 / 隐藏标记 / 公式 / 临时组字 / 伴随预览
                         │
                  可视区与预取区
                         ▼
              cosmic-text + RaTeX
              视觉行、字形、基线、命中位置
                         │
                 ┌───────┴────────┐
                 ▼                ▼
             全文高度索引       分页断点索引
                 └───────┬────────┘
                         ▼
             同一份不可变布局快照
      绘制 / 光标 / 选择 / IME / 作者栏 / diff
                         │
                         ▼
                tiny-skia → present
```

高度索引在第一次排版之前就存在，初始化使用估计值。排版产生的实际尺寸再反馈给它。

这个结构的核心是三种有不同生命周期的数据。

- **文档版本**决定内容和源码位置。
- **投影**决定哪些字符显示、隐藏或被替换。
- **布局快照**决定这些内容在当前视图中的几何。

光标移动可以改变投影。窗口缩放可以改变布局。两者都不生成正文编辑。

### 2.2 各阶段的数据、失效与成本

记 `N` 为 UTF-8 字节数，`B` 为排版块数，`K` 为行内投影片段数，`V` 为可见及预取块数。以下复杂度是建议实现的成本模型，实际时间由 Stage B 测量。

| 阶段 | 数据结构 | 编辑后的失效范围 | 每键主要成本 | 内存 |
|---|---|---|---|---|
| 文本视图 | `ropey::Rope`，带版本的编辑增量 | 编辑范围及相关树节点 | 局部编辑通常 `O(log N + Δ)` | 正文加树节点 |
| 解析输入 | 可复用连续 UTF-8 scratch | 对应字节增量 | 中部移动最坏 `O(N)` | 约一份 UTF-8 正文 |
| Markdown 解析 | 临时 comrak Arena | 正文改变时全篇 | `T_parse(N)` | 临时 AST 峰值 |
| 块与语义索引 | 顺序块表、相对位置、紧凑语义摘要 | 变化的块、上下文及依赖 | 首版允许全树遍历 | `O(B+K)` |
| 实时投影 | 每块的有序区段及对象 | 内容、活动范围或相关语义变化 | 处理受影响片段 | 以可见块为主 |
| 文本与数学排版 | 内容键缓存、视觉行、字形、命中表 | 失效且进入可视区的块 | 受影响字形数及公式成本 | 有界缓存 |
| 高度索引 | 块表 + Fenwick 树 | 高度改变的块 | 单块更新及定位 `O(log B)` | `O(B)` |
| 分页 | 断点、续排状态、页面区间 | 首个受影响块至状态重新吻合 | 局部，最坏传播到文末 | 断点及摘要 |
| 绘制呈现 | 显示列表、字形缓存、像素表面 | 可见变化 | 字形光栅、像素访问和呈现 | 与视口像素量有关 |

**[建议]** Stage B 先用 `Vec<BlockRecord>` 和 Fenwick 树。正文的插入、删除导致块数改变时，允许线性重建索引，单独计时。

等到数据证明块表的结构更新是瓶颈，再换成带汇总的 B+ 树。Zed 的 SumTree 是合适的长期参照，首个 spike 没有必要复制其完整实现。

### 2.3 文本与解析输入

**[核实]** Deve 冻结的位置单位是 Unicode 标量，宽度 `u32`。comrak 接收连续 `&str`，cosmic-text 的字形位置使用 UTF-8 字节。

建议使用 Ropey 1.6.1，并按 ADR 0022 启用 `cr_lines`、关闭 `unicode_lines`。需要检查 Cargo 最终的 feature 合并结果。

解析适配器可以持有一块可丢弃的连续输入缓存，初次打开时填充，此后按同一份 delta 更新。发现版本不连续则从文本快照重建。

正式语料为 166,526 字节，正中间编辑需要移动约 79.7 KB 后缀。这个成本值得直接测量，不能只凭复杂度否决。每帧重新 stringify 整篇文档应当避免。

解析时使用临时 Arena，遍历后仅留下紧凑的区段描述、样式、必要的语义值及范围。Arena 在该轮结束时释放，缓存不得借用存活期已经结束的 AST 节点。

### 2.4 块的定义与复用

一个块记录至少包含以下信息。

```rust
// 草案，仅用于说明数据职责
struct BlockRecord {
    source_len: TextLength,
    kind: BlockKind,
    context: ContextId,
    semantic_key: SemanticKey,
    projection: ProjectionRef,
    height: HeightEstimate,
}
```

- 普通段落、标题、独立公式、表格、代码块是排版单元。
- 列表和引用保留容器上下文，内部叶块可以独立排版。
- 长代码块按逻辑行建立二级索引。
- 表格保留列宽依赖和行级布局。
- 块内位置相对于块起点存储，避免文首插入一个字符时改写后续所有命中表。

复用至少要比较正文、容器语义、行内语义和影响度量的样式。哈希用于快速筛选，命中后仍要验证等价性。相同文字出现在两个位置时，几何可以共享，源码范围、作者和链接目标必须分别绑定。

### 2.5 为什么首版保留全量解析

Markdown 的非局部变化比看上去复杂。

| 编辑 | 可能影响 |
|---|---|
| 删除代码围栏结束符 | 后续一直到文末 |
| 增加一行 `=` | 前一段变为 Setext 标题 |
| 修改列表缩进或空行 | 整个列表的归属、松紧、编号 |
| 修改链接引用定义 | 文档其他位置的链接 |
| 修改脚注定义 | 其他引用和顺序 |
| 改变文档长度 | comrak 的全局解析额度 |

最后一项有非常具体的反例。

**[核实]** comrak 1.2.0 的[解析器](https://github.com/kivikakk/comrak/blob/d9cf1705672f5a34e959a8db7c388a998c5d1b6b/src/parser/mod.rs#L461-L466) 按全文长度设置引用展开额度。StickyMD 的[回归测试](../StickyMD/crates/stickymd-render/src/math_action.rs#L506) 构造了 120,000 字节、1,200 个引用的文档。删掉公式附近的两个字节后，第 1,200 个引用变成普通文本。

这足以否决“编辑块前后各多解析两块”的通用策略。

**[建议]** 第一版将完整解析作为语义判定依据。对比新旧结果后，只重新投影和排版真正变化的部分。

仅在以下条件出现时升级方案。

1. 正式 M2 在目标机器上失败，分段计时证明解析及其转换占据关键路径。
2. 验证过消除 owned 树、重复分配和无效重排之后，仍然失败。
3. 即使允许后台解析，正文与实时展示之间的滞后仍不可接受，或后台任务持续积压。

升级顺序建议为：

- 同步全量解析，局部投影。
- 有时间预算的解析，超时后交给单个后台任务，只保留最新版本。
- 经过差分验证的块级增量解析。

comrak 1.2.0 已有 [`try_parse_document`](https://github.com/kivikakk/comrak/blob/d9cf1705672f5a34e959a8db7c388a998c5d1b6b/src/parser/mod.rs#L60-L85)，每约 256 个解析步骤检查一次取消条件。它适合限制过期任务，不能保证精确的毫秒级抢占，也不能从取消位置继续解析。

后台结果必须携带文档及输入版本。等待期间，对无法确认正确的区域显示当前源码，禁止让旧公式、旧隐藏范围或旧命中表覆盖新文本。

---

## 三、源码与渲染位置映射

这是我建议 Stage B 优先完成的部分。

### 3.1 四个坐标空间

| 空间 | 单位 | 使用者 |
|---|---|---|
| 文档位置 | Unicode scalar，`u32` | 编辑、选区、宿主操作 |
| 源码切片 | UTF-8 byte | Rope、comrak、Rust 字符串 |
| 投影位置 | 投影文字字节及对象边界 | 排版与组字 |
| 视觉位置 | 视觉行、页面、逻辑坐标、方向 | 光标、鼠标、IME、绘制 |

平台桥接另外处理 UTF-16、设备像素以及窗口坐标。

每个位置类型都应该能够区分自己的单位，防止把 UTF-16 偏移直接传给 Rust 字符串或账本。

**[核实]** comrak 默认 `Sourcepos` 使用从 1 开始的 UTF-8 字节列，结束位置包含在范围内。见 [LineColumn 源码](https://github.com/kivikakk/comrak/blob/d9cf1705672f5a34e959a8db7c388a998c5d1b6b/src/nodes.rs#L1455-L1474)。

转换成编辑器内部半开区间时，需要检查行号、列号、范围和字符边界。合成单元格等零长度位置须单独处理。

### 3.2 映射必须细到什么程度

**建议采用三级精度。**

| 层级 | 粒度 | 用途 |
|---|---|---|
| 全文 | 块级 | 高度、定位、分页、作者栏的粗定位 |
| 已投影块 | 语法区段级 | Markdown 隐藏、替换、源码恢复 |
| 可见布局 | grapheme、glyph cluster、视觉行级 | 光标、选择、命中、组字、精确覆盖层 |

只有块级映射不够。全文每个字符都保留像素位置又太贵。

块投影应当显式记录四类关系。

```rust
enum ProjectionPiece {
    Text        { source: SourceRange, display: DisplayRange },
    Hidden      { source: SourceRange, at: DisplayOffset },
    Replacement { source: SourceRange, object: ObjectId },
    Transient   { target: SourceRange, composition: CompositionId },
}
```

实际还需要表达转义、实体解码等长度不同的文字转换，以及伴随预览这类零源码长度的派生对象。

以 `甲**乙**$x$` 为例，按 Unicode 标量编号。

| 源码范围 | 内容 | 非活动状态 |
|---|---|---|
| `[0,1)` | `甲` | 普通文字 |
| `[1,3)` | `**` | 隐藏 |
| `[3,4)` | `乙` | 粗体文字 |
| `[4,6)` | `**` | 隐藏 |
| `[6,9)` | `$x$` | 公式对象 |

在隐藏标记的位置，多个源码偏移对应同一个视觉位置。一个公式对象内部也有多个源码字符。

**不存在覆盖所有位置的严格一一映射。** 接口必须能够表达歧义。

建议的命中结果类似：

```rust
struct Hit {
    position: SourcePosition,
    affinity: Affinity,
    target: HitTarget,
}
```

其中 `affinity` 表达边界偏向，`target` 区分文字、隐藏边界、替换对象和临时组字。

### 3.3 交互规则

**[建议]**

- 普通文字按可编辑 grapheme 边界定位。
- 隐藏标记保留完整源码范围，进入其所属元素时 reveal。
- 公式在渲染状态下作为一个原子对象参与导航。点击后先恢复源码，再依据对象边界和点击位置选择合法的编辑位置。
- 不尝试通过公式图像的横坐标反推出任意 TeX 字符。
- 对跨块选择，保留源码的 anchor 和 active 两端，再向各视觉行投影。
- 所有与选择相交的替换对象恢复源码。复制使用对应的源码范围。
- 方向键、鼠标点击、程序化设置选区和 IME 都经过同一套映射。

对于按键删除公式，我建议首轮采用先 reveal、再编辑源码的保守行为，避免一个 Backspace 意外删除整段复杂公式。该交互仍需所有者确认。

**[核实]** cosmic-text 的 [`LayoutGlyph`](https://github.com/pop-os/cosmic-text/blob/c24886c2471e5606587c46090cd25dbbf209186b/src/layout.rs#L16-L62) 已提供 cluster 范围、字形坐标、宽度和 BiDi level。其 [`cursor_glyph`](https://github.com/pop-os/cosmic-text/blob/c24886c2471e5606587c46090cd25dbbf209186b/src/buffer.rs#L143-L181) 对一个 cluster 内多个 grapheme 的位置采用估算。

这意味着连字内部的定位精度必须单独验证。不能假定每个 Unicode 标量都有一个独立字形。

Unicode 边界参考 [UAX #29](https://www.unicode.org/reports/tr29/)，双向重排参考 [UAX #9](https://www.unicode.org/reports/tr9/)。

### 3.4 作者栏与 diff

作者信息由宿主按源码范围批量提供。布局层只负责把这些区间映射到可见视觉行。

同一行存在多个作者时，必须保留多个范围。一个公式也可能包含多位作者，不能把整个公式错误归给最后一次修改它的人。

diff 还需要额外的约束。

**[核实]** ADR 0022 §5 要求审阅、历史和 diff 显示所有变化的源码，包括被隐藏的注释、超出表头列数的单元格和折叠内容。

因此建议：

- 普通视图允许把隐藏标记的变化提示附着在边界。
- 审阅视图强制恢复变化范围的源码。
- 删除侧使用旧文档版本自己的映射。
- 颜色和背景覆盖直接复用布局，不触发重新整形。
- 会占用空间的删除块或注释组件进入高度及分页计算。

### 3.5 Reveal / hide 与滚动稳定

沿用旧版 Hybrid Decoration 的关键约束。

- 活动行及相关块显示源码。
- 标题 reveal 后保持原层级字号和行高。
- 引用和代码块继续保留块级视觉样式。
- 仅折叠的主光标可以产生一个块公式、Mermaid 或表格的伴随预览。
- 主选区非空时不产生伴随预览。
- 伴随预览挂在结束标记所在行之后，不进入正文、复制和编辑操作。

**滚动锚定建议采用源码位置加屏幕位置。**

布局改变前保存：

```text
anchor = (文档版本, 源码位置, affinity, 屏幕内纵坐标)
```

布局改变后计算：

```text
new_scroll_y = new_document_y(mapped_anchor) - old_screen_y
```

再作滚动范围裁剪。

锚点优先级建议如下。

1. 正在进行组字时的内部光标。
2. 点击或键盘导航明确指定的目标。
3. 编辑中的主光标。
4. 普通阅读或后台高度修正时，首个稳定可见文字位置。

用户主动滚动时以滚动意图为准，避免自动定位算法不断把用户拉回原来的光标。

锚点被删除时按编辑映射及偏向选择邻近幸存位置。无法映射时回退到邻近块，并记录该事件。

**Stage B 建议的几何验收目标**是锚点仍存在、没有主动滚动且未触及滚动上下限时，同一位置的屏幕漂移不超过 1 个物理像素。

---

## 四、组字设计

### 4.1 临时文本参与正常排版

**[核实]** StickyMD 的 [`EditorSession`](../StickyMD/crates/stickymd-app/src/interaction/session.rs#L89) 保存组字过程及初始替换目标。[`preedit_buffer`](../StickyMD/crates/stickymd-render/src/source/geometry.rs#L157) 则创建一个 `Wrap::None` 的独立浮层，通过水平移动使内部光标可见。

这对单行便签场景有价值，但它没有验证跨行、跨页正文重排。

**[建议]** Deve 使用虚拟拼接的临时文字视图。

```text
正文                 prefix | 旧选区 | suffix

组字时的排版输入      prefix | preedit | suffix

取消后的正文          prefix | 旧选区 | suffix

提交后的正文          prefix | commit  | suffix
```

排版器在受影响块内消费三段输入。必要时合并替换范围首尾两侧的文字参与断行。

preedit 期间：

- 正文版本、撤销栈、历史和持久化内容都保持不变。
- 替换目标对应的源码区域保持 reveal。
- 当前 preedit 及内选区参与正常整形、换行和分页。
- 输入中的 `$`、反引号等字符暂时不触发 Markdown 语义解析。
- 伴随预览保持上一次可确定的结果或明确等待更新，不解释未提交内容。
- 候选窗锚点取自本帧实际布局中的组字光标。

提交时产生一次逻辑编辑和一次撤销。底层允许使用多个已冻结格式的 Op。

### 4.2 编辑器需要怎样的 composition 协议

建议在 Stage B 用下面的能力集合试验，不冻结类型。

| 能力 | 必须表达的信息 |
|---|---|
| 开始 | 窗口、输入目标、文档、编辑基线、替换范围 |
| 更新 | preedit、内部选区、可选光标、事务身份 |
| 替换 | 明确范围及新文字 |
| 周边删除 | 删除范围，可以没有随后的插入 |
| 设置选区 | 正文选择与组字内部选择 |
| 提交 | 目标、提交文字、事务结束 |
| 取消 | 丢弃临时内容及恢复选区 |
| 查询 | 周边文字、选择、marked range、当前几何 |

**有一个必须验证的时序。**

```text
Preedit("nihao")
Preedit("")
选区发生变化
Commit("你好")
```

[winit 0.30.13 的事件定义](https://github.com/rust-windowing/winit/blob/e9809ef54b18499bb4f2cac945719ecc2a61061b/src/event.rs#L782-L802) 明确说明提交前会发送空 preedit。

因此，空 preedit 可以清除临时显示，但不能无条件销毁本次事务的原始替换目标。真正的取消、清空显示和随后的提交需要在桥接层或编辑器状态机中区分。

此外：

- winit 的 preedit 位置是 UTF-8 字节。
- [Apple 的 `setMarkedText`](https://developer.apple.com/documentation/appkit/nstextinputclient/setmarkedtext%28_%3Aselectedrange%3Areplacementrange%3A%29) 有独立的替换范围及内部选择。
- [Android InputConnection](https://developer.android.com/reference/android/view/inputmethod/InputConnection) 允许设置 composing region、改变选择、删除周边文字等操作。
- StickyMD 所用版本的 [winit macOS 实现](https://github.com/rust-windowing/winit/blob/e9809ef54b18499bb4f2cac945719ecc2a61061b/src/platform_impl/macos/view.rs#L269-L277) 明确忽略了 `replacementRange`。

6a 不应把协议固定为 `Preedit(String) + Commit(String)`。

### 4.3 跨页组字

一个跨页选区或组字区间仍然只有一次逻辑替换。

页面只是同一布局在视觉上的分片。组字可以有多个绘制矩形，候选窗使用内部活动端所在的矩形。

每次以下变化都需要重新计算候选窗位置：

- preedit 或内部光标改变；
- reveal / hide；
- 行重排或断页；
- 滚动、平移、缩放和列数改变；
- DPI 或窗口位置改变。

必须分别验证应用计算的矩形、桥接层送出的矩形以及操作系统实际显示的候选窗。只有前两项正确仍不足以通过 M1。

### 4.4 协同编辑边界

按 D65，组字与真实远端修改的冲突策略留给 6a 的组字协议研究。

本次 spike 只要求接口能够携带原始目标、基线和事务身份，并能拒绝迟到、重复或属于其他文档的回调。

断线行为继续遵守 ADR 0024。断线时已经开始的组字可以完成或取消，提交仍然绑定原文档和原基线，无法持久化的提交保留为可恢复的未发送内容。

---

## 五、排版引擎与内存

### 5.1 推荐保留 cosmic-text

我建议比较下面三个实现。

| 方案 | 优点 | 主要问题 | 判断 |
|---|---|---|---|
| 全文一个 `Buffer` | 实现简单，StickyMD Source 已有实践 | 混合高度、对象、全局索引、多页映射困难 | 只作 Source 对照 |
| 可见块各持有 `Buffer` | 最容易建立正确的实验基线 | 每块可能同时保留整形和排版数据 | Stage B 首版 |
| 可见块按内容缓存紧凑布局结果 | 可跨帧复用，内存更易控制 | 需要自行管理对象和命中几何 | 推荐长期候选 |

三者都可以使用 cosmic-text 负责文字整形。

**[核实]** StickyMD 已有相当接近第三种方案的基础。

- [`source/projection.rs`](../StickyMD/crates/stickymd-render/src/source/projection.rs#L155) 根据增量重建受影响的逻辑行。
- [`preview/pipeline.rs`](../StickyMD/crates/stickymd-render/src/preview/pipeline.rs#L151) 将整篇内容转为 owned 树、RenderTree 和完整布局。
- [`preview/text_layout.rs`](../StickyMD/crates/stickymd-render/src/preview/text_layout.rs#L107) 按文字、样式、宽度、字号、行高、对齐与换行方式缓存整形几何，并独立绑定位置和动作。
- [`preview/text_layout/shape.rs`](../StickyMD/crates/stickymd-render/src/preview/text_layout/shape.rs) 保存不可变 Buffer 和视觉行定位信息。

StickyMD 的 Preview 缓存查询表只存在于一轮全文布局期间。Deve 需要将复用延伸到连续的编辑帧。

### 5.2 缓存键

建议将几何缓存键定义为：

```text
LayoutKey =
    可见文字及样式区段
    + 字体集合版本、语言、方向、字号、行高
    + 可用逻辑宽度、缩进、tab、换行和对齐规则
    + 替换对象的尺寸与基线
    + 影响布局的 reveal 状态
    + 布局算法版本
```

正文版本、作者、绝对源码位置、纯背景颜色及与度量无关的交互状态不进入几何键。

缓存结果包含视觉行、绘制字形、基线、cluster 边界和对象矩形。当前块的源码映射单独绑定。

可见块固定驻留，附近块使用受字节预算约束的 LRU。预取距离根据滚动方向、速度和实际排版时间调整，可以先用上下各一个视口作为实验初值。

### 5.3 行内公式是首个可行性关口

cosmic-text 的普通 `Buffer` API 没有直接提供成熟的通用行内框排版契约。

**[建议，待测]** 首先验证其公开的低层接口是否足够。

1. 在临时投影文字中放置带独立 metadata 的 `U+FFFC` 对象位置。
2. 在同一个段落里完成 BiDi 分析和文字整形。
3. 找到对应的对象 cluster，以实际公式宽度、上升量、下降量替换该对象的度量。
4. 使用同一份整形结果完成换行。
5. 绘制时跳过占位字形，在实际对象矩形绘制 RaTeX。

[cosmic-text `ShapeGlyph` 和 `ShapeLine`](https://github.com/pop-os/cosmic-text/blob/c24886c2471e5606587c46090cd25dbbf209186b/src/shape.rs#L630-L683) 暴露了相应的 advance、ascent、descent、metadata 和布局接口。Unicode [UAX #14](https://unicode.org/reports/tr14/) 也定义了对象替换字符的断行语义。[Flutter 的 `addPlaceholder`](https://api.flutter.dev/flutter/dart-ui/ParagraphBuilder/addPlaceholder.html) 是类似接口的一手参照。

然而，我没有运行验证。必须检查占位字符是否始终产生可识别的 cluster、字体回退、标记相邻对象、BiDi、换行点、基线和极宽公式。

如果这个方案失败，再尝试由 `deve-render` 持有统一的行内排版流程，使用 cosmic-text 提供的 shaped runs 和独立对象度量完成组合。必须避免文字与公式各自断行后再做视觉拼接，否则光标和命中会失去统一依据。

### 5.4 每个可见块的内存

有一个值得专门测的细节。

**[核实]** cosmic-text 的 [`BufferLine`](https://github.com/pop-os/cosmic-text/blob/c24886c2471e5606587c46090cd25dbbf209186b/src/buffer_line.rs#L14-L25) 同时保存文本、属性、整形缓存和排版缓存。`ShapeLine::build()` 还会[按输入范围的字节数预留 span 容量](https://github.com/pop-os/cosmic-text/blob/c24886c2471e5606587c46090cd25dbbf209186b/src/shape.rs#L1360-L1372)。

以下是 64 位机器上的**设计估算**，不属于实测。

假设一个块包含 128 个字形、256 字节文字、4 条视觉行。

| 项目 | 估算 |
|---|---:|
| 布局字形，按每个约 80 B | 10 KiB |
| 命中与光标边界，按每个约 24 B | 3 KiB |
| 行和投影片段等 | 约 1 KiB |
| 紧凑布局合计 | 约 14 KiB |
| 额外保留 ShapeGlyph，按每个约 96 B | 约 12 KiB |
| 若保留 257 个 ShapeSpan 容量，按每个约 56 B | 约 14 KiB |

完整 Buffer 的实际开销还要计算每个 word 的分配、字体属性、容量余量等。

正式语料最长一行为 2,093 个字符、3,387 字节。仅按上面的 span 容量模型，该行就可能额外预留约 185 KiB。

**[建议]** Stage B 输出实际 `size_of`、各层 `Vec::capacity`、每块保留字节、全部可见块总量和进程峰值。比较保留 Buffer 与整形完成后只保留紧凑布局两种方案。

同时单独计入窗口表面。一个 2048×1536 的 RGBA 表面就需要 12 MiB。多份整窗像素副本可能比整个可见区文字几何更贵。

---

## 六、数学渲染

### 6.1 直接移植的部分

按照 D21、D22 和 [StickyMD 共享评估](docs/research/2026-11-19-stickymd-sharing.md)，建议逐项移植：

- [`math/engine.rs`](../StickyMD/crates/stickymd-render/src/math/engine.rs) 的 RaTeX 适配；
- [`math/cache.rs`](../StickyMD/crates/stickymd-render/src/math/cache.rs) 的按字节 LRU；
- [`math/painter.rs`](../StickyMD/crates/stickymd-render/src/math/painter.rs) 与 `path_painter.rs` 的 tiny-skia 绘制；
- 对应的正确性、淘汰和失败恢复测试。

保留原提交、来源路径及许可证信息。Stage B 固定版本，独立演化，不引入跨仓库 path 依赖。

### 6.2 公式缓存键与失效

**[核实]** StickyMD 现有布局键为公式源码与 Inline/Display 类型。光栅键附加字号和前景色。布局缓存限制 512 项、8 MiB，光栅缓存 8 MiB，轮廓缓存 4 MiB。

建议扩展为下面的结构。

| 层 | 缓存键 | 失效情况 |
|---|---|---|
| 语义与 DisplayList | TeX 内容、显示类型、宏环境版本、编号输入、引擎及布局选项 | 源码、宏、编号上下文、引擎改变 |
| 逻辑几何 | DisplayList、逻辑字号、可用宽度、缩放约束 | 字号或排版宽度改变 |
| 光栅 | 几何、实际像素倍率、前景色、字体资源版本 | DPI、视觉缩放或主题改变 |

宏环境先作为内存输入进行实验。宏文件位置、格式和全局作用域尚未获批，不能顺带写入仓库格式契约。

编号尤其需要谨慎。

[RaTeX 0.1.14 源码](https://github.com/erweixin/RaTeX/blob/08cae05377938391117913ca4f278e6a3ffb6a8a/crates/ratex-parser/src/environments.rs#L330-L365) 对自动编号环境按行推进 `equation_counter`。一条多行公式可以消耗多个编号。

因此不能简单采用“前面公式的数量”计算当前编号。

建议记录每个公式的编号输入、输出及相关上下文。编辑后向后传播，直到状态重新吻合。未启用编号的公式不承担无关失效。

分页时必须使用逻辑尺寸。StickyMD 当前 [`raster_metrics`](../StickyMD/crates/stickymd-render/src/math/painter.rs#L120) 的像素尺寸会向上取整，直接用于分页可能让视觉缩放改变断页结果。

### 6.3 方言适配不能照搬

Stage B 应当使用独立的 Deve 方言配置。

- 支持 `$…$`、`$$…$$`、数学代码形式、`\(...\)`、`\[...\]`。
- 对 `math` 围栏按首个 info word 精确识别。
- 补足 Unicode 空白及数字边界规则。
- 正确处理 LF、CR、CRLF、BOM 和 NUL。
- 未能可靠映射的内容显示源码。

尤其要**关闭 `math_dollars_block`**。

comrak 1.2.0 的[选项文档及示例](https://github.com/kivikakk/comrak/blob/d9cf1705672f5a34e959a8db7c388a998c5d1b6b/src/parser/options.rs#L350-L375) 明确说明该选项会把含独立 `=` 行的内容整体读取成公式。这违反 ADR 0022 §4 已经确定的 Setext 优先规则。

另一个细节是脚注。可以试用 [`leave_footnote_definitions`](https://github.com/kivikakk/comrak/blob/d9cf1705672f5a34e959a8db7c388a998c5d1b6b/src/parser/options.rs#L1002-L1045)，让定义保留在原始位置，另外验证重复定义和缺失定义的产品语义。

### 6.4 公式密集区域

**[核实]** M6 上历史单公式 parse、layout、PNG 的 p50 约为 0.15 ms。这个数字不能直接用作新公式的帧预算。

更有参考价值的是 StickyMD 的[公式资源实验](../StickyMD/docs/report/2026-10-22-preview-resource-implementation.md#L50)。在 300% 显示比例、2,000 个互异长公式的负载中，将布局与位图解耦后，首次只生成两张可见位图，8 MiB 缓存即可完成后续跳转，不再出现底部公式错误。

**[建议]**

- 页面和块布局只保留公式尺寸、基线及缓存引用键。
- 按滚动方向预热邻近公式。
- 相同缓存键的任务合并。
- 限制后台任务数量，优先处理可见公式。
- 缓存拒绝接纳时允许临时绘制，避免把缓存容量不足显示成数学语法错误。
- 公式失败时局部显示源码和错误标识，其他块继续工作。

需要同时记录首次响应和公式正确显示的时间。如果一帧只画了空白占位框，不能据此宣称完整的公式滚动测量通过。

---

## 七、分页视图现在就应进入 Spike

**建议 Stage B 实现最小的真实分页路径。**

只测连续滚动会遗漏三个直接影响接口设计的问题：视觉行能否作为断页单元、组字如何跨越页面、局部高度变化如何传播到后续页面。

### 7.1 可直接复用的部分

以下结构连续视图和分页视图共用：

- Markdown 块索引；
- 投影区段与替换对象；
- 字形、视觉行和基线；
- 公式逻辑尺寸；
- 源码与几何映射；
- 编辑失效范围；
- 滚动锚点。

分页额外需要一份断点索引。

```text
PageStart {
    block,
    continuation,       // 视觉行或表格行
    incoming_state,
    layout_environment,
}
```

断页时遵循 D60。

- 段落和代码在视觉行之间断开。
- 表格在行之间断开，可重复表头。
- 独立公式、图片和 Mermaid 整体移至下一页，超过整页时缩小。
- 每一步必须消费至少一部分内容，或者明确进入能消费内容的降级分支。

单独测试超高表格行、比页面还高的文字行、重复表头占满页面等反例。超高表格行的产品呈现策略仍需确定。

### 7.2 增量重排

从第一个失效块的有效前置断点开始，向后恢复分页。

只有下一段输入位置、容器及续排状态、可用空间、布局环境和后续内容等价时，才能复用原断点后缀。不能仅凭页码或页面顶部位置相同就停止。

远离视口的页面后台补齐。跳页到尚未确定的区域时，从已验证的前置断点继续求精，显示待定位状态，避免把估计页码当成精确结果。

分页和页面排列应当拆开。

```text
固定纸张逻辑宽高 → 断行 → 断页 → 页面几何
                                   │
                     列数 / 平移 / 缩放
                                   ▼
                               屏幕位置
```

改变列数、平移或视觉缩放，断点序列必须完全一致。可以重新光栅化，不能重新断页。

Stage B 不需要实现 PDF 导出，但应保留对冻结文本版本重新布局的能力。

---

## 八、可借鉴的一手实现

以下公开源码均独立核对。Typora 与 Obsidian 仅核对公开行为文档，没有推断其内部实现。

| 来源 | 已核实 | 对 Deve 的建议 |
|---|---|---|
| CodeMirror 6 [Viewport](https://codemirror.net/docs/guide/) | 只绘制可见部分和边距，屏外保留估计高度 | 全局摘要与局部精确布局分离 |
| CM6 [HeightMap](https://github.com/codemirror/view/blob/fbff59ba004d80d8c914f64c42586387b08706ac/src/heightmap.ts#L146-L201) | 节点汇总跨度和高度，支持估计、实测及局部替换 | 高度索引必须考虑 widget |
| CM6 [Decoration 与 atomicRanges](https://github.com/codemirror/view/blob/fbff59ba004d80d8c914f64c42586387b08706ac/src/editorview.ts#L1055-L1095) | 改变垂直布局的 decoration 需要先于视口计算，原子导航独立定义 | 分离对象的绘制、几何和导航语义 |
| CM6 [滚动锚定](https://github.com/codemirror/view/blob/fbff59ba004d80d8c914f64c42586387b08706ac/src/editorview.ts#L425-L498) | 保存锚点与旧高度，再根据新高度修正滚动 | 使用映射后的源码锚点 |
| Zed [DisplayMap](https://github.com/zed-industries/zed/blob/7de85334f17d1260bd7b1ab88657028a2973f9d9/crates/editor/src/display_map.rs#L1-L56) | Inlay、Fold、Tab、Wrap、Block 多层变换，各层有自己的坐标和失效范围 | 采用类型明确的转换层，控制层数 |
| Zed [SumTree](https://github.com/zed-industries/gpui/blob/ae352876787d0f3ec39592b7ba8fc6186eb4700e/crates/sum_tree/src/sum_tree.rs#L33-L116) | 可组合摘要与不同查询维度 | 后续统一跨度、高度、页数等索引 |
| GPUI [LineLayoutCache](https://github.com/zed-industries/gpui/blob/ae352876787d0f3ec39592b7ba8fc6186eb4700e/crates/gpui/src/text_system/line_layout.rs#L1016-L1223) | 当前帧和上一帧缓存，键包含文字、字体、字号、宽度等 | 跨帧复用几何，独立绑定源码位置 |
| Lezer [Markdown 增量复用](https://github.com/lezer-parser/markdown/blob/30fe1b12a53f58ebab66e156a7847484addf610b/src/markdown.ts#L1817-L1905) | 上下文哈希、块边界、不能作为最后复用块的特殊类型 | 真正需要增量解析时采用其失效思路 |
| [CommonMark 0.31.2](https://spec.commonmark.org/0.31.2/) | 块结构优先，行内解析还依赖全文引用定义 | 分离块失效和语义依赖失效 |
| [Obsidian Live Preview](https://obsidian.md/help/edit-and-read) | 默认实时预览，光标进入格式化内容后显示语法 | 支持 D20 的交互方向 |
| Typora [Quick Start](https://support.typora.io/Quick-Start/) 与 [数学编辑](https://support.typora.io/Math/) | 行内样式即时呈现，公式有明确的编辑与退出行为 | 验证公式进入、退出和 companion preview 的体验 |

我会特别借鉴 CM6 对高度与导航的分离，以及 Zed 对不同坐标空间的处理。两者解决的是互补的问题。

---

## 九、Stage B 最小实现

### 9.1 位置与边界

依 D63 使用独立 worktree，实验放在：

```text
experiments/live-render-spike/
├── Cargo.toml          # 独立 [workspace]
├── Cargo.lock
├── SPEC.md
├── src/
│   ├── main.rs
│   ├── host.rs
│   ├── text.rs
│   ├── projection.rs
│   ├── mapping.rs
│   ├── layout.rs
│   ├── height.rs
│   ├── pagination.rs
│   ├── composition.rs
│   ├── math/
│   ├── shell.rs
│   └── measurement.rs
├── tests/
└── results/
```

这些是职责划分建议。单个实验 crate 足够，不必提前创建生产 crate 或稳定公共 API。

复用 `../ui-spike/corpus/` 的正式输入，不复制原始语料。独立锁文件及构建目录，保持主 workspace 的依赖图不变。

### 9.2 必须实现

| 编号 | 最小能力 | 回答的问题 |
|---|---|---|
| B1 | 内存文本宿主、增量编辑、选区、拒写分支 | 宿主中立边界是否成立 |
| B2 | comrak 解析、块索引及局部投影 | 每键全量解析能否接受 |
| B3 | 标题、强调、链接、列表、代码、表格、数学 | Hybrid Decoration 及复杂度量能否共存 |
| B4 | 可视区排版、高度索引、滚动锚定 | 是否避免全文排版及滚动跳动 |
| B5 | 实际 RaTeX 行内和块公式、伴随预览 | 替换对象、缓存及基线是否可靠 |
| B6 | 真实拼音、临时文本排版、跨页替换 | composition 接口是否足够 |
| B7 | 固定纸张断页和多列排列 | 断页与编辑几何是否兼容 |
| B8 | 最小作者区间和 diff 样例 | 映射能否支撑审阅 |
| B9 | 实际桌面窗口、输入和 `present` 记录 | M1、M2、内存证据 |

表格需要真实的行和单元格几何。图片与 Mermaid 可以先使用已知宽高的测试对象，明确标为几何夹具，不能登记为实际渲染通过。

内存宿主至少提供两种实现，其中一个拒绝指定写入。不得依赖 `deve-core`、`deve-ledger` 和 `redb`。

### 9.3 暂不实现

- 真实 CRDT、网络、同步、持久化及正式撤销引擎。
- 文件树、工具栏、搜索、完整桌面产品壳。
- 完整 Markdown 编辑命令及 `$` 一键转换。
- Mermaid 引擎、远程资源加载。
- 完整分屏模式、PDF 导出。
- Android、iPad、浏览器正式桥接和 FFI。
- 自研增量 Markdown parser。

这些内容留在各自已确定的阶段。Stage B 需要提供相应的布局、输入和宿主边界证据。

### 9.4 StickyMD 复用方式

| 内容 | Stage B 做法 |
|---|---|
| RaTeX engine、painter、ByteLru | 带出处逐项移植并扩展测试 |
| 输入延迟记录器及配帧算法 | 移植纯测量逻辑，补充滚轮、组字和版本号 |
| preedit 与候选窗测试 | 改写为正文内重排和跨页测试 |
| SourceProjection | 参考编辑增量处理和光标实现 |
| Preview text layout | 参考几何共享、来源独立和可见区域裁剪 |
| Mac 呈现器 | 先用正式栈 softbuffer，准备 IOSurface 受控对照 |
| 整个 `stickymd-app`、文档模型和 Preview worker | 不移植 |

应保持所有候选的排版输入、字体和绘制工作相同。若软缓冲呈现明显占据关键路径，再单独比较 IOSurface。不能通过更换呈现后端掩盖解析或排版问题。

---

## 十、测量计划

### 10.1 固定语料

**[本次独立核实]** `experiments/ui-spike/corpus/doc-100k.md`

| 属性 | 值 |
|---|---:|
| Unicode 标量 | 100,000 |
| UTF-8 字节 | 166,526 |
| 中文字符 | 29,723 |
| 逻辑行，含末尾空行 | 2,513 |
| 最长行 | 第 1,968 行，2,093 字符 |
| 原有 ASCII `x` | 175 |
| 非 BMP 字符 | 0 |
| 输入位置 | 标量偏移 50,000，字节偏移 86,809 |
| 输入点 | 第 1,677 行，“步”和“骤”之间 |

原始 SHA-256：

```text
50e63b389af726c83eb67506d52212d60bd6a1709e6c8af07d236b6099f2b4c7
```

在该位置连续插入 120 个 `x` 后，预期完整正文 SHA-256：

```text
1854dda9d18ec7e105d71ef4e0f400d2858b55670d8dd87946ca21b5acfabac7
```

后者已在内存中计算。StickyMD 的旧驱动通过检查尾部新增字符验证结果，这里必须改成完整内容比较。

### 10.2 补充语料

正式语料的尾部六个公式适合验证正确性，公式密度不足以对缓存施压。建议增加以下确定性派生样本。

**公式压力样本**使用原始文档的标量区间 `[44962,54946)`，替换成下面模板的 192 次重复，每次恰好 52 个标量。

```text
$x_{NNN}$ 和 $y_{NNN}$\n\n$$\n\frac{1}{1+x_{NNN}^2}\n$$\n\n
```

其中 `\n` 表示换行，`\frac` 保留 TeX 反斜杠。

| 样本 | `NNN` | 标量数 | SHA-256 |
|---|---|---:|---|
| Dense-repeat | 全为 `000` | 100,000 | `4ed2a9700b7d68bd1f45490d5aa47eec7c8e8f7e04913839a8680391c5597069` |
| Dense-unique | `000` 至 `191` | 100,000 | `d2cc511c562350f09cdefca8787f03ccfd709505b84a0eff6352f7fa0854756e` |

两份摘要已在内存中计算，未写入仓库。各包含 576 个新增公式位置。后一份可以对 512 项布局缓存施加压力。

还需要小型正确性夹具：

- emoji、ZWJ、组合音标、连字、RTL 与中英文混排；
- LF、CR、CRLF、LFCR、BOM、NUL、U+2028、U+2029、NEL；
- 超长逻辑行、巨型段落和未闭合围栏；
- Markdown 引用定义、跨行链接、转义表格；
- 跨页选区、超高对象及空页反例；
- comrak 引用展开额度反例。

正式语料和压力样本分开报告。

### 10.3 硬门矩阵

按照 D20、D60、D65，先覆盖以下八个单元格。

| 视图 | 文中持续打字 | 持续滚动 |
|---|---:|---:|
| 连续 Source | ≤16.7 ms | ≤16.7 ms |
| 连续 Live | ≤16.7 ms | ≤16.7 ms |
| 分页 Source | ≤16.7 ms | ≤16.7 ms |
| 分页 Live | ≤16.7 ms | ≤16.7 ms |

每格独立计算 p99。任何一格超标都保留失败，不能用其他视图的样本稀释。

真实拼音组字作为独立正确性门，连续与分页视图均应验证，重点覆盖 Live。

### 10.4 场景

| 场景 | 驱动 | 校验 |
|---|---|---|
| T1 文中打字 | 正中间插入 `x`，至少 120 键，40 ms 间隔 | 完整文本、光标、无丢键 |
| T2 结构编辑 | 插入或删除标题、围栏、列表及公式标记 | 语义与全量参考一致 |
| C1 光标移动 | 普通文字、强调、链接、行内公式间往返 | 命中、方向、reveal 状态 |
| C2 块切换 | 反复进入退出块公式、表格、标题 | 高度、锚定、companion 数量 |
| I1 真实拼音 | 实际输入 `nihao`、`zhongguo` 等，选择候选 | preedit 可见、提交一次、撤销一次 |
| I2 取消与替换 | Esc、失焦、正反向选区、emoji 邻接 | 正文无意外变化 |
| I3 组字中滚动 | 保持 preedit，滚动或缩放 | 实际候选窗跟随 |
| I4 跨页组字 | 在页尾输入、替换跨页选区 | 一个逻辑事务，几何连续 |
| S1 普通滚动 | 至少 120 个有效滚轮步骤 | 方向、距离和实际页面变化 |
| S2 公式滚动 | 首次进入、回滚、再次进入两份稠密样本 | 冷热缓存、错误、完成时间 |
| P1 分页传播 | 页首增删一行、表格换行、公式变化 | 与完整重排结果一致 |
| P2 页面排列 | 改列数、缩放和平移 | 断点不变 |
| D1 作者与差异 | 跨隐藏标记、公式、删除侧和多作者范围 | 来源和可见范围正确 |
| F1 空闲后首键 | 空闲 3 秒，重复输入 | 单独报告，不作硬门 |

C1、C2、I1–I4 也要测量 p99。它们对编辑体验很重要，目前没有获得额外的独立数值硬门授权。

### 10.5 M2 计时口径

沿用 [UI spike SPEC](experiments/ui-spike/SPEC.md#L22) 以及 StickyMD 的 [`input_latency.rs`](../StickyMD/apps/stickymd-mac/src/platform/macos/input_latency.rs) 和 [`latency/model.rs`](../StickyMD/tools/stickymd-smoke/src/mac_gui/latency/model.rs#L106)。

```text
t_os       系统输入事件时间
t_receive  主线程观察到事件
t_apply    编辑或滚动意图应用完成
t_layout   本次布局完成
t_draw     对应帧开始绘制
t_present  成功 present 返回
```

分别报告：

- M2 应用收到事件到 `present`。
- StickyMD 可比的系统事件到 `present` 总耗时。
- 事件排队、编辑、解析、投影、整形、分页、绘制、呈现分段时间。

系统时间戳缺失时明确标记，保留可测的应用内口径。两个口径分别给出结果，不能混合计算。

Mac 使用 CGEvent 和真实系统输入源。滚轮需要增加原生 wheel 事件记录。测量热路径使用单调时钟和预分配记录区，结束后统一写出日志。

#### 配帧必须增加版本检查

StickyMD 的算法把事件与主线程观察到它之后开始绘制的第一帧配对。

Deve 需要再记录：

```text
event_seq
document_revision
projection_revision
composition_revision
scroll_revision
frame_seq
present_outcome
```

这样才能检查该帧是否真的包含该事件产生的视觉变化。

- 已经开始绘制的旧帧不能匹配新事件。
- `Deferred` 不计成功呈现，耗时持续到重试成功。
- 多事件合并到一帧时，每个事件都保留自己的起点。
- 记录未匹配、丢弃、重复、乱序和画面尚未完成的事件。
- 不能通过丢掉慢事件或使用过期预览获得更好的分位数。

同时报告“首个反馈帧”和“正确内容完整帧”。公式仍在等待或内容仍然陈旧时，不能只拿前一个数字判断体验。

`present` 返回是本项目约定的终点，不包括合成器完成及物理屏幕真正亮起的时间。

### 10.6 样本数量与统计

建议采用两级测量。

| 阶段 | 样本 |
|---|---|
| 开发验证 | 每项至少 120 个事件，只重跑受改动影响的场景 |
| Stage B 正式结果 | 每个 M2 单元格至少 3 轮，每轮至少 120 个事件，重要候选累计约 1,000 个有效事件 |

每轮恢复相同初始文本、选择和滚动位置。候选之间交替运行 AB / BA，保留各轮及各顺序的结果。

使用 nearest-rank：

\[
p_{99}=x_{(\lceil 0.99n\rceil)}.
\]

报告 p50、p95、p99、最大值、超过 16.7 ms 的事件比例、样本量和失败数。

120 个事件的 p99 是排序后的第 119 个，容易受少量样本影响。正式结论应保留逐轮分布。只有 30 个空闲首键样本时，p99 等于最大值，也要明确注明。

### 10.7 初始性能预算

下面是**诊断预算建议，未经测量**。用于决定先优化哪个环节。

| 环节 | 参考预算 |
|---|---:|
| 事件处理与等待 | 2.0 ms |
| 正文更新及连续解析输入 | 0.3 ms |
| comrak 与紧凑索引转换 | 2.5 ms |
| 投影及映射 | 0.7 ms |
| 文字排版 | 1.8 ms |
| 高度与分页更新 | 0.5 ms |
| 公式处理 | 1.0 ms |
| 光栅化与呈现 | 6.0 ms |
| 余量 | 1.9 ms |

这些数值只用于定位问题。最终判定使用真实端到端分布，不将各环节独立 p99 相加。

如果单纯的 Source 滚动已经接近门槛，应先调查窗口表面和呈现路径。若 Source 有明显余量而 Live 超标，再通过消融实验定位解析、文字排版或数学。

### 10.8 内存和资源

沿用 M3，在 macOS 使用 `footprint -p <pid>` 和 `vmmap --summary`。

至少记录：

1. 空文档稳定后；
2. 100k 文档加载后；
3. 持续输入结束；
4. 首次滚入公式密集区；
5. 往返滚动及缓存淘汰后；
6. 分页、缩放和恢复原视图后。

另计实际分配峰值、缓存驻留字节、命中率、淘汰次数、活跃排版块数、后台队列长度、CPU 时间与窗口表面尺寸。

缓存预算可暂用 8 MiB 文字几何、8 MiB 数学布局、8 MiB 数学光栅作为试验起点，再根据实际数据调整。它们不是产品内存门槛。服务器的 768 MB 目标也不能直接解释成客户端内存预算。

---

## 十一、Stage B 验收

### 11.1 自动化正确性

建议加入以下可判定条件及负样本。

| 验收项 | 通过条件 |
|---|---|
| 文本忠实性 | 任意纯显示、选择、滚动和取消组字操作均保持原始字节 |
| 极端位置 | 无非法 UTF-8 边界，无错误 UTF-16 换算，无 CRLF 内部 caret |
| 双向映射 | 合法可见光标位置往返一致，歧义位置符合定义的 affinity 规则 |
| 区段覆盖 | 所有源码范围都有归属，包括隐藏、失败及溢出内容 |
| 增量更新 | 随机编辑后的投影与从头重建参考结果相同 |
| 可视区 | 光标移动、滚动和 preedit 更新的 Markdown 解析次数为零 |
| 几何缓存 | 同内容不同来源不能串用链接、作者或选择范围 |
| 高度索引 | 更新和随机定位与朴素前缀和参考一致 |
| 滚动锚定 | 满足前述漂移条件，明确记录边界裁剪 |
| 组字 | 提交一次、取消零正文变化、拒写后的文字可恢复 |
| 数学 | 六个正式公式正确显示，失败时恢复源码 |
| 缓存 | 预算、淘汰及临时超大对象路径正确，无持续无限增长 |
| 分页 | 增量结果与独立完整断页参考一致，无空页死循环 |
| 页面排列 | 改列数、缩放及平移不改变断点 |
| 过期结果 | 旧版本解析、公式和布局任务不能覆盖当前版本 |
| 宿主边界 | 两个内存宿主重放通过，拒写可见，依赖树无引擎与账本 |

参考实现应足够简单，优先用全量、线性、无缓存的算法。差分测试必须覆盖源码范围、布局对象与断点，单纯比较最终截图无法证明映射正确。

还应准备故意错误的实现或记录，例如遗漏隐藏区段、让预览复用旧链接、错误接受过期结果、遗漏输入事件，验证验收程序确实能拒绝它们。

### 11.2 实际运行

Stage B 的成功标准建议分成两类。

**技术候选成立：**

- 上述正确性检查通过；
- Mac 实际桌面 M1 通过；
- 正式语料八个 M2 单元格分别满足门槛；
- 有足够证据确定全量解析及布局缓存方案；
- 复杂输入有可恢复的失败路径。

**研究结论成立：**

即使某个候选超标，也要给出足以重现的负载、实际分位数、关键路径、失败原因以及下一种候选方案。这样 spike 仍可完成研究任务，但相应性能门保持失败。

正式证据应绑定源码 SHA、独立锁文件、工具链、构建参数、二进制 SHA-256、操作系统、CPU、显示器和刷新率、窗口物理尺寸、DPI、字体及输入法版本、语料摘要。

按 D64 区分 `RAN PASS`、`REUSED PASS`、`NOT TESTED`、`BLOCKED`、`SKIPPED`，保留失败及复跑。真实候选窗无法自动判定时需要所有者人工回执。

Mac 先行。Windows、Linux Wayland、XWayland 等实际图形环境就绪后复测。Mac 的通过不能推导其他平台的通过。

---

## 十二、对 Phase 6a 接口的影响

### 12.1 Spike 应当回答的问题

| 接口问题 | 期望从实验中得到的答案 |
|---|---|
| 文本输入 | Rope 快照和有序增量是否足够，连续解析输入成本多大 |
| 版本 | 哪些结果必须绑定文档版本，哪些几何可跨版本复用 |
| 映射 | 是否需要显式区段关系、affinity、对象命中和多矩形结果 |
| 组字 | 临时替换目标、内部选区和布局查询最少需要哪些数据 |
| 排版 | cosmic-text 原生接口能否支持对象及统一度量 |
| 渲染 | 显示列表需要携带哪些字形、对象、基线与裁剪信息 |
| 虚拟化 | 高度估计和可见区缓存能否满足成本要求 |
| 分页 | 行级断点和续排状态如何表达，什么条件允许停止重排 |
| 宿主 | 最小的批量读取、编辑、拒绝、归属信息接口是否可行 |

接口方向可以先写成以下草案。

```rust
// 示意，未冻结 API、crate 方向或绑定形式
trait LayoutSnapshot {
    fn hit_test(&self, point: ViewPoint) -> Option<Hit>;

    fn caret_rect(&self, position: CaretPosition)
        -> Option<ViewRect>;

    fn range_rects(&self, range: SourceRange)
        -> Vec<RangeFragment>;

    fn composition_rects(&self)
        -> Option<CompositionGeometry>;

    fn visible_fragments(&self)
        -> &[VisibleFragment];
}
```

正式接口可能使用借用切片、调用方提供的输出缓冲或批量查询，避免频繁分配。屏外没有精确布局时，接口应明确返回未排版状态，不能伪造像素位置。

### 12.2 Spike 无法回答的问题

- 正常在线协作期间，远端编辑进入或删除组字目标时的产品策略。
- Android、iPad、浏览器及各桌面平台所需的完整组字调用集合。
- 真机原生整形数据经 FFI 交回统一布局流程的成本。
- UniFFI 与 C ABI 的最终选择。
- 真实 host、权限、签名、持久化和撤销的端到端延迟。
- 全部 CommonMark、产品方言及 Markdown 命令的正式符合性。
- PDF 导出、平台无障碍及正式壳操作的验收。

依 D59，Stage B 的实验结果不能登记为正式 6a 库通过、平台壳通过或 Deve 全链通过。三种证据仍然独立。

---

## 十三、主要风险与所有者决策

### 风险排序

| 优先级 | 风险 | 最早验证方式 |
|---|---|---|
| P0 | 行内对象与 cosmic-text 无法共享正确的换行、基线和 BiDi | 先做含公式的混排小段 |
| P0 | 映射在隐藏、转义、替换和组字时丢失源码身份 | 区段与命中差分测试 |
| P0 | 组字候选窗在跨页及滚动后失去跟随 | Mac 真实拼音与原生几何记录 |
| P1 | Windows 纯解析或语义转换消耗过多预算 | 同版本、同语料、同 profile 实测 |
| P1 | 分页局部编辑导致长距离重排 | 页首插入和断点传播计数 |
| P1 | 呈现后端消耗大部分帧预算 | Source 对照和后端消融 |
| P1 | 公式密集区出现冷缓存停顿 | Dense-repeat 与 Dense-unique |
| P2 | 整形缓存和字形容量持续增长 | 重复滚动、缩放、淘汰及分配统计 |

### 建议由所有者决定的事项

| 决策 | 我的建议 |
|---|---|
| 分页是否提前进入 Stage B | **进入**，实现最小真实断页与编辑 |
| 点击已渲染公式的编辑语义 | 先 reveal，按边界及命中进入源码，暂不做 TeX 内部视觉定位 |
| Backspace 跨公式的行为 | 优先恢复源码，避免意外整体删除 |
| 解析或公式来不及完成时的显示 | 允许短暂显示当前源码，完整展示延迟单列，禁止陈旧结果覆盖新正文 |
| 宏与连续编号 | 支持缓存上下文实验，正式作用域与持久化约定留待后续决定 |
| 超高表格行 | 先验证保证前进的缩放方案，产品可读性策略待试用 |
| 若 cosmic-text 对象方案失败 | 先评估统一的行内排版适配层，再决定是否需要更换底层组件 |

固定纸型、默认列数、缩放步长继续按 D60 留到实际试用后决定。空闲首键继续遵守 D65，不增加硬门。

---

## 最终建议

Stage B 按以下顺序实施，能最快发现会迫使 6a 改变接口的问题。

1. **单段混排。** 验证文字、公式、换行、BiDi、光标和 preedit 使用同一度量。
2. **完整映射。** 验证隐藏、恢复、跨块选区和作者、diff 覆盖。
3. **100k 连续视图。** 引入全量解析、块缓存、高度索引和实际呈现测量。
4. **最小分页。** 验证跨页组字和增量断页。
5. **真实输入及压力测量。** 完成 Mac M1、八格 M2、公式冷热缓存、内存与诊断对照。
6. **依据失败原因决定优化。** 只有实测需要时才引入后台或增量 Markdown 解析。

我对当前方案的判断是，**全量 comrak 解析很有希望在本机保留，真正需要尽早证明的是统一的混合排版、可靠的源码映射和跨页组字。** 这三项一旦成立，后续性能优化大多可以封装在解析器、布局缓存和呈现适配器内部，不必反复修改编辑器的公共接口。

以上为 Stage A 只读设计结论。所有新增预算、缓存容量、压测规模和交互取舍均为提议。未运行新基准，未验证新的真实拼音或分页实现，尚无任何新增验收通过结论。