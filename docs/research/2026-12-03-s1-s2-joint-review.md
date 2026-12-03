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
