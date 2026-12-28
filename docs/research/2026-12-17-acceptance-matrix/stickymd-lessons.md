# 从 StickyMD 验收体系借鉴什么

> 历史记录。现行范围与状态见 [acceptance/README.md](../../acceptance/README.md)。

- 日期：2026-12-17。状态：**所有者已签全部三项（"A–F 和 sha2 都签"，"先汇总再补缺"），记为 D64。**
- 所有者原话："我们需要重视自动验收矩阵（可以参考我的 stickymd里面的工作，这对于软件工程来说是一个功能上极好的兜底）"
- 读过的 StickyMD 材料（`main@7264efc`，只读）：
  - `docs/plan/11_testing_and_release.md` 的"验收矩阵"和"Qualification Module Registry 与 last-success ledger"两节；
  - `docs/plan/01_terminology.md` 的 Acceptance Ladder；
  - `docs/reference/qualification-execution-model.md`；
  - `docs/report/phase-verification-harness-architecture.md`、`phase-14-module-success-ledger.md`；
  - `docs/acceptance-cases/phase-16.md`；
  - `tools/stickymd-smoke/`：约 10.9 万行 Rust。

## 结论

D61 已经比 StickyMD 严格一处：StickyMD 的状态列在 Markdown 里手写，D61 的通过与否由运行结果导出。

建议补进 D61 的有六件，A–F；第七件 G 留到 Phase 6。不搬 StickyMD 的规模。

## 建议采纳

**A. 验收阶梯，每行一个 `mode` 字段。**
- 每一行用第一个可行的方式验证，顺序是：
  1. 程序断言；
  2. agent 自己操作，按可观察状态判定（辅助功能树、日志、文件、进程）；
  3. agent 判定程序截下的图；
  4. 程序截图，由所有者判定；
  5. 程序录屏，由所有者判定；
  6. 所有者亲手操作。
- "可行"指这个检查能拒绝事先准备好的坏样本，也就是有负对照。做不到就留在较低一级，不硬转。
- 字段取 `automated`、`agent`、`review`、`manual` 四个值，对应上面六级。
- 落在人工级别（4–6 级，即 `review`、`manual`）的行，要写明为什么不能往上移。
- 改一行的 mode 须经所有者批准。
- `agent` 行由两名互相独立的 agent 依同一次运行的证据各自判定，意见不一致的升级给所有者。
- 用处：Phase 6 的输入法和视觉行、Phase 8 的真机行，有了一条往自动化方向推进的明确规则。

**B. 固定的状态词，全部由运行导出。**
- 只有五个状态词：`RAN PASS`、`REUSED PASS`（见 C）、`NOT TESTED`、`BLOCKED`、`SKIPPED`（必须写原因，不算通过）。
- 没有含糊的 `PASS`。
- 人工行只凭所有者明确给出的收据通过；自动化跑出的事实不能把人工行提升为通过。

**C. 输入指纹加"最近一次成功"记录。** 这把 D63 的测试节奏变成机器规则。
- **一行的输入：**
  - 由 `cargo metadata` 自动算出：测试所属包及其传递依赖的 workspace crate 目录、`Cargo.lock`、`rust-toolchain.toml`；
  - 另加：feature 与 profile、这一行本身的定义、xtask 自身的源码；
  - 测试读取的仓库内其他文件（例如 `docs/research/` 下的向量文件）在行里显式声明。`lint` 扫描 `include_bytes!`、`include_str!`，以及经 `CARGO_MANIFEST_DIR` 跳出包目录的路径，发现漏报就报错。
- **指纹：** 对排序后的路径和文件字节算 SHA-256，不看修改时间，不看 `git diff`。
- **记录：**
  - 存在 `<git common dir>/deve/acceptance-ledger/`，同一克隆的所有工作树共用；
  - 只记成功；失败或中止从不覆盖已有的成功记录。
- **复用：**
  - 指纹相同时报 `REUSED PASS`，并写明来源 SHA；指纹变了才真跑。
  - 输出区分 `RAN PASS` 和 `REUSED PASS`，后者不能冒充"在当前提交上跑过"。
- **阶段出口（P8）不复用：** 按 D63，全部在同一个 SHA 上重跑一次。
- **不照搬：** StickyMD 的指纹靠手写的按文件分域规则，那是它最复杂的部分。Deve 用 Cargo 自己的依赖图来算，不另写规则。

**D. 失败的传播范围。**
- 环境不可用、身份不符、证据损坏，是全局阻断：整次运行判失败。
- 普通的一行失败，只影响这一行，其他行照跑。

**E. 收据绑定的内容。** 每份收据写明：
- 源码 SHA、工具链、操作系统；
- 涉及成品时，再加二进制的 SHA-256。

**F. 分片并集检查。** CI 拆成多片并行时，各片的并集必须等于应跑的完整集合，防止漏跑。

## 留到 Phase 6

**G. 驱动真实应用的自动化。**
- 由 Rust 驱动器注入真实输入，客观判定真实输入法的组字、提交、取消和撤销。
- 截图以 SHA-256 存档，交给 agent 判定。
- 共享的桌面资源（窗口、焦点、鼠标、剪贴板、资源采样）一律串行使用。
- 对应 StickyMD 的 G3–G5，在 6b 的工作项里写。

## 不采纳

- 10.9 万行规模的 smoke CLI，以及逐 Phase 的 PowerShell 入口。Deve 只有一个 xtask。
- 手写在 Markdown 里的状态列。
- 按文件手写的分域规则。
- ADR 0016 记录过旧系统治理层的代价（约 6,500 条"必须出现某段文字"的规则）。Deve 只借原理，不借规模。

## 顺带的发现：桌面输入探针可以缩小

路线图写的是"在 StickyMD 上实测真实拼音组字……（它的输入法与延迟都还没测过）"，这是 11-19 的情况，已经过时：
- StickyMD 在 Windows 上已经用真实键盘、自动化地测了微软拼音和微信输入法的客观功能（G4-06，`docs/plan/11_testing_and_release.md`）；
- macOS 上测了系统简体拼音和微信输入法（Phase 16，`docs/plan/07_editor_and_ime.md`）。

所以桌面探针的第一步应该是把 StickyMD 已有的证据对照路线图的问题汇总一遍，只补空缺。可能的空缺是：Linux（Wayland、X11）的组字，以及 10 万字文档的事件到上屏 p99。这两项都还没核实。

## 请所有者签

1. 把 A–F 并入 D61 的矩阵设计：第 1 批加 `mode` 字段和状态词，第 2 批做指纹与成功记录，第 3 批做分片并集检查。
2. xtask 新增 `sha2` 一个开发依赖，用来算指纹。产品里已经在用它。
3. 桌面输入探针改为"先汇总 StickyMD 已有证据，再补空缺"。
