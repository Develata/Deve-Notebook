# 实时渲染实验 B

目标是为 6a 接口提供可反驳的证据。约束取自 D20–22、D59–60、D64–66 和 ADR 0021、0022、0026。这里的纸型、宏、宿主和版本结构都只用于实验。macOS arm64 是本轮可执行目标。所有命令在本目录运行，默认模式只建隐藏窗口，不启用 IME、系统事件监视或注入。

## 运行和复核

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo tree --locked -e features -i ropey
cargo tree --locked --prefix none
python3 run.py diagnostic
python3 run.py math
python3 report.py results/review-live --math-only
python3 report.py results/review-matrix
shasum -a 256 -c results/review-live/harness.sha256
python3 report.py results/stage-b
cargo run --release --locked --features alloc-probe -- alloc
```

- 读取 `../ui-spike/corpus/doc-100k.md`。独立工作区和锁文件，不依赖主项目。两个 Host 使用同一组输入。标量位置经过 Rope 转换为 UTF-8 切片，检查 UTF-16、UTF-8 和扩展字素边界，正文编辑与派生展示分离。字节偏移只在同一个文档版本内有效。
- `diagnostic` 用 release 构建。时间基准为 Darwin uptime 纳秒。每轮恢复文档与滚动位置，顺序为正、反、正。T1 在标量 50,000 插入 x，核对全文哈希、Rope 和光标。S1 每步 36 逻辑点，检查可见行的位移和正文。每项 120 次，目标间隔 40 ms。处理已经超时则立即发下一次。F1 单独空闲 3 秒后发一键，共五次。压力样本由 §10.2 生成并验证 SHA-256，S2 为每程 120 步，每步 220 逻辑点。补充场景无节拍。连续和分页共用渲染路径。列数、视觉缩放、平移只变换页面位置，固定内容区 680 × 900，页间距和边距合计 64。
- `src/measure.rs` 使用与窗口相同的编辑和绘制函数。每个事件同步提交，记录实际 softbuffer 返回时间。失败的提交不计成功，最多重试至四次尝试。事件必须与接收后开始绘制、携带相应或更新版本的成功帧配对。超时块暂显当前源码，补画必须匹配 pending 的修订向量。零预算夹具强制走两帧路径。一个进程只对一个编辑器的序列配帧。未采物理扫描输出或合成器完成时间。
- `E` 字段依次为场景、序号、OS 时间（0 表示缺失）、接收、应用、正文/投影/组字/滚动版本、滚动位置。`F` 为场景、帧号、事件号、排版结束、绘制开始、提交开始、提交返回、上述四版本、提交成功、内容完整、解析与提取、索引比对、投影、整形、数学、高度、分页、构建块数、重排块数。`Q` 为场景、事件数、帧数、未配对、倒序。日志在场景结束后写出。
- `report.py` 独立验证序号、数量、时序、版本、方向与覆盖，并以故意错误的记录自测。每轮各自按 nearest rank 计算。layout 包括从 apply 到 layout 完成的全部工作，draw 包含 buffer 获取及写像素，present 单列。math 包括含公式的投影和绘制中的数学部分，与 draw 有重叠。各段的 p99 不能相加。首帧与完整帧分别报告。真实输入的 queue 和 os_total 单独计算。
- `footprint -p`、`vmmap --summary` 的相关行、CPU 时间、几何容量、缓存计数和表面尺寸在 stress 日志里。另用 alloc-probe 测 GlobalAlloc 请求的存活及峰值字节，这个版本只用于内存。比较 70 行同文同宽的普通 Buffer 和释放 ShapeLine 后的行几何，两者不包含 Markdown 与公式缓存。WindowServer、系统字体库和分配器开销不能由 Rust 计数推出。

## 评审后的复核规则

- **整形与映射**。普通行、伴随预览、表格单元格统一经过 Inline::shape。只在传给 ShapeLine 的副本里将 LF、CR、U+001C–001E、NEL 和 U+2029 替换为等 UTF-8 宽度的空白，避免不同方向的多个 BiDi 段触发断言。Cell 使用替换前的投影文本分割扩展字素，源码字节不变。legal、select、UTF-16 转换和 preedit 内部选区拒绝字素内部位置，任一端点非法即保留旧选区。初始化及插入、删除造成的拼接点向后归到下一个合法边界，撤销保留实际替换范围。Affinity 仍用于合法位置的方向和隐藏区歧义。
- **字体失败**。用 cosmic-text 已导出的 skrifa 逐 face 检查可读性、非零 units_per_em、有限 ascent/descent。整形后再检查 advance、偏移与垂直度量。失败时先试源码，源码仍失败则给该行保留高度、错误计数、红框和两端命中位置。单元测试注入一次源码整形失败并验像素和后续行。数学光栅失败只切换该块的显示状态，保留语义 token。
- **D66**。正文替换记录旧 UTF-8 范围和新终点。comrak 在接收后预算内可协作取消，取消后只用当前源码拼接受影响块，后缀平移，补画再全文解析。若解析返回时已经超时，只将比对中变化的块置为源码。其余块保留原有测量和身份。公式独立检查每块实际测量耗时之和与单次光栅绘制耗时，各自超过预算才回退该块。耗时统计 math 仍含投影，触发条件不含普通整形。补画不再触发新回退。无任何异步任务，无法用本实验检验迟到结果绑定版本。
- **视口**。输入按原首个可见非派生文本行的逻辑行首映射到源码，按替换变换字节位置。滚动先应用意图，公式回退前保存当前位置。用同一源码锚点和行顶 y 校正反馈帧及补画帧，首个高公式局部被裁时给源码首行留高。无可用文本、锚点被删除或触及文档边界时不保证原位。点击、选区定位与组字仍可显式定位光标。测试用独立读出的首行字节和 y 比较 100k 滚动、打字和两帧回退。跨块选区和 review 命中块依 ADR 0021 的 reveal 策略展开，渲染态覆盖关系单测与端到端选择分开。
- **负例**。同一参考检查必须能拒绝错误的行底闭区间、复用后缀未平移、打开时归一化 CRLF、滚动引发空写重解析、提交后重送字符、坏公式替换成正常对象。链接用例只查前插多字节字符后后缀的位置和地址。没有按显示内容共享的几何缓存。
- **补充 Live 测量**。math 模式在 100,000 标量互异公式样本中从标量 50,000 开始。T1 在第 096 号块公式分母内连续插入 x，同时绘制伴随预览。S1 从同一位置滚动。连续、分页各两格，三轮正反正，120 次 × 40 ms。START 是首次绘制后计数，CHECK 是累计计数。相减得到事件增量。drawn 按光栅命中或新增光栅逐事件计数，要求 120。逐格验证正文、Rope 和光标。S1/S2 以视口中部同一块源码起点和行号的屏幕位移为准，TRAVEL 记录步数、最小和最大位移，容差 0.01 点。CHECK 的 min/max 是文档滚动坐标差，含视口前的估高修正。
- **条件和指纹**。每组采样 1 分钟负载，约每两秒一次，连续 120 秒低于 4 才列低负载。超限立即转诊断，保留 conditions.txt、load.csv 和失败日志。各次新建目录，identity.txt 绑定未提交源码、工具链、固定语料和 release 二进制，harness.sha256 另含测试、驱动、分析脚本和许可证。旧组按其原始记录解释，不用新源码指纹覆盖。idle 的身份为事后重建。results/.gitignore 仅放行本次的四份进程内日志，包含步长检查失败的首轮。

## 安静时段的真实输入

**本次不运行以下两条命令。** 先保存其他应用中的工作，留出独占输入时段。注入仅面向脚本新建且处于前台的实验进程，窗口失焦即中止。试验需要系统事件发送权限。不可把权限、焦点、计数或输入源失败列为通过。

1. M2 使用 ABC、关闭大写和修饰键、窗口完整可见，记录刷新率、输入源、字体版本、电源模式及其他负载。执行 `python3 run.py native`。每格前每两秒读取 1 分钟负载，连续 120 秒小于 4 才开始，超限保留记录并退出。默认三轮共 24 个进程。Swift 使用物理 x 键和 −36 的 pixel 滚轮 CGEvent。winit 0.30.13 在 macOS 将精确 scrollingDelta 乘窗口缩放，native.rs 再转回逻辑点。逐步要求收到 +36 点且参照行上移 36 点，偏差超过 0.01 点记为 bad_scroll。CGEvent 到 AppKit 的实际转换须现场验证。AppKit 本地监视器只读 keyDown 和 scrollWheel 的原生时间。检查每轮 120 个有效事件，未配对、重复、倒序、漏键、错误滚动均应为零。分别查看各格 first、complete、queue、os_total，硬门为每格应用接收到 present 的持续输入 p99 ≤16.7 ms，不能合并不同格或用空闲首键替代。异常轮保留整个目录。
2. M1 手动切换系统简体拼音，执行 `python3 run.py manual`。按顺序关闭窗口进入下一项，依次为连续、分页、预选跨页范围。只输入试验文本，日志会包含 preedit 与提交字符串。输入 nihao、zhongguo 并选词，观察临时文本、下划线和候选窗。Esc 和失焦分别取消。组字中滚动、F3 切换分页、F4 双列缩放并观察跟随。F2 撤销。Mac 可能需要 Fn。跨页样本在两个页面间反选 a 至 b，验证提交恰替换一次，撤销一次恢复。核对 IME 日志中 Enabled、Preedit、空更新、Commit、Disabled、候选窗矩形和正文版本。人工记录实际候选窗与插入点相对位置、是否重复上字、取消及撤销后的原文。保留 OS 和输入法版本、录屏或截图及所有者回执。winit 没有提供完整 replacementRange 证据，需结合原生探针。

## 依赖理由

| 直接依赖 | 作用 |
|---|---|
| ropey | 快照、标量索引及有序替换，只启用 cr_lines |
| comrak | 全文语义依据，禁用 math_dollars_block |
| cosmic-text | 统一文字、对象、BiDi 和字形栅格度量 |
| unicode-segmentation | 按扩展字素生成合法停靠点 |
| tiny-skia | RaTeX 路径及轮廓光栅化 |
| ab_glyph | 读取公式字体轮廓 |
| ratex-parser | 解析 TeX 和内存宏、编号输入 |
| ratex-layout | 生成公式布局和 DisplayList |
| ratex-types | 共享绘制项和路径类型 |
| ratex-font | 数学字体标识 |
| ratex-font-loader | 内嵌对应版本的公式字体 |
| ratex-unicode-font | CJK 和 emoji 字体索引 |
| thiserror | 保留数学适配层的结构化错误 |
| winit | macOS 窗口、键鼠、IME 和候选窗定位 |
| softbuffer | 真实窗口表面与 present |
| sha2 | 固定语料和完整编辑结果指纹 |
| libc | Darwin 单调时钟、CPU、malloc 统计 |
| objc2 | 读取本应用 AppKit 事件时间戳 |
| block2 | 维持本地 NSEvent 监视回调 |

数学移植来源固定为 StickyMD `7264efc68b994d59d3f0671571b5f629ee2f21ec`，见各文件头、`LICENSE-StickyMD` 与 `src/math/LICENSE`。DisplayList 绘制器改编自 RaTeX 0.1.14，MIT 声明从同一提交的 `assets/licenses/RaTeX-MIT.txt` 引入，见 `LICENSE-RaTeX`。其余部分参考 SourceProjection 增量、Preview 的几何与来源分离，以及 latency/model 的配帧逻辑。无跨仓库 path 依赖。
