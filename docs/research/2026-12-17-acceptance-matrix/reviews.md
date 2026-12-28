# 验收矩阵第 1–3b 批：独立审查记录

> 历史记录。现行范围与状态见 [acceptance/README.md](../../acceptance/README.md)。

- 日期：2026-12-17。实现：Codex（gpt-6.3-astra，high）。审查：每轮一位新开的 Opus（跨模型、对抗性，只拿中性材料）。接收：Claude 重跑验收命令和负对照。
- 合入 main：`292bd905a`（批次 1 `78c4ece56`，批次 2 `5b0340733`，修复 `8b7d2be79`、`424e5058b`、`0e3da0626`）。

## 各轮结论

| 轮次 | 对象 | 结论 | 主要发现与处置 |
|---|---|---|---|
| r1 | 批次 1 矩阵与 lint（`78c4ece56`） | 1 个阻断 | 随机差分 proptest 绑在「穷举检查」条款上：改锚 W2，另建 W4 穷举行。应修：结果比条款多或少、锚在范围列表上、`control` 指向设计提案、缺行、未区分门和观测、外部证据缺工具链和 OS。另：批次 2 一个 ignored 测试使所有行 BLOCKED（Claude 发现），改为按行。全部修复（`8b7d2be79`）。 |
| r2 行 | 矩阵行与 schema（`8b7d2be79`） | 无阻断，12 项应修 | 「观测」被实现成永不挡关闭：改为证据未到同样逾期，只不评判数值；补 P5-5、P5-6、P6 的漏行和 G19；引用改为各自条款；规格路径限于 `docs/` 下的治理文档。已修（`424e5058b`），按停止规则不再复审。 |
| r2 check | `check` 工具（`8b7d2be79`） | 3 个阻断 | 指纹漏了未跟踪文件、其他成员的 feature 合并、环境变量与 Cargo 配置（`PROPTEST_CASES=1` 让差分测试几乎不跑却记为通过）。应修：一行失败写回归文件导致全局阻断、拼错 feature 挡住全部行、状态随选择而变、lint 有错时不报行、另一环境被当成损坏记录。另加 D63 的 heavy 行。已修（`424e5058b`）。 |
| r3 check | `check` 修复（`424e5058b`） | 无阻断，5 项应修 | 以 `const` 名读取的环境变量、`#[path]`/`include!` 引入闭包外文件（真实例：deve-ledger 的 P1 oracle）、仓库 nextest 配置把超时改判通过、失败不作废旧成功记录、proptest 回归文件连带挡住同包他行。已修并各带负对照（`0e3da0626`），按停止规则签收。 |

## Claude 的接收检查（真实工作区）

- 每轮重跑：工具 fmt、clippy、测试（最终 55 项），`lint`，`check`，根工作区 fmt 与 clippy；`crates`、`apps`、根 `Cargo.toml`/`Cargo.lock` 相对基线无改动。
- 负对照：设 `PROPTEST_CASES=1` 被清除且仍复用；`deve-model/src` 放一个未跟踪文件，6 行全部重跑，删除后复用；改一个 `NEXTEST_*` 变量全部重跑；改 `RUST_RECURSION_COUNT` 仍复用；给一个绑定测试加 `#[ignore]`，只有它那一行 BLOCKED，其余照跑；lint 拒绝绑定测试的观测行和指向 `docs/acceptance/` 的规格。
- 成本（本机，开发构建已缓存）：`check --no-reuse` 15–17 s，输入不变时 `check` 2–5 s。

## 超出 D61 的 schema 字段（供所有者知悉）

`features`、`macos` 通道、`external.{artifact, fields, command}`、顶层 `due` 与 `closed`、锚点 `quote`、`mode_reason`、`inputs`、`kind`（gate/observation）、`heavy`、`control = {spec, quote}`、`owner_receipt`。含义见 `docs/acceptance/README.md`。

## 已知限制（写在 README）

指纹是词法扫描：动态生成的环境变量名、未声明的运行时数据和包内被 ignore 的文件不在指纹里；回拨 mtime 可让 Cargo 用旧二进制，所以阶段退出用全新 `CARGO_TARGET_DIR` 加 `--no-reuse`。只在 macOS 上验证过。

## 留给第 3 批

CI 接入（含工具自身的 fmt、clippy、测试），从规格条款到矩阵行的反查，分片并集检查，`phase` 与 `due` 的关联。

## 第 3a 批：`check` 执行命令行

- 实现：Codex（gpt-6.3-astra，high），三轮（`90b0b77f7`、`9ff14c8e4`、`f7848b563`）。审查：两位新开的 Opus。合入 main：`922717dfd`。
- 规则（Claude 定）：工作项给出的字面验收命令弱于它所服务的条款时，保留一行跑字面命令（证明签过的命令能过），另建一行检查条款本身、锚在说出承诺的那句话上。由此新增 `core_workspace_dependencies`（P5-5）和 `apps_no_test_limit_callers`（P5-6）。

| 轮次 | 对象 | 结论 | 主要发现与处置 |
|---|---|---|---|
| r1 | 命令行（`90b0b77f7`） | 工具无阻断；1 个行阻断，5 项应修 | `core_dependency_boundary` 的 `cargo tree` 只看默认 feature 和本机平台，可选 feature 或 `cfg(windows)` 引入 deve-crdt 仍判通过：按上面的规则另建严格行。应修：bash 启动环境（`BASH_FUNC_*`、`BASH_ENV`、`BASHOPTS`）和中文 locale 改变判定且被复用；执行位不在指纹里；`rg` 被 ignore 文件骗过；退出码证明不了 `diff_v1_tests` 选中了测试（退回 external）；产物可写出 `target/`、覆盖输入、一行发布失败挡住他行。已修（`9ff14c8e4`）。 |
| r2 窄复审 | r1 修复（`9ff14c8e4`） | 无阻断，4 项应修 | 严格依赖行没查无 feature 时 `store` 是否打开；git 源改名的 `deve-*` 能混过；`apps/` 扫描被 assume-unchanged 加本地 exclude、被符号链接绕过；clippy 配置指纹没按 clippy 的查找路径。另补两处未被测试钉住的保护、失败行不再留下显示通过的产物。已修并各带负对照（`f7848b563`），按停止规则签收。 |

- Claude 的接收检查：每轮重跑工具 fmt、clippy、测试（最终 86 项）、`lint`、五条命令行 `--no-reuse` 实跑（均 RAN PASS）、根工作区 fmt；`crates`、`apps`、`scripts`、根 `Cargo.toml`/`Cargo.lock` 无改动。真实工作区负对照：`apps/` 下放一个隐藏的未跟踪调用文件，字面 `rg` 行照样通过（已知弱点），严格行 NOT TESTED，删除后重跑通过。
- 默认 `check` 只跑 required 的命令行；`--row` 可单跑 planned 行。P5-5 的三条命令行随本批改为 required，P5-5 关闭。
- 仍记在 README 的限制：命令改写了非输入的已跟踪文件后，文件已是新内容时再跑抓不到；PATH 中 fnm 的会话目录使复用失效（只会多跑，不会误判）；只在 macOS 上验证。

## 第 3b-1 批：`selections` 与 `dependency_trees` 字段

- 缘由：P5-6 的 `product_features` 行要这两个字段，工具记不了，这行只能留在 external 通道。契约（Claude 定）：命令成功时 stdout 恰好是一个 JSON 对象，`selections` 为非空的参数数组列表，`dependency_trees` 为等长的非空字符串列表；两字段必须同时请求；任何偏差挡住该行，退出码或摘录不能顶替。
- 实现：Codex（gpt-6.3-astra，high），两轮（`86f6f9d12`、`67e925d63`）。审查：一位新开的 Opus。合入 main：`21c5b1325`。

| 轮次 | 对象 | 结论 | 主要发现与处置 |
|---|---|---|---|
| r1 | `86f6f9d12` | PASS，无阻断；2 项应修，7 项小问题 | 应修：JSON 对象全量留在内存并多次复制，205 MB 输出占 810 MB，分配失败会中止整个 `check`；运行中输入被改时只报“输入变化”，不撤销起始指纹的通过记录，HEAD 变化后可被 REUSED PASS（机制早于本批）。小问题：VT/FF 被当作空白；lint 未拒绝永不可同时满足的字段组合，配对检查只管可执行行；纯空白或含 NUL 的字符串算有效；负对照的撤销只验证了第一例。 |
| 修复 | `67e925d63` | 按停止规则签收 | 这类行 stdout 上限 4 MiB，超限挡住该行但继续排空管道、摘要覆盖全流（215 MB 输入峰值 RSS 约 30 MiB）；任何执行过而未 RAN PASS 的运行都撤销起始指纹的记录，字段契约在每次退出码 0 的运行上都检查并列入原因；外围空白只认空格、TAB、LF、CR；配对与互斥检查覆盖所有 `external.fields`；拒绝纯空白和含 U+0000 的字符串；每个负对照先写入同指纹的成功记录再验证撤销。 |

- Claude 的接收检查：工具 fmt、clippy、测试（29+61+2 = 92 项）、`lint`（249 planned / 71 required）、`check --skip-heavy`（70 行通过，退出 0）；`crates`、`apps`、`scripts`、`flows.toml`、根 `Cargo.toml`/`Cargo.lock` 无改动。负对照：把新测试放到旧候选 `86f6f9d12` 的源码上跑，撤销测试（断言起始指纹记录已清空）和上限测试都失败，新代码上通过。

## 第 3b-2 批：扫描到的数据文件自动计入指纹

- 缘由：P5-6 第 2 步起，deve-core 的每一行都要重复声明同一批测试数据文件（`undeclared_input`），声明的内容扫描器自己已经知道。契约（Claude 定）：扫描器找到的包外数据文件自动进入指纹，去掉 `undeclared_input`；`inputs` 只用于扫描器看不见的读取。
- 实现：Claude（`ed35d8bc6`）；修复轮 Codex（gpt-6.3-astra，high，`5a9aef196`）。审查：codex-reviewer（Claude 写的部分）、一位新开的 Opus（Codex 写的部分）。

| 轮次 | 对象 | 结论 | 主要发现与处置 |
|---|---|---|---|
| r1 | `ed35d8bc6` | 3 个阻断，4 项应修 | 阻断：别包 `proptest-regressions/*.txt` 的运行后豁免也豁免了扫描到的数据；扫描器只记符号链接的目标，链接改指后误判 REUSED PASS；扫描路径不受 `inputs` 的路径规则约束（嵌套 `.git`、`\`、`:`）。应修：新测试没有真正读文件、也没测复用和递归；工具测试依赖真实行的通道和字段顺序；README 说得过满。已修（`5a9aef196`），各带负对照。 |
| r2 窄复审 | r1 修复（`5a9aef196`） | 2 个阻断，3 项应修 | 上一轮的 3 个阻断确认关闭。新阻断见下面 B1、B2。复审的全部误判场景在合并前的 main（`72ed4a690`）上同样复现，不是本批引入。 |

- 所有者决定（2026-12-19）：第二次出现阻断后按停止规则请示，所有者选择先合入本批，新问题另开一批修。
- 合入时仍存在、留给下一批的漏洞：
  - B1：包内代码读本包的 `proptest-regressions/*.txt` 时，扫描器看得见但不记录，该文件若不对应已绑定的测试目标，运行中被改仍判通过。现有的行都不受影响。
  - B2：经符号链接引入的 `#[path]` 源文件里，`include_str!` 按链接目标的目录解析，而 rustc 按链接所在目录读取，实际读到的文件不在指纹里。
  - 应修：代码引用经过符号链接时，改指后误判复用；包目录本身经过符号链接时整个包不在指纹里；字符串转义写出的路径扫描不到；工具测试的 `bind()` 仍照抄真实行的通道；README 有三处说得过满。
  - 仓库里目前没有被跟踪的符号链接。
- Claude 的接收检查：工具 fmt、clippy、测试（31+65+2 = 98 项）、`lint`（235 planned / 88 required）、`check --skip-heavy`（87 行通过，退出 0）；`crates`、`apps`、`scripts`、`flows.toml`、根 `Cargo.toml`/`Cargo.lock` 无改动。新增的三个集成测试在 `ed35d8bc6` 的源码上失败、在 `5a9aef196` 上通过（r2 复核）。

## 第 3b-3 批：单元测试键与扫描漏洞

- 缘由：3b-2 合入时留下 B1、B2 和几项应修；另外 `apps/deve` 的库单元测试用 nextest 自己的 binary ID（`deve`）绑不进矩阵。
- 实现：Codex（gpt-6.3-astra，high，`55e164d2e`）；修复轮 Claude（`f2eb2986c` 和记录本节的提交）。审查：一位新开的 Opus。

| 轮次 | 对象 | 结论 | 主要发现与处置 |
|---|---|---|---|
| r1 | `55e164d2e` | PASS，无阻断；5 项应修，5 项小问题 | 3b-2 的 B1、B2 和各项应修确认关闭，没有新引入的误判通过。应修见下；除 SF3 外在 `8dfc1d14e` 上同样存在。 |
| 修复 | `f2eb2986c` | 按停止规则签收，未再审 | 五项应修都修了；小问题补了 N5 里五个存活变异的测试和 N2、N3 的说明。 |

- 五项应修：
  - SF1：引用只解析到包内目录时，目录下的回归文件仍被豁免，运行中改掉后还能 REUSED PASS。现在记录这个目录，其下文件不再豁免。
  - SF2：Cargo 会编译、但 Git 文件列表里没有的测试源码不进指纹，六种情形都能误判复用。现在要求每个 Cargo target 的源文件在本包内并被 Git 列出，一条规则覆盖六种。
  - SF3（本批引入）：工具测试不再读真实行的 `reuse = false` 和证据字段。现在只有通道由测试固定，其余取自真实行。
  - SF4：多段 `concat!`、`br"\"` 之后、嵌套注释之后、`let root = env!(…)` 再 `Path::new(root).join(…)` 的引用被漏掉。现在都能识别。
  - SF5：包外源码里的 `mod sub;` 不被跟踪，`include!` 的非 `.rs` 文件不查环境变量读取。现在按 rustc 的查找位置跟进，找不到就报 finding。
- 没有照做的：N1，`package::example/name` 和 `package::bench/name` 仍被 lint 拒绝，没有行用到；N4，单元测试失败信息与同名集成测试写法相同，不影响判定。
- 记在 README 的限制：内联模块里的 `#[path]`、`cfg_attr` 写的路径、被 Git 忽略的包内模块源码，扫描器看不见，改动后仍可能 REUSED PASS。
- Claude 的接收检查：评审的 51 个场景用修复后的程序全部重跑，只剩上面三种已写明的限制还会误判复用；五个新增或扩充的测试在 `55e164d2e` 的源码上失败，修复后通过。门禁结果见合入提交。

## 第 3c 批：反向检查、阶段与工作项、多余 `inputs`、CI

- 缘由：矩阵没有从规范指向行的检查，少一行没人发现；`phase` 与 `due` 各写各的；`inputs` 里重复声明了扫描器本来就记的文件；CI 不跑矩阵。
- 设计：主会话批准后实现。
- 实现：工具与 CI 由 Codex（gpt-6.3-astra，high）写；缺口分析和补行草案由 Codex（gpt-6.3-astra）写；Claude 复核、落行、修下面的 `kill` 缺陷。

### 缺口前后计数

| 义务来源 | 条目 | 改前缺 | 改后缺 |
| --- | --- | --- | --- |
| P6 线上规范的 Method、Push 标题（要求有 `ipc` 行） | 48 | 33 | 0 |
| 错误码族（协议错误表、`EndpointReason`、`code.rs`） | 94 | 91 | 0 |
| Gate map 的 A1–A4 | 4 | 0 | 0 |
| P6 Scope 的 H1–H17 | 17 | 3（H4、H13、H14） | 0 |

- 合计 127 项缺口。`planned` 从 187 增到 217，`required` 仍是 204，没有升级任何行。
- 新增 30 行：方法与推送流程 13 行，协议拒绝 6 行，H14 一行，为已有而未绑定的 ledger、store 测试补 10 行。
- 91 个错误码族的落点：41 个加在已绑定测试、且测试断言该码的行上；20 个加在行文本点名该码、尚未绑定测试的 `planned` 行上；24 个由新的 ledger、store 行承载（含 `EmptyUndo`、`InvalidRevert`，由 `table_order` 的记录型 fixture 断言）；6 个由新的协议拒绝行承载。

### 覆盖按族计，触发条件不在检查内

- 多个触发条件都已断言：`NodeNotPlaced`（node、parent、dst）、`NodeChanged`（name、parent）、`NotADirectoryTarget`（parent、dst）、`BaseConflict`（RunBroken、GapBroken、AmbiguousSlide、MovedToTrash）、`SigningRefused` 与 `AliasNotAuthorized`（Revoked、LeaseExpired、NoGrant）、`InvalidAnchor`（NotInPast、NotAntichain、NotVisible）、`Unauthorized`（九个子码）。
- `StoreCorrupt`、`StoreStopped`、`DeviceKeyUnavailable` 在库测试里经辅助函数按 Rust 错误变体断言，不是按线上字符串。
- `Malformed` 有 41 个子码，矩阵只绑定了 `grantee`；32 个有未绑定的真实拒绝测试；`branch`、`author`、`intent`、`len`、`new_parent`、`target_author`、`target_intent`、`lease_term` 没有逐子码的真实拒绝断言，只有名字映射和线上收据示例。
- 矩阵绑定的测试里、经真实 IPC 实现还没有断言的（研究目录的 host 模型与 codec 示例、ledger 的 reader 测试已断言其中一部分）：`AssemblyBroken` 的 Gap、IdentityChanged、PartTooLarge、InvalidBase64；`CursorInvalid` 的 ScopeMismatch、NewGeneration、PrefixMismatch、AheadOfHead；`EndpointRefused` 里 ACL 以外的原因；`BindNotAllowed` 的 AlreadySent；普通 JSON-RPC 调用的 `MethodNotFound`。

### 待定

下一批（`docs/work/2-p6-rows.md`）把其中的 10 条行升为 `required`，并要求两张线上码表有 `ipc` 或 `cli` 行。下面是本批结束时的状态。

- 20 个族只靠 `planned` 行的文本认领，这比“测试断言该码才加键”宽。
- 10 条 ledger、store 行记为 `due = "P6"`，P6 的分工里还没有认领者。
- P5-6 的 undo、redo 行本批没动：`engine_redo_empty` 可以加 `InvalidRevert`，`engine_control_priority_target` 的文本点名了 `EmptyUndo` 和 `InvalidRevert`。
- 闸门与工作项的配对（Gate map 的第二列）不检查。
- 两张线上错误码表的义务不限 `surface`：26 个码没有任何 `ipc` 或 `cli` 行带它的键。要收紧就得加键或加行，改变这项检查的含义，本批不做。
- 覆盖按族计：删掉某个子码唯一的一行，只要族里还有别的行，lint 发现不了。

### 多余的 `inputs`

删掉 421 处声明（183 行，7 个向量文件）。lint 只在扫描器已经记下该文件时报告，所以单独删掉这些声明，不会让任何行的指纹丢掉这些文件。实现方另取四个样本行（`model_command_vectors`、`crdt_text_differential`、`store_resend`、`engine_view_cache_equivalence`），在副本上把 7 个文件各改一个字节：指纹随之改变，恢复后复原。

### `kill` 缺陷（Linux 预演发现，改动前就有）

命令行超时用 `/bin/kill -KILL -<pgid>` 清理进程组。在 Ubuntu 24.04 的 procps-ng 4.0.4 上用 `strace` 看传给系统调用的参数（注入返回值，不真正发信号）：组号 5163 变成 `kill(-5)`，组号 15163 变成 `kill(-1)`，即向调用者有权发信号的全部进程（PID 1 和自己除外）发 SIGKILL。加 `--` 后两者都按整组号调用。另一项观察：不加 `--` 时，已有的超时测试在该系统上失败，超时的管道没有停下。macOS 的 `/bin/kill` 两种写法都接受。

### Linux 预演

Ubuntu 24.04 aarch64 容器，没有 git 身份，浅克隆，限 4 CPU，按工作流顺序执行 `tool`、`matrix` 两个 job。前三轮各暴露问题（`kill` 缺陷；测试用到 `HEAD^`；`tool` job 缺 `rg`），修复后全过：`check --lane pr` 为 203 行 `RAN PASS`、52 行 `planned`，约 21 分钟。末端代码 `38efe8387` 上又跑了一遍 `tool` job 的 fmt、clippy、测试和 `lint`，全过。x86_64 归档的摘要与固定值一致。合并推送后，三个 job 在 GitHub 上首次运行即通过（run 50659197282，`push`，`33022114d`）：`gates` 约 12 分钟，`tool` 73 秒，`matrix` 约 17 分钟，x86_64 安装步骤和运行器随之覆盖。`pull_request` 事件下的合并引用 checkout 还没有跑过。

### 审查

| 轮次 | 对象 | 结论 | 主要发现与处置 |
| --- | --- | --- | --- |
| Codex（gpt-6.3-astra，max） | `cbb95e7fa` 与本节记录 | BLOCK：3 个阻断，都在超时清理里，改动前就有 | B1 组长被提前回收，进程组号可能已被复用：Codex 修（`28df076fb`，带测试和负对照）。B2 `child.kill()` 杀的是自己起的命令进程，是本意，不改。B3 `/bin/kill` 起不来时只杀直接子进程：改它要新依赖，写入 README。记录里说过头的句子已改 |
| 新开 Opus | `5f4ef0c31` 的其余部分 | 1 个阻断、2 项应修 | 阻断（`tool` job 在浅克隆、无 `rg` 时必然失败）已由预演先行修复（`c69566815`、`7e08426d2`）。应修一记为上面的待定；应修二：`ledger_fixture_outcomes` 的 outcome 点名各码，`store_open_refusals` 是同一个库的一串操作，保持一行 |
| 新开 Opus（窄） | `28df076fb` | PASS，无阻断；1 项应修 | 新测试只覆盖 stdout 一侧，漏查 stderr 的变异体能通过：补成两侧（`38efe8387`，该变异体现在失败）。合入前按停止规则签收 |
