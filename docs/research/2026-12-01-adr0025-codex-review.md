# ADR 0025 (Op v1 freeze): cross-model review (2026-12-01)

- **Reviewer:** codex-reviewer, running Codex gpt-6.2-astra at effort `high`, read-only. It ran 503 s and exited 0.
- **Scope:**
  - ADR 0025 r1, with erratum E1 (`main@c147147a1`);
  - the doc alignment (`5d3ecace8`);
  - the B7 evidence tests (`b7/tests@e2478cced`).
- **Verdict:**
  - ADR 0025 r1 was **not ready** for owner approval. It had three blockers, all misstatements; none changes a byte or an `OpId`:
    1. stage 7's order: a recorded rejection, then held, then missing;
    2. the authorization rule as a universal quantifier, which rejects the root's first grant;
    3. architecture §4 restricting `auth_deps` to authorization ops.
  - It also had should-fix items: `F_B`, the cross-version promise, how strong the evidence is, the spike 2 numbers, spike 1, the 32,000-head threshold, the presentation boundary, and E1's scope.
  - **The B7 tests are mergeable,** with fixes: the tree `Revert`'s intermediate state, the vector index, the README counts, and P3's concurrency predicate.
- **The answer:**
  - ADR 0025 r2 (`5ed2fc6c0`), with architecture §4 corrected;
  - the B7 test fixes on `b7/tests`.
- **The reviewer's own checks:**
  - it reran the B7 targets (7/7) and eight ledger targets (71 passed);
  - it re-encoded the six §F rows with L0's encoder, all matching;
  - it found no byte disagreement on the envelope order, the payload tags, the reserved kinds, the signature domain or D36.

## Verbatim

**裁决：ADR 0025 r1 暂不应提交所有者批准。B7 测试分支可以作为补充证据独立合并。** 我找到三处会让照 ADR 实现的读者对同一历史给出不同结果的表述。B5 和现有实现已经足以修正它们，无需改动 v1 的字节布局或重算 `OpId`。

审查基线已核实为 `main@c147147a1`、`b7/tests@e2478cced`，合并基点为 `f4ffac2b6`。测试分支只改六个测试及研究文件。审查包含指定的 `gpt-6.2-astra`、`high` 独立复核，全程只读。

## 阻断批准的发现

1. **BLOCKER — 缺失依赖并不总使操作进入 `parked`。** ADR 第 119、121、161 行分别对未知版本、缺件和静态拒绝作了这个承诺，架构 §4 也重复了它。已有反例 `three_level_case`：`p` 同时依赖一个 held 操作和一个缺件，结果为 `DependsOnHeld`。P3 还有一个同时依赖未存储操作和已记录拒绝的用例，结果为 `DependsOnRejected`。照 ADR 实现会把终局拒绝或容量等待误报为等待补件。最小修正是写明 stage 7 的优先级为**已记录拒绝 → held → 缺件 → 继续**。未知的非零版本按副本拒收，版本 `0` 单独判 `Malformed{rules}`。[ADR 0025:119](../../docs/adr/0025-op-v1.md:119) · [架构:60](../../docs/architecture.md:60) · [B5:219](../../docs/work/1b-b5.md:219) · [held 反例:308](../../crates/deve-ledger/tests/ledger_holds.rs:308) · [拒绝反例:428](../../crates/deve-ledger/tests/p3_arrival_order.rs:428)

2. **BLOCKER — 授权规则的全称量词会拒绝仓库自己的第一笔 grant。** 第 136 行说任何有效 op 都必须在过去中有自己的 grant。合法夹具 `g1` 由根签名，`grant=None`，没有任何依赖，在空账本上直接获准。第 113 行又说过去中的吊销导致 `Revoked`，实际检查只针对本 op 引用的那一笔 grant，并服从前置检查顺序。夹具 `w` 的过去含有对 `g1` 的吊销，它使用 `g5`，实际结果是 `CapabilityNotGranted`。最小修正是将根签 `Grant`、`Revocation` 单列，其余种类引用 B5 §B.4 的有序检查，明确吊销的对象和控制操作所需的权限级别。[ADR 0025:113](../../docs/adr/0025-op-v1.md:113) · [ADR 0025:136](../../docs/adr/0025-op-v1.md:136) · [g1:458](../../docs/work/1b-b5.md:458) · [w:488](../../docs/work/1b-b5.md:488) · [实际授权路径:90](../../crates/deve-ledger/src/authz.rs:90)

3. **BLOCKER — 准备标为已定的架构 §4 会排除合法的 `auth_deps`。** 对齐后的文案仍将它描述为指向“授权所需的身份与能力操作”。直接反例是 `t0.auth_deps={c0}`，其中 `c0` 是创建文档的树 `Move`。反方向也成立，`g7.auth_deps={tX}` 中的 `tX` 是文本 `Insert`。若按目标种类限制该字段，连作为冻结证据的 `Xa` 历史都无法接纳。最小修正是将它定义为 `parents` 之外显式列出的直接因果依赖，两组不相交；文本位置仅沿 `parents` 解释。[架构:53](../../docs/architecture.md:53) · [t0、g7 夹具:464](../../docs/work/1b-b5.md:464) · [待批准标记:222](../../docs/adr/0025-op-v1.md:222)

## 应修正的表述和证据

| 级别 | 位置、反例与影响 | 最小修正 |
|---|---|---|
| **SHOULD_FIX** | **外部编辑基线。** 若 `MAIN` 的 `m` 有一个仅在提案 B 上的子事件 `p`，先取全图 heads 再过滤 `MAIN` 会得到空集；上次投影在 `MAIN` 上的 head 却是 `m`。另外，首次发布前路径可能已被占用，此时还没有 `F_B`。这两种情况都会让读者选错编辑基线。[ADR:107](../../docs/adr/0025-op-v1.md:107) · [B5 分支视图:319](../../docs/work/1b-b5.md:319) · [ADR 0022:92](../../docs/adr/0022-projection-dialect-and-byte-fidelity.md:92) | 写明使用**上次成功投影时记录的**文档 frontier。若从该版本计算，应先取分支视图，再取文档自身 DAG 的 heads。Readers 表同时保留 ADR 0022 的首次发布例外。 |
| **SHOULD_FIX** | **跨版本承诺过宽。** “每个后续发布都同样接纳并判断”混合了 v1 有效性和副本状态。现有夹具 `n3` 在不支持其依赖版本时 park，升级、取回 `n2` 后成为 `RulesVersionRegression`。D31 还给 v2 保留了有效性判断之后的主线分类。[ADR:178](../../docs/adr/0025-op-v1.md:178) · [B5:598](../../docs/work/1b-b5.md:598) · [v2 约束:62](../../docs/work/epochs-v2.md:62) | 固定同一仓库、同一完整因果历史下的 v1 有效性，以及同一纯 v1 版本的物化结果。§5 直接引用 1a 文本和树语义、B3 r5 的撤销语义；现有内核实现可继续替换。[1a 语义:25](../../docs/work/1a-semantics.md:25) · [B3 继承规则:37](../../docs/work/1b-undo.md:37) |
| **SHOULD_FIX** | **冻结证据的覆盖范围被写大。** `frozen_rows_keep_their_op_ids` 只硬编码比对 `uRoot`、`uE`、`dURoot` 三个散列。P3 默认是 40 个历史各 12 种顺序，且 oracle 在 stage 11 复用 `deve-crdt`。它能发现账本判定差异，无法独立揭露两边共享的内核错误。[ADR:38](../../docs/adr/0025-op-v1.md:38) · [散列断言:113](../../crates/deve-ledger/tests/fixture_rows.rs:113) · [P3 参数:22](../../crates/deve-ledger/tests/p3_arrival_order.rs:22) · [oracle 边界:6](../../crates/deve-ledger/tests/oracle/mod.rs:6) | 分别写明 76 行夹具、三个专门的散列回归断言、独立字节向量和抽样到达顺序。内核独立证据引用 1a/B3 的差分和有界穷举记录。 |
| **SHOULD_FIX** | **spike 2 混用了两次运行。** 官方 JSON 的 `keystroke_verify.p50_ns` 为 `106041`，约 **0.106 ms**。ADR 的 **0.14 ms** 出自先前诊断运行。官方的交互批 apply 与 commit 分别是 0.149 ms 和 1.641 ms；后者也取决于存储、批处理和 fsync 环境。[ADR:17](../../docs/adr/0025-op-v1.md:17) · [官方 JSON:568](../../docs/research/2026-12-01-b6-spike2-official.json:568) · [诊断运行:443](../../docs/work/1b-b6.md:443) | 按官方字段名报告各阶段实测值。两个正式 gate 的结论仍为通过，按键 p95 **8.139149 ms**，`VmHWM` **412,643,328 bytes**，正确性和 eligibility 都通过。[验收范围:348](../../docs/work/1b-b6.md:348) |
| **SHOULD_FIX** | **门槛表漏了已完成的 spike 1。** 当前 ADR 0017 明列 spikes 1、2、格式相关的 spike 5 和架构清单，并已记录 D31 对 spike 3 的修订。0025 自称列出所有门槛，却从 spike 2 开始。[ADR 0025:13](../../docs/adr/0025-op-v1.md:13) · [ADR 0017:23](../../docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md:23) | 补一行“spike 1 已在 Phase 1a 通过”，链接已有验收记录。D31 把 spike 3 移到 v2、首次发布前通过，这部分一致。[1a 验收:11](../../docs/work/1a.md:11) |
| **SHOULD_FIX** | **约 32,000 个 heads 被写成拒签阈值。** 一个带 grant、空 `auth_deps` 的文档 `Delete`，除父 ID 外占 213 bytes；32,000 个父时 body 为 **1,024,213 bytes**，仍低于 1 MiB。这种 writer 若按数头拒签，会拒绝可表达的精确基线。[ADR:157](../../docs/adr/0025-op-v1.md:157) · [B5 G9:57](../../docs/work/1b-b5.md:57) · [编码固定部分:13](../../crates/deve-ledger/src/encode.rs:13) | 以实际编码后的 body 是否超过 1,048,576 bytes 判定，头数只作量级说明。 |
| **SHOULD_FIX** | **“展示不冻结”没有划清边界。** B5 为给定版本明确规定 actor 标签的获胜 grant，也规定设备名取自该 op 引用的 grant。把 `display data` 整体列入未冻结项，容易让客户端用最新 grant 给历史操作改名。[ADR:195](../../docs/adr/0025-op-v1.md:195) · [B5 G7:385](../../docs/work/1b-b5.md:385) | 区分已签名的展示字段、B5 规定的标签选择，以及客户端可自行决定的排版和呈现顺序。 |
| **SHOULD_FIX** | **B7 的树 `Revert` 断言可以因两次空操作而通过。** 测试只查看交付完毕后的树。若 `tu` 和 `b7rv` 都被接纳、都记录了正确权限级别，但两者都没有改变树，`m1` 和 `c0` 仍在 `m3` 下，当前断言全部成立。[vectors_b7.rs:335](../../crates/deve-ledger/tests/vectors_b7.rs:335) | 在交付 `tu` 后断言两个节点回到 `ROOT`，其中 `m1` 恢复为 `b.md`；再交付 `b7rv`，保留现有终态断言。字节一致性结论不受影响。 |

**NICE_TO_HAVE — B7 向量索引和 Unicode 说明。** `cases_cover_the_l0_gaps` 只检查每组第一个名字，`insert_non_ascii` 的第二项 `b7u2` 实际是 `Delete`。而它删除 `abé€𝄞` 中的 `€`，这个位置在 Unicode 标量和 UTF-16 两种计数下都是 3，因此该向量能区分 UTF-8 字节位置，却不能单独区分 UTF-16。既有 CRDT 的 emoji 夹具已覆盖后者。最小修正是区分“该类实例”和“配套操作”，或把删除目标放在非 BMP 字符之后。README 的 `frontière 𝄞` 也应为 **15 bytes、11 个标量**。[向量索引断言:299](../../crates/deve-ledger/tests/vectors_b7.rs:299) · [README:69](../../docs/research/2026-11-24-b5-vectors/README.md:69) · [既有 emoji 夹具:116](../../crates/deve-crdt/tests/common/text_fixtures.rs:116) · [Unicode 标准第 3 章](https://www.unicode.org/versions/Unicode16.0.0/core-spec/chapter-3/)

## Spike 5 与 E1 的逐项结论

| 要求 | 审查结果 |
|---|---|
| 同一旧缓冲、两种交付顺序、同一字符 ID | **通过。** B7 从存储的边重算两种过去，断言 `tX` 在 ledger past、在 replay past 之外，比较精确接纳集及快照。它还分别只交付 `e1`、只交付 `e1b`，排除了一个删除掩盖另一个空操作的可能。两者各自删掉 `(t0,1)`，终态均为 `Xa`。[spike5_xa.rs:162](../../crates/deve-ledger/tests/spike5_xa.rs:162) · [单独删除:218](../../crates/deve-ledger/tests/spike5_xa.rs:218) |
| 迟到重放、并发吊销、到期后送达 | **有直接证据。** `random_orders` 插入迟到重发并比较快照。`k1/r1`、`s1/r3` 覆盖并发情形，表序确实先交付 `r3` 后交付 `s1`。**SHOULD_FIX**：P3 的并发计数只检查 `r ∉ past(o)`，也会把 `o ∈ past(r)` 的先后关系计入。若保留该计数作并发证据，加上反方向不可达判断即可。[重放:220](../../crates/deve-ledger/tests/ledger_fixtures.rs:220) · [夹具:469](../../docs/work/1b-b5.md:469) · [P3 计数:153](../../crates/deve-ledger/tests/p3_arrival_order.rs:153) |
| grant 绑定及合法代签 | **通过。** 签名者、作者、分支和能力分别有独立检查；仓库由 grant 自身签名 envelope 的 `repo` 绑定。`s1/s3` 展示同一服务密钥代不同作者签署，`su` 覆盖控制操作。[grant 与代签夹具:460](../../docs/work/1b-b5.md:460) · [授权实现:103](../../crates/deve-ledger/src/authz.rs:103) |
| 错误作者、过去中的吊销 | **通过，证据应分列。** `k2` 才是错作者；`s9` 的作者合法、签名者错误。`k3/s2` 直接得到 `Revoked`，`q2` 证明依赖已拒绝操作后的传播。ADR 表把相邻检查列在一起，读者不应将它们当成同一反例。[夹具:473](../../docs/work/1b-b5.md:473) · [证据表:215](../../docs/adr/0025-op-v1.md:215) |
| 跨仓库重放与 E1 | **指定的 R1/R2 用例通过。** 测试保留旧签名，只改 `repo`，在 R1 得 stage 4 `WrongRepository`，在 R2 得 stage 6 `BadSignature`；重签同一 body 后，grant 获准，文本 op 因缺件 park。这个阳性对照说明原先确实败在验签。**SHOULD_FIX**：将 E1 的 stage 6 结论明确限于通过新仓库 stage 4 的 body。两份夹具描述符共用根密钥；若新仓库的根恰为该 grant 的 grantee，stage 4 会先给 `Malformed{grantee}`。[repo_rewrite.rs:24](../../crates/deve-ledger/tests/repo_rewrite.rs:24) · [重签对照:95](../../crates/deve-ledger/tests/repo_rewrite.rs:95) · [绑定次序:142](../../crates/deve-ledger/src/check.rs:142) |

## 实际验证与边界

- 指定的三个 B7 Rust 测试目标由 `cargo test --locked` 实际运行，**7/7 通过**。另运行八个既有 ledger 测试目标，**71 项通过，1 项默认忽略**，涵盖编码、签名、登记、fixtures、holds、场景和默认 P3。
- 指定的 `uv run` 在取得只读缓存锁时失败。我随后核实缓存解释器加载的是 **`cryptography==44.0.0`**，用它直接运行同一脚本的 `--check`，退出 0，完整 JSON 逐字节一致。另用原 L0 编码器从 B5 表重新编码 `m3/m4/m5/tu/AN2/AN4`，六行的 body、`OpId` 和签名全部匹配。B7 的 11 个向量也全部通过 Rust 编码器逐字节比对。
- 对 envelope 顺序、载荷 tag、四个保留 kind、签名域和 D36 的 anchor 错误优先级，未发现字节分歧。严格验签路径先重压缩公钥检查规范编码，再调用固定版本 dalek 的 `verify_strict`；上游源码确认其检查小阶点并按字节比较重算的 `R`。[项目验签实现:44](../../crates/deve-ledger/src/crypto.rs:44) · [dalek 2.2.0 源码](https://docs.rs/ed25519-dalek/2.2.0/src/ed25519_dalek/verifying.rs.html#357-379) · [RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032#section-5.1.7)
- 未发现仍需在 v1 新增字段才能满足的 F1–F15 项。F11、F14 以及路线图和 compaction 交接与 D31/D35/D40 一致。此次未重新运行整个 workspace、忽略的重型 P3、Phase 1a 全部穷举或 Docker 性能负载。spike 2 的判断来自提交中的官方回执。两个工作树在审查结束时均无跟踪文件变更。

## Narrow check of r2 (2026-12-01)

- **Verdict on ADR r2:** not ready, with one blocker. Two absolute statements were left on the dependents of unsupported versions and of static rejections. The check also listed should-fix items: the verdict's domain, `auth_deps` in the closure, the label rules, the evidence count, and the wording on concurrent revocation.
- **Verdict on the B7 tests (`368a2e41f`): PASS, no blocker.** They were merged as `e3399fac0`.
- **The answer:** r3 (`5eaa60618`).

### Verbatim

**ADR 0025 r2 暂不宜提交所有者批准。B7 测试分支 `368a2e41f` 在本次窄审范围内 `PASS / no blocker`，可以合并。** 三项原 BLOCKER 中，根签授权例外和 `auth_deps` 的目标种类限制已修复。stage 7 的主规则也已写对，但 ADR 另外两处仍会让实现者对同一操作给出不同结果。`b7u3` 的标量位置、完整 body、`OpId` 和签名均已核实。

审查基线为 `main@03d8e8477` 和 `b7/tests@368a2e41f`。主工作树中的两份受审文档与 `5ed2fc6c0` 相同。已按要求使用 `gpt-6.2-astra`、`high` 独立复核，全程只读。

## 仍成立的发现

| 级别 | 位置与证据 | 失败机制与影响 | 最小修正 |
|---|---|---|---|
| **BLOCKER** | ADR 对不支持版本的后继仍写 “are not admitted and wait”，对静态拒绝的后继仍写 “the ops that depend on them park”。同一 ADR 的 stage 7、架构校验行和实现却都先查已记录拒绝，再查 held，最后查缺件。[ADR:127](../../docs/adr/0025-op-v1.md:127) · [ADR:177](../../docs/adr/0025-op-v1.md:177) · [架构:60](../../docs/architecture.md:60) · [ledger.rs:267](../../crates/deve-ledger/src/ledger.rs:267) | 取 `x8d`，保留 `parents={t0}`，将 `auth_deps` 改为 `{x8,k3}` 后正常重签。`x8` 静态拒绝、未存储，`k3` 的 `Unauthorized:Revoked` 已记录。后继应得终局 `DependsOnRejected`。把 `x8` 换成副本不支持的 `n2`，结果相同。若另一依赖是 held，则应得 `DependsOnHeld`。前一类由 P3 覆盖，后一类有直接状态断言。[B5 夹具:477](../../docs/work/1b-b5.md:477) · [P3:430](../../crates/deve-ledger/tests/p3_arrival_order.rs:430) · [held 断言:308](../../crates/deve-ledger/tests/ledger_holds.rs:308) | 第 127、177 行统一写成“该依赖视为缺失，后继按 stage 7 的优先级裁决”。保留已正确的第 129–135 行。 |
| **SHOULD_FIX** | §5 将同一仓库、完整历史上的承诺写成每个 op 都有 “admitted, or rejected with its code”。[ADR:194](../../docs/adr/0025-op-v1.md:194) | “完整”若指原始帧全部送达，纯 v1 夹具也是反例。`uRoot` 在 stage 3 静态拒绝，`dURoot` 即使收齐所有帧也持续 parked。第 198 行已正确区分副本状态，但第 195 行仍暗示每个 op 都有二值终局。[B5:522](../../docs/work/1b-b5.md:522) · [dURoot:528](../../docs/work/1b-b5.md:528) | 限定为“对相同仓库和因果历史，凡能得出 v1 有效性裁决，其结果和拒绝码跨版本不变”。保留纯 v1 版本的物化承诺。 |
| **SHOULD_FIX** | 架构 §4 已允许任何种类的 `auth_deps`，但同一行仍说它“只参与有效性判定”。B5 的版本对两组边取闭包，anchor 命名 `view(closure(F), b)`。[架构:53](../../docs/architecture.md:53) · [B5:319](../../docs/work/1b-b5.md:319) · [B5:352](../../docs/work/1b-b5.md:352) | 已接纳的 `AN2` 以 `{k1}` 为 frontier。`k1` 经文本父边到 `t0`，再经 `t0.auth_deps` 到建文档的 `c0`。若构造 anchor 版本时只走 `parents`，分支视图会漏掉创建文档的树操作。文本位置沿 `parents` 解释这一点原文是正确的。[t0:464](../../docs/work/1b-b5.md:464) · [k1:470](../../docs/work/1b-b5.md:470) · [AN2:507](../../docs/work/1b-b5.md:507) | 写成“`auth_deps` 参与账本因果闭包；文本位置仅沿 `parents` 解释”。 |
| **SHOULD_FIX** | 展示段最后一句是 “A client must not rename historical ops with a later grant”。上一行把展示字段统称为 grant 的 `kind`、`label`。B5 分别规定 `authors[].kind/label` 和顶层设备 `label`。[ADR:222](../../docs/adr/0025-op-v1.md:222) · [B5 字段:361](../../docs/work/1b-b5.md:361) · [B5 G7:385](../../docs/work/1b-b5.md:385) | 若后继 grant 修改同一 actor 的标签，在包含该 grant 的版本 `V` 中，actor 展示可随 G7 的胜出 grant 改变。旧 op 的**签名设备名**仍取该 op 引用的 grant。宽泛的禁止改名会让两个客户端在同一个 `V` 显示不同的 actor。 | 分开写这两条选择规则，把“不得用后续 grant 改名”明确限定为旧 op 的签名设备名。 |
| **SHOULD_FIX** | 冻结证据段仍写 “B7 adds 11 ops” 和 “The other rows’ `OpId`s are pinned through the vectors and the encoder”。当前 B7 是 6 个 §F 行加 6 个手工 op，共 **12** 个。[ADR:39](../../docs/adr/0025-op-v1.md:39) · [ADR:43](../../docs/adr/0025-op-v1.md:43) · [B7 名录:38](../../crates/deve-ledger/tests/vectors_b7.rs:38) | 例如 `k4` 不在 L0 或 B7 的独立字节表，也不在三个硬编码散列中。夹具构造器从当前 body 调用 `op_id(&body)`。它的预期拒绝码可以抓到判定回归，却无法单凭该断言抓到保持拒绝码不变的字节漂移。[夹具构造:188](../../crates/deve-ledger/tests/support/mod.rs:188) · [散列锚点:113](../../crates/deve-ledger/tests/fixture_rows.rs:113) | 数量改为 12。说明向量逐字节锁定其所列操作，三个专门断言锁定指定散列，其余行由冻结输入和编码规则推导。无需增加 76 个散列。 |
| **NICE_TO_HAVE** | “A revocation concurrent with an op … so the op stays valid” 仍容易被读成并发足以保证接纳。[ADR:120](../../docs/adr/0025-op-v1.md:120) | `k2` 与 `r1` 并发，仍因作者未获授权而拒绝。§3 后面的七步授权算法本身正确。[B5:469](../../docs/work/1b-b5.md:469) · [B5:476](../../docs/work/1b-b5.md:476) | 写成“并发吊销本身不会触发 `Revoked`”。 |

## 上轮发现逐项状态

| 上轮发现 | 状态 | 核对证据 |
|---|---|---|
| BLOCKER · 缺件与 stage 7 优先级 | **partly fixed** | 主段落与架构均已是 `DependsOnRejected → DependsOnHeld → MissingDependency`，全已接纳则继续 stage 8。版本 0 和未知非零版本也已分开。遗留绝对表述见上文第一项。[ADR:125](../../docs/adr/0025-op-v1.md:125) · [B5:224](../../docs/work/1b-b5.md:224) |
| BLOCKER · 根签 grant 被授权全称量词排除 | **fixed** | `g1` 无 grant、无依赖，根签可通过。stage 10 先判 `RootOnly` / `RootCannotWrite`，其他种类依次检查过去、Grant 类型、签名者、作者、分支、能力、对**该 grant** 的吊销。`w` 得 `CapabilityNotGranted`，控制 op 的能力取 undo V3 等级。[ADR:148](../../docs/adr/0025-op-v1.md:148) · [authz.rs:90](../../crates/deve-ledger/src/authz.rs:90) · [g1:458](../../docs/work/1b-b5.md:458) · [w:488](../../docs/work/1b-b5.md:488) |
| BLOCKER · `auth_deps` 被限制为身份或授权种类 | **fixed** | 两份文档均允许任意种类、要求与 `parents` 不相交。`t0 → c0`、`g7 → tX` 两个反例已直接写入 ADR。架构对版本闭包用途的剩余问题见上文。[ADR:112](../../docs/adr/0025-op-v1.md:112) · [架构:53](../../docs/architecture.md:53) |
| SHOULD_FIX · 外部编辑基线 `F_B` | **fixed** | 取上次成功投影记录的 frontier；从当时版本计算则先取分支视图，再取文档自身 DAG 的 heads。Readers 表保留首次发布例外，ADR 0022 明确禁止虚构 `edit_base`。[ADR:114](../../docs/adr/0025-op-v1.md:114) · [Readers:232](../../docs/adr/0025-op-v1.md:232) · [ADR 0022:92](../../docs/adr/0022-projection-dialect-and-byte-fidelity.md:92) |
| SHOULD_FIX · 跨版本承诺及物化引用 | **partly fixed** | 已允许 `n3` 从 parked 转为 `RulesVersionRegression`，并保留 D31 的有效性后分类。物化正确引用 1a 文本与树语义、D32 签署的 B3 r5；B3 第 37 行明确给出覆盖 1a 的顺序。只剩“每个 op 都有裁决”的定义域问题。[ADR:194](../../docs/adr/0025-op-v1.md:194) · [物化引用:208](../../docs/adr/0025-op-v1.md:208) · [B3:37](../../docs/work/1b-undo.md:37) · [D31 分类:62](../../docs/work/epochs-v2.md:62) |
| SHOULD_FIX · 冻结证据覆盖被写大 | **partly fixed** | 三个硬编码散列、P3 默认 40 个历史各 12 种顺序、oracle 在 stage 11 共用 `deve-crdt`，现均写对。其余行的散列和 B7 数量仍需修正。[ADR:41](../../docs/adr/0025-op-v1.md:41) · [P3:39](../../crates/deve-ledger/tests/p3_arrival_order.rs:39) · [oracle:12](../../crates/deve-ledger/tests/oracle/mod.rs:12) |
| SHOULD_FIX · spike 2 混用诊断与正式运行 | **fixed** | 正式 JSON 的三个 p50 为 **106,041 / 148,625 / 1,641,209 ns**，与 ADR 的 0.106 / 0.149 / 1.641 ms 一致。正式门槛为 p95 **8.139149 ms**、`VmHWM` **412,643,328 bytes**，均通过。[ADR:18](../../docs/adr/0025-op-v1.md:18) · [正式门槛:243](../../docs/research/2026-12-01-b6-spike2-official.json:243) · [apply:514](../../docs/research/2026-12-01-b6-spike2-official.json:514) · [commit:530](../../docs/research/2026-12-01-b6-spike2-official.json:530) · [verify:570](../../docs/research/2026-12-01-b6-spike2-official.json:570) |
| SHOULD_FIX · 门槛表缺 spike 1 | **fixed** | 已补 Phase 1a 通过记录。ADR 0017 第 23 行也明确 spike 3 随 D31 移到 v2、须在首次发布前通过。[ADR:17](../../docs/adr/0025-op-v1.md:17) · [1a 验收:11](../../docs/work/1a.md:11) · [ADR 0017:23](../../docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md:23) |
| SHOULD_FIX · 32,000 heads 被当作硬阈值 | **fixed** | writer 现在按实际编码 body 是否 **超过 1,048,576 bytes** 决定拒签，头数只是估算。先前 32,000 个父的 `Delete` 反例不会被此规则误拒。[ADR:172](../../docs/adr/0025-op-v1.md:172) · [B5 G9:57](../../docs/work/1b-b5.md:57) |
| SHOULD_FIX · 展示冻结边界 | **partly fixed** | 已保留签名字段、G7 选择规则和客户端布局自由。末句仍需把历史设备名与版本内 actor 标签分开。[ADR:219](../../docs/adr/0025-op-v1.md:219) · [B5:385](../../docs/work/1b-b5.md:385) |
| SHOULD_FIX · 树 `Undo` / `Revert` 两次空操作可通过 | **fixed** | 同一账本依次断言 `m5` 后两节点在 `m3` 下，`tu` 后回到 `ROOT/b.md`、`ROOT/notes.md`，`b7rv` 后恢复。两次空操作会在中间断言立即失败。[vectors_b7.rs:438](../../crates/deve-ledger/tests/vectors_b7.rs:438) |
| SHOULD_FIX · P3 并发计数仅查单向不可达 | **fixed** | 同时要求两个 op 均 admitted、吊销指向同一 grant，以及 `!lp.contains(r)`、`!u.ledger_past(r).contains(id)`。覆盖测试还断言计数大于零。[并发谓词:149](../../crates/deve-ledger/tests/p3_arrival_order.rs:149) · [覆盖断言:448](../../crates/deve-ledger/tests/p3_arrival_order.rs:448) |
| SHOULD_FIX · E1 的 stage 6 结论过宽 | **fixed** | E1 已限定为通过新仓库 stage 4 的 body。旧签名在 R1 得 `WrongRepository`、在指定 R2 得 `BadSignature`，同一 body 重签后通过验签。若 grantee 恰为新 root，stage 4 先给 `Malformed{grantee}`；该分支由规范和实现支持，ADR 只把前两种情形归于 B7 测试。[E1:51](../../docs/adr/0025-op-v1.md:51) · [绑定实现:142](../../crates/deve-ledger/src/check.rs:142) · [重签对照:94](../../crates/deve-ledger/tests/repo_rewrite.rs:94) |
| NICE_TO_HAVE · 实例与配套操作、Unicode、README | **fixed** | 每个列出的 instance 都对手工 op 和 JSON 解码结果检查谓词。`b7u2`、`b7u3` 列为 companions，并检查同文档和逐级父链。`frontière 𝄞` 实测为 **15 个 UTF-8 字节、11 个标量**。[分类断言:325](../../crates/deve-ledger/tests/vectors_b7.rs:325) · [父链:361](../../crates/deve-ledger/tests/vectors_b7.rs:361) · [README:70](../../docs/research/2026-11-24-b5-vectors/README.md:70) |

D36 的 anchor 优先级也核对一致。规范、决策记录和实现依次为 `NotInPast → NotAntichain → NotVisible`。`AN6` 同时违反后两项，预期为 `NotAntichain`。本次未发现 r2 改变这一顺序。[D36:49](../../docs/research/2026-11-18-decision-log.md:49) · [B5:346](../../docs/work/1b-b5.md:346) · [views.rs:193](../../crates/deve-ledger/src/views.rs:193)

## `b7u3` 的独立核验

**向量正确，Rust 编码逐字节匹配。** `t0` 留下 `ab`，`b7u1` 在位置 2 插入 `é€𝄞z`，`b7u2` 删除位置 3 的 `€`。因此 `b7u3` 唯一父版本是 `abé𝄞z`。按 B5 的零起始标量位置，`z` 在 **4**；按 UTF-16，U+1D11E 占两个码元，`z` 在 **5**。所以 `Delete{4,1}` 删除的字符身份是 **`(b7u1,3)`**。Rust 的终态断言同时验证 `𝄞` 仍可见、这个 `z` 已消失。[B5 F1–F3:97](../../docs/work/1b-b5.md:97) · [生成器输入:126](../../docs/research/2026-11-24-b5-vectors/gen_vectors_b7.py:126) · [字符身份断言:480](../../crates/deve-ledger/tests/vectors_b7.rs:480) · [Unicode 标准 §3.9.2，D91](https://www.unicode.org/versions/Unicode16.0.0/core-spec/chapter-3/#D91)

我另按 B5 字段顺序在内存中拼装了完整 envelope，核对了唯一父 `b7u2`、空 `auth_deps`、intent `7006`，再独立计算散列和签名。结果为 **245 bytes**，payload 为 `02 00000004 00000001`，`OpId` 为 `1bddbd3ca2c0688cbb6722adf3909bb546ec3bfdcb77eb959c3b75ccb8571c71`。完整 body 和签名均与 JSON 相等。Rust 的 `ops_match_byte_for_byte` 将 `b7u3` 纳入循环，分别比较 body、长度、`OpId` 和签名。[JSON:117](../../docs/research/2026-11-24-b5-vectors/vectors_b7.json:117) · [Rust 构造:120](../../crates/deve-ledger/tests/vectors_b7.rs:120) · [逐字节断言:209](../../crates/deve-ledger/tests/vectors_b7.rs:209)

**验证边界。** 本次用已缓存的 `cryptography==44.0.0` 直接运行生成器 `--check`，完整 JSON 逐字节复现。另直接重跑了所给构建目录中的四个 Rust 测试二进制，合计 **12 通过、1 个重型 P3 默认忽略**。`cargo fmt --all --check` 通过，两个指定 diff 的 `git diff --check` 通过。Rust 的重新编译由用户提供的 `cargo test --locked` 回执支持，本次只读复验未重新构建，也未运行全 workspace、Clippy 或 Docker 性能负载。两个工作树均无文件改动。

## Fix check of r3 (2026-12-01)

- **Verdict: PASS, no blocker.**
  - Items 1, 2, 3 and 6 are fixed; items 4 and 5 are partly fixed.
  - Two should-fix items remain: the label rules miss `ROOT`, and one sentence overstates which byte drift is caught.
  - Both are applied before owner approval, with the reviewer's minimal fixes.

### Verbatim

**PASS / no blocker。** 原先关于 stage 7 的阻断项已修复。六项中，第 1、2、3、6 项 **fixed**，第 4、5 项 **partly fixed**。剩余两处分别涉及根签操作的展示和字节回归的证据范围。

已核实 `main@e3399fac0` 包含 `5eaa60618`，两份受审文档与该提交一致。以下仅审查 `03d8e8477..5eaa60618` 的修订。全程只读，未重审或运行 B7 测试。本次运行的 `gpt-6.2-astra / high` 配置未能独立核实。

| 项目 | 状态 | 核对证据 |
|---|---|---|
| 1. 缺失依赖与 stage 7 | **fixed** | 两处旧表述均已改为 “that dependency counts as missing”。对已到达 stage 7 的后继，缺件与已记录拒绝并存时得 `DependsOnRejected`，缺件与 held 并存且无已记录拒绝时得 `DependsOnHeld`，只剩缺件才得 `MissingDependency`。实现遍历两组直接依赖，遇拒绝立即返回，遍历结束后先判 held 再判 missing。[ADR:127](../../docs/adr/0025-op-v1.md:127) · [ADR:177](../../docs/adr/0025-op-v1.md:177) · [B5:224](../../docs/work/1b-b5.md:224) · [ledger.rs:267](../../crates/deve-ledger/src/ledger.rs:267) |
| 2. §5 的裁决定義域 | **fixed** | “wherever a rules-1 validity verdict can be reached” 已限定跨版本承诺。`uRoot` 有静态拒绝裁决，`dURoot` 即使收齐夹具仍可 parked。§5 也保留了纯 v1 版本的物化承诺，并允许 `n3` 在支持其依赖版本后从 parked 转为 `RulesVersionRegression`。[ADR:194](../../docs/adr/0025-op-v1.md:194) · [B5:522](../../docs/work/1b-b5.md:522) · [B5:528](../../docs/work/1b-b5.md:528) · [B5:603](../../docs/work/1b-b5.md:603) |
| 3. `auth_deps` 与位置解释 | **fixed** | 架构现写明“版本与锚点都沿两组依赖取闭包。文本位置只沿 `parents` 解释”。对 `AN2`，从 frontier `{k1}` 沿文本父边到 `t0`，再沿 `t0.auth_deps` 到创建文档的 `c0`，符合 B5 的 `view(closure(F), b)`。实现也分别计算两种过去。Eg-walker 原论文 §2.3 确认，事件的父版本决定文本操作的位置解释基准。[架构:53](../../docs/architecture.md:53) · [B5:319](../../docs/work/1b-b5.md:319) · [B5:352](../../docs/work/1b-b5.md:352) · [B5:507](../../docs/work/1b-b5.md:507) · [state.rs:274](../../crates/deve-ledger/src/state.rs:274) · [Eg-walker 原论文 §2.3](https://api.repository.cam.ac.uk/server/api/core/bitstreams/5b788146-546f-46f7-a40c-fe8bb94034f2/content#page=4) |
| 4. actor 与签名设备标签 | **partly fixed** | 对引用 grant 的操作，两条规则已分清。actor 取版本内命名该 actor 的因果极大 grants，再取其中 `OpId` 最小者的作者条目；设备取该 op 引用的 grant 的顶层 `label`。但新增的两句都漏了根签操作的适用边界，见下方发现。[ADR:224](../../docs/adr/0025-op-v1.md:224) · [B5:385](../../docs/work/1b-b5.md:385) |
| 5. 12 个向量与其余行的证据 | **partly fixed** | 直接读取 B7 JSON 的 `ops`，共 12 项。其中 `m3`、`m4`、`m5`、`tu`、`AN2`、`AN4` 是六个 §F 行，另有六个 `b7*` 操作。三个硬编码 `OpId` 确为 `uRoot`、`uE`、`dURoot`，其余夹具由构造器对实际 body 调用 `op_id(&body)`。第 43 行新增的 “would show only” 仍有反例。[ADR:39](../../docs/adr/0025-op-v1.md:39) · [B7 JSON:67](../../docs/research/2026-11-24-b5-vectors/vectors_b7.json:67) · [fixture_rows.rs:113](../../crates/deve-ledger/tests/fixture_rows.rs:113) · [构造器:195](../../crates/deve-ledger/tests/support/mod.rs:195) |
| 6. 并发吊销 | **fixed** | “does not by itself cause `Revoked`” 与授权算法一致。`k1` 和 `k2` 均与吊销其 grant 的 `r1` 并发，`k1` 接纳，`k2` 得 `AuthorNotGranted`。对照行 `k3` 把 `r1` 纳入过去，前序检查通过，才得 `Revoked`。[ADR:120](../../docs/adr/0025-op-v1.md:120) · [B5:369](../../docs/work/1b-b5.md:369) · [B5:469](../../docs/work/1b-b5.md:469) · [B5:476](../../docs/work/1b-b5.md:476) · [authz.rs:111](../../crates/deve-ledger/src/authz.rs:111) |

**r3 新增的两处误述**

- **SHOULD_FIX** — ADR 第 224–225 行把 grant 标签规则写成适用于任意 actor 和签名设备。取首个已接纳的 `g1` 即可构成反例。它的作者是 `ActorId::ROOT`，`grant=None`，而且任何 grant 都不能把 ROOT 列入 `authors`。照新文字实现，客户端展示仓库所有者时会查找一个不存在的作者条目和设备标签。最小修正是限定 actor 的 grant 选择规则适用于非 ROOT，补明 ROOT 显示为仓库所有者，再把设备规则限定为“对引用 grant 的 op”。[ADR:224](../../docs/adr/0025-op-v1.md:224) · [B5 的 ROOT 展示规则:385](../../docs/work/1b-b5.md:385) · [g1:458](../../docs/work/1b-b5.md:458) · [check.rs:49](../../crates/deve-ledger/src/check.rs:49)
- **SHOULD_FIX** — ADR 第 43 行称，保持所有裁决的字节漂移 “would show only in the vectors and the three anchors”。`rcpt` 不在两份整 op 向量或三个散列锚点中。若在其保留标签 `0x13` 后追加一个零字节，stage 3 仍返回 `ReservedKind`；夹具测试 `pinned_open_bytes` 却会因 body 长度断言失败。该句因此会误导读者判断哪些回归能被现有测试捕获。最小修正是删除这句，保留前面关于向量、散列锚点和推导的说明。[ADR:43](../../docs/adr/0025-op-v1.md:43) · [夹具字节约定:22](../../crates/deve-ledger/tests/common/fixtures.rs:22) · [长度断言:90](../../crates/deve-ledger/tests/fixture_rows.rs:90) · [保留标签的尾随字节对照:390](../../crates/deve-ledger/tests/encoding_vectors.rs:390)

**所有者批准建议：暂不按 r3 原文批准；修正上述两处措辞即可提交批准。**
