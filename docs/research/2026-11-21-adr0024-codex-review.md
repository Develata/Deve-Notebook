# ADR 0024 r1 — GPT-6.2 对抗审查（2026-11-21）

- 审查对象：`docs/adr/0024-remote-client-mode.md` 初稿（2026-11-20），提交 `b4a4e3e23`。
- 运行：`codex exec -m gpt-6.2-astra`，`model_reasoning_effort=max`，`-s read-only`，`--search`，macOS 原生，退出码 0，约 11 分钟。
- 结论：3 个 BLOCKER、8 个 SHOULD_FIX、1 个 NEEDS_VERIFICATION。Claude 逐条对照架构、路线图与 ADR 0019/0020/0023 核对，12 项都成立；第 1 项按现有成员、租约与归队规则补写即可，第 2 项与待发队列由所有者决定（D26）。
- 处理：ADR 0024 按审查修订（仍为 Proposed）；修订中新增的待发队列与成员规则未经本次审查覆盖。

## 审查原文

**发现 3 个 BLOCKER，建议 ADR 0024 保持 Proposed。** 远程设备只做签名客户端，本身与 peer 对等兼容。阻塞批准的是三个尚未成立的保证：持有未送达签名 Op 的设备如何参与封口，设备如何确认签署的是用户看到的编辑，以及断线重试如何满足 A1 的一次落账与原确认。

已核对 `main@b4a4e3e23d96399ef716169408f1e5f2fde2973c`。工作树干净，审查包中的 ADR 和 11 份规范副本与仓库逐字节相同。D25 确认了原生远程模式的产品目标，并明确把协议、签名、断线和存储细节留待批准。下文的 **L** 均指 ADR 0024 的 `nl -ba` 行号。未修改文件。[ADR 0024 原文](docs/adr/0024-remote-client-mode.md:1) · [D25](docs/research/2026-11-18-decision-log.md:37) · [ADR 索引 L69–70](docs/adr/README.md:69)

## VERIFIED CONFLICTS

1. **BLOCKER — 远程写者可能成为必须等待的屏障签署者。** L42 写的是 “signs its own ops, as a full-mode device does”，L49 又规定 “Ops already signed but not yet acknowledged stay in memory.” ADR 0019 L20 要求 “Write membership and leases must be explicit ledger facts”，架构 L115 要求在册写者持久化在途操作并签署屏障，或租约过期并移出成员。**只要设备仍在写成员集中，它就能阻塞回收。** 假设手机在旧 Frontier 签了 `x`，服务器尚未收到就断线。服务器此时无法证明 `x` 已持久化。若仅因 WebSocket 已关闭就把手机排除，封口后仍可能收到引用旧历史的 `x`。[ADR 0019 L15–22](docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md:15) · [架构 L115](docs/architecture.md:115)

   最小修订是明确设备登记、写成员资格和复制账本三者的关系。沿用现有规则即可给出保守实现：在册设备先把待件持久交付，再签屏障，失联则等账本记载的移出。若要承诺远程设备永不阻塞，须先规定旧签名如何被隔离、如何归队。把“服务器尚未收到 `x` 时封口，随后重连”加入 Phase 1b 和 5b，比较完整档与回收档的正文、归属和撤销结果。[路线图 L39–43](docs/roadmap.md:39) · [路线图 L105–108](docs/roadmap.md:105)

2. **BLOCKER — 设备可以给用户没打算做的编辑生成有效签名。** L20 要求 “without trusting the server more than in full mode”，L39 却只规定 “History, anchors, playback and attribution come from the server on demand.” 架构 L53 明定 “`text_parents` 就是编辑基线，回放在这个版本上解释位置”。取路线图已有的反例：用户看到 `ab`，要删除下标 1 的 `b`。若服务端把这份视图标成正文为 `Xab` 的 Frontier，设备照此签名，诚实节点会删除 `a`，得到 `Xb`，预期是 `Xa`。服务器无需伪造签名。它也可以扣留、重放或乱序递送真 Op，或展示错误归属。它不能在保持签名有效的同时改写已签内容或因果父，诚实节点收到缺父 Op 时会暂存。[架构 L39、53–59](docs/architecture.md:53) · [路线图 L32 的原始反例](docs/roadmap.md:32) · [RFC 8032 §5.1.7，Ed25519 验签输入](https://datatracker.ietf.org/doc/html/rfc8032#section-5.1.7)

   最小修订是写清签名前的检查：设备按本地编辑意图构造或核对规范 Op，核对仓库、目标、分支、作者、能力、`text_parents` 和 `auth_deps`。要保留 L20 的信任承诺，还须能从独立可信的检查点或可验证历史核对“所见正文与归属属于该 Frontier”。同一服务器同时给出正文和哈希不足以作证。若 v1 选择信任服务器物化视图，应让所有者明确批准这项取舍，并缩小 L20 的承诺。[ADR 0017 L12–15](docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md:12)

3. **BLOCKER — 验收门数发送次数，A1 要求核对落账次数和原确认。** L49 称 “resending is idempotent because `OpId` is the hash of the canonical encoding”，L74 要求 “reconnecting resends each pending op exactly once”。路线图 L53 的原文是“重发同一请求返回原确认且只落账一次”。服务器提交后确认丢失，第一次重发的确认又丢失，客户端就需要再次查询或重试。反过来，只观察到补发一次，也不能证明部分采纳等复合命令只产生了一份回执。`OpId` 能识别完全相同的 Op 字节，无法单独证明请求结果和副作用已持久去重。[路线图 L52–56](docs/roadmap.md:52) · [架构 L92 的提交顺序](docs/architecture.md:92) · [Saltzer、Reed、Clark 关于应用层重复请求的原论文](https://web.mit.edu/saltzer/www/publications/endtoend/endtoend.pdf)

   最小修订是沿用已有请求 ID，重发保留原签名字节，host 在同一事务中记录请求、结果和去重信息，持久提交后才确认。分别在提交前、提交后但确认到达前断线，再重复重连并重启 host。断言同一请求得到原确认，账本、采纳回执和投影任务各只产生一次相应效果。Phase 6 路线图 L128 复制了同一处措辞，应同步修订。[路线图 L99](docs/roadmap.md:99) · [路线图 L128](docs/roadmap.md:128)

4. **SHOULD_FIX — 切换模式会关闭其他调用者正在使用的 host。** L62 明写 “Full → remote closes the local host for that repository.” 架构 L83 写的是“已有时，桌面作为客户端连接”，Phase 6 还专门验收“先由 CLI 拉起 host 再开桌面应用”。按这条正式验收路径启动，再让一个窗口切换到远程模式，照 L62 执行会中断同仓库的 CLI、stdio MCP 和其他窗口。保留磁盘数据不能维持这些会话。[架构 L83](docs/architecture.md:83) · [路线图 L123](docs/roadmap.md:123)

   最小修订是让切换窗口解除自己的连接，由 host 按占用和移交规则决定退出。反向切换时把 L61 的 “new local repository” 写明确为同一 `RepoId` 的本地副本，并在切换前处理未确认写入及已有副本中尚未同步的提交。验收时保持第二个调用者在线，核对其会话和两端提交。[架构 L35、83](docs/architecture.md:35)

5. **SHOULD_FIX — 四条远程验收全部通过，客户端仍可能启动本地后端。** L27 要求 “Remote mode runs no local host”，L76 只要求 “peak RSS and disk use of remote mode are measured against full mode on the same document set.” 一个经 WS 成功编辑、同时在后台打开 redb 的客户端，也能交出这四项结果。路线图 L128 明确要求“桌面不启动本地 host”，L140 要求 Android 通过同一组验收。当前仓库也只有两个骨架 crate，L8 的 “Today every native client” 不能作为已有实测基线。[路线图 L128](docs/roadmap.md:128) · [路线图 L137–140](docs/roadmap.md:137) · [Cargo.toml L1–3](Cargo.toml:1)

   最小修订是在桌面和所有者 Android 真机上，从正常入口冷启动、编辑、断线、重连和退出，断言**本仓库**未启动独立或内嵌 host，未打开或创建本地账本，未启动 watcher、投影和 peer sync。再测一次由完整模式切换、磁盘上已有旧账本的情形，核对旧账本未被打开或改写。RSS 和磁盘另报同负载差值，计入可归属的子进程。

6. **SHOULD_FIX — 提案提前选定了浏览器形态。** L33 指定共享 crate 的未来使用者为 “a self-drawn browser client”。路线图 L133 写的是“依浏览器探针结果定 O2”，架构 L158 保留 DOM 和自绘两种结果。如果浏览器组字探针支持 DOM 方案，按 L33 立项会给原生远程模式增加无关依赖。最小修订是只承诺桌面与 Android 共享客户端语义，浏览器能否复用由 O2 决定。[架构 L156–161](docs/architecture.md:156) · [路线图 L131–135](docs/roadmap.md:131)

   ADR 模板要求记录 “alternatives considered”。两项替代方案可以直接裁决：原生壳嵌薄 WebView 与已接受的 ADR 0020 L13 冲突；磁盘只读账本超出本次无本地账本的要求，也保存不了尚未送达的输入。更小且合规的起点是复用现有自绘编辑器及命令类型，先实现远程签名提交、读取和订阅所需的接口。持久草稿可以独立评价，无需引入只读账本。[ADR 模板 L25–32](docs/adr/README.md:25) · [ADR 0020 L13](docs/adr/0020-self-drawn-native-clients.md:13)

## INFERRED RISKS

7. **SHOULD_FIX — 登记批准、会话权限和吊销的执行点不明确。** L44 写的是 “Until the owner approves the device from an already registered device, the client is read-only.” L67 只补充 “Session tokens are short-lived”。架构 L119–120 规定所有者根密钥签发设备登记，“换钥与吊销是账本操作”。若会话采用 bearer token，窃取者在有效范围内可读资料，也可能提交登记请求。仅凭该令牌无法为原设备生成新签名。风险在于批准界面若未核对新公钥，所有者可能批准错误的钥匙，或者已建立的订阅在令牌失效后继续泄露内容。[架构 L119–122](docs/architecture.md:119) · [RFC 6750 §1.2，bearer token 的权限含义](https://datatracker.ietf.org/doc/html/rfc6750#section-1.2)

   最小修订是绑定服务、账户、`RepoId`、待登记公钥和能力范围，要求新设备证明持钥、所有者用根密钥签发登记。写明首台设备或最后一台已登记设备丢失时的根密钥恢复入口。测试仅持会话、普通已登记设备、被吊销设备及过期订阅。对已签 Op 另按因果过去验收：吊销在其因果过去中则拒绝，与吊销并发或延迟到达的有效 Op 按既定规则处理。[架构 L53–55](docs/architecture.md:53) · [路线图 L42](docs/roadmap.md:42)

8. **SHOULD_FIX — 关窗提示覆盖不到 Android 强杀，也覆盖不到尚未签名的组字。** L50 只承诺 “Closing a window with unacknowledged ops asks first.” L51 明确 “v1 has no on-disk outbox”。架构 L138 的编辑状态包括“组字区间、提交、取消、设置选区、组字期间的远端修改”。手机断网时，候选词可能仍在 preedit，或 `commitText` 刚到、尚未签名。此时切后台被系统回收，关窗提示没有执行机会。**未到服务器的纯内存编辑会丢失；已经落账、只丢了确认的编辑仍可从服务器读回。** Android 官方明确说明系统杀进程时不保证调用 `onDestroy()`。[架构 L138](docs/architecture.md:138) · [Android 进程生命周期](https://developer.android.com/guide/components/activities/process-lifecycle) · [Android InputConnection](https://developer.android.com/reference/android/view/inputmethod/InputConnection)

   最小修订是区分组字中、待确认、已保存三种状态，定义断线时如何保留或显式取消组字，并让撤销、采纳、锚点等写入口一起进入只读。保留 RAM-only 方案就应在首次连接时说明强杀损失窗口。若所有者要求杀进程后仍保稿，最小持久化对象是待确认草稿或签名待件。用 Gboard、搜狗分别覆盖组字中断网、提交前杀进程和提交后丢确认。[ADR 0020 L20–22](docs/adr/0020-self-drawn-native-clients.md:20) · [路线图 L140](docs/roadmap.md:140)

9. **SHOULD_FIX — 同一套命令没有定义跨版本和跨权限边界。** L32 要求 “the same commands, events and error codes”，L75 只比较同一命令的一次错误。路线图 L96–97 同时要求“未授权被拒”和“错误码在 CLI、IPC、MCP、WS 一致”。手机仍用旧版本而服务器已升级，双方可能对同一字段有不同解释。若直接复用 IPC 分发入口，本机 host 移交等管理命令也可能意外对远程会话开放。客户端把按钮置灰无法验证服务端授权。[路线图 L90–98](docs/roadmap.md:90) · [RFC 6455 §1.9、§10.5，子协议和客户端认证](https://datatracker.ietf.org/doc/html/rfc6455#section-1.9)

   最小修订是在 Phase 2 固定应用协议版本和能力声明，无兼容版本时在接受写入前拒绝。Phase 5 用新旧客户端、权限不足的会话和远程禁用命令验证服务端行为，并核对 HTTPS 地址使用 WSS、环回例外不会扩展到外网。CLI/JSON、MCP 和 WS 保留稳定字段及错误码，界面在边缘翻译。ADR 0009 提供版本碰撞的历史教训，其未发布的 F4 格式不构成重建兼容义务。[ADR 0023 L54–59](docs/adr/0023-localization-and-platform-conventions.md:54) · [ADR 0009 L7–23、33–35](docs/adr/0009-first-public-websocket-protocol-epoch.md:7)

10. **SHOULD_FIX — 断线期间的事件可能永久漏掉，有界缓存也约束不了在途数据。** L39 说 “They are cached in memory only, with a bounded size”，L71 要求提供 “materialized documents, history pages and review data”。架构 L39 规定读返回 Frontier，L47 定义“可订阅的变更事件”。客户端取完快照、建立订阅前，另一人恰好编辑一次，客户端就可能一直停在旧视图。翻历史时每页跟随最新 head，也可能漏项或重复。单个大快照、慢订阅或长时间没有确认的写队列，都能在缓存淘汰前耗尽内存。现有 A5 验的是 **peer 追赶**，不能作为客户端订阅恢复的证据。[架构 L39–47](docs/architecture.md:39) · [路线图 L90–94](docs/roadmap.md:90) · [RFC 6455 §7.2.3](https://datatracker.ietf.org/doc/html/rfc6455#section-7.2.3) · [RFC 6455 §10.4](https://datatracker.ietf.org/doc/html/rfc6455#section-10.4)

    最小修订是让快照、历史页和订阅绑定仓库、分支及版本，重连从已知游标补齐，游标失效则重新取快照并核对待确认写。限定每页、重组消息和待处理队列的字节数，队列满时暂停接收新写。用快照与订阅间插入一次编辑、慢消费者、大文档和回收后失效的游标验证。

11. **SHOULD_FIX — “与正常应用一致”尚未覆盖功能实际运行的位置。** L54 列出 “per-actor undo, search, plugins and settings”，L55–58 只列三类不可用功能。路线图 L144–145 将索引与插件放在 Phase 9，并要求“插件以自己的 Actor 在提案分支上写入并可被审阅”。界面清单也有本机 host 移交和“在仓库目录打开”的终端。照目前的列表，用户可能看到一个无本地目录可用的终端，或把服务器设置当成本机设置。断线后也只能读已缓存的内容，未取过的锚点、历史页和全库搜索不会自动可用。[路线图 L142–145](docs/roadmap.md:142) · [界面清单 L72–79、170–174](docs/research/2026-11-ui-reference/inventory.md:170)

    最小修订是按设备本地、服务器端、离线已缓存三种情况列出例外。保留可经服务器完成的部分采纳、按作者撤销、仓库内相对链接和外部修改候选审阅；明确本地绝对路径、终端及 peer 管理的行为。加入一条两模式对照验收：同一提案部分采纳后跨设备撤销，核对正文、原作者、批准者和回执。[路线图 L80–85](docs/roadmap.md:80) · [ADR 0022 L168–181](docs/adr/0022-projection-dialect-and-byte-fidelity.md:168)

12. **NEEDS_VERIFICATION — 目标 Android 设备的 Keystore 未证明能生成所需签名。** L42 指定 “generates a device key in the OS keychain (Android Keystore on Android)”，ADR 0017 L12 指定 “signed (ed25519)”，架构 L135 则把最低 API 留给真机探针。AOSP 记载 Android 13 的 KeyMint v2 增加了 Curve25519 签名支持。这不能单独证明计划支持的每台设备都能通过所选 provider 生成并使用 Ed25519 密钥。失败时，用户可能能够登录和阅读，却始终无法取得写能力。[ADR 0017 L12](docs/adr/0017-signed-op-dag-ledger-with-published-crdts.md:12) · [架构 L135](docs/architecture.md:135) · [AOSP Keystore 版本说明](https://source.android.com/docs/security/features/keystore#android-13)

    最小验证是在所有者真机和拟支持的最低配置上生成密钥、重启后取回同一公钥、签一份规范 Op，由 host 验签。记录 provider 和失败时的只读行为，再决定最低版本或密钥保管方案。

## 未覆盖

- 未运行实现、构建或验收测试。上述故障轨迹是设计反例，没有运行时复现记录。
- 未在桌面或 Android 真机测量密钥保管、输入法、进程回收、RSS、磁盘或编辑延迟。
- 未对回收等价性做形式化证明，未审计 `legacy/v0` 的实现，也未评定仍开放的浏览器签名方案 O8。