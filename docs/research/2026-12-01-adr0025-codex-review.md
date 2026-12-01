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
