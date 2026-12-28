> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Review of Claude's work for P5-6 step 4 (`c4648cc7f`, `f3c7c5c69`, `ca19e9f64`, `069f4eb8d`: the errata, the oracle, its differential, the rows and the record) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). BLOCKER: how `restore` reads "in `TRASH`". The orchestrating session chose the reading through an ancestor, built in `f1a9de2fa` with an erratum the owner has not signed yet. The should-fixes are in `a06ddcb97`. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

# 审查结论

**BLOCKER，暂不建议通过 P5-6 step 4 的审查。**

最重要的问题是 `tree.restore` 对 `TRASH` 的解释。Oracle 和 builder 采用了相同的直接子节点判定，但签署文本有相当明确的相反证据。更确定的是，记录声称将来放宽该判定不会改变已接受的命令，这句话能被现有固定测试直接反驳。

此外，验收矩阵存在两处实质性的证据缺口，随机差分也有几个能够让错误实现通过的盲区。

审查基于 `archive/`、两份补丁及独立内存重放。**没有修改任何文件，没有执行会写入构建产物或数据库的 Rust 测试。** 以下将源码核实、独立重放和未复现的运行记录分开。

下文简写 `S2`、`S1`、`P5` 分别指 `docs/work/2-s2.md`、`2-s1.md`、`2-p5.md`。Rust 测试路径以 `crates/deve-core/tests/` 为起点。

---

# 一、按严重程度排列的发现

## BLOCKER

### B1. `restore` 的直接子节点限制缺少签署依据，且兼容性声明有确定反例

**BLOCKER** — `P5:857,872`，`oracle/change.rs:155–168`，对照 `S2:730–732,749,780,788–790,886` — Oracle 将 `in TRASH` 定义为 `parent(n) == TRASH`，且在 `B`、`C` 两处都这样判断 — 可能拒绝合法恢复，也可能给仍然隐藏的节点签发零操作成功回执 — 明确签署恢复资格的路径谓词，并同步修正 oracle、固定测试及记录。

签署文本中的关键信号有四个。

- `S2:730–732` 明确将通过祖先进入回收站的文档视为 trashed，并要求先恢复。
- `S2:749,886` 两次使用了 **“in `TRASH` through an unrelated ancestor”**。这直接削弱了通过区分英文 `in` 和 `under` 来证明直接子节点语义的解释。
- `S2:788` 明确禁止普通 move 把节点从已删除的祖先下面拉出来。
- `S2:790` 将 restore 定义为按 ID 从回收站移到存活目录，未写直接子节点限制。

`1a-semantics.md:68–81` 和 `1b-undo.md:168–173` 规定了删除目录后子节点仍保留原父节点。Kleppmann 等人的[原论文 §3.6](https://martin.kleppmann.com/papers/move-op.pdf#page=7)也确认这一点。它解释了底层树的表示，不能据此推出 host 必须禁止单独恢复子节点。

**反例一，恢复资格。** 假设授权有效、目标存活、无重名。

| 版本 | 树 |
|---|---|
| B | `TRASH/A/n`，`ROOT/D` |
| C | 与 B 相同 |
| 请求 | `restore(n,D)` |

当前 oracle 返回 `NotTrashedInBase`。按 S2 中已有的路径语义，应该生成 `Move(n,D,C.name)`。

`commands/tree_change/states.rs:16–19` 刚好把前一种解释写成固定断言。因此两套实现的一致性无法解决这个问题。

**反例二，确定推翻兼容性声明。**

| 版本 | 树 |
|---|---|
| B | `TRASH/n`，`TRASH/A` |
| C | `TRASH/A/n` |
| 请求 | `restore(n,A)` |

- 现有直接子节点解释下，`n` 已非 `TRASH` 的直接子节点，且 `parent_C(n)=A`，于是 `AlreadyAchieved`，零操作成功。
- 若以后将 `B` 和 `C` 的判断都放宽到完整祖先路径，`n` 仍在回收站，继续检查 `A`，得到 `NodeNotPlaced:dst`。

这就是 `commands/tree_change/states.rs:20–25` 已经构造的状态。`priority.rs:186–195` 还有另一个自然产生相同结果的历史。

独立重放也找到两个对应的固定种子案例，编号从零开始。

- `seed=11, step=17`，节点通过祖先位于回收站，恢复到 `ROOT`，当前结果为 `NotTrashedInBase`。
- `seed=99, step=6`，直接删除的节点后来进入已删除目录，当前结果为零操作成功。

**我的判断**是应优先采用完整祖先路径解释。若确实要限制恢复对象，则需要把它作为明确的 host 产品策略写入契约，并删除无条件的兼容性声明。无论选哪一种，`S2:162` 对已经记录的同请求重发仍然适用。

---

## SHOULD_FIX

### S1. `delete` 在两侧都没有位置时，可能违反后代检查顺序

**SHOULD_FIX** — `oracle/change.rs:117–136`，`P5:855`，`S2:789` — 两侧位置皆空时，在检查新增后代之前提前返回 `NodeNotPlaced` — 可能掩盖签署文本要求的 `DescendantsChanged` — 增加一个合法历史的固定用例，明确该竞争关系。

可以构造如下历史。

1. 创建目录 `A`。
2. Undo 创建 `A`，取此时为 `B`。
3. 另一个合法签名的 `Move(New Doc, A, "x")` 进入历史，得到 `C`。
4. 请求 `delete(A)`。

`1b-undo.md:206–210` 允许引用创建操作仍在 replay past 中、当前位置为空的目录。`1b-undo.md:173` 也明确子节点仍保留该父节点。

按照记录自己的解释，`A` 在两侧的 parent 和 name 均相等，同时新增了后代 `x`。S2 的第三项检查此时应当产生 `DescendantsChanged{A,x}`，而 oracle 已经提前退出。上下文 builder 在 `src/command/tree.rs:283–302` 有相同顺序。

这是一个两套实现可能共同遗漏的状态。当前固定种子的树历史没有覆盖它。若决定缺少可携带名称应当优先，需要明确补充这个顺序。

### S2. Alias oracle 实际依赖它声称不会使用的字段

**SHOULD_FIX** — `oracle/change.rs:41–43,266–270`，`oracle/command.rs:393–406`，`S2:1156` — `World::alias()` 调用 `admit()`，后者检查 `Call.base` 在 `Call.branch` 上的包含关系 — 同一个合法别名命令可能因两个根本不属于该命令的参数而得到 `UnknownBase` — 拆出仅检查 session 的公共函数，alias 只调用该函数。

例如，`P` 对分支 `B` 有有效授权，`draft` 尚不存在。`put("draft",None,B)` 应成功。给 oracle 的占位 `Call.base` 填入已接纳的治理操作 `{g1}`，它就会拒绝。

`oracle_commands/change.rs:705–710,781–786` 始终传空 Frontier，所以当前差分发现不了该错误。实际 builder 的 `src/command/mod.rs:264–278` 正确地排除了别名的包含检查。

这是 oracle 接口本身的确定错误，当前产品请求无法公开传入这个额外字段。

### S3. 差分行承诺的每次树状态比较没有实现完整

**SHOULD_FIX** — `docs/acceptance/flows.toml:2358–2377`，`oracle_commands/change.rs:83–87,176–188,441–442` — 只在 `Decision::Plan` 后立即对比树，拒绝后可能直到场景结束才检查，并且丢弃 `page.version`，把结果收集到 `BTreeMap` — 短暂错误、错误 Frontier、重复节点和顺序错误都可能漏检 — 所有树回答后立即比较完整、有序、唯一的节点序列及其精确树头。

这里存在三种具体的幸存错误。

- 拒绝错误地改变缓存，随后另一次命令刷新缓存。
- 返回正确节点及错误的 `page.version`。
- 页面包含两个相同 ID 的相同节点。

第三种会被 `.collect()` 消掉。Rust 标准库对 [`BTreeMap::from_iter`](https://doc.rust-lang.org/std/collections/struct.BTreeMap.html) 明确规定重复键只保留一个对应值。

`P5:267` 已经给出了树 scope 的版本规则，可以直接比较 oracle 的当前树 heads。

### S4. 树拒绝优先级行缺少两组承诺的独立读取

**SHOULD_FIX** — `flows.toml:1772–1811`，`commands/tree_change/priority.rs:229–290` — `authorization_before_g9` 和 `g9_before_signing_including_create` 没有比较命令前后的树 — 如果授权失败或 G9 失败路径错误地改动树，绑定的这些用例仍可通过 — 复用 `tree_change/mod.rs:59–68` 的 `snapshot`，为两组测试各添加前后断言。

其余通过 `c.reject()` 或 `c.achieved()` 的优先级用例确实有独立 `view_get`，见 `tree_change/mod.rs:149–180`。

`persisted()` 验证回执，无法代替树状态读取。

### S5. Alias 无能力位要求没有被真正检验

**SHOULD_FIX** — `oracle_commands/change.rs:671–682,779–790`，`commands/alias.rs:161–174`，`S2:1207` — 随机 grant 只有 `TEXT` 和 `ALL_V1`，固定的作用域 grant 也使用 `TEXT` — 实现若错误地要求别名授权具备 `TEXT`，这些用例仍会通过 — 增加只有 `TREE` 或只有 `ANCHOR` 的 grant，并覆盖创建、改指和删除。

同一类盲区也存在于树与锚点的随机历史。`oracle_commands/main.rs:318–335` 的 `host_grant()` 总是允许 `MAIN` 和所有 proposals。于是这两个差分不能独立识别针对错误分支选择 grant 的实现。

建议至少补两个互斥作用域的正反例。

### S6. 非反链锚点的 Ledger 对照有价值，但没有证明实际 trial 完整回滚

**SHOULD_FIX** — `oracle_commands/main.rs:445–463`，`commands/anchor.rs:137–165`，`S2:196–197` — 参考 Ledger 在独立副本上判定重建的 frame，而固定测试重开后仅检查 admitted op — 持久化了一条 rejected op 的实现仍可能通过 — 重开底层 `Store` 后断言 `state(&id) == None`，同时保留原来的 receipt、重发和签名次数断言。

具体证据如下。

- Oracle 用 `closure_l` 独立识别祖先关系，见 `oracle/change.rs:254–259`。
- 差分要求恰好一次签名、签名 body 相等、拒绝码相等、`failing.index=0`、`failing.op` 相等。
- 参考 Ledger 使用独立历史副本进行实际 `deliver`，这项检查有意义。
- 但 `deve-ledger/src/store/reader.rs:229–230` 最终调用的 `command_cut.rs:364–371` 明确过滤掉所有非 `Admitted` 状态。
- `deve-ledger/src/store/reads.rs:50–51,251–253` 已提供可区分不存在和已拒绝的 `state` 查询。

参考 Ledger 与持久化 Store 还共享 `rules.rs:90` 和 `views.rs:129–151` 的结构判定。两者的依赖查询路径不同，具备一定独立性，不能视为两套完全独立的 B5 规范实现。

### S7. 随机覆盖声明强于实际断言

**SHOULD_FIX** — `P5:866–868`，`oracle_commands/change.rs:378–383,400–436,491–541,716–733` — 部分标签未做集合相等检查，部分 facet 可以由不符合其名称的状态触发 — 输入空间退化后，覆盖断言仍可能全部通过 — 增强状态谓词并按方法和关键竞争关系统计。

独立内存重放得到：

| 调用类别 | 次数 | 实际出现的结果标签数 | 断言强度 |
|---|---:|---:|---|
| rename | 900 | 13 | 精确集合 |
| 普通 move | 1,743 | 16 | 精确集合 |
| delete | 864 | 14 | 精确集合 |
| restore | 886 | 15 | 精确集合 |
| move 到 TRASH | 87 | 12 | 只强制一个成功标签 |

最后一类没有产生 `ClockUnavailable` 和 `DescendantsChanged`。代码仅要求出现 `committed, no witness`。

其他覆盖问题也有实际数据支持。

- `ask.base != heads` 被计为 stale，但 355 次此类提交中有 26 次仍然覆盖全部当前树头。应使用 closure 判断真正的 stale。
- `tree.get(&named) == None` 被计为无位置节点。48 次命中中有 8 次是保留节点 `TRASH`。
- “the two refuse differently” 比较整个 `Decision`，包括候选列表。存在 7 次拒绝原因相同、候选列表不同的命中。确实也有不同原因的案例，但该 assertion 没有独立保证这一点。
- `main.rs:512–519` 的 `document witness` 实际谓词只是 `auth_deps` 非空且不包含 grant，没有检查其中是否存在文档操作。

建议将这些 facet 改为直接验证其所声称的事实，并给 `move(n, TRASH)` 定义明确的完整覆盖要求。

### S8. 多条 acceptance outcome 缺少决定结果的前置条件

**SHOULD_FIX** — `flows.toml:2298–2357,3396–3450` — 将有优先级的规则写成了无条件结果 — 已有测试本身即可构造反例，影响后续验收和需求追踪 — 在 outcome 中加入更早检查已通过的条件。

最明显的是 `engine_tree_change_name_exists`。

`commands/tree_change/states.rs:121–134` 先验证重名拒绝，随后又验证即使存在其他同名节点，已经达到目标的 rename 和 move 仍然成功。

`S2:793` 明确限制的是 **new exact duplicate**。矩阵漏掉了这个限定。

类似情况还有：

- `engine_tree_already_achieved` 需要先通过恢复基线等适用检查。
- `engine_tree_descendants_changed` 需要先通过回收站、parent 和 name 检查。
- `engine_tree_cycle` 需要先通过 placement、目录类型和 parent 检查。`move(doc,doc)` 首先是 `NotADirectoryTarget:dst`。
- `engine_anchor_not_antichain` 需要先通过 containment、authorization 和 G9。

### S9. “No tree is copied” 的适用范围过宽

**SHOULD_FIX** — `P5:848`，对照 `crates/deve-core/src/cache.rs:370–379,457–464`，`deve-ledger/src/store/view_replica.rs:110–113`，`deve-crdt/src/tree/moveop.rs:943–945` — 命令判定借用树，但提交后缓存更新调用两次 `view.nodes()`，底层实现为 `self.tree.clone()` — 对单次完整命令的内存成本产生错误预期 — 将声明限定在 builder 的判定阶段，并把提交阶段的两份节点快照列入 P5-7 的内存测量。

这里复制的是节点映射。没有证据表明整个历史日志也被复制。

---

## NEEDS_VERIFICATION

### V1. 运行、变异测试和独立开发过程的历史声明

**NEEDS_VERIFICATION** — `P5:840,870–873` — 两份补丁提供代码和记录，未提供首次运行日志、每个 mutant 的差异及失败输出、恢复前后摘要 — 无法独立证明首次即一致、13+14 个负控逐一运行成功、文件均按 SHA-256 恢复，以及作者阅读 builder 的准确时间 — 将这些声明标注为作者报告，或附每个负控的执行证据。

我找到了与 14 类变异相对应的可区分输入。例如独立重放中有 76 次自身循环、3 次同时包含旧后代和新增后代的拒绝、17 次目标失效与父节点变化竞争。

这些结果提高了变异声明的可信度，仍然不能证明那些变异实际运行过。

---

## NICE_TO_HAVE

### N1. Oracle 的适用域需要写完整

**NICE_TO_HAVE** — `oracle/command.rs:12–14,146–188`，`oracle/change.rs:174–196,230–234,266–270`，`oracle_commands/main.rs:423–425` — 当前 oracle 直接从 session 和 containment 开始，不能正确判断所有 row 1 输入，也不支持含 `Revert` 的树历史 — “full decision” 容易被误解为完整命令入口 — 明确限定为已通过字段解码、已初始化、全新请求及所支持历史的判定器。

例如直接调用 oracle 时，`main` 别名、保留源节点、含 `/` 的名称、空锚点名称都没有完整的 row 1 判定。产品的固定解码测试另有覆盖，见 `commands/decode.rs:88–122,189–299`。

### N2. 共享 DSL、编码器及其他容易失去区分能力的检查

**NICE_TO_HAVE** — `oracle_commands/main.rs:445–523,645–705`，`change.rs:190–205` — 两侧共享请求 digest、body 编码、`op_id` 和 detail 编码，且随机树正向提交没有需要保留的独立文档头 — 共同编码错误以及简单返回新 op ID 的 next-base 实现可能逃过该随机差分 — 保留固定字节向量，增加树与文档混合 Frontier 的随机案例。

已有 `commands/tree_change/mod.rs:354–378` 正确地覆盖了 `{b,t0} → {new,t0}` 及重开重发。这个补充很有价值。

另有两处小问题：

- `change.rs:190` 的 “Owner item 4” 应改成 `P5:277` 的 C8。Owner item 4 实际是 bootstrap。
- `oracle_commands/main.rs:220–223` 保存原始 body limit，Engine 在 `src/engine.rs:269–270` 将其截断至产品上限。现有输入未越界，建议统一保存有效上限。

### N3. 规范引用与覆盖标签还可以更精确

**NICE_TO_HAVE** — `flows.toml:1753,1907,1927,2298,2318,2338,2358,3186`，`docs/acceptance/README.md:3–8,118–126` — 数处 quote 只说明关联主题，未直接给出 outcome 的核心行为，部分适用 gate 也未列出 — 结构 lint 能通过，语义追踪仍然不完整 — 使用行为条款并补齐适用 gate。

具体建议见下方逐行表。

---

# 二、独立推导 §2.5

以下以合法解码的新请求为前提，`B` 是基线的分支可见视图，`C` 是 writer 的当前视图。

公共顺序为 session、显式头 containment、命名节点在 B 中的创建事实、各行检查、适用的 cycle 和 duplicate、授权、G9、签名与 trial。已经达到目标仍然要求授权。

| 命令 | 从签署文本推导的判定 | Oracle |
|---|---|---|
| create | parent 在 B 中，C 中路径存活，类型为目录，没有其他重名节点。生成 `New`，返回新 ID | 符合 |
| rename | C 中 n 存活。当前名称相同则零操作。否则比较 B/C 名称，检查重名，保留 C 的 parent | 符合 |
| move，目标非 TRASH | C 中 n 存活，dst 存活且为目录。已在 dst 则零操作。否则比较 parent，再检查循环和重名，保留 C 的 name | 符合 |
| delete / move 到 TRASH | 已经通过任意祖先处于 TRASH 则零操作。否则依次比较 parent、name、新增后代，携带 C 的 name | 两侧均无位置时存在 S1 所述缺口 |
| restore | B 显示节点在回收站。若 C 已离开回收站，则相同目标零操作，否则 parent 冲突。仍在回收站时检查 dst、类型、名称并恢复 | 直接子节点限制见 B1 |
| anchor.create | base 原样写入 payload，空 parents，`auth_deps=max_L({grant}∪base)`，授权和 G9 后由 B5 检查反链 | 符合所覆盖输入 |
| branch.alias.put | CAS 优先，创建检查目标分支，改指先当前后目标，无能力位要求 | 正常占位参数下符合，见 S2 |
| branch.alias.remove | CAS 优先，仅检查当前分支，无能力位要求 | 同上 |

其他已核实的细节：

- 节点是否在 B 中依据创建操作，Undo 创建不抹除创建事实。
- `NodeNotPlaced` 识别断路节点，`TreePositions` 按 ID 排序去重。
- `WouldCreateCycle(n,n)` 只列一个节点。
- `NameExists` 正确排除自身，再列入命名节点及全部持有者。
- `DescendantsChanged` 使用集合差，包含新增的整棵子树。
- 授权选择使用未撤销、未过期候选中的 L 极大元，再取最小 ID。
- 无时钟时仍接受零租期候选，拒绝原因采用 Revoked、LeaseExpired、NoGrant 的顺序。

这些部分与 `S1:201–217`、`S2:777–796,814–840` 一致。

---

# 三、八条 “Readings where the spec is silent” 的判决

| 编号 | 判决 | 依据 |
|---|---|---|
| 1 | **合理补充** | `S1:212` 要求 `NodeNotInBase` 命名该节点，但没有明确两个节点同时缺失时的先后。采用参数顺序合理。`P5:423` 的参数顺序明确针对字段解码，不能直接推广成所有语义拒绝的已签署规则。 |
| 2 | **部分已规定，部分合理补充** | C 无位置的 rename/move 由 `S2:780,787–788` 明确规定。B 无位置、C 有位置时按字段变化处理合理，但必须保留 already-achieved 优先。`states.rs:60–64` 已验证这一例外。 |
| 3 | **部分成立，有未决竞争关系** | delete 没有普通 placement 前置条件。仅祖先无位置而自身字段未变时允许删除符合文本。两侧均无位置且新增后代的优先级仍需修正或澄清。 |
| 4 | **正确，规范已经明确** | `S2:789` 与 `S1:216` 都指向新增后代。离开的后代不计入。 |
| 5 | **不通过** | `S2:749,886` 已有通过祖先仍然 “in TRASH” 的明确用法。直接子节点限制缺乏明确签署支撑，兼容性声明已被反例推翻。 |
| 6 | **正确，主要规则已经明确** | `S2:789` 将 move 到 TRASH 和 delete 放在同一行。restore 到 TRASH 在走到目标检查时违反存活要求。两种请求的 digest 仍必须不同，见 `S2:1490`。 |
| 7 | **正确，规范已经明确** | `S2:1491(g)`、`P5:426`、`1b-b5.md:346–350` 已规定原样 Frontier 和 B5 反链检查。需限定前序检查均通过。 |
| 8 | **当前解释合理，部分已经规定** | `S2:1214` 仅保留 `main`。`P5:482` 也明确没有其他有效性谓词。`S1:201–202` 支持普通 alias change 使用 `0x0000`。同目标 put 的具体归类仍值得明确写入契约。 |

因此，记录的分类标题也应调整。第 4、6、7 条已经有直接的规范依据。

---

# 四、差分覆盖的独立复核

我按照归档里的 SplitMix64、fixture、B5 body 布局和历史生成方式，在内存中独立重放三组固定种子。重建的 `c0`、`t0`、`gH` 和 AC3 body 与归档向量逐字节相符。

这些是独立模型的计算结果，未运行 Rust Engine。

| 工作负载 | 独立复算 |
|---|---:|
| 树命令 | 160 × 28 = 4,480 |
| 锚点 | 48 × 16 = 768 |
| 随机别名写 | 64 × 24 = 1,536 |
| 锚点非反链拒绝 | 34 |
| 其中只能沿 auth_deps 发现祖先关系 | 7 |
| 锚点 G9 拒绝 | 17 |
| 树 store 使用 330 字节上限 | 40 / 160 |
| 别名 put | 1,253 |
| 别名 remove | 283 |

别名改指还确实覆盖了仅当前分支拒绝、仅目标分支拒绝、两边拒绝原因不同的情况。固定 `an_alias_another_put` 补上了随机 remove 无法到达的当前分支 `NoGrant`。

### 仍然无法区分的历史

1. **树命令的非平凡 next base。** 随机正向提交中，新 `Move` 已覆盖全部有效树基线。没有独立文档头必须保留的例子。
2. **树的 L heads 与 R heads 不同。** 随机 peer 树操作没有制造同 DAG 的额外 `auth_deps` 祖先关系。固定 `tree_change/mod.rs:381–389` 单独覆盖了这一点。
3. **G9 等号边界。** 随机树的一字节名称及当前编码长度不会恰好等于 330。树专属的 `>` 改成 `>=` 仍有漏检可能。固定树 G9 测试也只测 `size-1`。
4. **锚点同时违反 G9 和反链要求。** 独立重放中未发现此组合。应有一个固定竞争用例。
5. **重复命令产生相同 op、已停放 op 被唤醒、请求 ID 重用、Revert 历史。** 当前差分没有系统覆盖这些状态。

### 线程 panic 不会被吞掉

这一项检查通过。

`oracle_commands/change.rs:283–287` 在打印种子后调用 `resume_unwind`，`:469–475` 执行 `join().unwrap()`。`models.rs:160–165,291–297` 同样检查 join 结果。

Rust 官方的 [`resume_unwind`](https://doc.rust-lang.org/std/panic/fn.resume_unwind.html) 和 [`ScopedJoinHandle::join`](https://doc.rust-lang.org/std/thread/struct.ScopedJoinHandle.html#method.join) 文档支持这个判断。子线程断言失败会传播至测试失败。

---

# 五、前序测试是否被削弱

**未发现这次修改实质削弱已有的 create、edit 或模型断言。**

| 修改 | 核对结果 |
|---|---|
| `World.aliases` | 默认空表。`oracle/edit.rs:316–319` 的临时 World 保留原有 ops，文本构造不读取 alias。 |
| `Decision::Rejected` | 增加签名后 B5 拒绝的独立分支，原先预签拒绝仍要求无签名、无 failing op、无 admissions。 |
| `expected()` | 原拒绝的 `failing=None` 仍编码单个零字节。新分支编码 presence、零基索引、op presence、32 字节 ID。符合 `S1:168–178,670–671`。 |
| `World::fits` | `encode(op).len() <= limit` 与当前 `fits(...).is_none()` 等价。`0x0011` 的 DAG、parent 数量、实际字节数及 limit 保留。 |
| `create_against_oracle` | 原场景使用默认 1 MiB 上限。增加 G9 判定没有删除原场景的观察。 |
| `edit_against_oracle` | 仍检查最终 splices、B 的目标字符、当前文档内容及 ID、next base 和相应读取。 |
| `whole_vectors` | 新枚举分支取出 code，但实际 edit oracle 不生成 `Rejected`，最终预期 code 集合仍然存在。 |
| `slide_model`、`chunk_model` | 非预期结果仍触发失败，原有次数及结果断言保留。 |

有一个独立性边界需要保留在审查记录中。`expected()` 独立拼装 receipt fingerprint 输入，但 `codec::encode_detail`、请求 digest 和 body 编码仍来自产品库。`P5:790` 已经对这种共享作过较准确的说明。

---

# 六、逐行审查 acceptance matrix

以下行名省略 `engine_` 前缀。行号均指 `docs/acceptance/flows.toml`。表中的“符合”表示绑定测试的源码提供了相应断言，未表示本次已经运行通过。

## 27 条从 planned 改为 required 的行

| 行号 | 行 | 结论及证据 |
|---:|---|---|
| 1499 | `rename_keeps_doc_id` | 符合。`tree_change/mod.rs:281–292` 重开后解析新路径，检查原 DocId 和类型。 |
| 1753 | `stale_tree_delete` | 符合。`:332–350` 重开后分别检查替代目录、子节点和原 TRASH 节点。建议直接引用 `S2:806`。 |
| 1772 | `tree_refusal_order` | **部分符合**。21 个优先级测试中 2 个缺少承诺的树复读，见 S4。 |
| 1849 | `move_node` | 符合。`:295–310` 两个用例均重开，验证目标移动和保留当前名称。 |
| 1869 | `delete_node` | 符合。`:313–318` 重开后按 TRASH 路径取得同一 ID。 |
| 1888 | `restore_node` | 符合直接删除用例。`:321–329` 重开并检查当前名称。未解决 B1。 |
| 1907 | `anchor_create` | 符合。`anchor.rs:36–119` 核验重开、body、payload、分支和 anchor 读取。quote 建议改引 `S2:1153`。 |
| 1927 | `alias_compare_and_set` | 符合。`alias.rs:135–159` 包含过期 put/remove，重开确认获胜映射。建议引用 `S2:1156` 的 mismatch。 |
| 2828 | `alias_unauthorized_revoked` | 符合。`alias.rs:209–235` 重开确认拒绝回执和原映射。直接覆盖 remove。 |
| 2847 | `alias_unauthorized_expired` | 符合。`:237–257` 在租期等号处拒绝，重开读取。直接覆盖 remove。 |
| 2866 | `alias_unauthorized_absent` | 符合。`:259–274` 无候选创建 put，重开确认无映射。 |
| 2943 | `priority_containment` | 符合。`edit/state.rs:37–70`，`tree_change/priority.rs:14–60`。 |
| 2964 | `priority_base` | 符合。`edit/state.rs:72–84`，`priority.rs:175–183`。 |
| 3004 | `priority_conflict` | 符合。`edit/state.rs:258–283` 覆盖三种文本冲突，`priority.rs:211–226` 覆盖各类树字段。 |
| 3024 | `priority_authorization` | 符合其优先级承诺。`edit/state.rs:285–303`，`priority.rs:229–259`。 |
| 3044 | `priority_g9` | 符合其签名前拒绝承诺。`edit/state.rs:305–326`，`priority.rs:262–290`。 |
| 3148 | `alias_priority_cas` | 符合。`alias.rs:277–289` 还检查了未读取 grant。 |
| 3167 | `alias_priority_current` | 符合。`:292–324` 当前过期、目标撤销，单独确认目标实际拒绝原因。 |
| 3186 | `alias_priority_target` | 符合。`:327–340` 目标无 grant，重开保留当前映射。建议直接引用 `S2:1209–1213`。 |
| 3243 | `tree_node_unplaced` | 符合字面结果。`states.rs:4–12` 中目标也已删除，建议另补仅源祖先已删除、目标仍存活的 `S2:805` 用例。 |
| 3281 | `tree_dst_unplaced` | 符合。`states.rs:6–7` 源存活，目标已删除，拒绝后独立读取。 |
| 3319 | `tree_dst_document` | 符合。`priority.rs:111–117` 还验证目标类型优先于 parent 变化。 |
| 3338 | `tree_name_changed` | 符合。`priority.rs:87–92` 第三名称与重名竞争。 |
| 3357 | `tree_parent_changed` | 符合。`priority.rs:127–133` parent 变化优先于循环。 |
| 3376 | `tree_not_trashed` | B 中存活的核心承诺符合。`priority.rs:175–183` 足以证明。另绑定的 `states.rs:16–25` 包含 B1 的争议断言。 |
| 3396 | `tree_descendants_changed` | 测试符合，outcome 应补前置条件。`states.rs:99–110` 精确检查新增完整子树和 ID。 |
| 3434 | `tree_cycle` | 测试符合，outcome 应补前置条件。`priority.rs:136–142` 检查自身循环、后代循环和 ID 去重。 |

## 5 条新增行

| 行号 | 行 | 结论 |
|---:|---|---|
| 2298 | `tree_already_achieved` | `states.rs:137–170` 覆盖四方法及 move 到 TRASH，撤销前后均判断。应补适用前置条件和 C4。 |
| 2318 | `tree_change_name_exists` | **outcome 过宽**。测试自身提供反例，见 S8。全部持有者要求建议引用 `S1:214`。 |
| 2338 | `anchor_not_antichain` | `anchor.rs:137–165` 证明拒绝码、signed op ID、重开重发、一次签名。回滚证据另见 S6。 |
| 2358 | `tree_anchor_alias_differential` | **未证明完整句子**。拒绝后的树及版本比较不完整，见 S3。 |
| 2381 | `commands_step4_tests` | 新增测试集合完整。实际运行退出状态未复现。若要求三个完整 target 全部成功，当前按测试名过滤的绑定不足。 |

最后一条需要区分两个命题。`tools/acceptance/src/nextest.rs:22–39,189–200,223–241` 确实使用 `--locked`，同时按列出的测试名筛选。`check.rs:685–692` 按行判断失败。它可以证明该行列出的测试通过，无法单靠这条绑定证明三个 target 内其他所有测试也通过。

### 元数据检查

- **数量正确。** 从补丁反推修改前的 TOML，得到恰好 27 条 `planned → required` 和 5 条新增。最终共有 **199 required、142 planned**。
- **测试无缺失。** 从补丁前后源码提取新增 `#[test]`，与 `commands_step4_tests` 的集合做双向比较，差集为空。
  - `deve-core` 库测试 1 个。
  - `deve-core::commands` 60 个。
  - `deve-core::oracle_commands` 4 个。
- **spec、quote 结构正确。** 32 条 step 4 行及 D72 行的标题、引用位置和全文唯一性均已静态复核。上表指出了语义上应改善的引用。
- **inputs 未发现漏项。** 32 条行引用的三个文件均存在。`vectors_item6.json` 另有 `include_str!` 的自动覆盖，见 `oracle_commands/edit.rs:735–736` 和 `commands/edit/detail.rs:30–31`。D72 额外显式声明它也合理。
- **control 引用正确。** 新增行的三个 control 和 D72 的 control 均能定位到对应负控。README 将 control 定义为可选项。
- **covers 不够完整。** 差分行明确承诺 `next_base` 和授权判断，应至少补 C8、C4。已经达到目标的授权行应补 C4。树错误和 alias 拒绝行也宜补适用的方法名称。依据为 `P5:25–32`、`docs/acceptance/README.md:3–8`。

---

# 七、记录和 D72 的核对

## 已核实正确

两份补丁涉及 Claude 的 9 个文件及 builder 的 18 个文件。我在内存中逆向应用各个 hunk，校验归档内容与补丁中前后 Git blob 摘要前缀一致。

`P5:840–851,861–874` 中以下主要事实成立。

- 四个 Claude 提交与一个 builder 提交的职责划分基本正确。
- builder 新增 61 个测试，Claude 新增 4 个测试。
- 只有 `undo.intent`、`redo.ops` 尚无 builder，见 `src/command/mod.rs:246`。
- `move(n,TRASH)` 与 delete 共享判断路径，但仍是两个不同请求。
- B 的单独树物化是惰性的。当基线覆盖全部当前树头时复用 C，见 `src/command/tree.rs:170–178`。
- 新增后代通过每棵树一次边索引和后续遍历计算。
- anchor 的 `auth_deps` 确实通过合并 grant 与 base 后的一次 maxima 查询构造。多个候选 grant 的选择本身还可能另做一次 maxima 查询。
- alias 在 CAS 成功后读取一次 grant 集合，判断当前分支后再判断不同的目标分支。
- 单 op 路径，包括创建，使用本次调用的有效 G9 上限，见 `src/command/mod.rs:323–332`。
- maxima 最坏情况下可能做二次方数量的覆盖查询，`deve-ledger/src/store/command_cut.rs:392–422` 支持该限制。

两处轻微记录问题：

- `P5:844` 的文件概述还遗漏了 `src/command/graph.rs`，以及测试辅助文件的变更。
- `P5:869` 的第二作者实际尝试改写并被拒绝，没有成功写入。单作者永远保有 near-candidate 的理由应限定在当前固定 host key 的场景。

## D72 两项勘误

**D72 本身通过静态审查。**

`docs/research/2026-11-18-decision-log.md:44–46` 与 `P5:341–342,789,797,808` 及 `flows.toml:3557` 一致。

`models::chunk_model` 的次数能够独立推导：

\[
\begin{aligned}
N_\text{配置与区间}
&=2^1 2^2\binom{3}{2}
 +2^2 2^3\binom{4}{2}\\
&=24+192=216,\\
N_\text{命令}&=216\times2\times3=1296,\\
N_\text{分块对照}&=216\times2\times2=864.
\end{aligned}
\]

这里的两个顺序是第一段 Insert 的 ID 位于所有并发新字符 ID 之前或之后。没有新字符时该条件自然退化。

`oracle_commands/models.rs:307–341` 真正检查了分块数量、命令次数和保留字符的 ID。`outcome()` 虽然从 oracle World 取值，但 `edit.rs:135–189` 已经逐次将实际 Engine 可见文本和字符 ID 与 World 对比，因此该比较具有有效的传递证据。

`ReferenceText` 的隐藏顺序确实位于 `deve-crdt/src/text/reference.rs:221–235` 的内部状态。P5 使用自己的文本解释器符合当前依赖边界。

未发现仍要求 P5 复现旧 1,434 次枚举的有效验收条款。`S2:659` 保留的是早期研究记录，`P5:160–161,828` 涉及 `deve-crdt` 自身的参考验证，两者均可保留。

---

# 八、未验证的事项

| 项目 | 状态 |
|---|---|
| `cargo test -p deve-core --test oracle_commands change::` 实际 4 项通过 | **未复现** |
| 官方 matrix lint 的 `well_formed=true` | **未复现**，已独立检查数量、引用和绑定 |
| 65 个新增测试及已有 create/edit/model 的实际运行 | **未复现** |
| 13 个固定负控及 14 个差分负控的执行结果 | **未复现** |
| 每次负控结束后的 SHA-256 恢复 | **未验证** |
| 两位作者首次接触对方实现的时间和首次运行历史 | **未验证** |
| 真实 redb trial 回滚、崩溃恢复、并发和性能 | **未运行** |
| Codex builder 的全面正确性审查 | **按指定范围排除** |

归档和当前只读要求不允许生成 Cargo 构建产物及临时测试数据库，所以这些项目没有被计为通过。

**最终建议：先解决 B1，再补齐 S1、S3、S4、S5、S6 的确定性测试。** D72 不需要重新开启讨论。现有差分具备实质性的检错能力，但它和 builder 的一致性不足以裁定存在争议的签署语义。
