> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Narrow review of D74's second change to `restore` (`1ec311b34..a5065dfe8`) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). PASS, no blocker. Its two should-fixes and three notes are fixed in the commit that adds this record. It could not run the tests; its counts come from its own replay of the seeds. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

**未发现生产代码的 blocker。** `Restore` 的新判断符合 D74，错误优先级、拒绝详情和授权顺序均正确。但发现 **2 项 SHOULD_FIX、3 项 NICE_TO_HAVE**，其中一项是可以用具体种子复现的差分测试覆盖回退。

已核对 HEAD `a5065dfe80c261e0b56c8c4052172dc61383ee6a`、父提交、分支及干净工作树。实际 diff 与提供的 `change.diff` 逐字节一致。审查范围严格限定在这六个文件的改动及其直接影响。

## 一、审查发现

### SHOULD_FIX — 差分测试丢失了区分提案分支与 MAIN 的一种既有能力

**位置与证据** — [oracle_commands/change.rs:437–445](../../crates/deve-core/tests/oracle_commands/change.rs)、[states.rs:297–324](../../crates/deve-core/tests/commands/tree_change/states.rs)。

我独立实现了内存重放模型，按仓库的 `SplitMix64`、操作编码、OpId 排序、分支可见性、Undo 和命令判定分别重放改动前后的 160 × 28 个样本。

旧生成器的 `seed=132, step=15`（从零计数）有如下状态，ID 显示末八位。

| 项目 | 状态 |
|---|---|
| 命令分支 | 提案 B |
| 节点 | `37692d77` |
| 目标 | `dd953a71` |
| 基准版本 | 节点直接位于 `TRASH` |
| 提案当前版本 | 节点位于 `dd953a71` |
| MAIN 当前版本 | 节点位于 `ROOT` |
| 正确结果 | `AlreadyAchieved` |

新生成器在相同种子和步骤得到 `NotTrashedInBase`。

更重要的是，在新生成器全部 4,480 个样本中，对于已经通过基准检查、当前不在 `TRASH` 的 restore，我没有找到任何一例使下面两个判断产生不同结果。

```rust
parent_on_proposal == Some(dst)
parent_on_main == Some(dst)
```

旧生成器有一例。只增加一次 `rng.below(40)` 抽样、禁止实际注入历史，也足以丢失它。

**失败机制** — 假如未来把新增分支中的父节点比较错误地改为读取 MAIN，现有差分样本将无法识别这个变异。固定测试 `proposal_commands_read_the_proposals_trees` 的 restore 场景中，节点仍在提案的 `TRASH`，走的是构造新 Move 的分支，也无法补上这个缺口。

**影响** — 新增的两个 facet 虽然覆盖了提案上的隐藏节点，却没有覆盖提案自身改变了 restore 是否已经达成的情况。原有 outcome 集合全部保留，仍可能发生这种覆盖回退。

**最小修复** — 增加一个确定性提案测试。让提案先删除节点，取得基准，再仅在提案内将其恢复至 `D`，保持 MAIN 的节点在其他目录。旧基准上的 `restore(n,D)` 必须零操作成功。再仅于提案撤销 `D` 的创建，验证 `NodeNotPlaced:dst`，同时检查 MAIN 不变。

不必仅为保留旧种子而重写整个生成器。

### SHOULD_FIX — 新验收行的结果承诺缺少必要前提

**位置与证据** — [flows.toml:3467–3485](../acceptance/flows.toml)，尤其第 3469 行。对照 [2-s2.md:777](../work/2-s2.md)、[1491](../work/2-s2.md)、[1505](../work/2-s2.md)。

当前 outcome 仅要求节点在 B 中位于 `TRASH`，在 C 中位于目标目录，而该目录或其祖先因 Undo 失去位置。随后承诺拒绝为 `NodeNotPlaced:dst`，并承诺 Undo 前同一 restore 已经达成。

至少有三个边界需要明确。

1. **目标在 B 之后才创建。** 先删除 `n` 并保存 B，再创建 `D`，将 `n` 移入 `D`，撤销 `D` 的创建。满足当前 outcome 所写状态，但 [tree.rs:242–244](../../crates/deve-core/src/command/tree.rs) 返回 `NodeNotInBase`。
2. **Undo 前没有有效授权。** 即使当时 `D` 已放置且 `n` 正在其中，也可能得到 `SigningRefused` 或 `ClockUnavailable`。这由 D74 之外仍然有效的 owner item 3(e) 决定。
3. **重复同一 request ID。** 若 Undo 前的成功收据已经记录，原 key 和 digest 的重发会直接取回旧收据。固定测试每次递增请求 ID，实际验证的是相同命令参数下的新请求。见 [tree_change/mod.rs:159–166](../../crates/deve-core/tests/commands/tree_change/mod.rs) 和 [store/command.rs:170–182](../../crates/deve-ledger/src/store/command.rs)。

**影响** — 行的绑定有效，但其自然语言承诺比签署合同和测试实际证明的范围更宽。

**最小修复** — 收窄 `outcome`，明确 `dst` 在 B 中、Undo 前路径已放置、成功时授权有效、两次判定使用独立请求。例如：

> Given a node under TRASH in B and a destination known in B, an authorized fresh restore is already achieved while the node is in that placed destination in C. After an undo removes the position of the destination or an ancestor, a new request with the same arguments returns NodeNotPlaced:dst naming the destination and the path breaker, and a fresh read finds the tree unchanged.

现有测试可以支撑这个范围。

### NICE_TO_HAVE — 新测试仍允许只检查一层祖先的错误实现存活

**位置与证据** — [states.rs:178–190](../../crates/deve-core/tests/commands/tree_change/states.rs)、[oracle_commands/change.rs:219–233](../../crates/deve-core/tests/oracle_commands/change.rs)。

固定测试和定向生成历史都采用两层目录。我重放得到的 53 个 D74 隐藏目标样本中，19 个断在 `dst` 自身，34 个断在 `dst` 的直接父目录，没有更远的断点。

**失败机制** — 以下变异仍能满足这些断点断言。

```rust
// 已发现路径断裂，却错误地假定断点至多高一层。
let broken = current.node(dst).map_or(dst, |e| e.parent);
Reject(Code::NodeNotPlacedDst, vec![dst, broken])
```

实际反例为 `ROOT/A/M/D/n`，撤销 `A` 的创建，要求恢复到 `D`。正确详情包含 `{D,A}`，该变异返回 `{D,M}`。

另一个未覆盖边界是 `dst` 在 B 中已经失去位置、在 C 中重新获得位置。错误地把 B 中是否有位置加入成功条件，也可能逃过当前样本。

**影响** — 生产实现的 `broken_path` 确实遍历完整路径，当前结果正确。现有测试对任意深度及 B、C 位置独立性的回归保护不足。

**最小修复** — 在固定测试中插入一层中间目录，断言详情跳过仍有位置的中间节点。再增加一个 B 中目标已知但无位置、C 中路径恢复的成功例。

### NICE_TO_HAVE — `way_back` 不能保证恢复原状态，尤其在提案上

**位置与证据** — [oracle_commands/change.rs:441](../../crates/deve-core/tests/oracle_commands/change.rs)、[531–535](../../crates/deve-core/tests/oracle_commands/change.rs)。

`world.tree(MAIN)` 构造新的 `BTreeMap`。对其调用 `remove` 只取出该临时树中的原位置，不会修改 oracle 的操作历史，这符合 [Rust `BTreeMap::remove` 官方定义](https://doc.rust-lang.org/std/collections/struct.BTreeMap.html#method.remove)。

问题出现在随后追加的 peer Move。

| seed / step | 注入前 | way-back 后 |
|---|---|---|
| `5 / 13` | MAIN 中节点无位置 | `ROOT/a` |
| `55 / 18` | MAIN 为 `ROOT/b`，提案为 `TRASH/b` | 提案变为 `ROOT/b` |
| `105 / 2`、`105 / 13`、`143 / 4` | 节点无位置 | `ROOT/a` |

**失败机制** — `None` 被转换为一个真实位置。同时，MAIN 上的回移可以改变提案的有效位置。新增目录、Undo 和历史头也持续留在后续样本中。

**影响** — 当前命令在回移之前已经完成比较，故不会掩盖当前命令的错误。但后续随机历史发生了额外变化，注释所称的 “To where it was” 并非总是成立。

**最小修复** — 至少将注释改成尽力恢复 MAIN 原位置，并明确无位置时的处理。若希望保持原随机历史，最简单可靠的办法是把 D74 定向场景放在独立的 `Case` 中。

### NICE_TO_HAVE — Step 4 对随机历史的描述不够准确

**位置与证据** — [2-p5.md:874](../work/2-p5.md)。

记录称随机操作从未把 `TRASH` 中的节点移回无位置目录。

在新生成器的 `seed=7, step=3`，此前没有发生定向注入，普通 `random_tree_op` 已经产生如下历史。

- Step 0 将 `0a373eb7` 移至 `TRASH`。
- Step 2 撤销目录 `e328e424` 的创建。
- Step 3 将 `0a373eb7` 移入 `e328e424`。

该步随机选中的命令是 move，因此没有形成 D74 的 restore 判定样本。

**影响** — 容易混淆生成目标状态和实际执行目标命令。旧种子的独立重放确实没有发现对应的自然 D74 判定，这足以支持加入定向历史。

**最小修复** — 将记录改为此前的固定随机集没有覆盖该 restore 判定，因此以约 `1/40` 的概率注入该历史。

## 二、生产代码与签署文本核对

### 1. 判断顺序正确

[tree.rs:201–269](../../crates/deve-core/src/command/tree.rs) 实现的顺序符合 S2 §2.5、D74 和 owner item 3(d)。

| 可达状态 | 正确结果 | 实现 |
|---|---|---|
| B 未知或分支不可见 | `UnknownBase` | 符合 |
| `n` 或 `dst` 的创建不在 B | `NodeNotInBase`，先检查 `n` | 符合 |
| B 中 `n` 不在 `TRASH` 下 | `NotTrashedInBase` | 符合 |
| C 中已离开 `TRASH`，无位置或父节点不同 | `NodeChanged:parent` | 符合 |
| C 中父节点相同，目标路径断裂 | `NodeNotPlaced:dst` | 符合 |
| C 中父节点相同，路径正常 | 经授权后 `AlreadyAchieved` | 符合 |
| C 中仍在 `TRASH` | 继续检查目标位置、类型、环和重名 | 符合 |

特殊目标也没有发现反例。

- `ROOT` 自身已放置，直接子节点可以成功。
- `TRASH` 在节点仍被删除时返回 `NodeNotPlaced:dst`。节点已离开时，父节点不可能仍为 `TRASH`，因此优先返回 `NodeChanged:parent`。
- `dst == n` 时，若仍在垃圾树中，目标位置检查优先失败。若已离开，无环性保证父节点不等于自身。
- 文档不能成为合法树边的父节点，见 [1b-b5.md:51](../work/1b-b5.md)。因此新分支不再检查目标类型符合可达状态约束。
- B 中创建已知、位置已撤销的目录仍可按 ID 解析。最终放置状态由 C 决定。
- 提案使用自身可见树，包括 MAIN。当前树缓存同时核对分支与 heads，见 [cache.rs:326–331](../../crates/deve-core/src/cache.rs)。

在 `parent(n) = dst` 时，`n` 已拥有一条指向 `dst` 的有效边，故 `n` 可达 `ROOT` 当且仅当 `dst` 可达 `ROOT`。该推理依赖单父、无环和保留节点不可移动三个条件。实际内核在 [moveop.rs:983–1015](../../crates/deve-crdt/src/tree/moveop.rs) 保持这些条件，也与 [Kleppmann 等原论文 §4.1](https://martin.kleppmann.com/papers/move-op.pdf#page=8) 的森林不变量一致。

### 2. 拒绝详情与授权正确

[tree.rs:58–71](../../crates/deve-core/src/command/tree.rs) 对节点 ID 排序和去重，并分别取得 B、C 的位置。

因此：

- 目标自身无位置时，详情只出现一次 `dst`。
- 祖先无位置时，详情包含 `dst` 和真实断点。
- 父节点错误时，只包含 `n`。

符合 [S1 §3，0x0012](../work/2-s1.md)。

[tree.rs:352–377](../../crates/deve-core/src/command/tree.rs) 先处理字段错误，再执行 `signing(base.branch, Caps::TREE)`，最后才能返回零操作成功。授权未被绕过。

## 三、Oracle 与变异测试

Oracle 的树重放、祖先遍历和位置集合构造独立于 builder。`above` 使用完整路径判断是否包含 `TRASH`，builder 则检查第一个断点是否直接指向 `TRASH`。两者在合法森林上等价。

新增 restore 分支的控制流非常相似，存在共同误读的可能。因此我额外采用从各个根向下求可达集的独立模型，枚举四个目录、一个文档及保留节点构成的所有合法父映射。

| 检查 | 结果 |
|---|---:|
| 无环森林 | 7,203 |
| 节点与目标组合 | 252,105 |
| 匹配父节点但仍隐藏的组合 | 5,488 |
| 断点高于目标直接父节点的组合 | 336 |
| 模型中的判断或断点差异 | 0 |

这是独立的有限状态枚举，不能替代实际 Rust 执行。

三个指定变异均有明确的失败见证。

| 变异 | 固定测试证据 | 差分模型中可区分的样本 |
|---|---|---:|
| 仅凭父节点返回成功 | `states.rs:167,176,187` | 53 |
| 先判断目标放置，再比较父节点 | `states.rs:188–190`，以及 `priority.rs:194–205` | 44 |
| 详情仅包含目标 | `states.rs:187` | 34 |

固定测试的 `reject` 会比较完整详情、零操作和独立读取的树及版本，`achieved` 还检查原基准保持不变。见 [tree_change/mod.rs:169–202](../../crates/deve-core/tests/commands/tree_change/mod.rs)。

## 四、生成器与验收绑定

### 生成器

独立重放结果如下。

| 指标 | 旧版本 | 新版本 |
|---|---:|---:|
| 命令总数 | 4,480 | 4,480 |
| 不同方法与结果组合 | 72 | 72 |
| 定向注入 | 0 | 104 |
| 目标自身无位置 | 0 | 19 |
| 目标上方目录无位置 | 0 | 34 |
| 注入后请求其他父节点 | 0 | 51 |
| `unknown` 实际触发 | 0 | 0 |

原有十个 facet 在新模型中仍全部出现。

`unknown` 限制有合理依据。V4 要求新父节点的创建属于 replay past，允许创建已知但当前无位置的节点。见 [1b-undo.md:206–210](../work/1b-undo.md)。当前生成历史的额外授权依赖仅指向治理操作，所以使用 `closure_all` 在这里不会额外引入不合格的树节点。

扩展到规定范围之外时，我在 `seed=1363, step=16` 找到了需要该限制的旧基准重命名。它原本会沿用新建目录作为父节点，但所选旧版本尚不知道该目录。

两个新 facet 在当前 oracle 下分类正确。它们要求 restore 已经遭遇位置拒绝、当前父节点匹配且路径不包含 `TRASH`，随后通过路径末端区分直接断点和祖先断点。

另一个需要区分的边界是 `restore_and_hide` 的 MAIN 操作不保证在任意提案基准上取胜。扩展种子 `278, step=10` 中，提案与 MAIN 在相同 Lamport 高度竞争，提案的操作排序靠后，使 B 中节点仍在 `ROOT`，最终返回 `NotTrashedInBase`。规定的 160 个种子没有触发这个情况，现有 facet 也不会将其误计为隐藏恢复。

### 验收矩阵

除第一节指出的 outcome 前提外，新行的结构与绑定均成立。

| 字段 | 核对结果 |
|---|---|
| `spec` / `quote` | S2 唯一标题，81 字符引文唯一命中第 1505 行 |
| `control` | Step 4 标题存在，引文唯一命中第 896 行 |
| `inputs` | 三个文件均存在、受 Git 跟踪，无符号链接重定向 |
| `covers` | `C6`、`T8`、`tree.restore` 与合同匹配 |
| `features` | `deve-core/testkit` 已声明 |
| `tests` | 源码和现有测试二进制 `--list` 均存在精确测试名 |
| `state` / `mode` / `lane` | `required`、`automated`、`pr` 合法 |

`deve-core::commands` 也符合 [nextest 官方的集成测试 binary ID 规则](https://nexte.st/rustdoc/nextest_metadata/struct.RustBinaryId#method.from_parts)。

Step 4 所列 27 个提升为 required 的既有行和 10 个新增行数量正确。列出的 72 个 commands 测试、4 个 oracle_commands 测试与矩阵绑定一致。相关 library 测试、ledger 测试及引用的审查文件均能在源码树中找到。

## 五、验证边界

**独立完成** — Git 基准和 diff 核对、`git diff --check`、合同与源码追踪、TOML 解析、测试名称发现、有限状态枚举、两版固定种子的内存重放和额外反例搜索。

**未独立执行** — Rust 编译、cargo test、clippy、完整 acceptance lint/check，以及实际修改 Rust 源码进行的变异测试。固定测试和差分测试均会创建临时数据库，本次遵守只读限制。现有二进制仅用于列出测试名称，其构建来源未作为当前提交的执行证明。

[2-p5.md:904](../work/2-p5.md) 的 203 行通过记录明确属于历史提交 `b2ba7901f`。当前矩阵有 204 个 required 行，该历史记录不能证明新增行已经通过。作者报告的运行和负对照均未计入我的独立验证。

审查结束时工作树仍然干净，没有修改任何文件。

## Verdict

**PASS / no blocker**
