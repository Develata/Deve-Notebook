# Phase 2 plan r1: cross-model review (2026-12-02)

- **Scope:** `docs/work/2.md` r1, at commit `e29a063de`. The plan was written by Claude (Opus).
- **Reviewer:** Codex CLI, `gpt-6.2-sol`, reasoning effort `high`, read-only sandbox. Exit 0, 336 s.
- **Verdict: BLOCK.** There are 6 blockers, 8 should-fix items and 2 to verify.
- **Disposition:**
  - **Verified against the cited text:** B1 (B5 §A.7's fixpoint rule, `ledger.rs` `settle`), B2 (ADR 0024 decision 6), B4 (B5 G4 and G9), S9 (`ledger_holds.rs`, `ledger_scenarios.rs`), S13 (the `authority.rs` encoding) and S14 (ADR 0025 §4, the STORE cases).
  - **Accepted on reasoning:** B3, B5, B6, S7, S8, S10, S11 and S12. Their citations are documents read earlier in the session, and the failure scenarios follow from them.
  - **Not verified:** V15 and V16, and the external links (redb, Cargo, Tokio, RFC 9106, OpenSSH). They are accepted as cautions.
  - All 16 findings were accepted.
  - r2 maps each one to its change: `docs/work/2.md`, "Changes in r2".
- **Paths:** home-directory paths in the output are redacted to `~`.

## Reviewer output (verbatim)

**结论：BLOCK。** `main` 和 `HEAD` 均指向 `e29a063dee3b663f856d769140b733a15c496357`，工作树干净。r1 列出了 Phase 2 的主要交付物和 A1–A4，但 A3 的计数承诺与 B5 的重验规则冲突，A1 的草稿保全缺少端到端验收，命令回执与账本状态之间也缺少事务边界。以下反例由规范和代码推导，尚未运行。审查全程只读。

## Blocker

1. **BLOCKER — A3 按现有定义无法普遍成立。** [2.md:108](~/gitclone/Deve-Notebook/docs/work/2.md:108) 把已存 Op 重跑阶段 7–10 计入 A3，`2.md:146` 要求计数恒定。让同一文档的 N 条合法 Op 都等待同一个直接依赖，再交付该依赖。B5 要求这 N 条 Op 全部重验，参考实现也逐条调用 `judge`。长线性历史测试可以一直通过，同时漏掉这个反例。S1 应在 owner 确认后分别规定已就绪追加与依赖唤醒的计数界，加入该反例，并在固定直接依赖数、增长历史的情况下测 Anchor 的过去集和反链查询。冷物化单列是合理的，但其中实际发生的历史有效性检查仍须计入。见 [B5:241](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:241)、[ledger.rs:469](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:469)、[roadmap.md:55](~/gitclone/Deve-Notebook/docs/roadmap.md:55)。

2. **BLOCKER — Q4 没有区分命令级回执与逐 Op 入库。** [2.md:74](~/gitclone/Deve-Notebook/docs/work/2.md:74) 对两种写入形式共用回执表，`2.md:101` 同时承诺写入命令的 Ops 和回执，`2.md:103` 要求持久化 parked Op。若一条命令包含可接纳的 `a` 和缺依赖的 `b`，直接走 B5 入库会留下 `a` 或 parked 的 `b`，补齐依赖后还可能绕过命令结算。ADR 0024 要求 `waiting` 或 `rejected` 时整条请求零接纳，且其 Op 不进入账本等待重验。S1/S2 应区分试判与正式入库，列明整条回执优先级、终局回执原样返回、`waiting` 重发时重判，以及恢复点缺记录时的 `unknown`。同一去重键异内容或异目标返回冲突符合 ADR，**换创建键则是另一请求**。本地命令和 CLI 转交的根签帧都需要定义经认证的创建键来源，不能从内部 Op 的 signer 推断。远程结算仍由签发记录绑定、交付证明指定的 origin 执行。见 [ADR 0024:196](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:196)、[ADR 0024:211](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:211)、[ADR 0024:218](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:218)。

3. **BLOCKER — A1 的 `BaseConflict` 测试可以在草稿已经丢失时通过。** [2.md:79](~/gitclone/Deve-Notebook/docs/work/2.md:79) 只承诺保留 CLI 文件，`2.md:122` 还提供位置编辑，`2.md:180` 只要求引擎测重叠与否。位置编辑没有现成文件可保留，引擎返回正确错误码后 CLI 仍可能丢弃唯一一份输入。另一个反例是旧基线 `abc` 上删除 `abc`，并发方在 `b` 与 `c` 间插入 `X`。如果按当前首尾位置生成一个连续删除，就会连 `X` 一起删。S2 应规定两种输入的可取回草稿、旧基线到当前字符 ID 的转换及 `--merge` 的准确语义。P7 应经真实 CLI 验证冲突后原输入可完整取回、可据新基线重做、账本没有误写，并覆盖 `BaseNotRepresentable` 拒签后保留草稿。L2 的 agent 默认分支仍待决定，`--merge` 应明确限定为 Phase 2 的显式本地操作，避免成为日后 agent 重做规则的默认旁路。见 [roadmap.md:53](~/gitclone/Deve-Notebook/docs/roadmap.md:53)、[architecture.md:112](~/gitclone/Deve-Notebook/docs/architecture.md:112)、[决策日志:70](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:70)、[ADR 0025:172](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:172)。

4. **BLOCKER — “其余表均可重建”与计划自身的持久数据冲突。** [2.md:24](~/gitclone/Deve-Notebook/docs/work/2.md:24) 的主数据清单缺少 Q12 的本地分支别名和 `2.md:135` 的本机接收时间。两份签名帧、回执和验证状态完全相同的库，可以有不同的别名和接收时间。完整库 reopen 或杀进程后 reopen 都可能通过，清掉所谓派生表才会暴露丢失。S1 应逐表明确恢复输入，把承诺持久的本地元数据列为主数据，并确保容量超限时恢复已记录的接纳前缀。P2 至少做一次只保留声明的主数据、重建其余表的对照，比较签名、状态、视图、别名和回执。Q12 的随机 16 字节分支 ID 与本地别名符合 Op v1，前提是保留全零 `MAIN`，别名不改变签名目标或可见性。见 [2.md:82](~/gitclone/Deve-Notebook/docs/work/2.md:82)、[B5:243](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:243)、[B5:52](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:52)。

5. **BLOCKER — host 的签名前授权没有绑定当前治理状态。** [2.md:134](~/gitclone/Deve-Notebook/docs/work/2.md:134) 要求签名前检查 grant，`2.md:168` 未规定从哪份治理状态选取 `auth_deps`。若 host 已提交撤销 `r`，随后有人提交编辑旧文本基线的命令，而签名前检查跟着旧基线走，host 仍可生成一条因果过去只有 grant、没有 `r` 的有效 Op。B5 必须接纳这种与撤销并发的签名，账本无法替 host 补救。S2/P5 应在单写者的同一状态下检查当前已知撤销、绑定作者与授权范围，并保留文本基线本身的语义。测试在撤销已提交后提交旧基线和 `--merge`，断言不签新 Op。同时保留对先前已提交请求返回原回执的能力。见 [architecture.md:53](~/gitclone/Deve-Notebook/docs/architecture.md:53)、[B5:369](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:369)、[ADR 0024:150](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:150)。

6. **BLOCKER — `init` 没有跨密钥文件和账本的恢复契约。** [2.md:152](~/gitclone/Deve-Notebook/docs/work/2.md:152) 同时创建加密根密钥文件、descriptor 和首个 grant。若账本先成为可用仓库、根密钥文件尚未持久化时 CLI 被杀，仓库会永久失去签发能力。反过来，若密钥文件已写好、账本未提交，重试重新生成根密钥会改变 `RepoId`。P4 应定下创建顺序、可重入步骤和并发 `init` 的唯一结果，并在每个跨文件边界杀进程验证。根公钥、nonce、派生 `RepoId`、解密出的密钥须相互匹配。Q5 的 CLI 独占根私钥与 ADR 相容，原文“只签一次”则需说明如何执行对多条 grant 的整批撤销。见 [B5:300](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:300)、[ADR 0025:170](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:170)、[ADR 0024:150](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:150)。

## Should-fix

7. **SHOULD_FIX — P6 应把提交后、回复前的崩溃点固定下来。** [2.md:177](~/gitclone/Deve-Notebook/docs/work/2.md:177) 的 P5 明确点到了该窗口，`2.md:193` 的真实 host 测试只写了“during a command”。随机 kill 可能每回都打在提交前，漏掉重启后 CLI 换了请求 ID、事务成功但回执丢失、或回复先于持久提交的缺陷。P6 应有确定性屏障，分别测提交前、持久提交后零回复字节、部分回复后断开。用原 ID 和原请求重发多 Op 命令，断言回执相同、只有一个效果。提交调用内部被杀的预期应允许旧事务或完整新事务。S1 应写明成功回执依赖 `Durability::Immediate`，进程死亡测试的结论限于进程崩溃恢复。见 [ADR 0024:220](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:220)、[redb 5.0.0 持久性契约](https://docs.rs/redb/5.0.0/redb/enum.Durability.html)、[redb 5.0.0 提交恢复机制](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.set_two_phase_commit)。

8. **SHOULD_FIX — A2 和 A4 的测试描述仍允许绕开故障路径。** [2.md:181](~/gitclone/Deve-Notebook/docs/work/2.md:181) 可直接把旧 ID 送进引擎，漏掉 CLI/IPC 只传路径或事务内重新解析。让真实路径解析先返回旧 ID，再替换目录，最后放行原破坏性请求，并断言新 ID 和其子节点完全不变。`2.md:200` 的“每个错误码”也需要等价输入和权限的范围。共享命令错误做双端对照，CLI 参数错误和 IPC 帧错误各测所在边界。见 [roadmap.md:54](~/gitclone/Deve-Notebook/docs/roadmap.md:54)、[ADR 0024:58](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:58)。

9. **SHOULD_FIX — P2 覆盖了完整 B5 的文字范围，现有验收清单仍不足以约束持久实现。** [2.md:140](~/gitclone/Deve-Notebook/docs/work/2.md:140) 已列出全部阶段、parked、held、升级和分支视图。P3 不覆盖容量 hold，因此仍需明确复用 `ledger_holds`，加上非空 pending 池跨 reopen、不同合法签名跨 reopen、hold 转 parked、跨文档依赖、容量提高和模拟版本升级后 stage 8 的场景。P5 读端应断言先取两类依赖的闭包，再应用分支过滤，验证自己的 DAG 父闭合与文档创建节点可见两条定理，并保留 D36 的 Anchor 首错顺序。否则只用 MAIN 读回相同文本，仍能漏掉跨分支的创建节点和治理依赖。见 [B5:222](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:222)、[B5:334](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:334)、[B5:346](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:346)、[ledger_holds.rs:73](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_holds.rs:73)、[ledger_scenarios.rs:150](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_scenarios.rs:150)。

10. **SHOULD_FIX — Q5/P4 需明确设备登记和签发记录的阶段边界。** [2.md:150](~/gitclone/Deve-Notebook/docs/work/2.md:150) 只具体描述首台设备，后续 `grant` 没有说明如何取得、核对并授权另一设备的公钥。应补一条本地设备自行持钥、owner 核对公钥并授权、第二设备写入、吊销后停止新签的验收。`enrolment = None` 可用于本地登记。远程登记可后置，但须保留已批准的单一、持久、串行签发记录契约：放在根密钥一侧，先记后发，同 digest 重用原 grant，旧备份不能证明记录完整时暂停。否则将来会用服务器账本或普通请求去重表代替它，重复签发或改变结算 origin。备份说明也应区分只有密钥的恢复与可继续远程签发的恢复。见 [roadmap.md:50](~/gitclone/Deve-Notebook/docs/roadmap.md:50)、[ADR 0024:115](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:115)、[ADR 0024:132](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:132)。

11. **SHOULD_FIX — S1/S2 和 P4/P5/P6 的交接需要定稿顺序。** [2.md:86](~/gitclone/Deve-Notebook/docs/work/2.md:86) 把 S1 和 S2 放在同一批，但 S1 的主表取决于 S2 的创建者身份、摘要输入、回执状态和重试规则。P4 又在引擎和 socket 之前承诺测试 CLI 签发路径。批次可保持，先共同冻结上述持久接口，再签核 S1/S2。P4 先验收密钥、签帧和引擎可调用接口，真实 CLI 到 host 的闭环归 P6/P7。P0 的结果应在 S1 冷载入方案定稿前消化，尤其要复测 B6 原始反例，即位置 0 连续插入后触发的 Undo 重建。见 [2.md:93](~/gitclone/Deve-Notebook/docs/work/2.md:93)、[2.md:114](~/gitclone/Deve-Notebook/docs/work/2.md:114)、[B6:518](~/gitclone/Deve-Notebook/docs/work/1b-b6.md:518)。

12. **SHOULD_FIX — 同 UID 信任、消息资源边界和订阅恢复需写进 S2。** [2.md:76](~/gitclone/Deve-Notebook/docs/work/2.md:76) 的 `0700` 和 peer UID 校验隔离其他 OS 用户。同 UID 的任意进程仍能调用本地写命令，也能读取同 UID 的 `0600` 设备密钥。Phase 2 应明确把该 UID 内的进程视为受信，并从会话绑定确定可代签的人类 actor，禁止命令参数自选任意作者。`2.md:77` 的 `u32` 只是长度编码，必须在分配前执行字节上限，并限制队列、分页和快照。`2.md:118` 还需要给 snapshot/page 同样的绑定，定义快照与事件的交接水位及无效 cursor 的重新取快照路径，否则快照返回与订阅建立之间的提交可以漏掉。见 [ADR 0024:66](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:66)、[ADR 0024:68](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:68)、[ADR 0024:82](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:82)、[OpenSSH 的同用户信任说明](https://man.openbsd.org/ssh-agent.1#SSH_AUTH_SOCK)。

13. **SHOULD_FIX — B6 的 authority 证明可复用，原型表示的空间成本需要单独约束。** [2.md:106](~/gitclone/Deve-Notebook/docs/work/2.md:106) 没有区分递推式与实现。B6 为每个不同治理集合存一份排序数组，并整体编码。连续 N 条治理 Op 能产生长度递增的 N 个不同前缀，单是数组元素就占 Θ(N²) 空间。B6 负载只有少量 grant，重跑原负载不会覆盖这个反例。S1 应保留正确性证明，加入治理链增长测试，说明选择的表示、持久化写放大和内存预算。P2 还应固定 redb 缓存预算，P6 测 host 尾延迟，或明确把 B6 要求的真实服务器调查后置。见 [authority.rs:19](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/authority.rs:19)、[authority.rs:201](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/authority.rs:201)、[B6:114](~/gitclone/Deve-Notebook/docs/work/1b-b6.md:114)、[B6:359](~/gitclone/Deve-Notebook/docs/work/1b-b6.md:359)。

14. **SHOULD_FIX — P8 的退役清单和实施门缺少可执行映射。** [2.md:205](~/gitclone/Deve-Notebook/docs/work/2.md:205) 漏列路线图 Phase 2 行中的 `features/04_storage`、`acceptance-cases/07_storage_repo` 及 `cli_server_runtime` 例外。旧 `STORE-005` 明含账本重建，旧验收文件还包含 Phase 3 watcher 行，整文件退役会一并移走后续阶段尚未替代的场景。按旧条目记录替代测试、后置阶段或已批准退役，并补上每项验收命令、构建启用 `store` 的检查，以及破坏性路径和只读 checkout 导出的验收。移植旧路径工具时也要区分账本名称与投影路径，直接沿用旧代码的反斜杠替换会破坏 B5 允许的名称。风险表应记下 v1 的磁盘持续增长和已泄露密钥仍可在旧因果基线上签名的限制，以及 v2 首发门。见 [roadmap.md:160](~/gitclone/Deve-Notebook/docs/roadmap.md:160)、[roadmap.md:176](~/gitclone/Deve-Notebook/docs/roadmap.md:176)、[AGENTS.md:13](~/gitclone/Deve-Notebook/AGENTS.md:13)、[旧 STORE 验收:59](~/gitclone/Deve-Notebook/docs/acceptance-cases/07_storage_repo.md:59)、[B5:57](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:57)、[ADR 0025:166](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:166)。

## Nit / 待验证

15. **NEEDS_VERIFICATION — Q3 的依赖方向成立，轻客户端边界待构建验证。** [2.md:73](~/gitclone/Deve-Notebook/docs/work/2.md:73) 符合架构 §5，`store` 放在 `deve-ledger` 内也符合该层职责。默认关闭 feature 只证明单独构建可以选择它。Cargo 在共同构建的依赖图内会合并 features，嵌入 host 的桌面产物可能仍链接 redb。若 O2 日后复用协议 crate，Tokio `net` 也须与 wasm 客户端路径隔离。S2 记录独立轻客户端的依赖树和 wasm 检查，桌面阶段另验远程窗口不启动 host、不打开账本。见 [architecture.md:62](~/gitclone/Deve-Notebook/docs/architecture.md:62)、[Cargo feature 解析](https://doc.rust-lang.org/cargo/reference/resolver.html#features)、[Tokio WASM 支持](https://docs.rs/tokio/latest/tokio/#wasm-support)。

16. **NEEDS_VERIFICATION — Q5/Q6 的密钥规格和 macOS 验收仍待补证据。** [2.md:75](~/gitclone/Deve-Notebook/docs/work/2.md:75) 只列算法，P4 应冻结文件版本、KDF 参数及读取上限、salt/nonce、仓库绑定和原子创建方式。Q6 声称支持 macOS 与 Linux，Linux CI 无法证明 macOS 的 peer UID、启动竞争及 stale socket 清理行为。P6 需在两个宣称支持的平台取得证据。见 [2.md:76](~/gitclone/Deve-Notebook/docs/work/2.md:76)、[RFC 9106 §4 参数选择](https://www.rfc-editor.org/rfc/rfc9106.html#section-4)、[Tokio `peer_cred`](https://docs.rs/tokio/latest/tokio/net/struct.UnixStream.html#method.peer_cred)。

**其余决策核对。** Q1 是 L1 的待批变体，Q2 正确交由 owner 决定。L3、L5 仍开放，L4 已由 D18 取代。Q7 的 JSON 编码与 Q10 的单仓库单 host 无直接冲突，Q8 仍须逐依赖交付内存证据。Q11 可以由 owner 放弃可选 `hostdare-e` 跑分，B6 对 Phase 2 host 的尾延迟调查是另一项。D16 支持小批推进，计划写明接受后只授权 batch 1。D19 要求新增或变更不变量、一等概念时另以 ADR 记录。见 [2.md:65](~/gitclone/Deve-Notebook/docs/work/2.md:65)、[roadmap.md:204](~/gitclone/Deve-Notebook/docs/roadmap.md:204)、[决策日志:21](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:21)、[决策日志:24](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:24)。

**未覆盖**　未运行 Rust 构建或测试，未复跑 B6，未做真实进程 kill、断电或平台 IPC 实测。未重新证明 CRDT 内核、Ed25519 接纳集合和冻结向量，也未审查后续 WebSocket、投影、同步与 v2 的实现设计。A5/A6 及 A1 的投影和空目录恢复按路线图属于后续阶段。

**BLOCK**
