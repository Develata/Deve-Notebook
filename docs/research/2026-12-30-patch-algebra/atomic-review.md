# 与当前实现对照，先动哪几处

2026-12-30 · [四种操作的统一模型](atomic-undo.md) · [研究入口](README.md)

**保留现有正文与目录求值算法。优先重画两条边界，哪些事件能进入这个版本，哪些内容必须整批发布。** 前者决定历史 fork 能否隔离，后者决定远端会不会看见半次撤销。按键和 Agent 只是选择目标的不同入口。即使完全不兼容旧格式，也没有理由重新发明字符定位和并发遮挡。

核对基线为 `1cfccb2766e9be12bbcda48a11964ffb85442bb8`。与当时本地 main `ec8b84a52400cdab8a54812785f716398bdd6e88` 对比，`crates`、`apps`、`docs/work/1b-undo.md`、`2-s2.md`、`6a-editor.md` 无差异。下面区分现行 v1 代码、[采纳规范草案](../../work/adoption-spec.md) 和这次从零设计的候选。未改产品、ADR、协议或验收矩阵，未估工期。

## 1　沿一条 Ctrl-Z 往下查

| 位置与本次读到的事实 | 对候选设计的含义 |
|---|---|
| [Shell](../../../crates/deve-shell/src/commands.rs#L309) 调用 [编辑器](../../../crates/deve-editor/src/editor/input.rs#L201) 的 undo/redo。后者将选中的步骤排进工作队列 | 保留关闭输入批次、排队、丢失通知。按钮只交范围，不各自维护历史 |
| [Steps](../../../crates/deve-editor/src/editor/steps.rs#L9) 用有序 StepId，`to_undo` 逆序取未被请求撤销者，`to_redo` 按最近的撤销号挑。`review` 与 `end_redos` 处理在途、失答与新输入 | 已经保留原步骤顺序。把“恢复后移到队尾”的反例用于评估另一种算法，不能据此给当前编辑器定缺陷。扩展每步的原作者、范围和组内地址，多个入口共用同一份确认状态 |
| [用户端提交](../../../crates/deve-client/src/submission.rs#L120) 把撤销目标作者固定为本人，重做提交单元素集合。[编辑器契约](../../work/6a-editor.md#undo-and-redo) 限定这段工作流 | 要让直接 Agent 进入前台选择，须打通归属与授权。不能把“用了同一台机器”当作同一作者。独立 peer 的未采纳工作没有主线快捷步骤 |
| [核心命令](../../../crates/deve-core/src/command/control.rs#L16) 已接受一个 IntentKey 或一组旧 Undo ID。它在选定基线上按 DAG 展开，选一个足够的授权，分别构造操作并预览树与正文。[S2 §2.4](../../work/2-s2.md#24-undo-and-redo) 支持一次命令跨文档 | 保留选基线、单授权、预览、拒绝路径。把 `BTreeMap<ViewTarget, Payload>` 改成逻辑上一份冻结计划允许同一 DAG 多项。预览看每个受影响对象的整批净变化。历史调用与按键共用冻结目标的规则 |
| [Op](../../../crates/deve-model/src/op.rs#L11) 有单个 Target 及其 parents，单个 Undo 只带一个键，Revert 可列多个 ID。[结构检查](../../../crates/deve-ledger/src/views.rs#L107) 要求被取消者在同一 DAG 的回放过去 | 当前签名单位无法直接表达“两个键或两个文档是一笔不可分割的撤销，稍后能只取消一部分”。需要统一提交身份与内部地址，保留每一项的文档、类型和合法过去校验 |
| [v1 的授权](../../../crates/deve-ledger/src/authz.rs#L26) 按作者与目标继承等级。[D176 的研究实现](../../../experiments/adoption-model/src/rights.rs#L56) 另有审批与跨线判定 | 各项保存自己所需的等级、受保护标记和原归属。对整批取权限并集并以一个授权覆盖。后续精确点名按被点名项继承。研究实现没有进入 v1 |
| [文本控制](../../../crates/deve-crdt/src/text/egwalker/control.rs#L1) 以有效遮挡计数和逆序传播求值。[文本覆盖](../../../crates/deve-crdt/src/text/egwalker/cover.rs#L1) 与 [树覆盖](../../../crates/deve-crdt/src/tree/moveop/cover.rs#L1) 对长覆盖分别保存两端与长度、最新移动与长度等信息，并可回查过去 | 控制递推与新模型吻合。保留零与非零间的传播、隐藏字符来源、树的独立回放。按统一的身份与成员规则生成覆盖，保留各自的索引。显式复制每个键的全部命中 ID 反而可能放大存储 |
| [本机命令结算](../../../crates/deve-ledger/src/store/command.rs#L130) 有请求身份、内容摘要、写事务和 [试运行](../../../crates/deve-ledger/src/store/command.rs#L406)。[收件批次](../../../crates/deve-ledger/src/store/mod.rs#L568) 由调用者划界，逐帧运行，队列还可分次提交 | 复用重试、结果恢复和事务。远端原子性要由协议保证，不得依赖这次收包恰好凑在一起。[采纳草案 §6–7](../../work/adoption-spec.md#7-one-catalog-three-adapters) 的逐键构造仍允许 peer 观察前缀 |
| [Ledger 分支可见性](../../../crates/deve-ledger/src/views.rs#L21)、[Core 头过滤](../../../crates/deve-core/src/version.rs#L50)、[投递头](../../../crates/deve-ledger/src/store/commits/delivery.rs#L28) 都接受 MAIN 对所有提案的贡献。[版本读取](../../../crates/deve-core/src/version.rs#L253) 已能按历史 Frontier 或 Anchor 读 | 读旧版本的能力可以复用。旧版本上持续编辑要求固定起点，切换 BranchId 不足。将快照、校验、历史、选目标、缓存和订阅的版本成员计算归到同一个地方 |
| [依赖唤醒](../../../crates/deve-ledger/src/store/engine.rs#L492)、[写入投影](../../../crates/deve-ledger/src/store/engine.rs#L637)、[正文与树事件转换](../../../crates/deve-ledger/src/store/engine.rs#L1005)、[提交后发布](../../../crates/deve-core/src/engine.rs#L101) 已各有入口 | 复用等待与发布的组织方式。改为完整事件先接纳再按文档投影。目录和正文必须指向同一提交版本，缓存跟不上时使旧游标失效并重取 |

### 哪些复杂性可以删掉

- 不需要每个 Agent 再建一条权威历史或另一对独立栈。用原步骤顺序和未恢复的组关系计算下一项即可。按作者、任务的索引可以丢弃重建。`asked`、`undone`、`perhaps` 反映不同的确认阶段，不能用一个布尔量吞掉。
- 不需要为了重做再插一份文本、为了 fork 复制整本笔记、为了更高阶撤回另设新类型。仍须保留可追溯的源项、撤回原因及所有能被再点名的旧地址。
- 不需要让命令、前端预览和收件端各自按“当前最后一步”寻找对象。收件端只检验固定版本上的选择。模型允许选择多键，按文档分派只是内部执行策略。
- 若从零设计只保留固定起点的分支，提案跟进主线改成一次明确的吸收操作。若仍希望提案自动跟随，作为显式的视图策略处理，生成审阅时固定具体头。两者都使用同一成员计算，不能让自动跟随改变已签父版本。

### 应先确定的两个接口

**谁定义版本。** 由持有已接纳图的一层负责。输入是固定头、线身份和范围，输出是完整事件成员、每个目标的原始数据过去及投影头。授权过去另查。把 [base 的父头搜索](../../../crates/deve-core/src/command/base.rs#L45)、历史读取和订阅增量接到同一判据。事件 e 的全局数据父闭包和文档 d 的位置基线可以用同一图上的投影表达。若为节约字节单存各文档头，必须能验证它们与受签版本一致。多文档头不能让一次原子撤销在历史视图中被切开。

**谁定义提交。** 一个作者的一次决定绑定不可拆分的项表及其目标版本。小计划可直接编码，大计划可将清单和内容分片，签署前固定完整清单。所有必须项齐全才允许接纳。内部地址可由提交 ID 与稳定序号派生。一个项覆盖多文档时，可在各文档派生局部索引，后续取消仍引用同一项。历史、请求回执、同步、订阅、缓存和截断逻辑必须承认同一个发布边界。分片重传和本地试算可以有前缀，用户可读取的版本不能有。

| 设计 | 远端可读到半次撤销 | 支持以后只恢复 Agent | 付出的代价 |
|---|---|---|---|
| 分别签逐键操作，只在本地装进一笔事务 | 可能 | 能按原 ID 选 | 需逐项授权与同步，暴露中间版本 |
| 一个只能整体点名的控制 | 不可，假设整件接纳 | 不能 | 最小命名面，放弃所需区分 |
| 一次提交，内部可稳定点名 | 不可，假设整件接纳 | 能 | 保留项边界、范围、覆盖与重做地址，接收端要等全 |

候选优先第三种。即使不考虑工期，仍应先实现最容易对照的逐项表示，测量后再选压缩。可用已签清单约束多个子项，也可直接编码为一个事件。二者都须确保子项没有绕过清单独自接纳的入口。

## 2　最容易低估的风险

1. **权限与可见性有不同的时间。** 回放位置看原数据父版本，授权看动作的签署过去，当前预览还要考虑新到的并发事实。若选定版本相同而预览已变，保留原目标，提示重新确认。D96.4 的签前首显检查和合并后未确认显露提示仍要各自保留。一般 fork 的审批争议处理是未完部分。
2. **崩溃与收件。** 从清单先到、最后一片先到、重复、缺片、无权、被拒依赖、容量挂起，一直测到落盘前后崩溃、重开后丢答重试。只有整批成功或一个明确阻塞才可对外返回。临时缺件不当终局拒绝。核对回执、版本头、正文、目录、订阅和重启后历史是否一致。
3. **历史保留。** 只要承诺某个版本可继续写，必须有足够的原始来源、控制地址和审批证据。对 [删除旧历史](../../adr/0028-deleting-old-history.md) 后的版本，需明确哪些操作仍可做。若缺了必要信息，应报告不可用。用一份屏幕文本补造旧身份会改变合并结果。
4. **资源。** 对展开后有 v 个点和 m 条遮挡边的图，已知拓扑序时直接求值用 $O(v+m)$ 时间，计数或布尔标记用 $O(v)$ 额外空间。未计入解析覆盖、读取正文、审阅和树回放。K 个键跨 D 个目标可能涉及 $K D$ 个非空组合。一次提交节约固定开销，不能令这些事实消失。分片可暂存磁盘，最终发布要有有界工作集和可恢复边界。超过可表示上限应在生效前明确拒绝，不能偷偷降级成逐键提交。

**建议的验证次序。** 先在研究模型内接通真实覆盖与批准判据，用统一版本接口做全量回放参照。再对照增量投影，尤其是两个删除重叠、隐藏锚点、原先跳过的目录移动和多级导入。最后才需要真实的签名、两机乱序、掉电重启、分页订阅及 512 MB 环境上的容量试验。报告应分列签名次数、传输及持久化字节、首次按作者撤销耗时、峰值内存、冷开旧分支成本。以上是后续试验建议，本次没有产品性能结果。

## 3　与公开方案的关系

- Loro 的 [UndoManager](https://www.loro.dev/docs/advanced/undo) 允许把多次提交放进一次本地撤销步骤。它是本地分组的参照。仅凭这条 API 不能推出其他设备永远看不到组的一部分。
- Automerge 的[二进制规范](https://automerge.org/automerge-binary-format-spec/) 区分包含多项操作的 change 与内部操作。这里借鉴两层身份的划分。如何按原作者部分重做、D176 怎样继承，都由本研究另外规定。
- Automerge 的 [fork_at](https://docs.rs/automerge/latest/automerge/struct.Automerge.html#method.fork_at) 从历史点生成独立副本，给分支新 actor ID。[changeAt](https://automerge.org/automerge/api-docs/js/functions/changeAt.html) 则能生成相当于从过去编辑再合回的历史。这两个入口说明“继续留在一条新线”和“在旧基线上构造并发编辑并立即归并”需要分别定义。本文保留作者归属，另给分支分配身份。
- Stewen 与 Kleppmann 的[寄存器撤销研究](https://arxiv.org/abs/2404.11308) 区分外部观察和内部状态。寄存器结论无法直接处理本文的字符来源、删除集合和审批。更早的补丁与群胚资料见[文献路线](sources.md)。

## 4　证据和复算

本目录下运行，环境为 Python 3.13.18 和 Lean 4.35.0（`eb6cafb7290e`）。两者只需标准库，Python 断言开启。前两条为本轮研究，后四条复核原研究。

```sh
python3 -B atomic_check.py
lean -DwarningAsError=true Atomic.lean
python3 -B check.py
lean -DwarningAsError=true Boundary.lean
lean -DwarningAsError=true Clauses.lean
lean -DwarningAsError=true Witness.lean
```

### 形式化的部分

[Atomic.lean](Atomic.lean) 的 11 项声明通过，逐一 `#print axioms` 均无公理依赖。

| 声明 | 精确含义和前提 |
|---|---|
| `evaluation`、`unique`、`agreeOn` | 遮挡关系良基时存在逐点唯一解。比较两图时只需一个对入边封闭、入边相同的旧区域 |
| `residual`、`sameMask` | 所有旧入边仍在时，旧图受扩展的影响只通过新增有效入边进入。两个扩展在旧点的直接遮挡相同，旧点结果就相同 |
| `quietTarget`、`neutral` | 有效取消使被取消者无效。若保留旧边且进入旧图的新增边都不生效，原解不变 |
| `slots`、`exactMarks`、`restore` | 固定选择族的精确分组判据、分组重做对旧点的直接标记、全部重做后仍保留原有标记 |
| `ticket` | 对新身份开出再关闭记录，原步骤到旧撤销身份的关系不变。未形式化整个编辑器的队列和快捷键 |

`WellFounded.fix` 按“较新控制指向较旧节点”的关系递归，用入边来源的结果计算当前点。`WellFounded.induction` 允许在比较目标点时使用所有入边来源的逐点等价。`Free` 写成“每条有效入边都是旧边”，无需额外假设名字有可判定相等。有限无环给出良基性是正文中的数学前提。Lean 文件没有从真实字节推导这个前提，也没有证明分支准入、字符排序、控制组的授权、网络或存储。

### 计算检查

[atomic_check.py](atomic_check.py) 只用固定拓扑编号、已解析的字符身份与固定输出顺序。输出如下。

```text
check_slots {'families': 65812, 'partitions_checked': 984356}
check_sessions {'sessions': 37260, 'transitions': 109129, 'undo_redo': 37198, 'reversed_ticket_differences': 14168}
check_graphs {'graphs': 720, 'old_projections': 524160, 'full_restores': 45360}
check_cuts {'arrival_orders': 5040, 'message_prefixes': 35280}
check_journey {'events': 15, 'fork_at': 7, 'main_before_join': 9}
check_concurrent_visibility {'orders': 2, 'visible_alone': 0, 'visible_together': 1}
```

| 检查 | 穷举范围或固定实例 |
|---|---|
| `check_slots` | 1–4 个目标的所有划分与所有子集族。实际生成各划分可表示的并集，对照不切开任何组的条件，检查最小组数及唯一性 |
| `check_sessions` | 1–5 个步骤的全部二色标记，固定初始步骤、无新写或并发。广度优先遍历可达的未恢复分组，按组列表与按步骤表对照。允许撤任意非空可选子集，重做分别取普通或指定作者。转换次数含通向同一结果的不同选择。14,168 次在恢复一项再撤同一项后，组关系与先前不同，计数含不同着色 |
| `check_graphs` | 两原始点加四个顺序控制，每个控制指向原始点的非空子集或更早控制的非空子集。每个图对六个旧点分别考虑不选、选后保持撤回、选后再恢复，排除全部不选。$720(3^6-1)=524160$。按入边递归和仅把剩余遮挡交给旧图的反向扫描逐点比较，含 $720(2^6-1)=45360$ 次完整恢复 |
| `check_cuts` | 四笔编辑、一个事件的两片、依赖它的一次重做，枚举 7! 种到达顺序、每个非空前缀。另测拒绝部分授权、同批引用、重投与冲突、同键迟到、并发遮挡、证据隔离、跨线偷入、错版本审批、合入后旧地址和两文档同版本读取 |
| `check_journey` | 在同一模型中串起 15 个事件。用会话选出的步骤构造控制项，并用原地址重做。含拒绝、丢答重投、历史 fork、各线重做、合入和两次取消重做 |
| `check_concurrent_visibility` | 提案插入再删除，主线一次合入并撤销插入。随后两个并发控制按两种顺序到达，单独都不显示，联合后都显示 c。只测 D96.4 的可见性反例 |

脚本的 `allowed` 和 `approved` 是外部提供的逐项授权结果与获准源版本头。脚本校验对应关系，没有实现认证、角色判定、审批争议、完整签名格式与历史清理。到达枚举测试模型的“齐件后发布”条件，未经过网络、数据库或真实崩溃。按键穷举把用户发起的步骤视为已经确认，并未穷举编辑器的草稿、在途队列和多会话交错。

### 负控

逐个在内存中引入九个错误，全部触发断言。对应错误为不按查询族划分、普通撤销取最老、遮挡按奇偶算、收到首片就发布、证据自动入图、重做时重编地址、跳过逐项许可、普通父边跨线、忽略精确审批版本。命令如下。

```sh
python3 -B - <<'PY'
from pathlib import Path
src = Path("atomic_check.py").read_text()
for test, original, bad in [
    ("slots", "qs & family", "qs"),
    ("sessions", "return 1 << (mask.bit_length() - 1)", "return mask & -mask"),
    ("graphs", "blocked |= rows[i]", "blocked ^= rows[i]"),
    ("cuts", "{50, 51} <= got if", "50 in got if"),
    ("cuts", "todo.extend(log[k].parents)", "todo.extend(log[k].parents + log[k].proof)"),
    ("journey", "enumerate(bits(initial))", "enumerate(bits(take))"),
    ("journey", "if i not in allowed:", "if False:"),
    ("cuts", "elif foreign or (e.line", "elif False or (e.line"),
    ("journey", "if foreign and approved != foreign:", "if False:"),
]:
    assert src.count(original) == 1
    scope = {"__name__": "mutant"}
    exec(compile(src.replace(original, bad), "mutant", "exec"), scope)
    try:
        scope["check_" + test]()
    except AssertionError:
        print("detected", test, bad)
    else:
        raise RuntimeError("survived " + test)
PY
```

### 结论的边界

前一轮的独立审读范围见[原记录](checks.md#结论的强度)，没有覆盖本次结果。上述机械证明和有限枚举尚待独立复核。在真实系统上仍需要验证版本投影与授权的组合、控制与字符定位和目录移动的组合、在途恢复及资源限制。本次只运行独立研究命令，未执行产品 Cargo、跨设备或发布验收。
