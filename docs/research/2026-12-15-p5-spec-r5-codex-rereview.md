# P5 spec r5: codex-reviewer's final narrow re-review (B1, B4)

> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Verbatim (`gpt-6.3-astra`, max, read-only, 2026-12-16) of `docs/work/2-p5.md` r5 at `f1c9d44b8`, limited by the owner's decision to the r4 re-review's B1 and B4. Verdict: BLOCK: 2 blockers, both in B4 (the kill-point table's next recovery after the new request is rejected; the old journal entry's hand-over before the chain advances); B1 resolved, B4 partly. By the owner's closing rule, no further round: the next step is the owner's.

# BLOCK — 2 项 BLOCKER，均在 B4

**建议暂缓签署 `f1c9d44b8`。** B1 的核心反例已经修复。B4 采用追加恢复记录的方案，消除了 r4 的永久标记丢失窗口，但仍有两个可构造的恢复状态与签署文本冲突。

已核对 HEAD、基线、实际 Git diff，以及 bundle 中的两份规格、四份治理文档和三份 Rust 源码。快照与对应 Git 对象逐字节一致。

## 一、审查发现

### BLOCKER 1 — 新请求已经被拒绝时，kill-point 表给出了错误的恢复结果

**位置** — `docs/work/2-p5.md:208,213,221–223,250`，`apps/deve/src/init.rs:499–505,527–535`。

第 223 行明确覆盖请求已结算和未结算两种情况，但下一次恢复动作统一写为 `as above`，即上一行的 `InitNotRejected`。

**反例**

1. 原始请求 `Q₀` 被拒绝，账本仍未初始化。
2. 恢复动作成功发布 `init.recovery.1`，对应请求 `Q₁`。
3. 普通 `init` 发送 `Q₁`，writer 持久化其终局 `rejected` 回执。
4. 在回执返回调用方之前杀死进程。
5. 再次执行专用恢复。

此时实例相同，活动请求有匹配的终局拒绝，账本仍未初始化。第 213 行的三个条件全部成立。

| 依据 | 下一次恢复 |
|---|---|
| 第 213 行的恢复规则 | 发布 `init.recovery.2` |
| 第 223 行的 kill-point 表 | `InitNotRejected` |
| 第 250 行的第二次恢复测试 | 发布 `init.recovery.2` |

这也是规格明确要求通过注入测试覆盖的状态。第 227 行承认正常构造暂未发现这种拒绝，并不消除测试契约的矛盾。

**影响** — 两个实现可以对同一持久化状态给出相反的恢复结果，其中一个无法通过第 250 行要求的测试。

**最小修复** — 将第 223 行按持久化状态拆分为 `unknown`、`committed`、`rejected` 三行。`rejected` 再根据是否已经初始化决定追加下一条记录或返回 `InitLedgerNotEmpty`。

### BLOCKER 2 — 旧 journal 条目尚未出队时，可以推进恢复链，却无法满足“永不重发旧请求”

**位置** — `docs/work/2-p5.md:213,226,239–240`，`docs/work/2-p4b.md:103,130,426,505`，`docs/work/2-s2.md:320–325,329–354,386–391,425–431`。

r5 确实修改了 P4b 的 journal 契约。第 240 行要求 journal 只持有活动请求，永不重发早期请求。

但账本存在终局拒绝回执，并不意味着对应的 journal 条目已经完成出队。S2 明确保留了两者之间的崩溃窗口。

**反例**

1. 普通 `init` 已发布 `Q₀.req`，持有条目锁并发送请求。
2. 另一个调用准备执行恢复。即使执行 S2 的写前扫描，此时也可以因为条目仍被锁定而跳过它。
3. writer 持久化 `Q₀` 的拒绝回执。
4. 原进程在完成 `dequeue` 前死亡，留下 orphaned `Q₀.req`。
5. 恢复动作取得 `.init.lock`，三个条件全部通过，按第 213 行仅发布 `init.recovery.1`。
6. 下一次 journal recovery 或 `request resend` 扫描到 `Q₀.req`。

S2 要求重发该 orphaned 条目，第 240 行却禁止重发已经退出活动位置的 `Q₀`。

这条路径在账本历史未回退时不会产生第二次授权，row 4a 会返回原拒绝。但它直接违反了 r5 新签署的 journal 行为。若随后原地恢复到不含该拒绝记录的备份，S2:47,434 还允许旧请求重新得到 `unknown`。

**影响** — 规格无法仅凭当前三个条件证明旧 journal 请求已经退出重试流程。P5 的恢复动作和 P7 的通用恢复存在尚未解决的交接窗口。

**最小修复** — 在 P7 的恢复入口规定以下顺序，并在 P5 中记录这一前置契约。

- 在 `.init.lock` 与实例恢复锁的统一锁顺序下，重新确认活动请求及匹配回执。
- 如果旧 `.req` 存在，使用 S2 唯一的 `dequeue` 流程，先持久化 `.rej`，再删除旧 `.req` 并同步 journal 目录。
- 无法取得旧条目或无法完成出队时，不推进链。
- 随后才发布新恢复记录。新请求仍须经过普通 `init` 的卡片展示与 journal 发布流程。

增加一次旧拒绝已经落盘、旧 `.req` 尚未出队时的终止测试，以及一次并发扫描跳过在途条目的测试。

这项修复可以保留 owner 已决定的“原记录不动，另发恢复记录”。

### SHOULD_FIX — B1 的稳定性承诺还应明确分支和历史条件

**位置** — `docs/work/2-p5.md:287,294–295,459,461,575`，`docs/work/2-s2.md:47,1120–1123,1143`。

在同一分支、同一查询、账本历史只追加的前提下，r5 的分类规则足以推出以下结果。

| 第一次回答 | 复用同一 `R` 后可能的回答 |
|---|---|
| `included` | `included` |
| `committed_after` | `committed_after` |
| `unknown` | `unknown` 或 `committed_after` |

第 295 行明确写了第一项和第三项，第二项可以推导，但没有显式写出。

还有两个边界值得固定。

- `AN2` 在分支 B 上返回 `{k1}`。同样调用 `view.inclusion`，将它用于 `MAIN` 会得到 `UnknownBase`。因此复用条件应显式包含同一分支。
- `AN3` 返回 `∅`。若 `tX` 已被接纳，查询为 `committed_after`。原地恢复到不含 `tX` 的备份后，`frontier(∅)` 仍合法，回答却变成 `unknown`。

**影响** — 将复用承诺解读为跨分支或跨历史回退的无条件保证，会得到错误结果。当前的闭包判断本身正确。

**最小修复** — 增补一句明确承诺同一分支、同一查询、同一持续追加的账本历史下 `committed_after` 保持不变，并说明恢复备份后依据恢复出的 admission 状态重新判断。

### SHOULD_FIX — 恢复记录需要区分“首次发布”与“采用已有记录”

**位置** — `docs/work/2-p5.md:211–213,250`，`apps/deve/src/init.rs:180–215`，`apps/deve/src/key_file.rs:230–274,305–317`。

真实代码中有两个容易混淆的行为。

1. `init.rs:202–215` 的 `publish` 对内容相同的已有文件返回成功。第 211、213 行则要求新恢复记录遇到已有目标时拒绝发布。
2. `init.rs:194–199` 将 `init.request` 之外的文件损坏映射为 `RepoConfigCorrupt`。直接复用该路径读取超限的 `init.recovery.1`，无法得到规格要求的 `InitRecordCorrupt`。

此外，`clean_temps` 只清理当前目标名称对应的临时文件。发布 `.2` 不会自动清理此前 `.1` 遗留的临时文件。

**影响** — 直接复用现有 helper 会产生错误的成功结果、错误码或长期残留的临时文件。底层 `Directory::publish` 已经支持实现所需行为。

**最小修复** — 新记录首次发布使用拒绝已有目标的回调。普通 `init` 采用已有记录时使用校验、清理同名临时文件和目录同步路径。将恢复记录纳入 `InitRecordCorrupt` 的文件分类。

### SHOULD_FIX — 拒绝条件和链编号还缺少确定的边界规则

**位置** — `docs/work/2-p5.md:211–214`，`apps/deve/src/init.rs:319–367,424–439`。

- 活动请求已经 `committed` 时，同时满足 `InitNotRejected` 和 `InitLedgerNotEmpty` 的文字条件。
- 活动请求仍为 `unknown`，另一配置已经初始化账本时，也存在相同重叠。
- `init.recovery.0`、`.01` 和超过 `u32` 的编号没有明确的处理规则。它们不能仅靠“非数字或越过断点”稳定识别。
- 真实普通 `init` 在打开账本之前已完成部分结构与身份检查。因此第 214 行的 `before anything else` 过强。

**影响** — 不同实现的错误码和损坏目录识别结果可能不同。

**最小修复** — 明确按条件 `(1) → (2) → (3)` 判断，保留原有配置结构检查顺序。文件编号限定为从 1 开始的规范十进制 `u32`，禁止前导零，追加使用检查溢出的加法。无根记录却存在恢复记录时，普通 `init` 应拒绝损坏的链，不能进入新建路径。

### SHOULD_FIX — 新发布锁在极端 umask 下存在额外的终止窗口

**位置** — `docs/work/2-p5.md:218–220`，`apps/deve/src/key_file.rs:180–195,199–225,238–241`。

发布 `.1` 前会创建 `.init.recovery.1.lock`。代码先以 `0600` 创建，再调用 `set_permissions(0600)`。

在没有默认 ACL 的 Linux 文件系统上，若进程使用 `umask 0200`，新文件初始权限可以是 `0400`。在创建和补设权限之间杀死进程，下一次恢复以 `O_RDWR` 打开已有锁文件可能直接失败。Linux 与 Darwin 都规定创建模式受 umask 影响。[Linux open(2)](https://man7.org/linux/man-pages/man2/open.2.html)；[Apple XNU open(2)](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/man/man2/open.2)

**影响** — 永久标记仍安全，普通 `init` 仍能读取旧请求，但恢复动作未必能按表中描述直接重试。

**最小修复** — 在恢复测试中覆盖新发布锁创建后、权限设置前的终止点。如果既有 §A.2 已有明确的 umask 前提，则将该前提引用到这里。

### NEEDS_VERIFICATION — 掉电结论依赖实际存储栈

**位置** — `docs/work/2-p5.md:211,221–222`，`apps/deve/src/key_file.rs:134–139,265–275,320–325`。

发布顺序有充分依据。

- `linkat` 原子添加硬链接，已有目标拒绝创建。普通 `rename` 可以替换已有目标。r5 移除了 r4 对重命名的依赖。[Apple XNU link(2)](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man2/link.2)；[Linux link(2)](https://man7.org/linux/man-pages/man2/link.2.html)；[Linux rename(2)](https://man7.org/linux/man-pages/man2/rename.2.html)
- 文件同步不能代替父目录同步。Linux 的 `fsync(2)` 明确要求另外同步目录项。[Linux fsync(2)](https://man7.org/linux/man-pages/man2/fsync.2.html)
- APFS 提供写时复制的元数据崩溃保护。Apple 同时明确说明普通 `fsync` 存在设备缓存和写入重排问题。[Apple APFS Features](https://developer.apple.com/library/archive/documentation/FileManagement/Conceptual/APFS_Guide/Features/Features.html)；[Apple fsync(2)](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fsync.2.html)
- P4b 记录使用的 Rust 1.97.0 中，Apple 平台的 `File::sync_all()` 最终调用 `F_FULLFSYNC`。当前 XNU 文档也明确列出 APFS 支持该操作。[Rust 1.97.0 文件系统实现](https://raw.githubusercontent.com/rust-lang/rust/1.97.0/library/std/src/sys/fs/unix.rs)；[Apple XNU fcntl(2)](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man2/fcntl.2)

**影响** — 进程终止后的名称可见性有明确依据。实际掉电后完整记录的保证还依赖同步调用成功、文件系统实现和设备兑现持久化请求。

**最小修复** — 给第 221–222 行补上这些持久化前提，并将进程终止测试与真实掉电验证分别记录。此次没有做实机掉电实验。

## 二、Changes in r5 裁定

| 条目 | 裁定 | 理由 |
|---|---|---|
| B1，第 575 行 | **RESOLVED** | 已将闭包成员关系与当前 admission 分离。`R` 有确定定义，原来的 `{g7}` 与 `AN3` 反例均得到正确结果。剩余问题是复用承诺的边界表达。 |
| B4，第 578 行 | **PARTIALLY RESOLVED** | 追加式恢复链修复了永久标记丢失和覆盖发布问题。后续普通 `init` 的拒绝终态与 journal 交接仍存在上述两个冲突。 |

### B1 独立反例检查

依据 `docs/work/1b-b5.md:314–352,458–470,506–509`，对 B5 表中 36 个已接纳操作建立了内存依赖图，枚举 `MAIN`、B、C 上宽度不超过 3 的候选反链，过滤不符合载荷可见性要求的组合。

共检查 **9,977 组**，未发现复用后分支视图、返回版本或返回版本闭包发生变化的反例。该枚举检查依赖和投影语义，没有执行实际 Rust admission 或验证每个合成锚点的签名。

关键向量如下。

| 输入 | 返回 `R` | 查询 | 结果 |
|---|---|---|---|
| `MAIN, anchor({g7})` | `{tX}` | `tX` | `included` |
| 同上 | `{tX}` | `g7` | `committed_after` |
| 同上 | `{tX}` | `g1` | `included`，无分支视图 |
| `MAIN, anchor(AN3)`，提交前 | `∅` | `tX` | `unknown` |
| 复用 `frontier(∅)`，提交后 | `∅` | `tX` | `committed_after` |
| `MAIN, anchor({g7})` | `{tX}` | 已接纳的 `k1` | `committed_after`，不可见 |
| `B, anchor(AN2)` | `{k1}` | `k1` | `included`，可见 |
| `MAIN, frontier({e1})` | `{e1}` | `g7` | `included`，无分支视图 |

其中最关键的计算是

\[
\begin{aligned}
\operatorname{closure}_L(\{g7\})
 &=\{g7,tX,t0,c0,g1\},\\
V&=\{tX,t0,c0\},\\
R&=\operatorname{heads}_L(\{tX,c0\})=\{tX\},\\
\operatorname{closure}_L(R)&=\{tX,t0,c0,g1\}.
\end{aligned}
\]

因此 `g7` 确实在返回版本的闭包之外，`g1` 却在其中。按操作类型直接排除治理操作会得到错误结果，r5 的集合规则可以正确区分两者。

第 287 行也明确解决了 `view.inclusion` 没有 scope 的问题。它取视图中所有文档头和树头的并集，再按 ledger order 取极大元。第 461 行宜直接重复该公式，避免把未经约简的所有 DAG 头理解为返回值。

## 三、B4 独立 kill-point 表

记 `Cₙ` 为完整且有效的原链，包含永久的 `init.request` 和前 `n` 条恢复记录，活动请求为 `Qₙ`。

以下假设开始恢复时 `Qₙ` 已被终局拒绝，账本未初始化，配置和设备有效。两列“下一次”分别从终止后的相同状态独立出发。恢复错误优先采用第 213 行条件的编号顺序。

| 终止点 | 磁盘状态 | 下一次普通 `init` | 下一次恢复 |
|---|---|---|---|
| 获取 `.init.lock` 前、检查过程中 | `Cₙ` | 返回 `Qₙ` 的拒绝 | 重新检查并追加 |
| 构造、随机数生成、签名期间或之后，尚未发布 | `Cₙ` | 返回旧拒绝 | 重新生成请求 |
| 新发布锁创建后、权限设置前 | `Cₙ`，可能有权限不完整的点前缀锁文件 | 返回旧拒绝 | 常规权限下重试，极端 umask 见上文 |
| 临时文件创建后、写入过程中 | `Cₙ` 加不完整临时文件 | 忽略临时文件，返回旧拒绝 | 清理同名临时文件并重试 |
| 临时文件写完或同步完成，尚未链接 | `Cₙ` 加临时文件 | 返回旧拒绝 | 清理后重试 |
| `linkat` 成功，临时名称尚未删除 | `Cₙ₊₁`，临时名称与最终名称指向同一文件 | 采用并同步新记录，处理 `Qₙ₊₁` | `InitNotRejected` |
| 临时名称已删除，目录尚未同步，进程死亡 | `Cₙ₊₁` | 采用并同步新记录，处理新请求 | `InitNotRejected` |
| 链接后、目录同步前发生掉电 | 在上述存储前提下，`Cₙ` 或 `Cₙ₊₁`，可能有临时文件 | 依实际链返回旧拒绝或处理新请求 | 旧链可重新追加，新链返回 `InitNotRejected` |
| 目录同步成功，恢复动作尚未返回 | `Cₙ₊₁`，新请求尚未发送 | 处理新请求 | `InitNotRejected` |
| 普通 `init` 读取新链、展示卡片期间 | `Cₙ₊₁`，无新回执 | 重新检查、展示卡片，使用原字节 | `InitNotRejected` |
| 卡片返回后、发送前 | `Cₙ₊₁`，可能已发布新 journal 条目 | 同步目录，按原请求继续 | `InitNotRejected` |
| 已发送，writer 事务尚未持久化 | `Cₙ₊₁`，状态 `unknown` | 在未初始化账本上重发相同请求 | `InitNotRejected` |
| writer 已持久化 `committed`，回执尚未返回 | `Cₙ₊₁`，账本已初始化 | 返回匹配的提交回执，不重新签名 | `InitNotRejected`，须固定错误优先级 |
| **writer 已持久化 `rejected`，回执尚未返回** | `Cₙ₊₁`，账本仍未初始化，可能残留 `.req` | 返回匹配拒绝并停止 | **完成旧 journal 交接后允许追加 `Cₙ₊₂`** |
| 已收到终局回执，尚未完成 journal 出队 | 链和回执已存在，`.req` 可能仍在 | 按终局回执恢复并完成出队 | 取决于回执，须先解决旧条目 |
| 另一配置先提交，新活动请求仍为 `unknown` | 链完整，账本已初始化 | `InitLedgerNotEmpty`，不发送 | 条件 2 优先时 `InitNotRejected` |
| 活动请求被拒绝后，另一配置先提交 | 链完整，原拒绝仍在，账本已初始化 | 返回原拒绝 | `InitLedgerNotEmpty` |
| 任一阶段账本或原目录丢失 | 永久标记和已有链保留 | `LedgerLost` | `LedgerLost` |
| 任一阶段实例路径不匹配，或打开时发生可检测的替换 | 永久标记和已有链保留 | `InitInstanceMismatch` | `InitInstanceMismatch` |

表中最后两行假设记录本身通过前置结构检查。账本移动后原路径不存在时，实际结果是 `LedgerLost`。使用新路径而与记录中的 `instance` 不符时，才是 `InitInstanceMismatch`。

### 对四项关键不变量的裁定

**永久标记与活动请求。** 在合法进程终止、文件系统遵守上述同步前提、账本历史不回退的模型中，追加协议不会产生无标记状态。每次追加以前一请求被终局拒绝为条件，同一配置也不会同时存在两个尚可结算的首笔请求。不同配置竞争仍由 writer 最终裁决。

**临时文件。** `key_file.rs:71–83,278–299` 生成的名称是 `.init.recovery.1.<16hex>.tmp`，发布锁同样以点开头。严格匹配 `init.recovery.` 前缀时，两者均不会被当作链成员或链损坏。链接后删除临时名称也不会删除最终名称。这符合硬链接和 [unlink(2)](https://man7.org/linux/man-pages/man2/unlink.2.html) 的语义。

**版本 2 与链完整性。** 格式可实现。按 P4b 的大端编码，版本 1 的固定开销为 154 字节，版本 2 增加 36 字节后为 190 字节，仍在 `init.rs:35–36` 预留的 256 字节以内。应保持内部 canonical request 的版本为 1，外层恢复记录使用版本 2。`prev` 必须覆盖上一文件的全部字节，包括其 checksum。缺失中间记录而存在更大编号可以通过目录枚举检出。单独删除末尾记录不能仅凭这条链检出，属于合法终止模型之外的残余限制。

**拒绝与实例检查。** 新增 `InitNoRecord`、`InitNotRejected` 在现有 `InitError` 中均可实现。恢复动作必须在普通 `init` 的无记录创建路径之前分流。`open_store` 的两次实例路径检查、`Store::open` 路径、完整记录验证及发送前的目录同步均可沿用。第 213 行的拒绝优先级仍应明确。

## 四、未覆盖事项

- 严格限定于 B1、B4。未复审 B2、B3、S1–S7、工作量证明及其他规格内容。
- 未运行 Cargo、产品测试、真实进程终止注入、文件系统断电实验或 P7 journal 实现。上述结果来自源码核对、内存模型枚举、状态推演和外部一手资料。
- P4b 提供的文档引用了 §A.2，但其完整原章未包含在指定快照中。本次依据 P4b 明文契约及实际 `key_file.rs` 实现核验发布协议。
- 未修改任何文件，未接触 `target/` 或 `target/p1`。

**最终裁定仍为 BLOCK。** 保留 r5 的追加链方案，修复终局拒绝后的恢复表和旧 journal 条目的交接契约即可，无需重新设计 B1 或推翻 owner 的 B4 决定。
