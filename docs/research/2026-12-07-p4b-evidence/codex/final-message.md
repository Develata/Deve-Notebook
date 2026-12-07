**P4b r4 已在 `p4b-identity` 工作树实现。10 条正式验收命令全部以 0 退出，A–F 六组源码负对照均触发预期失败，恢复后的文件 SHA-256 全部匹配。** HEAD 仍为 `5e1786018`，改动未暂存、未提交。`store/` 内只新增 `identity.rs` 和一行模块声明。完整交付记录含逐 crate API、错误码、fsync 位置、20 个确定性中断点和测试映射。[完整实现报告](/Users/develata/gitclone/Deve-Notebook-p4b/target/p4b-evidence/REPORT.md) · [所有者恢复指南](/Users/develata/gitclone/Deve-Notebook-p4b/docs/guide/identity-recovery.md)

### 实现结果

| crate | 新增公共入口 |
|---|---|
| `deve-model` | `RequestV1::signed_entry`、`emit`、`encode`、`encoded_len`、`digest`，以及 `proof_message` 和两个域标签。生产编码器复现冻结向量 E1–E4 和 S1。 |
| `deve-ledger` | `Store::{identity_empty, identity_closure, identity_cut, identity_author}`，以及 `Cut`、`Grants`、`IdentityCut`、`GrantAtCut`、`AuthorRead::session_author`。 |
| `deve` | `DeviceKey::open`、`Domain::LocalSession`、`RootSigner`、`init` 的 create/adopt 两种模式、`IdentityStore::settle`、`grant`、`revoke_grant`、`revoke_device`、批次 `begin/prepare/send` 和纸卡 `drill`。 |

S2 增补七个错误码：`RepoConfigCorrupt`、`InitRecordCorrupt`、`InitDeviceChanged`、`InitInstanceMismatch`、`InitLedgerNotEmpty`、`LedgerLost`、`NotAGrantAtCut`。其余五行勘误覆盖治理头、adopt、genesis、批次授权列表和生产编码器归属。[S2 勘误](/Users/develata/gitclone/Deve-Notebook-p4b/docs/work/2-s2.md)

**`init` 的持久化顺序已通过真实 SIGKILL 验证。** 每次先 fsync 配置目录的父目录，再取 `.init.lock`。设备键和根文件就绪后，依次发布 pin、descriptor。首次创建时先同步存储目录的父目录并开库，确认空库后才签名和发布 `init.request`。各文件沿用 §A 的暂存文件 fsync、硬链接发布和目录 fsync。已有记录时只开原库，并在打开前后核对真实路径。首次请求状态为 `unknown` 时，展示器返回后还要再 fsync 配置目录，才可发送冻结字节。独占 Store 句柄从开库一直持有到结算结束，返回前显式关闭。两个配置交错初始化时，落后一方保留原记录，**零次签名、零次发送**。adopt 凭独立可信的 `RepoId` 打开恢复的根文件和账本，返回本机授权与作者。[初始化实现](/Users/develata/gitclone/Deve-Notebook-p4b/apps/deve/src/init.rs)

**治理头只实现 owner 选定的 (c)。** 每个读取使用一个 redb 快照。显式 `C(F)` 沿 `parents ∪ auth_deps` 遍历，同时收集根签 Grant、Revocation。`tip` 从两张治理索引取候选。再从所有候选的依赖共用一个 visited 集合，移除能被另一候选到达的项。判空最多检查 `ops`、`pending_frames`、`requests` 各自的首行，覆盖 admitted、parked、held、rejected 四种已存 op 状态，以及全部终态请求和 waiting claim。[身份读取实现](/Users/develata/gitclone/Deve-Notebook-p4b/crates/deve-ledger/src/store/identity.rs)

### 正式验收

每条命令均独立运行。测试数是该次命令内各测试程序的合计，不跨命令累加。原始命令、完整输出和退出码共 1,823 行。[逐行验收输出](/Users/develata/gitclone/Deve-Notebook-p4b/target/p4b-evidence/acceptance-output.txt)

| 步骤 | 退出码 | 通过 / 失败 / 忽略 | 耗时 |
|---|---:|---:|---:|
| 1 · `cargo fmt --all --check` | 0 | — | 0.459 s |
| 2 · workspace Clippy，`-D warnings` | 0 | — | 3.279 s |
| 3 · workspace 测试 | 0 | 645 / 0 / 4 | 1,052.367 s |
| 4 · `deve-ledger --include-ignored` | 0 | 111 / 0 / 0 | 170.385 s |
| 5 · `deve-ledger`，`store,testkit --include-ignored` | 0 | 210 / 0 / 0 | 1,436.299 s |
| 6 · `deve --include-ignored` | 0 | 99 / 0 / 0 | 30.602 s |
| 7 · `deve-model` wasm 构建 | 0 | — | 1.388 s |
| 8 · `deve --no-default-features` 构建 | 0 | — | 1.455 s |
| 9 · 服务端依赖树排除 `age`、`bip39` | 0 | — | 0.054 s |
| 10 · 生产 store 依赖树排除 `testkit` | 0 | — | 0.044 s |

第 6 步的测试进程以 `PATH=/dev/null` 运行，99 项全部通过。工作区默认忽略的 4 项中，账本的 `p3_heavy` 已在第 4、5 步执行，其他三个既有手工或 release 工况本次未运行。[测试进程启动行](/Users/develata/gitclone/Deve-Notebook-p4b/target/p4b-evidence/restricted-runner.log)

### A–F 源码负对照

| 组 | 实际注入的故障 | 捕获故障的测试 |
|---|---|---|
| A · 编码 | 摘要漏掉域标签 | `entry_digest_vectors_and_conflicts` |
| B · 初始化 | 首发前省略配置目录 fsync | `durable_record_card_and_identical_retry` |
| C · 身份读取 | 计算显式 cut 的最大元时忽略 `auth_deps` | `v1_reference_closure_heads_and_revocation_past` |
| D · 条目构造 | 根签名前跳过生产解码往返，使未知能力位通过 | `round_trip_before_signature_and_ordinary_genesis_settlement` |
| E · 设备恢复 | 把设备撤销的首父集缩为被撤销授权自身 | `second_device_proves_and_no_device_recovery_uses_old_namespace` |
| F · 纸卡 | 持久化 `Verified`，下次跳过独立重输 | `card_fields_pin_and_descriptor_must_all_agree` |

六次均为指定测试实际断言失败，Cargo 退出 101。另修复了接管模式的一处记录读取错误：有效校验前缀后还有超限尾随字节时，现在返回 `InitRecordCorrupt`。[负对照命令与恢复哈希](/Users/develata/gitclone/Deve-Notebook-p4b/target/p4b-evidence/mutations.json) · [修复前](/Users/develata/gitclone/Deve-Notebook-p4b/target/p4b-evidence/bounded-read-before.log) · [修复后](/Users/develata/gitclone/Deve-Notebook-p4b/target/p4b-evidence/bounded-read-after.log)

### 测量、选择与待验证项

| macOS arm64 实测项 | 结果 |
|---|---|
| G9，32,763 个并发根签授权 | 独立进程读 32,763 行索引、32,763 个逻辑帧，得到 32,763 个头。cut 用时 **337.141 ms**，进程峰值 RSS **40.44 MiB**。撤销 body 需要 1,048,590 B，超过 G9，签名和发送均为零。 |
| `init`，scrypt `logN=17` | 含真实解锁和建库，峰值 RSS **134.56 MiB**。移走根文件后仍能凭 pin 重开 Store、读出原回执，再运行 `init` 得到 `IdentityNeedsRestore`。 |
| wasm 消费者 | 未调用 digest 为 **371 B**，调用后为 **9,947 B**，增量 **9,576 B**。`Cargo.lock` 仅增加 `deve-model → sha2 0.10.9`。 |
| 最慢的 P4b 单项 | 逐项独立进程计时，发布和事务中断恢复 **14.270 s**，V2 设备 Anchor 洪泛 **5.278 s**，含建库的整项 G9 **5.084 s**。 |

实现上，编码器借用原始帧，普通 grant 遇到空治理头时返回本地 `NoGovernanceHead`。批次用类型化内存记录冻结 grant 列表和链尾，恢复无帧批次时按原记录重签并核对 digest。纸卡 `Verified` 只在本次重输中有效。没有待裁决的字节格式问题。[测量命令与完整输出](/Users/develata/gitclone/Deve-Notebook-p4b/target/p4b-evidence/measurement-output.txt)

**尚待验证**的是 P2b 合入后的旧 schema 拒绝、P6 主机与解锁联合峰值、P7 最终二进制增量和磁盘 journal，以及所有者使用真实材料完成的手工恢复。本次自动演练使用 L0 公开材料。按交接要求未调用其他 AI，落地前的跨模型审查仍待完成。