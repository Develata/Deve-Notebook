# 验收矩阵第 1–2 批：独立审查记录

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
