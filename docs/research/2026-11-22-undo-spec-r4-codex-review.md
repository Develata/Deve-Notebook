# 1b undo spec r4 — GPT-6.2 review (2026-11-22)

- **Scope.** `docs/work/1b-undo.md` r4 at HEAD `7c1d820a3`, judged after D31: rules v1 has an empty horizon, and E16 and E17 are v2. Implementability was checked against the B2 kernel.
- **Run.** `codex exec -m gpt-6.2-astra`, `model_reasoning_effort=xhigh`, `-s read-only`, `--search`, exit 0, about 10 min.
- **Verdict.**
  - The rules v1 single-DAG kernel passes with no blocker.
  - The full B3 gate has one local blocker: multi-document scope (V2) demands a tree `Undo` that V1 must reject.
  - F11 has one local blocker, which matters only for the freeze: tree ops lack a unique envelope target.
  - There are 4 should-fix items and 1 needs-verification (v2 only).
- **r3 findings.** 6 resolved, 1 partly resolved (U9 projection). Finding 2 is resolved, with v2 snapshot validation still to do.
- **Implementability.** It maps each §3.3 obligation onto the B2 kernel, with file and line references, and B3's brief cites them:
  - separate P and E state, where the right origin must count hidden-but-inserted characters;
  - exact delete ranges on every path, including the fast path;
  - per-pair propagation at the `move_to` boundary;
  - rebuild-base checks that include the event about to be committed;
  - `Doc` re-insertion that merges on both sides (D2);
  - tree replay from the earliest changed timestamp, inclusive.
- **Claude's check.** Every finding holds. They are fixed in r5 the same day.

## Review, verbatim

**结论：r4 的单 DAG 撤销内核可以实现，`PASS / no blocker`。r4 作为完整的 rules v1 B3 实现门，仍有一项阻塞：同一意图只编辑两份文档时，V2 要求生成的树 Undo 必然被 V1 拒绝。** 另有一项只阻塞 F11 最终冻结的缺口：树目标尚未映射到唯一的签名信封表示。两项都能局部修正，无须改变 `Revert([OpId])`。E16、E17 和 spike 3 均属于 v2。[r4 V1–V2](docs/work/1b-undo.md:175) · [F11/F12](docs/work/1b.md:130) · [D31](docs/research/2026-11-18-decision-log.md:43)

已核对 HEAD `7c1d820a3837e54153b00c56ae7d5df99afe67f0`。证据目录中的 19 份仓库文件与工作区及 HEAD 的 Git 对象逐字节一致。以下 `L` 均指该提交的 r4 行号。仓库未改动。

## 按严重度排列的发现

| 级别 | 位置与证据 | 反例与失败机制 | 影响 | 最小修复 |
|---|---|---|---|---|
| **BLOCKER** · v1 B3 完整规范 | L175–176、184–186、405–406。[V1、V2](docs/work/1b-undo.md:175) | 同一作者以 `K` 在 `D1` 插入 `x`、在 `D2` 插入 `y`，树中没有 `K` 的 move。两份文档的 Undo 都合法。V2 还要求一条树 Undo，但无论给它哪个树 frontier，它都只能得到 `EmptyUndo`。 | 合法用户动作无法产生一组同时满足 V1 和 V2 的签名操作。客户端若重试树操作，结果也不会改变。 | 将 V2 和 Q3 改成“对本次基线中至少覆盖一个 primary 的每个 DAG 各发一条”。补两个向量：仅两份文档应生成两条；再加一项同键树移动应生成三条。 |
| **BLOCKER** · 仅 F11 最终冻结 | L52、198–202、372–377 要求树有自己的目标值；F11 枚举 `DocId / NodeId / repository`，架构要求签名绑定目标。[r4 §10](docs/work/1b-undo.md:370) · [F7–F12](docs/work/1b.md:126) · [架构 §4](docs/architecture.md:55) | `K` 移动两个不同节点，随后一条 Undo 撤销两次移动。没有唯一的被移动 `NodeId` 可填。两端若分别使用独立 `Tree` 标签和 `repository + Undo`，同一动作会产生不同字节和 `OpId`。把创建所得的节点 ID 填入其自身签名信封还会重新引入 F7 已消除的自引用。 | B3 可使用抽象树 DAG。B5 编码器、验证器和授权检查器目前不能仅凭 F11 表确定同一结果。 | 在 F11 固定一种映射，列出它允许的 payload、父 DAG 和 grant 作用域。给出树 `New`、跨两节点的树 Undo，以及目标与父 DAG 不匹配的负向签名向量。 |
| **SHOULD_FIX** · 主要，U9 | L69–85、306–312。[§2](docs/work/1b-undo.md:69) · [U9](docs/work/1b-undo.md:306) | 同文档有不同键的 primary `x,y`，`u` 只撤销 `x`，没有 Revert。v1 中 `C_y` 包含 `u`，故 §2 的 `effective(u,y)` 为真；U9 明确只返回 `control()[u]={x}`。 | U9 的返回值可以唯一确定，也足以计算撤销效果。但 L309 所称“这就是 §2 的关系”在 v1 已有反例。按两处文字分别写审计 oracle，会得到不同输出。 | 明定 `reach(Undo)=cover`、`reach(Revert)=各目标 reach 的并集`，将 U9 写成 `control()[c].effective_on = {o ∈ reach(c) ∩ V \| effective_V(c,o)}`。保留每条控制记录，包括集合为空者。 |
| **SHOULD_FIX** · 主要，非空重建基点 | L150–156、239–244。[重建条件](docs/work/1b-undo.md:150) · [B2 给 B3 的交接](docs/work/1b.md:294) | `i` 插入 `x`，`u1 ∥ u2` 都撤销 `i`。基点含三者，后缀只有 `r=Revert([u1])`。只取回 `i,x,u1`、`i` 的旧 undone 位，以及指向 `u1` 的 Revert，仍会漏掉独立覆盖者 `u2`，错误复显 `x`。独立的 active delete 也能继续压住待恢复字符。 | L150 的总条件正确，空基点可执行。列出的具体记录不能单独作为非空基点充分性的证明；E7 只有一个删除者，检不出此错。 | 明列全部仍有效的覆盖 Undo 和逐字符删除贡献，允许保存等价计数、索引或从稳定 ID 重算。给上述后缀加一对仅相差 `u2` 的测试。 |
| **SHOULD_FIX** · 主要，v1 批量传播的验收 | L139–147、313–338。[传播](docs/work/1b-undo.md:139) · [验收界](docs/work/1b-undo.md:313) | `i→u→r`，其中 `r=Revert([u])`，再发 `s=Revert([u,r])`。`s` 合法。最终 `r` 失效，`u` 同时受 `s` 直接压制，故 `x` 仍可见。若逐目标切换一个布尔位，处理 `r` 时可能错误重启 `u`。E1–E15 没有成功的多目标 Revert，U11 的两个控制事件上限也进不了此例。 | 实现可通过全部具名 v1 正例，却在合法批量操作上给错结果。随机生成是否覆盖这个图没有保证。 | 增加该固定向量，断言 `visible`、`undone` 和三条 `control` 记录。再以不同 ID 顺序编码同构历史，检查结果不依赖目标的遍历次序。 |
| **SHOULD_FIX** · 次要，版本化验收 | L13–18、323、337–338。[D31 注记](docs/work/1b-undo.md:13) · [U12/U14](docs/work/1b-undo.md:323) | v1 的每个 `H` 都为空。共享一个控制有效位与逐 primary 求值完全等价，任何合法 v1 历史都无法杀死 U14 的“单有效位”变异。 | 顶部注记足以判定本轮范围；单独照 U12/U14 生成验收任务会得到不可能通过的 v1 门。L16 关于 v2 无须修改内核的判断也不能由 v1 测试验证。 | 在 U12 和 U14 的对应行直接标 v2。将“无须改内核”列作 E16/E17 将来要验证的兼容目标。 |
| **NEEDS_VERIFICATION** · 仅 v2，快照与分类 | L92–94、280–292、343–359。旧 B4 表 B6、B16 仍保留全冻位和单有效位，旧正文仍要求先判 `late`；D31 已将它们降为 v2 设计输入。[旧表](docs/work/1b-compaction-tables.md:86) · [旧正文](docs/work/1b-compaction.md:170) · [v2 方法与输入](docs/work/epochs-v2.md:24) | 两条 Revert 共用本 DAG 父，只有一条经 `auth_deps` 看到首次冻结其全部 reach 的 `M_k`。前者可通过自身有效性，后者为 `InvalidRevert`。前者能否进入主线还取决于当时的封口下界。另一个反例是旧基线 `Revert([primary])`：按自身过去即可判错，先判 `late` 会掩盖错误。 | r4 给出了所需的最终有效性；跨归档重载、分叉清单及主线分类仍没有通过验收。把“未见 `M_k`”直接当作“主线已应用”会写错 E17。 | 在 v2 模型分别断言有效性、`pending` 和主线分类。用同一重载快照运行 E17 两个后继，并检验分叉时所谓“首次冻结”仍可按该操作所见的清单判定。 |

### 核心定义与授权的核验

**逐对定义良基，且与因果交付顺序无关。** 固定有限、合法、对本 DAG 父闭合的版本 `V`，并固定每个控制操作从其签名账本过去解析出的 `H(c)`。若 `r` 列出 `c`，V1 要求 `c` 是 `r` 的严格祖先。对任一 primary `o`，在 `C_o` 中按逆拓扑序处理，每次判断 `c` 时，所有能取消它的 `r` 都已有唯一值。不同逆拓扑序只会交换彼此无依赖的计算。删除目标和插入 origins 在各自严格更小的父版本求值，再按版本大小归纳即可。这个论证允许保留 U9 的投影：若 `c` 能触及 `o`，每个以 `c` 为目标的 Revert 也能触及 `o`，沿入边计算不会漏掉取消者。[§1–§3](docs/work/1b-undo.md:53) · [Fugue 算法 1、§5.3](https://arxiv.org/pdf/2305.00583)

**V1 的量词和 V3 的权限递归成立。** 每个列名目标都须是同 DAG、在本次 replay past 中的控制操作；通过这项全称检查后，才对整个 reach 并集判断是否至少有一个未冻结 primary。一个不可达、错误类型或重复的目标不能靠另一个合法目标获准。V3 对**全部列名目标**取最高等级，包括整项 reach 已冻结的目标。同作者边继承旧等级，异作者边直接要求 `undo-any`，递归沿严格祖先终止。若 `A` 曾以 `undo-any` 写下 `h=Undo(B,K)`，降权后再由 `A` 发 `Revert([h,自己的普通Undo])`，仍须拒绝。获准代签也不改变这里比较的 `author`。[V1、V3](docs/work/1b-undo.md:175) · [签名者与作者](docs/architecture.md:55)

**检查顺序可以裁定。** 账本先验信封与签名，再查重复、缺依赖、自身过去中的有效性，最后做分类。父依赖齐备而目标为 primary 的 Revert 返回 `InvalidRevert`；目标 ID 没在 replay past 中，也不能靠等待它以后到达变成有效。v1 没有归档 `pending` 或 `late`。内核的 `CapacityExceeded` 在语义错误之后，只报告本机容量限制。例如容量已满时提交空覆盖 Undo，仍应先得 `EmptyUndo`，且所有状态不变。B5 应同时验证 v1 操作通过任一类依赖指向 v2 的拒绝路径，以及未知版本挡住其后继的路径。[共享检查顺序](docs/work/1b-compaction-tables.md:109) · [1a 错误优先级](docs/work/1a-semantics.md:48) · [D31 分层](docs/work/epochs-v2.md:57)

### B2 内核可实现性

| 义务 | 现有代码与必须改变的地方 |
|---|---|
| **分别维护 P/E 与字符树成员资格** | `Rec` 已有独立 `prep/eff`，`Seq` 的两个摘要只需要各版本的可见字符数。可在两个状态中分别保存插入是否存在、是否被撤销、活跃删除数，沿用 split/coalesce。`integrate` 选择右 origin 时必须检查“插入已在 P 中”。例如 `x→Undo(x)→在位置 0 插入 y→Revert(Undo)` 应得 `yx`；若把隐藏的 `x` 当成尚未插入，会丢掉这个 origin。现有 I2–I4 和 `Walker::check` 的重算也须同步修改。[Rec 与摘要](crates/deve-crdt/src/text/egwalker/walker.rs:259) · [origin 查找](crates/deve-crdt/src/text/egwalker/walker.rs:728) · [旧状态检查器](crates/deve-crdt/src/text/egwalker/walker.rs:955) |
| **精确删除范围和净输出** | walked 路径已有 `targets/pool`，按 P 的可见次序选中并切分精确区间。但 `Key::Base(position)` 只在该基点有意义，清理 walker 会丢掉这个池；顺序快路径甚至直接调用 `Doc::delete`。B3 需要在所有路径保存或从原事件恢复 `(insert OpId, offset, len)`，跨插入事件拆段。E8 中 `b` 在控制前后都隐藏，应检查对它发出的净变化为零；只比末态字符串测不到中途误发。[范围记录](crates/deve-crdt/src/text/egwalker/walker.rs:648) · [快路径](crates/deve-crdt/src/text/egwalker.rs:485) · [稳定 ID 与本地编号](crates/deve-crdt/src/text/egwalker/store.rs:6) |
| **逐对传播、清理和重建** | `move_to` 已按逆拓扑 retreat、正拓扑 advance。可在该边界加入控制目标、反向入边、覆盖记录及 P/E 各自的贡献。当前 `rebuild` 只用前缀长度和可见文档长度启动，缓存复用只检查 `base ≤ k`；两者都不能证明该基点对新控制操作安全。候选检查须包含**即将提交的事件**。v1 保留原件，候选不合格即可退回空基点；E7 另外要求记录指定非空候选的实际拒绝或稳定 ID 取回。Eg-walker 原论文的 placeholder 论证没有覆盖可复活墓碑。[版本移动](crates/deve-crdt/src/text/egwalker/walker.rs:551) · [重建](crates/deve-crdt/src/text/egwalker.rs:387) · [缓存复用](crates/deve-crdt/src/text/egwalker.rs:498) · [Eg-walker §3.2–3.6](https://arxiv.org/html/2409.14252v1#S3) |
| **Doc 复显与 D2** | 插入内部编号 `0,1,2` 的 `abc`，删除 `b` 后剩 `[0,1)`、`[2,3)`。原样调用 `Doc::insert` 恢复编号 1，会合并左边后提前返回，留下 `[0,2)`、`[2,3)`。文本正确，`Doc::check` 却会报告相邻 span 连续。恢复原编号，按 E 的顺序定位，合并左右两个边界即可；D3 另要求仅对隐藏→可见的净转移插入一次。现有 `Seq` 可支持这些操作。[D2/D3](crates/deve-crdt/src/text/egwalker/doc.rs:14) · [单侧合并](crates/deve-crdt/src/text/egwalker/doc.rs:97) · [检查器](crates/deve-crdt/src/text/egwalker/doc.rs:151) · [Seq 游标失效规则](crates/deve-crdt/src/text/egwalker/seq.rs:35) |
| **树重放与 V4** | `MoveTree` 已保存被跳过的移动及其请求，支持回滚后重做环检查。B3 要给所有树事件记高度，保存父边和 `New` 创建事实，以 replay past 判断 `Existing(id)`；仅查当前节点图或全局“见过此 ID”都不够。控制改变若干 move 时，从最早变化的时间戳**含该项**重放；无位变化时仅更新审计。现有结构可扩展。[MoveTree 不变量](crates/deve-crdt/src/tree/moveop.rs:68) · [现有重放循环](crates/deve-crdt/src/tree/moveop.rs:177) · [move-op 图 4](https://martin.kleppmann.com/papers/move-op.pdf#page=5) |

## r3 八项逐项状态

状态针对 r3 原反例；旧 B4 表的实现验收归 v2。[r3 审查原文](docs/research/2026-11-22-undo-spec-r3-codex-review.md:18)

| r3 项 | 状态 | r4 行号与判据 |
|---|---|---|
| 1 · `control()` 无法表达逐对有效性 | **部分解决** | L71–85、140–145、285–291、306–309。E17 的混合状态已能完整表达。U9 与 §2 的定义域仍相差 `reach` 投影。 |
| 2 · 全冻位无法回答不同 `H(r)` | **已解决，v2 快照待验** | L175–183、292、349。按本次 `H(r)` 检查所有目标的 reach 并集，全冻目标可以出现在合法批次中。 |
| 3 · 冻结目标的递归授权 | **已解决** | L187–197、349。永久保留作者及 `level`，对全部边取最高等级；降权和混合列表的反例均有唯一结果。 |
| 4 · 冻结 active delete 丢失 | **已解决，v2 重载待验** | L103–117、135、350。每字符保留冻结活跃删除数，可与仍可改变的删除贡献合成。 |
| 5 · `auth_deps` 通过期限影响回放 | **已解决** | L53–60。架构 §4 同步记录了自 v2 起生效的例外；位置仍按本 DAG 父版本解释。[架构 §4](docs/architecture.md:53) |
| 6 · 旧基线非法 Revert 有两种结果 | **已解决，v2 旧正文待替换** | L183、351–357 与现行分层一致。可判错时拒绝，缺归档证据时等待验证，再分类。旧 B4 r2 已被 D31 列为历史输入。 |
| 7 · 空树重放区间、U9 缺 `nodes()` | **已解决** | L167–169、305–310。第二个 Undo 可仅改变审计集合，节点不变；节点名和父节点均进入比较。 |
| 8 · E7、E15 和 Lamport 见证过弱 | **已解决原三项** | L239–244 固定候选基点；L273–279 固定中性合并和探针交付顺序；L339 两个向量分别区分删除控制节点和仅收缩 undone move 的实现。 |

## E1–E17 手算

以下使用各例声明的授权和父关系。`ε` 表示空串，箭头 `子→父` 表示 `nodes()` 中的一项。[夹具全文](docs/work/1b-undo.md:208)

| 夹具 | 版本 | 手算结果 |
|---|---|---|
| E1 · L212–216 | v1 | `u1` 后 `d2` 仍压住 `b`，得 `a`；`u2` 后得 `ab`，`b` 仍为 `(o1,1)`，作者 A。 |
| E2 · L217–221 | v1 | `heXllo → X → heXllo`。隐藏 A 的插入保留树中 B 的 `X`，复显沿用全部原 ID。 |
| E3 · L222–226 | v1 | `r` 只取消 `u0`；另一设备的 `u` 仍覆盖 `x`，最终 `ε`。A 撤 H 的控制所需 `undo-any` 已声明。 |
| E4 · L227–231 | v1 | `o2 ∥ u1`，两种交付顺序都只隐藏 `p`，留下 `q`。 |
| E5 · L232–234 | v1 | `(A,7) ≠ (B,7)`，只隐藏 `m`，得 `n`。 |
| E6 · L235–238 | v1 | 初次重放跳过会闭环的 `m2`；筛掉 `m1` 后重做 `m2` 得 `x→ROOT，y→x`。 |
| E7 · L239–244 | v1 | `dw` 失效后 `w` 以原 ID 回到 `L` 与 `R` 之间。固定的删除后非空基点须被明确拒绝，或取回 `w` 的稳定记录。仅报 `rebuilds>0` 不足以验收。 |
| E8 · L245–248 | v1 | `ac → ε → ac`。撤整组时插入与删除一同失效，`b` 在这一步的净可见性变化为零。 |
| E9 · L249–252 | v1 | `U0` 覆盖 `x`，`U1` 覆盖 `x,y`。仅取消 `U1`，得 `y`。 |
| E10 · L253–256 | v1 | 全集中 `U2` 仍有效，得 `ε`；在 `{i,U1,R}` 的闭包中，得 `x`。 |
| E11 · L257–261 | v1 | 撤创建后，有效移动仍放置 `x→p`。自移变体被跳过，`x` 无条目。 |
| E12 · L262–265 | v1 | `J≠K` 时 `x` 无条目、`z→x` 仍列出；同键且两项都被覆盖时，两者均无条目。 |
| E13 · L266–269 | v1 | `{R}` 的闭包中 `x` 可见，位置 1 合法。全集的 `U2` 隐藏 `x`，最终只见 `y`。 |
| E14 · L270–272 | v1 | `i,u,r,s` 后依次为 `x、ε、x、ε`。 |
| E15 · L273–279 | v1 | 先交付 `r3` 再交付探针。P 退去 `r3,r1` 后仍有 `r2` 压制 `u`，位置 1 合法，最终 `xy`。`r3` 自身仍是 E 中的审计事件。 |
| E16 · L280–284 | **v2** | `u` 只覆盖已冻结的 `i`，故 `Revert([u])` 为 `InvalidRevert`。混入可触及未冻 primary 的 `u′` 后，整批通过形状检查；仍须对两个目标授权。 |
| E17 · L285–292 | **v2** | `u` 初始覆盖 `x,y`。`r` 看到只冻结 `x` 的清单后，`undone={x↦{u}}`，`control[u]={x}`、`control[r]={y}`，正文为 `y`。末步的成对向量须固定 `M_k` 首次冻结最后一个可达 primary，且共有父的完整过去尚未含 `M_k`。这样两条 Revert 的自身有效性才会一准一拒。 |

## 门槛裁定

| 门槛 | 裁定 | 尚缺事项 |
|---|---|---|
| **rules v1 B3 单 DAG 内核** | **PASS / no blocker** | §2、文本位置、固定删除目标、V1 reach、V3 等级和树排序重放均有确定结果。B2 能承载这些义务。D2、控制传播与重建仍须由 B3 实现和差分测试兑现。 |
| **rules v1 B3 完整实现门** | **退回一项局部修订** | 消除未触及树 DAG 仍须发 Undo 的矛盾。签核文本宜同时把 U9 写成上述投影。项目要求交叉复审和所有者签核后才开工。[B3 开工条件](docs/work/1b.md:3) |
| **F11/F12 输入及 Op v1 冻结** | **可保留载荷设计，尚不能冻结** | `IntentId`、`Undo(IntentKey)`、排序去重的 `Revert([OpId])`、`New/Existing` 均可保留。B5 还须固定树目标映射、非法组合、规范字节及授权正反向量。整个冻结另有 spike 2、格式相关 spike 5、v1 范围的 ADR 0024、grant 与 `AdoptionReceipt` 示例、架构清单、B7 ADR 和所有者批准。[D31 后的冻结输入](docs/work/1b.md:72) · [B7](docs/work/1b.md:362) |
| **rules v2** | **待协议模型和 spike 3 验证** | E16/E17、冻结审计、热层重载、归档不可达时的 `pending`、分叉和回收等价性都在此门验收。版本单调性保证合法 v1 操作的依赖闭包不能间接引入 v2 清单。[epochs-v2](docs/work/epochs-v2.md:49) |

**验证边界。** 除逐例手算外，我在内存中枚举了两个 primary、四个控制事件的 720 个空期限抽象配置，以及允许沿目标边单调冻结的 5,580 个配置。对每个 primary 穷举布尔赋值，每次均有唯一解，按 reach 稀疏求值也都等于完整解的投影。这只检验控制方程。未运行 B3、Cargo、真实签名、设备同步、性能、协议模型或快照恢复。外部原始资料核实了 FugueMax 的排序、Eg-walker 的双版本和 placeholder、move-op 的重放，以及 Stewen–Kleppmann 算法针对多值寄存器的范围；本项目的持久撤销仍需自己的验收。[FugueMax](https://arxiv.org/pdf/2305.00583) · [Eg-walker](https://arxiv.org/html/2409.14252v1#S3) · [move-op](https://martin.kleppmann.com/papers/move-op.pdf) · [Undo and Redo Support for Replicated Registers](https://arxiv.org/abs/2404.11308)
