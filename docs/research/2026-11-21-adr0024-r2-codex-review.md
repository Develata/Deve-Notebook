# ADR 0024 r2 — GPT-6.2 对抗审查（2026-11-21）

- 审查对象：`docs/adr/0024-remote-client-mode.md` 修订版，提交 `49dbfd43d`；对照初稿 `b4a4e3e23` 与首轮 12 项（`2026-11-21-adr0024-codex-review.md`）。D26 的两项所有者决定不再重议。
- 运行：`codex exec -m gpt-6.2-astra`，`model_reasoning_effort=max`，`-s read-only`，`--search`，macOS 原生，退出码 0，约 13 分钟。
- 结论：BLOCK。首轮 12 项中 5 项已解决、6 项部分解决、1 项待真机验证。新发现 3 个 BLOCKER、10 个 SHOULD_FIX、1 个 NEEDS_VERIFICATION。
- Claude 核对：逐条对照修订版 ADR、架构 §4–§7、路线图与 CRDT 报告 §4.4 第 6 步，新发现均成立。

## 审查原文

**有 3 个 BLOCKER，建议 ADR 0024 保持 Proposed。** 第一，吊销会删除按因果规则仍然有效的签名写入。第二，进程死亡且旧归档不可达时，远程设备缺少生成归队提案所需的数据。第三，D26 承诺保住所有已签写入，ADR 的验收却只覆盖成功进入待发队列之后的部分。

审查基线为 `main@49dbfd43d`，初稿为 `b4a4e3e23`。已核对两个提交的差异、仓库内首轮审查和治理文件，审查前后工作树干净。下文 **L** 均为修订版 ADR 的 `nl -ba` 行号。D26 的两项选择均予以保留。仅保存本设备待确认写入、确认后删除、不能用来回放仓库历史的私有文件，符合“无本地账本”的要求。[修订 ADR](docs/adr/0024-remote-client-mode.md:31) · [首轮审查](docs/research/2026-11-21-adr0024-codex-review.md:14) · [D25、D26](docs/research/2026-11-18-decision-log.md:37)

## 首轮 12 项状态

| # | 首轮发现 | 状态 | 修订 ADR 的证据 |
|---|---|---|---|
| 1 | 远程写者参与封口 | partly resolved | L62–65、129 明确了写成员、租约、移出与跨封口测试，但空队列之后如何约束旧基线写入、无归档时如何重建，仍有缺口。 |
| 2 | 设备可能签下与所见意图不同的编辑 | resolved | L69–73 明定由设备构造 Op，并明确接受服务器误报 Frontier 正文可使设备签错编辑的后果，符合 D26(a)。 |
| 3 | 重发次数不能证明 A1 | resolved | L81–83、118 改为原字节、原请求 ID、事务后确认，并核对原回执及账本、采纳回执、投影任务各一次。 |
| 4 | 切换模式会关闭其他调用者的 host | partly resolved | L105 已改为窗口脱离，其他调用者继续运行。L104 回切时仍只写“创建”副本，未处理 L105 刻意保留的同 `RepoId` 旧副本。 |
| 5 | 缺少“无本地后端”的硬门 | resolved | L117 直接检查独立及内嵌 host、账本、watcher、投影、peer sync 和遗留账本，L137 单列资源测量。多调用者下的观测范围另见下文。 |
| 6 | 提前选定浏览器形态 | resolved | L41 将浏览器复用限定于 O2 选择自绘的情况，L24–29 也补齐了替代方案。 |
| 7 | 登记、会话与吊销的执行点不清 | partly resolved | L59–66 增加持钥证明、根签名、指纹与会话终止，但 L85 的吊销清队列与 L66 冲突，L110 也未区分登记前会话。 |
| 8 | Android 强杀与组字丢失 | partly resolved | L77–84、119 区分组字、待确认和已保存；签名返回至入队完成之间，以及满队列时的最后一次组字提交，均缺验收。 |
| 9 | 协议版本与权限边界 | resolved | L43–44、108、120–124 已规定版本协商、逐命令授权、WSS、环回例外和服务端拒绝。 |
| 10 | 订阅漏事件与无界内存 | partly resolved | L49–53、125–128 覆盖快照交接、游标失效和背压，但“最后游标”、固定 Frontier 内的分页顺序及新快照与待件的对账仍未定义。 |
| 11 | 功能同等性与实际运行位置 | partly resolved | L88–101 已区分设置、插件阶段和离线缓存，但实时渲染同时列在两端，终端同时列在不可用组和开放项。 |
| 12 | Android Keystore 能否实际签名 | unresolved | L58、136 已设真机与最低配置的验签门，尚无目标设备结果。AOSP 确认 Android 13 引入 KeyMint v2，Android API 另以硬件功能版本 200 标识 Ed25519 支持。[AOSP 版本说明](https://source.android.com/docs/security/features/keystore#android-13) · [Android 硬件能力表](https://developer.android.com/reference/android/content/pm/PackageManager#FEATURE_HARDWARE_KEYSTORE) |

## VERIFIED CONFLICTS — 已核实的文本冲突

1. **BLOCKER｜吊销会静默删除仍然有效的写入。** L85 写明 “Revocation discards the outbox, since those ops would be rejected.” L66 对同一批 Op 却规定 “accepted when it is concurrent with them”。路线图 L42 也要求接纳与吊销并发的有效 Op。手机签下 `x` 后断网，所有者在另一设备吊销它，吊销不在 `x` 的因果过去中。此时终止手机会话是正确的，删除 `x` 却会毁掉唯一副本。另一种可能是 `x` 已经提交，只丢了 ACK，手机甚至无法断定它“从未到达”。**最小修订**是立即停会话、订阅和新写，隔离待件，由仍获授权的渠道按请求 ID 查回执或交付原签名字节，再按因果规则判定。移除和退出登录的确认框应报“待确认数”，明确哪些本机副本将被放弃。[ADR L66](docs/adr/0024-remote-client-mode.md:66) · [ADR L85](docs/adr/0024-remote-client-mode.md:85) · [架构 L53–59](docs/architecture.md:53) · [路线图 L42](docs/roadmap.md:42)

2. **BLOCKER｜无归档归队承诺缺少重建输入。** L65 承诺 “exact rejoin from the archive when reachable, otherwise a review proposal”。L79 只保证留下 “its exact signed bytes and the request ID”。路线图 L108 要求“不可达时生成带来源的审阅提案”，所引用的重建算法明确需要“本机旧基线 B 到本机末态 O 的差异”。取两个保留锚点之间的旧 Frontier，正文当时是 `ab`，手机签下删除位置 1。随后进程死亡，租约到期且移出已入账，热层回收，归档不可达。新快照若为 `Xab`，照搬下标会删 `a`；签名里的旧 Frontier 也不能还原 `ab`。**最小修订**是指定归档不可达时从何处取得旧基线或等价恢复材料，以及由谁据此生成带来源、待审阅的新提案。材料不足时保留原待件并显示等待恢复，不能将此计作提案已生成。L129 和 Phase 6/8 应分测两条路径，只有精确归队路径直接断言原签名、原 ID 及回放结果一致。若恢复依赖新的 Op 字段，应在 Phase 1b 冻结格式前验证。[ADR L65、L79](docs/adr/0024-remote-client-mode.md:65) · [重建算法 L122](docs/research/2026-11-crdt/report.md:122) · [路线图 L108](docs/roadmap.md:108) · [Eg-walker 原论文，第 3–4 页](https://arxiv.org/pdf/2409.14252#page=3)

3. **BLOCKER｜签名完成与待件持久化之间存在丢失窗口。** D26 的原文是 “Android process death loses nothing that was signed”。L77 将 pending 定义为 “signed, not acknowledged”，L84 的保证却是 “loses nothing that reached the outbox”。Keystore 返回签名后、第一条完整可恢复的队列记录写成前杀进程，L79 的“发送前写入”仍得到遵守，已签写入却无法补发。只按 L119 在已有队列的状态杀进程会漏掉这一例。**最小修订**是把签名和持久入队规定为一个可恢复的提交步骤，完成前不向编辑器报告 pending，也不发送。验收须在签名返回后、记录写到一半、记录完整但尚未发送三个位置分别杀进程。如果签名器返回与文件提交是两个独立步骤，还须说明如何恢复两步之间的结果，单改状态名称无法兑现 D26。Android 明确不保证系统杀进程时调用 `onDestroy()`。[ADR L77–84](docs/adr/0024-remote-client-mode.md:77) · [D26 L38](docs/research/2026-11-18-decision-log.md:38) · [Android 进程生命周期](https://developer.android.com/guide/components/activities/process-lifecycle)

4. **SHOULD_FIX｜无后端验收可能把其他客户端的正常写入判成失败。** L105 要求 “The host keeps running while other clients (CLI, MCP, other windows) use it”，L117 又要求旧账本 “is not opened or modified”。切换后让仍在线的 CLI 正常提交一次，旧账本理应变化。架构 L83 的“本机不存账本”若按整机解释，也与 L105 保留旧数据冲突。**最小修订**是把禁令限定为远程窗口及其启动的进程不打开、创建或写本地账本。冷启动时单独检查只有私有待发存储承载仓库写入；切换时保留活跃 CLI，并检查它仍能提交。这样既能抓到偷开的内嵌 host，也不会诱导实现删除旧账本或关闭其他客户端。[ADR L104–117](docs/adr/0024-remote-client-mode.md:104) · [架构 L83](docs/architecture.md:83) · [路线图 L128](docs/roadmap.md:128)

5. **SHOULD_FIX｜功能分组给了实现者相反的运行位置。** L88–89 在 “On the server's host” 下列 “editing and live rendering”，L94 又把 “the editor model and rendering” 放在设备。依前者实现会让组字中的实时显示依赖服务器往返，与 ADR 0020 的本机编辑器和输入桥契约冲突。另有 L44 将 “the terminal” 列为 WS 拒绝项，L100 则在“不可用”组内写 “The terminal panel's behaviour in remote mode is open.” **最小修订**是把输入、组字、排版和绘制列在设备，把授权、物化、查询和提交列在 host。分别写清“WS 拒绝本机专用命令”和“终端面板仍开放”。同等性验收可直接复用已有的部分采纳后跨设备撤销场景，核对正文、原作者、批准者和回执。[ADR L88–100](docs/adr/0024-remote-client-mode.md:88) · [ADR 0020 L20–22](docs/adr/0020-self-drawn-native-clients.md:20) · [路线图 L82](docs/roadmap.md:82) · [D26 L38](docs/research/2026-11-18-decision-log.md:38)

## INFERRED RISKS — 由文本缺口推出的风险

1. **SHOULD_FIX｜空队列只是签屏障的必要条件。** L63 写 “It signs a compaction barrier only when its outbox is empty.” 架构 L115 还要求屏障绑定 Frontier `F`，此后普通写入“都在该 Frontier 之上”。旧窗口的组字尚未签名，队列可以为空。设备签了 `F` 的屏障后，L78 仍可能让该组字针对早于 `F` 的基线提交。**最小修订**是让同一设备、同一仓库的全部写入口遵守同一个屏障，先处理旧基线上的在途编辑，再签 `F`，重启后恢复可写前也要核对该约束。无屏障且失联时，等账本记载租约到期并移出即可，无须断线设备排空队列，规则本身没有必然死锁。反过来，若设备断线前已签合格屏障，L64 不应无条件再等一次租约。验收应分别走这两种次序。[ADR L62–65](docs/adr/0024-remote-client-mode.md:62) · [架构 L115](docs/architecture.md:115) · [ADR 0019 L15–20](docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md:15)

2. **SHOULD_FIX｜逐 Op 存储不足以说明怎样重放整条复合请求。** L79 存 “its exact signed bytes and the request ID”，L81 只说 “in order”，L83 却承诺覆盖 “compound commands such as partial adoption”。架构 L111 允许一次采纳既复用已有 Op，又生成带来源的新 Op。若两条队列记录共用请求 ID、分别重发，第一条的确认可能被当作整组完成；只恢复新 Op 也未必能复原用户选择复用的部分。**最小修订**是定义能完整复原一次命令的队列项、组边界和持久顺序，依赖项先发。去重按仓库、签名者、请求 ID 核对整份请求内容，同号异文返回稳定错误，匹配整组的回执才删。原结果还须能跨封口及包含该提交的备份恢复取回，才能支持 L81 的任意次数重试。[ADR L79–83](docs/adr/0024-remote-client-mode.md:79) · [架构 L92、L111](docs/architecture.md:111) · [路线图 A1 恢复门 L99](docs/roadmap.md:99) · [AWS 对同请求 ID、不同参数的处理](https://aws.amazon.com/builders-library/making-retries-safe-with-idempotent-APIs/)

3. **SHOULD_FIX｜最后一次组字提交与队列上限可能不能同时满足。** L78 允许 “A composition in progress may still commit”，L80 规定 “When it is full, editing pauses until acknowledgements arrive”，L119 要求断线瞬间提交的组字得到保留。若队列只剩几字节、最终候选超过剩余空间，断线期间又没有 ACK，三句话没有给出可执行结果。Android 的 `commitText` 在没有活动组字区时也能插入新文字，不能用回调名称判断它属于断线前。**最小修订**是在断线瞬间禁止所有新写，只允许已存在、绑定文档和基线的那一次组字提交或取消。签名前检查容量，规定单条超限、磁盘写失败及用户可见的未提交状态。用满队列、迟到回调、重复回调分别测试这条例外。[ADR L77–80](docs/adr/0024-remote-client-mode.md:77) · [架构 L138](docs/architecture.md:138) · [Android InputConnection](https://developer.android.com/reference/android/view/inputmethod/InputConnection)

4. **SHOULD_FIX｜首次登记和订阅到期缺少可判定的会话规则。** L59 用账号会话提交登记请求，L60 允许批准前只读，L110 却笼统要求令牌 “bound to the device's enrolment”。首次连接时还没有可绑定的登记。L134 列出 “an expired subscription”，决策 4 只明说吊销会终止订阅；逐命令授权也覆盖不到无新命令的持续推送。**最小修订**是区分登记前的受限会话与登记后的设备会话，写明各自读权限、过期后停止推送和重新认证的条件。L59 的新钥签名足以证明签署时持钥；若要求证明本次连接仍持钥，应绑定一次性挑战或做等价的防重放校验。根签批准应覆盖同一请求的服务、账户、仓库、指纹及权限范围，由所有者与新设备显示的指纹独立核对。仅有恢复包时仍须恢复根签能力；无可用根签材料时应明确停留在未登记状态。D26 已把根密钥保管位置留为开放项。[ADR L59–66](docs/adr/0024-remote-client-mode.md:59) · [架构 L119–121](docs/architecture.md:119) · [新设备指纹界面 L168](docs/research/2026-11-ui-reference/inventory.md:168) · [RFC 9449 §11.1，持钥证明的重放](https://datatracker.ietf.org/doc/html/rfc9449#section-11.1)

5. **SHOULD_FIX｜固定 Frontier 没有固定翻页顺序，收到游标也不等于已应用。** L50 称 “paging neither skips nor repeats”，L51 从 “its last cursor” 续订。架构 L39 的 Frontier 是“一组 OpId”。同一个 Frontier 内有并发事件 A、B，第一页按 A、B 顺序返回 A，下一页若改按 B、A 顺序取第二项，就会再返回 A。另一个反例是客户端收到事件并推进游标，尚未应用就断线，重连从该游标之后开始。若丢的是本机写入的 ACK，新快照可能已经包含该 Op，直接叠加整个 outbox 又会在界面上显示两次，即使账本只有一次。**最小修订**是给分页规定稳定次序和明确的续页位置，令游标绑定仓库、分支、文档或查询及 Frontier。续订从最后成功应用的位置开始，无对应内存状态时重取快照，再按 OpId 或请求回执核对待件。还应区分受回收保护的活动引用与可过期的订阅令牌，并给超过单消息上限的快照规定分块或明确错误。[ADR L49–53](docs/adr/0024-remote-client-mode.md:49) · [架构 L39、L47](docs/architecture.md:39) · [架构回收门 L115](docs/architecture.md:115) · [etcd 对订阅顺序、恢复边界和历史窗口的定义](https://etcd.io/docs/v3.6/learning/api_guarantees/#watch-apis)

6. **SHOULD_FIX｜切换缺少既保稿、又能退出等待的结果。** L104 写 “The switch waits until the outbox is empty.” 若设备已获知吊销，现稿会按 L85 清空队列，代价是阻塞项 1 的丢稿。若 WS 先被关闭、设备无法取得回执，或首笔进入等待恢复材料的归队状态，队列可能永远非空。L105 同时允许同仓库的旧本地副本及其他写者继续存在。**最小修订**是允许取消切换并保留待件，提供获授权的恢复或交接入口，显式放弃时列出待确认数。回切时按 `RepoId` 找到并复用已有副本，核对其未同步提交。完整转远程时固定这次切换须同步到的 Frontier，使其他 CLI 后续写入不致让切换一直追赶。[ADR L104–105](docs/adr/0024-remote-client-mode.md:104) · [架构的身份与 host 规则 L35、L83](docs/architecture.md:83) · [路线图保稿门 L53](docs/roadmap.md:53)

7. **SHOULD_FIX｜签名完整性陈述准确，服务器回执的信任边界仍缺一句。** L71 的 “cannot forge, alter or re-parent this device's signed ops” 对私钥未泄露、规范字节覆盖两组依赖的设备 Op 成立。L72 只举 “withhold or delay ops”。服务器也能改变真实 Op 的交付顺序、重放同一签名、给出较旧但有效的 Frontier；诚实节点仍按因果依赖、缺父暂存和去重处理。更直接的反例是失信 host 先发 ACK 再丢弃写入，客户端按 L79 删除唯一待件，全程无需伪造签名。**最小修订**是补全这些能力，并明确 A1 的崩溃恢复保证依赖 host 如实执行“持久提交后确认”。L74 的未来签名快照可以验证所给历史，与证明服务器给出了最新完整视图是两项保证。以上均与 D26(a) 相容。[ADR L69–74](docs/adr/0024-remote-client-mode.md:69) · [架构 L53–59](docs/architecture.md:53) · [架构提交顺序 L92](docs/architecture.md:92) · [RFC 8032 §5.1.7](https://datatracker.ietf.org/doc/html/rfc8032#section-5.1.7)

8. **NEEDS_VERIFICATION｜Android 私有目录可能把已清理的待件带到另一台设备。** L79 只指定 “in the app's private storage”，并限定为 “only this device's pending writes”。Android Auto Backup 默认包含普通内部文件目录，排除 `getNoBackupFilesDir()`。若将队列放入参与备份的目录，恢复旧备份可能重新出现早已确认或已由用户放弃的待件。**最小修订**是在 Phase 8 指定队列的备份、换机恢复及设备身份校验行为，并实测旧备份恢复。直接排除设备专属待发文件即可满足本项，不影响同机进程死亡后的恢复。[ADR L79、L85](docs/adr/0024-remote-client-mode.md:79) · [D26 L38](docs/research/2026-11-18-decision-log.md:38) · [Android Auto Backup 文件范围](https://developer.android.com/identity/data/autobackup#Files)

## 配套文件一致性

D25 末句已明确由 D26 替换早期的内存重发方案。架构 §9 对设备签名、账号用途和根密钥批准的描述一致。Phase 6 已把重发门改为原回执与一次落账，Phase 8 明确继承并追加进程回收及密钥真机门。需要同步修订的集中在三处：架构 §5 的本地账本禁令应限定到远程客户端，断线只读应说明已开始组字的唯一例外，Phase 6/8 的跨封口门应区分精确归队与重建提案。A4 的跨传输比较也应采用相同权限和失败条件，本机专用命令在 WS 上另验稳定拒绝码。[架构 §5](docs/architecture.md:83) · [架构 §9](docs/architecture.md:137) · [Phase 6](docs/roadmap.md:128) · [Phase 8](docs/roadmap.md:140) · [ADR 0023 L54–59](docs/adr/0023-localization-and-platform-conventions.md:54)

## 未覆盖

- 未运行 host、WS、桌面或 Android 的端到端测试。上述故障次序是设计反例。本提交的 Cargo workspace 仅含 `deve-model` 与 `deve-crdt`。[Cargo.toml L1–3](Cargo.toml:1)
- 未实测所有者设备、最低 Android 配置、Keystore provider、Gboard／搜狗、系统杀进程、备份恢复、RSS 或磁盘占用。
- 未形式化证明压缩等价性，未审计 `legacy/v0` 实现，未评定开放的浏览器签名 O8 或终端面板方案。