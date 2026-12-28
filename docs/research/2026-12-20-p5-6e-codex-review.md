> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Review of Claude's oracle and differential for P5-6 step 5 (`11f0ce523`) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). PASS, no blocker. All six should-fixes and the three lesser points are fixed in `1fd22782b` (2-p5.md, step 5). The review is in Chinese, as the reviewer wrote it.

# 审查结论

**PASS / no blocker**

在 `11f0ce523` 的审查范围内，没有发现违反签署契约的 oracle 判定，也没有发现重构改变原先支持范围内的判定。主要问题集中在**差分测试的覆盖缺口和不准确的覆盖标签**。其中有几个可以明确构造出漏检的错误 builder。

我已核对提交祖先关系、完整补丁、前后两份源码和六份规范。审查包与对应 Git 对象逐字节一致，当前工作区的 oracle 文件也与提交一致。

全程只读。下文的种子统计来自独立编写的内存重放模型，覆盖 160 个种子、4,160 次请求。模型用冻结的 `t0`、`gH`、`UN1` 向量校验编码。**没有运行 Rust 测试，统计结果不能作为 Rust 测试通过的证据。**

文件路径均相对于 `crates/deve-core/tests/`。种子和步骤均从 0 开始。

## 一、审查发现

### SHOULD_FIX 1 — 没有覆盖同一请求内混合 `duplicate` 和 `new`

**位置**　`oracle_commands/control.rs:415–420,470–475,559–585`，`oracle_commands/main.rs:467–490`

**契约**　`2-p5.md` §6d

> If the control op's `OpId` is already admitted in `C`, the preview does not apply it again: the op is reported `duplicate` with no new visible effect.

`2-s1.md` §3，U13

> Every flag is B5's answer for that frame.

**反例**

设两个存活文档 `a < b`，分别有同一作者、同一意图 `K` 的插入 `p`、`q`，授权保持不变。

1. 用只包含 `p` 的 base，执行控制意图为 `J` 的 `undo(K)`。
2. 使用新的 request ID，仍使用控制意图 `J`，但 base 包含 `p,q`，不包含上一步的 Undo。
3. `a` 的控制 op 与第一次逐字节相同，`b` 的控制 op 是新的。

我在内存模型中构造了这个历史，得到：

| DAG | OpId 前缀 | 应有状态 | `visible_changed` |
|---|---|---|---|
| a | `bf41acf` | duplicate | false |
| b | `f574cb5` | new | true |

**失败机制**　随机生成器优先通过重复整个成功命令制造 duplicate。重放中有 191 次全部重复的成功请求，混合重复为 **0**。第 474 行虽然定义了 `one op already admitted`，但最后没有要求它出现。

**影响**　一个错误 builder 可以在发现第一条 op 已存在时，把整个请求的 `visible_changed` 都设为 `false`。现有差分无法发现这个错误。

**最小修复**　增加上述确定性测试，再交换两个文档的角色覆盖 `[new, duplicate]`。断言每条 op 的 ID、状态、可见变化、实际 admissions 和最终文本。

---

### SHOULD_FIX 2 — 跨分支的 redo facet 把非 Undo 也算作 Undo

**位置**　`oracle_commands/control.rs:263–285,402–407,529–531,575–576`

**契约**　`2-s2.md` §2.4

> Redo names the `Undo` `OpId`s it cancels. Each must be in the base.

`1b-b5.md` §B.3

> `vis(p, MAIN)` holds when `branch(p) = MAIN`.

**反例**

| seed / step | 实际目标 | 被记入的 facet |
|---|---|---|
| 55 / 14 | proposal 上的 `Insert ece12ae…` | `redo of an undo another branch has` |
| 32 / 5 | 在 MAIN 的 L 闭包内、只在 proposal 可见的 `Revert f1891ce…` | `redo of an undo another branch has, below the base` |

`bad_target()` 在检查 payload 类型之前就根据分支返回标签。

独立重放结果如下。

| 标签 | 计数 | 真正的 Undo | 误计 |
|---|---:|---:|---:|
| 另一分支，在闭包外 | 34 | 26 | 8 |
| 另一分支，在闭包内 | 9 | 6 | 3 |

**影响**　当前种子确实还覆盖了真正的跨分支 Undo，但断言不能保证这种覆盖继续存在。只剩非 Undo 反例时，这两个 facet 仍可能通过。

**最小修复**　只有 `is_undo(op)` 成立时才能计入这两个标签。最好再增加一个只有一个无效目标的固定用例，使错误原因唯一。

---

### SHOULD_FIX 3 — “再次撤销创建”的标签没有检查撤销或创建

**位置**　`oracle_commands/control.rs:415–420,540–547,582`

**契约**　`2-s2.md` §2.3

> An intent that creates a document and writes it: its undo goes from live to unplaced, and its redo from unplaced to live.

`2-p5.md` §6d

> A control request's order … containment; then `B`'s targets … then authorization … then G9; then the preview.

**反例**

- `seed 48 / step 9` 是重复的 **redo**，控制意图为 `10008`，因文档 `y` 未放置而返回 `TargetUnplaced`。
- `seed 22 / step 25` 是重复的 Undo，但目标意图 `(P,3)` 不包含正在拒绝的文档创建，其路径断在目录 `a`。

两者都被记为 `the same undo of a creation again`。

重放的 9 次命中中，只有 3 次满足重复创建撤销的实际条件。另有 3 次是 redo，3 次不包含匹配的创建。

**失败机制**　只比较 `last` 的控制意图与当前意图是否相同，没有检查方法、base、目标、被撤销的创建或已存在的控制 op。

**影响**　这个 facet 无法保证覆盖重复创建撤销时仍需进行 liveness 检查的特殊情况。

**最小修复**　直接使用已经计算出的 `again`，确认是 `Asked::Undo`，目标包含造成断路的创建，并确认对应控制 op 已在请求前的 `held` 中。

---

### SHOULD_FIX 4 — 随机差分无法识别多 head base 中偷偷丢弃非法 head 的 builder

**位置**　`oracle_commands/control.rs:249–260,346–365`，`oracle/command.rs:394–400`

**契约**　`2-s2.md` §2.1

> This is checked before any filtering: an unknown ID, or a head only another proposal has, is never dropped silently.

**反例**

令 `p` 是 MAIN 上可撤销的插入，`z` 是未知 ID，或者只有 proposal 可见的 op。提交：

```text
undo.intent(base = {p, z}, target = key(p))
```

必须返回 `UnknownBase`，不授权、不签名，也不能退化为对 `{p}` 的撤销。

**失败机制**　随机生成器的非法 base 是替换为单元素集合。正常生成的多元素 base 来自合法视图。两种模式不会产生合法与非法 head 混合的集合。

重放中这种混合 base 的次数为 **0**。

**影响**　以下错误行为可以通过这份控制命令差分：

```text
先过滤掉所有未知或不可见的 head。
只在原 base 非空且过滤结果为空时拒绝。
否则用剩余 head 继续判定。
```

oracle 自己的 `admit()` 正确，但差分没有向它提交能区分两种实现的请求。

**最小修复**　增加两个固定 base，分别混入未知 ID 和外分支 head，且保留一个合法、可执行的 head。Undo 和 redo 都应覆盖。

---

### SHOULD_FIX 5 — 授权生成器不能识别额外要求 TEXT/TREE 权限的 builder

**位置**　`oracle_commands/control.rs:288–300,608–629,649–651`

**契约**　`1b-undo.md` §5，V3

> For an `Undo`: `undo-own` if `target.author` is its own author, otherwise `undo-any`.

`1b-b5.md` §B.1 中，Undo、Revert 的 capability 分别由目标作者和最高 `edge` 决定。

**反例**

给主机作者 `P` 一个仅有 `UNDO_OWN` 的有效 grant。历史中的文档和文本由另一台有写权限的设备替 `P` 写入。

对自己的插入执行 Undo，随后 redo。两次都应允许，即使当前设备没有 `TEXT`。

**失败机制**　控制生成器只产生以下 capability 组合：

- `ALL_V1`
- `ALL_V1 & !UNDO_ANY`
- `TEXT`

前两者都同时拥有 `TEXT` 和 `TREE`。固定向量 `gH` 和 E12 用例也有全部权限。

**影响**　一个错误 builder 如果要求文档控制同时拥有 `TEXT`，或者树控制同时拥有 `TREE`，这份差分无法发现。这个缺口对任意种子都成立。

**最小修复**　增加纯 `UNDO_OWN` 和 `UNDO_OWN | UNDO_ANY` 两种 grant，分别构造文档、树和跨 DAG 控制请求。

合并后的上下文测试 `commands/control/branches.rs:137–143,189–234` 已经包含纯 `UNDO_OWN` 的部分验证。这里指出的是独立 oracle 差分的覆盖范围。

---

### SHOULD_FIX 6 — 随机历史没有验证“编辑后移入垃圾桶”的完整往返

**位置**　`oracle_commands/control.rs:114–207,340–409,476–490`

**契约**　`2-s2.md` §2.9

> an intent that edited a document, then moved it to `TRASH`: its undo (trashed to live), then its redo (live to trashed)

**反例**

同一个 `K` 先插入 `+`，再把文档移入 `TRASH`。Undo 同时恢复位置并隐藏 `+`。Redo 应再次移入垃圾桶，并恢复 `+`，两个 DAG 的 `visible_changed` 都为 `true`。

**失败机制**　现有 facet 只要求某文档在一侧存活，没有约束前后命令是否针对同一组控制 op，也没有约束文档的实际变化。

重放中只有一次 redo 使受控文档从 live 变为 trashed，即 `seed 52 / step 17`。该例：

- 树控制的目标是 `(E,3)`。
- 文档控制的目标是 `(P,3)`。
- 文档通过祖先进入垃圾桶。
- 文档的 `visible_changed` 为 `false`。

因此它不能替代签署文本中的完整往返。

**影响**　若 builder 在 redo 后文档进入垃圾桶时错误地强制文档 flag 为 `false`，这份差分不会发现。

**最小修复**　增加固定往返，使用第一次 Undo 返回的精确 ID 集合作为 redo 的 targets，同时验证两次请求的两个 flags。

合并后的 `commands/control/multi.rs:95–116` 已有对应的独立 builder 测试。

---

### NICE_TO_HAVE 1 — 还有四处覆盖标签比实际条件宽

| 位置 | 契约、反例与影响 | 最小修复 |
|---|---|---|
| `oracle_commands/control.rs:518–520` | `2-p5.md` §6d 要求 “within `closure_L(B)` and visible on the branch”。`156/25` 的 `(P,10008)` 在 MAIN 的闭包中只有不可见控制 op，仍计为 control-only。61 次中误计 1 次。 | 同时要求 `visible(op,on)`，并明确匹配 Undo 或 Revert。 |
| `oracle_commands/control.rs:476–480` | `1b-undo.md` §1 规定 “Covering, targets and positions use it”，这里的 it 是 replay past。`94/18` 和 `94/19` 中，重复的树 Undo 已是两个现有 head 的祖先，仍计为 concurrent。 | 在请求前的视图中找一个与目标 op 双向均不可达的见证。 |
| `oracle_commands/control.rs:455–457` | `1b-undo.md` §5 V2 要求 “one `Undo` per DAG”。`0/13` 实际有树和三个文档，共四个 DAG，却计为 `three DAGs`。 | 改名为 `at least three DAGs`，或分别统计 3 和 4。 |
| `oracle_commands/main.rs:514–525` | `2-s2.md` §2.6 要求 “`auth_deps` are minimal”。`1/22` 的树和 `x` 没有 witness，`z` 有 grant witness，却标为 `committed, no witness`。重放有 121 次类似情况。 | 明确标成 `first op has no witness`，或按整个请求区分全无、部分、全部。 |

这些问题影响覆盖证据的可信度。逐 op 的 body 比较仍然有效。

---

### NICE_TO_HAVE 2 — 文本结果检查没有比较作者和版本

**位置**　`oracle_commands/edit.rs:169–189`，`oracle_commands/control.rs:89–94`

**契约**　`2-s2.md` §2.4

> for a document, the ordered `(CharId, scalar, author)`

**反例**　`E` 插入字符，`P` 撤销再重做。恢复后的读视图返回正确的字符 ID 和内容，但把作者错误标成 `P`。

**失败机制**　`check_text_at()` 展开 `TextRun` 时只读取 `op`、`offset` 和 `len`，没有检查 `author`，也没有比较文档页的 `version`。`deve-core/src/read.rs:103–121` 确实提供作者字段。

**影响**　即使控制决策和 receipt 正确，恢复后的可观察作者归属错误仍可漏过。树检查已经比较了版本，文本检查的强度较低。

**最小修复**　展开 `(CharId, author)` 后与 `world.ops[&id.op].author` 比较，顺便断言当前文档版本。无需改变 oracle 的控制语义。

---

### NICE_TO_HAVE 3 — `effective()` 有不必要的分配和深递归

**位置**　`oracle/control.rs:47–68,95–116`

**契约**　`1b-undo.md` §2

> All definitions below are evaluated in reverse topological order of `V`.

**反例**　合法的单目标链：

```text
Insert → Undo → Revert(Undo) → Revert(Revert) → …
```

**失败机制**

- 每个 `effective()` 都扫描整个 `reverts`。
- 先收集一个临时 `Vec`，再调用 `any()`。
- 单目标长链会产生二次量级的扫描和线性递归深度。
- `level()` 对 Revert 的递归，在当前命令路径中不可达。`redo.ops` 在第 165 行已经限制目标只能是 Undo。

**影响**　现有小历史不构成正确性问题。长链会明显增加 oracle 的成本，并存在栈耗尽风险，具体阈值未验证。

**最小修复**　先删除临时 `Vec`，直接使用迭代器的 `any()`。若需要扩展长链测试，再按逆拓扑顺序处理有效性。Rust 官方确认 [`Iterator::any` 会短路](https://doc.rust-lang.org/std/iter/trait.Iterator.html#method.any)，[线程栈大小受到平台和配置限制](https://doc.rust-lang.org/std/thread/index.html#stack-size)。

## 二、Oracle 判定审查

以下结论适用于当前 oracle 声明的输入域，即规则 v1、已准入历史、已解码命令和首次请求。

| 判定 | 位置 | 结论 |
|---|---|---|
| Session、containment、拒绝顺序 | `oracle/command.rs:381–401`，`oracle/control.rs:127–225` | 符合。先 session，再显式 heads，再 B 的目标，再授权、所有 G9、preview。 |
| Undo candidates | `oracle/control.rs:134–160` | 符合。作者与意图同时匹配，只取可见的 Insert、Delete、Move。 |
| Redo targets | `oracle/control.rs:161–179` | 符合。空集合、未知、不可见、仅 C 拥有及非 Undo 均拒绝。按 DAG 分组，不要求目标仍有效。 |
| `parents` | `oracle/control.rs:187–201`，`oracle/edit.rs:129–140` | 符合。从 B 的可见视图按 R 求精确 heads，未将 L heads 当作 parents。 |
| `auth_deps` | `oracle/command.rs:212–221` | 符合。剔除父闭包和其他 witness 已覆盖的依赖。 |
| V3 level 和 grant | `oracle/control.rs:94–116,171–185` | 符合。其他作者的 Undo 要求 ANY，同作者继承原级别，全请求取最高级别。 |
| grant 筛选 | `oracle/command.rs:257–339` | 符合。检查授权范围、撤销、租约、时钟、L 支配关系和最小 ID。 |
| G9 | `oracle/control.rs:202–206`，`oracle/change.rs:224–234` | 符合。检查实际编码长度，报告首个超限 DAG、精确父数、字节数和限制。 |
| T₀/T₁ | `oracle/control.rs:216–226`，`oracle/edit.rs:179–200` | 符合。T₁ 存活直接通过，否则按 T₀ 判断。拒绝原因取自 C。 |
| `visible_changed` | `oracle/control.rs:118–123,208–233` | 符合。文本比较完整有序身份，树比较位置、父和名称，重复 ID 不会再施加一次。 |
| Revert chains | `oracle/control.rs:44–92` | 符合规则 v1。递归使用有效 Revert，覆盖沿 R 闭包计算。 |
| 详情 | `oracle/edit.rs:166–200`，`oracle/command.rs:320–339,359–379` | 核对了 `0000`、`0003`、`0010` variant 2、`0011`、`0012`、`0013`，未发现字段、节点或排序错误。 |

### 三个值得特别确认的细节

**DAG 排序正确。** `Dag = Option<NodeId>` 配合 `BTreeMap`，树的 `None` 排在全部文档之前。`NodeId` 派生字节序 `Ord`，与 S1 的 `0x01` 树、`0x02` 文档顺序一致。已核对固定工具链对应的 [Rust 1.97 Option 源码](https://github.com/rust-lang/rust/blob/1.97.0/library/core/src/option.rs#L371-L375) 和 [BTreeMap 源码](https://github.com/rust-lang/rust/blob/1.97.0/library/alloc/src/collections/btree/map.rs#L36-L46)。

**文档创建 witness 最终总会被消掉。** 合法的文档控制请求至少有一个匹配的文档 op。B5 §B.3 已保证它的 L 过去包含文档创建，精确 R heads 又覆盖该 op。因此文档创建已经可以从 parents 到达。不能要求随机差分产生一个保留创建 witness 的合法文档控制 op。

**Revert 的有效性判定正确。** 我在内存重放中分别使用逆拓扑消除和与 oracle 对应的递归定义，共比较 39,164 次视图计算，没有出现撤销集合分歧。规则 v1 不允许 epoch manifest，因此这里使用单个有效性布尔值符合 `1b-undo.md` §2 的适用条件。

## 三、重构有没有改变旧判定

**没有发现旧输入域内的行为变化。**

| 文件 | 旧实现 | 新实现 | 等价性判断 |
|---|---|---|---|
| `oracle/command.rs:142–198` | 从每个 Undo 沿 parents DFS，收集匹配 op | 使用统一的 `control::undone` | 无 Revert 时所有 Undo 有效。旧代码可能把控制 op 本身放入 undone，但随后直接跳过控制 op，不影响 Move。 |
| `oracle/edit.rs:166–200,224–238` | 内联构造冲突和判断文档状态 | 提取 `conflict()`、`document_state()` | 四个状态分支、拒绝代码、B/C、text/tree heads、节点集合和范围检查优先级保持一致。 |
| `oracle/fugue.rs:52–60` | 从预计算的 `pasts[u]` 筛选 Insert/Delete | 沿 parents 重新计算覆盖 | `pasts[u]` 和新 DFS 得到同一个 R 闭包。合法文本 DAG 中不存在 Move。 |
| `oracle/change.rs:8–9` | 注释排除 Revert 历史 | 删除旧限制 | 没有执行逻辑变化。 |
| `oracle_commands/change.rs:548–589` | 树测试专用四线程分发 | 提取 `on_threads()` | 仍以模 4 分配 0–159，合并计数并比较同一结果集合。 |
| `oracle_commands/edit.rs:164`、`main.rs:23` | 内部 helper | 调整可见性、加入模块 | 没有改变原测试判定。 |

加入 Revert 后的行为属于有意扩展。树仍先从完整 DAG 计算 Lamport 顺序，再过滤被撤销的 Move。文本仍在原始 parent 版本上确定删除目标，隐藏节点继续参与插入定位。

外部核对也支持这两个基础算法。FugueMax 的右兄弟顺序与 [Weidner、Kleppmann 原论文 §5.3](https://arxiv.org/pdf/2305.00583#page=8) 一致。树移动的自指和祖先检查与 [Kleppmann 等人的原论文第 5 页](https://martin.kleppmann.com/papers/move-op.pdf#page=5) 一致。仓库额外规定的撤销语义仍以签署文本为准。

## 四、随机差分实际上覆盖了什么

### 独立重放的结果分布

| 结果 | Undo | Redo |
|---|---:|---:|
| committed | 725 | 488 |
| EmptyUndo / InvalidRevert | 866 | 531 |
| UnknownBase | 130 | 17 |
| SigningRefused:NoGrant | 406 | 301 |
| SigningRefused:Revoked | 141 | 84 |
| SigningRefused:LeaseExpired | 41 | 31 |
| ClockUnavailable | 45 | 26 |
| BaseNotRepresentable | 42 | 28 |
| TargetUnplaced | 91 | 26 |
| TargetTrashed | 81 | 37 |
| BaseConflict:MovedToTrash | 18 | 5 |

因此，`control.rs:586–602` 所列的结果类别，在独立重放中全部出现。

### 确实具有区分能力的历史

| 历史 | 重放证据 |
|---|---|
| 三个、四个 DAG 的成功请求 | 分别 56、10 次 |
| 部分 DAG 可见变化、部分不变 | 156 次 |
| 全部无可见变化 | 594 次 |
| 相同文本、不同字符身份 | `21/15`，`y` 的文本仍为 `aa`，flag 为 true |
| T₀ 与 T₁ 需要分别判断不同文档 | `159/14`，`x` 从 live 到 unplaced，`y` 从 trashed 到 live |
| 两侧均死且两侧原因不同 | 8 次，例如 `1/8` |
| 多个死亡文档且拒绝代码不同 | 7 次，例如 `100/18` |
| 跨 DAG 有不同 V3 级别且成功 | 41 次，其中 3 次选择不同级别会得到不同的可用 grant |
| 最高级别必须来自同作者此前的 ANY Undo | 115 次成功 redo |
| R heads 超出按 L 简化后的集合 | Undo 30 个 DAG，redo 18 个 DAG |
| 文档和树相关历史中存在 Revert of Revert | 分别 67、133 次 DAG 检查 |
| 后续 DAG 才触发 G9 | 32 次 |
| 已失效 Undo 仍被有效地选作 redo 目标 | 111 个文档 DAG 的目标全部已失效 |

`a redo of both authors' undos` 确实出现了 53 次，但其中 21 次所有目标实际都要求 ANY。不能把“两位作者”直接当作“V3 混合级别”的证据。

### 随机历史没有覆盖的契约边界

除了前述发现，还有以下边界。

| 边界 | 原因 |
|---|---|
| 同一个 request ID 的重发、撤销后重发、RequestConflict | `main.rs:411–417` 每次分配新 ID。重复命令只能验证 op duplicate。 |
| 租约精确边界 | term 只有 0、50，时钟只有缺失、0、60 秒。不能区分 `<` 与 `≤`。 |
| 互相支配的主机授权 | `change.rs:32–55` 的随机主机 grant 都是 genesis 的直接子节点。 |
| 控制命令的错误 session、未绑定作者 | 固定使用主机 K 和已绑定作者 P。 |
| 另一 proposal 对 proposal 的不可见性 | 只有 MAIN 和 B。 |
| 真正超过 1 MiB 的控制 body、宽 target set、分页 receipt | 注入 320 字节限制，redo 最多从少量目标采样。`main.rs:659` 还显式限制为单页。 |
| 唤醒 pending op、容量 hold、签名失败、恢复失败 | `World` 只保存 admitted ops，测试 signer 总成功。 |
| E10 的严格并发双 Undo，且只取消其中一个有效 Undo | 重放找到了后续 Undo 仍遮蔽原意图的例子，但没有找到满足完整并发条件的区分性例子。 |

最后一项已在合并后的 `commands/control/vectors.rs:45–93` 中有固定测试。唤醒和容量问题也分别有 `commands/control/trial.rs:151–212,214–267`。这些独立测试的存在不能改变本次 oracle 差分的实际覆盖范围。

## 五、两个固定测试是否正确

补丁中没有发现两个被修改以修复原缺陷的既有测试。这里将问题中的两个 fixed tests 理解为新增的两个确定性测试。

### `control_vectors()` — 正确

`oracle_commands/control.rs:605–643`

- `store_S` 与冻结向量一致。
- RD1 使用 `intent=2009` 和空 targets，预期记录 `InvalidRevert`。
- UN1 使用 `intent=2008`，目标是 `t0` 的 `(P,7)`。
- 精确 parents 为 `{t0}`，最小 `auth_deps` 为 `{gH}`。
- 编码 body 为 317 字节，独立复算出的 OpId 为 `25482bfe…`，与 `vectors.json` 相符。
- `visible_changed=true` 符合撤销 `ab` 的实际效果。

先运行拒绝的 RD1 不会改变 `store_S` 的已准入 op 集合，因此不污染随后 UN1 的判定。

### `unplaced_in_the_base_and_trashed_now()` — 正确

`oracle_commands/control.rs:645–713`

它正确构造了 `1b-undo.md` §6 E12 的祖先未放置情形。

| B | C | 预期 |
|---|---|---|
| 祖先未放置 | 祖先未放置 | `TargetUnplaced` |
| 祖先未放置 | 祖先在 TRASH | `TargetTrashed` |
| 祖先已恢复 | 祖先在 TRASH | `BaseConflict:MovedToTrash` |

最后仅撤销树的 trash move，不涉及文档控制，预期只有 `(Tree,true)`，正确。

该测试对拒绝原因有独立常量断言，具体 detail 则通过共享差分框架比较。若要进一步降低共同错误风险，可以手工固定 E12 的两个 `TreePositions`，包括未放置目录和仍指向该目录的文档。

## 六、NEEDS_VERIFICATION

### 1. Oracle 的独立来源尚不能从提交历史完全证明

**位置**　`oracle/control.rs:1–7`，`2-p5.md` §The oracle

> written by Claude from the signed spec, before or beside Codex's builder and never from it

可以确认：

- oracle 与 builder 具有共同父提交 `6cd52b1c2`。
- oracle 提交时间为 20:32:02，builder 提交时间为 22:23:58。
- oracle 使用显式历史、独立闭包、直接树重放和文本解释器。
- 没有发现 `World::control()` 调用 builder 的判定逻辑，也没有发现只能从 builder 行为解释的规则。

不过，提交时间不能证明作者从未查看过另一工作树中的未提交实现。要完全核实这个过程要求，需要原始编写会话的读取记录或隔离执行记录。

另外，`main.rs:658` 使用生产 `codec::encode_detail()` 构造预期字节，`oracle/control.rs:213` 使用生产 op encoder。这是共享编码依赖，尚无证据表明它导致了判定来源违规。若编码器自身有缺陷，双方仍可能共同接受错误字节。

### 2. Rust 实际执行与负向控制尚未验证

**位置**　`oracle_commands/control.rs:555–603`，`2-p5.md` §The oracle

> Negative controls, each a named mutant, its failing test, and the restored pass checked by SHA-256

独立重放没有替代实际 Rust 引擎、签名路径、reference Ledger 或持久化测试。

要确定实际执行结果，需要在合并后的 `47dfb7338` 上运行：

```bash
cargo test --locked -p deve-core --test oracle_commands -- --nocapture
cargo test --locked -p deve-core --test commands -- control::
```

还应验证上述混合 duplicate、额外 capability 和混合非法 base 三个 mutant。

单独的 `11f0ce523` 中，`src/command/mod.rs:246` 仍将 Undo 和 Redo 分派为未实现。因此应区分 oracle 编写提交和具备被测实现的集成提交。

## 七、未覆盖范围

- 未执行 Cargo、Clippy、完整工作区测试、acceptance matrix 或修改源码的 mutation testing。
- 未验证实际线程栈耗尽阈值、超长 Revert 链和大规模历史的资源消耗。
- 未审查 builder 提交本身的正确性，仅将其实现和测试作为覆盖上下文。
- 未独立验证底层签名、哈希、存储编码器以及 reference Ledger 的完整正确性。
- 未审查协议解码、CLI、未来 epoch manifest 和规则 v2。

**总体判断**　当前 oracle 可以作为规则 v1 下控制命令的独立语义参考。最优先补充混合重复、混合非法 base、纯控制权限三个确定性反例，并修正错误 facet。现有证据足以支持本次代码审查无 blocker 的结论，尚不足以证明完整验收已经通过。

PASS
