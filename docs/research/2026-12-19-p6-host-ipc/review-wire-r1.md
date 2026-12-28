> 历史记录。现行范围与状态见 [work/2-p6.md](../../work/2-p6.md)。

> Record. Review of the P6 wire document, its examples and its checker, first draft (`b78fa3240`), by `codex-reviewer` (`gpt-6.3-astra`, max, read-only), 2026-12-20. BLOCK: B1 to B10 are blockers, S1 to S10 should-fixes, N1 a suggestion, V1 to V3 need verification. In Chinese, as the reviewer wrote it.

# 审查结论

**BLOCKED。建议暂缓签署 `deve.v1`，也暂缓以这份文档为依据冻结 Part 1 的类型。**

我发现了已签署契约冲突、无法完整表达的状态转换，以及能通过 checker 的错误样例。最重要的三个问题是分片装配没有完整的容量保护规则、流订阅成功后存在无法表达的失败，以及 checker 将若干违反契约的结果判为合法。

已核实审查基线：

- 分支 `p6-0-wire`，HEAD `b78fa324028fcc26c43aaca68a1f8fa9ecf4b22e`
- `main` 为 `4301f16630225dc125a7c397e3e044ec59b11123`
- 差异恰好是指定的四个新增文件，共 5,003 行
- 实际有 225 个 `host` 和 173 个 `codec` 样例
- 全程只读，损坏输入实验仅在内存中进行，结束时工作区仍干净

下文采用以下文件简称，数字均为实际文件行号。

| 简称 | 文件 |
|---|---|
| W | `docs/work/2-p6-wire.md` |
| C | `docs/research/2026-12-19-p6-host-ipc/wire/check.py` |
| G | 同目录 `gen.py` |
| E | 同目录 `examples.json` |
| P | `docs/work/2-p6.md` |
| S2、S1、P5 | `docs/work/2-s2.md`、`2-s1.md`、`2-p5.md` |
| B5 | `docs/work/1b-b5.md` |

# 一、BLOCKER

### B1 — Multipart 装配接受超出声明的分片，缺少保持预算的状态转换

**依据** P:71、77–80、95、243–245，S2:976–986、995–1003。  
**位置** W:485–492、1406–1411，C:1030–1079。

装配器在 `begin` 记录了 `total` 和 `n`，但接收分片时，只要 `index == len(parts)` 且单片不超过 256 KiB，就追加该片。没有检查声明的总片数，没有检查累计 payload 是否超过预留量。

我把 E:323 的重复分片改成第二个顺序分片。此前 E:318–319 已声明总长 203 字节、总共一片，并已收完。将返回值改为 `received: 2` 后，**整个 `run()` 仍通过**。

另一个独立反例是声明 262,145 字节，两片分别发 1 和 262,144 字节。总数和总长都正确，分片形状错误。W:491 说由 `finish` 发现，W:1411 对 `Incomplete` 的定义却只写了数量或总长不符。

**影响** 实现若照此模型保留收到的内容，无法证明 16 MiB、64 片和全局 64 MiB 的预算成立。即使实现自行限制存储，两端仍可能在拒绝时机、错误码和装配是否存活上分歧。

**最小修复**

- 明确追加前必须满足的片数、累计长度及存储预留条件。
- 固定多余分片、超出声明长度、错误分片形状的错误码与销毁时机。
- 保留已签署的重复片、期限、错误优先级和 `finish` 消费规则。
- 用同一组规则测试 write 和 frontier 两种装配，包括 64/65 片和总长加一。

---

### B2 — `stream.open` 已成功，随后无法表示版本无法持有的失败

**依据** P:72、214、250、286–292、417，S2:1063–1072、1120–1122、1300。  
**位置** W:1187–1191、1223、1265–1271、1367–1382、1424、1445、1757。

考虑以下合法执行：

1. 第一条订阅正在生成快照。
2. 第二条 `stream.open` 根据 P:291 立即成功。
3. 第二条订阅开始生成快照时，发现 `F₀` 太宽，无法放进版本缓存。
4. W:1271 要求 `snapshot.begin` 携带完整 `Version`，其中必须有 `frontier_ref`。
5. `ResourceExhausted:Versions` 只能作为 RPC error，成功的 `open` 已经回答过。
6. `stream.reset` 也没有这个原因。

此时协议没有合法的下一条消息。

同类问题还包括宽快照的 ref 在客户端取完 `frontier.heads` 之前被淘汰。P:79 禁止跨调度轮次固定缓存项，不能依靠隐含的永久保留解决。

此外，W5 明确改变 S2:1300 的 `SnapshotTooLarge` 发送方式。这个选择合理，但仍待正式修订。

**影响** 订阅可以已经成功，却永远无法产生完整快照或确定的终止原因。

**最小修复** 区分订阅尚未接受和已经接受两个阶段。已经回答成功的订阅，后续不可恢复的版本、快照及读取失败必须有明确的 reset 或 fatal Close 路径。规定客户端在宽快照取头失败时放弃暂存、保留旧状态并重新建立订阅。同步修订 S2 的对应行。

---

### B3 — staged size 的计费定义不满足已签署的内存契约

**依据** P:74、77–79、429，S2:1067–1072、1076–1087。  
**位置** W:1143、1192–1202、1298–1304、1382。

W 给出了逻辑字段长度，例如 `Run` 72 字节、delete 8 字节、`Node` 65 字节加名称。这些数字不能直接作为 P:78 所要求的 allocated storage 上界。

具体反例：

- 一个 Rust `Vec<TextChange>` 的 delete 元素仍然占整个枚举元素的空间。其 insert 变体包含多个 ID、整数和字符串，不能按每个 delete 8 字节推算这个数组的分配量。
- `Vec` 的容量、字符串容器、各层集合、索引和暂存队列没有被计入。
- 同一个 `ab` 快照，一个两字符 run 按 W 计 106 字节，拆成两个单字符 run 则计 178 字节。两种切分都合法。接近限额时，切分策略会决定成功或拒绝。
- W:1197 和 1200 对插入文本均有计费描述，需要明确只计一次。

**影响** 两端即使都忠实实现文档，也可能对相同内容产生不同的限额判断，客户端还可能在通过逻辑计费后超出实际分配预算。

**最小修复** 明确区分协议确定性的逻辑计费和实现的实际内存预留。规定每个字段计一次、如何计分片新增的 run、空项和容器，以及客户端如何在展开前满足实际分配上界。两项预算的失败处理也必须明确。

---

### B4 — 绑定机会与 `write.finish` 的写入身份定义不完整

**依据** P:239–244，S2:85–92、978、1119。  
**位置** W:53–58、1163、1509–1511、1593，C:1011–1015、1143–1156、1500–1501。

有两个不同的问题。

**第一，S2 限制每条连接至多发送一次 `session.bind`。** W 将 `AlreadyBound` 定义成以前成功绑定过。

E:87 的 root binding 被拒绝但连接保持打开。这之后发送一次合法绑定，S2 的字面规则要求拒绝，W 却允许实现根据“以前没有成功绑定”继续接受。参数错误的首次绑定也缺少同样的决定。

**第二，W:57 的 write calls 列表遗漏 `write.finish`。** S2:978 明确写明它是 multipart 流程中唯一能够产生持久效果的方法。

一个带可用 ID 的 `write.finish` 在没有对应上传时返回 `UnknownUpload`。随后能否 bind，按 P:241 和 W:57 会得到不同的解释。更严重的是，W:1593 用同一个 write 概念决定 fatal detail 是否携带 `outcome`，multipart 的实际结算失败不能遗漏它。

**影响** 会话状态、重试所用的身份，以及客户端对写入结果是否未知的判断都可能出现分歧。

**最小修复** 分别定义以下三个集合及其状态转换：

- 消耗首次 bind 机会的调用。
- 关闭 bind 窗口的写调用，包括 `write.finish`。
- 真正进入 settlement、发生故障时需要 `outcome: "unknown"` 的调用。

补充被拒绝的首次 bind、无效 finish、通知以及绑定后恢复的连续样例。

---

### B5 — fatal stop 和 clean stop 的恢复语义有误

**依据** P:58–60、151、170–194、359，S2:170、199–204。  
**位置** W:1447–1450、1590–1605、1617–1624，E:180–185，C:1203–1210、1280–1287。

W:1622 声称 clean stop 后，未回答写入在下一台 host 上会得到 `unknown`。这个结论不成立。

反例有两个：

- 写入已进入队列，正常关机期间完成持久化，但在发送回复前到达退出期限。
- 客户端重发一条早已持久化的请求，新 host 尚未读到本次重发就关机。

第二次查询都可能获得已有 receipt。对于 signed entry 还可能获得 `waiting`。

另有三个实测的 checker 错误：

| 修改或合法情形 | `run()` |
|---|---|
| 删除 E:180 写入失败的 `outcome` | 接受 |
| E:180 回答 `StoreCorrupt`，Close 改为 `StoreIo` | 接受 |
| E:184 `StoreStopped` 后补主因 `StoreCorrupt` 的 1011 Close | 拒绝 |

C:1210 还会拒绝没有 RPC 错误响应、只有 fatal Close 的空闲订阅。这恰好是 P:184、359 要求覆盖的情形。

[RFC 6455 §7.4.1](https://www.rfc-editor.org/rfc/rfc6455.html#section-7.4.1) 为 1001 和 1011 规定了连接关闭含义，无法从这些状态码推断事务是否已持久化。

**最小修复** 将连接终止建模为独立事件序列，允许零个或多个应答之后发送一次主因 Close。明确区分：

- `StoreStopped` 表示这次排队调用未执行。
- 结算失败的写入带 `outcome: "unknown"`。
- 未获得确定答复的写入保留 journal，重新绑定原 key 后查询实际状态。
- 状态是 `unknown` 或 `waiting` 才重发原始请求。
- 订阅在收到一条不完整的提交后保留上次已安装状态。

---

### B6 — `request.status` 改写了稳定错误码的字符串

**依据** S2:199–204、930–932、1247–1249、1293，P5:128，`crates/deve-model/src/code.rs:162–172`。  
**位置** W:629–636、1415，G:571–572，E:200。

S2 在状态查询的结果中明确列出 `RequestConflict`，并要求 CLI 和 IPC 使用相同稳定字符串。

当前样例使用：

```json
{"outcome":"request_conflict"}
```

这与写入返回的 `RequestConflict` 不是同一个字符串。两个客户端分别按 S2 和 W 实现，会在最需要保护原请求的恢复分支上不兼容。

**最小修复** 保留 status 的 result 外形，使用 `"RequestConflict"`。同时在错误目录里标出该 code 在写调用、status 和 `request.detail` 三个上下文中的承载方式。

---

### B7 — W14 把不同类型的 builder defect 合并，并超出了允许的 RPC 数字集合

**依据** S2:931、1491，P5:181、187–188、421–422、777。  
**位置** W:1423、1766–1768，E:179。

实际代码明确区分两类失败：

- `crates/deve-core/src/engine.rs:180–204` 中的 `CommandError::BuilderDefect`，对应 P5:777 的 `DiffDefect`，writer 可以继续运行。
- `crates/deve-ledger/src/store/command.rs:469–478、642–648` 中的缺失依赖、异常 parking 等，返回 `StoreCorrupt`，必须停止。

W14 将其泛化为 builder 破坏自身 invariant 后继续运行。这个定义覆盖了第二类情况，违反已签署契约。

另外，`-32603` 虽是 [JSON-RPC 2.0 §5.1](https://www.jsonrpc.org/specification#error_object) 的标准 internal error，S2:931 已把该 profile 限制为四个标准数字和 `-32000`。

**最小修复** 将新 code 严格限定为明确列举的非存储型 `CommandError::BuilderDefect`，使用 `-32000`。若确有必要采用 `-32603`，须同步修订 S2 §4.1。其他 builder invariant failures 保持原有 fatal 路径。

---

### B8 — `EndpointRefused` 缺少已签署的诊断信息

**依据** P:103–110、154、417。  
**位置** W:1653–1674，G:1039–1043，E:466–472。

P6 要求拒绝报告携带路径、原因和 remedy。当前 `StartDetail` 只能表达前两者及长度。也没有规定 CLI 依据原因和平台如何确定唯一的 remedy。

实际发现 E:472 声称路径长度为 104 字节，但 base64 解码得到 `/home/u/.deve/run`，只有 **17 字节**。即使将其理解为目录，加分隔符和 32 字符 socket 名也只有 50 字节。

此外，`NameInUse` 没有覆盖 P:109 所列的其他发布失败情形，例如无法可靠确认旧 socket 可以替换。

**影响** 启动失败码看起来齐全，却无法保证用户收到正确的修复指引。

**最小修复** 固定 remedy 的枚举或明确规定 pipe 到 CLI 的无歧义映射。区分运行目录路径与最终 socket 路径，修正 `TooLong` 样例，并由 checker 实际复算解码长度。

---

### B9 — 样例中存在数学上不可能的回执和续页位置

**依据** S2:187–190、254–257、852–855、1048，S1:175–178、211–218，P:217、272–278。  
**位置** G:516–520、637–654、857–870，E:186、226–238、244、247、409、411。

以下均已从文件复核。

| 样例 | 矛盾 |
|---|---|
| E:186 `next-base.unavailable` | 一个 base head、一个 committed op，声称 next base 有 600,000 个 heads。由 `heads(B ∪ ops)` 可知最多只有 2 个 |
| E:244 `receipt.DependsOnRejectedRequest` | 该拒绝属于 signed entry，必须指出第一个失败 occurrence。样例缺失 `failing`，G 还使用 command form 计算指纹 |
| E:247 `receipt.Malformed{framing}` | stage 1 framing 失败却带有 `OpId`，与 B5:119–121、W:262、E:197 冲突 |
| E:227–230、236 | `TargetTrashed`、`TargetUnplaced`、`NodeChanged` 等复用相同的 B/C 有效位置，无法解释其声称的失败 |
| E:409 | 同一文档的不同历史 payload 使用同一个 `op_id`，有一条还省略了必需的 grant |
| E:411 | 返回的第一条 Anchor 是 AC2，`next` 仍指向 AC2，且高度写为 4。按依赖重算 AC2 的高度是 3 |

最后一项尤其危险。P:217 要求校验一个位置确实属于该 listing。这个 token 通过了自身 checksum 和 query 检查，却不能通过正确的位置验证。

`codec` 类别允许缺少实际 fixture。它仍应提供满足该类型语义的正例。否则 Part 1 的正向测试会固化无法由合法状态产生的组合。

**最小修复** 生成语义自洽的最小人工状态。只为表达字段形状而故意构造的不合法组合，移入明确的负例类别。回执校验增加 form、failing occurrence、detail 和 next-base 数量之间的关系检查。

---

### B10 — checker 尚未达到 Part 0 要求的独立契约校验

**依据** P:244、340，S2:149、158–169、228、947–955、978。  
**位置** W:1777–1781，C:316–335、716–751、974–1015、1100–1162、1235–1386。

我对每个输入分别做单项内存修改，重新调用完整的 `run()`。除了前面已列的反例，以下错误全部通过。

| 被破坏的性质 | 实验 |
|---|---|
| 已签署常量 | E:75 `message_bytes` 改成 17 |
| 严格 JSON 类型 | E:91 error 的整数 code 改成字符串 `"-32600"` |
| 拒绝覆盖 | E:141 将非零 padding bits 的 `Zh==` 换成缺 padding 的 `Zg`，保留原 `covers` |
| 会话授权 | E:86 删除在先的 write，仍接受 `AfterWrite` |
| capability | E:78 要求的 capability 改成空数组，仍接受不兼容错误 |
| 初始化 | E:187 改到已经初始化的 `store_S`，仍接受首次 genesis 成功 |
| 状态隔离 | E:198 返回 receipt 的 creating key 改成另一个 key |
| 写入结果 | E:166 的 `redo.ops` 改成 `waiting`，且 count 为 0 |
| 下一基线 | E:320 删除 committed command 的 `next_base` 及对应 volatile 标注 |
| 错误 detail | E:171 的 `computed` 改成全零 |
| 指纹 | E:207 的长 detail 回执 fingerprint 改成全零 |
| 分页 | E:374 的 token 删除 order 和整个 position，重新计算合法 checksum，并同步后续请求 |
| 流状态 | E:423 snapshot bytes 改成 0，或 parts 改成 2 |
| 流状态 | E:424 消息号改成 999，或 `commit.end` 使用上一个 snapshot cursor |
| ACK | E:425 对只发送了三条消息的订阅 ACK 400，仍成功 |
| 文档 | W:1406 将 Gap 后的 assembly 改成 `same` |
| 文档 | W:1687 将读取 token 的 order 从 1 改成 0 |
| 文档 | W:156 将文档集合上限改为 30,001 |

原因可以在代码中直接定位：

- C:316–335 读取错误表，但没有保留足以校验状态转换的信息。
- C:732 对需要分页的 receipt 提前返回，整个 fingerprint 验证被跳过。
- C:742–751 对 kind 2 没有长度和 position 解析。
- C:978、1338–1386 信任 `covers`，并在共享类型的全局范围汇总覆盖率。
- C:1236 根据 `covers` 猜测 receipt form。
- C:1280 将数字和字符串都转为 `str` 再比较。[JSON-RPC 2.0](https://www.jsonrpc.org/specification#error_object) 明确要求整数。
- C:1304–1322 逐条验证 push，未验证订阅的消息序列和安装边界。

**最小修复** 保留现有 schema decoder，另加四组独立检查：有状态会话及 assembly、完整 receipt 与分页、token 的结构及位置、流的顺序及计费。把上述反例加入 controls。覆盖统计应由实际解码结果和被触发的判定产生。

---

# 二、SHOULD_FIX

### S1 — `params` 错误优先级仍会产生不同答案

**依据** P:242，P5:114–123，S2:947–955。  
**位置** W:82–90、105–126、313、327、341，C:373–450、548–553。

实测：

| 输入 | checker 当前结果 | 问题 |
|---|---|---|
| `tree.list` 的 `branch:null`，后面的 `at` 重复 | `at / Duplicate` | 与“首个失败参数”存在优先级竞争 |
| `at:{"frontier":[],"frontier":[]}` | `at / Type` | W:82 要求在每层检查 Duplicate，W:109 又将多成员 choice 判为 Type |
| `hello` 同时缺少 version 并存在未知字段 | `params / Unknown` | W2 声称 version 首先读取 |
| `hello` 重复 version 且带未知字段 | `params / Unknown` | C 的 version 特例仅在恰好出现一次时执行 |
| `frontier.part.data` 为转义的孤立 surrogate | `data / Surrogate` | P:243 要求由 assembler 检查 data，两个路径的装配存活状态不同 |

此外，`Value` 被 W:117 限定为整数错误，E:377 却用于 `at="tip"`。

W:313 将树名称约束缩写为 1–255 字节，遗漏 `/`、NUL、`.`、`..`。C:461 附近以及 `crates/deve-core/src/command/mod.rs:109–114` 才包含完整限制。

**修复** 分开规定普通 struct、choice、hello、PartData 的判定顺序，明确复合错误的优先级。补齐树名称限制和 `Value` 的适用范围。

### S2 — multipart 二进制解码的多重错误顺序与现有 Rust 不同

**依据** P:354，S2:135–150、955、978。  
**位置** W:99、492，C:638–700、1105–1109。

在合法的请求头后放入未知方法名 `bad`，再分别提供错误的 method version 和截断的剩余字段。C 都返回 `MethodNotFound`。

现有 `crates/deve-model/src/request/command.rs:192–208、443` 先读 method version 和 author，随后才尝试方法分派。因此会分别得到版本错误和长度错误。

另有两处模型差异：

- Rust 在 `command.rs:537–542、567–568、587–592` 先验证 count 与剩余长度的关系。Python 逐项构造集合和 splice。
- C:1105–1107 对原始字节计算 digest，没有执行 S2:978 要求的 decode→re-encode 检查。只有先证明 decoder 接受的每个输入都是 canonical，二者才等价。

**修复** 固定未知方法与损坏头部的优先级，加入多错误向量。成功解码后独立重新编码并比较原字节，再计算 digest。增加二进制字段长度的预检查。

### S3 — 合法 assembly 流程也会被 checker 拒绝

**依据** P:250，S2:976–985、1114–1119。  
**位置** C:1017–1086、1113–1114、1236，E:318–336、359–371。

我独立构造了三个合法序列：

| 序列 | checker |
|---|---|
| 注册严格递增的 65 个 heads，返回 count、fingerprint、ref，省略 inline heads | 拒绝 |
| 原上传期间插入一个不同 total 的第二次 begin，正确拒绝，随后完成原上传 | 拒绝 |
| 将 E:187 合法的 genesis signed entry 改用 multipart 提交，保留正确 receipt | 拒绝 |

分别源自 C:1114 无条件要求 inline heads、C:1082–1086 取最近一次 begin 而没有确认它成功，以及 C:1236 将 `write.finish` 默认视作 command。

C:1017–1028 还会把 `frontier.heads` 当成 assembly 调用处理，且忽略 `raw` 请求产生的状态。

**修复** 以真正创建的 held assembly 为唯一状态来源，保存它的声明、期限、身份和解码出的 form。根据 count 判断是否应有 inline heads。

### S4 — 空列表和没有进度的页面缺少一致规则

**依据** P:217、263–270，S2:1057–1058、1499。  
**位置** W:690–694、759–770、908–920、967–973、1032–1038、1691–1701，E:406。

W 要求每页至少有一行或一个 fragment。E:406 返回空的历史列表，AN3 的空版本同样必须能返回空列表。

同时 W 允许每个 sliced 字段为空。现有表格允许一条 alias fragment 形如：

```json
{"branch":"00000000000000000000000000000000","name":"","more":true}
```

若下一页位置仍为原 row 和 offset，可以一直重复该页。C 不检查此关系。

还需固定：

- 空 alias 名称和空文档的完整表示。
- `Grant.label`、`enrolment`、proposal variant 等未切片字段在后续 fragment 中如何重复。
- 当前字段刚好耗尽、下一字段为空时，下一位置的唯一编码。
- 空文本及空 tree 是否允许拆出多个空 part。

**修复** 空 listing 使用唯一终止页。非终止页必须严格推进位置，fragment 必须实际消费内容或完成一个合法空行。明确重复所有未切片字段，以及跨字段的唯一下一位置。

### S5 — W 的 next-position 和现有 engine 的 cursor 有相反语义

**依据** P:217、257，S2:1057。  
**位置** W:1691–1701，E:374–376、414。

`crates/deve-core/src/read.rs:396–428、518–536、905–932` 的 tree 和 repository cursor 保存上一页最后发出的键，并从它之后继续。

W 和 E:374 保存的是下一条应发送的 `notes.md`。直接传给现有 engine，会跳过该条记录。

History 实现又是另一种形式，见 `read.rs:575–619`。

此外 W:742 要求先验证 `UnknownBase`，现有 `read.rs:440–451` 先判断路径是否合法。`read.rs:30–41` 的几个错误也未携带 W:1560–1568 规定的 component、parent 和 version。

**修复** 明确协议 position 为 inclusive-next，规定 engine adapter 的转换及同一 cut 内的校验。将返回路径诊断所需的 engine 能力加入实施清单。

### S6 — 版本缓存的多 ref 共存没有失败规则

**依据** P:72、77–79、260–265，S2:1120–1127。  
**位置** W:139、920、936–937、1760。

构造一个可被缓存单独持有、接近总字节预算的 listing version。它的第一条 anchor 引用另一个非空 Frontier。

此时三个承诺不能同时成立：

1. 页必须有一条记录。
2. 页中携带的 ref 不能互相淘汰。
3. 缓存预算不能超出。

`identity.grants` 的 version 和 governance 不同的时候也会遇到这个问题。

另外，续页可以在重启后通过显式 heads 或重新注册继续。W:139 对整个 listing 使用同一个 ref 的保证超出了 ref 的生命周期。

**修复** 按一条响应需要的 ref 集合一起计算容量。第一条也容不下时，定义 `ResourceExhausted:Versions` 或其他经批准的退路。跨页保证集合和 fingerprint 相同，ref 只在仍被持有时保持相同。

### S7 — live ACK 的合法范围和结束顺序尚未封闭

**依据** P:75、217、287–292，S2:1076–1092。  
**位置** W:1187–1191、1209、1239–1263。

以下情况仍有不同实现空间：

- `applied_cursor` 来自同 branch 和 scope 的另一条订阅。
- ACK 只消费了 `snapshot.part`，却附上已经发出的 `snapshot.end` cursor。
- 在首次 `snapshot.end` 之前收到带 cursor 的 ACK。
- 重复 ACK 附带不同的旧 cursor。
- `stream.resume` 成功响应尚未写出时就发出第一条 push。
- `stream.close` 成功后，之前排队的 push 是否还允许送达。
- 新订阅请求的 window 超过单个上限，同时也超出连接剩余总额。

最后一项根据 P:75 必须区分单窗口 clamp 与总窗口拒绝，不能把剩余总额直接当作自动降级后的窗口。

**修复** 绑定 ACK 到已发出的安装边界和消费序号。把可在连接线程完成的检查与 resume 的 N7 存储校验分开。规定 resume 响应先于该订阅 push，以及 close/reset 的最后发送边界。补充慢订阅者耗尽信用后仍能收到 reset 的样例。

### S8 — 极长 alias 可以写入，无法使用 `branch.alias.resolve` 直接查询

**依据** P:268、270、355，P5:122、482，S2:1156、1204–1217。  
**位置** W:435–465、1015–1052、1688。

P5 明确保留了 `main` 以外的 alias 名称规则作为未决项。当前实现没有其他名称有效性限制。

我构造了 350,000 个 U+0001 的名称。二进制请求可通过 multipart 写入，但最短紧凑 `branch.alias.resolve` 请求已经达到 **2,100,079 字节**，超过 2 MiB。

用普通 ASCII 构造大于 2 MiB 的名称也有相同现象。列表虽然能切片返回，直接 resolve 仍无法发送。

**修复** 明确此情形由客户端通过一个 fingerprint 一致的 `branch.alias.list` 查找，或另行批准可传递长名称的查询形式。不能在 Part 1 暗自添加会限制已允许写入的名称上限。

### S9 — checker 对合法 JSON 的资源边界有未处理异常

**依据** P:70、77–80，S2:947–955。  
**位置** C:77–180、416、445。

在当前 Python 环境实际得到：

- 5,000 位的 `hello.version` 数字产生 `ValueError`。
- `repo.status` 携带 1,100 层嵌套的合法 JSON 数组产生 `RecursionError`。

两者都远小于 2 MiB。

[Python 官方文档](https://docs.python.org/3/library/stdtypes.html#integer-string-conversion-length-limitation) 说明了默认十进制整数转换限制。[RFC 8259 §9](https://www.rfc-editor.org/rfc/rfc8259.html#section-9) 允许实现设置解析资源限制，项目仍需决定其对外错误行为。

还有一个精度问题，C:112 附近把所有孤立 surrogate 替换为 U+FFFD，再用于成员名比较，会把原本不同的成员误判成重复。

**修复** 先用词法长度及字典序判断整数是否越界。避免依赖 Python 调用栈完成不可信深度的解析，明确深度耗尽时的判定。保留错误字符串的独立身份直到拒绝。

### S10 — 样例回放的初始条件不够完整

**依据** P:239–244、320、340、360，S2:1492。  
**位置** W:1735–1745，G:124–136、942–985，E:3–73、75–87、111–112、405、423–433。

225 个 `host` 样例中，只有 6 个显式写明 `session:"new"`，另外 219 个依靠 checker 内部默认值。

具体问题包括：

- 缺少统一规定的隐式 hello、call ID 使用、首次 bind 状态，以及每条链是否重建 store。
- `store_C7` 中 `g1`、`g4` 都是无依赖 genesis grant。不能用两个连续的产品 `entry.submit` 建出这个 fixture。需要用 ledger delivery 或明确的预置方式，并保持 E:423 的四个提交边界。
- E:405 的无时钟条件需要影响历史记录创建时刻。
- E:75–76 把两个 limits 字段标成 volatile，W:1744 列出的 volatile 类别却没有 limits。
- G:133 允许指定另一 generation，G:127 计算初始 delivery fingerprint 时仍使用固定 `GENERATION`。E:433 因而同时具有 generation 和 prefix 不一致。
- C:1133 禁止整个链复用 call ID。实际把 E:161 改成已完成 E:160 的 ID 后，checker 拒绝。S2:927 只禁止仍在飞行的重复 ID。

**修复** 写出一份机器可执行的 fixture 约定，明确预置、transaction grouping、隐式握手、时钟、连接重建、volatile 关联及允许的消息交错。修正 generation 的参数传递。

---

# 三、NICE_TO_HAVE

### N1 — Sizes 的 `Widest` 混入不可同时达到的字段上限

**依据** P:266–268、288，S2:221、231。  
**位置** W:1703–1729，C:1389–1484。

最明确的是 `view.inclusion`。

C:1447–1451 用一个字符的 call ID 计算最大请求，再用 128 字符的 ID 计算对应响应。二者不是同一次调用。

我枚举了全部 1–128 字节 ID 长度，同时满足请求不超过 2 MiB，并保留最宽 Version 和最宽逐项回答，得到：

| 项目 | 结果 |
|---|---:|
| 1 字节 ID 可容纳的 op | 31,298 |
| 128 字节 ID 可容纳的 op | 31,297 |
| 实际最大响应 | **1,381,696** |
| 文档 | 1,381,740 |
| 多算 | 44 |

其他保守构造还有：

- inline 65,536 字节 detail 与 `detail_bytes = u64::MAX` 同时出现。
- `docs` 的尺寸输入重复了 30,000 次同一个 ID，违反 set 约束。
- `AmbiguousPath` 使用树名称不允许的 NUL，可改用同宽的 U+0001。
- grant 固定部分用 `caps = 65535`，B5:364 不允许未知位。
- 一个插入的 len 和 offset 取 `u32::MAX`，超出单个 B5 body 能实际容纳的内容。

这些保守估计仍然足以证明相应数字上界。建议将列名改为 `Constructed upper bound`，另给真正可达的边界向量。对于能精确求出的情形使用精确值。

# 四、NEEDS_VERIFICATION

### V1 — 三个 `u32` 字段尚缺少来自契约的全局上界证明

**依据** P:272–278，S1:113、115、168–189、195–197、255–260，B5:229。  
**位置** W:225、648、1688。

- `Unavailable.count` 是 `u32`。P:278 自己给出了可随文档数量增加的 next-base 宽度构造。
- `request.detail.page` 是 `u32`，S1 的底层页号是 `u64`。S1:260 的冲突 detail 大小推导明确还要另外计算 Frontiers。
- alias token 的 row 是 `u32`，没有找到 alias 表最多有 \(2^{32}\) 行的契约。

这些都是表示范围问题。我没有实际创建如此大的仓库，也没有证明所有极端值在当前存储实现上可达。

**修复** 对每个字段给出推导上界，无法证明时使用 `u64` 并重算对应 envelope。不能等出现已持久化、却无法描述的结果后才决定。

### V2 — `host` 正例的真实可回放性仍待验证

**依据** P:309–320、334、360，W:1745。

当前 `crates/deve-core/src/command/mod.rs:177–213` 只为 edit、doc create 和 dir create 构造 builder。`engine.rs:169–174` 对其余尚未实现的方法仍有 `NotImplemented` 路径。

因此不能把 E:155–169 等全部算作当前 engine 的真实正例。W 已部分披露这一点。文档提到的 throwaway test 没有包含在这四个文件中，无法重新核对其完整执行证据。

需要保留 Part 8 的真实回放 gate，尤其是断线重绑、历史固定版本、慢订阅和初始化。

### V3 — Part 0 还有独立交付项

P:308、446–448 要求同时完成 S2、P4b、P5、`2.md` 的修订，以及 `flows.toml` 的新增行和 O6 修正。

本次四文件 diff 未包含这些内容。可以先单独审查 wire artifact，但当前候选不能据此宣称整个 Part 0 已经完成。

# 五、独立复算结果

这一部分使用已有 B5、P5 原始数据以及独立编写的内存计算，没有调用 G 的编码函数。

## 1. Command、receipt、resend

依据 S2:133–150、228、1490，S1:168–188，B5:103–115、128–129。

重算 E:160–161 的 C7 `doc.edit`。

请求依次包含版本 1、R1、command form、`doc.edit`、method version 1、P、c0、MAIN、单头 t0、intent 1000、merge false、splice form，以及 `(1,1,"🙂")`。

| 对象 | 独立结果，散列显示前 16 位 |
|---|---|
| canonical request | 203 字节 |
| request digest | `e8778a668e9666e1` |
| Delete OpId | `4dce2de9a0ac0f60` |
| Insert OpId | `bd41b9bbf78969e0` |
| receipt fingerprint | `327c24b11d069789` |
| next-base fingerprint | `7165281cb944cae1` |

两个 op 分别以 t0 为 parent、g4 为授权依赖。回执的 form/state 为 `01 01`，两个 occurrence 的 `new` 均为真，detail tag 和长度均为零。

**结果吻合。** E:161 的 resend 保留原始 flags，符合幂等要求。

另外，C 的 request encoder 对已有的 19 个 P5 command 正向向量逐个重新编码均一致。单故障的负向编码和字段边界也与已有向量相符。

## 2. 从 `stream.open` 到 `commit.end`

依据 S2:1026–1028、1063–1085、1473，W:1187–1202、1682–1686。

重算 E:423–424，按四个独立提交 `g1 → g4 → c0 → t0`，随后第五个提交依次首次准入 Delete、Insert。

| 项目 | 独立结果 |
|---|---|
| snapshot 内容 | `ab` |
| snapshot 逻辑计费 | \(32+2+72=106\) |
| 第四次提交的 prefix | `bda158cb2b1c1bba` |
| 第五次提交的 prefix | `e3b666116eb865c6` |
| snapshot version fingerprint | `61b8c62979cafd8d` |
| commit version fingerprint | `7165281cb944cae1` |
| 两个 cursor 的原始长度 | 219 字节 |
| 五条 push 的紧凑长度 | 315、304、492、343、476 字节 |

消息 4 删除位置 1 的 `b`，随后在位置 1 插入 `🙂`，最终文本是 `a🙂`。

**两条 cursor、顺序和结果吻合。** 这组正例没有覆盖信用耗尽、ACK 后才允许发送 end 的关键分支。

## 3. Page token

依据 P:252–263，W:1682–1701。

E:374–376 的 `tree.list` 第一页发出 `a.md`，下一位置指向 `notes.md`。

- query fingerprint 前缀为 `2c44a3c4ba0b5889`
- version fingerprint 前缀为 `8792865831fbb52a`
- position 是 `08 ‖ "notes.md" ‖ c0`
- token 总长度 124 字节
- 末尾 16 字节为 `6054c3ba2cc9f89cc9650b261f98f3bd`

**结果吻合。** 使用显式 heads 和 ref 续页使用同一 token 这一点正确。

E:411 的 anchor token 则如 B9 所述，不满足语义位置校验。

## 4. Multipart write

E:318–320 的 `write.part` 解码后恰好是上述 203 字节的 C7 请求。请求 ID 不同，digest 和 receipt fingerprint 保持相同，符合 S2:145–147。

我另行构造了真正的两片 signed entry。使用 `store_S` 已经准入的 m1，保持完整签名，重复 1,025 次。

| 项目 | 结果 |
|---|---:|
| frame | 315 字节 |
| canonical entry | 327,014 字节 |
| 第一片 | 262,144 字节 |
| 第二片 | 64,870 字节 |
| 第一页 occurrence | 1,024 个 duplicate |
| 第二页 occurrence | 1 个 duplicate |

独立计算 digest 前缀 `e95dc08d62ef3cdd`，receipt fingerprint 前缀 `7154f2b5bb631579`。

该构造可以通过 checker，但 C:732 跳过了对这个长回执的 fingerprint 检查。因此通过本身不能证明实现正确。

## 5. Rejected receipt

依据 B5:119–129、223，S2:181–190、254–262。

E:195 的 t0 保留完整 body，签名为全零。独立 Ed25519 验证失败，body 对应的 OpId 保持为 t0。

重算得到：

- canonical entry 长 358 字节
- digest 前缀 `ebc429d0628a420a`
- `BadSignature`，failing index 0，含 t0 的 OpId
- receipt fingerprint 前缀 `894bd812c7c7d601`

**结果吻合。** t0 在该 store 已经准入，所以这次拒绝不能把它重新标成仅在拒绝请求中出现的依赖。

E:207–208 的宽 detail 也独立重算过。总长 67,250 字节，fingerprint 前缀 `fb029844527560aa`，最后一页内容一致。

## 6. Waiting entry

依据 S2:187–191、206–212、233–238，`crates/deve-ledger/src/store/settlement.rs:443–468、505–520`。

E:189–194 的 `store_G` 只有 g1。m1 的直接 parent 是 c0，没有额外 auth dependency。独立 Ed25519 验证通过。

- digest 前缀 `adf14c4a70a065ab`
- 缺失集合恰好为 `{c0}`
- count 为 1
- durable claim 保留本次请求的身份、digest 及 op 列表
- missing list 属于易失的 judgment cache
- 后续 status 为 `waiting`

**结果吻合。** 新 judgment 不得与旧 judgment 的分页混用。

我还独立验证了 E:82 的 session proof 和 E:84 的错误证明，分别通过和失败。这里采用通用 Ed25519 实现，未据此宣称已经验证 B5 §A.5 的全部特殊接受集合。

# 六、尺寸与可达边界

## 已独立验证的边界

| 情形 | 紧凑 JSON 字节数 | 判断 |
|---|---:|---|
| 30,000 个不同 DocId 的数组 | 2,010,001 | 符合 |
| 最大 `view.get` 续页 | 2,010,474 | 符合 |
| 最大 `view.checkout` 续页 | 2,010,479 | 符合 |
| 最大 components 数组 | 2,093,056 | 符合 |
| 最大 `tree.resolve` 续页 | 2,093,544 | 符合，余 3,608 |
| `tree.list` 续页 | 868 | 符合 |
| `history.list` 续页 | 675 | 符合 |
| `anchor.list` 续页 | 2,002 | 符合 |
| `identity.grants` 续页 | 507 | 符合 |
| `branch.alias.list` 续页 | 283 | 符合 |
| 最大 `view.inclusion` 回答 | 1,381,696 | 符合，表值过大 44 |
| 单条最大 anchor 所在页 | 109,186 | 符合 |

最大合法 components 数组可以由 523,262 个 `"a"` 和一个 `"aaaa"` 构成，满足语法和字节上限。

### Anchor 的 64 行限制无法代替整页字节限制

按最大转义名称、message、64 个 inline heads 和完整 envelope 计算：

| 行数 | 字节数 |
|---:|---:|
| 19 | 1,988,098 |
| 20 | 2,092,482 |
| 21 | 2,196,866 |

21 行已经超过 2 MiB。

S2:934–939 的整消息上限可以阻止这一问题，前提是实现实际计算包含 envelope 和 next token 的最终序列化大小。W:908 的 64 行只能作为独立的数量上限。

### 三片 NUL 文本

P:288 的 1,048,000 个 U+0000 分成 349,334、349,333、349,333 个 scalar。最宽一片的转义文本占 2,096,004 字节。

采用 W 的 374 字节保守 envelope，上限为 2,096,378 字节，仍余 774 字节。三片方案成立。

**尺寸总判断** 常规续页的 4 KiB 预留成立。尚未解决的是长 alias 的直接查询、多 ref 共存、非进展页和若干计数器的可表示范围。

# 七、W1–W14 逐项意见

这些选择大部分确实属于可观察行为。部分内容已经由上层契约决定，还有几项实际上要求签署新的 erratum。

| 项 | 是否真正开放 | 建议 |
|---|---|---|
| W1 · W:1753 | 部分。P:242、P5:114 已固定参数优先级 | 接受确定性目标。先解决重复成员、choice 和早期字段间的竞争 |
| W2 · W:1754 | 部分。S2:916 已固定不支持版本的结果 | 接受合法唯一 version 的快速拒绝。补 missing、duplicate、错误类型 |
| W3 · W:1755 | 是 | 接受 `InvalidRequest/HelloRepeated`，保持原 challenge、key、author 和会话状态 |
| W4 · W:1756 | 是 | 接受。恢复动作与 receipt 已改变一致。另行明确 digest 不同的优先级 |
| W5 · W:1757 | 否，改变 S2:1300 | 原因成立。建议批准相应 erratum，并同时解决 B2 |
| W6 · W:1758 | reset 已定，具体原因开放 | 可以复用 `Evicted`，但要说明它也涵盖不可交付的 staged batch。并非所有情形都能靠重新取同一个快照恢复 |
| W7 · W:1759 | 一半。相同描述返回进度已由 S2:976 决定 | 接受不同描述保留原装配，明确 deadline 不延长 |
| W8 · W:1760 | ref 复用策略开放，LRU 和预算已定 | 接受在仍持有时复用。须解决第一行都不能共存、重启后重新注册的问题 |
| W9 · W:1761 | 安装边界与信用分离已定，校验细节开放 | 只记录已证明属于该订阅的已发送边界。禁止 ACK 引入 engine 排队依赖 |
| W10 · W:1762 | 下限和总额限制已定，低于下限的处理开放 | 拒绝过小请求合理。区分单窗口 clamp 和总额不足的拒绝 |
| W11 · W:1763 | Close 码及停止读取策略开放，drain 义务已定 | 接受 1001。删除对下一次 status 必为 `unknown` 的断言 |
| W12 · W:1764 | 失败语义已定，IPC code 选择开放 | 接受沿用两种现有 signer code。补 S2 erratum，并保留 restore 失败升级为 fatal |
| W13 · W:1765 | 是。P:280 只规定上限 | 倾向允许空集合，返回无文档内容和对应树版本，方便集合查询组合。若选择拒绝，需明确这是产品限制 |
| W14 · W:1766 | 新 code 开放，fatal 边界和数字集合已定 | 仅限明确的非存储 `BuilderDefect`。建议使用 `-32000`，见 B7 |

## W1–W14 之外仍需明确的选择

以下是我从差异中识别出的其他独立决定。建议把涉及行为的项目纳入 owner 清单，将纯编码选择集中列成冻结的 wire conventions。

| 位置 | 未单独列出的决定 |
|---|---|
| W:9–31、38–43 | choice 的两种外形、空对象、无能力时双方严格拒绝、host 固定字段顺序及转义规则、错误 message 与 code 完全相同 |
| W:49–58 | binary 的错误类别，重复 envelope 成员和无 ID 消息的优先级，call ID 何时离开 in-flight，额外 envelope 成员与失败 hello 的相对顺序 |
| W:82–126 | 数组先检查长度还是元素，set 顺序检查时机，choice 的错误归类，索引和错误字段路径，二进制错误定位，未知方法名与损坏头部优先级 |
| W:139、146–156 | ref 的触碰时机，重启后是否允许同一 listing 得到不同 ref，scope 的规范形式 |
| W:198–225、254–269 | `new` 用 bool 表示、各计数字段宽度、waiting 的 count/judgment 形状、`unavailable` 的 count 宽度 |
| W:435–465 | `main` 之外的 alias 是否允许空名称和任意 Unicode，超长名称如何 resolve |
| W:485–505 | `total_bytes=0`、第二个 begin 的多错误优先级，末片不合法的发现时机、额外分片、上传 ID 分配及耗尽、错误 kind 的 upload lookup |
| W:636–686 | status 中冲突的具体拼写、`request.detail` 的 digest 冲突、请求不存在和页面越界的优先级、错误 key 的 judgment 返回何种错误 |
| W:690–694、742 | 续页非法 `At`、失效 ref、损坏 token、不可见 head、未知 head、非法路径之间的优先顺序 |
| W:759–883、908–973 | 空 scope 输出、树和文档的空 part、未切片字段重复、history 空 filter 归一化、history grant 可选性、anchor 每页额外限制 64、超长 anchor filter 视为不匹配 |
| W:1015–1066 | alias position 的行号与偏移、查无 alias 用空结果、inline 的 Frontier 是否也允许 `frontier.heads`、空 Frontier 第 0 页如何返回 |
| W:1107–1183 | ClientInfo 格式、能力列表的重复和空字符串、首个缺失能力的 index、首次无效 bind 是否消耗机会、root 与 proof 失败顺序、`readable_versions` 的编码 |
| W:1187–1209 | subscription 和 message 编号、订阅号充当 snapshot ID、同连接不同订阅的交错、write 回答与 push 的顺序、编号耗尽、具体 staged-size 算法 |
| W:1239–1263 | resume 各 cursor 错误的优先级、已结束和不存在订阅的不同结果、ACK cursor 校验、close 之后能否送出排队的数据 |
| W:1382、1425–1430 | 各种 `CursorInvalid` 是否都允许异步 reset，哪些场合真正会产生相应原因，超过预算时何时结束发送 |
| W:1460–1605 | 各错误额外 diagnostic fields，例如 session key、computed digest、首个 splice、路径失败的 parent/version、ACK sent 值和协议错误的附加原因 |
| W:1613–1676 | HTTP 空 body、多 subprotocol offer 处理、各 Close 数字与发送时机、deadline 是否发送 Close、pipe 事件外形、启动错误 reason 分类和诊断字段 |
| W:1682–1701 | instance 用散列表示、tree scope 的零 DocId、kind/order 数字、query 的具体 JSON、各 position 的宽度、field 编码和跨字段规范位置 |
| W:1735–1745 | fixture 的默认会话、`before` 和 `use` 的执行语义、volatile 范围、允许的 push 交错、哪些语义错误可以存在于 codec 样例 |

其中 W:1192 的 staged size、W:485–492 的装配失败顺序及 W:1239 的 cursor 优先级，对后续实现的影响至少与现有 W 项同等重要。

# 八、覆盖率与权限边界

## Checker 实际覆盖

| 项目 | 结论 |
|---|---|
| 42 个方法名称 | 覆盖 |
| 61 个协议错误名称 | 覆盖 |
| 101 个 recorded code 名称 | 覆盖 |
| 6 个 push 名称 | 覆盖 |
| 12 个启动 code 名称 | 覆盖 |
| S2 §4.2 明列的拒绝示例 | 当前数据中能找到 |
| 任意删除或替换上述拒绝示例均会被识别 | 不成立 |
| 每一种合法结果组合 | 未覆盖 |
| 完整跨页 receipt fingerprint | 未覆盖 |
| 多片成功上传 | 原始样例未覆盖 |
| 65 头成功注册 | checker 错误拒绝 |
| 订阅、信用、reset 和恢复连续状态 | 未覆盖 |
| 每种拒绝后的下一次合法调用 | 未做到 |

E:113–152 确有主要严格 JSON 类别。`Zh==` 的拒绝符合 S2:949 的 canonical 要求。[RFC 4648 §3.5](https://www.rfc-editor.org/rfc/rfc4648.html#section-3.5) 规定编码时 padding bits 必须为零，S2 进一步固定了严格拒绝行为。

W 对孤立 surrogate 的语法与值判断分层也有依据。[RFC 8259 §8.2](https://www.rfc-editor.org/rfc/rfc8259.html#section-8.2) 指出 JSON 语法可以出现未配对 UTF-16 surrogate。具体拒绝位置仍要由协议规定。

原始样例还有几个值得明确的统计：

- 所有成功的 write/frontier begin 都声明一片。
- 最大 inline receipt 的 `op_count` 只有 2。
- E:206 单独给出了第 1 页，却没有与之配套的 1,025-occurrence summary。
- E:207–208 缺少对应的 detail 第 0 页。
- 二进制失败样例 E:338–358 没有完整覆盖 P5 的 N5 重复集合和未知方法路径。
- E:152 的非归一化用例缺少一个直接对应的预组合字符正例来形成完整对照。

**因此 Part 0 的方法和代码清单已经有了很好的起点，完整结果形式及独立拒绝验证仍不达标。**

## `init`、journal 和身份隔离

以下方面经核对，现有字段基本足够表达已签署需求。

1. **初始化**。`hello`、`repo.status`、`entry.submit` 能表达已运行 host 下的空库检查和首次 root-signed Grant。S2:107–111、1492 允许没有 grant 的设备提交合法 signed entry。root 不需要绑定 session。
2. **设备变更**。P:300 所需的 admission 可由 `view.inclusion` 提供。`crates/deve-core/src/read.rs:797–812` 与 `version.rs:49–52` 证实 governance op 可以已准入但 branch visibility 为 false，客户端必须依据 inclusion state 判断。
3. **Adopt**。`identity.grants` 的 version、governance、grant ID、authors 和 revocation target 足以进行 P:219、299 的 N9 计算，前提是跨页保持同一版本并收完所有 revocation。
4. **恢复**。status 不带 next base 符合 P:276。要重新获取 next base，应以原始命令幂等重发。不能用当前 tip 代替。
5. **记录边界**。命令本身不能 waiting。签名失败和字段失败不记录，terminal rejection 记录，waiting 持久化 claim，missing list 保持易失。命中原 receipt 必须先于重新判断 author 和 grant。

还缺少能证明这些性质的跨 key、跨重连样例。特别是 P:360 要求的情形，即 host key 下存在同 ID 的冲突记录，原 key 仍能完成 receipt 与 missing 分页。

## 数据返回和资源边界

- W:96 限制错误字段名来自 schema，有利于避免直接返回未知客户端字段。
- W:1570–1580 的 `AmbiguousPath.name` 会返回名称。这是 S2:1236 明确要求的已匹配名称，应保留。P:158 对日志禁止记录文本和名称的限制仍须单独执行。
- W:686 将其他 key 的有效 judgment 与不存在的 judgment 区分开，可能让持有该 token 的调用方判断另一个命名空间中的缓存项是否存在。建议先按 key 查找，只对同 key 的请求身份冲突使用 `Mismatch`。
- `frontier_ref` 按 S2:1120–1123 可以跨连接引用同一集合，每次使用必须重新检查当前读取语境。不能把 token checksum 当成授权证据。
- W:498、1187 的单调 `u32` 编号缺少耗尽行为。应规定耗尽前的连接终止或其他有界处理，并避免为了识别已结束订阅而无限保留历史记录。
- 当前最直接的资源契约缺口是 B1 和 B3。我没有从文档和样例证明现有运行中 host 已经发生跨 key 数据泄露或内存失控。

---

**BLOCKED**

## Not checked

- 未运行真实 P6 host、WebSocket 回放、跨进程重连、崩溃注入、慢订阅和初始化端到端测试。多个所需实现尚未完成。
- 未运行 Cargo gates、Linux/macOS 双平台验收和 768 MB 实测。本次遵守只读要求。
- 未独立重建全部 398 个样例的 ledger 状态，已复算上述指定类型和额外反例。
- 未执行 B5 §A.5 的全部特殊签名接受集合验证。P5 fixture `gH` 的签名由未来测试生成，现有向量只保存其 body 和 ID。
- 未证明 V1 所述极端仓库规模在现有 redb 实现上的实际可达性。
- 未修改任何文件，也未替 owner 接受 W1–W14 或变更已签署契约。
