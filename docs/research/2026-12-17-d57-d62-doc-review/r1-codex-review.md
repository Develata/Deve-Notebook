> Record. This review is kept as written but for the words in 〔〕, which stand for an outside application's design that is not public.

**审查结论：2 项 BLOCKER。** `d210fef35` 把需要本地完整模式的验收带进了仅支持远程模式的 iOS 首版，并把尚待验证的设备密钥恢复策略写成了硬门禁。D62 已给真实 CLI journal 重发安排 P7 到期项，但 P7 新条款对“原回执”的要求超过了事务实际能保证的范围。

我核对了 Git 中的父提交 `a2777ec7b`、目标提交、全部 10 个变更文件，以及证据包中的补丁和合同副本。以下行号均指目标提交。全程只读。

### BLOCKER

1. **iOS 首版无法完成路线图要求的整组远程验收。** D58 要求 Phase 8 交付远程客户端，完整本地 peer 另立项目。ADR 0024 的修订说明写明首期只有远程模式，但决定 1 仍要求欢迎页为每个仓库提供两种模式。路线图又要求 iOS 通过 Phase 6 的同一组门禁，其中包括从完整模式切换后本机 CLI 继续提交、双向模式交接，以及与完整模式比较资源占用。合规的 iOS 客户端连第一个切换场景的初始状态都无法建立。**最小修复**：给决定 1、决定 8 和对应验收行加上“双模式平台”前提。iOS 首版执行共享远程门和 iOS 专项门，双模式行标为不适用，待本地 peer 项目验收。桌面与 Android 继续执行原门禁。[D58 修订说明](../../../docs/adr/0024-remote-client-mode.md:13) · [决定 1](../../../docs/adr/0024-remote-client-mode.md:58) · [Phase 8](../../../docs/roadmap.md:162) · [本机 CLI 场景](../../../docs/work/remote-mode-gates.md:16) · [模式切换](../../../docs/work/remote-mode-gates.md:121) · [资源比较](../../../docs/work/remote-mode-gates.md:139)

2. **iOS 备份门擅自规定了设备密钥的恢复结果。** ADR 0024 决定 6 要求排除备份的对象是 outbox、拒绝记录及其控制元数据。新门禁加上了任何 `key item` 都不得恢复；决定 4 同时把 Keychain 写成既定存放位置，仅把保护类别和最低版本留给 spike。例如，同一设备恢复后队列为空、原签名身份仍可用，这已满足队列契约，却会被新门禁判失败。Apple 对不同 Keychain 类别分别规定备份和跨设备恢复行为，这个断言会实质限制选型。**最小修复**：将 Keychain 及可选包裹方式列为待验候选。备份门覆盖已签范围，包括拒绝记录和控制元数据；密钥门保留重启后公钥一致、设备签名和 host 验签。备份恢复后的密钥身份行为留给设备专项决定。[决定 4](../../../docs/adr/0024-remote-client-mode.md:95) · [决定 6](../../../docs/adr/0024-remote-client-mode.md:241) · [iOS 备份门](../../../docs/work/remote-mode-gates.md:134) · [Apple Keychain data protection](https://support.apple.com/guide/security/keychain-data-protection-secb0694df1a/web)

### SHOULD_FIX

3. **“Secure Enclave 只能保存 P‑256 密钥”有直接反例。** 架构和 ADR 正文都用了这个全称断言。Apple 当前文档明确列出 `SecureEnclave.MLKEM768`、`MLKEM1024`，官方示例还展示了硬件保护的长期 ML-KEM 私钥。对 Op v1 真正相关的结论仍成立：公开的 CryptoKit Secure Enclave API 没有 Ed25519 签名入口，普通 `Curve25519.Signing.PrivateKey` 提供原始私钥字节。**最小修复**：两处只陈述这个 API 边界，删除对全部 Enclave 密钥类型的概括。[architecture.md:140](../../../docs/architecture.md:140) · [ADR 0024:95](../../../docs/adr/0024-remote-client-mode.md:95) · [Apple SecureEnclave 类型目录](https://developer.apple.com/documentation/cryptokit/secureenclave) · [Apple 硬件保护密钥示例](https://developer.apple.com/documentation/cryptokit/enhancing-your-app-s-privacy-and-security-with-quantum-secure-workflows) · [Apple Curve25519 签名私钥](https://developer.apple.com/documentation/cryptokit/curve25519/signing/privatekey)

4. **P7 对提交前崩溃也要求“恢复原回执”。** 新条款覆盖 P6 的全部 crash points 和 commit errors，随后统一要求恢复原回执。反例是多操作命令在提交前终止：P6 明定此时没有记录，重发才首次结算；若只持久化了 `waiting` claim，重发则须重新判断。合规实现不可能返回一个从未产生的终局回执。**最小修复**：真实 CLI 始终从 journal 重放原请求；已有终局记录时比对原回执，无记录时断言首次结算且效果一次，只有 claim 时按现状重判。保留“路径或输入文件已改变”的场景。P7 的责任归属、到期项以及 Gate map 的 A1 映射均已写明，无需移动。[P7 新条款](../../../docs/work/2.md:570) · [P6 的分支预期](../../../docs/work/2.md:527) · [G25 归属](../../../docs/work/2-p5.md:453) · [Gate map](../../../docs/work/2.md:604)

5. **新增 iOS 验收沿用了过时的快照对账判据。** 路线图和执行脚本都把第二种答案写成“提交在快照之后”。已签的 D56 勘误按集合关系判定：在本次读取时已提交，且不属于所返回快照的闭包。复用旧 Frontier 时，一个早已提交但在其闭包外的操作就是反例。实现若按时间比较，仍可能通过现有脚本。这个偏差在父提交已经存在，本次将其带入了 iOS 必跑门禁。**最小修复**：同步更正路线图和脚本中的预期，补用 S2 已规定的“复用同一 Frontier”场景。[路线图](../../../docs/roadmap.md:145) · [执行脚本](../../../docs/work/remote-mode-gates.md:59) · [ADR 0024 的勘误](../../../docs/adr/0024-remote-client-mode.md:77) · [S2 的精确定义](../../../docs/work/2-s2.md:1497)

6. **ADR 0026 弱化了未来变更〔特定外部文档〕权威的准入条件。** ADR 将“任何外部文档是否以 Deve 账本为权威”和 ABI 一并留给一个有数据的工作项。联合记录对〔特定外部文档〕给的是更明确的边界：当前不采用，未来有实际需求才另案，并先证明唯一发布点、幂等、冻结版本可回读、权限正确和备份恢复。按 ADR 单独实施，普通嵌入工作项可能把一次成功读写当成足够证据。**最小修复**：把〔特定外部文档〕的账本权威从一般选型清单中单列，引用联合记录的五个前提，并明确当前嵌入工作项没有这项授权。[ADR 0026:23](../../../docs/adr/0026-embeddable-editor-and-renderer.md:23) · [联合记录:85](../../../docs/research/2026-12-17-embeddable-libraries/joint-record.md:85)

### NICE_TO_HAVE

7. **ADR 0026 把计划中的矩阵行写成了现状。** 第 30 行说外部渲染宿主的 `cargo tree` 门已经 “has its row”；该提交尚无 `docs/acceptance/flows.toml`。三项禁入依赖写得完整，问题在于读者无法从这句话区分已签门禁与已建立的验证绑定。**最小修复**：改为“在 Phase 6a 工作项登记此行，执行后产生通过证据”。无需在本补丁提前实现 D61。[ADR 0026:30](../../../docs/adr/0026-embeddable-editor-and-renderer.md:30) · [D61 的证据规则](../../../docs/research/2026-11-18-decision-log.md:46)

### 已核对的边界

- **P6 启动竞争仍有关闭项。** D62 只移动真实 CLI 的 *journal 重发*。`N` 个客户端并发启动、最终只有一个 host 仍归 P6；Q3 把拉起 daemon 的职责放在 `apps/deve`。据此，P6 可以用最薄的生产启动入口验竞争，用原始 IPC 客户端验重发。仅启动一个预先运行的 host，再接入 `N` 个 socket 客户端，不能给 spawn-race 计通过。[P6 启动竞争](../../../docs/work/2.md:519) · [Q3 的职责划分](../../../docs/work/2.md:93) · [D62 联合记录](../../../docs/research/2026-12-17-acceptance-matrix/joint-record.md:53)
- **D57、D59、D60 的主要硬约束保留完整。** 外部渲染宿主依赖树明确排除 `deve-core`、`deve-ledger`、`redb`；架构 §5 的文字与 ADR 0026 一致，未发现图中存在相反的依赖边。新 crate 名与 ABI 仍待工作项决定，组件未获新语法。路线图保留四类输入探针、P8 后并行的库子集、三级证据、Phase 3/5/5b 前提和首次发布门。分页明确规定改列数、缩放、平移均不重新断页，页码不进入 Markdown 或签名历史。[架构 §5](../../../docs/architecture.md:89) · [阶段顺序](../../../docs/roadmap.md:12) · [分页决定](../../../docs/adr/0021-live-render-editor-mode.md:15)
- **Apple 输入与运行限制的依据成立，但有适用范围。** `UITextInput` 的 `markedTextRange`、`setMarkedText`、`unmarkText` 支持文档描述的组字桥。Apple 确认普通应用没有通用的后台常驻或响应 IPC 唤醒机制；App Review §2.5.2 约束下载并执行会引入或改变功能的代码。两者足以支持 Deve 首版远程模式和不加载下载的原生插件。仓库中标为旧基线的“不做 iOS”与已被 D58 明示替换的 D14 已作历史记录处理。此次未执行 UIKit 调用序列、密钥、备份、进程终止或性能真机测试。[Apple UITextInput](https://developer.apple.com/documentation/uikit/uitextinput) · [Apple 后台执行限制](https://developer.apple.com/forums/thread/685525) · [App Review Guidelines §2.5](https://developer.apple.com/app-store/review/guidelines/#software-requirements)