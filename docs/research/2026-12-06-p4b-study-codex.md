# Deve-Notebook P4b 身份设计研究

**建议把 P4b 的验收边界定在真实密钥文件、真实签名帧和真实 redb 结算。** `init` 首次提交前，所有者端应持久保存首个 grant 的完整签名请求，其中已经固定了人的 `ActorId`、设备、intent 和标签。这样，进程被杀后要做的是重发同一项已经作出的决定。P6 接手会话与 host 进程，P7 接手 CLI、journal 和交互演练。[Phase 2 工作顺序与 P4b 前置条件](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:137) · [P4 验收范围](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:427)

本报告以本地 `main@735fd517629f` 为基线。已只读核对源码和契约，运行公开向量生成器的 `--check`，并从 B5 的 `g1`、`g2` 独立重算了 E1–E4。下文的文件布局、权限默认值和测试分工是设计建议。Rust 生产编码器、P4b 崩溃测试、真实 host 和所有者实物演练均未在本次研究中验收。[向量及其生成方法](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-12-02-s2-vectors/README.md:3)

## Q1　交付层级与验收归属

建议沿用三个已有 crate。`deve-model` 提供纯请求编码、digest 和本地会话证明的消息字节。`apps/deve` 的 `owner` 模块负责 `init` 编排、用根密钥构造 grant/revocation、卡片校验和恢复。设备 `KeyStore` 的本地会话签名能力放在 `owner` 之外。`deve-ledger[store]` 只增加治理读取，继续用 `Store::settle_signed_entry` 和 `request_status` 结算和查询。所有者模块接收窄的创建、读、提交和状态接口，集成测试将它们接到真实 `Store`。这样 P6/P7 可以换接 IPC，根私钥始终由所有者端持有。[计划 Q3–Q5](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:93) · [现有 feature 边界](/Users/develata/gitclone/Deve-Notebook/apps/deve/src/lib.rs:5) · [P2e 的接口和分工](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p2e.md:15)

S2 §1.11 的六项 P4 测试应逐项留下验收归属。[S2 §1.11 原表](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:493)

| S2 要求 | P4b 的直接验收 | 后续验收 |
|---|---|---|
| 第二设备凭证明绑定并提交 | 两把不同的公开测试设备密钥。客户端以预期 repo、挑战和自己的公钥构造消息，签名并严格验签，把验出的 creating key 交给真实 store，提交设备签名的条目。复现会话向量 S1，改 repo、挑战、key 或域均失败 | P6 验 `hello`、新连接挑战、每连接至多一次且须在首次写前绑定、根 key 拒绝、坏证明关闭连接 |
| 所有设备均无有效 grant | 撤销最后的授权，独立生成替代测试设备，用根签 grant 走同一结算入口，再用新设备签一笔实际写入。已绑定设备可以没有 grant | P6 验真实会话，P7 验所有者确认指纹和提交入口 |
| 已撤销设备重发 | 让旧设备的 op 因果过去包含 revocation，核对持久 `rejected`、`Unauthorized:Revoked`，重开后同请求得同回执。另测并发 revocation 的 op 仍可获准 | P5 验 host 在旧 base 上也拒绝签新命令，并仍返回早先请求的回执 |
| 从 host key 的 grant 求 author | 对已准入、未撤销 grant 的作者取集合。零个或多个没有绑定，唯一一个才绑定。覆盖 `g1` 的两个不同作者，以及两份 grant 重复列同一作者 | P5 验命令的 `AuthorNotBound`，P6 验 `hello` 和会话寿命。另一设备凭证明绑定后只提交 signed entry |
| 撤销超过一条 entry | 实测默认模式超限零提交、固定切面的分批、逐批结算、部分撤销和新切面的遗漏警告 | P7 杀真实 CLI，验证从磁盘恢复、进度输出及最终警告 |
| 宽切面、批链、cut 文件和草稿 | 测 32,763 个头的 G9 拒绝、零发送、完整未签输入、批间父边。注入另一 intent 的撤销后，继续链接本行动已提交的尾 | P7 验两仓库各有 cut 文件、错身份报 `JournalCorrupt`、另一行动插入后的真实重启，以及草稿落盘、目录 fsync 和路径输出 |

计划其余各项也有落点。**`init`** 的文件发布、两个进程竞争、同设备跨仓库竞争、grant 提交两侧的杀进程测试在 P4b 做。**普通 grant、按 grant 或设备 revoke** 均用根签帧走 P2e。**密钥文件**沿用 §A 已验收的 Go `age` 双向互操作、work-factor 上限、错误分类、绑定、BIP-39 向量、卡与文件同一身份及错误 nonce，P4b 回归实际调用路径，P7 验命令行错误映射。**卡片与四类恢复**按 Q7 交付。**构建与测量**按 Q8 交付。真实 CLI→host 环路由 P6/P7 完成。仅用内存 `Ledger` 会漏掉发布和事务的失败窗口，提前实现一套临时 CLI/journal 又会形成第二条重试路径。[计划 P4 全项](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:429) · [§A 已验收记录](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:310) · [P5 的 host 拒签测试](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:494) · [P6 的会话测试](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:518)

Needs the owner: yes — 请在 P4b spec 签收这张分工表，尤其是 S2 名列 P4、实际依赖 P7 文件协议的测试。D53 授权的是 batch 2。[D53、D52](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:61)

## Q2　首个 grant 的幂等性

**建议随机生成所有者的 person `ActorId`，把它随原始签名请求持久化。** 第一次从 OS 取 32 字节，遇到保留的 `ActorId::ROOT` 重抽。另行抽取 16 字节 `IntentId` 和 16 字节 request ID。冻结 repo、目标实例、creating key、全部 grant 字段及 envelope、完整有序帧和 S2 digest。人的身份已经在签名的 `authors` 中，不需要另存一个供会话授权使用的 `current_author`。同一个人以后可以被授予另一设备。[B5 §A.2、标识符](/Users/develata/gitclone/Deve-Notebook/docs/work/1b-b5.md:82) · [S2 §1.1–1.2](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:30) · [模型中的保留 Actor](/Users/develata/gitclone/Deve-Notebook/crates/deve-model/src/id.rs:17)

建议在同一规范 store 目录上，以独立、稳定、永不删除的进程锁串行化 `init`。持锁后重读磁盘，采用已经发布的根和首个请求。两个仓库仍用 §A.2 各自竞争同一个 `device.key`，共享胜出的设备密钥。若两个调用明确指定了相冲突的身份或字段，后到者报告差异。仅依赖 redb 的独占锁太晚，仅按 grantee 找“一个现有 grant”也不够。两个不同 intent 可以产生两个合法 grant，两个不同 person 可以让下一次会话失去唯一 author。反过来，首个 grant 后来被撤销，也不能触发 `init` 再授权。[P4 的两种竞争](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:435) · [S2 的作者集合规则](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:65)

重试使用同一 `(repo, creating_key, request_id, digest)` 和同一实例。`unknown` 可发送原字节，`waiting` 重判原字节，匹配的 `committed` 表示该步完成。`rejected` 是该行动的终局失败，`RequestConflict` 或 digest 不合须保留材料并报告。提交结果不确定时关闭旧 store 句柄，重开后查询或重发。**P7 将这同一份 canonical request 连同原创建键、ID、digest、实例写入 §1.8 journal**，先发布再发送，恢复出首个 grant 后继续 `init`。不重签很重要，B5 允许同一 body 有不同有效签名，而 S2 digest 包含签名。[S2 §1.7](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:279) · [journal 的实例与键校验](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:372) · [`init` 的恢复特例](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:386) · [store 的停止规则](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/store/settlement.rs:55)

舍弃从设备 key、根公钥或 `RepoId` 直接取 person ID 的方案，它们将设备、根权限或仓库与人绑定。专门加域来派生 person ID 可以省一次随机抽取，却会新增长期身份派生规则和测试向量，仍然省不掉冻结 request ID 和帧。只存 `OpId` 也恢复不了创建键、请求 ID 和原签名。[B5 §A.4](/Users/develata/gitclone/Deve-Notebook/docs/work/1b-b5.md:124) · [架构的 Actor 定义](/Users/develata/gitclone/Deve-Notebook/docs/architecture.md:33)

Needs the owner: yes — 首次 person 的来源、首个请求的本地留存及幂等规则需要签收。推荐方案不新增身份哈希域，也不扩充 Op v1。

## Q3　pin、descriptor 与每个崩溃边界

建议给 P4b 传入明确的**每设备目录、每仓库可信配置目录、所有者根文件位置、store 目录**。P7 决定这些目录的产品路径。根文件在 host 数据卷之外。可信配置可采用以下相对文件名和格式，均为本报告提案。[§A 对路径的分工](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:25) · [S1 §1 的外部 pin](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s1.md:44)

| 文件 | 建议字节与职责 |
|---|---|
| `repo.pin` | 恰好 32 字节原始 `RepoId`。host 每次打开都由可信 CLI 配置传入。恢复时采用独立可信备份或所有者给出的预期值。 |
| `repo.descriptor` | 恰好 48 字节，`root_key[32] ‖ nonce[16]`。检查公钥有效，重算 `SHA-256(TAG_REPO ‖ root_key ‖ nonce)`，与 pin 相等。 |
| `init.prepared`、`init.request` | 同一份不可变记录的两个发布阶段。建议编码为 `u16be(1) ‖ repo[32] ‖ blob(instance_realpath) ‖ creating_key[32] ‖ request_id[16] ‖ digest[32] ‖ blob(canonical_request) ‖ checksum[32]`。`blob` 用 S2 的大端 `u32` 长度，checksum 用 §1.8 同式的整记录 SHA-256，覆盖创建键和 ID。读回须检查长度、尾字节、实例、digest、根签名和首个 grant 的字段。它只保存公开身份材料及已签请求。 |

这里的信任来自配置的来源。随未知数据库一起送来的 pin 和 descriptor 即使彼此吻合，也不能建立首次信任。库的 `open_or_create_for_init` 要求调用方分别读取两个可选输入，只把真正不存在的文件作为 `None`。坏长度、权限错误、无效公钥、冲突都应显式失败。两者冲突在碰根文件前报 `IdentityConflict`。任一存在、根文件缺失报 `IdentityNeedsRestore`。两者均缺时，只有 `init` 自己的可信本地根位置可以采用已发布的根。[B5 §B.2](/Users/develata/gitclone/Deve-Notebook/docs/work/1b-b5.md:300) · [§A.5 的采用规则](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:224) · [实际入口](/Users/develata/gitclone/Deve-Notebook/apps/deve/src/root_file.rs:160)

**建议的顺序如下。** 所有已存在的输入都先读、先校验。每个新文件走同目录临时文件、独占创建、写全、文件 fsync、无替换发布、目录 fsync。沿用 §A.2 的固定锁、按最终名精确清理临时文件、持有目录描述符和权限检查。私有目录用 0700，文件用 0600。首次依赖新目录前同步其父目录，接手另一进程刚创建的目录也如此。[§A.2 发布协议](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:39) · [目录发布和既有 P7 缺项](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:290) · [现有发布原语](/Users/develata/gitclone/Deve-Notebook/apps/deve/src/key_file.rs:225)

| 杀进程的位置 | 下一次 `init` 的动作 |
|---|---|
| 建目录、建锁或取得锁后 | 重新取得同一锁，同步父目录并重读各输入。锁文件保留，进程退出释放锁。 |
| `root.age` 生成、加密、临时文件验开至发布前 | 两个可信输入均缺且最终根文件缺失时可以重做。已经有期待身份时走恢复。 |
| 根文件已链接，尚未清临时名或目录 fsync，或尚未创建设备 key | 解密已有根，校验 payload，清本最终名的遗留临时文件并同步目录。错误口令停止。 |
| `device.key` 发布前、发布后、尚未写 pin | 在设备级锁下完成或采用已有设备 key。两仓库并发也取得相同公钥。已有首请求时设备键必须与原创建键相符。 |
| 写 pin 前后，或 pin 已有而 descriptor 尚缺 | 从已验证根恢复相同公开字段，只补真正缺的文件。也测试只存在可信 descriptor 的恢复输入。 |
| 写 descriptor 前后，或抽取 actor、intent、ID、签好帧但尚未发布 `init.prepared` | 重验公开身份。尚无最终准备记录、从未发送时可重新准备。已有准备记录就取其原字节。 |
| `init.prepared` 已链接但目录未同步，或尚未 `Store::create` | 先使记录目录持久，再把公开 descriptor 和独立 pin 交给 `Store::create`。 |
| 临时 redb 创建、`meta` 事务提交、关闭，至最终链接前 | S1 在 `.ledger.redb.lock` 下清临时库并重建。最终库已链接而目录未同步时，正常 open 同步目录并检查 schema、descriptor、pin、limits。 |
| store 已成功打开，尚未将 `init.prepared` 发布为 `init.request` | 在同目录无替换链接成最终名并 fsync，再清准备名并 fsync。两名都存在时查验为同一记录再收尾。**最终名持久后才允许发送。** 这也区分了首次建库和已绑定仓库丢失 ledger。 |
| 首次提交前、提交中、提交后但还没收到或处理回执 | 由原四元组查询或重发，得到旧状态或整个已提交事务。只有匹配的 committed 回执完成该步。 |
| 回执后，或可选卡片演练的任何位置 | 复用已经结算的 grant。卡片演练可单独重来。P7 另验 journal 发布、出队、完成记录和丢回包的窗口。 |

`init.prepared` 与 `init.request` 的分界有具体用途。已绑定记录存在但 `ledger.redb` 消失，应报 store 缺失并恢复备份；已有库却缺少可验证的首次行动，也不能按空授权集合补发 genesis。合法的 `init` 进程崩溃不会产生后者，因为准备记录先于建库。正常打开或恢复已有 ledger 只依赖独立 pin 和 S1 数据。把 pin 取自 `meta`、遇到损坏即重建、用普通覆盖式 rename，都会破坏上述判断。另须注意 `Store::create` 对已存在的库走 open 路径，因此调用方仍须核对传入的公开 descriptor。[store 创建与打开源码](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/store/lifecycle.rs:23) · [存储绑定的实际检查](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/store/lifecycle.rs:119)

P4b 应在上述边界用真实子进程、确定性屏障及随机杀点验收，并让竞争进程使用不同的公开候选种子，以便发现错误的双重创建。证据覆盖 `Durability::Immediate` 下的进程崩溃。断电持久性另需相应证据。[计划 Principles](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:69)

Needs the owner: yes — 外部配置字节、首次请求记录的校验范围、两阶段发布和已有数据缺件时的恢复行为都是新持久契约。S1 表、根 payload、纸卡和 Op v1 均可沿用现有格式。

## Q4　digest 编码器

**建议 `deve-model` 直接使用工作区已锁定的 `sha2 0.10.9`，同时提供规范字节输出和 digest。** 用一个按片段输出的编码函数，落盘时接字节缓冲，哈希时接 `Sha256::update`。单独求摘要不必再复制一份最多 16 MiB 的请求。现有 model 没有运行时依赖，这对独立 wasm 客户端是实际新增的依赖边。L2 的 macOS arm64 release 记录为 `sha2` 增加约 8 KB 代码与常量，无常驻堆分配。P4b 应补 `cargo build --locked -p deve-model --target wasm32-unknown-unknown`、独立依赖树及实际调用编码器的 wasm 消费方体积差值。[model 的无 I/O 约束](/Users/develata/gitclone/Deve-Notebook/crates/deve-model/src/lib.rs:1) · [model 清单](/Users/develata/gitclone/Deve-Notebook/crates/deve-model/Cargo.toml:1) · [锁定版本](/Users/develata/gitclone/Deve-Notebook/Cargo.lock:1601) · [L2 体积测量](/Users/develata/gitclone/Deve-Notebook/docs/work/1b-b5-impl.md:51)

建议类型为带 `repo` 的 `RequestV1` 和显式的 form。P4b 提供 `SignedEntry(非空、有序、借用的原始帧)`，P5 加 `Command(有类型的方法、版本、author、args)`。用显式 wire tag，不能依赖 Rust 枚举序号。signed entry 的字节为：

```text
u16be(1) ‖ repo[32] ‖ 0x02 ‖ u32be(frame_count)
         ‖ Σ (u32be(frame.len) ‖ frame)
digest = SHA-256(TAG_REQUEST_DIGEST ‖ 上述字节)
```

`frame` 包括原 `body_len`、body 和签名。保留顺序、重复项和验签失败的帧，检查长度转换溢出。request ID、creating key、JSON、base64 均不进入 digest。P5 的命令固定取 `0x01`。本次从 L0 独立构造得到 E1–E4 长度 **387、716、716、387**，四份完整字节和摘要均与签入向量相同。P4b 仍须由生产 Rust 入口复现 E1–E4，P5 接 C1–C5，P6 验双方重算和 `DigestMismatch`。[S2 §1.4](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:114) · [S2 §1.10](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:447) · [现有测试侧 encoder](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/tests/settlement/mod.rs:56)

`TAG_REQUEST_DIGEST`、`TAG_LOCAL_SESSION` 分别由 model 的请求、会话消息模块定义一次。B5 的五个常量保留在 ledger。下游 Rust 测试汇集实际常量，按**不同下标**断言值不同、互非前缀、仅以一个 NUL 结尾。启用 store 时连 `TAG_RECEIPT` 和 delivery tag 一并检查。S2 的旧 Python 循环会跳过相等值，record-vector 脚本另有显式去重。设备 `Domain` 可新增封闭的 `LocalSession` 分支，签 §1.2 的 99 字节消息，用现有 B5 严格验签。舍弃“每个适配器自行哈希”的方案，以免调用者各自处理域和前缀。`enrol::request_digest` 已有独立 enrolment 域，不能复用。[B5 五域](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/hash.rs:10) · [Rust 前缀测试](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/tests/properties.rs:512) · [九域检查](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-12-05-s1-record-vectors/gen_record_vectors.py:80) · [设备签名域](/Users/develata/gitclone/Deve-Notebook/apps/deve/src/device.rs:23) · [enrolment digest](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/enrol.rs:136)

Needs the owner: no — 两个域及其字节已由 S2 签定，按向量实现无需新域或 Op 版本。工作项须登记 model 新增的直接依赖和实测成本。

## Q5　治理切面、grant 和作者读取

**建议提供一次读取返回同一切面的治理头、grant 和已准入 revocation。** 内部接口可取 `tip` 或显式 `F`，可按 grantee 过滤，以 `OpId` 排序。`tip` 在一次 redb 读事务内固定。分页或恢复带回相同 `F`，签名、解锁、等待用户期间释放读事务。显式 `F` 先检查每个头均已准入，`identity.grants` 没有分支可见性过滤。现有 `Store::revocations_of` 能查单个 grant 的当前撤销，每次调用各开 read view。将多次调用拼起来会混合切面。[S2 catalog 的 `identity.grants`](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:1155) · [显式 Frontier 的校验](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:1123) · [现有 store 读取](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/store/reads.rs:23)

建议定义 `C(F)` 为含 `F` 自身、沿 `parents ∪ auth_deps` 闭合的已准入集合。历史切面只纳入 `C(F)` 中的 grant 和撤销。**治理头建议取其中 Repository-target ops 在 ledger 因果序下的极大元**，包括 Anchor。这样签出的第一笔 revocation 的父边能覆盖切面内所有待撤 grant。只枚举目标设备的 grant、只看直接 `parents`、读 `heads(MAIN)` 都有反例，特别是经 `auth_deps` 或别的 DAG 间接支配的治理 op。S1 明文规定 `heads` 表没有 Repository 行。[B5 §B.3](/Users/develata/gitclone/Deve-Notebook/docs/work/1b-b5.md:312) · [S2 对 `heads_L` 的定义](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:608) · [S1 `heads` 的范围](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s1.md:302)

实现可放在新读模块 `store/identity_reads.rs`，协调一个模块声明即可。按现有 `grants_by_grantee`、`revocations_by_grant` 做前缀读取，从已准入 `dag_log` 解出 grant。P2b 前在测试库以精确遍历作答，合入后经稳定的 L 可达性查询过滤和求头。P4b 不应另建治理表、改 `reach_*` 行或与 P2c 共同改 `engine.rs`。参考侧用内存 `Ledger` 独立遍历，在固定种子的多种到达顺序、重开和从 primary 重建后比较结果。覆盖空切面、头本身、多个并发头、Anchor、跨 DAG `auth_deps`、切面之后的 grant/撤销、同 grant 多次撤销、pending/rejected，以及两页之间有新提交。宽切面须记录读取量和峰值，避免把两两遍历的成本带进正常读路径。[S1 派生表](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s1.md:282) · [现有前缀读取原语](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/store/disk.rs:158) · [P2b 探针](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p2b.md:60) · [D55 的独立参考边界](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:44)

会话作者只取 host key 所有已准入、未撤销 grant 的 `ActorId` 并集。这里不按期限、能力或标签筛选。期限、分支、能力是 P5 在签每条命令前的另一项检查。绑定在会话寿命内固定，所以空库会话提交首 grant 后，下一次会话重新推导作者。[S2 §1.2–1.3](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:65) · [S2 §2.6](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:810)

Needs the owner: yes — 请明确治理头的集合与极大关系。不同选择会改变 `parents`、签名、`OpId` 和请求 digest。只读接口本身不需要新增持久表。

## Q6　`--batch` 撤销

**P4b 交付撤销算法和结算，P7 交付可崩溃恢复的 CLI 文件协议。** 首先在同一 `F` 枚举目标 key 尚未撤销的 grant，按 grant ID 排序。零个则零发送。第一帧以治理头为 `parents`，其余逐帧成链。每个 body 在签名前检查 G9，默认路径对完整 canonical entry 检查 16 MiB。超限返回 `RevocationTooLarge` 并给实际字节、上限和 grant 数。以 S2 的 `r1` 形状，32,762 个头的 body 为 1,048,558 字节，32,763 个头为 1,048,590 字节，后者在发送前返回 `BaseNotRepresentable`。P4b 返回 `0x0011` 所需字段及完整未签输入，P7 保存草稿。60,349/60,350 的 entry 边界也须用实际帧复测，这两个数只适用于相应夹具形状。[S2 §6.2](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:1179) · [S1 `0x0011` 字段](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s1.md:207)

显式分批固定原 `F`、intent、reason 和候选范围，每批有自己的随机 request ID、digest 和冻结帧，轮到该批才签，每次调用解锁一次。只有本行动的匹配 `committed` 回执才推进进度，下一批的首帧取**上一已提交批记录里的最后一个 revocation `OpId`**。他人用不同 intent 撤销同一 grant 不能代替本批回执或尾。已签未定批须先恢复；以后尚未签的批可排除原候选中已被撤销的 grant。拒绝或未结算就停并报告。结束后在新切面列出 `F` 外仍未撤销的 grant，由所有者决定是否另起行动。批间部分撤销是 D50 接受的产品行为。[批记录、恢复与最终核对](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:1189) · [D50](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:91)

P4b 用类型化的 cut、批记录、冻结请求和真实 store 测试“给定这些材料后如何继续”，并产生已提交、待定、待发送三类进度。P7 实现 `journal/<hex>.cut`、`.cut-<k>` 和逐批 `.req`，按 repo、实例原始路径和设备隔离。P7 还须验证 checksum、身份和 reason，持整轮 cut 锁，执行 §1.8 的 inode 核对、无替换发布、目录 fsync 和清理。特别要杀在**批记录与 `.req` 只发布一个**的窗口，证明普通 journal 恢复在发送或出队前能取得原帧与本批身份。仅从账本找“最近的撤销”会在另一个行动插入时接错链。[journal 发布与接管](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:318) · [cut 文件要求](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:1190)

Needs the owner: yes — D50 的原子默认值和部分撤销语义已定。需要签收的是验收分期，以及 P7 对 cut、批记录持久字节和双文件崩溃窗口的补充。

## Q7　纸卡和恢复演练

**建议把“已验证”定义为本次全量复录成功的结果，默认不持久化。** P4b 接收与刚生成的卡相独立的一次输入，要求版本、全部 24 个英文词、nonce 和打印的 `RepoId`。调用 `PaperCard::decode` 检查词数、词表、BIP-39 checksum、原始熵和卡自身的 repo，再比对可信 pin 及预期公开 descriptor。整套通过才返回 `Verified`。跳过、取消、中途退出或任何一项错误都不能得到该结果。演练无需写新根文件。P7 负责隐藏原卡、提示完整复录和显示结果。把刚编码的同一对象直接 decode 只能验证 codec；落一个永久 `verified=true` 会让过时或丢失的纸卡继续显得可用。[计划纸卡要求](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:459) · [§A.5 的独立 pin](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:200) · [卡片 decode 与 restore](/Users/develata/gitclone/Deve-Notebook/apps/deve/src/paper_card.rs:71)

| 损失 | P4b 应交给所有者的操作说明，并用公开种子演练 |
|---|---|
| 机器丢失 | 从异地 `.age` 加口令，或从全卡加新口令恢复根，核对独立 pin。另从独立备份恢复 ledger，并核对已知历史。设备 key 也丢失时，单独生成新设备，核指纹、授权，撤销旧 key 的全部 grant。 |
| 口令丢失 | 用完整卡恢复相同 seed、nonce、`RepoId`，在新的安全目标以新口令写 `.age`，验开后再采用。保留旧密文。只有旧密文时无法恢复根。 |
| 卡片丢失 | 解密可信 `.age`，由同一 seed 和 nonce 重制卡，再完整复录。旧卡可能落入他人手中时进入下一行。 |
| 卡被复制，或 `.age` 与口令同时暴露 | v1 没有根轮换。新建新根、新 `RepoId` 的仓库，只迁入所有者认可的内容，重新授权设备并分发新 pin。旧签名历史归旧仓库，修改口令收不回已有根副本。 |

所有实际恢复都应走 §A 的 `restore` 入口，保留来源与已有目标。自动验收使用公开种子和隔离目录，覆盖错误 pin、错误 nonce、不同仓库的有效卡、已存在的不同根文件，以及恢复后新设备能写、旧设备的因果后继被拒。**真正的纸卡抄写和全量复录、从独立渠道核对 pin 与新设备指纹、输入真实口令、确认备份可恢复，以及泄露后选择可信内容和分发新 pin，只能由所有者亲手完成。** 可以记录日期、构建和公开仓库标识，不记录词、种子或口令。[四类损失原表](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:464) · [D49 的 restore 入口要求](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:105) · [指纹的人工核对责任](/Users/develata/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:125)

Needs the owner: yes — 请确认 `Verified` 是否只具有本次演练的效力。若要求跨重启显示，需另定绑定 `RepoId` 的本地记录和失效条件。真实卡及备份的人工验收也由所有者完成。

## Q8　首个 grant、构建、测量与旧库

**首个 grant 要将 B5 强制字段与产品默认权限分别写清。** 建议用以下具体值作为 spec 的待签默认值。[B5 §A.6](/Users/develata/gitclone/Deve-Notebook/docs/work/1b-b5.md:186) · [B5 §B.4](/Users/develata/gitclone/Deve-Notebook/docs/work/1b-b5.md:354)

| 字段 | 建议 |
|---|---|
| Envelope | `rules=1`、预期 repo、`target=Repository`、`branch=MAIN`、`signer=root_public_key`、`author=ActorId::ROOT`、`grant=None`。新仓首 grant 的 `parents=∅`、`auth_deps=∅`，intent 取 Q2 的冻结值。 |
| Grant | `grantee=本机设备公钥`，`authors` 恰含 `(随机 person ActorId, Person, "owner")`。设备 `label="local-device"`，与 person label 分开。两者都按 UTF-8 的 128 字节上限检查。`enrolment=None`。 |
| 权限 | 建议首次所有者设备取 `main=true`、`proposals=Any`、`caps=ALL_V1=0x001f`、`lease_term=0`，使它能在所有分支执行 v1 的五项普通能力。`UNDO_ANY` 和未来 proposal 分支的权限是明确代价。选择仅 MAIN 或去掉 `UNDO_ANY` 也合法，但对应操作需要所有者再次签发授权。 |
| 后续治理 | 普通 grant 使用明确治理切面、intent 和调用者确认的 B5 字段。按 grant 撤销须确保目标 grant 在因果过去中，按设备撤销走 Q6。构造时复用既有 codec、静态检查及绑定检查。`check_static` 对手工构造值并不重做解码阶段的全部边界检查。 |

**creating key 始终取已经验证的会话设备键。** 首 grant 通常取默认 host key；显式绑定另一设备时取该设备键，即使它还没有 grant。根只签 `Grant`、`Revocation`，不能用于 `session.bind`。一般 signed entry 的 op signer 也不决定请求命名空间。根签 API 宜只接受这两种治理载荷，沿用严格验签；本地首次行动记录不承担 Phase 5 远程 enrolment 签发记录的职责。[S2 §1.2–1.3](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:83) · [B5 授权实现](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/authz.rs:88) · [静态检查的前置条件](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/check.rs:10) · [严格验签](/Users/develata/gitclone/Deve-Notebook/crates/deve-ledger/src/crypto.rs:60)

**构建和测量应给出各自能证明的结果。**

- **P4b** 验默认及 `--no-default-features` 构建，核对 server 的 normal/build 树没有 `age`、`bip39`，验证 wasm。移开根文件，用独立 pin 成功 `Store::open`，并在缺根时验证所有者 `init` 得到 `IdentityNeedsRestore`。§A 已记录单次解锁峰值，logN 17 为 138,231,808 B，18 为 272,465,920 B。它还保留上游 `age` 明文缓冲、临时 unlock 路径、Linux casefold、另一 UID 等已知残项。[§A 构建、测量及残项](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:317) · [§A Known residuals](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:344)
- **P6** 用真实 host 验无根文件重启，并在同一台机器、同一 OS 用户下让 host 与真实解锁重叠，采集同一时刻的联合峰值，注明平台、工作负载和 logN。两个进程分别运行的峰值相加不能给出这项测量。D47 的序列化单位是 OS 用户。[P4 实测要求](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:472) · [D47](/Users/develata/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:130)
- **P7** 在实际 owner 命令可达后，用同 target、release profile 和 strip 设置比较最终二进制。现在的 `main` 只打印提示，链接器可删除未调用的 owner 代码。P4b 若测主动调用库函数的小程序，应单列其结果。[当前二进制入口](/Users/develata/gitclone/Deve-Notebook/apps/deve/src/main.rs:1) · [§A 对二进制体积的结论](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:326)

**P2b 前创建的库只作测试库。** P2b 合入后，已标 schema v1 却缺 `reach_*` 的库应报 `StoreCorrupt`。`SchemaUnsupported` 留给未知 schema 版本。`init` 不应在原路径补表、清库或覆盖它。用新目录建立完整 v1 库验收首个生产 grant，另留旧测试库验证拒绝路径。S1 也指出 redb 打开时可能改写头部，底层 open 不能被承诺为逐字节无写入的鉴定工具。[P2b 的 schema 与 P4b 顺序](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p2b.md:56) · [并行工作边界](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p2b.md:233) · [S1 打开路径勘误](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s1.md:665)

Needs the owner: yes — 首设备的范围、`UNDO_ANY`、租约和默认标签决定实际授权及永久签名帧的字节。它们可在现有 Op v1 内选定。若改字段布局、根 payload、哈希定义或跨 crate 依赖方向，则另触发仓库的批准规则。[仓库批准边界](/Users/develata/gitclone/Deve-Notebook/AGENTS.md:28)

## 已接受文档之间的矛盾与缺口

1. **P4 的测试列表跨了三个交付层。** 计划将 P4 截在 engine-facing calls，S2 却在 P4 下列出绑定会话、cut 文件、重启和草稿路径。§A.5 又将纸卡交互演练交给 P7。需要在 spec 中给每项保留一个最终验收人和阶段。[计划 P4](/Users/develata/gitclone/Deve-Notebook/docs/work/2.md:478) · [S2 §1.11](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:493) · [§A.5](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:207)
2. **首 grant 的恢复缺一个可重放的行动身份。** 文档规定随机 request ID、逐字节重发和会话 author 推导，却没有固定 person 来源、首次字段、冻结位置，或 P7 对该请求采用的本地 `method/target`。普通 `grant` 的完成记录与 `init` 的恢复特例需要能区分。[S2 §1.7](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:279) · [§1.8 的重跑规则](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:386)
3. **库采用规则和外部文件布局之间有空档。** §A.5 支持只有 pin 或只有 descriptor，S1 要求每次 open 有独立 pin。二者未定文件字节、各自发布时点，以及如何区分“首建尚未完成”和“已用仓库丢了 ledger”。S2 §8 也缺少损坏的本地公开配置或初始化记录的精确映射，已有 `IdentityConflict`、`RootPinMismatch`、store `PinMismatch` 和 `StoreCorrupt` 含义各异。[§A.5](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:224) · [S1 §1](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s1.md:44) · [S2 §8](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:1328)
4. **治理头缺精确定义和生产读取。** S2 要求它们成为已签 `parents`，S1 明确不将 Repository 放进 `heads`。需固定 Anchor、间接 `auth_deps`、包含头自身的历史切面，以及固定切面的分页语义。[S2 §6.2](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:1179) · [S1 §4](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s1.md:302)
5. **批恢复有内容要求，缺跨文件发布细则。** 第一批的起点是可能有多个头的 `F`，后续批的起点才是单个尾。两者在批记录中的编码、cut 文件名哈希中变长实例路径的编码，以及 `.cut-<k>` 与 `.req` 半发布时的恢复，都值得给出字节向量和杀进程测试。[S2 §6.2](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:1189)
6. **向量和测量的旧归属需要更新。** S2 §1.10 把 Rust 向量笼统列为 P5/P6，后来的 P2e 已明确 E1–E4 必须先于 P4b 首 grant。计划 P4 列出的完整二进制增长和联合峰值，§A 实施记录已分别指向 P7 与 P6。任一较早的库测试或夹具测量，都应保留其实际证据范围。[P2e 明确移交项](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p2e.md:304) · [S2 §1.10](/Users/develata/gitclone/Deve-Notebook/docs/work/2-s2.md:485) · [§A 测量记录](/Users/develata/gitclone/Deve-Notebook/docs/work/2-p4.md:323)