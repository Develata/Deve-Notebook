# S1 and S2: batch 1's joint cross-model review (2026-12-03)

- **Why.** The plan signs S1 and S2 off together after a cross-model review (`docs/work/2.md`, "Work items", batch 1). Both specs were written by Claude, but parts of them come from Codex's design studies, so each model family reviewed what the other originated (`codex-orchestration`).
- **The artifact:** `main` at `73552aa0843984fd7cc1acbff68883ea3eb6ac58`, `docs/work/2-s1.md`, `docs/work/2-s2.md`, and the P1 record. Both reviewers found the tree clean at that SHA before and after.
- **The split:**
  - **`codex-reviewer`** (`gpt-6.2-astra`, reasoning effort max, read-only, web search; exit 0, 1,760 s) took what Claude originated: S2 §1, §3 and §4.1; S1, except the items below; the P1 record; and an independent recomputation of every §1.10 vector.
  - **A fresh Opus reviewer** took what came from Codex's studies (D46, D48, and the plan's index design): S2 §2 and §4.2–§7; S1's `detail` column, `heights` and `delivery` tables, the D48 parts of §5 and §10, and §7's index structure.
  - **Both** took the seams between S1 and S2, and between each spec and the plan.
- **The blocker bar,** set by Claude for this review, after D34 and D37. A blocker:
  1. breaks an accepted invariant, an ADR decision or an owner decision;
  2. can lose or duplicate a write or its effect, or makes the host admit what B5 rejects, or the reverse;
  3. leaves a store unrecoverable;
  4. is a contradiction an implementer cannot resolve without a new decision;
  5. makes a stated acceptance test unimplementable.

  Detail the plan defers to P2, P5, P6 or P7 is a should-fix at most.
- **Verdicts:**
  - **Codex: BLOCK,** 13 blockers. Every published vector, E1–E4, C1–C5 and the session proof, was reproduced by its own encoder, C2–C4 for the first time.
  - **Opus: BLOCK,** 1 blocker. Its models found S1 §7's index exact and S2 §2.2's single-splice rules sound (15,168 requests, all twelve vectors).
- **Evidence kept:** `2026-12-03-s1-s2-joint-review/` holds the Opus reviewer's three models and their output.
  - **A gap in it.** Some lines of the kept `.out` files cannot be produced by the kept scripts: the "larger" and mutant lines of `reach_model.out`, the mutant lines of `overlap_model.out`, and the `abcd` line of `splice_model.out`. The reviewer ran variants it did not keep.
  - **Rerun by the verifier:** every line the kept scripts print reproduces. Its own harnesses reproduced the other claims, except one number: the mutant without the same-chain check failed 14,584 and 12,560 checks in two reconstructions, not 8,452. The model's power stands; the number does not.
- **Disposition:** section 3, once Claude has verified each finding.
- **Paths:** home-directory and scratch paths are redacted.

## 1. Codex review of Claude's parts (verbatim)

**结论：S1 与 S2 暂不能联合签核。** 规格允许三个可直接影响数据的结果：CLI 在拒绝后丢失唯一的草稿副本，重启后的账本与 B5 参考实现接纳不同的 op，以及合法请求已经提交但客户端永远取不到完整回执。**十个发布向量全部复现**，包括此前缺少独立复算的 C2–C4。P1 的原始数字支持在预定逻辑存储指标下选择 S，但不能直接支持 S1 所写的链选择策略和锚点耗时。

审查前后均核实分支为 `main`，HEAD 为 `73552aa0843984fd7cc1acbff68883ea3eb6ac58`，`git status --short --untracked-files=all` 输出为空。全程只读。以下故障是从规格、参考实现和依赖源码推出的反例。独立执行的核验及尚未验证的部分列在文末。

#### 阻断项

1. **BLOCKER — S2 §1.5、§1.6、§1.8，拒绝回执可能删掉唯一的用户材料。** §1.8 要求匹配终局回执后立即 `unlink` 并同步目录。§1.6 明说 host 不保留被拒帧，§2.7 又要求从 journal 恢复 stdin 和全部 splice。若 CLI 在删除 journal 后、草稿持久化前退出，重发只能取回错误，取不回输入。原输入文件在拒绝后被覆盖也有同样问题。最小修复是以四元组为键，先幂等持久化原材料和稳定错误并同步目录，成功后才删 journal。首次收到和重发收到 `rejected` 都走这条路径，覆盖命令和签名条目。这正是 ADR 已经规定的顺序。[S2 删除规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:267) · [S2 草稿来源](~/gitclone/Deve-Notebook/docs/work/2-s2.md:642) · [ADR 0024 决策 6](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:219)

2. **BLOCKER — S2 §1.4、§1.8，journal 校验不保护去重身份。** 规范摘要有意排除 `request_id` 和 `creating_key`。重发前的完整性检查仅重算内层请求摘要，也未要求文件名与外层字段相符。一次 `doc.create("x")` 已提交但回执丢失，随后原文档改名。若 journal 内的 ID 损坏一个比特，内层校验仍通过，host 可按新的树 heads 创建第二个 `x`。这违反“损坏条目永不发送”的 P7 测试。最小修复是校验整个版本化 journal 条目，核对文件名与 key、ID，以及内外两处 `repo`。线上请求摘要可以保持原定义。[S2 摘要边界](~/gitclone/Deve-Notebook/docs/work/2-s2.md:138) · [重发检查](~/gitclone/Deve-Notebook/docs/work/2-s2.md:273) · [树命令构造](~/gitclone/Deve-Notebook/docs/work/2-s2.md:564)

3. **BLOCKER — S1 §3、§4、§6，pending op 的原到达顺序无法恢复。** 让两个同文档的单字符插入都等待同一依赖，余量只够一个。它们可以在同一毫秒入库。交换到达顺序，重启前可得到完全相同的主表：两者都没有 `seq`，`received` 相同，`waiting` 按 `OpId` 排列。依赖到达后，参考 `Ledger` 按原到达顺序唤醒，两个历史应接纳不同的插入。任何只看这些表的实现至少错一次。最小修复是持久化足以恢复 pending 相对到达顺序的序号，并在唤醒及提高限额时使用。D45 已批准的 `seq` 是**接纳**顺序，新增恢复事实需要明确签核。[S1 主表](~/gitclone/Deve-Notebook/docs/work/2-s1.md:94) · [参考工作队列](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:469) · [计划要求相同调度](~/gitclone/Deve-Notebook/docs/work/2.md:237)

4. **BLOCKER — S1 §3、§4、§9，缺少控制 op 的作者与授权级别。** B5 要求永久保留每个 `Undo`、`Revert` 的 `(author, level)`。同一作者先用 `UNDO_ANY` 撤销别人的操作，后来只剩 `UNDO_OWN`，再尝试 `Revert` 自己的旧 `Undo`。参考实现仍要求 `UNDO_ANY`。S1 的 header 与派生表都没有这对值，而且只允许为 grant 读取历史帧。猜测级别会改变 B5 结论，沿嵌套 `Revert` 递归重算则破坏 S1 的历史校验界限。最小修复是增加按 `OpId` 查找的派生记录，随接纳事务提交、按因果顺序重建，并覆盖重开后的嵌套控制操作。无需增加主数据。[B5 永久保留规则](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:298) · [S1 header 承诺](~/gitclone/Deve-Notebook/docs/work/2-s1.md:115) · [参考授权实现](~/gitclone/Deve-Notebook/crates/deve-ledger/src/authz.rs:16)

5. **BLOCKER — S2 §1.5–§1.6，`rejected_seen` 在两种情况下给错终局。** 第一，op 同时依赖一个 held op 和一个仅在本 key 的旧拒绝条目中出现的缺失 op。B5 使它进入 held，S2 只对 parked 检查 `rejected_seen`，于是永久记录 `DependsOnHeld`，而 ADR 决策 6 首个匹配行要求 `DependsOnRejectedRequest`。第二，`P` 已经通过独立 delivery 入账为 parked，随后 `[P, 坏帧]` 被拒。§1.6 会把未 admitted 的 `P` 加入集合，导致同 key 的后续子请求永久被拒，尽管 `P` 有独立来源且仍可能接纳。最小修复是在请求结算层按 ADR 顺序检查外部依赖，区分“仅在拒绝条目出现”和“账本已有 pending 记录”，保持 B5 自身的 stage 7 顺序。[S2 判定](~/gitclone/Deve-Notebook/docs/work/2-s2.md:169) · [S2 集合定义](~/gitclone/Deve-Notebook/docs/work/2-s2.md:216) · [ADR 优先级](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:196) · [B5 参考判定](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:267)

6. **BLOCKER — S1 §1、§10，首次建库存在无法按规格恢复的停机点。** redb 5.0.0 创建数据库时先扩展文件，再两次刷新文件头。此时应用的首个 `meta` 事务可以尚未开始。停机后留下有效、非空、没有 `meta` 的 redb 文件，S1 要求将其判坏，P4 却要求 `init` 各步可重跑。最小修复是在同目录临时库内完成 schema、descriptor 和 pin 的初始化，关闭并可靠地无覆盖发布，再同步目录。保留对来历不明的无版本库的拒绝。在写好 redb 头和提交 `meta` 两侧各放一个 kill barrier。[S1 打开规则](~/gitclone/Deve-Notebook/docs/work/2-s1.md:25) · [redb 5.0.0 初始化源码](~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/redb-5.0.0/src/tree_store/page_store/page_manager.rs:1221) · [P4 重跑要求](~/gitclone/Deve-Notebook/docs/work/2.md:407) · [Linux `fsync(2)`](https://man7.org/linux/man-pages/man2/fsync.2.html)

7. **BLOCKER — S1 §1 与 S2 §1.2、§1.4、§1.5、§4.3，仓库绑定在两个入口有缺口。** S1 仅在调用者传入 pin 时才核对，换进另一个描述符和 `meta.repo` 自洽的数据库也能打开，随后 `hello` 把这个值报为已固定的仓库。B5 和 P4 要求信任来源独立。另一个缺口在单消息写入：multipart `finish` 明确检查仓库，普通写的有序检查没有同一条。外层请求写 B、内层帧属于 A，发给 A 时，声明摘要和 B5 帧检查都可通过。最小修复是打开已有库、恢复及独立回放时要求可信预期 pin，并在两种传输共用的去重入口先检查 `request.repo == host.repo`。内层帧的 B5 `WrongRepository` 仍按其原语义记录。[S1 绑定](~/gitclone/Deve-Notebook/docs/work/2-s1.md:31) · [B5 首次信任](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:302) · [S2 普通写](~/gitclone/Deve-Notebook/docs/work/2-s2.md:147) · [S2 分片写](~/gitclone/Deve-Notebook/docs/work/2-s2.md:748)

8. **BLOCKER — S1 §2、§5、§12 与 S2 §1.3、§1.6、§6，别名写没有同时满足两份规格的路径。** `aliases` 是主表。S1 明列两个入口唯一可写的表，并要求 P2 验证该白名单，其中没有 `aliases`。S2 却要求 alias CAS 作为零 op 的 durable command 提交。拆成两个事务会出现回执已提交、别名未改的状态。此外，通用命令准入需要 branch 和 capability，`alias.remove` 没有普通 `B` 参数，B5 也没有 alias capability。最小修复是写明 alias CAS 与匹配回执同事务、零 admission、零文档事件，并指定这类本机元数据命令的授权判断。[S1 写白名单](~/gitclone/Deve-Notebook/docs/work/2-s1.md:53) · [白名单验收](~/gitclone/Deve-Notebook/docs/work/2-s1.md:360) · [S2 命令授权](~/gitclone/Deve-Notebook/docs/work/2-s2.md:95) · [别名契约](~/gitclone/Deve-Notebook/docs/work/2-s2.md:887)

9. **BLOCKER — S2 §1.6、§4.1、§4.3、§6，合法提交可能永远收不到完整回执。** `g1` 帧长 344 字节。一个含 45,000 个 `g1` 的合法条目长 **15,660,039 字节**，低于 16 MiB。B5 接受重复帧，回执必须按出现顺序为每个列出 ID 和标志。单是十六进制 ID 就有 **2,880,000 字节**，已超过 2 MiB。`request.detail` 只分页 `detail`，重发和 `request.status` 都遇到同一上限。最小修复是让终局回执返回有界摘要，并为固定于该回执的 `ops` 提供分页。`waiting.missing` 也需要同样的边界。[回执逐项要求](~/gitclone/Deve-Notebook/docs/work/2-s2.md:203) · [消息上限](~/gitclone/Deve-Notebook/docs/work/2-s2.md:704) · [请求上限](~/gitclone/Deve-Notebook/docs/work/2-s2.md:751) · [现有分页接口](~/gitclone/Deve-Notebook/docs/work/2-s2.md:888)

10. **BLOCKER — S1 §3 与 S2 §1.6、§2.7，分页输出仍可能无法持久化。** S1 要求整个拒绝 `detail` 装进一条 redb value。设旧基线有 101,000,000 个字符，每个来自不同的单字符 op，当前版本已删除它们。一个很小的旧基线区间删除请求即可产生冲突。按指定的 `(op, offset, len)` 表示，单是 `missing_ids` 的 op 字段就需 **3,232,000,000 字节**，超过 redb 单值上限 **3,221,225,472 字节**。该历史仍在 B5 文档计数范围内。最小修复是把逻辑回执编码为清单及有界不可变分块，在同一事务提交；这只改变已批准事实的物理表示。[S1 单值布局](~/gitclone/Deve-Notebook/docs/work/2-s1.md:135) · [S2 冲突字段](~/gitclone/Deve-Notebook/docs/work/2-s2.md:630) · [redb 5.0.0 大小常量](~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/redb-5.0.0/src/tree_store/page_store/base.rs:18)

11. **BLOCKER — S1 §8 与 S2 §4.1、§5、§6，客户端无法指定一部分合法历史版本。** 40,000 个 head 的 Frontier 仅 JSON 数组就需 **2,680,001 字节**。对于手持这些 ID、没有 anchor、所需版本也非 tip 的客户端，`view.get`、`checkout` 的首个请求已超过 2 MiB，`stream.resume` 也要求传 Frontier。§5.3 的摘要引用只解释页与页之间，multipart 只接受写请求。最小修复是提供有界上传或注册精确 Frontier 的方式，让首次读取、导出及恢复都能使用经验证的版本引用。不得为适配消息大小而裁剪 heads。[S1 历史读取承诺](~/gitclone/Deve-Notebook/docs/work/2-s1.md:267) · [S2 宽 Frontier](~/gitclone/Deve-Notebook/docs/work/2-s2.md:830) · [版本输入类型](~/gitclone/Deve-Notebook/docs/work/2-s2.md:872) · [恢复签名](~/gitclone/Deve-Notebook/docs/work/2-s2.md:894)

12. **BLOCKER — S2 §1.4、§4.3 的原子条目上限，与治理撤销契约不相容。** D48 和目录要求对一个治理 cut 中该设备的全部有效 grant 各签一个撤销，并作为**一个条目**结算。B5 没有限制一台设备可有多少 grant。取 262,145 个，仅签名就超过 16 MiB。拆成多个普通请求会暴露部分撤销，重试也不再对应原来的一张回执。最小修复是给这项命令定义可流式暂存、最后一次原子结算的表示，或由 owner 明确修改全量原子撤销的契约。提高一个固定上限只会移动反例。[每请求上限](~/gitclone/Deve-Notebook/docs/work/2-s2.md:751) · [撤销契约](~/gitclone/Deve-Notebook/docs/work/2-s2.md:909) · [P4 要求](~/gitclone/Deve-Notebook/docs/work/2.md:416)

13. **BLOCKER — S1 §3、§4，持久计数器给 B5 增加了停机边界。** 文档受 stage 12 限制，仓库和树没有同样的 op 数上限。第 `2³²+1` 个合法仓库 op 无法取得 `seq:u32`，按 S1 必须停 host，重启仍无法处理。跨 DAG 交替使用因果依赖还可让 `h:u32` 在各自 DAG 的 `seq` 溢出前先耗尽。最小修复是在 schema v1 冻结前扩宽持久 `seq`、链位置和高度，按实际可存储容量核实上界，在边界测试中使用注入计数器。不能把存储字段用尽写成 B5 的拒绝或 hold。[S1 序号规则](~/gitclone/Deve-Notebook/docs/work/2-s1.md:94) · [S1 派生字段](~/gitclone/Deve-Notebook/docs/work/2-s1.md:163) · [B5 stage 12](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:229)

#### 其余规格与接缝

- **SHOULD_FIX — S2 §1.8，journal 无法重建承诺的创建顺序。** `created` 是秒级墙钟且仅供展示，文件名含随机 ID。两个同秒条目或时钟回拨后无法重建先后，两个针对同一别名的 CAS 可因此交换结果。最小修复是在发布时分配持久单调序号，并把“创建顺序”定义为该发布顺序。[journal 字段](~/gitclone/Deve-Notebook/docs/work/2-s2.md:246) · [重发顺序](~/gitclone/Deve-Notebook/docs/work/2-s2.md:280) · [ADR 顺序要求](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:194)
- **SHOULD_FIX — S2 §1.8，清理与放弃缺少并发规则。** 创建临时文件和取得 `flock` 是两步，清理者可在中间先拿锁并删除活跃文件。`abandon` 同样没有要求先拿条目锁，而且允许删除没有匹配终局的条目，超出了计划的出队规则。最小修复是复用 P4 已写明的稳定发布锁，让 `abandon` 核实条目身份、跳过在途项，并明确用户主动放弃所适用的状态。放弃时的 `status=unknown` 不能证明在途写尚未提交。[S2 发布与清理](~/gitclone/Deve-Notebook/docs/work/2-s2.md:259) · [S2 abandon](~/gitclone/Deve-Notebook/docs/work/2-s2.md:291) · [计划出队条件](~/gitclone/Deve-Notebook/docs/work/2.md:322) · [P4 已有发布锁](~/gitclone/Deve-Notebook/docs/work/2-p4.md:49)
- **SHOULD_FIX — S2 §1.8，无法恢复旧 key 时，“重跑命令”仍可重复用户动作。** 原位置插入已提交但回执丢失，旧 key 随后不可用。用户用新获授权的 host key 重跑，旧条目报 `JournalKeyUnavailable`，规范随即让新命令按新 ID、新基线执行，可能再插一次。服务器对原四元组的去重仍成立。最小修复是给重试提供能指回旧动作的标识，无法判定时让用户显式选择作为新动作执行，同时允许无关写继续。[恢复规则及其重复插入示例](~/gitclone/Deve-Notebook/docs/work/2-s2.md:279)
- **SHOULD_FIX — S1 §10 与 S2 §1.1、§1.5、§1.11，恢复表过度概括。** 已有 `waiting` claim 的第二次结算在 commit 前崩溃，旧 claim 仍在。首次提交的是 claim 时，重发要重新判断。原地恢复若备份已含终局，`status` 返回原回执；若只含 claim，返回 `waiting`。S2 §1.11 现在却笼统要求 `unknown`。最小修复是按备份中的 `absent / waiting / terminal` 分三行，并让 kill 测试比较事务前后两个已提交状态。[S1 崩溃表](~/gitclone/Deve-Notebook/docs/work/2-s1.md:293) · [S2 状态规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:185) · [P6 测试文字](~/gitclone/Deve-Notebook/docs/work/2-s2.md:383)
- **SHOULD_FIX — S1 §4–§6、§10 与 S2 §5.1，提高限额及重建需要明确纳入提交边界。** 提高限额的维护事务能接纳 held op 及其后继。若只按 §5 的 request/delivery 两类分配 `n`，旧游标在普通重启后仍有效，却漏掉这些接纳。缓存淘汰后还必须保留首条之前的指纹，单凭剩余行的后继哈希不能还原它。另一个窗口是重建已删派生表、尚未重放完时停机，普通 open 又信任派生表完整。最小修复是统一所有接纳事务的编号与缓存提交，明确保存前驱指纹及超预算批次的 reset，并要求重建原子切换或有可恢复的进度标志。[S1 重建](~/gitclone/Deve-Notebook/docs/work/2-s1.md:146) · [提高限额事务](~/gitclone/Deve-Notebook/docs/work/2-s1.md:219) · [S2 每次接纳及缓存契约](~/gitclone/Deve-Notebook/docs/work/2-s2.md:781)
- **SHOULD_FIX — S1 §8 与 S2 §6，别名分页没有固定读版本。** 改别名不产生 op，也不改变 Frontier。第一页返回 `a` 后，另一个客户端删除 `a` 再添加 `b`，第二页可以返回 `b`，两页合起来不属于任何一个时刻。最小修复是给别名页绑定本机别名版本，变动时显式使游标失效，或在有界快照上分页。恢复备份后，普通历史页指向已经不存在的 `F` 时也应有明确的版本失效结果。[S1 短读事务](~/gitclone/Deve-Notebook/docs/work/2-s1.md:267) · [S2 别名分页](~/gitclone/Deve-Notebook/docs/work/2-s2.md:887)
- **SHOULD_FIX — S1 §1、§5，对 redb 的两个无条件断言不成立。** 5.0.0 在范围锁和整库锁均返回 `Unsupported` 时可以继续打开；仅靠 `ExclusiveWriter` 不足以落实 Q10。`restore_savepoint` 在修改前也可直接返回 `InvalidSavepoint`，恢复中途失败才 poison，已锁存的 I/O 错误还有自己的结果。最小修复是让 P6 在不支持所需锁的存储上拒绝启动，并规定任何 restore 错误都立即中止事务、停止 host，不依赖后续 `commit()` 得到特定错误。仓内探针只验证了成功恢复。[redb 锁实现](~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/redb-5.0.0/src/tree_store/page_store/page_manager.rs:752) · [redb 恢复实现](~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/redb-5.0.0/src/transactions.rs:1258) · [redb 官方事务文档](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.restore_savepoint)
- **SHOULD_FIX — S2 §3、§4.1，握手和重复 call ID 缺少可互操作的结果。** 在成功协商 `deve.v1` 后发 `hello(version=2)`，§3 只为缺 capability 明定关闭，而 P6 要求版本不合时任何写都不能执行。两个在途调用共用 ID 时，若错误和原结果都按 JSON-RPC 回显该 ID，客户端无法区分。最小修复是写明 `hello` 成功前的状态、版本拒绝和关闭规则，以及重复 ID 的连接级处理和重连查询；合法 notification 被忽略时不回响应。WebSocket 子协议协商与应用层 `hello` 应各有测试。[S2 握手](~/gitclone/Deve-Notebook/docs/work/2-s2.md:674) · [S2 call ID](~/gitclone/Deve-Notebook/docs/work/2-s2.md:694) · [P6 版本门](~/gitclone/Deve-Notebook/docs/work/2.md:514) · [JSON-RPC 2.0 §§4–5](https://www.jsonrpc.org/specification) · [RFC 6455 §4.2.2](https://www.rfc-editor.org/rfc/rfc6455.html#section-4.2.2)
- **SHOULD_FIX — S2 §1.2、§1.5、§1.9，现有 fixtures 已能触发文中漏列的分支。** E1 的 `g1` 对 D1 同时列出 E 和 P，因此 Phase 2 的 D1 host 就可能在 `hello` 时没有唯一作者。§1.9 又只给签名条目列出 B5 原码，§1.5 明许 host-built command 以 `CapacityExceeded` 等 B5 原因终局拒绝。最小修复是写明多作者在 Phase 2 即可发生，补齐命令侧稳定码，并用 `[g1, 同体坏签名 g1]` 检查逐次帧的 copy-refusal 不被最后按 `OpId` 查询到的 admitted 状态覆盖。[S2 作者绑定](~/gitclone/Deve-Notebook/docs/work/2-s2.md:64) · [S2 代码表](~/gitclone/Deve-Notebook/docs/work/2-s2.md:315) · [B5 的 g1](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:458)
- **NICE_TO_HAVE — S1 §3，布局总则与实际字段不一致。** 总则称 key 均定宽，`meta` 和 `aliases` 却使用字符串。S2 说 waiting 在 digest、form 后无其他内容，S1 还为它保存 `received`。最小修复是标明可变长 key，以及 `received` 属于本机元数据，并说明首次写 claim 和更新 claim 时取哪个时间。[S1 布局](~/gitclone/Deve-Notebook/docs/work/2-s1.md:70) · [S1 回执时间](~/gitclone/Deve-Notebook/docs/work/2-s1.md:140) · [S2 waiting 记录](~/gitclone/Deve-Notebook/docs/work/2-s2.md:215)

#### P1、S1 §7 与 redb 测量

**已核实。** 三个本机原始输入的 SHA-256 均与 P1 记录吻合。提交的 JSON 与本机保留的最终结果相同，SHA-256 为 `fe20dc57cb1aa678bb17a3e74e1093b2ef7a4a97b655a779f44a5d2f2a8f957f`。按预登记的全流、L 与 R 合计口径，24/24 组通过。最高平均值分别为 **123.126 逻辑字节/op** 和 **0.508 新交叉链叶/op**，上限分别是 256 和 4。I0 的 1,108,076 个 op 上，own-DAG 策略将链数从 30,334 增至 30,340。F 在必测流上超标，选择 S 有数据依据。我另用独立的内存模型对五个固定拓扑序顶点的 1,024 个 DAG、32 个顶点子集和两种平局规则做了 65,536 次 entry-scan 对照，未发现与直接可达性判断不一致。[P1 记录](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p1-reachability.md:68) · [原始 JSON](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p1-reachability.json) · [计量定义](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p1-reachability.md:257)

- **SHOULD_FIX — S1 §7 与 P1 的链平局规则不同，足以改变链数。** P1 在表大小相等时选较早的接纳编号，S1 选最小 `OpId`。取同 DAG 的根 `a,b`，先到 `a`，但 `id(b)<id(a)`；`c` 合并两者，`d` 只接 `a`。P1 让 `c` 续 `a`，所以 `d` 新开链，共 **3** 条；S1 让 `c` 续 `b`，`d` 可续 `a`，共 **2** 条。最小修复是采用已测的同 DAG 接纳顺序作平局规则，或按真实 `OpId` 重跑后更新 §7 的数字。[S1 链策略](~/gitclone/Deve-Notebook/docs/work/2-s1.md:240) · [P1 实际选择代码](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/index.rs:149)
- **SHOULD_FIX — S1 §9、§11 引用的 0.24 秒没有单独测量 S1 所选算法。** I1 的第一个 own-DAG 锚点有 10,009 个 heads。实测同时执行了 **50,105,054** 次 `NotInPast` probe、**100,170,072** 次逐对 lookup 和 **29,785** 个 entry 的扫描，共 **0.252 秒**。S1 选择的路径已经删除逐对循环，并为直接依赖加了捷径。`trie_visits` 也不计 `entries()` 遍历的节点。逻辑节点访问无法一对一换算为物理读页。最小修复是把 D45 的数字标成原对照程序总耗时，单测两种实际检查，分别报逻辑访问、缓存命中和物理 I/O。D45 对大型锚点的接受仍成立。[P1 计时代码](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/mod.rs:427) · [扫描计数实现](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/trie.rs:376) · [S1 耗时主张](~/gitclone/Deve-Notebook/docs/work/2-s1.md:284) · [D45](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:95)
- **SHOULD_FIX — S1 §7、§9 的无条件 entry scan 与计划中的小 Frontier 成本界限不一致。** 令两个互不可比的 heads 各合并越来越多祖先链，锚点直接依赖这两个 head。`|F|=2`、`d` 固定，完整扫描仍随历史增长。D45 明确接受的是仓库级大锚点的成本。最小修复是对小 `F` 用逐对 membership，对大 `F` 按已存表大小选较便宜的检查，并保留 D36 错误优先级；或把修改后的成本契约明确写回计划。P2 的固定 `F`、增长历史测试已有位置。[计划成本界限](~/gitclone/Deve-Notebook/docs/work/2.md:263) · [S1 自述差异](~/gitclone/Deve-Notebook/docs/work/2-s1.md:284) · [P2 测试](~/gitclone/Deve-Notebook/docs/work/2.md:388)
- **SHOULD_FIX — S1 §4、§7，撤销查询漏算了找到相关链的成本。** `reach_L_revoke` 以 `(chain, grant)` 为键，而查询从 grant 开始。某 grant 在同一条链被撤销 N 次，`r=1`，扫 `revocations_by_grant` 仍有 N 行，按现有另一索引则可能扫全部链。P1 的真实查询样本全是 `r=0`。最小修复是把首个撤销位置按 `(grant, chain)` 建可范围扫描的索引，分别计枚举行数和 `d·r` 次 membership probe。[S1 表键](~/gitclone/Deve-Notebook/docs/work/2-s1.md:162) · [S1 成本](~/gitclone/Deve-Notebook/docs/work/2-s1.md:246) · [P1 覆盖](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p1-reachability.md:127)
- **SHOULD_FIX — P1 的逻辑单位及 oracle 覆盖不能直接移作 S1 的实存结论。** P1 的 S 字节公式为每索引 `16 + 16×叶 + 32×分支`，行指标只计新增交叉链叶。S1 还保存两套 `OpId` key、节点和链记录等。另查大输入 oracle，实际以栈遍历真值，对 L、R 的 S 查询做比较；方法文字还声称比较两种表示。最小修复是保留 D44 原指标，另报完整逻辑行及 redb 实存页，校正 oracle 说明，或补对 F 的真实查询比较。[P1 字节公式](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/index.rs:70) · [大输入 oracle](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/mod.rs:507) · [方法文字](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p1-reachability.md:340)
- **SHOULD_FIX — S1 §1、§5、§11 对 redb 探针的外推超过样本。** Mac 上 2.28 GB 文件的 commit p50 为 **4.00/8.98 ms**，kill 后重开为 **11,468/8.2 ms**，对应 quick repair 关/开，引用基本正确。探针使用 `Database::create` 默认缓存，未设置 S1 的 64 MiB；fresh 文件开 quick repair 的 p50 为 **8.00 ms**。两个尺寸不足以证明成本与尺寸无关，`1/p50` 也不能给出持续吞吐上限。B6 正式 keystroke p95 为 **8.14 ms**，16 ms 是门槛，不能据其减去另一个分布的 p50 得出端到端余量。最小修复是校正文案，P2/P6 用实际缓存配置记录总吞吐和端到端分位数。[探针源代码](~/gitclone/Deve-Notebook/docs/research/2026-12-02-s1-redb-probe/src/main.rs:66) · [探针数字](~/gitclone/Deve-Notebook/docs/research/2026-12-02-s1-redb-probe/README.md:21) · [B6 正式结果](~/gitclone/Deve-Notebook/docs/work/1b-b6.md:316)
- **NEEDS_VERIFICATION — S1 §8、§9，冷装载的历史有效性检查为零尚无实现证据。** 现有 B6 逐条调用 `text.apply()`，Eg-walker 的该入口检查重复事件、父项和范围。直接沿用会使计划明定要计数的历史检查随冷文档增长。最小验证是在 P2 用同形 append 比较热、冷及三种历史长度，分别计解码、物化和真实有效性检查。若走专用的已接纳回放入口，应验证它重建相同视图。[S1 零校验主张](~/gitclone/Deve-Notebook/docs/work/2-s1.md:274) · [B6 回放](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/store.rs:473) · [内核入口](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker.rs:1184)

#### 独立向量复算

编码器在内存中按 S2 §1.4、§1.2 及其引用的 B5 原语构造字节。`g1`、`g2` 取自 B5 发布数据。九行均先编码、计算，再与发布的**完整请求字节和摘要**比较。没有读取或运行 `gen_vectors.py`。表中长度不含摘要域标签，SHA-256 的输入含 NUL 结尾的 `TAG_REQUEST_DIGEST`。[S2 字节定义](~/gitclone/Deve-Notebook/docs/work/2-s2.md:111) · [B5 帧数据](~/gitclone/Deve-Notebook/docs/research/2026-11-24-b5-vectors/vectors.json) · [S2 发布值](~/gitclone/Deve-Notebook/docs/research/2026-12-02-s2-vectors/vectors.json)

| 向量 | 请求字节数 | 完整 SHA-256 |
|---|---:|---|
| E1 | 387 | `a9599ab2231a1df7645cd229344270f08cebe27eada29ce58bd0197524698fa0` |
| E2 | 716 | `959065f4104b4baa360a8068fd93c2c6c05066da22573f12d7796235651296e5` |
| E3 | 716 | `67362ba1b876453f7aa567ccdae1fd7062fe6d18ccf5965e96d2e3ba15faff5f` |
| E4 | 387 | `020a6036fb7a7f0ce0dcd8721c3aa3038f2108706cf9cc715ff424551f421021` |
| C1 | 216 | `e3851867cfd3ab3da66cc2845588157f697067b31219dd7ed16fe4e1653c6595` |
| C2 | 216 | `2a207b35366cbd59671db068dc72237204c54b061425a140f2267b6e9702e9f5` |
| C3 | 216 | `28ba0a1bbaa164641c6bdd0981e987f814e80dce4596271c4c58167b9631c977` |
| C4 | 217 | `da971d1945788d03cc0ac35439075745362c4d72e7bdd42ed24be90460226a51` |
| C5 | 194 | `2320d6977e0b6faea8be006128cb0d1e59ab21270219ad5fbf94a80abfb20022` |

**会话证明 S1 也完全匹配。** message 为 **99 字节**，`TAG_LOCAL_SESSION ‖ message` 为 **127 字节**，Ed25519 签名为 **64 字节**。用 B5 的 D2 测试种子独立签名，所得签名与发布值逐字节相符。本地域验签成功，同一签名换 `TAG_OP_SIG` 验签失败。两个 SHA-256 是便于复核的指纹；Ed25519 直接签上述 127 字节。[S2 证明格式](~/gitclone/Deve-Notebook/docs/work/2-s2.md:69) · [B5 测试种子](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:440) · [RFC 8032 §5.1.6](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.6)

| 项目 | 完整值 |
|---|---|
| `SHA-256(message)` | `28a9c1d81180529ac40252c1522b25977e4804beca8c556f7a29dbcc73ffbb67` |
| `SHA-256(TAG_LOCAL_SESSION ‖ message)` | `fc953637bd556bd99bb17d6def69dc0405552d8ad09c8a76c6c833c6526b1c11` |
| Ed25519 签名 | `731bcdf2e462ea6f03a6afe29aa87e651d3f6e042039698a2b6527b5da75b72e9c380e52cb4d0e6b25e50282dbd609a391e779768ccdf1acac0c5381b5fe390f` |

**NICE_TO_HAVE — S2 §1.10，两个向量输入需要写得更精确。** E4 正文只说翻转一个签名字节，不能从文字唯一确定发布值。我取 `g1.signature[63] ^= 0x01` 后匹配。C2 的 `Q` 也不在 B5 列出的 actor 中，我沿用 ASCII 名零填充到 32 字节的约定。另一个容易误用之处是 C1 的基线 `{t0}` 只有 `"ab"`，第二个 splice `(3,2,"é")` 越界。最小修复是补上 E4、Q 的确切输入，并标明 C1 用于编码验收，另给 P5 有效编辑样例。**没有未复现的发布值。** [S2 向量说明](~/gitclone/Deve-Notebook/docs/work/2-s2.md:329) · [B5 actor 与 `t0`](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:440)

#### 未覆盖

没有执行尚未实现的 P2、P5、P6、P7，没有重跑完整七顶点枚举、原始性能负载、真实进程 kill、Linux 文件系统锁、磁盘页 I/O 或 768 MB 整机验收。R 查询、`r>0` 的撤销、树 `Move` 的回放查询仍缺生产测量。会话向量验证覆盖该合法签名及跨域负例，未穷尽 B5 §A.5 的异常点编码。按分工，S2 §2、§4.2–§7 和 S1 指定的 D48 字段及索引结构正确性只核对了与本审范围的接缝。
## 2. Opus review of the parts from Codex's studies (verbatim)

### Opus review: S1 and S2 joint review (my scope)

- **Reviewer:** fresh Opus, independent and adversarial, read-only.
- **Artifact:** `main` at `73552aa0843984fd7cc1acbff68883ea3eb6ac58`. Before the review `git rev-parse HEAD` gave that SHA and `git status --porcelain` was empty. After the review it gave the same SHA and the status was still empty.
- **Scope, as the brief sets it:**
  - S2 §2, §4.2, §4.3, §5, §6 and §7;
  - S1 §3's `detail` column, §4's `heights` and `delivery` tables, the D48 parts of §4, §5 and §10, and §7's index;
  - the five seams the brief lists.
- **Evidence classes:**
  - **verified:** a `file:line`, a primary source, or a run whose source and output are in `opus-scratch/`;
  - **inferred:** a reading of the specs;
  - **unverified:** neither.

#### Verdict

**BLOCK, with one blocker (B1).** It is narrow and cheap to repair. Everything else is SHOULD_FIX or below.

**The index (S1 §7) is exact.**

- **What I checked:** an independent model of S1 §7's rules against DFS ancestry, 9,000 random histories of up to 40 ops over a repository, a tree and up to four documents (`opus-scratch/reach_model.py` and `reach_model.out`). It checked:
  - the prefix invariant and every table entry, in L and R;
  - membership by one probe per direct dependency;
  - revocations by the first revoking position per chain;
  - anchor `NotInPast` with the dependency shortcut, and `NotAntichain` by the entry scan with its same-chain check.
- **The result:** 0 failures.
- **The model has power.** Two wrong variants fail in it:
  - dropping the scan's same-chain check fails 8,452 anchor checks, so the host would admit an anchor B5 rejects;
  - merging the tables only fails 149,431 checks (S5a).
- **One condition (S5):** the merge must include each dependency's own `(chain, pos)` entry, as P1's method defines `full(d)`. S1's own sentence omits that entry.

**The overlap rules of S2 §2.2 hold for a single splice.**

- **What I checked:** an independent gap model of a FugueMax list (`opus-scratch/overlap_model.py` and `overlap_model.out`), with both same-gap orders:
  - every base of length 1–4;
  - every subset of old characters deleted in `C`;
  - at most one concurrent insert per old gap;
  - every replace, delete and insert.
- **The result:**
  - every accepted request gives `C` with exactly the old run replaced, so 3,031 accepted requests out of 15,168 gave 0 mismatches;
  - all twelve vectors of §2.2's two tables reproduce, including the `--merge` ones.
- **Agreement with Codex.** For replaces alone, the model's counts equal those of Codex's study exactly: 5,992 cases, 943 accepted.
- **Power:** a mutant that always uses the left gap fails 333 of those.
- **Checked by reading only:**
  - the ambiguous-slide rule;
  - the composition of several splices with concurrency (S1 below models it without concurrency);
  - §2.3–§2.5.

#### BLOCKER

##### B1. The `detail` bytes of permanent request records are not fixed anywhere (bar 4)

**Location.**

- **Two content choices are left open in S2,** before any question of encoding:
  - **The `--merge` overlaps** go "in `B`'s coordinates or as IDs" (`2-s2.md:625`), an explicit alternative.
  - **`visible_changed` has two readings,** and the text uses both. §2.4's bullet says "a changed visible effect is reported" (`:546`), which suggests "the effect differs from what `B` predicted". Its vector (`:557`) says "the receipt reports no visible change" for a redo whose effect differs from `B`'s, which suggests "the op did not change `C`'s visible text". Under the first reading the flag is true there; under the second it is false.
- **Both specs promise the bytes:**
  - S2 §1.6 (`2-s2.md:201`): "S1 fixes their bytes and their schema version";
  - S1's header (`2-s1.md:11`): "This spec gives their bytes".
- **What S1 §3 actually stores** (`2-s1.md:136`, `:139`):
  - a committed record's `detail` as "the command's typed, self-describing detail";
  - a rejected record's `detail` as "the code's typed detail, in its catalog encoding".
- **The most likely reading of "catalog encoding"** is §1.4's convention for args, "in the catalog's order, by §A.1". That convention still fixes no bytes here:
  - no detail has an ordered field list, a type tag or field encodings;
  - §2.7 gives only prose lists: `BaseConflict`'s cut, per-hunk ranges, run-length-encoded IDs, `missing_ids` and candidate starts; `SigningRefused`'s grants and revocations, and `LeaseExpired`'s `expires_at`; `BaseNotRepresentable`; tree conflicts; committed details.

**Mechanism.**

- **Who decides:** P2 or P5 must choose the content and the field order of a field of primary data.
- **What the plan requires:** it makes primary data permanent ("Data written from here on is real") and requires the store schema to have "a spec, a cross-model review and owner sign-off" (plan, Principles, "Semantics before code").
- **What the readers depend on:** `request.status` and `request.detail` must return the detail "as recorded", and page it "with fixed pages per receipt".

**Counterexample.** Two implementers both follow §A.1 faithfully:

- one writes `--merge` overlaps as base ranges, and `visible_changed = false` for the `U1`/`U2` redo vector;
- the other writes them as run-length-encoded IDs, and `visible_changed = true`.

Both write different permanent bytes. Both tell a client something different about the same request. Neither violates either spec.

**Impact.**

- No write is lost: the code, the ops and the digest are fixed.
- But the joint sign-off would sign "exact layouts for the primary tables" (plan, S1 item) while one primary field has none.
- The `visible_changed` and `--merge` choices also change what a client is told.

**Smallest repair.** Add a detail table to S1 §3 (or S2 §2.7):

- **Each detail type:** a `u16` detail type, then its fields in §A.1 primitives, in a fixed order. The record's `version` byte versions the layout.
- **The open choices:**
  - choose one form for the `--merge` overlaps;
  - define `visible_changed`, per DAG for a multi-DAG undo;
  - fix the page unit of `request.detail`.

**Evidence:** verified, from the cited lines.

**Why bar 4 and not SHOULD_FIX.** The plan does not defer this detail to P2 or P5. And the resolution would fix bytes of permanent primary data without the spec and sign-off the plan requires. If the owner prefers, it can be a sign-off condition instead: the table lands in S1 before P2 writes a record.

#### SHOULD_FIX

##### S1. Multi-splice order: "right to left" admits an order that deletes the user's own insert

**Location.**

- §2.2 (`2-s2.md:472`): "Splices are processed from right to left. Each next pair builds on the heads the previous one produced".
- §6 (`:881`): the splices are "ordered, disjoint and against `B`".
- Neither defines "ordered", nor the order among splices that start at the same position. The study's model check enumerated single replaces only.

**Mechanism.** Each processed splice's positions are read on the heads the previous one produced. A zero-width insert at `p`, if processed before a deletion `[p, q)`, shifts that deletion onto the inserted text.

**Counterexample** (`opus-scratch/splice_model.py`, `splice_model.out`):

- `B = abcd` with splices `[(1,0,"X"), (1,2,"")]` means `aXd`.
- **Sorting by start, descending** (one natural reading of "right to left") gives `acd`: the user's `X` and `b` are deleted, and `c` survives.
- **Reverse list order,** with "ordered" taken as `end_i ≤ start_{i+1}`, matches the meaning in all 259 ordered two-splice requests over bases of up to 4 characters. Sorting by start, descending, fails 55 of them, including two inserts at one point, which come out swapped.

**Impact.**

- A committed edit with a wrong effect.
- The digest's "ordered" rule is unclear to clients and to the wasm encoder.

**Smallest repair.** State all four rules:

- "ordered" means `pos_i + len_i ≤ pos_{i+1}`;
- inserts at the same point keep their list order;
- processing runs in reverse list order;
- a request that breaks the order is refused with a named code.

**Evidence:** verified by the model.

##### S2. Undo and redo of a multi-DAG intent are refused by §2.3's check on `C`, which ignores the request's own tree control op

**Location.** §2.4 (`2-s2.md:549`) refuses "a document in a §2.3 state", and §2.3 judges the document in `C`.

**Counterexample 1.** Intent `K` creates document `d` (a tree `Move New`) and writes its text, as an editor's "new note" or a Phase 4 agent transaction may do. Intent reuse is deliberate and allowed (undo spec §1).

1. `undo.intent(K)` is accepted. It makes `d` unplaced and hides the text.
2. `redo.ops([U_tree, U_doc])` meets `d` unplaced in `C`, gets `TargetUnplaced`, and is refused whole. Yet its own tree `Revert` would place `d` again.

**Counterexample 2.** Intent `K` edits `d`, then moves `d` to `TRASH`. `undo.intent(K)` gets `TargetTrashed`, although its tree `Undo` restores `d`.

**Impact.**

- Undo spec V2's one-control-op-per-DAG request (`1b-undo.md:192–194`) cannot be redone, or undone, as one action.
- The user must split it, and the split is not atomic.

**Smallest repair.** For control ops, judge §2.3 on the tree after the request's own tree control op, or exempt a document that the same request places. Add the two vectors above. This changes a D46 rule, so it goes to the owner.

**Evidence:** inferred, from the cited rules and `1b-undo.md:192`.

##### S3. Tree preconditions: the refusal codes and restore's preconditions are missing

**The refusal codes.** Several failures have no code:

- `create`'s parent is not placed under `ROOT`;
- `move`'s `dst` "went to TRASH" (§2.5's own vector says "refused");
- `rename`'s `n` is not placed (`:569`);
- a node absent from `B`;
- `move(n, dst)` where `n` sits under a trashed ancestor. Its parent is unchanged, so `NodeChanged{parent}` does not fire, yet "a stale move never pulls a node out of TRASH" (`:572`).

**restore** (`:572`) states none of the following:

- its precondition in `C`: already restored, its parent changed;
- `NameExists` at `dst`, since only create, rename and move refuse duplicates (`:575`);
- which name it carries;
- its code when `B` does not show the node in `TRASH`.

**Also lost from the study.** Study 1 says an ordinary move to `TRASH` "uses delete's preconditions" (`2026-12-02-s2-semantics-study.md:239`). S2 is silent, and requires `dst` to be a placed directory.

**Impact.**

- Implementers invent code strings, which rejected records store for good (`2-s1.md:137`).
- A stale restore can re-place a node that someone else already restored elsewhere, or create a duplicate name.
- D49 lists "the stable code strings (S2's code list)" as open.

**Smallest repair.**

- Name a code for each of these cases.
- Give restore field-level preconditions: still in `TRASH` in `C`, else "already achieved" or `NodeChanged`; `NameExists` at `dst`; the name taken from `C`.
- State `move(n, TRASH)`.

**Evidence:** inferred.

##### S4. The limit-raise transaction admits ops with no commit number

**Location.**

- S2 §5.1 numbers "each transaction that admits at least one op".
- S1 §5 (`2-s1.md:179`) names only request and delivery transactions.
- S1 §6's raise transaction (`:219–223`) re-runs every held op and runs the fixpoint. It can admit many ops, and lists no commit number and no `delivery` row.

**Mechanism and impact.** A raise happens at open. Live cursors survive an ordinary restart. A resuming subscriber's cursor stays valid while those admissions never reach it, so its view silently diverges.

**How likely.** Production writes `u32::MAX` limits (S1 §3), so a raise happens only in tests or after a later change to the limits. That keeps this at SHOULD_FIX.

**Smallest repair.** In S1 §6, give the raise transaction a commit number and a `delivery` row, or start a new generation.

**Evidence:** inferred.

##### S5. S1 §7 and §4: the text must match the exactness and cost it claims

**(a) Exactness.**

- **The text:** "A merge takes the maximum per chain" (`2-s1.md:239`). It does not say that each non-extended dependency's own `chain(d) ↦ pos(d)` entry is merged.
- **P1's method:** it defines this as `full(d)` (`2026-12-02-p1-reachability.md:244–249`), and the P1 code does it (`crates/deve-proto-bench/src/p1/index.rs`, `push`).
- **The literal reading** fails 149,431 checks in my model. It would reject valid ops with `GrantNotInPast`.
- **Repair:** copy P1's `full(d)` rule into S1.

**(b) Revocation cost.**

- **The key:** `reach_L_revoke` is keyed `(chain, grant)` (`:166`).
- **The query** is "each chain `c` … for the grant" (`:246`). Under that key it is a scan of the whole table, not `O(d · r)`.
- **Repair:** key it `(grant, chain)`.

**(c) Tie-break.** S1 breaks ties by the smallest `OpId`; P1 used the earliest admitted (`p1-reachability.md:231`). This is harmless for exactness, since P1's exhaustive check covered every chain assignment. It is better for rebuilds, and should be noted as a deviation.

**Evidence:**

- (a) is verified by the model and the cited lines;
- (b) and (c) are verified by reading the cited lines; their impact is inferred.

##### S6. S1 §4 lacks the read-side structures that S2 §2 and §5 assume

- **`heights`** is `OpId → h` (`:168`). That serves admission. History pages need `(dag, h, OpId)` range order; without it, every page is a scan and sort of the whole document.
- **The `(author, intent)` lookup.** `undo.intent` must find every DAG in which `closure(base)` holds ops of `(author, intent)`, and `history.list` filters by intent. No such index exists, so a repository-wide base means a scan of every document.
- **The heads at a read cut** (`stream.open`, §5.3). No table holds them, and S1 §8 does not say how the in-memory heads are published together with the commit number `n`.
  - **Failure:** if the heads come from a replica already updated past `n`, the snapshot already contains commit `n+1`, and the stream applies `n+1` again.
- **Versions at a stale base.** The kernels expose only the current state (`crates/deve-crdt/src/tree/mod.rs:22–40`, and no version query in `text/egwalker.rs`). §2.2, §2.3 and §2.5 need `B`'s character IDs and `B`'s tree for every stale command.

**Impact.** Mostly performance, plus one handover correctness risk. The plan does not defer these structures explicitly.

**Repair:**

- add a `(dag, h, OpId)` index and an intent index;
- state the atomic publication of `(heads, n)`;
- state how a version at `B` is obtained.

The cost goes to NV1 below.

**Evidence:** inferred, plus the cited code.

##### S7. The plan says "every revocation it knows of"; S2 says "admitted"

**Location.**

- Plan, S2 item (`2.md:369`): "the host checks every revocation it knows of".
- S2 §2.6 (`2-s2.md:598`) and §1.3: "Revocations are those admitted in the current state".
- Study 1, S2-f, adopted by D46, also says "admitted".

**Counterexample (Phase 5).**

1. A root-signed `Revocation` of the host's grant arrives by sync, parked on a missing governance parent. Its signature has already been verified.
2. The host keeps signing under the revoked grant until the parent arrives.
3. B5 admits those ops, because the revocation is not in their past.

**Impact.** In Phase 2, parked ops come only from P2's tests. The weakening of the plan's guarantee is unstated.

**Repair.** Either count stored revocations that verified at stage 6 and are not rejected, or record the narrowing explicitly as D46's reading. Note it in the plan.

**Evidence:** verified for the texts; the impact is inferred.

##### S8. `SigningRefused{ClockUnavailable}` is recorded and terminal

**Location.** `2-s2.md:597` and `:656`.

**Mechanism.** It reports an environment failure, not a judgment against the ledger state. That contradicts §1.5's split ("rows 6–9 are judged against the state") and §1.12 choice 3. The study said only "report a clock error" (`s2-semantics-study.md:223`).

**Counterexample.** The clock read fails once. Every resend of that request ID returns `ClockUnavailable` for ever. It is also unclear whether a zero-term candidate should be chosen instead.

**Repair.** Make it unrecorded, like row 5, or row 10, and say that a zero-term grant is preferred when no clock is available.

**Evidence:** inferred.

##### S9. Commands: a single splice of more than about 1 MiB cannot be expressed, and some parts of the catalog are incomplete

**(a) Large inserts.**

- **The rules:** a replace or an insert is one `Insert` (`:470`), and a body over 1 MiB is `BaseNotRepresentable` (`:448`).
- **The consequence:** a `whole` import or paste of more than about 1 MiB is refused under a code that G9 defines for frontier width, while §4.3 advertises 16 MiB requests.
- **Repair:** either split a long insert into chained `Insert`s of one intent, or state the limit and give it its own code.

**(b) Branch aliases.**

- **The gap:** alias writes are host commands (`:887`). S2 does not say whether they need a grant, or which capability.
- **The study:** study 2 required "a currently valid grant for the branch involved" (`s2-study2.md:215`).
- **Also unstated:** whether `main` can be re-pointed or removed. "16 random non-zero bytes" probably means "not all zero".

**(c) `redo.ops` across DAGs.**

- **The ambiguity:** "Each must be in the same DAG" (`:544`) can be read as one DAG per request, which makes redoing a multi-DAG undo impossible, or as one `Revert` per DAG.
- **What the undo spec says:** V1 requires a `Revert`'s targets to be in its own DAG.
- **What also needs saying:** whether a `Revert` of a `Revert` is expressible, since the catalog says "names the `Undo`s".

**Evidence:** inferred.

##### S10. A4: the plan's "one code list" does not exist

**Location.** The plan's gate map (`2.md:573`) has "A4 | S2 (one code list)".

**What S2 has:**

- code tables only in §1.9 and §2.8;
- §3–§7's codes scattered, with no "recorded?" column;
- some codes never named: the assembly errors of §4.3, the budget refusal, an out-of-order splice list, a cursor ahead of the head, the tree cases of S3.

**A collision.** `NotADirectory` is both a path-resolution read error and B5's stage 11 rejection.

**Repair.** One consolidated table: the code, where it arises, whether it is recorded, and whether it is terminal. This also closes D49's open item.

**Evidence:** verified.

#### NEEDS_VERIFICATION

- **NV1. The cost of a stale-base command.** Every stale `doc.edit` or tree command needs `B`'s view, which with the current kernels means a replay restricted to `closure(B)` (S6). Spike 2's concurrent load makes most commands stale. P5 should measure keystroke latency under that load before the spike 2 re-run.
- **NV2. A 16 MiB request occupies the single writer.** It is one write transaction, and nothing bounds it in writer time, unlike deliveries (S1 §5). P6 should measure small-command latency behind a 16 MiB request, not only behind a bulk transfer.

#### NICE_TO_HAVE (grouped)

**Examples and citations.**

- **§4.2's examples lost their escapes** in transcription (`2-s2.md:734`, verified by byte dump):
  - `"🙂"` and `"🙂"` are byte-identical, where the study had `"\uD83D\uDE42"`;
  - `{"doc":1,"doc":2}` no longer exercises "after unescaping", where the study had `"\u0064oc"`.
- **The base64 citation.** Canonical base64 is RFC 4648 §3.5; §4 is the alphabet. Verified at rfc-editor.org.
- **The `null` id.** §4.2's "`null` except where JSON-RPC allows it" sits awkwardly with §4.1's string-only call IDs. JSON-RPC allows a `null` id but says it "SHOULD normally not be Null". Verified at jsonrpc.org.
- **The vectors C1 and C5** are not valid edits under §6's "against `B`". `B = {t0}` is `ab`, so the splice `(3,2,"é")` is out of range. They are encoding vectors only; say so, or P7's shared wire examples will fail.

**Anchors and bases.**

- **`anchor.create`** does not state:
  - the anchor's own-DAG `parents`;
  - whether `B.base` is reduced to `heads_L` before signing, since B5 rejects a non-antichain base;
  - that the next base after it, `{anchor}`, is a governance op with no branch visibility, which §2.1's containment check cannot judge.
- **A `doc.edit` whose base does not contain the document** (for example `{}`) passes, with `--merge`, as an insert concurrent with all existing text. Require the creating move in `closure(base)`.

**Cursors and the delivery cache.**

- **The predecessor fingerprint** has no home in S1 §4. S2 §5.1 lists it; S1's `counters` does not.
- **"A cursor ahead of the head"** after a restore is not among `CursorInvalid`'s reasons.
- **A quiet document subscriber** is invalidated by the eviction of unrelated commits. Consider a cursor-advance marker.
- **"What is needed to rebuild that batch's view changes"** should name its contents, such as each document's heads before the commit.

**Smaller items.**

- **`h`** is a `u32` with no overflow rule. `seq` is checked; `h` should be too.
- **Human path output** percent-encodes every non-ASCII byte, so a CJK name prints entirely as `%E6%B1%89…`. Consider printing printable scalars raw and escaping only controls, bidi controls, `%` and `/`.
- **Order of `delete`'s checks.** "Already under `TRASH`" must come before the parent and name check, or the `id1`/`id2` vector fails. Its vector implies the order, but the table lists the check last.

#### The seams

| Seam | Result |
|---|---|
| S2 §2.7, §1.6 and S1 §3 | **Contents consistent:** ops with `new`/`duplicate` flags, no result Frontier, the rejected code with its failing op. **Layout missing:** the detail has none (B1). |
| S2 §5 and S1 §4, §5, §8 | **Consistent:** the commit number and `delivery` row are written in the request's transaction, the cache survives restarts, and a rebuild starts a new generation. **Gaps:** the raise transaction (S4); the predecessor fingerprint, the heads at a read cut and the history index (S6, NICE). |
| S2 §4.3 and S1's storage and transactions | **No contradiction:** an assembly is never persisted, `finish` enters the single settlement path, and one request takes one transaction. **The writer's time** is not bounded (NV2). |
| S2 §2 and §1.5's outcome table | **Consistent:** every §2.8 code is row 8, recorded and terminal; "already achieved" is row 6 with no ops. **The exception** is `ClockUnavailable` (S8). |
| Either spec and the plan's S1 and S2 items | **Revocations:** "knows of" against "admitted" (S7). **The code list:** the plan's "one code list" (S10). **Revoking a device:** plan P4 says "revokes every grant that names its key", while S2 §6.2 revokes at a governance cut. D48 adopted the cut, so the plan's wording should follow. **The anchor bound:** the plan's wording is corrected by S1 §9, as D45 accepted. **Everything else checked agrees:** Q7's credit window, Q9's rules and vectors, the P5 revocation test, and checkout. |

#### Provenance: adopted rule against spec text

| Rule (study) | Faithful? |
|---|---|
| S2-a replace; S2-d `--merge` | Faithful, and verified by my independent gap model: 0 mismatches, all twelve vectors of `2-s2.md:479–523`, and Codex's 943 of 5,992. The ambiguous slide was checked by reading only. |
| S2-b trashed document | Faithful, with the codes renamed. "A redo within the window" is not restated, and the multi-DAG case is S2 above. |
| S2-c stale undo and redo | Faithful. The catalog narrows redo to naming `Undo`s (S9c). |
| S2-e outcomes, R1 | Faithful in content. The study's "`detail` 应自带可识别的类型" ("detail should carry its own recognizable type") is not made bytes (B1). |
| S2-f `auth_deps`, admitted revocations | Faithful to the study, which departs from the plan's "knows of" (S7). |
| S2-g leases, Q-S2-2 | Faithful. `SigningLeaseExpired` became `SigningRefused{LeaseExpired}`. The clock error became recorded and terminal (S8), which the study did not say. |
| S2-h tree commands | Faithful, except that "an ordinary move to `TRASH` uses delete's preconditions" was dropped (S3). |
| R2 one base Frontier; R3 | Faithful. Verified: the text at `{e1}` is `Xa` (`crates/deve-ledger/tests/ledger_scenarios.rs:200–223`), and the `{e1, tX}` parents follow from the B5 fixtures. |
| S2-i live order; history pages | Faithful. The `(h, OpId)` order is total, causal and the same at every peer by definition, so the evidence holds by argument too. |
| S2-j handover; credit | Faithful. Arithmetic verified: 6,288,002 bytes; three parts if each part's envelope is at most about 1 KB (inferred). |
| S2-k multipart | Faithful. Verified: 64 × 256 KiB = 16 MiB, and the largest frame in base64 is 1,398,192 bytes. |
| S2-l JSON | Faithful in its rules; two examples lost their escapes (NICE). RFC 7493 §2.1 bans noncharacters and §2.3 duplicates; JSON-RPC's `[]` gives a single `-32600` (verified at the primary sources). serde_json 1.0.154 refuses `-0` for an unsigned integer, since `parse_number` turns it into a float. |
| S2-m catalog | Faithful, except that alias writes lost their grant requirement (S9b). `doc.edit`'s argument order matches §1.10; `gen_vectors.py --check` reports "vectors.json matches" (run here). |
| S2-n paths, R1 | Faithful. 1,112,062 is the count of scalars minus NUL and `/`. |
| §7's index (design research, plan S1, P1) | Faithful to P1 by reference, and exact (verified). The text needs `full(d)` and the revocation key fixed (S5). |

#### Not covered

- **Outside my scope:** S2 §1, §3 and §4.1, the rest of S1, and the P1 measurement record, beyond the seams above.
- **Checked by reading only, not by a model:**
  - the ambiguous-slide rule;
  - multi-splice composition under concurrency;
  - §2.3 (trash), §2.4 (undo and redo), §2.5 (tree commands) and §2.6 (signing);
  - §5.5, `view.inclusion`, where I found nothing.
- **Not reproduced:**
  - Codex's history-page check. The order is correct by definition.
  - The P1 trie code's performance claims.
  - Any behaviour of `tungstenite` 0.30.0: only 0.24, 0.27 and 0.28 are in the local registry.
- **Not read:** redb's source beyond confirming where its value-size and savepoint checks are. No finding relies on redb. ADR 0017 was not opened.
- **Partly read:**
  - `1b-b5.md` from line 501 on: only the fixture rows S1 and S2 cite (`rvL`, `t7`, `ng`, `AN1`, `AN6`).
  - `1b-undo.md`: §1–§3.3, §4 and §5.
  - The roadmap: only the A1–A6 lines.
  - ADR 0024: decisions 2, 3, 5 and 6. Decision 4, lines 88–139, was read only in part.
- **Not checked:** any Rust implementation, since none exists for S1 or S2.

#### Scratch files

All in `<scratch>/joint-review/opus-scratch/`:

- `reach_model.py` and `reach_model.out`: the index model, with its mutants;
- `overlap_model.py` and `overlap_model.out`: the single-splice overlap model, with the vectors and a mutant;
- `splice_model.py` and `splice_model.out`: the multi-splice order model.

## 3. Disposition

### How the findings were checked

- **Two fresh Opus verifiers** checked every finding against the cited files: one took section 1, one section 2. Their reports are kept locally, not committed.
  - They are the author's model family. So their grades did not set the scope: **every one of the 14 reviewer blockers is fixed,** and the narrow re-review covers all 14.
- **Claude checked by hand:**
  - ADR 0024 decision 6 (`adr/0024:194–221`) and gate A1 (`2.md:26`), against C1, C5, C9 and C14;
  - B5's fixpoint rule (`1b-b5.md:243–265`), against C3.
- **Claude's experiment for C3:**
  - **The change:** `Ledger::settle` ordered its work list by `OpId` instead of by arrival, as a throwaway patch.
  - **The result:** `cargo test --locked -p deve-ledger` passed, every suite 0 failed. The patch was reverted.
  - **What it shows:** no existing test pins the arrival order. B5 fixes no order beyond the replica limits (`1b-b5.md:265`).
- **The numbering:** C1–C13 are section 1's blockers 1–13. C14–C31 are its other items, in order. B1, S1–S10, NV1–NV2 and N1–N13 are section 2's.

### Counts

| | Blockers |
|---|---|
| The reviewers | 14 (Codex 13, Opus 1) |
| Claude, after verification | 6: C1, C2, C3, C5(b), C9, B1 |

The other eight are real defects at should-fix level. Each is still fixed in r2.

### Fix groups

| Group | Findings | Re-reviewed by |
|---|---|---|
| **J. The journal** (S2 §1.8) | C1, C2, C14, C15, C16, C17 | `codex-reviewer` |
| **O. Create, open, binding** (S1 §1, S2 §1.5) | C6, C7, C20 | `codex-reviewer` |
| **T. S1's derived tables and index** | C3, C4, C13, C18, C24–C29, S4, S5, S6 | `codex-reviewer`; S5(a) and S6 also Opus |
| **A. Branch aliases** | C8, C19, S9(b) | both |
| **K. Settlement** (S2 §1.5, §1.6) | C5, C22 (copy refusal) | `codex-reviewer` |
| **C. One code list** | S10, S3, S8, C21, C22 (codes), N13 | both |
| **R. Record and receipt layout** | B1, C9, C10 | after the study: Opus |
| **D. Decided with Codex first** (D46, D48 or the plan changes, or no option dominates) | S2, S7, S9(a), C11, C12, C30, B1's content choices; the plan's wording on revoking a device | Opus |
| **X. Text** | S1 (multi-splice order), S9(c), C23, C31, N1–N12; the stale `2-s2.md:361`; the stray header row of S1 §11 | the reviewer of the section |

### One row per finding

| Finding | Reviewer | Verified | Claude | Origin | Group |
|---|---|---|---|---|---|
| C1 a rejection can delete the only draft | BLOCKER | confirmed | BLOCKER | Claude | J |
| C2 the journal check leaves the request ID unprotected | BLOCKER | confirmed | BLOCKER | Claude | J |
| C3 pending arrival order lost at reopen | BLOCKER | confirmed, beyond the limits | BLOCKER; fix: wake in `OpId` order, in the reference and the store | Claude, against the plan | T |
| C4 control ops' author and level | BLOCKER | partly: derivable | SHOULD_FIX; a derived table | Claude | T |
| C5 `rejected_seen` | BLOCKER | (a) confirmed, (b) confirmed | (a) SHOULD_FIX, (b) BLOCKER | Claude | K |
| C6 first creation of the store | BLOCKER | partly | SHOULD_FIX | Claude | O |
| C7 repository binding | BLOCKER | (a) partly, (b) confirmed | SHOULD_FIX | Claude | O |
| C8 alias writes | BLOCKER | confirmed | SHOULD_FIX | Claude, D48 | A |
| C9 a receipt over 2 MiB | BLOCKER | confirmed | BLOCKER | Claude, D46 R1 | R |
| C10 a detail over one redb value | BLOCKER | partly: beyond the server target | SHOULD_FIX | D46, Claude | R |
| C11 a wide Frontier cannot be named | BLOCKER | confirmed | SHOULD_FIX | D48 | D |
| C12 revoking a device over 16 MiB | BLOCKER | partly: over 60,349 grants | SHOULD_FIX | D48 | D |
| C13 `u32` counters | BLOCKER | confirmed, unreachable | SHOULD_FIX; widen before schema v1 | Claude, D48 | T |
| C14 journal creation order | SHOULD_FIX | confirmed | SHOULD_FIX | Claude | J |
| C15 cleanup and `abandon` races | SHOULD_FIX | confirmed | SHOULD_FIX | Claude | J |
| C16 re-run after `JournalKeyUnavailable` | SHOULD_FIX | confirmed | SHOULD_FIX | Claude | J |
| C17 the recovery table | SHOULD_FIX | partly | SHOULD_FIX | Claude | J |
| C18 raise, predecessor fingerprint, rebuild | SHOULD_FIX | confirmed | SHOULD_FIX | Claude, D48 | T |
| C19 alias pages | SHOULD_FIX | confirmed | SHOULD_FIX | D48, Claude | A |
| C20 redb locks and restore errors | SHOULD_FIX | partly | SHOULD_FIX | the plan, Claude | O |
| C21 handshake and duplicate call IDs | SHOULD_FIX | confirmed | SHOULD_FIX | Claude | C |
| C22 several authors, command codes, copy refusal | SHOULD_FIX | confirmed | SHOULD_FIX | Claude | C, K |
| C23 layout rule against fields | NICE | confirmed | NICE | Claude | X |
| C24 chain tie-break | SHOULD_FIX | confirmed | SHOULD_FIX | Claude | T |
| C25 the 0.24 s figure | SHOULD_FIX | confirmed, conservative | NICE | Claude | T |
| C26 the entry scan for small `F` | SHOULD_FIX | confirmed | SHOULD_FIX; take the cheaper exact check | Claude, against the plan | T |
| C27 the revocation key | SHOULD_FIX | confirmed | SHOULD_FIX | Claude | T |
| C28 P1's units and oracle | SHOULD_FIX | partly | NICE | Claude | T |
| C29 the probe's extrapolation | SHOULD_FIX | confirmed | SHOULD_FIX | Claude | T |
| C30 history checks on a cold load | NEEDS_VERIFICATION | confirmed gap | NV | Claude | D |
| C31 vector inputs | NICE | confirmed (C1; C5 is valid) | NICE | Claude | X |
| B1 the `detail` bytes | BLOCKER | confirmed | BLOCKER | D46, Claude | R, D |
| S1 multi-splice order | SHOULD_FIX | confirmed | SHOULD_FIX | D46, D48 | X |
| S2 multi-DAG undo and redo against §2.3 | SHOULD_FIX | confirmed | SHOULD_FIX | D46 | D |
| S3 tree codes and restore | SHOULD_FIX | confirmed | SHOULD_FIX | D46 | C |
| S4 the raise has no commit number | SHOULD_FIX | partly | SHOULD_FIX | Claude, D48 | T (with C18) |
| S5 `full(d)`, revocation key, tie-break | SHOULD_FIX | (a) confirmed, (b) and (c) partly | SHOULD_FIX | the plan, Claude | T (with C24, C27) |
| S6 read-side structures | SHOULD_FIX | confirmed; the read cut partly | SHOULD_FIX | D48, D46 | T |
| S7 "knows of" against "admitted" | SHOULD_FIX | confirmed; the first repair is unsafe | SHOULD_FIX | D46 | D |
| S8 `ClockUnavailable` recorded | SHOULD_FIX | confirmed | SHOULD_FIX | Claude | C |
| S9 large inserts, alias grant, `redo.ops` | SHOULD_FIX | (a), (b) confirmed; (c) partly | (a), (b) SHOULD_FIX; (c) NICE | D46, D48 | D, A, X |
| S10 one code list | SHOULD_FIX | confirmed | SHOULD_FIX | the plan | C |
| NV1 stale-base command cost | NV | premise confirmed | NV; a P5 measurement | D46 | X |
| NV2 a 16 MiB request holds the writer | NV | confirmed | NV; a P6 measurement | D48 | X |
| N1 §4.2's lost escapes | NICE | confirmed | NICE | D48 | X |
| N2 base64 citation | NICE | confirmed | NICE | D48 | X |
| N3 the `null` id | NICE | confirmed | NICE | D48 | X |
| N4 C1 is not a valid edit | NICE | partly (C1 only) | NICE | Claude | X |
| N5 `anchor.create` and the next base | NICE | partly | SHOULD_FIX for the next base | D48, D46 | X |
| N6 an edit whose base lacks the document | NICE | confirmed | NICE | D46 | X |
| N7 the predecessor fingerprint | NICE | confirmed | with C18 | D48 | T |
| N8 a cursor ahead of the head | NICE | confirmed | NICE | D48 | X |
| N9 a quiet subscriber | NICE | confirmed | optional | D48 | — |
| N10 what a batch's view change needs | NICE | confirmed | NICE | D48 | X |
| N11 `h` overflow | NICE | confirmed | with C13 | D48 | T |
| N12 human path output | NICE | confirmed | optional; would change D48 | D48 | — |
| N13 the order of `delete`'s checks | NICE | confirmed | NICE | D46 | C |

### The next steps

1. **Groups J, O, T, A, K, C and X** are fixed in S1 and S2 r2.
2. **Group D, and R's content choices,** go to a short study with Codex. Claude's positions are written first. The owner then sees the joint record, as with D46 and D48.
3. **C3 also needs a code change:** `Ledger::settle` wakes in `OpId` order. It lands as its own item, with a differential test that wakes two ops competing for room on one dependency, and a cross-model review.
4. **One narrow re-review of r2** covers all 14 reviewer blockers and every fix. `codex-reviewer` takes Claude-origin fixes; Opus takes study-origin fixes, and fixes settled in the new study.
5. **Then sign-off.** The stop rule applies (`review-convergence-stop-rule`).

## 4. Narrow re-review of r2 (`7da7a8022`)

- **Codex** (`gpt-6.2-astra`, max, read-only; exit 0, 2,031 s) on C1–C31 and the fix text of groups J, O, T, A, K, C and X: **BLOCK,** 12 new blockers; C1–C31: 15 resolved, 15 partly, 1 not.
- **Opus,** fresh, on the first round's B1, S1–S10, NV and N items, D50's seven rules as written, and the other D46- and D48-origin fixes: **PASS / no blocker,** with SF1 (the rest of B1) and SF2 (the revocations' `parents`). Its models are in `2026-12-03-s1-s2-joint-review/rereview/`.

### 4.1 Codex (verbatim)

**BLOCK — S1、S2 r2 仍不宜联合签核。** 最直接的反例是，一次未结算的编辑可以在重跑后插入两次，一笔本应 `waiting` 的请求可以被永久拒绝，旧基线回放可以把提案分支的字符带进 `MAIN`。此外，合法的 JSON-RPC 调用可以使强制回执超过传输上限。

C1–C31 的逐项结果为 **15 项 RESOLVED，15 项 PARTLY，1 项 NOT**。审查前后均核实分支为 `main`，HEAD 为 `7da7a802214c8d7bb6feb7f2b348515638b4d93e`，含未跟踪文件的工作树检查均为空。指定四文件的 `git diff --check` 通过。全程只读，未调用其他 AI。

##### 阻断项

以下反例是对规格允许的执行顺序、数据布局和字节上限的推导。实际运行过的复算列在文末。

1. **BLOCKER — J/O，接管已发布文件时缺少目录持久化。** 创建者在 `link` 成功、目录 `fsync` 前被杀，后继 CLI 可以看到 `.req` 并直接发送。若 host 已提交，客户端随后断电，唯一的请求名仍可能消失。`.rej` 有更直接的丢稿路径：后继 CLI 看见已存在的 `.rej`，原样保留，删除 `.req` 并同步 `journal/`，却未同步 `rejected/`。S1 的 `init` 重跑会同步已有库的目录，普通 `open` 却可在相同窗口开始服务。最小修复是在接管可见文件后、发送或删除原件前，同步对应父目录；普通开库也应经过发布锁和目录同步。测试须覆盖发布者退出后由第二个进程接管。文件本身的 `fsync` 不保证目录项持久。[S2 发布与接管](~/gitclone/Deve-Notebook/docs/work/2-s2.md:303) · [S1 建库与普通打开](~/gitclone/Deve-Notebook/docs/work/2-s1.md:22) · [Linux `fsync(2)`](https://man7.org/linux/man-pages/man2/fsync.2.html)

2. **BLOCKER — J，已有 `.rej` 可能对应另一次判决。** 原请求以 `BaseConflict` 被拒，CLI 写完 `.rej` 后、删除 `.req` 前退出。host 恢复到较早备份，同一请求在另一当前 Frontier 上再次被拒。S2 明确允许这两份回执的指纹和 detail 不同，CLI 却仅凭 `(creating_key, request_id)` 保留旧文件，再删除原条目。这样留存的错误和冲突位置与本次回执不符。最小修复是核对完整四元组、材料和回执指纹；只复用完全匹配的记录，判决变化时持久保存新判决后再出队。[S2 回执指纹](~/gitclone/Deve-Notebook/docs/work/2-s2.md:221) · [S2 拒绝记录](~/gitclone/Deve-Notebook/docs/work/2-s2.md:317) · [ADR 0024 决策 6](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:218)

3. **BLOCKER — J，`abandon` 可绕过拒绝材料保存，也可放弃后才发生首次发送。** 对只有 stdin 副本的条目，若 `status` 返回 `rejected`，第 348 行要求显示状态后直接删除，绕过第 316 行的 `.rej` 持久化。另一个交错是重发者先 `open`，放弃者随后锁定并 `unlink`，重发者最后对仍打开的旧 inode 取得锁并发送。此时放弃发生时请求还没到 host。最小修复是让匹配的终局统一走既有出队流程，并在稳定 journal 锁下完成“打开、非阻塞加条目锁、核对目录项身份”。ADR 明许显式放弃 `waiting`；扩展到 `unknown`、无法绑定等状态仍是 Q-S2-3 的待决建议。[S2 并发与放弃](~/gitclone/Deve-Notebook/docs/work/2-s2.md:323) · [Q-S2-3](~/gitclone/Deve-Notebook/docs/work/2-s2.md:477) · [计划出队条件](~/gitclone/Deve-Notebook/docs/work/2.md:322) · [Linux `flock(2)`](https://man7.org/linux/man-pages/man2/flock.2.html)

4. **BLOCKER — J，旧请求能发出但尚未结算时，重跑仍可重复写入。** 一个 `doc.edit --merge` 插入 `X`，因 `ClockUnavailable` 留在 journal。用户重跑，CLI 成功重发旧条目，又收到同一非终局答复。第 337 行允许新命令继续，第 341 行的确认只覆盖“不能发送”的条目。时钟恢复后，两个不同 ID、不同 intent 的请求均可提交，得到 `XX`。最小修复是让重跑能明确指回旧动作；对相同方法和目标、仍未结算的旧动作统一要求显式选择新建，同时允许补交缺失依赖等无关写继续。[S2 恢复规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:332) · [可重试的时钟错误](~/gitclone/Deve-Notebook/docs/work/2-s2.md:717)

5. **BLOCKER — K，`rejected_seen` 不能判断“仅在拒绝条目中见过”。** 同一创建 key 先提交 `[P, 坏签名帧]`，其中 `P` 缺 `X`，整笔拒绝并记录 `P`。再单独提交 `[P]`，它得到 `waiting`，回滚后只留下摘要。此时提交依赖 `P` 的 `Q`，第 181 行会永久记录 `DependsOnRejectedRequest`。但 `P` 也出现在独立的 `waiting` 条目，交付 `X` 后重发 `[P]` 即可接纳。r1 的 held 优先级和独立 parked 两例已修好，这个反例仍违反 ADR 决策 6 的“only”。最小修复是保留足以辨别非拒绝条目成员的证据；若希望采用“曾被拒绝且没有独立账本副本”的语义，需要所有者明确修改该判据。[S2 判决](~/gitclone/Deve-Notebook/docs/work/2-s2.md:175) · [claim 与 `rejected_seen`](~/gitclone/Deve-Notebook/docs/work/2-s2.md:247) · [ADR 判据](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:200)

6. **BLOCKER — K，最终 `OpId` 状态无法生成逐次 `new/duplicate`。** 在空库提交 `[g1,g1]`，B5 的两次交付分别返回 `New`、`Duplicate`。S2 第 178 行要求在最后一帧后按 `OpId` 读取其余状态，两次查到的都是同一条 admitted 记录；若 `g1` 原已存在，正确答案又是两个 `duplicate`。回执和永久记录却要求每次出现都保留正确标志。最小修复是 trial 逐帧保留 B5 的交付标志，仅以最终 fixpoint 决定整笔能否提交。用空库和已有 `g1` 的库分别验收同一输入。[S2 trial](~/gitclone/Deve-Notebook/docs/work/2-s2.md:175) · [S1 逐次记录](~/gitclone/Deve-Notebook/docs/work/2-s1.md:169) · [实际 B5 交付返回值](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:420)

7. **BLOCKER — C/R，未限长的 call ID 使规定的分页回执无法发送。** 我复算了 S2 的 45,000 个 `g1` 样例，规范请求为 **15,660,039 字节**，回执有 44 页。用 2,050,000 个 ASCII 字节作 `request.status` 的字符串 ID，完整入站消息为 **2,050,186 字节**，低于 2 MiB。出站仅回显 ID 加强制内联的 1,024 个十六进制 `OpId` 就有 **2,115,536 字节**，已经超过 2,097,152，还没计标志和 JSON 结构。换短 ID 能另行取回回执，但本次合法调用没有合规响应。最小修复是在执行前限制 call ID 的编码字节数，并规定超限的连接级行为，再按完整响应重算上界。[S2 内联页](~/gitclone/Deve-Notebook/docs/work/2-s2.md:207) · [S2 call ID 与双向上限](~/gitclone/Deve-Notebook/docs/work/2-s2.md:821) · [JSON-RPC 2.0 响应 ID 规则](https://www.jsonrpc.org/specification#response_object)

8. **BLOCKER — T，旧基线回放可以把提案字符带进 `MAIN`。** B5 的 `k1` 在提案分支向 `ab` 开头插入 `z`。取一个合法 `MAIN` 文本 op `m`，令 `parents={t0}`、`auth_deps={k1}`，在末尾插入 `M`。B5 的父项可见性约束只检查 `parents`。在基线 `{m}`，`MAIN` 视图为 `abM`；按 S1 第 375 行把同文档 `closure(B)` 的 op 全部喂给只暴露当前态的副本，得到 `zabM`。基线过期后，删除 `[0,1)` 会选错字符 ID 或报出虚假冲突。最小修复是按 `seq` 回放 `view(closure(base), branch)` 内属于目标 DAG 的 op，或从明确的可见 heads 物化；把跨分支 `auth_deps` 加入旧基线用例。[S1 旧基线回放](~/gitclone/Deve-Notebook/docs/work/2-s1.md:375) · [S2 的 `B` 定义](~/gitclone/Deve-Notebook/docs/work/2-s2.md:518) · [B5 可见性](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:314) · [`k1` fixture](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:470)

9. **BLOCKER — A，改指别名可以绕过删除旧绑定所需的授权。** 设 `n→A`，会话仅获分支 `B` 的 grant。按 r2，该会话不能 `remove(n,A)`，却能 `put(n, expected=A, to=B)`，随后 `remove(n,B)`。这既能改变无权管理的绑定，也能将它删除。D48 接纳的研究要求对涉及分支持有有效 grant。最小修复是创建检查新分支，删除检查实际旧分支，改指在同一 CAS 事务内检查新旧双方。现有 grant 足以表达该规则。[S2 别名授权](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1083) · [D48 采用的别名规则](~/gitclone/Deve-Notebook/docs/research/2026-12-03-s2-study2.md:215)

10. **BLOCKER — C，合法输入能产生无法按 S1 编码的树错误。** B5 的 `c0` 是 `ROOT` 下正常放置的文档。请求在 `c0` 下创建子节点时，S2 指定 `NodeNotPlaced{parent}`。S1 要求这个 detail 指出路径上位于 `TRASH` 或没有 position 的节点；本例整条路径都正常，不存在可填写的节点。`move` 和 `restore` 的目的地也可触发。最小修复是区分“已放置但不是目录”和“路径断开”，给前者分配能只携带目标 ID 的稳定错误及 detail，并同步 §8。[S2 树命令](~/gitclone/Deve-Notebook/docs/work/2-s2.md:686) · [S1 detail 必填内容](~/gitclone/Deve-Notebook/docs/work/2-s1.md:193) · [`c0` fixture](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:463)

11. **BLOCKER — T，强制写入的单条 `delivery` 可超过 redb 的值上限。** 一次补交共同依赖，可以在同一 fixpoint 唤醒此前独立投递的任意多个仓库 DAG grant；每份入站请求的上限约束不了已存 pending 的总数。仅 100,663,297 个新接纳的 `OpId` 就需 **3,221,225,504 字节**，超过 redb 5.0.0 的 **3,221,225,472** 字节上限。S1 要求同一事务写入一条完整 `delivery`，重试仍会失败。客户端超预算后 reset 发生得太晚。最小修复是允许超预算的事务持久记录新的提交号、前缀指纹和缓存淘汰边界，使旧游标走 reset 与快照；可用很小的注入预算验收。[S1 单行布局](~/gitclone/Deve-Notebook/docs/work/2-s1.md:246) · [S2 提交边界](~/gitclone/Deve-Notebook/docs/work/2-s2.md:907) · [redb 5.0.0 `ValueTooLarge`](https://docs.rs/redb/5.0.0/redb/enum.Error.html#variant.ValueTooLarge)

12. **BLOCKER — C/X，无可用时钟时，允许接纳的写没有合法 `received` 值。** 注入不可读或早于 Unix epoch 的时钟，提交现成的签名条目 `g1`，或使用零期限 grant 执行命令。S2 允许这种接纳，`ClockUnavailable` 只适用于因无时钟而排除的有期限候选；S1 的 op 和请求记录却都强制写入来自 host 时钟的 `u64` Unix 毫秒。最小修复是在 schema v1 为“接收时间不可得”给出显式编码，并分别测试签名条目、零期限命令和有期限命令。[S1 op 时间](~/gitclone/Deve-Notebook/docs/work/2-s1.md:133) · [S1 请求时间](~/gitclone/Deve-Notebook/docs/work/2-s1.md:163) · [S2 无时钟规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:714)

##### 其余规格问题

| 级别 | 位置与反例 | 影响与最小修复 |
|---|---|---|
| SHOULD_FIX | J。两个原已孤立的别名 CAS 按 `seq` 为 1、2。恢复进程甲锁住 1 后暂停，乙跳过 1，先发送 2。[S2 并发恢复](~/gitclone/Deve-Notebook/docs/work/2-s2.md:322) | 2 可能永久得到 `AliasChanged`，尽管按创建顺序两笔原可成功。串行协调同一实例的孤儿恢复扫描，遇到已答 `waiting` 的条目仍可继续。 |
| SHOULD_FIX | J。第 357 行把“commit 后崩溃”都写为重发得到原回执。若提交的是 claim，期间依赖到达，重发会重新判决。计划也把缺少最后事务的恢复一概写为 `unknown`。[S2 崩溃表](~/gitclone/Deve-Notebook/docs/work/2-s2.md:351) · [计划恢复测试](~/gitclone/Deve-Notebook/docs/work/2.md:500) | 两处会导出错误测试。按备份实有的 `absent / waiting / terminal` 分列，把“原回执”限定为终局提交。 |
| SHOULD_FIX | O。S1 已规定任一 restore 错误都停机，计划仍声称所有失败都会 poison。redb 可在修改前返回 `InvalidSavepoint`。此外，遇到不支持锁的文件系统时，可写 open 本身就可能执行修复。[S1 开库](~/gitclone/Deve-Notebook/docs/work/2-s1.md:29) · [计划 savepoint](~/gitclone/Deve-Notebook/docs/work/2.md:248) · [redb 恢复源码](https://raw.githubusercontent.com/cberner/redb/v5.0.0/src/transactions.rs) · [redb 锁实现](https://raw.githubusercontent.com/cberner/redb/v5.0.0/src/tree_store/page_store/page_manager.rs) | 将计划改为“丢弃事务并停机”，并明确在可能改库的 open 之前验证锁支持，或由底层在锁不可用时直接拒绝打开。 |
| SHOULD_FIX | C。D49 把 P4 的稳定码字符串交给 S2。实际代码能返回 `CiphertextTooLarge`，§8 的 CLI-only 清单却没有对应项。[D49](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:70) · [P4 失败类别](~/gitclone/Deve-Notebook/docs/work/2-p4.md:164) · [实际读取路径](~/gitclone/Deve-Notebook/apps/deve/src/root_file.rs:446) · [S2 清单](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1178) | 两个 CLI 都可处理同一错误却给出不同 `--json` 码。补齐 P4 已有类别到稳定码及 L 类别的映射。 |
| SHOULD_FIX | X。§1.6 仍称 `heads(B ∪ ops)` 总能作下一基线；对 `anchor.create`，它会给出不可用的 `{anchor}`，§2.7 已正确规定应保留原基线。[S2 §1.6](~/gitclone/Deve-Notebook/docs/work/2-s2.md:241) · [S2 §2.7](~/gitclone/Deve-Notebook/docs/work/2-s2.md:751) | 按 §1.6 实现的客户端会在下一次编辑收到 `UnknownBase`。让 §1.6 引用 §2.7 的治理命令例外。 |
| NICE_TO_HAVE | A。两页之间别名表从 A 改为 B 再改回 A，内容指纹相同，因而不能兑现“任何修改均使游标失效”。[S1 别名页](~/gitclone/Deve-Notebook/docs/work/2-s1.md:373) · [S2 别名指纹](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1089) | 两页仍属同一可见映射，C19 的一致性问题已解决。将承诺收窄为“续页时表内容不同则失效”即可。 |

##### C1–C31 逐项结论

表中行号均指指定提交的 [S1](~/gitclone/Deve-Notebook/docs/work/2-s1.md)、[S2](~/gitclone/Deve-Notebook/docs/work/2-s2.md) 和 [P1 记录](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p1-reachability.md)。`RESOLVED` 指 r1 所列问题在规格层得到解决。C22、C23 原问题已解决，同一修订引出的新反例已单列。

| finding | 判定 | r2 位置与依据 |
|---|---|---|
| C1 | PARTLY | S2 314–327。常规拒绝路径先存材料；接管未同步的 `.rej`、复用不同判决和 `abandon` 仍有缺口。 |
| C2 | RESOLVED | S2 282–298、325–329。校验覆盖整条记录，另核文件名、外层身份、仓库和规范请求摘要。 |
| C3 | PARTLY | S1 307–315、492。按 `OpId` 唤醒是可恢复且符合 B5 的替代方案。**SHOULD_FIX**，两个 pending 争最后一个名额时，当前参考实现仍按到达索引取首项；须完成已列出的改动与差分测试。[实际 `Ledger::settle`](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:477) |
| C4 | RESOLVED | S1 142、236、494。`control_levels` 提供旧控制 op 的作者和级别，并指定重开与重建后的嵌套 `Revert` 用例。 |
| C5 | PARTLY | S2 175–185、247–254。held 的优先级和独立 parked 记录已修；独立 `waiting` 条目的成员不可辨。 |
| C6 | PARTLY | S1 22–31、489。临时库先提交 `meta`，解决原来的无版本正式库；普通 open 接管发布名时仍有持久化窗口。 |
| C7 | RESOLVED | S1 39–42；S2 157、170、873。每次打开有独立 pin，两种写传输都在查询回执前核对外层仓库。 |
| C8 | PARTLY | S1 72–76；S2 1083–1087。别名与回执同事务，零 op、零事件明确；改指未授权旧分支仍可成功。 |
| C9 | PARTLY | S2 207–229、821–829。ops、detail 和 missing 已可分页；未限长的 call ID 仍能使一页超限。 |
| C10 | RESOLVED | S1 148–173、501。永久回执的长 detail 分为 64 KiB 值，同事务写入。P2 的峰值内存验证已有独立验收项。 |
| C11 | RESOLVED | S2 995–1018；计划 Q13。host 可签发 Frontier 引用，客户端注册有明确的 524,287-head 产品上限，恢复可用指纹。 |
| C12 | RESOLVED | S2 1066–1079；计划 416。默认原子执行，实帧超限则发送前拒绝，明确选择 `--batch` 才允许部分完成。 |
| C13 | RESOLVED | S1 112–118、132、237–243。相关计数拓宽为 `u64`，溢出有停止规则，不会绕回已有键。 |
| C14 | PARTLY | S2 298、322–334。发布序号可恢复；并发恢复者仍能颠倒两个原孤儿请求的发送顺序。 |
| C15 | PARTLY | S2 299–310、348–350、477–480。清理活跃临时文件的问题已修；放弃后的旧 inode、匹配拒绝的处理及可放弃状态仍有问题。 |
| C16 | PARTLY | S2 337–344。不能绑定旧 key 时已有新动作确认；旧条目能发出但获可重试答复时可重复执行。 |
| C17 | PARTLY | S1 411–420；S2 357、448–449。主体恢复规则已区分三态，局部崩溃表及计划验收仍以偏概全。 |
| C18 | PARTLY | S1 216–223、241–246、311–316。提高限额有提交号，前驱指纹有存处，重建原子；单笔超预算的 delivery 仍无可落盘表示。 |
| C19 | RESOLVED | S1 372–373；S2 1089。内容指纹能防止把两个不同映射的页面拼在一起；恢复后旧 Frontier 的失效也已命名。 |
| C20 | PARTLY | S1 30–31、281–284。拒绝无锁文件系统、restore 出错即停已经写入；还需修正可写 open 的检查顺序和计划 252 的 poison 断言。 |
| C21 | RESOLVED | S2 800–823。子协议协商与 `hello` 分开，版本不合在写前关闭，重复在途 ID 关闭连接，notification 不回响应。[RFC 6455 §4.2.2](https://www.rfc-editor.org/rfc/rfc6455.html#section-4.2.2) · [JSON-RPC 2.0](https://www.jsonrpc.org/specification) |
| C22 | RESOLVED | S2 68–69、177、372、428、437。多作者、命令侧 B5 原码、同体坏签名的逐帧拒绝均已覆盖。有效重复帧的逐次标志是上述新缺陷。 |
| C23 | RESOLVED | S1 87、163；S2 247。变长键例外、claim 的本机时间及更新时间已对齐。缺失时钟的编码是另一个问题。 |
| C24 | RESOLVED | S1 338–341、498。同 DAG 候选平局选最早接纳，即最小 `seq`，与 P1 实现相符。[P1 选链代码](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/index.rs:149) |
| C25 | PARTLY | S1 400–403；P1 142、156。**SHOULD_FIX**。首个大锚点有 50,105,054 次 probe、100,170,072 次逐对 lookup、29,785 个扫描条目；0.252 秒计了三段，扫描未增加节点访问计数。调用数的三分之二不能推出节点读取的三分之二，缓存命中也不产生磁盘 I/O。删去这两个数量断言，三段分开计量。[P1 计时](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/mod.rs:427) · [扫描实现](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/trie.rs:376) |
| C26 | RESOLVED | S1 345–351、398–399。根据存储的表大小选择两个精确检查中较便宜者，小 Frontier 不再必须随历史做完整扫描。 |
| C27 | RESOLVED | S1 240、344、496。键改为 `(grant,chain)`，按 grant 范围枚举相关链，多次撤销同一 grant 的同一链只占一行。 |
| C28 | PARTLY | P1 55、268–270、340；S1 238、352–355。大输入 oracle 已正确改为栈遍历、核对 S 的 L/R 两索引。**SHOULD_FIX**，按 S1 实列，一条 branch 的键和字段至少 `8+8+1+16+8=41` 字节，36 是沿用 P1 模型的单位，另有 `OpId` 键等成本。P2 应分别报 D44 原指标、完整逻辑行字节和 redb 实存页，不能用约 185 代替后两项。 |
| C29 | PARTLY | S1 61–64、271、442–448。缓存配置、fresh 样本和 keystroke p95 的口径已修。**SHOULD_FIX**，`1/p50` 仍被称为吞吐上限；串行 100 次提交若 49 次 1 ms、51 次 4 ms，p50 为 4 ms，实得约 395 次/秒，超过所谓 250。保留为倒数估算，删除“低于上限”的推论。[原探针](~/gitclone/Deve-Notebook/docs/research/2026-12-02-s1-redb-probe/README.md:23) |
| C30 | NOT | **NEEDS_VERIFICATION**。S1 384–391、500 已给出正确验收方法，但当前 B6 冷加载还走 `apply`，没有可信回放在三种历史长度上做到零重校验、且保留相同字符身份与 undo 状态的实证。完成已列 P2 对照即可；此项本身不阻断规格。[B6 冷加载](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/store.rs:473) |
| C31 | RESOLVED | S2 387–402。E4 的变异字节和 Q 的填充均可唯一复算；C1–C4 标为编码向量，C5 保留为 whole 输入。 |

##### 独立核验及未覆盖范围

我独立重编码了 E1–E4、C1–C5。九个长度和 SHA-256 全部吻合，99 字节会话消息的 Ed25519 签名也吻合。已提交的 P1 JSON 中，**24/24** 组通过 D44 原定平均指标，最大值为 **123.126 逻辑字节/op** 和 **0.508 个新增交叉链叶/op**。五节点内存枚举的 **32,768** 个图与 Frontier 组合中，两种 antichain 检查和直接祖先判定一致；**21,952** 个合法分支组合中，当前 heads 公式与显式可见 heads 一致。这个结果支持当前 heads 公式，旧基线回放仍有上列反例。[S2 向量](~/gitclone/Deve-Notebook/docs/work/2-s2.md:387) · [P1 原始结果](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p1-reachability.json) · [S1 heads 公式](~/gitclone/Deve-Notebook/docs/work/2-s1.md:248)

**未覆盖**：未重审 D50 七条规则本身，也未扩大到 D46、D48 所出章节的其余内容。计划的三处措辞变更只核对了与已采纳决定及本次范围的衔接。未运行 Cargo 构建、全量 P1 枚举、真实双进程崩溃或断电试验、3 GiB 写入、P2/P5/P6/P7 实现验收，亦未测量吞吐、RSS 或冷回放性能。
### 4.2 Opus (verbatim)

#### Opus narrow re-review: S1 and S2 r2, the study-origin parts

- **Reviewer:** a fresh Opus, independent and adversarial, read-only. No other AI agent or AI CLI was run.
- **Artifact:** `main` at `7da7a802214c8d7bb6feb7f2b348515638b4d93e`. Both before and after the review, `git rev-parse HEAD` gave that SHA and `git status --porcelain` was empty. The change under review is `git diff 73552aa08 7da7a8022 -- docs/work/2-s1.md docs/work/2-s2.md docs/work/2.md` (660 insertions, 200 deletions).
- **Evidence classes:**
  - **verified:** a `file:line`, a primary source, or a script in `rereview-opus-scratch/` with its output;
  - **inferred:** a reading of the specs;
  - **unverified:** neither.
- **Scratch** (`<scratch>/joint-review/rereview-opus-scratch/`). Every script prints every line cited here.
  - `arith.py` / `arith.out`: D50's byte arithmetic, recomputed from B5 §A.3 and §A.6 and the B5 fixtures.
  - `chunk_model.py` / `chunk_model.out`: an independent Fugue-style list CRDT with versions, for the chunked inserts, with two mutants.
  - `multi_splice.py` / `multi_splice.out`: the multi-splice order rule, on the same model.
  - `detail_enc.py` / `detail_enc.out`: an encoder for S1 §3's record, pages and detail tags, written from S1 §3 alone.

##### Verdict

**PASS / no blocker.**

- **The first round's blocker, B1, is partly resolved.**
  - D50 fixed the two content choices and the page unit, and S1 §3 now gives a complete byte layout.
  - What remains is narrower, and is a should-fix by the bar: a few field semantics are still open, and S1 itself says the layout is "not frozen yet" (SF1).
- **The seven D50 rules are written faithfully,** and I found each one correct within what I checked. Two deviations from the study are improvements: the inline first pages, and checking a ref's containment when it is used rather than when it is registered.
- **My models agree with the rules:**
  - chunked inserts: 29,776 comparisons with 0 mismatches, and the spec's mutant reproduces `LXRY`;
  - the multi-splice order: 745 ordered requests with 0 mismatches;
  - every byte figure in D50 recomputes.
- **What is left:** two should-fix findings (SF1 and SF2) and a group of nice-to-haves.

##### 1. First-round findings (section 2 of the review record)

| Finding | Status | r2 location and evidence |
|---|---|---|
| **B1** detail bytes | **PARTLY** | S1 §3: `RequestRecord`, `request_chunks`, the tag table and `Hunk`. S2 §1.5, §1.6, §2.4 and §2.7. **Fixed:** the `--merge` overlaps are in `B`'s coordinates, `visible_changed` is per DAG, and the page unit is set. The record decodes uniquely (`detail_enc.out`, four records round-trip). **Still open:** see SF1. |
| **S1** multi-splice order | RESOLVED | S2 §2.2, "Several splices"; §4.2, "Lists"; the `doc.edit` row of §6; `SplicesOutOfOrder` in §8. **Verified** (`multi_splice.out`): `aXd`, and `acd` under sort-by-start; `aXYb`; `[(1,2,""),(1,0,X)]` out of order; 745 ordered two-splice requests, 0 mismatches. |
| **S2** multi-DAG undo and redo against §2.3 | RESOLVED | S2 §2.3, "Control ops in a request"; §2.4; §2.9 (four round trips and one refusal). |
| **S3** tree codes, restore | RESOLVED | S2 §2.5: `NodeNotInBase`, `NodeNotPlaced{node\|parent\|dst}`, `NotTrashedInBase`, restore's three ordered preconditions, `move(n, TRASH)` sharing delete's checks, and a refused move from under a trashed ancestor. A residue is in N-c. |
| **S4** the limit raise has no commit number | RESOLVED | S1 §5 ("Every transaction that admits an op…"), §6 step 5 and §12. S2 §5.1. |
| **S5(a)** `full(d)` | RESOLVED | S1 §7, "Building an op's trie". |
| **S5(b)** revocation key | RESOLVED | S1 §4 `reach_L_revoke (grant, chain)`, and §7's revocation query. |
| **S5(c)** tie-break | RESOLVED | S1 §7: P1's earliest admitted. Within one DAG that is the smallest `seq`. |
| **S6** read-side structures | RESOLVED | S1 §4 `history_order`, `intents` and `heads`; S1 §8 on the heads at a read cut and on `B`'s view. I checked the `heads` branch rule against B5 §B.3 (`1b-b5.md:314–319`, rule 2): a `b` op's parents are on `b` or `MAIN`, so the rows of `b`, plus the `MAIN` rows that no `b` row has in its `replay_past`, are exactly the maximal elements of `view(·, b)`. |
| **S7** "knows of" against "admitted" | RESOLVED | S2 §2.6; the plan's S2 item (`2.md:369–370`). |
| **S8** `ClockUnavailable` recorded | RESOLVED | S2 §1.5 row 8a, §2.6 and §8. A zero-term grant needs no clock. |
| **S9(a)** inserts over 1 MiB | RESOLVED | S2 §2.1 and §2.2, "Inserts too long for one body" (D50). |
| **S9(b)** alias grant | RESOLVED | S2 §6.3, with `AliasReserved` and "not all zero". A residue is in N-i. |
| **S9(c)** `redo.ops` across DAGs | RESOLVED | S2 §2.4: one `Revert` per DAG, and a `Revert` of a `Revert` only as a signed entry. Also the undo and redo row of §6. |
| **S10** one code list | **PARTLY** | S2 §8 exists, and `PathNotADirectory` removes the collision. Still missing: N-c, and SF1(a), the code string. |
| **NV1** stale-base cost | RESOLVED, as a P5 obligation | S1 §8 and S2 §2.9. |
| **NV2** a 16 MiB request holds the writer | RESOLVED, as a P6 obligation | S2 §4.3, "Tests". |
| **N1** lost escapes | RESOLVED | **Verified by byte dump:** `2-s2.md:853` has `doc`. `:859` has `F0 9F 99 82` against `🙂`, and `C3 A9` against `65 CC 81`. |
| **N2** base64 citation | RESOLVED | §4.2 "Blobs": RFC 4648 §4's alphabet, canonical by §3.5. |
| **N3** the `null` id | RESOLVED | §4.2 "Objects". |
| **N4** C1 is not a valid edit | RESOLVED | §1.10: C1–C4 are encoding vectors only. |
| **N5** `anchor.create` | PARTLY, as the disposition kept it | **The next base is resolved** (§2.7, governance-only commands). The anchor's own-DAG `parents` and any reduction of `B.base` are still unstated; the disposition graded them NICE. |
| **N6** an edit whose base lacks the document | RESOLVED | §2.1 (`NodeNotInBase`). |
| **N7** the predecessor fingerprint | RESOLVED | S1 §4 `counters`. |
| **N8** a cursor ahead of the head | RESOLVED | S2 §5.1 and §5.4, `CursorInvalid{AheadOfHead}` in §8. |
| **N9** a quiet subscriber | NOT | Optional by the disposition. |
| **N10** what a batch's view change needs | RESOLVED | S1 §4 `delivery`, S2 §5.1. A wording residue is in N-d. |
| **N11** `h` overflow | RESOLVED | S1 §3: every counter is a `u64`, and an overflow is `CounterOverflow`. |
| **N12** human path output | NOT | Optional by the disposition; it would change D48. |
| **N13** the order of `delete`'s checks | RESOLVED | §2.5: the `TRASH` check comes first. |

##### 2. D50's seven rules as written

| Rule | Faithful to study 3? | Correct? |
|---|---|---|
| **1. Multi-DAG control ops** (S2 §2.3, §2.4, §2.9) | **Yes:** `live(T₀) ‖ live(T₁)`, the real kernel, `C`'s reason, and the targets, coverage and parents from `B`. | **Yes, by reading.** Each of the four directions passes on exactly one side, and the unrelated trashed ancestor is dead on both. `T₁` needs only the request's own tree op applied to a clone of the resident tree replica, which the trial clones anyway. **Not modelled.** A residue on which document a refusal names is in SF1(e). |
| **2. Admitted revocations** (S2 §2.6; the plan's S2 item) | **Yes,** including the Phase 5 policy. | **Yes.** Revocations are on the repository DAG, which has no stage-12 limit, so one can never be held. A parked one has passed stages 1–6 only (`1b-b5.md:216–228`). |
| **3. Chunked inserts** (S2 §2.1, §2.2, §2.7, §2.9) | **Yes:** the parents, positions and `BaseNotRepresentable` as the study gives them. | **Yes.** **Verified** (`chunk_model.out`): the chunked encoding against one `Insert(k, Z)` on `H`, with one concurrent insert in any gap, up to two concurrent deletes, both same-gap orders, every composition of `XY` and `XYZ`, and a next splice on `{Delete, I_last}`: 29,776 comparisons, 0 mismatches. **The mutants:** later chunks that also take the `Delete` differ in 12,496 of them, and give `LXRY` on the spec's vector; every chunk on `H` at `k` differs in 18,636. **The fixed part** recomputes as 213 bytes, both from B5's field widths and from `t0`'s body. With one dependency a chunk holds 1,048,331 bytes, which matches `1b-b5.md:687` (`arith.out`). |
| **4. Frontier refs** (S2 §5.3, §5.6, §6, §8; plan Q13) | **Yes, with one deviation.** `finish` checks length, digest and order, and containment is checked when the ref is used, not when it is registered. A ref is not bound to a read, so this is equivalent and simpler. | **Yes.** 524,287 heads take 16,777,188 bytes and 524,288 take 16,777,220. 40,000 heads take 2,680,001 bytes as JSON, and 2 MiB holds 31,300 (`arith.out`). One statement is too strong (N-a). |
| **5. Revoking a device** (S2 §6.2, §1.8, §1.11; plan P4) | **Yes:** the empty-set case, resuming by original IDs, and the final check. | **Yes, by reading.** 60,349 revocations fit and 60,350 do not (16,777,061 and 16,777,339 bytes, from `r1`: a 206-byte body with one parent, `arith.out`). **Gap:** the revocations' parents are not fixed (SF2). |
| **6. Trusted cold replay** (S1 §8, §9, §12) | **Yes,** with the acceptance as the study gives it. | **Yes, as a requirement for P2.** Undetectable damage is in N-g. |
| **7. Record layout and paging** (S1 §2, §3, §5, §12; S2 §1.5–§1.8, §1.11, §8) | **Yes for the bytes:** the header, the cases, the chunk key and value, tags `0x0000`–`0x0013`, and `Hunk`'s order all match the study's §2. **Additions:** an inline first page with a detail of at most 64 KiB in every summary, and tag `0x0013` reused for `AliasNotAuthorized`. Both are compatible. | **Yes for the arithmetic.** 45,000 copies of `g1` make a 15,660,039-byte request, 2,880,000 bytes of hex IDs, and 44 pages. A 64 KiB detail is 87,384 bytes of base64. 1,024 ops of 81–96 bytes of JSON each, plus that base64, stay under 256 KiB. **Open:** some semantics (SF1). |
| **The plan's three wording changes** (Q13, the signing authorization, P4) | **Yes.** | **Consistent** with S2 §5.6, §2.6 and §6.2. No stale "knows of" or "in one command" remains in `2.md`, ADR 0024, the architecture or the roadmap (`grep`). |

##### 3. Findings

###### SHOULD_FIX

####### SF1. B1's residue: some permanent record bytes are still a choice, and the freeze has no deadline

**Location.**

- S1 §3: the tag table, `Hunk`, and "Not frozen yet"; the `rejected` case's `code: str`.
- S2 §2.6 (the table of `SigningRefused`'s reasons), §2.7 and §8.

**Mechanism.** Two faithful readings of r2 write different bytes for the same request. In `detail_enc.out` every pair differs, by a different SHA.

- **(a) The `code` string of an S2 code with a sub-code.**
  - S2 writes `NodeChanged{name}`, `SigningRefused{Revoked}`, `AliasNotAuthorized{…}`, `NodeNotPlaced{dst}` and `BaseConflict{…}`.
  - It also writes `Unauthorized{Revoked}` (`2-s2.md:110`) for what B5 stores as `"Unauthorized:Revoked"` (`crates/deve-ledger/src/reject.rs:120–131`). B5 itself uses both forms: `"Unauthorized:Revoked"` and `"Malformed{undo-target}"` (`error.rs`, test `display_is_the_spec_name`).
  - So the stored string can be `NodeChanged{name}` (75 bytes), `NodeChanged:name` (74) or `NodeChanged` with the field elsewhere (69).
  - It is also unstated whether the sub-reason of `BaseConflict` and `SigningRefused` is in the string as well as in the detail.
  - **This field is not in S1's "not frozen" list,** and every stale rename or move conflict writes it.
- **(b) Tag `0x0004`.**
  - **The case:** `B = abcde`, delete `[1,4)` under `--merge`; in `C`, `X` sits between `b` and `c`, and `c` is deleted.
  - **Four readings, four different byte strings:**
    - the gap `[2,2)` and the missing `[2,3)`, both `RunBroken`;
    - the same two entries in the other order, since "by `splice_index`, then `lo`" ties;
    - the intrusion as `GapBroken`;
    - one merged range, `[2,3)`.
- **(c) `Hunk` item 5: which anchors.** On S2 §2.7's own example (`B = a🙂bc`, delete `[1,3)`, `C = Qa🙂Xbc`), the anchors can be the failing gap's neighbours (`🙂`, `b`) or the run's outer neighbours in `C` (`a`, `c`). Both give 295 bytes, with different contents. A hunk also carries one reason and one failing range, and nothing says what it holds when one splice fails in two places, or for two reasons.
- **(d) Tag `0x0013`.**
  - **The grants:** "the grants considered" can be the near-candidates or every grant of the host key (131 and 172 bytes).
  - **The reason:** with one candidate revoked and one expired, it can be `Revoked` or `LeaseExpired`.
- **(e) Which nodes are named.**
  - When several documents of a multi-DAG control request are dead on both sides, which one `0x0010`'s `doc` names, or which nodes `0x0012`'s list holds.
  - `create`'s `NameExists` names "the node, and the one that holds the name", but the new node has no ID, since nothing was signed.
- **(f) The freeze.**
  - **What S1 says:** the tags, the page sizes and `Hunk` "freeze only once independent byte vectors reproduce them… (P2, P7)".
  - **What the plan says:** "Data written from here on is real" (`2.md:33`), and S1 says "Schema v1 has no migrations".
  - **Why that matters:** P4's `init`, in batch 2, writes a request record through `entry.submit`.
  - **What is missing:** nothing orders the freeze before the first kept store.
  - **And:** an "independent" vector cannot be independent while the semantics in (a)–(e) are open, since the author of the vector would choose them.

**Why should-fix, not blocker.** An implementer can settle each point without a new decision. The content choices B1 sent to the owner are made. The deferral of the freeze is in D50 itself, which study 3 calls "proposed v1 parameters".

**Impact.** Permanent receipts and conflict details whose bytes depend on who implemented P2. Clients may also be told different things.

**Smallest repair.**

- **In S1 §3:**
  - the code string, as B5's `Name:Sub` (or braces), with the sub-reason in it and in the detail;
  - `0x0004`: maximal missing runs, plus one `[g,g)` per intruded internal gap; reason by the rule that failed; sorted by `(splice_index, lo, hi)`;
  - `Hunk`: one hunk per failure, with anchors defined as the nearest surviving `B` neighbours of the failing range;
  - `0x0013`: the near-candidates only, and a reason priority (`LeaseExpired` before `Revoked`, or the reverse);
  - the first failing document in request order;
  - `create`'s holder only.
- **As a sign-off condition:** the freeze, with independently reproduced vectors, comes before any non-test store is written, and so before P4's `init` in batch 2.

**Evidence:** verified for the texts and the byte differences; the impact is inferred.

####### SF2. S2 §6.2 does not give the revocations' `parents`, and siblings at `F` leave the governance DAG wider than G9

**Location.**

- S2 §6.2 says only "signs one `Revocation` for each".
- §6 makes "a governance cut" the owner CLI's input for grants and revocations.
- B5 G9 (`1b-b5.md:57`) bounds an op at about 32,000 parents.

**Mechanism.** The natural build gives every revocation `parents = F`'s governance heads. Then one entry of `N` revocations leaves the repository DAG with `N` heads.

- **When it bites:** from about 32,700 grants on, a later grant or revocation built on "the governance cut" cannot be encoded: its body would exceed 1 MiB, and B5 rejects it at stage 3 with `Malformed{size}`.
- **Why it is reachable:** the default mode admits up to 60,349, and `--batch` exists precisely for more.
- **Where it hurts most:** the recovery path, "no device with a valid grant" (plan P4), depends on the owner building a new grant.

**Smallest repair.** In §6.2, chain the revocations of one entry or batch: the first on `F`, each later one on its predecessor. That still puts every grant of `F` in each revocation's past. The governance DAG then gains at most one head per request, and the size per revocation is unchanged, since `r1`'s shape has one parent. Alternatively, state how the CLI picks parents when a cut exceeds G9.

**Evidence:** inferred, with G9 and `r1` verified (`arith.out`: a revocation is 174 bytes plus 32 per dependency).

###### NICE_TO_HAVE

- **N-a. §5.6 claims too much.** It says "A version the host has issued a ref for can be read however wide it is." That holds only while the ref is held. After expiry, eviction or a restart (note Q10's idle exit), a host-issued version wider than 524,287 heads cannot be named again.
  - **Repair:** add "while the ref is held". Optionally, pin a ref that an open page cursor uses.
  - The study's wording was "host 已能解析的切点" ("cuts the host can already resolve").
- **N-b. §5.6, `frontier.finish`.** A digest mismatch, a set that is not strictly increasing, and a total that is not `4 + 32n` have no named codes. The study's "checks at finish" moved to the read; record that as a deliberate deviation.
- **N-c. S10's residue, in §8.**
  - **A splice beyond `B`'s length** (C1's own case, `2-s2.md:402`) has no code. It could be B5's `OutOfRange` on the built op, recorded, or `InvalidParams`, unrecorded.
  - **A document as `dst` or `parent`** reads literally as `NodeNotPlaced{dst}`, whose text says "trashed or unplaced". It may instead be meant as B5's stage 11 `NotADirectory`.
  - **The check order for `rename` and `move`** does not place `NameExists` and `WouldCreateCycle` relative to `NodeChanged`.
- **N-d. S1 §4 `delivery`.** "Each touched DAG's heads before the commit" should name the `heads` rows of each touched `(dag, branch)`. A commit on `MAIN` changes every branch's view, and a branch view is rows plus R probes (§4).
  - **Also:** say the generation a rebuild draws differs from the dropped one, for example random. Step 1 drops `counters`. The fingerprints already make a repeat safe.
- **N-e. The receipt fingerprint is not stored.** Every summary, whether a first answer, a resend or `request.status`, re-hashes all pages. For the review's C10 case that is 3.2 GB, against "reads are short-lived" (S1 §8).
  - **Repair:** store it at write time, outside the hashed value.
- **N-f. S1 §9, the trusted replay.** Corruption that stays in range is undetectable without re-validation. A materialization failure, such as a position past the end, must surface as `StoreCorrupt`, not as a panic, and is not counted as re-validation. Say so.
- **N-g. §1.3, the codes of a refused command.** It says a refused command takes "the codes of S2's signing-authorization section", but alias writes use `AliasNotAuthorized` (§6.3).
- **N-h. §6.3, re-pointing an alias.** A `put` that re-points an alias checks only `to`'s branch, so a grant on `to` alone can move the alias away from `expected`'s branch. Study 2 says "the branch involved"; consider both branches.

##### 4. Other D46- and D48-origin fixes in scope

- **S2 §2**
  - **What I checked:** §2.1's containment, `NodeNotInBase` and G9; §2.2's tables, now with the chunk and multi-splice rules; §2.5, against its vectors (`id1`/`id2`, restore to `E`/`D`, the cycle); §2.7's next base and the coordinates of its example. The example checks: the targets at `[2,3)` and `[4,5)`, the intruder at `[3,4)`, the gap `[2,2)`.
  - **Result:** consistent, apart from SF1 and N-c.
- **S2 §4.2 and §4.3**
  - **What I checked:** the escapes (N1), the citation, `null`, the bounds `64 × 256 KiB = 16 MiB`, `RepositoryMismatch` at step 3a, and the reuse for frontier registrations.
  - **Result:** consistent.
- **S2 §5**
  - **What I checked:** the commit number covering the limit raise; `AheadOfHead`; `FrontierUnknown` after a restore.
  - **Result:** consistent.
  - **The resume path** rebuilds a cursor's Frontier from the delivery cache: for each scope DAG, the heads stored before the first retained commit after `n` that touches it, else the current heads. This works whenever the cursor is still covered (inferred).
- **S2 §6 and §7**
  - **What I checked:** the catalog rows for `frontier.*`, `request.detail(section, page)`, `request.missing`, `stream.resume(…, frontier_fingerprint, …)`, the alias rules and `PathNotADirectory`.
  - **Result:** consistent.
- **S1's derived tables**
  - **`heights` and `history_order`:** big-endian `u64` keys (B5 §A.1), so byte order is numeric order.
  - **`intents`:** keyed `(author, intent, dag, OpId)`.
  - **`heads`:** correct against B5 §B.3, see S6 above.
  - **`delivery` and `counters`:** they hold the predecessor fingerprint, the next commit number and the generation.
  - **Result:** consistent, apart from N-d.

##### 5. Not covered

- **Out of scope:** S2 §1, apart from the summary, paging and `waiting` parts of D50; §3, §4.1 and §8's non-D50 rows; and the rest of S1, including `control_levels`, the OpId wake order (C3), the create path, the binding and the journal.
- **Not modelled, read only:**
  - D50 rule 1 against a real tree kernel with undo;
  - FugueMax's own sibling order: my model is plain Fugue with an ID order, run both ways;
  - partial delivery of a chunk chain to a Phase 5 peer.
- **Not run:** any Rust code. No S1 or S2 implementation exists. I also did not reproduce Codex's 1,434-comparison model.
- **Not measured:** the peak memory, the writer time and the redb transaction size of a large paged detail, and cold-load costs. These are P2's and P6's.
- **Partly read:**
  - `1b-b5.md`: §A.1–§A.7 and §B.1–§B.4;
  - ADR 0024: decision 6;
  - ADR 0025: §5;
  - study 2 and the S2 semantics study: only the cited rows.

## 5. Narrow re-review of r3 (`c5924fc84`)

- **Codex** (`gpt-6.2-astra`, max, read-only; exit 0, 1,386 s) on the r3 delta, the round-2 items and an encoding probe: **BLOCK,** 7 new blockers. Of round 2's 12 blockers, 8 resolved and 4 partly. The probe encoded three records byte for byte; one layout ambiguity remains (`intruding_C` segments).
- **Opus** was not run again: it passed r2, and r3's changes to its scope (SF1, SF2) went to Codex.

### 5.1 Codex (verbatim)

**BLOCK — S1 与 S2 r3 仍不能联合签核。** 一次已提交但丢了回执的编辑，仍可在重跑时写入两次。首次创建恢复目录时，唯一的 stdin 草稿仍有断电丢失窗口。另有一个可精确复算的边界：32,763 个合法治理 heads 就能使第一条撤销超过 Op v1 的 1 MiB 上限，即使整个请求远小于 16 MiB。

审查前后均核实分支为 `main`，HEAD 为 `c5924fc8450743353659410c135480d608d01df3`，含未跟踪文件的工作树检查均为空。指定三文件的 `git diff --check` 通过。下列并发及断电反例是从规格允许的执行顺序推导的。帧长度、三个记录的字节及其指纹已实际复算。全程只读，未调用其他 AI agent 或 AI CLI。

##### 阻断项

| 级别 | 位置与证据 | 反例及影响 | 最小修复 |
|---|---|---|---|
| **BLOCKER** | S2 §1.8 的重跑保护与 `request list --status`。[恢复扫描](~/gitclone/Deve-Notebook/docs/work/2-s2.md:363) · [状态查询出队](~/gitclone/Deve-Notebook/docs/work/2-s2.md:382) | `doc.edit --merge` 插入 `X` 已提交，原 CLI 未收到回执。用户重跑时，另一个 CLI 恰好用 `list --status` 取得终局并删除 `.req`。重跑者随后扫描空目录，既不会触发 `RecoveredPending`，也没有条目可供同目标保护检查，于是用新 ID 再写一个 `X`。另一个不需要并发查询的例子是，旧请求两次得到 `ClockUnavailable`，同一个 `--path` 已从文档 A 改指 B。按“其他目标继续”，重跑可再留下一个请求，时钟恢复后 A、B 各收到一次编辑。 | 给“重试原动作”保留可用的原请求 ID。其他进程代为出队时，给恢复者留下可消费的完成回执。相同路径解析到新 ID 时，显式确认后才建立新动作。 |
| **BLOCKER** | S2 §1.8 只同步 `.req`、`.rej` 所在的目录。现有设备密钥代码另行同步了新目录的父目录。[journal 布局](~/gitclone/Deve-Notebook/docs/work/2-s2.md:281) · [出队步骤](~/gitclone/Deve-Notebook/docs/work/2-s2.md:335) · [已有实现](~/gitclone/Deve-Notebook/apps/deve/src/device.rs:98) | 设 `journal/` 早已持久，`rejected/` 在首次拒绝时才创建。CLI 可以写好并同步 `.rej` 和 `rejected/`，删除 `.req` 并同步 `journal/`，却从未同步私有 state root 中新增的 `rejected/` 目录项。断电后可能两份材料都不可达。首次创建 `journal/` 后发送也有同类窗口。它直接影响 ADR 决策 6 对被拒材料的保证。[ADR 0024](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:219) · [Linux `fsync(2)`](https://man7.org/linux/man-pages/man2/fsync.2.html) | 在首次创建或接管这些目录时，先使目录名在其父目录中持久，再允许首次发送或删除原件。加入“state root 已存在、`rejected/` 尚不存在”的用例。 |
| **BLOCKER** | S1 §1 在目录同步后释放发布锁，随后才按名字打开 redb。[创建与打开](~/gitclone/Deve-Notebook/docs/work/2-s1.md:22) | 普通 open 先在尚无 `ledger.redb` 时同步目录、解锁。`init` 随后 `link` 出正式名，在同步目录前退出。普通 open 这时才打开正式名并开始服务。它同步的是发布**前**的目录，规范仍允许已对外确认写入的库在断电后失去正式名。 | 持发布锁确认正式名存在，并把同步与实际要打开的文件身份关联起来。最直接的是在锁内完成存在性检查、目录同步和 redb open。正式名不存在时结束本次普通 open。 |
| **BLOCKER** | S1 §1 在 `.ledger.redb.lock` 上探测锁能力。redb 5.0.0 对数据库本体的两种锁都返回 `Unsupported` 时仍可成功打开。[S1](~/gitclone/Deve-Notebook/docs/work/2-s1.md:29) · [redb 5.0.0 源码](https://raw.githubusercontent.com/cberner/redb/v5.0.0/src/tree_store/page_store/page_manager.rs) | 在 Linux 上，数据库文件可以是单文件 bind mount，旁边的发布锁仍位于原文件系统。锁文件的探测成功不能证明数据文件支持锁。两个 host 可先后通过发布锁，再同时以无锁状态打开同一库，破坏单 writer 不变量。[Linux `mount(2)`](https://man7.org/linux/man-pages/man2/mount.2.html) | 在可能修复数据库之前，对实际数据库文件采用失败即拒绝的锁路径，并让 redb 使用已核实的同一文件。锁支持测试要覆盖锁文件与数据文件能力不同的情况。 |
| **BLOCKER** | S2 §6.2 要求首条撤销以 `F` 的全部治理 heads 为 `parents`，并断言后来不会超过 G9。[撤销规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1131) · [B5 字段](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:101) · [ADR 0025 写入边界](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:172) | 让 `F` 有 32,763 个合法的并列 root-signed grant，其中只有一个属于待撤销设备。由实际 `r1` 复算，撤销 body 是 `174 + 32 × 32763 = 1,048,590` 字节，超过 G9 **14 字节**。单帧请求却只有 **1,048,701 字节**，会通过 §6.2 的 16 MiB 检查。`--batch` 的第一帧也一样。且每批都重新从 `F` 出发，不同批次的链尾仍可成为兄弟。 | 签名前逐 body 核对 G9，首条无法表示就按 ADR 返回 `BaseNotRepresentable`。能表示时，后续批次接上一已提交批次的链尾，目标 grant 集合仍固定在原 `F`。删除后续治理切点宽度的无条件保证。 |
| **BLOCKER** | 批量撤销的恢复文件固定为全用户共享的 `journal/<device key>.cut`，文件只记 `F` 与设备 key。实例在本规格中还包括仓库和 store 路径。[实例定义](~/gitclone/Deve-Notebook/docs/work/2-s2.md:39) · [cut 文件](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1138) | 两个仓库可以给同一设备 K 授权，也可以同时撤销 K。第一个仓库中断后，第二个仓库遇到同名 cut。拒绝覆盖会让无关仓库阻塞，复用会拿错治理切点，按设备名清理又可能删除另一实例唯一的恢复进度。同仓库不同路径的恢复副本也会撞名。 | 以 `(RepoId, instance, device)` 隔离恢复文件，校验其中的原动作身份、原因和切点。同一动作的继续与删除持同一把锁，删除后同步目录。 |
| **BLOCKER** | P6 规定每个崩溃点重发一个 **multi-op command**，新增分支却要求该请求已有或刚写入 `waiting` claim。S2 明定只有签名条目能等待。[计划](~/gitclone/Deve-Notebook/docs/work/2.md:495) · [结算表](~/gitclone/Deve-Notebook/docs/work/2-s2.md:165) · [command 规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:192) | 通过正常入口无法为该 command 建立同摘要的 claim。先用 signed entry 占同一 ID，再发送 command，会因摘要不同得到 `RequestConflict`。此外，计划第 324 行仍要求缺原事务的备份一律答 `unknown`，与第 500 行允许备份持有早期 claim 冲突。[旧断言](~/gitclone/Deve-Notebook/docs/work/2.md:324) | 将用例分成两组：多 op command 验终局原子性，缺依赖的多帧 signed entry 验 `waiting → terminal`。第 324 行引用同一张三态恢复表。 |
| **BLOCKER** | S2 §2.3 新定“取第一个两侧都不 live 的文档，并用表中 `C` 的原因”，但表少一格。[状态表](~/gitclone/Deve-Notebook/docs/work/2-s2.md:689) · [D50 规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:699) · [已冻结的 unplaced 用例 E12](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:270) | 在 `B` 中，祖先目录的创建已被 undo，文档仍在历史中，但路径 unplaced。到 `C` 时该目录已恢复，又被移入 `TRASH`。现在请求只撤销文档的文本操作，故 `T₀ = T₁`，两侧都不 live。表有“原先 placed → trash”“原先 trash → trash”和“当前 unplaced”，没有“原先 unplaced → 当前 trash”。D50 要求拒绝，却取不到表中规定的终局原因。 | 补这一行并确定现有码，例如 `B` 已不 live、`C` 在垃圾箱时用 `TargetTrashed`。用 E12 的历史接一次 restore 和 trash move 验收。 |

##### 其余发现

| 级别 | 位置、反例与影响 | 最小修复 |
|---|---|---|
| **SHOULD_FIX** | S2 的恢复锁串行化了两个恢复扫描，但 `list --status` 和 `abandon` 也会占条目锁。状态查询先拿住原孤儿 `seq=1`，恢复者跳过它，先发 `seq=2`。若两笔是“创建别名 A、再把 A 改指 B”，第二笔可永久得到 `AliasChanged`。另有一处锁寿命歧义：完整性或绑 key 检查失败的通用规则要求释放锁，`abandon` 又要求据同一失败删除。若先放锁，已绑定原 key 的另一 CLI 可以在删除前接手。[取锁](~/gitclone/Deve-Notebook/docs/work/2-s2.md:330) · [失败出口](~/gitclone/Deve-Notebook/docs/work/2-s2.md:349) · [管理命令](~/gitclone/Deve-Notebook/docs/work/2-s2.md:382) | 让会占住孤儿的管理操作参加实例级协调。检查返回带锁的条目，由调用方选择保留、出队或按 D51 删除。 |
| **SHOULD_FIX** | `Hunk` 的最近锚和 run 顺序已确定，`surviving_C`、`intruding_C` 的**段边界**仍不唯一。两个相邻侵入字符来自不同 op，可以是一段两 run，也可以是两段各一 run。下方两种编码相差 16 字节。另在 `a🙂bc` 例中，最近锚是 `🙂` 和 `b`，S2 却要求回报这两个锚本身所在的 surviving 段。两份文本对锚是否计入覆盖范围没有一致说明。[S1 Hunk](~/gitclone/Deve-Notebook/docs/work/2-s1.md:214) · [S2 示例](~/gitclone/Deve-Notebook/docs/work/2-s2.md:816) | 规定各类取 `C` 中最大连续段，明确 surviving 覆盖整条 splice 还是单个失败范围、锚何时计入。给内部断口和纯插入各固定一条向量。 |
| **SHOULD_FIX** | S1 对 `NameExists` 只说记录占名者。S2 明许并发以及 undo 产生同名兄弟。若 `x` 已有两个 holder，第三次 `create(x)` 可记录不同 ID，产生不同永久回执。`WouldCreateCycle(n,n)` 也说明节点列表需要去重规则。[节点表](~/gitclone/Deve-Notebook/docs/work/2-s1.md:199) · [同名来源](~/gitclone/Deve-Notebook/docs/work/2-s2.md:752) | 固定为所有 holder 按原始 ID 排序去重，或明确只取最小 ID。对角色重合的节点统一去重。 |
| **SHOULD_FIX** | S1 仍称“被唤醒的 op 永不进回执”。令持久的 `P` 已 parked、缺 `X`，提交 `[P,X]`。`P` 既是第一帧的 `duplicate`，也是被 `X` 唤醒的 op。按 S2 必须列入一次。计划原文已正确限定为“请求外”的唤醒项。[S1](~/gitclone/Deve-Notebook/docs/work/2-s1.md:82) · [S2](~/gitclone/Deve-Notebook/docs/work/2-s2.md:175) · [计划](~/gitclone/Deve-Notebook/docs/work/2.md:239) | 把限定词“请求外”补回 S1。该例的回执应为 `[P:duplicate, X:new]`，`P` 的首次 admission 仍进入提交事件。 |
| **SHOULD_FIX** | P4 码表补了 `RootCiphertextTooLarge`，但把纸卡内部 `RepoMismatch` 写成外部 pin 错误。实际 `decode()` 比较卡面 repo 与 seed、nonce 的推导值，随后 `verify_pin()` 才比较可信 pin。码表还称路径拒绝当前均为 `Io(InvalidInput)`，而恢复源末级符号链接在 Linux 的 `O_NOFOLLOW` 路径返回 `ELOOP`，该处只特判 `NotFound`。[S2 码表](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1272) · [纸卡校验](~/gitclone/Deve-Notebook/apps/deve/src/paper_card.rs:89) · [源文件打开](~/gitclone/Deve-Notebook/apps/deve/src/root_file.rs:249) · [Linux `open(2)`](https://man7.org/linux/man-pages/man2/open.2.html) | 分别写明 `CardRepoMismatch` 和 `RootPinMismatch` 的触发阶段。P7 在产生错误的位置映射路径拒绝，并分别覆盖末级 symlink、FIFO 和普通 I/O。 |
| **SHOULD_FIX** | D51 已作出决定，计划的主数据清单仍遗漏 live claim 的成员，journal 段仍宣称只有匹配终局才能删除。按计划单独编写恢复或验收，会漏重建成员索引，或拒绝 D51 明许的 `abandon`。[计划主数据](~/gitclone/Deve-Notebook/docs/work/2.md:34) · [计划出队](~/gitclone/Deve-Notebook/docs/work/2.md:318) · [D51](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:44) | 两处直接引用 D51，列出 claim 成员与两个允许显式放弃的类别。无需重开所有者决定。 |
| **NICE_TO_HAVE** | `.rej` 基本名损坏时总取第一个空闲后缀。如果已写好 `-1.rej` 后在删 `.req` 前退出，下一次还会写 `-2.rej`。大 detail 可反复占盘。[拒绝记录复用](~/gitclone/Deve-Notebook/docs/work/2-s2.md:342) | 创建新后缀前，先复用已有且校验、四元组及指纹均匹配的后缀文件。 |
| **NICE_TO_HAVE** | §5.6 已限定“ref 仍在时可读”，但仍笼统指示过期后重新注册。524,288-head 的 host ref 一旦过期，这条恢复路径会得到 `FrontierTooWide`。另有一个独立边界：随机 generation 可能等于旧值，无法严格兑现“所有旧 cursor 均失效”。[ref 恢复](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1070) · [generation](~/gitclone/Deve-Notebook/docs/work/2-s1.md:231) | 限定可重注册的宽度，说明超宽切点须由 host 重新签发或已不可取得。重建时保留旧 generation 做一次不等检查。 |
| **NEEDS_VERIFICATION** | C3 的参考队列仍按到达索引 `usize` 取首项。C30 的 B6 冷加载仍逐行调用 `text.apply`。前者在只剩一个容量名额时可产生不同胜者，后者不能证实零历史复验。[实际 `settle`](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:477) · [实际冷加载](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/store.rs:473) | 完成已列出的 `OpId` 竞争差分，以及三种历史长度的热冷对照。这两项本身不阻断规格。 |

##### §4.1 逐项处置

行号均为指定 r3 提交的 [S1](~/gitclone/Deve-Notebook/docs/work/2-s1.md)、[S2](~/gitclone/Deve-Notebook/docs/work/2-s2.md) 和[计划](~/gitclone/Deve-Notebook/docs/work/2.md)。原判据见[评审记录 §4.1](~/gitclone/Deve-Notebook/docs/research/2026-12-03-s1-s2-joint-review.md:640)。

| r2 blocker | 判定 | r3 位置与理由 |
|---|---|---|
| #1 发布接管 | **PARTLY** | S2 307、328–337 已修已有目录中的 `.req`、`.rej` 接管。首次目录持久化和 S1 29–34 的普通 open 仍有上述窗口。 |
| #2 不同拒绝判决复用 | **RESOLVED** | S2 335–346。文件名含指纹，复用核对 checksum、四元组和指纹。恢复后的新判决会另存。 |
| #3 `abandon` | **PARTLY** | S2 330–338、384–390。终局统一出队、拒绝先存材料、旧 inode 核对、D51 的范围均已修。检查失败到显式删除的锁寿命仍应统一。 |
| #4 重跑重复写 | **PARTLY** | S2 365–377。相同已解析目标连续收到 `ClockUnavailable` 的原例已覆盖。状态查询代为出队、路径改指的重跑仍可重复。 |
| #5 `rejected_seen` | **RESOLVED** | S2 181–187、250–259；S1 167、176、250、272。按 key 排除任意 ledger 状态及任一 live claim 的成员。多个 claim 含同一 `OpId` 也可区分。 |
| #6 逐帧标志 | **RESOLVED** | S2 175–180、483；S1 174。空库 `[g1,g1]` 得 `new,duplicate`，已有 `g1` 得两个 `duplicate`，符合实际 `deliver`。[B5 实现](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:420) |
| #7 过长 call ID | **RESOLVED** | S2 217–225、883–886。按文中上界，`102400 + 87384 + 1024 + 128 = 190936` 字节，小于 256 KiB。合规响应可回显解码后的同一 ID，超长 ID 在执行前关闭。[JSON-RPC 2.0 §5](https://www.jsonrpc.org/specification#response_object) |
| #8 旧基线串分支 | **RESOLVED** | S1 385、396、525；S2 575–578、848。先做 branch view，再按目标 DAG 与 `seq` 回放。`k1` 经 `auth_deps` 进入 closure，也进不了 `MAIN` 的 `abM`。[B5 可见性](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:314) |
| #9 别名改指授权 | **RESOLVED** | S2 1149–1156。改指在同一 CAS 事务内检查实际旧分支和新分支，仅有新分支 grant 的会话不能移走旧绑定。 |
| #10 已放置文档充当目录 | **RESOLVED** | S1 201；S2 740–750、1208。`NotADirectoryTarget:parent` 或 `:dst` 只需实际目标 ID，覆盖 create、move、restore。 |
| #11 单条 delivery 超限 | **RESOLVED** | S1 258–273、526；S2 974–981、1050。预算计入 heads 和 op 列表，超额事务保存提交号与完整前缀指纹，早期游标走 reset。 |
| #12 无可用时钟 | **RESOLVED** | S1 137、168、263；S2 298、485、775–778、1125。op、回执和本地 journal 均能表示无时间。零期限 grant 与需要时钟的候选已有不同结果。 |

| §4.1 其余问题表的行 | 判定 | r3 位置与理由 |
|---|---|---|
| J，孤儿恢复顺序 | **PARTLY** | S2 314–318、365、382–384。两个恢复扫描现已串行，观察者占住较早条目仍能使较晚 CAS 先发。 |
| J，crash 与 restore 三态 | **PARTLY** | S2 392–405、计划 495–500 已区分三态。计划 324 的旧断言及 `command` 无法构造 claim 的验收仍在。 |
| O，restore poison 与锁前置 | **PARTLY** | 计划 252、S1 298–303 对所有 restore 错误均丢弃事务并停机，符合 redb 的早期 `InvalidSavepoint` 出口。S1 29–35 仍在旁文件上探测锁。[redb 事务源码](https://raw.githubusercontent.com/cberner/redb/v5.0.0/src/transactions.rs) |
| C，P4 稳定码 | **PARTLY** | S2 1253–1285。原缺项 `CiphertextTooLarge` 已有稳定码，纸卡错误与路径错误的映射说明仍有上述偏差。 |
| X，治理命令的下一基线 | **RESOLVED** | S2 244、812–815。`anchor.create` 后沿用 `B`，不会把 `{anchor}` 当成下一次编辑的可见 base。 |
| A，别名内容改回原值 | **RESOLVED** | S1 394；S2 1159。按续页时的内容指纹判断，A→B→A 两页可以属于同一映射。 |

| r2 为 PARTLY / NOT 的 C 项 | 判定 | r3 位置与理由 |
|---|---|---|
| C1 | **PARTLY** | S2 281–286、335–346。拒绝先存材料的流程成立，首次创建 `rejected/` 的父目录持久化仍缺。 |
| C3 | **PARTLY** | S1 326–329、514。规格确定 `OpId` 顺序，参考实现及差分证据待完成。 |
| C5 | **RESOLVED** | S2 181–187、250–259、484；S1 250。held 优先级、独立 parked 与独立 waiting 成员三例均有规则。 |
| C6 | **PARTLY** | S1 22–34、524。临时库先提交 `meta` 已修，普通 open 仍可打开目录同步之后才发布的名字。 |
| C8 | **RESOLVED** | S1 76–80；S2 1149–1156。别名与回执同事务，且改指检查两侧授权。 |
| C9 | **RESOLVED** | S2 210–231、884。ops、detail、missing 及回显 ID 都有界。实算 45,000 个 `g1` 为 15,660,039 字节、44 页。 |
| C14 | **PARTLY** | S2 303、365、382。创建序号和恢复锁已明确，状态查询占锁的次序反例仍成立。 |
| C15 | **PARTLY** | S2 324–355、384–388。清临时文件、inode 核对和终局出队已修，失败出口的锁交接仍不明确。 |
| C16 | **PARTLY** | S2 369–377。保护已扩展到非终局结果，但仍依赖旧条目可见、且新解析目标相同。 |
| C17 | **PARTLY** | S1 433–442；S2 392–405；计划 324、495–500。恢复主体正确，计划内部仍有相反预期。 |
| C18 | **RESOLVED** | S1 231–239、258–273、330–335。提高限额可取提交号，重建原子，超预算 admission 有可持久表示。 |
| C20 | **PARTLY** | S1 29–35、298–303；计划 252。restore 停机规则已修，锁探测与数据文件仍可能分离。 |
| C25 | **RESOLVED** | S1 420–425、482。三项共享同一计时区间，已去掉按调用数分摊节点读数的断言。[实际计时](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/mod.rs:427) |
| C28 | **RESOLVED** | S1 371–375。明确区分 D44 模型指标、含键的逻辑行和 redb 实存页，约 185 只用于前者。 |
| C29 | **RESOLVED** | S1 64–68、290、464–470。`1/p50` 已限定为倒数估算，持续吞吐仍须实测。 |
| C30 | **NOT — NEEDS_VERIFICATION** | S1 405–413、522。已有正确的验收要求，当前 HEAD 的 B6 路径仍逐行 `apply`，没有三种历史长度的零复验证据。 |

##### §4.2 逐项处置

| 项目 | 判定 | r3 位置与理由 |
|---|---|---|
| SF1(a) 稳定码字符串 | **RESOLVED** | S1 163；S2 1192。`Name:Sub`、保留 B5 原拼写、`BaseConflict` 取首 hunk 原因均明确。只读探针指定的两节时，后两条错误串的完整依据不在手边。 |
| SF1(b) 重叠拆分 | **RESOLVED，就原反例** | S1 207–214；S2 810。原例明确是 `[2,2)` 后接 `[2,3)`，均为 `RunBroken`，排序含 `hi`。 |
| SF1(c) Hunk | **PARTLY** | S1 214–224；S2 818–825。每个失败范围一个 hunk、最近锚和顺序已定，段的分组和锚覆盖仍影响字节。 |
| SF1(d) near-candidates 与原因 | **RESOLVED，就原两问** | S1 197；S2 783–792。先按 key、author、branch、capability 取候选，再报告撤销和期限。撤销与到期并存选 `Revoked`。零期限的 `expires_at` 映射宜在字段旁明写。 |
| SF1(e) 命名的节点 | **PARTLY** | S1 199–206；S2 703、746、754。多个 dead 文档按原始 `DocId` 排序，create 不要求未创建节点的 ID。多个同名 holder 及 unplaced→trash 仍有缺口。 |
| SF1(f) 冻结时点 | **RESOLVED，门槛已定义** | S1 225 明定独立字节向量早于任何非测试 store 和 P4 `init`。仓内旧编码器明确针对 r2，缺 r3 指纹字段，不能充当已过门槛的证据。[旧编码器](~/gitclone/Deve-Notebook/docs/research/2026-12-03-s1-s2-joint-review/rereview/detail_enc.py:17) |
| SF2 撤销 parents | **PARTLY** | S2 1131–1142。批内的第二帧起已成链。首帧仍可越过 G9，批与批之间仍从原 `F` 分叉。 |
| N-a | **PARTLY** | S2 1072–1076。持有期间的保证已收窄，超宽 ref 失效后的无条件重注册指示仍不成立。 |
| N-b | **RESOLVED** | S2 1064–1073、1222、1234。长度或非严格递增为 `InvalidParams`，摘要不符为 `DigestMismatch`，containment 延至使用时也已说明。 |
| N-c | **RESOLVED** | S2 629、740–753、1208–1209。越界 splice、已放置的非目录目标、rename/move 的字段检查与 cycle/name 顺序均有落点。 |
| N-d | **PARTLY** | S1 231–237、262–273；S2 974–978。已按 `(dag,branch)` 保存旧 heads。随机 generation 尚不能保证与被丢弃值严格不同。 |
| N-e | **RESOLVED** | S1 166；S2 224。指纹在写入时一次计算，存于自身哈希输入之外，读摘要无需重扫 detail。 |
| N-f | **RESOLVED，规格层** | S1 405–412。物化失败返回 `StoreCorrupt` 并停机，禁止 panic。实际冷回放仍属 C30。 |
| N-g | **RESOLVED** | S2 106、1155–1156。通用准入已覆盖别名专用拒绝码及缺时钟例外。 |
| N-h | **RESOLVED** | S2 1150–1156。创建查新分支，删除查当前分支，改指依次查当前和新分支。 |

##### 三条逐字节记录

以下是可无损展开的十六进制。`xx*N` 表示字节 `xx` 重复十进制 `N` 次，空白仅用于分组。`requests` 与每个 page 都是**完整的表 value**，page 开头的 `01` 是页版本。

三条记录使用同一 creating key `d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a`，request ID 依次为 `01*16`、`02*16`、`03*16`。`requests` 的键是 creating key 接 request ID。页键再接 section 字节和页号 `00*8`。三条均为 command，`received = Some(2000 ms)`。下列摘要及 op ID 是明确选定的编码夹具输入。

**1. `committed`，tag `0x0003`，两个 DAG。** 请求 op 顺序为 `21*32`、`22*32`，两次交付均为 `new`。树发生可见变化，文档 `11*32` 没有。header 为 94 字节，两页分别为 67、77 字节。

```text
requests
01 d1*32 01 01 0000000000000002 0003 000000000000004c
b429501f3bf136950a2993dbdffef2503294932fcb35477aa661323c17075006
01 00000000000007d0

section 1 page 0
01 21*32 01 22*32 01

section 2 page 0
01 0000000000000002 01 00*32 01 02 11*32 00
```

**2. `rejected`，`BaseConflict:GapBroken`，一个 Hunk。** `B=ab`，`a,b` 来自 `31*32` 的偏移 0、1。当前为 `aXYb`，`X,Y` 分别来自 `32*32`、`33*32`，后者接在前者之后。请求在旧位置 1 插入。`B`、`C`、当前文本 heads、树 heads 依次为 `{31*32}`、`{33*32}`、`{33*32}`、`{11*32}`。这里选一个侵入段 `[1,3)`，内含两个 run。header 为 113 字节，detail 为 424 字节，含版本的页为 425 字节。

```text
requests
01 d2*32 01 02 00000016 42617365436f6e666c6963743a47617042726f6b656e
00 0010 00000000000001a8
157ad6235e1b114a2219f104f60c838c3dfe2f0ef8bef9672db8749132cda2f5
01 00000000000007d0

section 2 page 0
01 11*32
0000000000000001 31*32 0000000000000001 33*32
0000000000000001 33*32 0000000000000001 11*32
01 0000000000000001
00000000 02 00000001 00000001 00000001 00000001
01 31*32 00000000 01 31*32 00000001
0000000000000000
0000000000000001 00000001 00000003 0000000000000002
32*32 00000000 00000001 33*32 00000000 00000001
0000000000000000 0000000000000000
```

**3. `rejected`，`SigningRefused:Revoked`。** `41*32` 无期限，被 `43*32` 撤销。`42*32` 无撤销，截止于 Unix 第 1 秒，判决时为第 2 秒。原因字节为 `01`。header 为 113 字节，detail 为 131 字节，含版本的页为 132 字节。

```text
requests
01 d3*32 01 02 00000016 5369676e696e67526566757365643a5265766f6b6564
00 0013 0000000000000083
93fc22b4871b298f03e0f1ebe87987fd85060f68a0224c84893c179f10d3bd56
01 00000000000007d0

section 2 page 0
01 01 0000000000000002
41*32 00 0000000000000001 43*32
42*32 01 0000000000000001 0000000000000000
```

**仅凭 S1 §3 和 S2 §2.7，实际需要补判的字段如下。**

| 字段 | 本次取值与核对结果 |
|---|---|
| 三条 `fingerprint` | 取 SHA-256，先哈希省略指纹字段的完整 header，保留其后的 `received`，再按 section 1、2 顺序接各页 **payload**，排除页版本。算法、顺序和 payload 边界须到 S2 §1.5 才完整。若把存储页的版本也纳入，第一条指纹即变为 `13ba9be258d85f83ea2a155f3aa3c25d487be3f2b8b9a0488a3dd65f14f371a4`。[指纹原文](~/gitclone/Deve-Notebook/docs/work/2-s2.md:224) |
| 两条拒绝的 `code`、`failing` | 选择完整的 `BaseConflict:GapBroken`、`SigningRefused:Revoked`，签名前拒绝的 `failing` 均取 `00`。S1 §3 给出字符串和 option 的形状。原因也进入字符串、`BaseConflict` 取首 hunk、什么情况下有 failing op，分别须由 S2 §8 与 §1.6 确认。[码字符串](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1192) · [失败项](~/gitclone/Deve-Notebook/docs/work/2-s2.md:246) |
| 第二条的 `intruding_C` | 选一个最大连续段。若改为 `[1,2)` 和 `[2,3)` 两段，每段一个 run，两个字符、原因、锚和次序全相同，detail 变为 **440 字节**，指纹为 `ac11ddd127cfe66db28d3924e27e4b2d4e13f4d6cb1e1134af6148eb813f8436`。查阅其余章节后，这个差异仍然存在。 |
| 第三条的 `expires_at` | 把零期限映射为 `None`，把非零期限映射为 `Some(Unix 秒)`。仅这两节给出 `option<u64>`，没有写明转换。§2.6 的签名谓词支持此取法。`Revoked` 优先以及两个候选的排列顺序由 S1 §3 直接确定。[期限规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:774) |
| 第一条的请求 op 顺序 | 夹具显式给定树 op 在前。规范固定了 **detail** 按 DAG 排序，也要求 **op 页**保持请求顺序。若输入只有一条高层多 DAG `undo.intent`，这两节没有给出其生成 op 的枚举顺序。[op 页](~/gitclone/Deve-Notebook/docs/work/2-s1.md:174) · [多 DAG undo](~/gitclone/Deve-Notebook/docs/work/2-s2.md:715) |

整数宽度、大小端、`str` 长度、option 判别字节按 S1 明引的 B5 §A.1 展开。夹具选择的 key、ID、摘要、时间、Frontier 和可见变化标志均已在上方给定。三条展示值按字段编码后，又从展示的十六进制重新展开，长度与指纹一致。[B5 原语](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:62)

**未覆盖**：未重审 r2 已判 RESOLVED 且与此次差异无关的 C 行，未重跑全量 B5、P1、Cargo 或旧请求摘要向量。未进行真实双进程、断电、跨挂载锁或 P2/P5/P6/P7 实现验收。三个字节样例验证记录布局及歧义，未构造对应的真实签名历史，也未测量 RSS、吞吐或冷回放性能。
## 6. Fix verification of r4 (`431834004`)

- **The round, by the owner's choice:** after three rounds with blockers (13, 12, 7), the last round verifies the fixes and checks the delta only. Defects in unchanged text are should-fix and close without another round.
- **Codex** (`gpt-6.2-astra`, max, read-only; exit 0, 1,131 s): **BLOCK,** 5 blockers, all in text r4 added. Of section 5's 8 blocker rows, 5 resolved and 3 partly; of its 9 other rows, 7 resolved, 1 partly and 1 not (C3 and C30, which need code).

### 6.1 Codex (verbatim)

**BLOCK — S1/S2 r4 仍不能联合签核。** 有 5 个阻断项。其中，已提交的编辑仍可在用户只重跑一次时重复生效，`RequestConflict` 的归档流程不能可靠重入，新的 Hunk 布局还允许合法请求产生连 `u64` 都无法表示的回执。

审查前后均确认分支为 `main`，HEAD 为 `431834004456d5c9f149fd6c67b771119fb5ad49`，含未跟踪文件的工作树状态均为空。指定四文件的 `git diff --check` 通过。第 5 节摘要写了 7 个 blocker，原表实际有 **8 行**。下文覆盖这 8 行、9 行“其余发现”和上轮全部 20 个 `PARTLY` 项。[第 5 节原表](~/gitclone/Deve-Notebook/docs/research/2026-12-03-s1-s2-joint-review.md:941)

##### 阻断项

1. **BLOCKER — 完成通知可以被无关命令消费，原编辑随后重复提交。** `doc.edit --merge` 插入一个 `X`，host 已提交但原 CLI 丢了回执。另一 CLI 用 `list --status` 出队并留下 `.done`。此时同实例中一次无关的 `init` 会打印、删除这张通知并继续。原用户随后只重跑一次编辑，扫描已空，CLI 以新 ID 再插入一个 `X`。host 对每个 ID 都只提交了一次，文档仍得到 `XX`。最小修复是让完成回执按原动作保留，允许重跑者凭原请求 ID 取回。无关扫描可以展示回执，只有对该动作的确认才能消费它。对仍命中原动作的写入，新建 ID 应沿用已有的 `--new-action` 确认。[完成通知的消费规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:345) · [恢复与重跑规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:372)

2. **BLOCKER — `RequestConflict` 的固定归档名不能同时满足崩溃重试和 D51 的材料保留。** `abandon` 发布 `K-I-conflict.rej` 后、删除 `.req` 前被杀。再次 `abandon` 仍须无覆盖发布同名文件，会遇到 `EEXIST`。普通 `.rej` 的复用规则要求匹配终局回执指纹，这条路径明确没有指纹。即使把“文件已存在”当作成功，同一 `(K,I)` 先后出现两个不同的冲突摘要时，第二份材料也会被误认成第一份。最小修复是把冲突请求的 `repo` 和 `digest` 纳入归档身份，重试时校验完整四元组、内容校验和及错误码。匹配才复用，异件另存，持久化后再删 `.req`。[S2 发布规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:324) · [冲突归档](~/gitclone/Deve-Notebook/docs/work/2-s2.md:399) · [D51 增补](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:53) · [Linux `link(2)`]((https://man7.org/linux/man-pages/man2/link.2.html))

3. **BLOCKER — 每个 Hunk 重复整条 splice 的存活段，合法回执可超过 `detail_bytes: u64`。** 取一条旧文档的 `n` 个字符，在每个相邻字符间各插入一个新字符，再按旧基线用一个位置 splice 删除 `[0,n)`。规范产生 `n−1` 个断口，每个 Hunk 都要重写 `n` 个单字符存活段。每段至少 56 字节，来自两个 `u32` 端点、一个 `u64` 计数和一个 40 字节的 `Run`。取 `n = 600,000,000`，当前字符数为 `1,199,999,999`，用单父链即可让事件数和父链接数也低于 B5 上限。仅存活段就需要 **20,159,999,966,400,000,000 字节**，已超过 `u64::MAX`。分页解决不了头部长度无法编码的问题。最小修复是每个 splice 只编码一次完整存活段，各 Hunk 引用它，或只编码该断口所需的局部段和锚。应在冻结字节布局前修订向量。[Hunk 拆分与新覆盖规则](~/gitclone/Deve-Notebook/docs/work/2-s1.md:209) · [回执长度字段](~/gitclone/Deve-Notebook/docs/work/2-s1.md:167) · [B5 的实际容量限制](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:229)

4. **BLOCKER — 批量撤销重启后缺原动作身份，无法唯一确定“上一个已提交批次的链尾”。** `.cut` 保存仓库、实例、设备、`F` 和原因。原 `intent`、已提交批次的请求身份和链尾均未列入。设首批已提交并正常删除 `.req`，另一笔独立签名条目又用不同 `intent` 在相同 `F` 上撤销同一组 grant。B5 允许同一 grant 有多个撤销。此时杀掉批处理，重启者能看见两条合法链，也能判断哪些 grant 已撤销，但现存记录不能说明哪条链属于这个动作。任选链尾都会在一种合法历史中接错。最小修复是在 `.cut` 保存原 `intent` 并校验 `F`、原因，发送每批前持久记录其请求 ID、摘要和预期链尾，凭匹配终局推进后再释放该批的恢复材料。[命令输入含 intent](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1128) · [链尾与 cut 文件](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1155) · [B5 撤销有效性](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:296)

5. **BLOCKER — CLI 本地拒绝超宽撤销后，ADR 0025 要求保留的草稿没有来源。** 默认 `revoke device` 在签名和发送前返回 `BaseNotRepresentable`，因此没有 host 回执，也没有由终局拒绝生成的 `.rej`。S2 却规定此错误的草稿文件从 rejected record 生成。此时 CLI 退出，原 `F`、`intent`、设备和原因没有规定的恢复副本。最小修复是为本地 G9 拒绝直接保存这组未签名输入并报告路径，继续保留“零发送”的正确行为。[S2 本地 G9 拒绝](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1156) · [S2 草稿来源](~/gitclone/Deve-Notebook/docs/work/2-s2.md:420) · [ADR 0025 的写端保稿要求](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:172)

##### 其余需修订的 r4 差异

| 级别 | 位置、反例、影响与最小修复 |
|---|---|
| **SHOULD_FIX** | S1 把数据库文件探锁的任何失败都映射为 `LocksUnsupported`，四行后又承诺第二个 host 收到 `StoreLocked`。在支持锁且已有 writer 的文件上，竞争者在预检就返回，走不到后面的错误映射。应把锁冲突映射为 `StoreLocked`，把经回退仍不支持锁映射为 `LocksUnsupported`。现有 B6 测试直接调用 redb，未经过此预检。[S1 打开规则](~/gitclone/Deve-Notebook/docs/work/2-s1.md:32) · [B6 测试入口](~/gitclone/Deve-Notebook/crates/deve-proto-bench/tests/redb_lock.rs:28) · [redb 5.0.0 加锁源码](https://github.com/cberner/redb/blob/v5.0.0/src/tree_store/page_store/page_manager.rs#L752-L772) |
| **SHOULD_FIX** | 普通 open 只检查正式名存在，随后调用 `create_with_backend`。若 `ledger.redb` 已被截成零字节，redb 会先扩展文件、写新库头，应用随后才发现缺 `meta`。这会改变故障现场，也越过“只有 `init` 创建”的边界。持发布锁在同一 fd 上先拒绝零长度正式文件，测试应断言返回 `StoreCorrupt` 且大小仍为零。[S1 普通 open](~/gitclone/Deve-Notebook/docs/work/2-s1.md:29) · [redb builder](https://github.com/cberner/redb/blob/v5.0.0/src/db.rs#L2479-L2495) · [redb 初始化分支](https://github.com/cberner/redb/blob/v5.0.0/src/tree_store/page_store/page_manager.rs#L1176-L1195) |
| **SHOULD_FIX** | `.done` 发布后、`.req` 删除前停机，再执行 `list --status`，同一终局会触发第二次无覆盖发布。若中间恢复了 host 备份，崩溃表所说的“得到同一回执”也未必成立。应给已有 `.done` 规定四元组和回执指纹的复用检查，两文件并存时按当前 host 判决处理，并标明旧通知所属的判决。[出队步骤](~/gitclone/Deve-Notebook/docs/work/2-s2.md:337) · [崩溃与恢复两条规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:414) |
| **SHOULD_FIX** | `.done` 必须写原方法与目标，但 `.req` 对签名条目只保留规范帧和可选路径。设备 K 只有一项 grant G 时，相同 cut、intent、原因下，`revoke grant(G)` 与 `revoke device(K)` 可产生相同帧。代为出队的进程无法从帧恢复原目标是 G 还是 K。把原 CLI 方法与带类型的目标保存在 `.req` 的校验范围内即可。[条目字段](~/gitclone/Deve-Notebook/docs/work/2-s2.md:288) · [通知字段](~/gitclone/Deve-Notebook/docs/work/2-s2.md:345) · [目标定义](~/gitclone/Deve-Notebook/docs/work/2-s2.md:382) |
| **SHOULD_FIX** | S1 新增的“被唤醒的请求 op 列一次”对 `[P,P,X]` 有歧义。若旧 `P` 已 parked，两次 `P` 帧都返回 `duplicate`，`X` 才唤醒它。回执必须有三项 `[duplicate, duplicate, new]`，提交事件里 `P` 首次接纳一次。将“一次”限定为“每次帧出现各一项，唤醒不额外加项”。[S1 新句](~/gitclone/Deve-Notebook/docs/work/2-s1.md:86) · [S1 按出现次数存储](~/gitclone/Deve-Notebook/docs/work/2-s1.md:176) · [S2 逐帧规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:177) |
| **NICE_TO_HAVE** | 重建时与旧 generation 比较，能保证与可读取的上一代不同。只剩主表时，旧值所在的派生 `counters` 已不存在，无法执行这次比较，也无法严格证明所有旧 cursor 失效。应明确“旧值可读时排除该值，只剩主表时生成全新随机值”的保证范围。前缀和 Frontier 指纹仍可校验游标内容。[S1 重建](~/gitclone/Deve-Notebook/docs/work/2-s1.md:237) · [S2 游标承诺](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1005) · [计划的纯主表重建](~/gitclone/Deve-Notebook/docs/work/2.md:387) |
| **NICE_TO_HAVE** | S2 §1.12 仍把“仅匹配终局才能出队”引作现行计划，实际计划已列出 D51 的三种例外。r4 变更摘要也写“七个”，同表却列到 blocker 8。这会误导后续验收清单。把前者标为旧计划措辞，把后者改为八行。[S2 §1.12](~/gitclone/Deve-Notebook/docs/work/2-s2.md:548) · [现行计划](~/gitclone/Deve-Notebook/docs/work/2.md:322) · [r4 摘要](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1396) |

##### 第 5 节逐项判定

**原阻断表的 8 行**

| 原行 | r4 判定及位置 | 同一处涉及的上轮 `PARTLY` 项 |
|---|---|---|
| 945　重跑重复写 | **PARTLY**。同路径改指会要求确认。单次状态查询后立即重跑也有通知保护，但无关命令仍能提前消费通知。[S2 §1.8](~/gitclone/Deve-Notebook/docs/work/2-s2.md:374) | **#4、C16 均 PARTLY** |
| 946　首次创建恢复目录 | **RESOLVED**。在原例已有持久 state root 的条件下，创建者和接管者都须先同步它，才可使用 `journal/` 或 `rejected/`。[S2 目录规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:287) · [首次拒绝用例](~/gitclone/Deve-Notebook/docs/work/2-s2.md:516) | **C1 RESOLVED**。**#1 发布接管 RESOLVED**，包括下一行的开库窗口 |
| 947　普通 open 与发布竞态 | **RESOLVED**。正式名存在性检查、目录同步和实际 redb open 都在发布锁内。名字不存在就结束本次 open。[S1 §1](~/gitclone/Deve-Notebook/docs/work/2-s1.md:29) | **C6 RESOLVED** |
| 948　旁文件探锁 | **RESOLVED**，就原单 writer 反例。现在探测数据文件，redb 使用同一打开文件。竞争时的错误码另见上表。任一 savepoint restore 错误仍会丢弃事务并停机。[S1 数据文件](~/gitclone/Deve-Notebook/docs/work/2-s1.md:32) · [restore 错误](~/gitclone/Deve-Notebook/docs/work/2-s1.md:306) | **O（restore poison 与锁前置）、C20 均 RESOLVED** |
| 949　撤销 G9 与跨批 parents | **PARTLY**。从冻结 `r1` 复算，32,762 个父项的 body 为 1,048,558 字节，32,763 个为 **1,048,590**，正确地在签名前拒绝。正常连续运行的跨批父项已定，重启后仍可能认错链尾。[r1 原始夹具](~/gitclone/Deve-Notebook/docs/research/2026-11-24-b5-vectors/vectors.json:168) · [S2 §6.2](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1154) | **SF2 PARTLY** |
| 950　撤销 cut 文件串实例 | **PARTLY**。跨仓库、同仓库不同路径的命名碰撞已修，删除持锁并同步目录。同实例、同设备的原动作与批次身份仍不足。[S2 cut 文件](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1163) | — |
| 951　P6 无法构造 command claim | **RESOLVED**。多 op 命令验证终局原子性，多帧签名条目先产生 `waiting`，补依赖后再测终局。恢复断言按无记录、claim、终局三态区分。[P6 两组用例](~/gitclone/Deve-Notebook/docs/work/2.md:495) · [计划恢复规则](~/gitclone/Deve-Notebook/docs/work/2.md:324) | **J（crash 与 restore 三态）、C17 均 RESOLVED** |
| 952　`unplaced → TRASH` | **RESOLVED**。新增格明确返回 `TargetTrashed`。E12 的祖先恢复后入垃圾箱，纯文本 undo 的 `T₀ = T₁`，符合 D50 的两侧存活判据。[状态表](~/gitclone/Deve-Notebook/docs/work/2-s2.md:714) · [E12 验收例](~/gitclone/Deve-Notebook/docs/work/2-s2.md:868) | **SF1(e) RESOLVED**，同名 holder 部分见下表 |

**“其余发现”的 9 行**

| 原行 | r4 判定及位置 | 同一处涉及的上轮 `PARTLY` 项 |
|---|---|---|
| 958　孤儿顺序与锁交接 | **RESOLVED**。`list --status`、`abandon` 和恢复共用实例锁。检查结果随仍上锁的条目返回，删除前没有交接空窗。[实例锁](~/gitclone/Deve-Notebook/docs/work/2-s2.md:316) · [检查出口](~/gitclone/Deve-Notebook/docs/work/2-s2.md:364) | **J（孤儿恢复顺序）、C14、#3、C15 均 RESOLVED** |
| 959　Hunk 段界与锚 | **RESOLVED**，就字节歧义。`aXYb` 只能编码为一个侵入段、两个 run，detail 为 **424 字节**。`a🙂bc` 的两个存活目标也与 S2 示例相符。新布局的长度溢出见阻断项 3。[S1 两个向量](~/gitclone/Deve-Notebook/docs/work/2-s1.md:222) · [S2 示例](~/gitclone/Deve-Notebook/docs/work/2-s2.md:847) | **SF1(c) RESOLVED** |
| 960　占名节点与重合角色 | **RESOLVED**。列出所有 holder，按原始 ID 排序去重，`WouldCreateCycle(n,n)` 只列一个节点。[S1 节点布局](~/gitclone/Deve-Notebook/docs/work/2-s1.md:198) · [S2 create](~/gitclone/Deve-Notebook/docs/work/2-s2.md:768) | **SF1(e) RESOLVED** |
| 961　被唤醒的请求帧 | **PARTLY**。原例 `[P,X]` 的回执与事件已正确区分，`[P,P,X]` 仍需补足逐次出现的措辞。[S1 §2](~/gitclone/Deve-Notebook/docs/work/2-s1.md:86) | — |
| 962　P4 稳定码 | **RESOLVED**，规格层。实际 `decode()` 先核对卡内 repo，`restore()` 随后调用 `verify_pin()`。末级 symlink 的 `ELOOP`、FIFO 的文件类型检查和普通 I/O 也已分别指定。[S2 码表](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1298) · [纸卡实现](~/gitclone/Deve-Notebook/apps/deve/src/paper_card.rs:89) · [FIFO 检查](~/gitclone/Deve-Notebook/apps/deve/src/root_file.rs:427) · [Linux `open(2)`](https://man7.org/linux/man-pages/man2/open.2.html) | **C（P4 稳定码）RESOLVED** |
| 963　计划遗漏 D51 | **RESOLVED**。主数据清单已列 live claim 的 op ID，计划也列全三种显式放弃条件。新增冲突归档的崩溃问题见阻断项 2。[计划主数据](~/gitclone/Deve-Notebook/docs/work/2.md:37) · [出队条件](~/gitclone/Deve-Notebook/docs/work/2.md:322) | — |
| 964　损坏基本名后反复写 `.rej` | **RESOLVED**。先核验并复用已有后缀。原例已有合格 `-1.rej` 时不会生成 `-2.rej`。[S2 复用规则](~/gitclone/Deve-Notebook/docs/work/2-s2.md:354) | — |
| 965　过期 ref 与 generation | **PARTLY**。重注册上限已正确限定为 524,287 heads。已知上一代时会重抽，纯主表重建仍缺少比较值。[S2 ref 上限](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1095) · [S1 generation](~/gitclone/Deve-Notebook/docs/work/2-s1.md:243) | **N-a RESOLVED，N-d PARTLY** |
| 966　C3 与 C30 实证 | **NOT**，两项所需的实现证据均未补齐。规格已列出验收条件，代码现状见下节。[S1 唤醒验收](~/gitclone/Deve-Notebook/docs/work/2-s1.md:520) · [冷加载验收](~/gitclone/Deve-Notebook/docs/work/2-s1.md:528) | **C3 PARTLY，C30 仍为 NOT** |

##### Outside the delta

- **NEEDS_VERIFICATION — C3。** 当前 `Ledger::settle` 仍从 `BTreeSet<usize>` 弹出最小到达索引。当两个 op 争最后一个容量名额，到达顺序与 `OpId` 顺序相反时，两种调度可以选出不同胜者。按 S1 已列的独立工作项更新参考实现，并以两种到达顺序做差分。[参考队列](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:477) · [S1 验收](~/gitclone/Deve-Notebook/docs/work/2-s1.md:333)
- **NEEDS_VERIFICATION — C30。** 当前 B6 冷加载仍对每条历史记录调用 `text.apply`，不能据此证明零历史复验。验收仍需可信回放入口，以及 10³、10⁴、10⁵ 三档的热冷对照和下一次追加结果。[冷加载循环](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/store.rs:473) · [S1 冷加载指标](~/gitclone/Deve-Notebook/docs/work/2-s1.md:408)
- **SHOULD_FIX — P7 首次建立 state root 的前提。** r4 已修好持久根目录下首次创建 `journal/`、`rejected/` 的原例。现有 unlock 路径本身可以新建 `~/.deve`，对应 helper 没有同步其父目录。若 P7 接管这样一个新根，仅同步根内条目不能保证根名在断电后可达。P7 应在首次依赖该根前确立其父目录项已持久。[根目录调用](~/gitclone/Deve-Notebook/apps/deve/src/unlock.rs:19) · [目录创建实现](~/gitclone/Deve-Notebook/apps/deve/src/key_file.rs:105) · [Linux `fsync(2)`](https://man7.org/linux/man-pages/man2/fsync.2.html)

**验证边界。** 实际复算了第 5 节三条记录的长度和 SHA-256 指纹、`r1` 的 G9 临界值及 Hunk 长度下界。并发、断电和跨批反例均为规格允许的执行顺序推导。未运行 Rust 工作区测试、真实断电或挂载实验、P2/P4/P6/P7 端到端验收，也未对 r4 以外的文本作全面审计。

## 7. Sign-off

- **r5** (`14570df2d`, status lines `7337063ff`) answers section 6: its five blockers, its should-fix and nice rows, and the P7 note. Claude read the whole r5 delta and ran the mechanical checks (table columns, the code list, `git diff --check`).
- **The owner signed off S1 and S2 at r5** (D52, 2026-12-03), without a further review round. D52 lists what stays open.
