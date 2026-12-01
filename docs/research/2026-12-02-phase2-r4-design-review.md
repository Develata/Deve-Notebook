# Phase 2 plan r4: design review before batch 1 (2026-12-02)

- **Why.** D43 accepted plan r4 on condition of a design review before batch 1. The plan mixes authorship, so each model family reviewed what the other wrote (`codex-orchestration`).
- **Reviews:**
  - **Claude's parts:** `codex-reviewer` with `gpt-6.2-sol` at high, on commit `35c369986`. Verdict: **BLOCK** (3 blockers, 8 should-fix).
  - **The parts from Codex's design studies:** a fresh Opus reviewer, also on `35c369986`. Verdict: **PASS / no blocker** (6 should-fix, several nice-to-have).
- **Disposition:**
  - **Every finding is answered** in `docs/work/2.md`, under "Changes after the design review of r4".
  - **Claude verified** Codex's redb locking claim against the 5.0.0 source and CHANGELOG. 5.0.0 takes OFD byte-range locks, and architecture §5 is corrected.
  - **Claude verified** Opus's claims about redb's `ephemeral_savepoint` and `restore_savepoint` (`transactions.rs:1219`, `:1262`).
  - **Claude read** the brute-force check's output (`n7.log`).
- **Later rounds:**
  - The narrow re-review and two confirmations followed (sections 3–5). The last passed with no blocker on `52f7cbd4c`, which closes the design review.
  - Each blocker found was verified by Claude against the cited text and fixed. The fixes are in the plan's "Changes after the design review of r4".
- **Evidence kept:** `2026-12-02-phase2-r4-design-review/` holds the Opus reviewer's brute-force check of the reachability index, its two mutants, and the output log.
- **Paths:** home-directory and scratch paths are redacted.

## 1. Codex review of Claude's parts (verbatim)

**BLOCK。** 已核验 `main` 指向 `35c36998670041d081bf766868c25461a9014d36`，审查前后工作树均干净。r4 有三项应在 Batch 1 开始前解决的问题：真实 CLI 无法按现有计划证明 A1 的原请求重发，Q4 的创建键规则与 ADR 0024 的远程补交冲突，P4 的打开检查与 r4 的无根密钥重启要求冲突。

##### 阻塞项

1. **BLOCKER — A1 的崩溃测试可以通过，真实 CLI 仍可能重复写入。** P6 的脚本可以预先持有原请求 ID 和请求体，杀掉 host 后直接重发。P7 没有要求真实 CLI 在首次发送前保留可恢复的请求。反例是 `doc.create` 已提交、回复丢失，CLI 退出后再次运行生成新 ID，创建第二个文档。即便手工复用 ID，重新解析路径、别名或读取已变化的输入文件也会改变 Q4 的摘要。**最小修复**是在 S2 §1 定义首次发送前如何保留请求 ID 和已解析的规范化请求，以及重试如何绑定原数据库实例。在 P6/P7 用真实 CLI 验证提交后丢回复、重启客户端、路径或输入已变化时，仍能取回原回执且只有一次效果。恢复到缺少原事务的备份时，状态查询返回 `unknown`，单独验收。 [Q4](< ~/gitclone/Deve-Notebook/docs/work/2.md:94>) · [P6](<~/gitclone/Deve-Notebook/docs/work/2.md:345>) · [P7](<~/gitclone/Deve-Notebook/docs/work/2.md:365>) · [ADR 0024 决定 6](<~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:220>)

2. **BLOCKER — Q4 无条件使用会话设备键，会改变远程补交请求的身份。** Q4 把签名条目用于后续远程写入，同时规定两种写入都取当前会话的设备键。ADR 0024 允许已撤销的旧键通过交付专用调用补交，也允许通过获授权渠道转交旧条目。若旧键 `A` 创建的请求由新键 `B` 的会话转交，按 Q4 会查 `(RepoId, B, request_id)`，原回执在 `A` 的命名空间，可能再次结算或命中无关记录。**最小修复**是在 Q4 和 S2 §1 将会话取键限定为 Phase 2 本地入口。持久结算接口接收经过入口验证的原创建键。Phase 5 的远程入口从冻结的交付证明验证原创建键和结算 origin，Phase 6 客户端复用它。 [Q4](<~/gitclone/Deve-Notebook/docs/work/2.md:94>) · [ADR 0024 撤销后交付](<~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:150>) · [结算归属与回执匹配](<~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:211>)

3. **BLOCKER — P4 对根密钥的打开检查给出相互冲突的验收条件。** P4 要求打开时核对解密后的密钥，同时要求 host 离开根密钥仍能重启。Q5 明确 host 重启只检查公开材料。另一个恢复反例是独占创建最终密钥文件后、写完前进程被杀。重试按现文复用已存在的文件，又不得覆盖它，`init` 可能长期卡住。独占创建只原子化名字的占用。**最小修复**是将解密后的绑定检查明确放在 owner CLI 的创建、恢复及其重试路径上。host 打开时核对公开 descriptor 和固定的 `RepoId`。在 P4 单独规定完整密钥的原子发布、同一仓库的并发初始化、不同仓库竞争同一设备密钥，以及发布前后和首个 Grant 提交前后的 kill 用例。 [Q5](<~/gitclone/Deve-Notebook/docs/work/2.md:95>) · [P4 初始化](<~/gitclone/Deve-Notebook/docs/work/2.md:266>) · [P4 重启验收](<~/gitclone/Deve-Notebook/docs/work/2.md:300>) · [Rust `OpenOptions::create_new`](https://doc.rust-lang.org/std/fs/struct.OpenOptions.html#method.create_new)

##### 应修项

- **SHOULD_FIX — S1/P6 缺少拒绝回执的持久化验收。** 当前事务和发回执的明确要求落在 `committed` 和成功回复上。若先发 `rejected` 再写拒绝记录，进程死亡后，同一请求可以重判，后续依赖该条目的请求也可能从应拒绝变成 `waiting`。在 S1 明列 `rejected` 回执及其 OpId 证据同事务落盘后才能发送，并加拒绝后崩溃、重发和依赖用例。提交前的屏障应断言当时无记录、重发后只有一次结算。提交后的两道屏障再比较原回执。 [S1](<~/gitclone/Deve-Notebook/docs/work/2.md:150>) · [P6](<~/gitclone/Deve-Notebook/docs/work/2.md:345>) · [ADR 0024](<~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:196>) · [redb `Durability::Immediate`](https://docs.rs/redb/5.0.0/redb/enum.Durability.html#variant.Immediate)
- **SHOULD_FIX — P4 的设备恢复缺少首条 Grant 的可达路径。** 同 UID 只能确定本机账户。现文没有交代第二个测试设备如何绑定自己的创建键，也没有指定唯一旧设备丢失或被吊销时，未获授权的新设备如何递交有效的根签 Grant。测试可借用 host 已授权会话通过，而实际恢复仍卡住。S2 §1 应区分本地连接身份、普通命令的设备授权和根签治理条目的准入，并验收没有任何有效设备 Grant 时的恢复。 [Q6](<~/gitclone/Deve-Notebook/docs/work/2.md:103>) · [P4](<~/gitclone/Deve-Notebook/docs/work/2.md:276>) · [B5 签名者表](<~/gitclone/Deve-Notebook/docs/work/1b-b5.md:288>)
- **SHOULD_FIX — A3 的观测项未落到验收，P2 还残留候选索引专属阈值。** P2 要测三档历史长度的重验计数，P5 只写“through the engine”。两处都未要求输出同档追加时延。若 P1 选了 fallback，P2 仍无条件引用候选方案的四行阈值。将阈值验收绑定 S1 最终选型，并在固定追加形状下记录各档暖载、冷载的历史重验计数和追加时延。时延保持观测项。 [路线图 A3](<~/gitclone/Deve-Notebook/docs/roadmap.md:55>) · [P2](<~/gitclone/Deve-Notebook/docs/work/2.md:254>) · [P5](<~/gitclone/Deve-Notebook/docs/work/2.md:334>)
- **SHOULD_FIX — S2 的读侧交接和资源承诺缺少可执行用例。** 消息限额下仍可累积任意多页快照。慢订阅者停在信用窗口的测试也可以在快照与订阅注册间漏掉一次提交时通过。S2 应落实 ADR 决定 3 对接收队列、缓存、快照解码总量和单次组装的约束。P6 增加快照交接时提交、断线后从最后已应用位置恢复，以及无效游标重新取快照的用例。 [S2](<~/gitclone/Deve-Notebook/docs/work/2.md:208>) · [P6](<~/gitclone/Deve-Notebook/docs/work/2.md:358>) · [ADR 0024 决定 3](<~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:68>)
- **SHOULD_FIX — A4 尚未划清共享命令和 CLI 专用步骤。** S2 把 `init`、`grant`、`revoke` 列入同一清单，P7 只比较“共享命令”。若实现者把三者整体排除，根签条目的稳定错误码就可以避开对照。若把 `init` 的根密钥创建算成 host 请求，又会破坏 Q5 的进程边界。S2 为命令表标出执行边界，根签操作在签名条目提交处比较，回执内的稳定失败码也纳入 A4。 [Q1](<~/gitclone/Deve-Notebook/docs/work/2.md:91>) · [S2 命令表](<~/gitclone/Deve-Notebook/docs/work/2.md:214>) · [P7](<~/gitclone/Deve-Notebook/docs/work/2.md:374>)
- **SHOULD_FIX — 写明批内交接和 P6 的实际锁边界。** Batch 1 的顺序基本成立。S2 §1 应先完成本地身份与重试定义，再冻结 S1 持久接口。Batch 3 的 host 集成验收依赖 P5 的引擎，P8 的证据签收依赖 P7。Q10 可直接依赖 redb `ExclusiveWriter` 的排他打开结果。架构 §5 对 redb 5.0.0 常规锁路径的 `flock` 描述已过时，固定版本走 byte-range locking。P6 补同一文件经不同路径进入、同 `RepoId` 的两份数据库、锁已取得但端点未就绪三个用例，能区分排他打开与端点归属。 [批次表](<~/gitclone/Deve-Notebook/docs/work/2.md:114>) · [P6](<~/gitclone/Deve-Notebook/docs/work/2.md:338>) · [架构 §5](<~/gitclone/Deve-Notebook/docs/architecture.md:84>) · [redb 5.0.0 变更记录](https://docs.rs/crate/redb/latest/source/CHANGELOG.md)
- **SHOULD_FIX — B6 的两个后续事项可能被过早关闭。** P0 应把原反例明确写成 C2 上删除最老存活字符、在位置 0 连插、再 Undo 那次删除，并保留 `k=0` 对照及重建计数；否则简单的连续头插足以得出无效的阴性结果。Q11 放弃的是可选原型 `hostdare-e` 跑分。B6 另列真实 host 在容器和服务器上的尾延迟调查。P6 应写明在容器内测什么，以及真实服务器证据归哪个阶段。 [P0](<~/gitclone/Deve-Notebook/docs/work/2.md:126>) · [原反例源码](<~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/b3/old_text.rs:6>) · [B6 后续事项](<~/gitclone/Deve-Notebook/docs/work/1b-b6.md:359>)
- **SHOULD_FIX — P8 的退役清单已补齐，S14 的可执行验收仍缺。** P8 指向一个 `STORE-005` 的投影部分，实际条目验证账本重建、顺序和格式。watcher 从 `STORE-007` 开始。Q13 的文件导出也应测试拒绝覆盖已有目标，否则把输出指向数据库文件就能破坏只读承诺。最小修复是纠正旧条目映射，给每个实施工作项补可运行的验收入口，在 P7 验证 checkout 输出及源账本不变，再由 P8 汇总证据。 [P8](<~/gitclone/Deve-Notebook/docs/work/2.md:384>) · [STORE-005](<~/gitclone/Deve-Notebook/docs/acceptance-cases/07_storage_repo.md:59>) · [Q13](<~/gitclone/Deve-Notebook/docs/work/2.md:110>) · [D19](<~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:24>)
- **SHOULD_FIX — r4 有会误导执行者的残留文字。** Q5 后的六行旧段落打断 GFM 决策表，Q1 仍称 L1 待定，范围列表把 WebSocket 整体列为后置。删除游离的旧段落，将 Q1 标为 D43 已接受的收窄版本，并把后置范围写为远程 WSS。 [决策表](<~/gitclone/Deve-Notebook/docs/work/2.md:85>) · [游离段落](<~/gitclone/Deve-Notebook/docs/work/2.md:96>) · [范围](<~/gitclone/Deve-Notebook/docs/work/2.md:42>) · [D43](<~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:44>) · [GFM 表格规则](https://github.github.com/gfm/#tables-extension-)

**NEEDS_VERIFICATION — 本地 WebSocket 的取舍可以保留。** 固定版 `tokio-tungstenite` 的握手接受通用异步流，支持在同一会话实现下接 Unix socket，符合 ADR 0024 决定 2 的协议复用目标。Apple 和 Rust 源码也支持当前 Rust 路径 API 的 macOS 103 字节边界。P6 仍需给出 macOS/Linux 的真实端点竞争、peer UID 拒绝和固定版本混载证据。跨 UID 用例应确保至少有一例真正进入 peer-credential 检查，单靠 `0700` 拒绝只能验证目录权限。P8 的轻客户端也仍需用独立 Cargo 调用证明依赖树。 [Q7](<~/gitclone/Deve-Notebook/docs/work/2.md:104>) · [tokio-tungstenite v0.30.0 源码](https://raw.githubusercontent.com/snapview/tokio-tungstenite/v0.30.0/src/lib.rs) · [Apple `sockaddr_un`](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/sys/un.h) · [Rust 路径检查](https://doc.rust-lang.org/src/std/os/unix/net/addr.rs.html#25-53) · [Tokio `peer_cred`](https://docs.rs/tokio/latest/tokio/net/struct.UnixStream.html#method.peer_cred) · [Cargo feature 解析](https://doc.rust-lang.org/cargo/reference/resolver.html#features)

**r1 复核。** B3 草稿保全、B4 主数据及重建、B5 当前治理状态拒签、S8 的 A2 竞态用例、S9 的持久账本差分覆盖均保留。B1 的唤醒分账保留，A3 仍缺上述验收。B2 的整条试判、零部分落账和拒绝证据均保留，创建键规则与耐久验收须修。B6 被 r4 的打开检查冲突重新打开。S7 的崩溃屏障、S8 的 A4 共享命令对照、S10 的签发记录后置、S11 的首批顺序、S12 的同 UID 信任和订阅恢复方向、S13 的缓存预算与尾延迟记录、S14 的退役清单都有落点，剩余缺口已逐项列出。**A2 已有可执行的端到端路径。A1、A3、A4 仍需收紧验收。** [r1 评审记录](<~/gitclone/Deve-Notebook/docs/research/2026-12-02-phase2-plan-codex-review.md:18>) · [r2 回应表](<~/gitclone/Deve-Notebook/docs/work/2.md:427>)

**未覆盖**　按指定边界，仅核对了 Codex 作者部分与计划其他条款的衔接。未跑构建、B6 基准、真实 kill、断电或双平台 IPC 测试。未复验冻结编码和签名向量。附件副本未核对，审查以指定提交中的仓库文件为准。

**BLOCK**

## 2. Opus review of the Codex-designed parts (verbatim)

I reviewed commit 35c369986 and found no blocker. There are six SHOULD_FIX findings. The most urgent is the reachability fallback: it is not exact as written, and the plan commits to it before P1 runs.

**Scope note.** While I was reviewing, `docs/work/2.md` and `docs/architecture.md` gained uncommitted edits. I did not make them. I reviewed the commit only, and every `2.md:N` below is a line in the committed file (copy at `2026-12-02-phase2-r4-design-review/plan-35c3699.md`). Where the uncommitted edit already touches a finding, I say so.

##### Scripts run (verified)

- **`2026-12-02-phase2-r4-design-review/reach_check.rs`** — a brute-force check of S1's chain index against DFS ancestry. **All checks passed.**
  - **Six vertices, exhaustive:** all 32,768 DAGs on six vertices, and every chain assignment, 1,244,160 in all (each op either extends any chain whose current tail is a direct dependency, or starts a new chain). It checked:
    - the prefix invariant;
    - `g ∈ ledger_past(o)` by one probe per direct dependency (44.8M checks);
    - revocations by the first revoking position per chain, for every set of revoking ops (955.5M);
    - anchors in D36 order (`NotInPast`, then `NotAntichain`) for every frontier (477.8M);
    - a flat step-row representation.
  - **Seven vertices:** all 2,097,152 DAGs and 232,882,176 assignments, for the invariant, membership and step rows.
  - **Random histories:** 20,000 random histories of up to 64 ops with both dependency kinds. The `ledger_past` and `replay_past` indexes agreed with DFS on 57.6M checks, including 4.7M pairs of the `rvL` shape (in `ledger_past` but not in `replay_past`).
  - **Codex's lost check reproduced:** Codex's per-DAG counts, 36 ancestry checks and 384 anchor checks per DAG, match this check. It also covers every assignment, not one per DAG.
  - **Output:** `2026-12-02-phase2-r4-design-review/n7.log`.
- **`2026-12-02-phase2-r4-design-review/mutant_tail.rs`** — lets an op extend any chain's tail. It fails the prefix invariant at four vertices, so the check can catch errors.
- **`2026-12-02-phase2-r4-design-review/mutant_last_revocation.rs`** — uses the last revoking position per chain instead of the first. It fails the revocation check.
- **Not tested by these scripts:** the step-row check covers only the flat representation. The plan's "persistent sparse table, shared at forks" (`2.md:167`) is not specified closely enough to test. The rows-per-op output is not cost evidence.

##### Findings

###### 1. SHOULD_FIX (amend before P1 runs): the fallback cannot answer B5 exactly as written (inferred, hand-built histories)

- **Location:** `2.md:174–178`.
- **Assumed reading:** "per document" means reachability inside one DAG.
- **Each need the task names:**
  - **Document creation through a grant** (`t7`, `1b-b5.md:519`). `t7` reaches `m7` only through `g8`. The governance index holds only grants and revocations, and `m7` is a tree op. Only a per-op frontier of tree ops, carried across both dependency sets, can answer it.
  - **`NotAGrant` versus `GrantNotInPast`** (`ng`, `1b-b5.md:515`). Here the `grant` field names the tree op `c0`, so step 1 needs `c0 ∈ ledger_past(o)`. The governance index cannot answer this, and the fallback offers general reachability only "for anchors and document creation". A governance-only lookup would answer `GrantNotInPast` where the reference says `NotAGrant`.
  - **Cross-document anchors.**
    - History H1: `x1` is in doc X. `y1` is in doc Y, with `auth_deps` {`x1`, Y's creating move}. Anchor `A` has `auth_deps` {`y1`} and frontier {`x1`}, and is admitted.
    - History H2 is the same except that `y1` does not name `x1`. `A` is then `NotInPast`.
    - The governance frontier, the governance chains and each document's own-DAG reachability are identical in H1 and H2. Telling them apart needs either a walk across documents, unbounded with history, or per-op frontiers for every DAG reached.
  - **`replay_past` for `Revert` targets and tree moves:** answerable by a per-DAG own-parent index.
- **Impact:**
  - An exact fallback is per-op, per-DAG general reachability. That is the same width the candidate's criterion bounds. A repository-wide anchor, whose frontier is every document's head, has a past that spans every DAG.
  - The switch criterion (`2.md:178`) sends S1 to the fallback without any test of the fallback itself.
  - The criterion measures averages only, on spike 2, which has no anchors.
  - Its "fixed chain-count growth" is undefined.
  - P1 checks fallback queries against DFS (`2.md:138–141`), so an inexact fallback would be caught rather than adopted silently.
- **Repair:**
  - Define the fallback exactly, with its own criterion.
  - Add repository-wide anchors and cross-document `auth_deps` to P1's input.
  - Record the maximum rows per op, not only the mean.
  - Define chain-count growth.
  - Name the owner decision if both designs fail.

###### 2. SHOULD_FIX: a failed commit can leak uncommitted state or lose committed state (inferred; redb behaviour verified)

- **Location:** `2.md:180–186`.
- **Mechanism:**
  - The one-op path applies the op straight to the live replica. "Nothing needs undoing" covers only `apply` errors.
  - **Commit fails:** the live replica and its viewer still hold the uncommitted op. In redb 5.0.0 any I/O error forces a reopen (`StorageError::PreviousIo`).
  - **Commit outcome unknown, later found committed:** the discarded clone or replica lacks committed ops. Its events were never sent, because events go out only after a commit. Subscribers miss them, contrary to `2.md:213`, and later commands are built on stale state.
  - P5 (`2.md:331–333`) checks for leaks only, not for missed events.
  - Reopening inside the same process also drops redb's `flock` (architecture §5), so an auto-spawned host can take the lock in that window.
- **Repair:** on any commit error, either:
  - drop every replica, viewer and cache the request touched, and after the reopen publish the committed request's events or force subscribers to take a new snapshot; or
  - exit the host, as B6 did (`1b-b6.md:98`), and recover through auto-spawn and the request record.

  Either way, add a test for missed events.

###### 3. SHOULD_FIX: the isolation rule lists replica cases, not the state a trial changes (inferred)

- **Mechanism:**
  - Stages 7–12 also change:
    - the chain tails and rows of both indexes, and the first-revoking-position records;
    - the held-document set (`ledger.rs` `Replicas.held`);
    - the reverse index of waiting ops, the revocation index and the retained levels (`state.rs` S4–S6).
  - ADR 0024 decision 6 records the digest and result "in the same transaction as any ops". If the receipt of a `waiting` or `rejected` request is written in the trial's own write transaction, the trial's rows commit with it.
  - If any of this is cached in memory, it leaks into the next command. For example, a revocation of the host's own grant, admitted on trial inside a failed signed entry, makes S2's signing check (`2.md:234–236`) refuse later commands.
- **Repair:**
  - S1 states one rule: trial effects live in clones that are discarded, or in a write transaction restored to an ephemeral savepoint taken before the trial. redb 5.0.0 has `ephemeral_savepoint` and `restore_savepoint` (`transactions.rs:1219/1262`) in single-writer mode. The record is written only after that restore.
  - In-memory caches are versioned with the trial, or rebuilt.
  - P5 adds a failed request that contains a revocation, followed by a command.

###### 4. SHOULD_FIX: Q9's "ambiguous drafts" is undefined (inferred; `similar`'s tie-break not checked)

- **Location:** `2.md:106`.
- **Mechanism:**
  - A diff alternative exists whenever a deleted or inserted run can slide over repeated characters. Deleting the line `y\n` from `x\ny\nz\n` removes either (`y`, `\n₂`) or (`\n₁`, `y`).
  - Read literally, "ambiguous about which IDs change" makes almost every line edit ambiguous, regardless of the current version C. Any stale whole-content edit would then be refused, which contradicts "no overlap: concurrent changes merge".
  - If the implementation trusts the diff's choice instead, the result depends on a tie-break. Example: B = `aa`, a concurrent `X` between the two `a`s, draft `a`. The result is `Xa` or `aX`, and both pass the ID-run check.
- **Repair:**
  - Compute each hunk's slide range.
  - Refuse only when a change between the base B and the current version C falls within or next to that range; otherwise pick a canonical slide.
  - Add test vectors.

###### 5. SHOULD_FIX: the 2 MiB outbound limit is justified only for base64 frames (inferred from JSON escaping)

- **Location:** `2.md:104`.
- **Mechanism:**
  - G9 allows about 1 MiB of any UTF-8 text in an Insert.
  - JSON escapes U+0000–U+001F to 6 bytes each, and `"` and `\` to 2 bytes. So the event, history entry or snapshot page carrying that text can exceed 2 MiB.
  - Multipart is specified for writes only.
  - A credit window smaller than one event stalls delivery.
- **Repair:**
  - Split one op's text across events and pages, with character IDs run-length encoded.
  - Make the credit window at least one maximum message.
  - Test with 1 MiB of U+0001.

###### 6. SHOULD_FIX: the Q5 row is broken in the accepted commit (verified)

- **Location:** `2.md:96–102`.
- **Mechanism:**
  - Leftover r3 fragments sit after the Q5 row, outside the table, ending in a second `| P4 |` cell.
  - They repeat the issuance record and give a different list of alternatives (an Argon2id envelope, "about 128 MiB").
- **Impact:** the accepted record is ambiguous about which Q5 text governs.
- **Repair:** delete those lines. The uncommitted working-tree edit removes them.

###### Shorter items

- **NICE_TO_HAVE (verified in code):** one error code for "wrong passphrase" and "damaged ciphertext" throws away a signal `age` provides.
  - `InvalidMac` (`keys.rs:38`) and a payload decryption error (`primitives/stream.rs:208`) can occur only after the file key has been unwrapped, so the passphrase was right. Only `DecryptionFailed` means a wrong passphrase or a damaged stanza.
  - Keep that as one code, and give "passphrase correct, file damaged" its own.
  - Add the missing loss case "file and passphrase both exposed", which is the same as a copied card.
- **NICE_TO_HAVE:**
  - "Unlocks are serialized" needs a lock across processes.
  - The error for a file at `logN = 18` should name the explicit option. Go `age -p` always writes 18 (verified: `scrypt.go:46`, `cmd/age/age.go:411`).
  - `age` 0.13.0 now exists; the plan pins 0.12.1.
- **NICE_TO_HAVE:**
  - Pin the "persistent sparse table" to a balanced persistent map, so probes stay O(d·log k). A layout with inheritance pointers grows with how deeply forks nest.
  - The revocation query costs O(d·r), where r is the number of chains holding a revocation of g. That is bounded by owner actions, not by history; the plan should say so.
- **NICE_TO_HAVE:** the tree replica is always "large", so every failed multi-op request containing a `Move` forces a rebuild of the whole tree. Measure that cost.
- **NICE_TO_HAVE:** fix the order of woken ops relative to the request's own ops. Beyond the replica limits, a woken op that holds document X before a request op in X is judged turns the receipt from `committed` into `rejected`.
- **NICE_TO_HAVE (Q9):**
  - Deleting a region that was already partly deleted concurrently, or inserting next to a neighbour that was merely deleted (including at the start and end), is refused. Relaxing this needs placement against deleted characters, so record it as a deliberate limit.
  - For a replace, an insertion just outside the run is not checked, while two insertions into one gap conflict. The two rules are inconsistent.
  - The base must be a version contained in the current view.
- **NICE_TO_HAVE:** Q9 refuses the whole command, while architecture §6 says non-overlapping parts merge automatically and only overlapping parts are redone. Say which governs.
- **NEEDS_VERIFICATION (S2):**
  - A stale edit to a document that was moved to `TRASH` in the meantime commits silently, since B5 rule 3 needs only the creating move.
  - The plan does not say whether Q9 applies to stale undo or redo commands.
- **NICE_TO_HAVE (Q7):**
  - The profile does not say what happens to a side-effecting call sent without an `id`; the server must not reply to such a call (JSON-RPC spec, verified).
  - It does not handle two in-flight calls with the same ID.
  - Forbidding non-empty batches departs from JSON-RPC §6; that is acceptable for a profile, but say so.
  - `tungstenite` 0.30.0 reserves the whole frame right after reading its header (`frame/mod.rs:191`, verified), and the stream API cannot step in between. Admission therefore needs a worst-case reservation per connection plus a read deadline. Codex proposed the deadline; the plan dropped it.
- **Verified as stated:** the largest frame is 1,398,192 bytes in base64; `[]` gets one `-32600` with `id` null (spec text); macOS `sun_path` is 104 bytes, so 103 characters (xnu `un.h:79`); `bip39` 3.0.0 and `tungstenite` 0.30.0 exist on crates.io.

##### Not covered

- S2 §1 and the other parts Claude wrote.
- P0, and P4's ordering of `init`.
- Codex's estimate of 22 rows per op, and all memory measurements.
- The shared representation of the index tables.
- Eg-walker's placement of concurrent inserts; any Q9 result that depends on it is inferred.
- BIP-39 vectors, and the `bip39` 3.0.0 API with default features off.
- Windows.
- ADR 0025, only skimmed.

**PASS / no blocker.** Finding 1 should be amended before P1 runs, because the switch criterion is fixed in advance.

## 3. Narrow re-review of the fixes, `35c369986..a24a6f803` (Codex `gpt-6.2-sol`, high): BLOCK (verbatim)

**BLOCK。** 已核对 `main@a24a6f803`、指定 Git diff 和附件副本。B2、B3 已解决，B1 仍有 A1 反例。新增的唤醒顺序还会让本可结算的请求一直返回 `waiting`。

###### 前轮阻塞项

- **BLOCKER · B1 PARTIAL** — [S2 请求日志](docs/work/2.md#L234-L239)保存了数据库实例、请求 ID 和规范化字节，[P6](docs/work/2.md#L406-L411)也加入了真实 CLI 重启用例。但[去重键](docs/work/2.md#L94)还包含创建设备键。请求在键 A 下提交、丢回复，重启后会话绑定到 B，即使重发相同字节也会查错命名空间，可能再次执行。最小修复是持久化原创建键，重发前验证实例和会话绑定，无法恢复绑定时保留条目。只有匹配原键、请求 ID 和摘要的终态回执才可清除条目。P6 加入换键重连用例。 [ADR 0024 决定 6](docs/adr/0024-remote-client-mode.md#L211-L226)
- **B2 RESOLVED** — [Q4](docs/work/2.md#L94)将本机会话取键限定在 Phase 2。本地之外的入口从冻结交付证明取原创建键及结算 origin，转交旧键条目仍落在原命名空间。 [ADR 0024 决定 4、6](docs/adr/0024-remote-client-mode.md#L150-L156) · [结算归属](docs/adr/0024-remote-client-mode.md#L211-L217)
- **B3 RESOLVED** — [P4](docs/work/2.md#L320-L328)把解密核对放在 owner CLI 的创建、恢复和重试路径，host 打开时校验公开 descriptor 与固定的 `RepoId`。密钥文件先完整写入并同步，再无替换发布。计划也覆盖了两类初始化竞争和首个 Grant 提交前后的 kill 边界。

###### 增量发现

- **BLOCKER** — [S1 唤醒顺序](docs/work/2.md#L195-L207)。已 parked 的 `P` 等待 `A`，原子请求 `[A, B]` 中 `B` 又依赖 `P`。按新增顺序，试判 `B` 时 `P` 仍未被唤醒，请求返回 `waiting` 并回滚 `A`，原样重发会重复这一结果。B5 在 `A` 接纳后会重判 `P`，合法的 `P` 本可满足 `B`。最小修复是在私有 trial 内先处理后续请求 op 所需的因果唤醒，整体失败时一并回滚，并加入此向量。 [B5 §A.7](docs/work/1b-b5.md#L224-L243) · [ADR 0024 决定 6](docs/adr/0024-remote-client-mode.md#L196-L210)
- **SHOULD_FIX** — [S1 savepoint](docs/work/2.md#L207)在 `ExclusiveWriter` 可用。redb 5.0.0 要求先取 savepoint，再打开任何数据表，即使开表只是查去重记录。`MultiWriter` 禁用 ephemeral savepoint，`restore_savepoint(&mut self, …)` 中途失败会毒化事务。写明顺序和失败路径，释放表句柄后再恢复，恢复成功后才可写拒绝回执。 [redb `transactions.rs:1207–1265`](https://github.com/cberner/redb/blob/v5.0.0/src/transactions.rs#L1207-L1265)
- **SHOULD_FIX** — [S1 停机规则](docs/work/2.md#L208-L212)与 A1、订阅恢复方向相容。redb 的提交调用报错时，事务可能已经完整耐久化。[P5](docs/work/2.md#L383-L388)却把停机用例列在“同一个存活 host”下，且一次注错可以只覆盖回滚分支。把用例移到 P6，分别注入未耐久和已耐久后报错，断言旧 host 不发终态回执或事件，真实 CLI 重发只产生一次效果，旧游标能补回已提交事件。若只能重取快照，保证应表述为恢复到已提交视图。 [redb `transactions.rs:1644–1659`](https://github.com/cberner/redb/blob/v5.0.0/src/transactions.rs#L1644-L1659) · [ADR 0024 决定 3](docs/adr/0024-remote-client-mode.md#L68-L85)
- **SHOULD_FIX** — [Q6 与 S2 身份绑定](docs/work/2.md#L227-L233)。挑战证明另一设备键的持有，与同 UID 信任模型相容。边界在于 Q4 的普通命令由 host 键签名，若采用另一设备的 Grant，B5 会返回 `SignerMismatch`。将普通命令限定为 host 自有键绑定，另一键走 P4 的客户端签名路径。根签名只免除会话设备 Grant 要求，仍须走完整 B5 校验，例如根签但引用非 Grant 的 `Revocation` 必须拒绝。挑战消息应绑定独立用途、`RepoId` 和本次会话的新鲜挑战。 [Q6](docs/work/2.md#L96) · [B5 §B.1、§B.4](docs/work/1b-b5.md#L288-L296) · [签名者检查](docs/work/1b-b5.md#L369-L379) · [ADR 0024 决定 4](docs/adr/0024-remote-client-mode.md#L88-L99)
- **SHOULD_FIX** — [S1 索引验收](docs/work/2.md#L157-L181)。一个根有 \(m\) 个直接子节点时，按当前扩链规则至少需要 \(m\) 条链，按分叉顶点计却只有一个分叉点。另有“probe 数与历史无关”和 `O(d log k)` 两种口径。按根和额外分支计数，并区分逻辑查询次数、底层索引访问次数和 A3 的历史重验数，否则 P1 可能按不同口径淘汰同一候选。
- **SHOULD_FIX** — [架构 §5](docs/architecture.md#L84)已修正常规锁机制，还需限定精确表述。Linux/macOS 的原生路径用 `F_OFD_SETLK`，Windows 用 `LockFileEx`。可写 `ExclusiveWriter` 分三段加锁，留出后端保留字节，锁冲突映射为 `DatabaseAlreadyOpen`。范围锁返回 `Unsupported` 时才尝试整文件回退。Linux 另有一次短暂的 `File::try_lock` 旧版兼容探测，两种锁都不支持时源码甚至允许无锁打开。最小修复是说明这些边界，并把 Q10 的独占保证限定在支持锁的文件系统上。双进程测试验证的是排他打开及释放后的重开。 [range_lock.rs:161–196、334–429](https://github.com/cberner/redb/blob/v5.0.0/src/tree_store/page_store/file_backend/range_lock.rs#L334-L429) · [optimized.rs:81–120、216–229](https://github.com/cberner/redb/blob/v5.0.0/src/tree_store/page_store/file_backend/optimized.rs#L81-L120) · [page_manager.rs:712–775](https://github.com/cberner/redb/blob/v5.0.0/src/tree_store/page_store/page_manager.rs#L712-L775) · [CHANGELOG.md:60–66](https://github.com/cberner/redb/blob/v5.0.0/CHANGELOG.md#L60-L66) · [双进程测试](crates/deve-proto-bench/tests/redb_lock.rs#L50-L63)

###### 前轮 SHOULD_FIX 复验

| 结果 | 条目 |
|---|---|
| 已覆盖 | 拒绝回执耐久化及依赖用例、A3 冷暖追加观测与阈值、读侧限额和交接、批次交接和 P6 锁用例、B6 反例和尾延迟归属、P8 映射与 checkout 验收。 [S1](docs/work/2.md#L147-L151) · [P2](docs/work/2.md#L301-L308) · [P6](docs/work/2.md#L419-L427) · [P7/P8](docs/work/2.md#L445-L465) |
| 部分覆盖 | 无有效设备 Grant 时的恢复已加用例，签名边界见上。A4 已要求比较 H/E 和回执内错误码，但清单还未逐项标 H/E/L。Q1 和远程 WSS 范围已修，Q5 的旧文仍粘在 `\| P4 \|` 之后，且 P4 错误码仍与 Q5 的两类解密错误冲突。最小修复是补齐标注、删掉尾部旧文，并让 P4 按 Q5 分别验收。 [Q5](docs/work/2.md#L95) · [S2 命令表](docs/work/2.md#L254-L267) · [P4 错误码](docs/work/2.md#L336-L340) · [age 0.12.1 错误类型](https://docs.rs/age/0.12.1/age/enum.DecryptError.html) |

**NEEDS_VERIFICATION** — 本次只读复审未运行构建、真实 CLI/host 崩溃注入、双平台 IPC 或锁测试，也未重跑索引穷举、性能基准或验证断电恢复。范围限于指定 diff 及其与所列契约的衔接。

**BLOCK**

## 4. Confirmation of the blocker fixes, `a24a6f803..10851d850` (Codex `gpt-6.2-sol`, medium): BLOCK (verbatim)

1. **B1 — RESOLVED。** CLI journal 持久化原 creating key，重发前核对数据库实例与会话绑定。换钥后若无法恢复原绑定，条目保留，重发停止。终态回执也须匹配原 key、请求 ID 和摘要，符合 ADR 0024 决议 6 的去重约定。[S2 §1](~/gitclone/Deve-Notebook/docs/work/2.md:250) · [ADR 0024](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:218)

2. **唤醒 — NOT RESOLVED。BLOCKER** — S1 的提前唤醒修复了原 `[A, B]` 案例。容量以内，只要提交前排空延后队列，B5 的最终状态与重评顺序无关。容量边界上，设文档 X 只余一个字符额度，`B` 和等待 `A` 的 `P` 各写一个字符，且 `B` 不依赖 `P`。按参考账本逐操作跑定点，`A` 先唤醒 `P`，随后 `B` 被 hold，整单拒绝。新规则让 `B` 先占额度，整单可提交。A.7 允许不同到达顺序产生不同结果，这里却是同一输入顺序下调度策略改变了终态回执。最小修复是每步跑完定点。若要优先保障请求内操作，须明确并批准批次调度语义。[S1](~/gitclone/Deve-Notebook/docs/work/2.md:202) · [B5 A.7](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:241) · [参考账本](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:436)

3. **新增 BLOCKER** — P1 的链数验收公式会误判合法合流。按 `x,y,u,v` 插入，`x,y` 为根，`u` 依赖 `x`，`v` 依赖 `x,y`。`u` 延长 `x` 的链，`v` 延长 `y` 的链，实际是两条。按新增的 `m−1` 规则，`x` 有两个子节点，会多算一条。按实际选中的续链接计数 `k = 节点数 − 续链接数` 即可。另核对了 redb 5.0.0 的 savepoint 前置条件，与修订一致。[S1 验收条件](~/gitclone/Deve-Notebook/docs/work/2.md:178) · [redb 官方 API](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.ephemeral_savepoint)

BLOCK

## 5. Confirmation, `10851d850..52f7cbd4c` (Codex `gpt-6.2-sol`, medium): PASS / no blocker (verbatim)

1. Finding 1: **RESOLVED**。每个请求 op 判定后，试算先按参考 `settle` 的到达顺序跑完整不动点，再判定下一 op。被唤醒的请求外 op 可以先占容量，并通过请求内 op 的结果影响回执，符合 B5 A.7 / G10。`waiting` 和 `rejected` 都回滚整个试算，符合 ADR 0024 决策 6。[试算规则](~/gitclone/Deve-Notebook/docs/work/2.md:204) · [参考实现](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:477) · [Rust `pop_first`]​(https://doc.rust-lang.org/stable/std/collections/struct.BTreeSet.html#method.pop_first) · [B5 A.7](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:243) · [ADR 0024](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:206)
2. Finding 2: **RESOLVED**。每个 admitted op 要么新开一条链，要么延长一条链。`k = admitted ops − 实际延长次数` 按索引实际选择计数，因此合并子节点延长任一父节点的链时都只扣一次。[链数公式](~/gitclone/Deve-Notebook/docs/work/2.md:180)
3. 未发现此 diff 引入的新阻塞。本次仅核对设计文本与参考实现，未运行 Phase 2 的实现或验收测试。

PASS / no blocker
