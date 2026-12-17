> Record. This review is kept as written but for the words in 〔〕, which stand for an outside application's design that is not public.

## Round 1 逐项复核

1. **PARTLY · 原 BLOCKER · iOS 首版的验收范围。** 决定 1 已明确 iOS 欢迎页只提供远程模式，决定 8 在首期不适用。路线图也排除了从完整模式切换、模式交接、与完整模式比较占用这三项。剩余问题在执行脚本第 136 行：它要求 iOS 执行文件中除双模式行外的**每一项**，因而又纳入了 Android Keystore 专项。最小修复是把必跑集合写成“适用的共享远程门禁，加本节 iOS/iPadOS 专项”，保留三项双模式例外。见下文 B1。[ADR 0024:59](../../../docs/adr/0024-remote-client-mode.md:59) · [Phase 8:162](../../../docs/roadmap.md:162) · [执行脚本:136](../../../docs/work/remote-mode-gates.md:136)

2. **RESOLVED · 原 BLOCKER · 设备密钥的恢复结果。** Keychain 和可选的 Secure Enclave 包裹已降为候选。决定 4 将密钥位置、备份恢复行为和最低系统版本交给真机 spike；决定 6 同样保留了备份排除机制的选择。门禁仍要求重启后取得同一公钥、真机签名、host 验签。旧队列与拒绝记录均未恢复、原签名身份仍可用的实现，现在可以通过。Apple 也明确区分不同 Keychain 保护类别的备份行为。备份用例自身另有一个可假通过的缺口，见 S1。[决定 4:96](../../../docs/adr/0024-remote-client-mode.md:96) · [决定 6:242](../../../docs/adr/0024-remote-client-mode.md:242) · [密钥与备份门:138](../../../docs/work/remote-mode-gates.md:138) · [Apple Keychain 数据保护](https://support.apple.com/guide/security/keychain-data-protection-secb0694df1a/web)

3. **RESOLVED · 原 SHOULD_FIX · Secure Enclave 的算法范围。** 架构与 ADR 现在都只断言 CryptoKit 的公开 `SecureEnclave` 接口没有 Ed25519 密钥。Apple 的类型目录列有 P-256 和 ML-KEM，普通 Ed25519 签名则由 `Curve25519.Signing.PrivateKey` 提供。两处修改都消除了原先“只支持 P-256”的全称断言。[架构:140](../../../docs/architecture.md:140) · [ADR 0024:96](../../../docs/adr/0024-remote-client-mode.md:96) · [Apple SecureEnclave](https://developer.apple.com/documentation/cryptokit/secureenclave) · [Apple Curve25519 签名私钥](https://developer.apple.com/documentation/cryptokit/curve25519/signing/privatekey)

4. **RESOLVED · 原 SHOULD_FIX · P7 重发的预期。** P7 保留了回包丢失后更改路径或输入文件的反例，要求真实 CLI 从 journal 重放原请求。它按持久状态判定结果：已有终局记录才比对原回执，无记录时首次结算，仅有 claim 时重新判断。因此提交调用中出错时，无论留下旧状态还是完整新事务，都有对应断言。P6 仍用原始 IPC 客户端验证传输层重发，Gate map 将真实 CLI 行列在 P7。[P6 崩溃与提交错误:527](../../../docs/work/2.md:527) · [P7:570](../../../docs/work/2.md:570) · [Gate map:604](../../../docs/work/2.md:604)

5. **RESOLVED · 原 SHOULD_FIX · 快照对账。** 路线图和执行脚本均已改用闭包成员关系。脚本还给出了能区分两种实现的用例：复用返回的 Frontier 时，一个早已提交、却在其闭包外的 op 仍须得到 `committed_after`。这与 S2 在本次读取事务中判定 admission、相对于返回版本判定闭包的勘误一致。[路线图:145](../../../docs/roadmap.md:145) · [执行脚本:63](../../../docs/work/remote-mode-gates.md:63) · [S2 勘误:1497](../../../docs/work/2-s2.md:1497)

6. **PARTLY · 原 SHOULD_FIX · 〔特定外部文档〕的账本权威。** ADR 已将权威变更从 ABI 选型中移出，写全五项证明，并明确嵌入工作项没有这项授权。但新段落以 *an outside document, such as 〔a specific one〕* 为主语，后面的五项前提随之扩展到了所有外部文档。D57 与联合记录只为**〔特定外部文档〕**规定了这套未来准入条件。最小修复是保留嵌入工作项的授权边界，把五项前提的主语收回到〔特定外部文档〕。见 S2。[ADR 0026:25](../../../docs/adr/0026-embeddable-editor-and-renderer.md:25) · [D57:55](../../../docs/research/2026-11-18-decision-log.md:55) · [联合记录:85](../../../docs/research/2026-12-17-embeddable-libraries/joint-record.md:85)

7. **RESOLVED · 原 NICE_TO_HAVE · 矩阵行的状态。** ADR 已把登记责任交给 Phase 6a 工作项，并要求凭执行证据判通过。三个禁入依赖仍明确列出。目标提交中尚无 `docs/acceptance/flows.toml`，修订后的条款与此相容。[ADR 0026:29](../../../docs/adr/0026-embeddable-editor-and-renderer.md:29) · [D61:46](../../../docs/research/2026-11-18-decision-log.md:46)

8. **Spawn-race 边界注记 — RESOLVED。** P6 明确要求 N 个 CLI 进程并发经过生产启动路径，最终只有一个 host。预启一个 host 再接入 N 个 socket 客户端不能使该行通过。这既保留了 `apps/deve` 的启动职责，也未把 P7 的 journal 实现提前。[Q3:93](../../../docs/work/2.md:93) · [P6:520](../../../docs/work/2.md:520) · [D62:44](../../../docs/research/2026-11-18-decision-log.md:44)

## 修复引入的新问题

**B1 · BLOCKER · iOS 被要求执行 Android 专项。** 第 136 行的唯一例外是双模式行，但第 131 行是 Android 专项，要求记录 Keystore feature version、provider 和 security level。一台满足全部 iOS 签名、恢复和补发要求的 iPad，仍无法提供 Android Keystore 的证据。按字面执行会阻止 Phase 8 关闭；跳过该行则与第 136 行冲突。**最小修复**：将第 136 行限定为“iOS/iPadOS 执行适用的共享远程门禁及下列 iOS 专项；三项双模式门禁待本地 peer 项目验收”。Android 行继续按所属平台执行。[总括句:136](../../../docs/work/remote-mode-gates.md:136) · [Android 专项:131](../../../docs/work/remote-mode-gates.md:131) · [ADR 分平台门禁:311](../../../docs/adr/0024-remote-client-mode.md:311) · [Android 官方 Keystore 能力版本定义](https://developer.android.com/reference/android/content/pm/PackageManager#FEATURE_HARDWARE_KEYSTORE)

**S1 · SHOULD_FIX · 拒绝记录的备份排除可在零样本下通过。** 第 139 行新增了“恢复后没有旧拒绝记录”的断言，备份前却只要求存在待发条目。若实现恰好漏掉拒绝记录的备份排除，按脚本只创建待发条目，恢复后仍会得到零条拒绝记录。门禁由此可能放过决定 6 明确禁止的行为。**最小修复**：备份前同时准备一条可识别的待发条目和一条已持久化的拒绝记录，确认两者及相关控制元数据存在，再恢复并按标识检查。此改动无需选择备份机制或 Keychain 类别。[备份门:139](../../../docs/work/remote-mode-gates.md:139) · [拒绝记录的生命周期:223](../../../docs/adr/0024-remote-client-mode.md:223) · [排除范围:242](../../../docs/adr/0024-remote-client-mode.md:242)

**S2 · SHOULD_FIX · ADR 将〔特定宿主〕专属证明义务扩展到了其他宿主。** 例如，一个从未有过〔自有〕数据库的独立宿主，按第 25 行也必须先证明“设备侧唯一发布点”。上位记录没有为这类宿主作出该决定。影响在于后续工作项会把一次〔特定宿主〕双库研究的结论当成通用准入规则。**最小修复**：分别写明“本 ADR 不授权外部文档改用 Deve 账本作为权威”和“〔特定外部文档〕将来如有实际需求，须另案证明以下五项”。[ADR 0026:25](../../../docs/adr/0026-embeddable-editor-and-renderer.md:25) · [D57:55](../../../docs/research/2026-11-18-decision-log.md:55) · [联合记录:85](../../../docs/research/2026-12-17-embeddable-libraries/joint-record.md:85)

## 判定

**BLOCKER 列表：B1。** 三项双模式门禁已正确排除；仍需修正 iOS 执行脚本第 136 行对 Android 专项的纳入。

## 核验边界

仅复审 `d210fef35..2ece811e5`。补丁、六份 post 文本和四份 governing 文本均与 Git 一致。`bundle/parent/` 的两份文本实际匹配 `a2777ec7b`，因此修改前的判断均取自真实父提交 `d210fef35`。全程只读。未运行 Rust 测试、CLI 崩溃或启动竞争实验，也未执行 iOS 真机签验、备份恢复、进程终止或输入法测试。UIKit 组字接口、普通应用的后台限制和下载代码审核规则仅核对了 Apple 原文。[Apple UITextInput](https://developer.apple.com/documentation/uikit/uitextinput) · [Apple 后台执行限制](https://developer.apple.com/forums/thread/685525) · [App Review Guidelines §2.5](https://developer.apple.com/app-store/review/guidelines/#software-requirements)