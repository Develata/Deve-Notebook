> 历史记录。现行范围与状态见 [work/2-p6.md](../../work/2-p6.md)。

> Record. The second review of the P6 wire document, its examples and its checker (`b78fa3240..b1ad0065d`), by `codex-reviewer` (`gpt-6.3-astra`, max, read-only), 2026-12-20. BLOCKED: B2-01 to B2-08 are blockers, S2-01 to S2-09 should-fixes, N2-01 a suggestion. In Chinese, as the reviewer wrote it.

**BLOCKED。建议暂缓冻结 `deve.v1` 和启动 Part 1。**

第二轮修复确实消除了大量第一轮反例。我独立运行了全部 36 个带 `r1` 前缀的 controls，均命中了指定诊断。但新增的独立反例表明，checker 仍会接受违反已签署契约的结果，也会拒绝合法结果。B3 的内存上界论证仍然不成立。

已核实分支 `p6-0-wire`，HEAD 为 `b1ad0065decfc3b9cf10c277d3b762c9d9b88b53`。实际审查的是指定的 `b78fa3240..b1ad0065d`，共 10 个文件。全部实验只在内存中进行，审查前后工作区均干净。

下文使用以下文件缩写。

| 缩写 | 文件 |
|---|---|
| P、W | `docs/work/2-p6.md`、`docs/work/2-p6-wire.md` |
| S1、S2、P5 | `docs/work/2-s1.md`、`2-s2.md`、`2-p5.md` |
| F | `docs/research/2026-12-19-p6-host-ipc/review-wire-r1-fixes.md` |
| E、G、C | 同一研究目录下 `wire/examples.json`、`gen.py`、`check.py` |
| H、J、D、Z | 同目录 `host.py`、`wire.py`、`controls.py`、`sizes.rs` |

**全文中的「完整检查接受」表示修改输入后，`controls.report(inputs)` 调用完整 `check.run()` 返回 `None`。** 直接驱动 `Host` 的实验另行标明。

# 一、BLOCKER

## B2-01　BLOCKER — B3 的 staged size 仍未覆盖实际暂存内存

**依据** P:74、77–79、429，S2:1067–1072、1080–1088。  
**位置** W:1227–1242、1342–1351、1403–1411，F:20–24，Z:11–65，H:1384–1397。

**对于 B3 的两个问题，我的判断如下。**

| 问题 | 判断 |
|---|---|
| 给定完全相同的消息和分片，两端能否计算同一个数？ | 可以。应明确 insert 的文本也按 UTF-8 字节计一次。 |
| 该数是否已经证明是客户端 decoded storage 的上界？ | 没有。存在具体反例。 |

新公式正确修复了 delete 的枚举宽度、插入文本重复计费和分片依赖。独立检查得到空树快照 0、文档快照 234、含 emoji 的编辑提交 404，与现有生成器和模型一致。

剩余问题在于没有为每次暂存的固定状态提供计费。

**反例一。** E:644 `stream.open.empty-tree` 的 `count=0`、`parts=0`、`bytes="0"`。客户端仍需要保存正在装配的快照状态、版本的指纹和 ref，才能在下一条消息到达时完成验证。

**反例二。** 考虑一个拥有 65 个 heads、在当前 scope 内没有可见变化的提交。P:292 要求仍然发出 `commit.end`，W:1227 要求客户端补取所有 heads 后再安装。

此时公式只收取 \(65\times32=2080\) 字节。即使每个 ID 都使用无额外容量的连续内存，这 2080 字节也已经全部用完。客户端还需要保留提交的 cursor、版本信息、分页状态和暂存容器。W:1748 的 cursor 本身就有 219 个原始字节。

F:23 所说的单条消息预算只能解释解码期间的临时占用。消息释放后仍被持有的状态受 P:79 约束。文档也没有给出另一笔已经覆盖这些状态的固定预留。

Rust 官方 [`size_of`](https://doc.rust-lang.org/std/mem/fn.size_of.html) 定义的是数组中相邻元素的间距，包含对齐填充。它不能证明可达堆分配的总量。[`Vec` 的容量及分配保证](https://doc.rust-lang.org/std/vec/struct.Vec.html#guarantees) 也要求区分元素布局、容量和实际分配。Z 的替代类型测量只能支持其中一部分论证。

**影响** 合法客户端即使严格遵照 W 的计费算法，也无法据此证明满足 P6 的内存契约。Part 1 的 `size_of` 断言无法补足这个缺口。

**最小修复**

- 保留当前双方统一的载荷计费公式。
- 明确定义每个 active stream 和每次暂存的固定预留，覆盖版本、cursor、空容器、分页状态和暂存队列。也可以将这些费用加入公式。
- 明确各项费用的预留和释放时机，证明没有一段跨消息持有的存储失去预算。
- 增加零分片、65 heads 无可见变化、非 ASCII 插入、多个并行订阅的边界测试。

如果选择单独预留，可以保留现有多数 `bytes` 样例。

## B2-02　BLOCKER — signed entry 没有按最终 fixpoint 结算

**依据** S2:165、177–192，P:340，`crates/deve-ledger/src/store/settlement.rs:394–410,423–480`。  
**位置** H:838–878，E:241、252、257–258，W:1877、1882。

在 `store_G` 上构造一个请求，按顺序提交已有 fixture 中的两个合法 frame。

```text
[m1, c0]
```

`m1` 依赖 `c0`，`c0` 的依赖 `g1` 已在 store 中。我重新计算了请求 digest，再分别构造两个结果。

| 初始条件 | 提供给 checker 的结果 | 完整检查 |
|---|---|---|
| `store_G` | `waiting(count=0)` | 接受 |
| 先运行 `entry.submit.bad-dependency`，再提交上述请求 | `DependsOnRejectedRequest`，失败位置 0，重算回执指纹 | 接受 |

两种情况下都应由最终试算得到 `committed`。第二种情况下，`c0` 已由当前请求提供，显然不属于 S2:187 所说的请求外缺失依赖。

H:854–870 在首次遇到缺失依赖时立即记录 `wait` 或失败。后续 frame 到来后没有重新判断 parked op。甚至先进入 `elif wait`，随后才减去 `seen`，因此会返回空缺失集合的 `waiting`。

Rust 的 `Trial::judge` 明确在整个 trial 完成后重新读取 pending 状态。

**影响** checker 可以为同一个合法请求认可错误的持久化结果和恢复路径。

**最小修复** 保留每次 occurrence 的初始结果，在整个 trial 完成后重新判断 pending 状态，再处理外部依赖、`rejected_seen` 和拒绝优先级。补充 `[m1,c0]`、`[c0,m1]` 以及此前拒绝过 `c0` 的三个测试。暂时无法判断的组合必须明确拒绝建模。

## B2-03　BLOCKER — checker 重新引入已被 S1 删除的「command 全部为 new」

**依据** S1:679 的 U13、S2:848、1012–1015、1491(g)，`crates/deve-ledger/src/store/command.rs:322–325,508–516,556`。  
**位置** W:279–284，C:302–312，H:199–204、610–615、661–664，E:209。

独立反例使用 `anchor.create.at-t0`。

1. 执行原始命令。
2. 保留相同 base、grant、author、intent 和 payload，只换 `request_id`。
3. 第二个请求构造相同的 Anchor op，回执中标记 `new=false`，重新计算回执指纹。

S2:146 规定 `request_id` 不进入 digest。该 Anchor 的 parents 为空，auth_deps 由相同 grant 和 base 确定，因而构造出的 op 不变。

完整检查拒绝这个序列，诊断为 `an op admitted too early, or twice`。把同一合法回执单独作为 `request.status` 的 codec 结果，又被 C:312 拒绝。

```python
need(form == 2 or all(e["new"] for e in r["ops"]), ...)
```

这恰好恢复了 S1:679 明确删除的假设。Rust 命令结算路径保留 `Tag::Duplicate`。

**影响** Part 1 的正向测试会排斥合法 command receipt。后续模型还可能为纯重复操作错误推进提交位置。

**最小修复** 取消 command 的全局 `new=true` 断言。按已存储状态判断每个 occurrence，只有首次 admission 进入新 commit。保留针对特定已知新操作篡改 `new` 的负向控件。

## B2-04　BLOCKER — `stream.reset` 后仍可推送，同一连接还能同时装配两个快照

**依据** P:286–292，S2:1067–1072、1088–1091。  
**位置** W:1217–1227，H:1286–1348、1372–1381、1407–1425，E:610、630、632–636。

两组新增样例都通过了完整检查。

**反例一。** 在 `store_C7` 上，从合法的第 2 个提交位置 resume tree scope，设置 `snapshot_bytes=32`。

第 3 个提交 `c0` 的树变化超过预算，第 4 个提交 `t0` 没有树变化。模型产生并认可以下顺序。

```text
message 1    stream.reset(CursorInvalid:Evicted)
message 2    commit.end
```

H:1409 已设置 `ended=True`，但 H:1339–1341 继续遍历提交，`deliver` 和 `flush` 也没有阻止后续推送。直接违反 W:1225 的最后一条 push 规则。

**反例二。** 用 E:630 的 619 字节窗口发完 `snapshot.begin` 和 `snapshot.part`，第一条订阅的 `snapshot.end` 仍在等待信用。接着调用第二次 `stream.open`，提供第二个完整快照，完整检查接受。

P:291 允许第二次 `open` 立即回答，但要求其快照等待前一个结束。W:1226 对不同订阅没有固定顺序的表述遗漏了这个例外。

**影响** 客户端会面临已经终止的订阅再次产生安装边界，或者必须同时持有两组快照暂存状态。

**最小修复** 使 reset 成为不可逆终态，在 resume 循环中立即停止。连接维护一个快照装配名额，第二次 open 可以回答，快照推送必须等待。把两组序列加入 controls。

## B2-05　BLOCKER — 主机自身 key 的 bind 会改变已经确定的作者

**依据** P:239–240，S2:99–101。  
**位置** W:1190–1192，H:480–484、502–504、529–542，C:1046–1051，E:92–93。

直接驱动 `Host` 做了以下实验，使用现有 D2 的合法测试证明和 g4 fixture。

| 步骤 | 模型观察 |
|---|---|
| 空 store，host key 为 D2，完成 `hello` | 无 author |
| 另一条连接对应的 ledger delivery 加入 g4 | D2 现在拥有唯一作者 P |
| 原连接证明其自身 host key | 返回 author P |

P:240 明确要求保留 `hello` 时读到的 author，包括当时没有 author 的情形。

H:541 在 bind 成功时再次调用 `bound_author()`。C:1046–1051 的同 key 测试使用静态 store 和签名占位符，无法区分重新查询与维持初始作者。

**影响** 在两次调用之间发生授权变化时，会话的持久身份可能发生变化，随后命令的 `AuthorNotBound` 判断也会不同。

**最小修复** 保存 `hello` 确定的作者。绑定自身 key 时保持该值。加入两种授权变化方向的测试。

## B2-06　BLOCKER — B9 修复后的授权拒绝回执仍包含不可能的组合

**依据** S1:209、674，S2:814–832、1212–1213，W:1802、1878。  
**位置** G:722–745、815–819，E:268–270、301、303–304、580、584，C:290–299、931–942。

从实际 op body 解码并与向量交叉核对，得到以下矛盾。

| 样例 | 具体矛盾 |
|---|---|
| `receipt.wide-detail` | 回执的 creating key 为 D2，near-candidate 使用的 gH 却授权给 K |
| `receipt.SigningRefused:LeaseExpired` | gH 的 `lease_term=0`，详情却写入 `expires_at=1800000000` |
| `receipt.AliasNotAuthorized:LeaseExpired` | 同样给永不过期的 gH 写入过期时间 |
| `receipt.AliasNotAuthorized:Revoked` | 列出的 r1 实际撤销 g2，与 gH 无关 |

gH 的原始定义在 `docs/research/2026-12-15-p5-vectors/vectors.json:1198–1204`。r1 在 `docs/research/2026-11-24-b5-vectors/vectors.json:168–173`。本轮 E:580、584 自己也展示了这些关联。

另外，我把 E:268 的拒绝码改成 `SigningRefused:LeaseExpired`，保留原有 Revoked detail，重算全部相关指纹并同步两个分页调用。**完整检查接受。**

C:931–942 检查了分页长度和指纹，拼接完成后没有调用 `check_detail`。C:290–299 也没有核对 grant 自身的 grantee、lease 和 revocation 的真实目标。

**影响** 即使所有指纹完全正确，Part 1 仍会把不符合 S1 持久记录语义的组合当成合法样例。

**最小修复** 使用与 creating key 匹配的 grant、具有真实非零 lease 的过期 grant，以及确实指向该 grant 的 revocation。分页拼接后复用完整的 detail 校验，并对已知向量中的 ID 做关联检查。

## B2-07　BLOCKER — 读取续页允许 token 的版本与实际返回版本不同

**依据** P:217、257、262–265、269，S2:1499，W:714–721、1749、1753–1765。  
**位置** H:1041–1104，E:523–525、534。

修改 E:525 `tree.list.page-2.by-heads`。

- 将 `at.frontier` 从 `[m1]` 改成排序后的 `[t0,m1]`。
- 将 token 的 version fingerprint 改成该集合的指纹，保持原有合法位置，重新计算 checksum。
- 返回结果仍然只有 `[m1]` 作为 version。

**完整检查接受。**

H:1065 用调用者给出的 heads 验证 token。随后 H:1089–1091 又投影到 tree scope，实际结果使用投影后的 `[m1]`。

根据 S2:1499，这个 tree listing 的返回版本只能是树的 heads。合法第一页不可能为该 listing 产生绑定 `[t0,m1]` 的 token。

另一个直接模型实验中，E:572–573 两页历史记录可以通过 `C.split_pages()`，但把 E:573 的合法续页请求交给 `store_S` 上的 `Host.history_list`，却得到 `InvalidParams(page,Token)`。H:1152–1161 只生成了行首位置。

**影响** 同一个 checker 对版本绑定和 fragment 位置存在两套判定，可能接受错误拼页，也可能拒绝合法续页。

**最小修复** 将 token 的版本与该方法、scope 实际应返回的版本核对。统一历史、alias 等 fragment 的位置解析及验证，供回放与分页拼接共同使用。

## B2-08　BLOCKER — 测试 host 的 `hello` 明确报告不生效的限制

**依据** P:64，S2:906–917、981–986。  
**位置** W:1166–1174、1259、1815–1823，H:487–488、518–526，E:3–8、82、630、632–635。

S2:915 明确要求 `hello` 报告当前生效的数字。P:64 允许测试注入较小的限制。

W:1820 却明确规定测试覆盖 `assemblies_bytes`、`snapshot_bytes`、`window_min_bytes` 时，`hello` 的答案不变。

例如：

| 样例 | `hello` 声明 | 实际判定 |
|---|---:|---:|
| E:630 `stream.open.credit` | 最小窗口 2,097,152 | 619 成功 |
| E:632 `stream.reset.snapshot` | 快照限额 67,108,864 | 234 字节触发限额 233 的 reset |

此外 S2:64、917 要求每条连接获得新 challenge。H:468 在 host 初始化时读取固定 challenge，H:480–485 的新连接路径没有更新它。把同一 fixture 的成功 bind 放到两条连续新连接中，完整检查仍接受。

**影响** 实现若按 S2 正确报告当前限制，会与测试约定冲突。固定 challenge 还会掩盖跨连接的握手状态错误。

**最小修复** 让所有可注入限制来自同一个有效 `HostLimits`，`hello` 也使用它。测试可以使用确定性的逐连接 challenge 序列，并为每条连接提供对应证明。保留单个已发布向量需要的固定值。

# 二、SHOULD_FIX

## S2-01　SHOULD_FIX — `BuilderDefect` 的正例走不到 diff，错误与调用的关联检查仍然过弱

**依据** P5:677、777，S2:168、1496，W:316、1466–1469、1474。  
**位置** G:639–642，E:225、228、619，C:859–878。

E:228 使用 `input.splices`，声称返回 diff 的 `BuilderDefect`。

实际代码 `crates/deve-core/src/command/edit/mod.rs:86–101,325–331` 中，Splices 分支直接构造 changes 并返回 `Ok`，只有 Whole 分支调用 `diff_v1`。而当前产品的 Whole 又受 S2:1496 限制。

独立修改还发现：

| 修改 | 完整检查 |
|---|---|
| `row.ClockUnavailable` 改成合法 `entry.submit` 调用 | 接受 |
| `stream.resume.evicted` 改成 `repo.status` 调用 | 接受 |
| `fatal.idle` 的 Close 换成无对应 RPC 错误的 `BadSessionProof` | 接受 |

最后一种情况违反 S2:86 和 W:1663–1669。RFC 6455 只规定了 [WebSocket Close 状态码的含义](https://www.rfc-editor.org/rfc/rfc6455.html#section-7.4.1)，协议仍需自行验证关闭原因与前序事件的关系。

**影响** 已修复的数字和错误类型可以正确编解码，但对应的测试会把错误挂到不可能产生它的调用上。

**最小修复** 为环境错误维护允许的方法及必要条件。`BuilderDefect` 使用明确标注的 diff-enabled testkit 场景，或增加仅测试响应形状的类别。保留当前 Whole 的 `Unsupported`。

## S2-02　SHOULD_FIX — 分页回执可以绕过完整语义和指纹校验

**依据** S1:209–218，S2:187–192、982，W:246–254、276–277、1802、1878。  
**位置** C:179–190、224–249、302–325、931–942，E:289、299、306。

以下独立损坏均通过完整检查。

| 修改 | 违反的性质 |
|---|---|
| 删除 `receipt.TargetTrashed` 的 inline detail，改成 `detail_bytes="65537"`、全零 fingerprint，不提供分页 | 该树错误无法产生如此大的详情，也没有证据验证指纹 |
| 给 `TargetTrashed` 加入一个仍直接位于 ROOT 下的无关文档，重算指纹 | 两个节点不可能构成要求的损坏路径 |
| 将 signed entry 的 `failing.index` 改成 `4294967295`，重算指纹 | 16 MiB 请求甚至容不下这么多个最短 frame 长度字段 |

C:319–324 只在 detail inline 且 op 数量不超过 1024 时验证完整指纹。C:931 的分页逻辑又绑定到特定样例 ID。

**最小修复** 对每个需要分页的 codec receipt 强制提供可关联的完整材料，并统一验证。按 form 检查失败位置的可达范围。对树详情验证可从已知位置直接排除的路径矛盾。

## S2-03　SHOULD_FIX — S4 的进度规则已写入文档，checker 仍接受零进度 fragment

**依据** P:263–270，S2:1057–1058、1216，W:712–722、789、1763–1764。  
**位置** C:947–973、998–1008、1013–1032，E:559–560、589–590。

把 alias `draft` 的原始分片从 `dr`、`aft` 改成空字符串、`draft`。第一片仍然 `more=true`，token 指向同一行 offset 0，重算 checksum。

**完整检查接受。**

此外，在单文档 `view.get.page-1` 的结果中追加空 tree part 和一个不属于 scope 的空文档 part，完整检查也接受。C:998–1008 将空 part 展开为零个元素，丢失了 part 自身的信息。

还有一处文字冲突。W:712、714 要求每页都携带 version、续页都使用 at，但 W:1042–1057 的 alias 列表和 W:1083–1096 的 `frontier.heads` 没有这些字段。P:263–264 已明确区分两类读取。

**最小修复** 在展开前检查 fragment 的实际消耗、空 part 数量及 scope。将通用 version/at 规则限定到接受 `At` 的方法。

## S2-04　SHOULD_FIX — S6 的 LRU 和因容量截短页面没有被正确建模

**依据** P:72、77–79，W:152–154、1818、1842。  
**位置** H:549–562、1025–1032、1056–1060、1181–1199，E:511、576–578、581。

设置 `held_heads=2`，依次执行：

```text
注册 A = {t0}
tree.list 得到 B = {m1}
frontier.heads(A)
identity.grants 得到 C = {gH}
frontier.heads(A)
```

最后一次提供 `FrontierRefExpired`，完整检查接受。按照 W:152，前一次成功读取 A 已经使它变成最近使用的集合，被淘汰的应是 B。

H 的 `move_to_end` 只发生在 `hold()`，ref 查询没有更新顺序。

另一个直接模型实验先创建空 frontier 的 Anchor 和 `at-t0` 的 Anchor。listing version 有两个 heads，预算为两个 heads 时，第一页能容纳第一个 anchor，需要在第二个之前截断。H:1187 直接报告不支持这种截页。

还有一个未封闭的失败条件。`identity.grants` 即使过滤后没有任何 row，仍可能需要不同的 version 和 governance。两个集合不能同时持有时，W:154 应明确覆盖这个情况。

**最小修复** 所有成功的 ref 使用统一更新 LRU。先计算响应必需的集合，再逐行加入并生成第一个未发送位置的 token。补充空页的双版本失败规则。

## S2-05　SHOULD_FIX — S7 的 resume 初始 ACK 边界与零信用 reset 仍缺验证

**依据** P:287–291，S2:1080–1091。  
**位置** W:1218、1225、1295–1299，H:452–458、1432–1449，E:598–609、630–635。

W:1297 先允许从 resume 的 cursor 开始计算安装范围，随后又说首次消费 `snapshot.end` 之前没有可安装的 cursor。resume 永远没有 `snapshot.end`。

直接运行 E:612 的 resume，再发送 `consumed_message="0"` 和初始 cursor，模型返回成功。H:457 已经隐含选择了 message 0 对应 resume 的初始状态。

第一轮还要求提供信用耗尽后仍能收到 reset 的样例。E:630–631 覆盖了信用耗尽后 ACK，E:634–635 覆盖了提交超限，两者没有组合。后者仍使用 2 MiB 窗口。

**最小修复** 将「首次 snapshot.end 之前」限定为 `stream.open`，显式定义 resume 的 message 0。增加零信用且必须 reset 的连续样例，并明确无信用时允许执行的控制检查。

## S2-06　SHOULD_FIX — EndpointRefused 仍遗漏旧 socket 在检查期间发生替换的情形

**依据** P:103–110、154。  
**位置** W:1702–1730，F:16，C:656–657、896–911，E:663–665。

E:663 的路径已经实际解码确认是 104 字节，第一轮长度错误已修复。

剩余反例是旧 socket 的连接得到 `ECONNREFUSED`，随后重新检查设备号和 inode 时，发现名称现在指向另一个同用户拥有的 socket。两次检查本身都成功。

P:109 要求不得继续删除。W:1717 的 `NameInUse` 没有明确覆盖身份改变，W:1718 的 `Io` 又要求系统调用失败。

checker 还有两个直接缺口。把 `NameInUse` 的完整 socket 路径改成 `/`，或者把 W:1728 的 TooLong remedy 留空，完整检查均接受。

**最小修复** 将检查后名称身份发生改变明确列入 `NameInUse`，保留文件。验证非空 remedy，并在需要 socket 全路径的 reason 下核对名称结构。

## S2-07　SHOULD_FIX — W22 的编号耗尽和 assembly 期限没有可执行状态

**依据** S2:976–985，P:244，W:503、514、520、1216、1499、1856。  
**位置** H:897–912、914–948、1273–1280。

直接把模型的上传计数器置于 `u32::MAX-1`，得到：

```text
最后一次新 begin     upload_id = 4294967295
相同描述的重试       upload_id = 4294967295
abort 后再次 begin   upload_id = 4294967296
```

最后一个值无法编码为 W 的 `u32`。订阅编号也没有相应耗尽检查。

此外，assembly 状态没有创建时刻或 deadline。W 已经写清 60 秒和重试不延长期限，但模型不能验证它们。

**最小修复** 先处理相同描述的重试，再在分配新编号前检查耗尽。使用可注入的单调时钟覆盖过期、重复 begin 和重复 part。无需实际等待 60 秒或执行 \(2^{32}\) 次调用。

## S2-08　SHOULD_FIX — V1 的 `u64` 字段已修正，但超宽回退路径仍先执行 `u32` 编码

**依据** P:250、272–278，W:147–150、234–240。  
**位置** H:188–189、444–445、549–554、621–630。

`Unavailable.count` 已正确改成 `u64`。但 H:552 在检查预算前就对所有集合调用 `fingerprint`，最终执行 `u32(len(ids))`。

我用仅实现长度的内存替身表示 \(2^{32}\) 个 heads，预算只允许两个 heads。直接调用 `Host.hold()` 得到：

```text
'I' format requires 0 <= number <= 4294967295
```

这只是编码路径的边界实验，没有分配真实的超大集合。它已经说明模型无法按 P:276 保证超宽情况下仍返回 receipt。

**最小修复** 在生成任何 `Version` 指纹前，先做宽度和可表示性检查。超宽 next base 直接返回 `unavailable` 的 `u64` count。读取路径使用 `ResourceExhausted:Versions`。

## S2-09　SHOULD_FIX — B10 的 coverage 和 sweep 声明仍然过强

**依据** P:340，S2:947–954，W:1874–1886，F:18。  
**位置** J:447–451，C:609–657、1054–1104、1235–1236，D:781–817、820–864、919–933、995–1014。

以下均为独立执行的完整检查。

| 损坏内容 | 结果 |
|---|---|
| E:170 的 `Zh==` 改为 `====` | 接受，仍计为非零 pad bits 覆盖 |
| W:1168 的 `part_bytes` 从 262,144 改成 3 | 接受 |
| W:1237 删除 insert 的文本费用 | 接受 |
| W:1728 的 TooLong remedy 留空 | 接受 |
| W:1744 的 token domain tag 拼错 | 接受 |
| 给 host 样例加入未定义的预算名称 | 接受 |

[RFC 4648 §3.5](https://www.rfc-editor.org/rfc/rfc4648.html#section-3.5) 和 [§4](https://www.rfc-editor.org/rfc/rfc4648.html#section-4) 区分未使用的 pad bits 与 padding 结构。`====` 根本没有携带数据的 sextet。J:451 仅根据长度是否为 4 的倍数区分这两类失败。

另外，`--sweep` 的量词与实现不一致。

- D:795 只递归检查数组前四项和最后一项。我确认 E:584 有六行，`rows[4]` 没有任何叶子变异。
- D:931 跳过首列表头为 `#` 的表，包括 choices。
- D:840–863 使用局部比较和部分分页检查，未对每项变异执行完整 coverage。
- D:1003–1005 将 host 输入区域所有漏检统一计为得到相同答案。
- C:1235–1236 没有读取 P6 或 S1 正文，部分常量依赖手抄值。C:650 还只提取 staged size 行开头的数字。

**影响** 已报告的 43,569 和 2,182 次变异说明这组变异运行过，无法支持「每个值、每行都受到独立检查」以及「实际触发了对应拒绝规则」的总体声明。

**最小修复** 精确描述 sweep 的变异集合和抽样策略。对签署常量、公式中的变量项、错误分类和 remedy 增加语义检查。将解析异常与命中指定规则分开统计。重要漏检使用完整 `run()` 回归。

# 三、NICE_TO_HAVE

## N2-01　NICE_TO_HAVE — W19 对 `serde_json` 深度限制的理由需要更精确

**依据** P:428，W:51、1853，`Cargo.lock:1610–1611`。  
**位置** J:103–112、157–163、457–467。

独立测试 9,000 位整数及 1,100 层数组，均得到了预期拒绝，没有产生第一轮的 Python 异常。S9 的原问题已修复。

但 W19 所说「这是 `serde_json` 自己的限制」容易让 Part 1 误以为任意解码路径都会自动保证 127 层。

锁定版本 `serde_json 1.0.154` 的[普通递归检查](https://docs.rs/serde_json/1.0.154/src/serde_json/de.rs.html#1372-1382)与 [`RawValue` 读取路径](https://docs.rs/serde_json/1.0.154/src/serde_json/de.rs.html#1284-1293)不同，后者调用[迭代式 `ignore_value`](https://docs.rs/serde_json/1.0.154/src/serde_json/de.rs.html#1102-1180)。[RFC 8259 §9](https://www.rfc-editor.org/rfc/rfc8259.html#section-9) 允许协议规定解析资源上限。

**最小修复** 保留 127 的协议选择，要求所有解析路径统一验证，包括 RawValue 和被忽略的嵌套字段。

# 四、第一轮逐项复核

状态综合考虑文档、样例、checker 三者。`partly` 表示原问题已有实质修复，但仍存在相关遗漏或新反例。

| 第一轮 | 状态 | 本轮核验 |
|---|---|---|
| B1 | resolved | W:498–514、1452–1457，H:926–948，E:396–408、495。每片位置、超额、短片及销毁规则一致。编号耗尽另见 S2-07。 |
| B2 | partly | W:1219–1227、1491，E:632–636。已能表达失败及 ref 过期恢复，reset 终态和串行快照仍错误。见 B2-04。 |
| B3 | partly | W:1228–1242，Z:11–65，G:1351–1364，H:1384–1397。统一载荷公式成立，总分配上界未成立。见 B2-01。 |
| B4 | partly | W:57–67、1192，E:95–103，H:490–494、529–542。三个调用集合正确，绑定自身 key 会重新读取作者。见 B2-05。 |
| B5 | partly | W:1668–1672，E:229–236，C:808–814。恢复语义及 fatal cause 已修复，裸 Close 的前置条件仍缺检查。见 S2-01。 |
| B6 | resolved | W:658、1461，E:262，H:986–993。`RequestConflict` 保留稳定名称及 result 形式。 |
| B7 | partly | W:1469、1848，E:228，G:641–642，C:864。数字和错误边界已修复，正例走不到 diff。见 S2-01。 |
| B8 | partly | W:1702–1730，E:658–665，C:896–911。104 字节路径已核实，名称替换和 remedy 校验仍有缺口。见 S2-06。 |
| B9 | partly | E:207、268–270、289–306、572–584，C:179–190、224–325。原六组反例已有修正，授权详情和回执关联仍有不可能组合。见 B2-06、S2-02。 |
| B10 | partly | W:1874–1886，C:411–493、712–744，D:124–730。36 个 `r1` 控件均命中，新增结算、流、分页及覆盖反例仍通过。见 B2-02 至 B2-07、S2-09。 |
| S1 | resolved | W:28、90–96、316，J:396–435、477–498，E:84–87、154–162、395。原有字段优先级、choice、PartData 分歧消除。 |
| S2 | resolved | W:105–112、513，J:645–714，H:966–971，E:430–480。方法判定晚于完整 header，长度、集合顺序及重编码检查与 Rust 对齐。 |
| S3 | partly | H:897–983，E:413–416、481–489、513–519。原三个合法序列得到覆盖，期限状态仍缺失。见 S2-07。 |
| S4 | partly | W:712–723、789、1763–1764，E:521、552、555、566、575、589–590。空 listing 和进度规则已写明，空 fragment 仍能通过。见 S2-03。 |
| S5 | partly | W:715–721、771、1753–1765，E:525、534、546、573。inclusive-next 和 adapter 责任已明确，模型版本绑定及片内位置仍错误。见 B2-07。 |
| S6 | partly | W:152–154、1842，H:549–562、1181–1199，E:557–558、576。多 ref 同时持有已有规则，LRU 与容量截页未闭合。见 S2-04。 |
| S7 | partly | W:1225–1226、1293–1299，E:598–609、625–635。window clamp 和总额拒绝已区分，终止、resume ACK 和零信用 reset 仍有缺口。见 B2-04、S2-05。 |
| S8 | resolved | W:1081、1855，E:589–590。超长 alias 通过列表查找的行为已明确，没有额外引入名称上限。 |
| S9 | resolved | W:20、51、1853，J:93–112、457–467，E:118–119、152–153、158。新增超长整数和深层输入验证通过。见 N2-01 的实现提示。 |
| S10 | partly | W:1810–1825，C:423–440，G:1405–1410，E:616、618。预置、重连、已完成 ID 复用和 generation/prefix 已改善，实际限制与 challenge 仍不一致。见 B2-08。 |
| N1 | resolved | W:1769–1793，C:1152–1155、1169–1193。已区分构造上界与精确值，`view.inclusion` 使用同一调用的 ID 长度。 |
| V1 | partly | W:240、670、1750，E:207、488、589–590，C:1146–1149。三个字段都已扩大为 `u64`，超宽 next base 回退前仍会先编码 `u32`。见 S2-08。 |

# Verdict

**BLOCKED**

优先处理 B3 的实际内存覆盖、试算与重复操作语义、流终态、会话作者、授权回执、续页版本绑定以及测试限制的一致性。上述问题均有已签署契约或现有 Rust 代码作为依据，不依赖 W1–W25 的最终选择。

# Not checked

- 按要求没有重复第一轮已核实且未改变的 digest、OpId、delivery fingerprint 和尺寸计算。
- 没有编译 `sizes.rs`，没有进行真实分配量、macOS/Linux 布局或 768 MB 工作负载测量。
- 没有重新运行全部 120 个 controls 和完整 sweep。独立执行了原始完整 checker、36 个 `r1` 控件及本文所述新增内存实验。
- 没有实际创建超过 \(2^{32}\) 个 heads 的仓库。相应实验只验证长度处理与编码顺序。
- 没有运行真实 host、真实 IPC、崩溃恢复或并发压力测试。V2 仍属于后续实施阶段。
- 没有将 owner 待决选择、V3 文档修订及 acceptance rows 的延期计为发现。
- 没有修改文件或创建提交。
