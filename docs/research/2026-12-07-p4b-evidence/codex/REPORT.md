# P4b 身份实现与验收记录

工作树 `p4b-identity`，基线 `5e1786018ce5d75698835839fb692fa25f5b2c91`，2026-12-07。交付形式为本地工作树改动。按交接的写入范围，验收记录放在本工作树的 `target/p4b-evidence/`。所有 P4b 密钥测试使用 L0 的公开种子和临时目录。

## 公共 API

| crate 或模块 | 新增入口和返回值 |
|---|---|
| `deve_model::request` | `RequestV1`、`RequestForm::SignedEntry`、`SignedEntry`。构造函数 `RequestV1::signed_entry` 检查非空和各个 u32 长度。方法 `emit`、`encode`、`encoded_len`、`digest` 共用一个切片编码器。另有 `TAG_REQUEST_DIGEST`、`record_checksum`、`RequestError::{Empty, Length}`。 |
| `deve_model::session` | `proof_message(RepoId, &[u8; 32], SignerKey) -> [u8; 99]` 和 `TAG_LOCAL_SESSION`。签名后端在裸消息前加一次标签。 |
| `deve_ledger::store::identity` | `Store::{identity_empty, identity_closure, identity_cut, identity_author}`。输入 `Cut::{Tip, Frontier}`、`Grants::{None, Key, One}`。输出 `IdentityCut`（含读数）、`GrantAtCut`、`AuthorRead`，以及 `AuthorRead::session_author(host, session)`。`IdentityError::{UnknownBase, Store}`。 |
| `deve_app::device` | `Domain::LocalSession` 和 `DeviceKey::open`。缺失密钥时 open 报错。设备签名不依赖 owner 功能。 |
| `deve_app::root_signer` | `RootSigner::{new, repo, grant, revoke}`，输入是类型化的治理数据。`RootSignError::{Invalid, BaseNotRepresentable, RoundTrip}`。对每个 body 检查静态规则、根绑定、G9 和生产解码往返，然后签名。 |
| `deve_app::identity_store` | `Entry::{new, repo, key, digest, frames, encoded_len, encode, matches}`。独占接口 `IdentityStore::{create, open, repo, empty, status, cut, author, settle, close}` 由 `Store` 实现。`SubmitError::{InitLedgerNotEmpty, JournalCorrupt, Store}`。 |
| `deve_app::init` | `init`、`Locations`、`Mode::{Create, Adopt}`、`Presented::{Shown, Verified}`、`CardRefused`、`Initialized::{Created, Adopted}`、`ChangedDevice` 和 `InitError`。Created 带首请求回执，Adopted 带本机授权与默认作者。 |
| `deve_app::entries` | `grant`、`revoke_grant`、`revoke_device`、`DeviceRevocation`、`DevicePlan::final_check`、`GovernanceAction`、`Draft`、`EntryError`、`REQUEST_LIMIT`。G9 草稿保留 cut、原始父集、intent、目标、撤销原因和 S1 `0x0011` 的字段。 |
| `deve_app::entries::batch` | `begin` 冻结原 cut 的数据。`prepare` 返回 `Progress` 与 `Preparation::{Ready, Rejected, Waiting, Complete}`。`ActionRecord`、`BatchRecord`、`Invocation`、`Prepared::entry` 和 `send` 用于交给调用者保存与发送。 |
| `deve_app::drill` | `drill(CardInput, RepoId, Descriptor) -> Result<Verified, DrillError>`。`Verified` 由本次完整重输创建并绑定仓库。`DrillError::{Card, Pin, IdentityConflict}`。 |

S2 §8 新增七个错误码，分别为 `RepoConfigCorrupt`、`InitRecordCorrupt`、`InitDeviceChanged`、`InitInstanceMismatch`、`InitLedgerNotEmpty`、`LedgerLost` 和 `NotAGrantAtCut`。沿用的结果包括 `IdentityConflict`、`IdentityNeedsRestore`、`UnknownBase`、`BaseNotRepresentable`、`RevocationTooLarge`、`JournalCorrupt`、`RequestConflict`、`RepositoryMismatch` 及原存储错误。`InitDeviceChanged` 附经验证的 person、grant、原命名空间请求状态。签名、I/O、展示拒绝和异常结算由本地 Rust 错误类型表达。

## 初始化和持久化顺序

1. 通过 §A 的私有目录检查打开或建立配置目录。每次运行都先 fsync 其父目录，然后锁定配置中的 `.init.lock`。以同一个目录文件描述符读 `repo.pin`、`repo.descriptor` 和 `init.request`。严格检查长度、版本、尾随数据、校验和、请求摘要与内外两处仓库 ID。create 路径遇到已有记录而 pin 缺失，返回 `RepoConfigCorrupt`。
2. create 路径已有记录时，只打开原设备密钥，暂记缺失或不匹配。首次创建或 adopt 时走 §A 的设备 publication。设备密钥首次发布前还会同步其目录的父目录。通过 §A 的 `open_or_create_for_init` 取得根载荷，依次发布 pin 和 descriptor。adopt 以所有者独立给出的 ID 约束根文件。
3. 无记录的 create 以 0700 建立存储目录，即便目录已存在也 fsync 其父目录，解析真实路径，再调用 `Store::create`。S1 自行提交并关闭临时数据库、硬链接正式文件、删除临时名并同步存储目录。有记录的 create 先核对真实路径，仅调用 `Store::open`，打开后再比较真实路径。持久替换返回 `InitInstanceMismatch` 并关闭句柄，缺失返回 `LedgerLost`。adopt 仅打开已恢复的账本，读出本机作者后关闭。
4. 第一次创建要先确认账本为空，再挑选非零 person ID、intent、request ID，构造默认首授权、签名并冻结。首授权的标签默认为 `owner` 和 `local-device`，能力为 `ALL_V1`。记录使用 r4 的大端字段、未加标签的请求和末尾 SHA-256。配置文件均用 §A.2 的暂存文件写入、文件 fsync、硬链接发布、删除临时名、目录 fsync。接纳已存在的文件也同步目录。重试核对整份首授权形状和根签名，然后才会返回设备变化及其标识。
5. 用原仓库、创建键、请求 ID、digest 查状态。已提交的匹配回执直接完成。其他状态先调用同步展示器。拒绝展示保留记录。对 unknown，展示返回后再 fsync 配置目录，在同一排他句柄上查空并从冻结字节发送。通用 `IdentityStore::settle` 对原始提交和重发都先返回匹配终态或冲突，再对含父集和 auth_deps 均空的合法根签 Grant 执行空库约束。一个空库内的一条请求可含两份 genesis Grant，P2e 一次结算整条请求。
6. Store 的单写者锁覆盖开库至结算结束。已打开的句柄在返回结果或错误前显式 `close`，随后配置文件锁随作用域释放。adopt 返回当前有效授权和作者，也能用于已恢复但尚未给本机授予权限的账本。

测试的 recording seam 把请求真正交给 redb，统计根签名、卡片回调和发送次数，保存每次发送的规范字节。在首发处，它读取磁盘上的冻结记录并逐字节核对，要求卡片已返回、随后真实的目录 fsync 已成功。批次发送也逐字节核对调用方已经收到的 Prepared。进程测试的 20 个确定性 SIGKILL 点如下。另有随机抽取的 4 个边界和根发布过程中的 3 个随机毫秒偏移。

```text
config-directory        init-lock           temp-created         device-linked
device-published        root-temp           root-linked          root-published
pin-published           store-directory     inside-store-create  store-open
record-linked           record-published    in-presenter         card-returned
record-synced           trial-before-commit commit-before-reply  settled
```

`inside-store-create` 使用 S1 的熵回调。`trial-before-commit` 使用 P2e 的时钟回调。`commit-before-reply` 在真实结算返回后、调用方收到结果前中止。另测实例核对后移动账本、换成同仓库另一个空库的符号链接、父目录 fsync 失败、两个配置竞争和交错发送。

## 身份读取

每个公共读方法只持有一个 redb 快照，其结果离开快照后才交给调用者签名或展示。显式 frontier 先逐一验证已准入，再用共享 visited 集合遍历 `parents ∪ auth_deps`，包含起点。tip 的闭包是全部已准入操作。仅当调用者要求完整闭包时才枚举 `ops`。求 tip 的治理头直接流读 `grants_by_grantee`、`revocations_by_grant` 的根操作。显式 cut 从本次闭包遍历收集候选。随后从全部候选的依赖共用一个 visited 集合走两类边，删除可由其他候选到达的候选。余下的最大根签操作就是 (c) 的头。遍历的帧解码次数为 `O(|C(F)| + |edges|)`。输出父集按 `OpId` 排序。显式 cut 的授权与撤销还要按闭包过滤。

判空按顺序检查三张表的首行。无论 admitted、parked、held 或 rejected，成功保存的 op 都写入 `ops`。非 admitted 帧另存于 `pending_frames`。请求的 committed、rejected 回执和 waiting claim 在 `requests` 都有主记录。请求分块及 claim 的反向索引由该主记录派生。合法的仅含元数据的仓库为空。[操作写入](../../crates/deve-ledger/src/store/engine.rs) · [请求写入](../../crates/deve-ledger/src/store/requests.rs) · [实现](../../crates/deve-ledger/src/store/identity.rs)

作者读取流读指定设备的授权前缀，逐授权排除已有准入撤销的项。所有剩余授权共同只列出一个不同 actor 时返回它，遇到第二个就可结束。多作者仍可返回 `has_grant = true`，租约、能力和 scope 均不参与此读。其他设备的会话无默认作者，用本机键证明仍可绑定唯一作者。

## A–F 和负对照

| 组 | 正向验证 | 实际故障注入和捕获用例 |
|---|---|---|
| A | E1–E4 的 387、716、716、387 个请求字节与 digest。S1 的 99 字节消息、127 字节签名输入。9 个生产标签。顺序、重复、空表及 u32 溢出。 | 摘要漏掉域标签，由 `settlement::rules::entry_digest_vectors_and_conflicts` 捕获。 |
| B | 首建、收据重放、丢盘、换键、全记录验证、接管、权限错误、SIGKILL、锁竞争和 fsync。 | unknown 首发前省略目录 fsync，由 `initialization::durable_record_card_and_identical_retry` 的真实 fsync 断言捕获。 |
| C | 用参考 Ledger 对每个到达前缀、四个固定打乱顺序、重新开库、重建索引对照。覆盖两类边、双重撤销、空 cut、双作者和授权的 past 性质。V2 向 Store 与 Ledger 各投递 32,763 个真实签名的 Anchor。 | 显式 cut 的最大性只跟随 parents，由 `cuts::v1_reference_closure_heads_and_revocation_past` 捕获。 |
| D | grant、按授权或设备撤销、完整链、G9 和 16 MiB 两侧、冻结批次、终态匹配、无帧重建、最终告警、重放及多 genesis 的整笔结算。 | 签名前跳过生产解码往返，`entries::round_trip_before_signature_and_ordinary_genesis_settlement` 用未知能力位 `0x0021` 捕获。 |
| E | 第二设备的证明与命名空间。全部设备撤销后用旧命名空间给新键授权。有撤销依赖的写入返回可重放的 `Unauthorized:Revoked`。并发写入准入。 | 将按设备撤销的首父集改成仅目标授权，`recovery::second_device_proves_and_no_device_recovery_uses_old_namespace` 捕获。 |
| F | 独立重输、错误字段、pin 和 descriptor。丢机、丢口令、丢卡和泄露。真实备份的已知 op 和回执比对。 | 把 `Verified` 记入测试临时文件并在下次调用复用，由 `recovery::card_fields_pin_and_descriptor_must_all_agree` 捕获。 |

A–F 各次故障都使指定测试实际运行并断言失败（1 failed，Cargo 退出 101）。逐文件的原始、变异及恢复 SHA-256 和完整命令见 [mutations.json](mutations.json)。原始失败输出分别为 [A](mutation-A.log)、[B](mutation-B.log)、[C](mutation-C.log)、[D](mutation-D.log)、[E](mutation-E.log)、[F](mutation-F.log)。

## 实现选择与尚待验证的范围

- 编码器借用有序切片，保留重复和不可解码帧。调用者只需 digest 时不构建整份请求。首记录复用该编码器。`RootSigner` 借用已有的零化根载荷，内部已检查 body 持有对应根的借用。批次试算大小不会为下一批多签一次。
- 首记录读取保留一个超限哨兵字节，并把超长记录归到对应的损坏错误。针对“有效校验前缀后仍有一个字节”的接管用例已实际验证修复前失败、修复后通过。[修复前](bounded-read-before.log) · [修复后](bounded-read-after.log)
- 原子撤销保留初始授权 ID，用新 tip 检查原 cut 外仍有效的授权。分批通过内存中的 `ActionRecord`、`BatchRecord` 和 `Prepared` 交接。调用者传入当前已打开仓库的规范实例路径，prepare 和 send 对照原记录检查。已冻结的无帧批次按自己的 grant 列表、request ID、start tail 重签并核 digest。仅尚无记录的批次才从 tip 重排。批次状态校验包括仓库、创建键、请求 ID 和 digest 四项，下一批连接本动作上一个已提交批次的记录末尾。
- 常规建 grant 在空治理头下返回本地 `NoGovernanceHead`，首授权由 create 入口建立。`Verified` 只由本次完整重输产生，持有校验过的仓库 ID。测试对 §A 的密钥生成调用在测试构建内注入 L0 种子和公开 nonce，保留真实 age/Ed25519、文件发布和 redb 写入路径。测试用的 ID 和随机中断时刻保留 OS 随机性。
- S2 增补六行勘误。恢复文档含四类丢失、两类无法区分的初始化现场、处置步骤和人工演练单。[S2 勘误](../../docs/work/2-s2.md) · [所有者恢复指南](../../docs/guide/identity-recovery.md)
- 待后续验证的是 P2b 合并后旧 schema 的拒绝、P6 主机 IPC 与解锁的联合峰值、P7 链入 owner 的最终可执行文件增量及磁盘 journal，以及所有者亲手核验真实纸卡、口令、独立指纹、备份和内容迁移。r4 已记录的同一 OS 用户在两次 realpath 之间换出又换回目录的情形仍取决于其信任前提。本次平台为 macOS arm64。实现交付后仍需仓库要求的跨模型审查再落地。本次没有调用其他 AI，没有提交、推送或打标签。

## 正式验收

每条命令按 r4 排序，在工作树中独立启动。两个依赖检查分别使用其原始的 `bash -o pipefail` 管道。表中三个数为跨该次命令所运行测试二进制的通过、失败和忽略数。同一测试在不同命令中会重复执行。[十条原始命令、逐行输出与退出码](acceptance-output.txt)

| 顺序 | 原始输出 | 退出码 | 通过 / 失败 / 忽略 | 墙钟秒 |
|---|---|---:|---|---:|
| 1 | [gate-01.log](gate-01.log) | 0 | — | 0.459 |
| 2 | [gate-02.log](gate-02.log) | 0 | — | 3.279 |
| 3 | [gate-03.log](gate-03.log) | 0 | 645 / 0 / 4 | 1052.367 |
| 4 | [gate-04.log](gate-04.log) | 0 | 111 / 0 / 0 | 170.385 |
| 5 | [gate-05.log](gate-05.log) | 0 | 210 / 0 / 0 | 1436.299 |
| 6 | [gate-06.log](gate-06.log) | 0 | 99 / 0 / 0 | 30.602 |
| 7 | [gate-07.log](gate-07.log) | 0 | — | 1.388 |
| 8 | [gate-08.log](gate-08.log) | 0 | — | 1.455 |
| 9 | [gate-09.log](gate-09.log) | 0 | — | 0.054 |
| 10 | [gate-10.log](gate-10.log) | 0 | — | 0.044 |

第 6 步各测试目标的通过数为 unittests src/lib.rs 79，unittests src/main.rs 0，tests/codecs.rs 6，tests/device.rs 12，tests/processes.rs 1，deve_app 1。79 个库单测中有 25 个 P4b 身份测试条目，包含一个供子进程使用的 worker 入口。第 6 步只给启动的测试进程设置 `PATH=/dev/null`，Cargo 和编译器使用正常 PATH。应用测试在找不到 Go age、age-plugin-batchpass 和 openssl 的环境中运行。[Cargo 详细启动行核验](restricted-runner.log)

## 构建、用量和耗时

测量平台为 macOS 27.2.1 (26B7131)，arm64，rustc 1.97.0 (2d8144b78 2026-07-07)，cargo 1.97.0 (c980f4866 2026-06-30)。Rust 测量程序用 `CARGO_PROFILE_TEST_OPT_LEVEL=2` 编译，保留测试断言。正式验收使用项目默认配置。[实测命令和原始输出](measurement-output.txt)

| 项目 | 实测结果 |
|---|---|
| 服务端与 wasm | 第 7、8 步构建成功。第 9 步确认服务端 normal/build 树没有 age、bip39。第 10 步确认生产 store 依赖链未启用 testkit。 |
| wasm 依赖 | 对照创建前保存的树，deve-model 新增一个直接依赖 sha2 0.10.9。此 wasm 目标的间接依赖为 cfg-if、digest、block-buffer、crypto-common、generic-array 和 typenum。Cargo.lock 增加的唯一依赖边属于 deve-model。 |
| wasm 大小 | release 小型 cdylib，thin LTO、一个 codegen unit、运行时输入。未调用 digest 为 371 B，调用后 9,947 B，增量 9,576 B。 |
| 无根文件重启、init 的 logN 17 峰值 | 同一新进程实际创建并读回 age 根文件、初始化 redb、移走根文件、凭 pin 重开 Store 并核对原回执，再调用 init 得到 IdentityNeedsRestore。最大 RSS 141,099,008 B（134.56 MiB），Darwin 另报 peak memory footprint 137,740,768 B。 |
| G9，32,763 个并发根签 grant | 构造后关库，用新的受测进程开库。只求 tip 治理头，得到 32,763 个头，索引行 32,763、逻辑帧读取 32,763，计时 337.141 ms。每次帧读取含一次 op 状态行和一次帧行。此数不计文件系统或 redb 页读。子进程最大 RSS 42,401,792 B（40.44 MiB），peak memory footprint 39,535,024 B。含建库的父进程最大 RSS 61,145,088 B。 |
| G9 和请求大小边界 | 实际 G9 撤销 body 要求 1,048,590 B，限额 1,048,576 B。未产生签名或请求记录。独立的整请求边界在 16 MiB 下接受 60,349 个指定形状的 occurrence，60,350 个触发 RevocationTooLarge。 |

下表为 25 个 P4b 身份测试条目逐一单独启动、单次实测中耗时最长的六项。G9 的整项耗时包括建库和独立读进程，只有上表的毫秒数对应 cut 调用。墙钟时间会随机器负荷变化。[全部 25 次命令和时间](test-times.json)

| 名次 | 用例 | 墙钟秒 |
|---:|---|---:|
| 1 | [identity_tests::initialization::killed_processes_recover_at_publication_and_transaction_boundaries](time-initialization-killed_processes_recover_at_publication_and_transaction_boundaries.log) | 14.270 |
| 2 | [identity_tests::scale::v2_device_flood_default_and_earlier_cut](time-scale-v2_device_flood_default_and_earlier_cut.log) | 5.278 |
| 3 | [identity_tests::scale::g9_wide_root_cut](g9.log) | 5.084 |
| 4 | [identity_tests::initialization::rechecks_every_public_field_before_reporting_a_changed_device](time-initialization-rechecks_every_public_field_before_reporting_a_changed_device.log) | 3.163 |
| 5 | [identity_tests::initialization::process_races_and_interleaved_raw_resend](time-initialization-process_races_and_interleaved_raw_resend.log) | 3.145 |
| 6 | [identity_tests::recovery::machine_loss_restores_history_from_disk_file_and_card](time-recovery-machine_loss_restores_history_from_disk_file_and_card.log) | 1.952 |

工作区默认忽略的测试为 `tree_undo_every_history_of_u11_bound`、`timing_one_keystroke_on_a_long_document`、`p3_heavy`、`c2_viewer_text_from_reported_changes_equals_end_content`。账本的 p3_heavy 已随第 4、5 步执行。其余三个属于其他 crate 的指定手工或 release 工况，本次验收未运行。

正式验收中耗时最长的测试程序如下。这里是各程序内的并发测试总时间，单项超过 60 秒的提示保留在相应日志中。

| 命令 | 测试程序 | 程序报告秒数 |
|---:|---|---:|
| 5 | [tests/store_reference.rs](gate-05.log) | 1272.17 |
| 3 | [tests/store_reference.rs](gate-03.log) | 809.36 |
| 4 | [tests/p3_arrival_order.rs](gate-04.log) | 134.49 |
| 5 | [tests/p3_arrival_order.rs](gate-05.log) | 131.23 |
| 3 | [tests/exhaustive.rs](gate-03.log) | 54.97 |
