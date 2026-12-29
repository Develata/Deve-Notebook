# 第一批改动说明　让读取、撤销和续读用同一个提案头集合

[重构方案](README.md) · [初测](checks.md) · [签名历史和读预算](projection.md) · [筛选实现比较](screen.md) · 尚未修改产品

**目标可以独立验收。** 给定同一次提交结束时的原始头，打开提案、把订阅恢复到该点、以该点为完整基线生成普通 Undo，都应使用相同的回放头。复用已有规则，删除两处实现中重复的一处。首批只处理 v1。它不能让提案停止跟随 MAIN，也不能阻止读半个撤销。

## 从这个例子开始

同一篇文档有一个已签插入 p，写下「仍」。MAIN 在 p 前面插入「甲」，操作名 m。在提案 B 也插入「甲」，操作名 q。两者的文本父项都是 p。q 还把 m 列为 `auth_deps`，从而在授权过去里能找到写作所需的证据。记 R 为沿同一目标的 `parents` 可达，L 为再允许沿 `auth_deps` 可达。对这个例子，q 包含 m 的 L 过去和 m 自身，沿 R 到不了 m。

| 检查点 | 预期值 | 会抓到的错误 |
|---|---|---|
| 只有 m 时，读 B、MAIN、B 三个槽 | `{m}, {m}, {m}` | 不恰当地把提案固定在创建时 |
| 再接纳 q，旧位置前进一步，与在新位置冷开比较 | `{m,q}, {m}, {m,q}` | 用 L 去掉 m 或只更新首个同名槽 |
| 用 `{q}` 指定版本，在 B 撤销 m 的意图 | 读到「甲甲仍」。新控制 u 的父集恰为 `{m,q}` | 把命令的版本头原样用作文本父项 |
| u 接纳后再比较三槽 | `{u}, {m}, {u}` | 简单并集留下已受覆盖的 m |
| 关库重开 | B 顶端「甲仍」。B 的旧版 `{q}` 仍为「甲甲仍」 | 用当前头回答过去 |

[这个用例已经用两种签名输入跑通](probe.rs#L113)。m 来自普通命令，q 由研究程序构造并签名，走 peer 接收入口。u 的父集读自已接纳的原件。首批将这条历史作为回归加入 [Core 的控制测试](../../../../crates/deve-core/tests/commands/control/branches.rs)，沿用那里的签名夹具。不要让测试依赖研究目录，保留 [Ledger 的独立图模型](../../../../crates/deve-ledger/tests/delivery_read.rs#L124) 作另一条判据。

## 改哪几处

仅在 `crates/deve-ledger/src/store/` 内部合并规则。无需新 crate、特性开关、表、公开 API 或常驻索引。

| 调用处 | 当前做法 | 改后仍由调用处负责 |
|---|---|---|
| [CommandCut::heads](../../../../crates/deve-ledger/src/store/command_cut.rs#L428) 和 [ReadCut::heads](../../../../crates/deve-ledger/src/store/reader.rs#L433) | 已共用 [branch_heads](../../../../crates/deve-ledger/src/store/command_cut.rs#L655) | 在自己的事务读 `Tab::Heads`。MAIN 直接返回。写路径保留计数与失败传播 |
| [heads_at](../../../../crates/deve-ledger/src/store/commits/delivery.rs#L28) | 从指定投递位置还原原始头，再手写一遍相同筛选 | 验证位置、恢复原始行、管理受影响的槽及重复槽的复用。仓库治理无视图，MAIN 直接返回 |
| [advance_delivery](../../../../crates/deve-ledger/src/store/commits/delivery.rs#L275) | 按整行增量删父、添子，读成功才换缓存 | **不改**。保留独立的快速算法，用前两条路径交叉检查。它依赖 v1 的可见集合对父边封闭 |

共享函数的语义是 `proposal_heads ∪ {m ∈ main_heads | 不存在覆盖 m 的 proposal_head}`，覆盖只查 `Index::R`。限同一目标、同一版本、非 MAIN 提案。这个简化依赖 [v1 对父项分支的检查](../../../../crates/deve-ledger/src/views.rs#L55)，MAIN 无法沿父边反过来压掉提案头。不能照搬到有采纳、显式导入或固定 fork 的规则。

建议放在现有 `store::command_cut` 的 `branch_heads` 旁，限 `pub(super)`。输入为可重取的提案头迭代器、一次 MAIN 迭代和可失败的 `covers_r(proposal, main)`。再传入一个 `FnMut(OpId)`，只把未覆盖的 MAIN 头写入调用者的局部结果。筛选函数本身返回 `Result<()>`。`branch_heads` 继续返回 `Result<Frontier>`，`heads_at` 将该组的 `Frontier` 放进槽向量，最后返回 `Result<DeliveryHeads>`。借用同步结束，不延长读事务，不收集任何操作正文。用一个返回迭代器的小闭包重取提案头即可，[Frontier::iter](../../../../crates/deve-model/src/frontier.rs#L37) 没有对外承诺迭代器可克隆。

1. 先收集本提案的头。按原顺序逐个查 MAIN 头，对每个 m 从头扫描提案头，首次命中就跳过 m。探测报错立即返回，丢弃局部结果。保持顺序，避免改变发生 I/O 故障时先被观察到的错误。
2. 让两处都调用此函数，删除各自的嵌套筛选。保留原始头恢复、重复槽和 MAIN 快路。按[研究实现 A](screen.rs#L15)只合并筛选循环。普通读取和命令继续用 `BTreeSet`，投递用 `Vec`。写入闭包只修改私有局部结果，整个筛选成功后才可返回、换缓存或发布。共用单个 `Vec` 的候选在[扩容对照](screen.md)中有峰值回退。
3. 对 a 个提案头、b 个 MAIN 头，覆盖探测至多 ab 次。a 或 b 为空时零次。不要把任一路改成扫描所有旧操作。记录对照前后的覆盖探测数、读行数、临时分配峰值和投递缓存计费。拒绝新增持久状态、全历史扫描和重复槽的重复探测。[改前实测](projection.md)已覆盖空集、至多 64 × 64 头、五个重复槽和两层探测次序。改后复跑同一输入。

## 验收与停止条件

**先加测试，再改生产函数。** 对上述历史断言精确 ID 和字节，保留重开检查。对现有生成器增加孤立的证据边，逐提交比较读路径、投递冷开、增量和手写图模型。覆盖空集、两个并发 MAIN 头只覆盖一个、不同文档、兄弟提案、重复槽、链接跨目标、旧位置失效和损坏行。用会在第 k 次探测返回错误的闭包覆盖首项、中间和末项，核对没有部分结果。保留 [缺失接纳行时的投递位置](../../../../crates/deve-ledger/tests/delivery_read.rs#L604) 和 [视图失败后的通知](../../../../crates/deve-core/tests/views/commits.rs#L412) 检查。

在仓库根运行以下快速回归。最后一条另加 `--release` 复跑一次，覆盖 4,097 个签名头的用例。新增测试仍属于这些测试目标。先后两次固定工具链和数据。补丁引入后，在临时副本把 R 换成 L、把条件换成无条件并集、忽略第二个重复槽，各自必须让对应断言失败。这里列的是产品补丁的负控，与[首轮修改测试预期的负控](checks.md)分开。

```sh
cargo test --locked --offline -p deve-ledger --features store --test delivery_read
cargo test --locked --offline -p deve-core --test commands -- control::
cargo test --locked --offline -p deve-core --test views -- commits::
cargo test --locked --offline -p deve-core --test oracle_commands -- control::
python3 -B docs/research/2026-12-30-patch-algebra/refactor/check.py
```

保护现有矩阵的 `engine_branch_view_closure`、`engine_three_branch_commit`、`engine_undo_intent`、`engine_redo_ops`、`engine_next_base_resend`。新纯内部测试按 [D86](../../../acceptance/README.md) 走 workspace。实施时在正式工作项记录改变的文件和门结果，按 [D77](../../../../AGENTS.md) 跑全套、受影响的 release 重测与跨模型审查。首批不关闭任何未来行。

**回退边界。** 任一路精确头集、拒绝顺序、签名正文、回执、读预算或能见事件改变就暂停这一批，撤回函数提取并保留有用回归。没有迁移和降级步骤。下一批只有在需要改变可见规则时才扩展此处。
