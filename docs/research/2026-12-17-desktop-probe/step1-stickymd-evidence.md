# 桌面输入探针 Step 1 — StickyMD 证据对照报告

> Codex（`gpt-6.3-astra`，max，只读）2026-12-17 的报告，原样收录；提示词见 `step1-prompt.md`。文中链接相对仓库根目录；`S/`、`E/` 指本机 StickyMD 仓库 `7264efc` 及其未入库的 `dist/evidence/`。Claude 已对照原始 JSON 复核第 4.1 节的 8 组 p99，并核对了 macOS 当前候选 I01/I02 为 `NOT_TESTED`、发布时 `WAIVED` 两处。

**结论：D64 的判断成立。可以直接继承 Windows 真实拼音的功能验证经验和 macOS 的历史人工验收结论。Step 2 应集中在 Linux、候选窗动态定位、统一口径的 10 万字延迟，以及协同编辑特有的组字语义。**

这次还有一个重要发现。**StickyMD 已经测过事件到 `present` 返回的 p99**，只是报告正文主要展示 p50，完整分位数留在本机原始 JSON 中。复算结果显示，macOS 虚拟机上持续打字的表现值得期待，但空闲后首键的长尾明显超过 16.7 ms。

现有证据还不足以冻结 Deve 的 composition 接口，也不足以判定 Phase 6 性能门通过。

## 一、基线与判定口径

已核对两个仓库的 HEAD，均与交接指定版本一致。工作区检查前后均干净。

| 仓库 | 基线 |
|---|---|
| Deve-Notebook | `7a7bca57ce27a9316795302ff9f27b5a2e5ea6d9` |
| StickyMD | `7264efc68b994d59d3f0671571b5f629ee2f21ec` |

下文路径使用以下缩写。

- `D/` 指 Deve-Notebook 根目录。
- `S/` 指 StickyMD 根目录。
- `R/` 指 `S/docs/report/`，`A/` 指 `S/docs/acceptance-cases/`。
- `E/` 指 `S/dist/evidence/`，属于本机保留、未纳入 Git 的原始证据。
- `Q/` 指 `S/tools/stickymd-smoke/src/qualification/`。

本次只读检查了文档、代码、Git 历史、既有验收账本及测量记录，没有修改仓库、构建、运行测试或启动应用。

### Deve 实际要求

| 要求 | 来源 |
|---|---|
| 桌面真实拼音、候选窗、10 万字延迟，Windows 和 Linux 各留实测记录 | [roadmap.md:118–120](docs/roadmap.md#L118) |
| 每个支持平台真实拼音通过，实时渲染和源码模式分别测打字、滚动 p99 ≤ 16.7 ms | [roadmap.md:128–132](docs/roadmap.md#L128)、[ADR 0020:19–23](docs/adr/0020-self-drawn-native-clients.md#L19) |
| 实时渲染还需验证光标、选区、组字区间与源码位置之间的映射 | [ADR 0021:17–21](docs/adr/0021-live-render-editor-mode.md#L17) |
| 分页视图同样有 10 万字性能门，跨页组字仍为一个文本范围 | [ADR 0021:22–27](docs/adr/0021-live-render-editor-mode.md#L22) |
| 平台无关的组字区间、提交、取消、设置选区、组字期间远端修改 | [architecture.md:135–143](docs/architecture.md#L135) |
| 先汇总已有证据，再补缺。真实应用的完整验收驱动器留到 6b | [决策日志 D64:44–54](docs/research/2026-11-18-decision-log.md#L44) |

D16、D20–D22 已确定自绘技术栈、实时渲染优先、数学优先和独立维护的边界。因此，StickyMD 的结果可以支持技术选择和测试设计，不能直接晋升为 Deve 的产品验收结果。

---

## 二、路线图问题 → StickyMD 证据 → 缺口

### 2.1 真实输入法与候选窗

| 路线图问题 | StickyMD 已有证据、时间、方式及结果 | 剩余缺口 |
|---|---|---|
| **Windows 微软拼音** | 2026-11-08，`b7b5980` Release，Windows 11、2560×1440、100% DPI。真实窗口、按键注入，G4-06 两种输入法合计 **72 项通过**。`R/2026-11-08-phase-15-desktop-regression.md:3–26` | 缺完整逐事件序列、实时渲染模式与协同编辑。 |
| **Windows 微信输入法 WeType** | 同一轮 G4-06 覆盖 WeType。后续 `9c19544`、`35d3c25` 的 Release 本地预检也记录 72 项通过。`S/docs/tasks/phase-15-shared-core-migration.md:442–461,477–486`、`A/phase-15.md:130` | 有过不同于微软拼音的 Esc 事件顺序，需要保留为回归样本。 |
| **Windows 正式候选证据** | 2026-11-18，v0.2.0 `fc97e83`，Windows 11 25H2 26200.9974 x64。10 个资格化模块均为 `RAN_PASS`，没有复用，包含 G4。`R/2026-11-17-v0.2.0-candidate-preparation.md:54–71` | Windows 原始收据另存于 Windows 机器，本机仅能核实发布报告。没有找到 `7264efc` 的 Windows G4 正式收据。 |
| **Windows 候选窗位置** | 2026-11-08，`b7b5980`，USER 明确确认组字时候选窗贴近光标。2026-11-18，`fc97e83` 的 P12-M01/M02 记录 `MANUAL_PASS`。`R/2026-11-08-phase-15-desktop-regression.md:45–53`、`R/2026-11-17-v0.2.0-candidate-preparation.md:63–71` | 没有候选窗与 caret 的逐帧距离数据。混合 DPI、跨屏、组字不变时滚动后的跟随仍未证实。 |
| **macOS 系统简体拼音** | P16-I01。2026-11-11 `10127b2`、11-13 `74b3d74`、11-15 登记为 `b2b9aea`，均有 USER 桌面人工通过记录。`R/2026-11-10-macos-vm-acceptance.md:163–167,440–450,681–695` | 收据按整行确认，缺逐操作日志。11-15 被测包身份由当时唯一的方案 B 包推断。 |
| **macOS 微信输入法** | P16-I02，与系统拼音同三轮人工验收，覆盖 plan 07 所列 13 项。`A/phase-16.md:62–63`、`E/mac-gui-ledger/records.jsonl:135–136,258–259` | 缺独立的 Search 真实输入法记录、候选窗截图及原生回调轨迹。 |
| **macOS 当前候选** | 2026-12-15，`7264efc` 的 VM 运行明确记录 I01/I02 `NOT_TESTED`。12-16 发布就绪记录将 I01、I02、V03、V04 标为 `WAIVED`。`E/mac-vm-2026-12-15-R3/gui.log:28–29`、`E/macos-ready-v0.3.0-R-7264efc.json:42–44,57–58` | **当前构建没有这两种输入法的真实 PASS。** 旧结果仍有技术参考价值。 |
| **macOS 候选窗位置** | 三轮历史人工确认所涵盖的第 3、9 项分别要求贴近 caret 和高 DPI 位置正确。`S/docs/plan/07_editor_and_ime.md:319–335`、`A/phase-16.md:62–63` | 无逐项距离、屏幕截图或可复核的跨 DPI 记录。 |
| **Linux Wayland** | 2026-11-09 Debian 调研明确说明没有在 Debian 桌面运行。已研究 text-input-v3 与 Mutter 的候选窗路径。`R/2026-11-09-debian-platform-decision.md:9–13,19–29,93–110` | **全部真实输入行为、候选窗及延迟未测。** |
| **Linux X11 / XWayland** | 同一报告提出 fcitx5、IBus 中文组字和 150% 缩放探针 P1/P2，最终暂缓 Debian 开发。`R/2026-11-09-debian-platform-decision.md:70–76,108–110` | P1/P2 是计划。X11 与 XWayland 均没有实际运行结果。 |

Windows 和 macOS 的证据强度有明显区别。Windows 有真实输入法的自动化行为断言和人工视觉收据，macOS 主要依靠历史人工收据。

### 2.2 各项输入操作的实际覆盖

下表中的“人工覆盖”表示对应整行已获 USER 确认。没有独立日志的子项不提升为自动化实测。

| 操作 | Windows 微软拼音、WeType | macOS 系统拼音、微信 | Wayland / X11 |
|---|---|---|---|
| 真实组字、连续中文输入 | 自动通过 | 历史人工覆盖 | 未测 |
| 中英文混输 | 自动通过 | 历史人工覆盖 | 未测 |
| 组字中方向键、Backspace | 自动通过 | 历史人工覆盖 | 未测 |
| 提交产生中文正文 | 自动通过，检查持久化正文 | 历史人工覆盖 | 未测 |
| Esc 取消，正文不变 | 自动通过 | 历史人工覆盖 | 未测 |
| 选区开始组字、替换 | 全选替换及撤销自动通过 | 选区组字有人工覆盖，具体替换结果缺独立记录 | 未测 |
| 一次撤销整次提交 | 自动通过 | 历史人工覆盖 | 未测 |
| Search 查询框组字、提交、取消 | 自动通过，另有人工实测 | 共享层测试通过，未找到真实 IME 独立收据 | 未测 |
| Search 替换框提交、替换和撤销 | 自动通过 | 未找到真实 IME 独立收据 | 未测 |
| Source / Split、失焦重聚焦 | 自动通过 | 历史人工覆盖 | 未测 |
| 实时渲染 / 分页编辑 | 无此模式 | 无此模式 | 未测 |
| 组字期间协同修改 | 无此能力 | 无此能力 | 未测 |

**Windows 的 G4-06 实际做了什么**

检查了 `fc97e83` 与当前基线的 IME 驱动、断言声明和人工矩阵注册表，相关文件内容一致。可以用当前代码解释该版本报告的覆盖范围。

| 验证方式 | 代码证据 |
|---|---|
| 激活真实 TSF profile，向目标窗口注入拼音按键，确认输入没有直接变成 ASCII 编辑 | `Q/g4/cases/ime.rs:162–245,600–665` |
| 输入 `shuxue`，左右移动、退格、补字母、Space 选词，验证正文及混输撤销 | `Q/g4/cases/ime.rs:276–357` |
| `nihao` 后按 Esc，等待自动保存观察期，断言正文不变 | `Q/g4/cases/ime.rs:360–375` |
| 全选现有正文，提交中文，一次 Undo 恢复原文 | `Q/g4/cases/ime.rs:377–392` |
| Search 查询与替换、Ctrl+3 守卫、Esc 后保留查询、剪贴板确认命中、替换后撤销 | `Q/g4/cases/ime.rs:394–473` |
| Split、40/70/96/100 透明度、三个贴边方向、失焦及重聚焦 | `Q/g4/cases/ime.rs:475–575` |
| 两种输入法的具名断言集合 | `Q/exact_checks.rs:256–328` |

另外，2026-10-21 的 `1965c10` Release 有一份容易遗漏的 **Search 人工验收**。USER 实测两种输入法在查询框组字期间切换 Preview、Split、Source 和缩放，要求组字继续、只提交一次、正文不变。见 `A/phase-03.md:79–88`。

这里仍有一个验证边界。G4-06 通过正文、dirty 状态、剪贴板等外部结果确认组字与提交，无法证明每一次 preedit 的字符串、内部光标和替换区间都正确。

### 2.3 必须保留的历史失败

这些失败对 Deve 的桥接设计尤其有价值。

| 日期与构建 | 真实观测 | 后续结果 |
|---|---|---|
| 2026-08-29 `05d5772` | G4-06 在微软拼音首次模式纠正后仍输入普通 ASCII | 相同 EXE 单项复跑通过，随后修正 profile 重申策略。`R/phase-14-exact-candidate-qualification-blockers.md:5–8,38–47` |
| 2026-09-28 `3db1dcf`、09-29 `b043466` | 微软拼音仍出现普通 ASCII，整组 G4 失败 | 09-29 独立复跑两种输入法通过，原失败保留。`R/2026-09-28-v0.1.1-desktop-qualification.md:5–20`、`R/2026-09-29-v0.1.1-exclusive-desktop-qualification.md:8–10,59–62` |
| 2026-10-22 调试构建 `94ab0dc0…` | WeType 在 Search 中先结束组字，再送达 Esc，导致 Search 被错误关闭 | 识别 `NamedKey::Process` 后，修复版 Release 的 46 项及扩展 52 项通过。`R/2026-10-21-c2d-c3-coverage-progress.md:202–209,228–258` |
| 2026-10-22 `1e83e9f` | 原生候选窗及透明边缘遮住控件，另有初始正文多出字符的失败 | 调整测试布局、确认桌面独占后，两轮 70 项通过。`R/2026-10-22-desktop-coverage-gaps.md:42–68` |
| 2026-10-24 `a0b3983` 加临时测试改动 | 微软拼音处于英文模式，首轮停止 | USER 切回中文后通过。`R/2026-10-24-post-pr4-cross-model-review.md:94–102` |

**最值得移植的是输入事件归属的判断。** 单看当前是否还有 composition，无法可靠决定一个键是否应该交给编辑器快捷键处理。

---

## 三、候选窗证据到底证明了什么

StickyMD 已经具备三层不同的证据。

| 层级 | 已验证内容 | 证据 |
|---|---|---|
| 应用内部几何 | preedit 内部光标移动时，候选锚点随之移动；长组字、换行、选区替换有几何及像素测试 | `S/crates/stickymd-render/src/source/projection.rs:861–876`、`source/geometry/preedit_tests.rs:51–176` |
| 平台接口接线 | 正文和 Search 分别计算 caret 矩形，转换为物理坐标并调用 `set_ime_cursor_area`；滚动后重新更新 | `S/crates/stickymd-desktop/src/shell/presentation.rs:53–97`、`scroll_runtime.rs:196–217` |
| 操作系统实际候选窗 | Windows 有直接人工观察和正式视觉矩阵，macOS 有历史人工矩阵 | `R/2026-11-08-phase-15-desktop-regression.md:45–53`、`A/phase-16.md:62–63` |

Windows 的 P12-M01/M02 注册场景确实包括 **100%、150%、200% DPI，以及左、右、上贴边**。见 `Q/manual_observation/registry.rs:98–130`。v0.2.0 发布报告记载两行均为 `MANUAL_PASS`。独立的混合 DPI 行 P12-M36 属于未测的 Tier O，不能一并推定通过。

此外还有两类容易误判的材料。

- `S/experiments/macos-probes/src/bin/manual_probe.rs:42–43,65` 设置固定 `(40,60)` 光标区并打印 IME 事件。`R/2026-11-09-macos-platform-decision.md:286–292` 给出了 H3 人工操作步骤。没有找到对应的真实拼音运行日志。
- `R/2026-11-19-macos-acceptance-ladder.md:75–77,217,228` 提出了候选窗与 caret 同帧截图判定，也确实完成了输入源和截图能力准备。但 `S/tools/stickymd-smoke/src/mac_gui/scenarios.rs:176–181` 仍明确跳过 I01/I02，12 月运行日志也如此。

**结论**：候选锚点计算和普通场景的人工视觉观察已有基础。动态滚动时的真实候选窗跟随、跨屏缩放和屏幕边缘避让，还缺可复核的几何证据。

---

## 四、延迟证据

### 4.1 最有价值的发现——macOS 已有真实事件到 present 的 p99

2026-11-14，StickyMD 对 softbuffer 基线 A 和 IOSurface 正式实现 B 做了两种运行顺序的对照。

- 新包为 `b2b9aea` Release，SHA-256 前缀 `29060761`，基线为 `fdbd90ef`，驱动为 `f84eea76`。
- 环境为 Tart `mac-test`，macOS 27.2（26B123），Apple M6 Virtual、4 vCPU、8 GiB，2048×1536 像素、scale 2。
- Source 模式，在文末用 CGEvent、US/ABC 输入源键入 `x`。持续输入每轮 120 键、间隔 40 ms。空闲后首键每轮 10 次、间隔 3 秒。
- 每种顺序各 3 轮，两个版本合计 48 次运行。

来源为 `R/2026-11-14-macos-plan-b-iosurface.md:254–276`、`R/2026-11-10-macos-vm-acceptance.md:5–14`。

**我对既有原始数据作了独立复算。** 核对了清单中的 52 个延迟相关文件，哈希全部匹配。按原算法重新配对 48 份日志中的 3,120 个按键，逐轮及汇总的总延迟分位数与 JSON 一致。

下面是正式实现 B 的结果，单位均为 ms。每个单元格按 AB / BA 两种运行顺序列出。

| Source 负载 | 每种顺序样本数 | p50 | p95 | **p99** | 最大值 |
|---|---:|---:|---:|---:|---:|
| 100 KiB 持续输入 | 360 | 6.098 / 6.092 | 7.948 / 7.893 | **9.452 / 10.839** | 24.665 / 25.934 |
| 100 KiB 空闲后首键 | 30 | 8.839 / 9.033 | 24.270 / 26.002 | **24.913 / 26.099** | 24.913 / 26.099 |
| 1 MiB 持续输入 | 360 | 6.876 / 6.877 | 8.985 / 9.024 | **11.297 / 20.960** | 27.150 / 25.798 |
| 1 MiB 空闲后首键 | 30 | 10.083 / 10.770 | 25.850 / 24.694 | **27.062 / 26.296** | 27.062 / 26.296 |

原始文件位于 `E/mac-vm-2026-11-14/planb-final3-b2b9aea/`。

- [latency-ab/mac-latency.json:1](../StickyMD/dist/evidence/mac-vm-2026-11-14/planb-final3-b2b9aea/latency-ab/mac-latency.json) 的 `pooled`，新包为 `app=1`。
- [latency-ba/mac-latency.json:1](../StickyMD/dist/evidence/mac-vm-2026-11-14/planb-final3-b2b9aea/latency-ba/mac-latency.json) 的 `pooled`，新包为 `app=0`。
- `SHA256SUMS:17–67` 包含两组汇总与逐轮原始记录的摘要。

空闲后首键每组只有 30 个样本，nearest-rank p99 恰好等于最大值，统计稳定性有限。

### 4.2 测量方法与 Deve 门槛的差异

StickyMD 的时间线为

```text
NSEvent.timestamp
  → 主线程观察到按键
  → 此后开始绘制的第一帧
  → present 返回
```

记录器使用单调时钟，预分配缓冲，分别保留事件、主线程、绘制和呈现时间。驱动校验注入键数、记录键数、保存后新增字符数，并检查配帧和时钟偏差。

代码依据：

- `S/apps/stickymd-mac/src/platform/macos/input_latency.rs:1–16,77–94`
- `S/tools/stickymd-smoke/src/mac_gui/latency/model.rs:107–182`
- `S/tools/stickymd-smoke/src/mac_gui/latency/runner.rs:26,44–65,98–112,318–326,390–428`

Deve 原有 [UI spike SPEC.md:17–25,33–35](experiments/ui-spike/SPEC.md#L17) 已经规定以 `present` 返回作为 M2 的计时终点。因此 StickyMD 这套测量方法可以直接作为参考。它不包含合成器完成和物理屏幕显示。

真正的差异在于负载。

| 项目 | StickyMD 已测 | Deve M2 要求 |
|---|---|---|
| 文档大小 | 100 KiB、1 MiB | 100,000 个字符 |
| 实际字符数 | 94,142、964,018 | 100,000 |
| 100 KiB 样本中文字符 | 4,129 | 29,723 |
| 文档结构 | 重复的中英文普通段落 | 真实 Markdown、长行、公式 |
| 打字位置 | 文末 | 文中 |
| 输入规模 | 持续 120 键，间隔 40 ms | 至少 120 键，间隔 40 ms |
| 滚动 | 没有事件到 present 数据 | 至少 120 个滚轮步骤 |
| 视图 | Source | Source、Live，另有分页门 |
| 平台 | macOS VM | 每个支持的桌面平台 |

字符数是本次按既有 fixture 生成逻辑及实际语料独立核算的结果。

Deve 的 `D/experiments/ui-spike/corpus/doc-100k.md` 已经存在，核实为 **100,000 个 Unicode 标量、166,526 字节**，SHA-256 为 `50e63b389af726c83eb67506d52212d60bd6a1709e6c8af07d236b6099f2b4c7`。

该语料本身含有 175 个 `x`，而 StickyMD 驱动假设原始语料没有 `x`，并通过原文前缀和新增尾部验证输入。Step 2 更换语料时需要同步调整正确性检查。

Deve 在 2026-11-18 对 `1fb1894` 的原始 spike 只完成了 10 万字内存等测量，M1、M2 保持 pending。见 [RESULTS.md:3–14](experiments/ui-spike/results/RESULTS.md#L3)。

### 4.3 其他性能证据

| 日期、平台与模式 | 实际结果 | 能说明什么 |
|---|---|---|
| 2026-08-21，Windows `eb687b2`，i7-12700H、约 16 GiB、RTX 3060 Laptop，Source | 100 KiB 文末打字 p50/p95/max 为 0.241/0.317/0.355 ms，中部 IME p95 为 1.035 ms。1 MiB 相应为 0.825/0.996/1.050 ms、1.407 ms。`R/phase-09-performance-final.md:9–26,54–64` | 包含正文修改、投影、caret 映射和 paint 的编辑基准，缺系统事件及 present。 |
| Phase 11，Windows Release，Source | 100 KiB 文末打字 p50/p95/max 为 0.266/0.317/0.330 ms，中部 IME p95 为 0.923 ms。`R/evidence/phase-11-win-performance-final.txt:17–23` | 又一轮编辑流水线证据。 |
| 2026-11-13，macOS VM `70d1aa9`，Source | 100 KiB 文末、开头、中部 IME p95 分别为 0.095、0.124、0.400 ms。1 MiB 分别为 0.248、0.322、0.532 ms。`R/2026-11-13-macos-memory-optimization.md:315–336` | 编辑流水线很快，真实事件链仍有额外开销。 |
| 2026-09-25，Windows 本地 Release，Source 滚动 | 1,100,000 字节，100 次分散跳转绘制，median 1.2891 ms、p95 1.7528 ms、max 57.901 ms。`R/2026-09-25-scrollbar-ci-review.md:48–56` | 视口定位与绘制成本，有长尾，无滚轮事件到 present。 |
| 同轮 Preview 滚动 | 1 MiB 纯文本滚动 p95 0.2302 ms，5,000 行代码块 p95 0.4666 ms。同上 `:52–54` | 缓存有效时的渲染成本。 |
| 2026-10-22，Preview 极端单行 | 525,011 字节单行代码，25 次横移绘制 p50 16.244 ms、p95 18.679 ms，复测 p95 20.441 ms。`R/2026-10-22-preview-resource-implementation.md:149–164` | 超长行是独立风险，局部绘制也可能超过一帧。 |
| 2026-11-16，Windows `f8f56a3`，Preview / Split | 1 MiB Preview 构建 median/p95 93.7/109.5 ms，真实滚动交互回归通过。`R/2026-11-16-windows-p16-v05-regression.md:16–23,50–58,68–75,106–116` | 有构建时间和行为结果，缺逐事件滚动延迟。 |
| Phase 15，Split | 200 次模拟组字提交，快照 2 次、保存 1 次、Preview 任务 1 次。`S/docs/tasks/phase-15-shared-core-migration.md:265–272` | 验证任务数量和旧实现一致，没有耗时分位数。 |

编辑基准中的“中部 IME”直接使用 `EditKind::ImeCommit` 插入“中”，见 `S/crates/stickymd-desktop/src/shell/mod.rs:844–855`，因此没有覆盖真实组字过程。

**性能判定汇总**

| 问题 | 结论 |
|---|---|
| 是否测过事件到 present？ | 有，macOS VM、Source、ASCII 打字。 |
| 是否保存了 p99？ | 有，原始 JSON 可复算。 |
| 是否测过正好 10 万字符的事件到 present p99？ | 未找到。 |
| 是否测过滚动事件到 present p99？ | 未找到。 |
| 是否测过真实拼音组字的事件到 present？ | 未找到。 |
| 是否测过 Live 或分页编辑？ | StickyMD 没有这两种编辑模式。 |
| 能否宣称达到 Deve 的 16.7 ms 门？ | **不能。** |

---

## 五、winit 0.30.13 的已知缺口

StickyMD 当前锁定 `winit 0.30.13`，见 `S/Cargo.lock:3380–3382`。以下同时核对了本机 Cargo 缓存中这一精确版本的源码。

下表的 `W/` 指 `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/winit-0.30.13/src/`。

| 平台与缺口 | StickyMD 的处理 | 对 Deve 的含义 |
|---|---|---|
| Windows 使用 IMM32，未提供完整 TSF 文本服务 | 产品经 winit 接收组字。G4-06 的 TSF COM 仅用于测试时选择、确认和恢复 profile。`W/platform_impl/windows/ime.rs:8–25,125–138`、`R/phase-14-real-ime-automation-design.md:21–42` | 真实拼音验证已经证明基础路径可用。缺少 TSF 带来的高级文本服务能力仍然存在。 |
| Windows 候选窗无法可靠跟随纯布局变化 | StickyMD 在滚动后更新 IME rect。上游报告指出，保持组字文本不变时，IMM32 的候选窗可能无法跟随滚动。[winit #4843](https://github.com/rust-windowing/winit/issues/4843) | 应单独测组字期间滚动，不宜从静态位置正确推导动态位置正确。 |
| Windows UTF-16 代理对光标偏移 | 锁定版本按 Rust `char` 数量处理 `GCS_CURSORPOS`。`W/platform_impl/windows/ime.rs:75–78`。上游已有[代理对修复 #4772](https://github.com/rust-windowing/winit/pull/4772)。 | 需要覆盖 preedit 内含非 BMP 字符时的光标位置。 |
| Windows IME 已消费的物理键再次送达 | 检查 logical `NamedKey::Process`，在普通快捷键分派之前拦截。`S/crates/stickymd-desktop/src/shell/input.rs:87–120` | 这是经过真实 WeType 反例验证、值得移植的处理。 |
| macOS `replacementRange` 丢弃 | `setMarkedText` 和 `insertText` 都忽略该参数，查询选区和上下文的接口也不完整。`W/platform_impl/macos/view.rs:262–277,360–395` | 一般提交可行，重写已提交文本、自动替换、听写改写等不能由普通 `Commit(String)` 可靠表达。 |
| macOS 长按重音选择 | StickyMD 在本进程关闭 `ApplePressAndHoldEnabled`，避免丢失替换范围导致重复字符。`S/docs/plan/07_editor_and_ime.md:338–344`、`S/apps/stickymd-mac/src/platform/macos/app.rs:97–110` | 已有明确取舍。Deve 是否接受相同功能限制，尚未决定。 |
| Wayland `DeleteSurroundingText` | winit 在 `done` 处理提交与 preedit，但删除周边文本的分支为空。`W/platform_impl/linux/wayland/seat/text_input/mod.rs:103–155` | 必须考虑删除加提交、仅删除两个场景。StickyMD 只有合同设计，没有 Linux 实现及实测。 |
| X11 只有 XIM | winit 使用 `XOpenIM`、`XCreateIC`，并明确注释某些 preedit callback 模式无法设置 spot。`W/platform_impl/linux/x11/ime/input_method.rs:23,90`、`context.rs:344–356` | 可能出现候选窗落在左下角、缺失 preedit 或提交。另有 Debian 13、IBus/libpinyin 的[提交丢失报告 #4839](https://github.com/rust-windowing/winit/issues/4839)，尚未在本项目复现。 |

值得注意的是，StickyMD 已在 `S/docs/plan/07_editor_and_ime.md:311–316` 明确提出，对平台范围替换和周边删除，应由 adapter 把同一输入法事务合并为一次带范围的编辑，产生一个撤销条目，只有删除的事务也必须生效。

这是一条有价值的设计依据，尚无对应的跨平台运行证明。

---

## 六、对 Deve composition 协议的影响

### 6.1 已有证据足以支持的语义

| 语义 | 证据与建议 |
|---|---|
| **preedit 是临时状态** | StickyMD 的 preedit 不进入正文、自动保存、撤销或资产协调。Windows 有真实输入结果，另有确定性测试。可作为 Deve 的基本规则。 |
| **提交是一次逻辑编辑** | 真实 Windows 提交及一次撤销已有证据。Deve 应保留一次用户编辑、一次撤销的语义，底层可以生成多个冻结格式的 Op。 |
| **取消不修改正文** | Esc 取消、空 preedit、失焦取消已有实现和部分真实证据。 |
| **组字有替换目标** | StickyMD 在组字开始时保存 selection，重复 preedit 沿用原替换范围。支持将临时文字与目标范围分离。 |
| **组字内部选区独立于正文选区** | winit 的 preedit 游标范围与正文 selection 分开表达。 |
| **输入目标和按键归属明确** | Editor 与 Search 的事件路由、WeType 的迟到 Esc 都证明输入目标与按键归属需要独立判断。 |
| **候选锚点从当前布局产生** | 正文、Search 都使用实际排版结果计算 caret，滚动后更新位置。 |

主要代码依据：

- `S/crates/stickymd-app/src/interaction/session.rs:23–41,89–138,279–285`
- `S/crates/stickymd-desktop/src/shell/input.rs:31–73,87–120`
- `S/crates/stickymd-desktop/src/shell/search_controller.rs:131–148`
- `S/crates/stickymd-desktop/src/shell/mod.rs:341–417`

当前 `7264efc` 也确实留有 2026-12-15 的源码测试收据。`E/release-source-tests-macos.json:1` 中可查到以下测试的 `outcome: ok`。

- `synthetic_ime_pipeline_mutates_only_on_commit`
- `ime_commit_replaces_collapsed_forward_reverse_cjk_and_emoji_selections`
- `empty_preedit_cancels_without_intent`
- `preedit_is_projected_at_the_field_cursor_without_mutating_committed_text`
- `ime_candidate_rect_follows_cursor_inside_preedit`
- `preedit_matches_eager_buffer_pixels_selection_and_candidate_geometry`

这些结果支持共享层的状态机和几何实现。真实平台覆盖仍按前面的表格判定。

### 6.2 冻结接口前仍需回答的语义

**① 空 preedit、取消、提交的关系**

winit 明确规定 `Commit` 之前会先送一个空 `Preedit`，见 `W/event.rs:782–802`。

StickyMD 收到空 preedit 后退出 `Preediting` 状态，随后的提交可能重新使用当前 selection。单文档本地编辑中，这条路径已有成功证据。

但在 Deve 中，如果两次事件之间发生远端插入、选区更新或文档切换，当前 selection 可能已经变化。

建议 Step 2 明确记录并验证以下序列。

```text
Preedit("nihao")
→ Preedit("")
→ 远端修改 / 选区变化
→ Commit("你好")
```

**这是我认为最容易被现有成功案例掩盖的协议风险。**

**② 组字目标的身份与基线**

Deve 已冻结字符身份和 Unicode 标量位置单位，见 [architecture.md:54–60](docs/architecture.md#L54)。StickyMD 的本地 UTF-8 byte selection 无法直接承担跨版本目标定位。

需要验证组字开始时的文档、编辑基线、替换范围，在远端修改后是否仍能明确解析。

**③ 平台主动修改正文与选区**

普通 `Preedit + Commit` 无法覆盖以下能力：

- 修改已提交文本的指定范围。
- 仅删除周边文字。
- 同一事务内删除再提交。
- 输入法主动设置正文选区。
- 输入法读取周边上下文。

这些能力是否进入首版协议，应由各平台探针的实际调用和产品要求决定。

**④ 协同编辑和远程模式**

StickyMD 明确将协同编辑列为非目标，见 `S/docs/plan/02_positioning_and_scope.md:188–193`。

Deve 对其中部分行为已经有现行决定：

- preedit 尚未形成 Op。
- 每个窗口有自己的组字状态。
- 断线时只允许当时已开始的组字完成或取消。
- 提交仍绑定原文档和原基线。
- 迟到、重复回调应忽略。
- 无法持久化的提交保留为可见的未发送文本。

见 [ADR 0024:184–198,232–239,267](docs/adr/0024-remote-client-mode.md#L184) 和 [remote-mode-gates.md:41–45](docs/work/remote-mode-gates.md#L41)。

这些规则应直接纳入协议验证。当前仍缺的是正常在线协作时，远端编辑与本地组字范围重叠的处理策略及验证。

---

## 七、建议的 Step 2 测量清单

建议按下面的顺序补缺。表中新增的判定细节是我的建议，现行 ADR 和 roadmap 已规定的门槛保持不变。

| 优先级 | 平台及缺口 | 测量方法 | 通过标准 | 所有者参与 |
|---|---|---|---|---|
| **P0-1** | Linux Wayland 真实组字 | Debian 13 GNOME 原生 Wayland，分别试 IBus + libpinyin、Fcitx5 + 拼音。用最小自绘宿主记录原生事件、winit 事件、正文和候选位置 | 连续组字、提交、取消、选区替换、一次撤销、Search、失焦恢复均正确。候选窗贴近 caret | 需要 Linux 图形会话和输入法。首次环境配置与无法自动判定的视觉项可能需要本人 |
| **P0-2** | Linux X11 / XWayland | 同一输入操作分别在原生 X11 和 XWayland 下运行，记录实际后端和 XIM 输入法 | 提交无丢失或重复，preedit 可见，候选位置合理，方向键、Esc 不泄漏 | 需要对应会话。若没有原生 X11 环境，单列未测 |
| **P0-3** | Windows、macOS、Linux 的 10 万字 Source 延迟 | 使用 Deve 现成 `doc-100k.md`，文中键入，滚轮独立测量。复用 mac-latency 的时间戳、配帧与正确性校验 | 每平台每项 p99 ≤ 16.7 ms。至少 120 键、120 个滚轮事件，分别报告 p50/p95/p99/max | 需要三端图形设备与可独占的桌面。自动化运行期间无需手动操作 |
| **P0-4** | 三端候选窗动态跟随 | 组字文本保持不变，滚动、调整窗口、缩放、切换分栏，记录 caret、请求的 IME rect 和真实候选窗同帧画面 | 候选窗跟随正确输入目标，无错误停留、明显遮挡或错误屏幕归属。缺截图时不判通过 | 需要截图授权。无法捕获候选窗时由本人目视，混合 DPI 需要额外显示器 |
| **P0-5** | 平台范围和上下文能力 | macOS 比较原生 `replacementRange` 与 winit；Wayland 比较 `delete_surrounding_text`、`done` 与应用实际收到的事件 | 能明确判定每类事务是否可表达。支持的路径一次编辑、一次撤销，禁止静默丢失删除或范围 | 可主要自动化。特殊输入法功能可能需要本人触发 |
| **P0-6** | 组字期间远端修改 | 内存宿主重放组字序列，在目标前、后、内部、边界插入或删除，加入文档切换、重复回调和断线 | 无错误文档写入、无重复提交、无意外删除远端文字。撤销只影响本地逻辑编辑。已决定的断线行为全部满足 | 不需要设备或人工。重叠编辑的产品策略需要所有者决定 |
| **P1-1** | Windows、macOS 的真实事件序列补录 | 两端各两种输入法，复用 G4-06 操作，只补录 preedit 游标、空 preedit、commit、Disabled、Esc 和焦点顺序。macOS 加 Search | 事件可重放，最终文本、选区、撤销和输入目标均符合预期 | Windows 可自动。Mac 系统拼音可先尝试自动化，微信输入法优先使用本人现有设备 |
| **P1-2** | Unicode 边界 | `a😀b`、组合音标、中文、ZWJ emoji、正反向选区，分别记录 UTF-8、UTF-16 与 Unicode 标量位置 | 单位换算正确，不截断字符，组合区间和提交目标一致；异常范围有明确处理结果 | 主要自动化，真实 IME 边界样例需设备 |
| **P1-3** | 延迟长尾 | 增加 3 秒空闲后首键、真实拼音更新、候选提交、长折行、公式密集段落 | 分场景报告分位数及分阶段耗时。现阶段作为诊断，暂不另设硬门 | 与 P0-3 共用设备 |
| **并行 spike** | Deve Live 与分页 | 使用同一语料，验证源码揭示、光标、选区、组字范围、跨页、公式缓存和滚动 | Source / Live / 分页分别满足既定性能门，映射正确，跨页仍为一个组字范围 | 库层可自动，最终各平台真实输入需设备 |

### 建议统一测量口径

直接沿用 Deve 已冻结的 M1/M2 基础方法，同时补上 StickyMD 实践中已经证明必要的约束。

1. **输入**使用真实配置的输入法和按键事件，记录输入源。粘贴、预先构造的 Unicode 文本及合成 `Ime` 事件单独分类。
2. **性能**使用同一份语料和 Release profile。建议每个场景至少三轮，保留每轮结果和原始样本。正式尾部性能测量可提高到每项 1,000 个有效事件。
3. **计时**统一保留系统事件时间、应用收到事件时间、首个对应绘制帧开始时间、`present` 返回时间。分别报告队列、等待、绘制及总耗时。
4. **正确性**同时检查输入后的完整文本、实际滚动位置、提交次数、Undo、丢帧和未配对事件。不能通过丢弃事件获得更好延迟。
5. **证据**记录 source SHA、二进制摘要、工具链、OS、CPU、内存、显示器缩放和刷新率、图形后端、输入法版本、语料摘要。
6. **状态**按 D64 区分实际通过、复用、未测、阻塞和跳过。保留失败及复跑，两者分别呈现。

Linux 有一个实际工程约束。StickyMD 共享桌面 crate 已启用 X11 和 Wayland features，但 workspace 只有 Windows 与 macOS 两个产品宿主。见 `S/Cargo.toml:1–13`、`S/crates/stickymd-desktop/Cargo.toml:28–32`。

因此建议 Linux 使用独立的最小探针宿主，复用相同版本的自绘和输入路径，明确标记为**技术栈探针**。无需为这次验证启动 StickyMD 的 Debian 产品移植项目。

---

## 八、需要所有者决定的问题

### 1. Linux 首轮覆盖范围

建议以 Debian 13 GNOME Wayland + IBus/libpinyin 为第一组，Fcitx5 为第二组，再补 XWayland 和原生 X11。

需要确定原生 X11 是否为 Phase 6 首批必须通过的平台，或者仅作为兼容性调查。现有 roadmap 明确 Wayland 优先。

### 2. 高级 IME 功能的最低支持程度

建议 Step 2 先测量 `replacementRange`、周边删除、上下文读取和主动选区设置的实际需求，再决定是否引入原生补充桥。

我的倾向是保留协议表达带范围编辑的能力。暂不承诺完整 TSF、听写或自动改写支持，也不提前维护 winit fork。

### 3. 远端编辑与组字目标重叠时的产品行为

建议分开处理三类情况。

- 目标区域以外的修改，继续组字并更新显示位置。
- 目标区域内部被远端修改，保留本地未提交文字，避免静默覆盖远端内容。
- 目标消失或无法唯一定位，转入显式恢复、重新定位或取消流程。

其中第二类最需要所有者决定是否允许自动继续提交，以及出现歧义时用户应看到什么。

### 4. 延迟门是否包含空闲后首键

建议保持原 M2 的持续打字、滚动硬门，同时将空闲后首键列为独立观测项。

StickyMD 实测已经显示两类输入的尾部表现差异很大。合并统计可能掩盖用户在阅读后重新开始输入时最明显的停顿。

### 5. 是否需要测物理屏幕真正显示的时间

建议首轮沿用现有 SPEC 的 `present` 返回口径，保证三端可实施、结果可比较。物理显示延迟可以在后续出现明显感知差异时单独调查。

---

## 最终建议

**可以结束 Step 1，进入 Step 2 的范围决策。**

无需全面重跑 StickyMD 的 Windows 真实输入法矩阵，也无需重复其全部 macOS 人工验收。最有价值的下一步是四组工作：

1. **Linux 的真实拼音与候选窗。**
2. **统一 10 万字语料的三端事件到 present 测量。**
3. **真实平台的范围替换、周边删除、空 preedit 与迟到按键。**
4. **Deve 独有的协同组字、目标身份和撤销语义。**

Live 与分页继续按 D59、D60 并行开展。桌面输入探针能够缩小接口设计的不确定性，最终冻结仍需合并浏览器、Android、iPad 的实测结果。