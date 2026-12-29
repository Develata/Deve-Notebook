# 验证记录　当前实现能做到哪一步

2026-12-30 · [重构方案](README.md) · [第一批](first-change.md) · [追加的版本、故障与成本对照](projection.md)

**首轮八项研究用例通过，五个错误假设分别被对应断言抓到。** 另有 321 项现有产品测试通过，3 项大型测试未执行。研究用例验证 v1 实际允许什么，其中包括能读到半次撤销。达到新设计时需要另加一组相反的断言，并保留 v1 的历史解释。

## 输入和复算

在 `codex/adoption-spec` 的 `b5e709d8c` 上加研究文件。对照本机 `main` 的 `ec8b84a52`。两者的 `crates` 树均为 `f7f0ebf5c`，`apps` 树均为 `c6faf9797`。工具、锁文件和验收矩阵也无差异。后者在共同祖先上增加 D176 记录。首轮提交为 `b0de3bc5a`，后继版本已加入[投影对照](projection.md)和[两种筛选实现](screen.md)。下表和首轮负控只记录当时的范围，当前脚本含[审查后的追加检查](projection.md#复跑与边界)。本机 Darwin 27.3.0 arm64，Rust 与 Cargo 1.97.0，Python 3.13.18。以下命令在仓库根运行，需要锁定的工具链和已缓存依赖。

```sh
python3 -B docs/research/2026-12-30-patch-algebra/refactor/check.py
```

[脚本](check.py)在本目录的临时子目录编译锁定的 `deve-core/testkit`，取同一次编译的 Core、Ledger、Model 库。先用 rustfmt 和 Clippy 的 `-Dwarnings` 检查独立试验，再执行 Rust 测试，退出清理。不修改工作区清单。每例从 [B5 的 g1](../../2026-11-24-b5-vectors/vectors.json) 和 [P5 的 gH](../../2026-12-15-p5-vectors/vectors.json) 正文开始，核对 OpId，用公开夹具的根密钥签署。两库用不同目录和同一个仓库身份。[请求和读取](fixture.rs#L84)经过 Engine，接纳走 [peer 写入入口](fixture.rs#L191)。没有模拟签名成功或替换存储判据。

### 一笔撤销的两种切法

[传输实验](transfer.rs#L99)把建文档和写「仍」放在同一意图。A 用一次 `undo.intent` 生成两项，再用一次 `redo.ops` 点名它们。每次核对本机订阅只取到一个包含两项的事件。B 在没有其他写入时依次读目录和按 ID 读正文。表中的“无”表示该节点没有目录位置，原件仍在。

| 接收条件 | B 只接纳第一项撤销后 | B 只接纳第一项重做后 |
|---|---|---|
| `split_offer`，每页上限一项，先到目录 | 无，正文「仍」 | 有，正文空 |
| `split_inside_one_offer`，同一页选中两项，写入上限一项 | 无，正文「仍」 | 有，正文空 |
| `reversed_intake`，颠倒选中的两份原件，先到正文 | 有，正文空 | 无，正文「仍」 |
| `single_transaction_still_allows_partial_history`，同一次提交收齐 | 当前视图已全撤，指定历史可选上面两种中间态 | 当前视图已全恢复，指定历史也可分别选中间态 |

供给与选择使用 [Frozen、Source、Receiver](transfer.rs#L23) 及 [Offers、Want、Part](transfer.rs#L45)。先据接收端的实际 Want 跳过已持有的项。整页无须发送时校验无 Part，继续取页。选中项的原件与声明的 ID 逐一比对。反序是研究驱动器在接收入口主动换序，其他顺序从实际选择得到。用帧数限定分批，去掉时间抖动。

前三种条件在第一个提交后核对事件、热读、关库重开、重复投递没有新提交。再进行一次全新比较，补足另一项，重开检查目录和文字一致，从 A 向 B 比较已无待发项。每种条件都读完整头，再分别读两种部分头。第四种条件额外为每种部分头签署 [Anchor](transfer.rs#L192)，两次动作共四个。结束后关库重开，四个锚点仍各自重现部分结果，顶端保持全恢复。

**为何锚点重要。** 以上一完整版本加其中一个新控制，再取 L 极大元，得到合法 v1 头集。另一个控制没有成为它的必要依赖。接收端把两项恰好放在同一事务，也不会改变已经签名的依赖关系。若新规则允许相同的构造，历史列表、fork 和恢复就还可以从半次决定出发。

### 另四项

| 用例及操作 | 独立观察 |
|---|---|
| [用户与 Agent 共享意图号 102](probe.rs#L47)。另发具名 Agent 授权，主机持其测试密钥。用户明确点名两种作者做撤销和重做 | 定向撤下「仍」后重开仍有附录。重做并重开，Agent 的文本片段指向原始插入 ID。没有测试自动推断最近任务 |
| [回执相同与另起一次](probe.rs#L95)。主机已提交，试验分别原样重发或以新身份和新意图再撤一次，然后只重做刚取得的撤销 | 原样重发得到原回执，重做恢复「仍」。再签一次产生第二个控制，重做后仍为空。这里保留第一次回执作真值，未实际断网 |
| [授权边与文本父边](probe.rs#L119)。同一文档两个同字插入，提案仅经证据边知道另一个，再从提案撤销 MAIN 的那一笔 | 接纳前后比较冷开、前进、读事务与普通 Undo 生成的父项。两个「甲」保留不同身份。详见[第一批](first-change.md) |
| [提案与历史](probe.rs#L186)。提案撤销后，MAIN 又写「甲」 | 重开后固定历史为空，当前提案为「甲」，MAIN 为「甲仍」。没有把读旧版本计作已经实现 fork |

**故意改变五处输入或期望。** 在一次性研究副本中，把目标作者改回用户、期待第二次新撤销也能一次重做干净、把提案顶端期望改为空、只保留 L 极大头 q、要求 Anchor 的正文存在性与目录一致。原程序八项通过，改后恰好这五项失败，三个拆分接收对照仍通过。初次只验证了三处变动，修改提案断言时匹配串未命中。修正并加入作者对照后复跑，按失败测试名与实际值核对。没有修改产品来制造失败。

**调试记录。** gH 向量没有现成签名，初版在载入时停止。随后使用夹具密钥签署验证过 ID 的正文。初版对“每页都等于待收帧”的假设也不成立，四个传输用例第一次运行均失败。修正为核对 Want 实选项后，两种页宽和反序均已通过。上述最终结果来自空构建目录。

## 现有测试的基线

两批均用临时构建目录，最多四个并行编译任务，禁用增量编译。表中是 `cargo test -q --offline --locked` 后的参数。按测试二进制及过滤条件计数，未选中的用例不计。

| 参数 | 通过 | 忽略 |
|---|---:|---:|
| `-p deve-core --test commands -- control:: settle:: agent::` | 50 | 0 |
| `-p deve-core --test oracle_commands -- control::` | 4 | 0 |
| `-p deve-core --lib -- sync::` | 70 | 1 |
| `-p deve-ledger --features store --test command` | 104 | 2 |
| `-p deve-ledger --features store --test store_reference -- settlement::` | 32 | 0 |
| `-p deve-editor --test replay -- undo redo` | 16 | 0 |
| `-p deve-client --lib -- identity:: submission:: proof:: policy::` | 16 | 0 |
| `-p deve-ledger --features store --test delivery_read` | 9 | 0 |
| `-p deve-core --test views -- commits::` | 20 | 0 |

三项是 [sync_large_originals](../../../../crates/deve-core/src/sync/tests/exchange.rs#L363)、[百万次拼接的拒绝详情](../../../../crates/deve-ledger/tests/command/details.rs#L565) 和[百万次插入的回执分页](../../../../crates/deve-ledger/tests/command/details.rs#L638)。本轮没有变更产品 crate，未运行这三项 release 测试。`cargo fmt --all --check` 通过。`cargo run -q --offline --locked --manifest-path tools/acceptance/Cargo.toml -- lint` 报告 51 planned、662 required、0 conditional，只验证了矩阵格式。

## 真正实施时要补的外部验收

以下是待验的用户承诺，参考行号见[矩阵](../../../acceptance/flows.toml)。这里未增加或关闭行。每个已批准的新增行为按实际表面拆行，保留失败输入、界面结果和独立持久化读回。已有行只覆盖它们原来陈述的承诺。

| 表面与已有参照 | 新验收应执行的动作和读回 | 负控 |
|---|---|---|
| IPC、编辑器与桌面，`editor_adapter_concurrent_typing`、`editor_adapter_lost_answer` | 两窗口混写，分别按普通、Agent、整段和部分重做。丢答、重新连接、再输入、重开。比较每屏、剩余按钮、历史 ID 与冷读 | 用首个回执项代替整组，或让迟到确认清掉新输入 |
| CLI、MCP，`mcp_agent_author`、`mcp_repeated_call_once` | 分别以有独立身份和只有用户身份的输入预览。跨文档同键、隐藏目标、只含控制的采纳和撤权重试。核对授权、原身份、实际范围、无重复提交 | 用当前密钥推断作者、漏一篇或让只持 OWN 的人解除受保护决定 |
| 两个 store 和真实 WS peer，`sync_adoption`、`sync_upgrade` | 在每一片后中断、重连、复用旧页、交替换源。分别检查旧视图、完整新视图、订阅、Anchor、版本引用、fork、备份重放 | 刻意允许一项成为独立历史头。必须在显式版本读取和签署锚点时都被发现 |
| 重建、5b 和 `serve_budget` | 在各发布边界杀进程，重开查原请求。跨文档缺证据、恢复旧起点、重建后逐项比对。按原负载记录内存、临时盘、传输量与等待时间 | 先写成功回执、沿用别的线的见证或用缺件当作空集合 |

本轮没有运行工作区全部门、真实 IPC 或 MCP 旅程、网络握手、实际掉电、512 MB 容量试验或新版跨模型审查。研究试验中的订阅使用 testkit，关库重开是正常关闭后的重读。两个同进程 store 不代表两台设备。没有 v2 产品准入、整组原子发布、固定分支写入或 5b 删除实现。
