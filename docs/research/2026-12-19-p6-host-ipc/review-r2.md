> Record. Narrow re-review of the P6 spec, draft r2 (`803ac824f`), by `codex-reviewer` (`gpt-6.3-astra`, max, read-only), 2026-12-19. BLOCK: R1 to R7 and R11 are blockers, R8 to R10 should-fixes. In Chinese, as the reviewer wrote it. Local paths are shortened.

**BLOCK。建议暂缓签署 r2。** 首轮的错误分类、派生表恢复、超宽 `next_base` 和空帧处理已有实质修正。但启动重试、端点权限、分页、重连身份和订阅验收仍存在可构造的反例。

已核实 `p6-spec` 的 HEAD 为 `803ac824f8bcd26c33cb58d6db1ef0f2c0d032d2`。候选文本、增量和首轮报告的 SHA-256 均与 manifest 一致。仓库中的候选文本与提供的副本一致，82 个现有 P6 验收 ID 的归属也全部匹配。全程只读，工作树保持干净。

下文 `P6` 指 [2-p6.md](docs/work/2-p6.md)，其他工作项按同样方式缩写。`store/` 指 `crates/deve-ledger/src/store/`，`core/` 指 `crates/deve-core/src/`。行号均对应上述提交。

## 一、首轮 B1–B8 关闭检查

| 编号 | 结论 | 反例复核 |
|---|---|---|
| B1 | **部分关闭** | P6:156–171 保留第二个视图更新失败时的原始错误，禁止发布该提交的任何事件，signer 失败也只有完整恢复后才能继续。符合 P5:255–259 和 `core/engine.rs:69–86`。但有界关闭与保证交付首因仍有冲突，见 R1。 |
| B2 | **关闭** | P6:180–189、315 明确终态请求缺页可以逃过 rebuild，成功仅保证派生表重建。`store/requests.rs:523–541` 和 P2b:95 支持这一限定。重复损坏转向备份，旧 generation 失效。 |
| B3 | **关闭原反例** | P6:78–93、393 已分别处理百万 splice、依赖唤醒、巨量 admissions、MAIN 常驻和冷重放。P5:237 要求的百万次同位置插入仍须提交。已完成的 assembly 继续计费，四个 16 MiB assembly 占满 S2:986 的额度。另有结算前计费缺口，见 R8。 |
| B4 | **关闭宽度反例** | P6:255–261、313 保证第一次与原样重发都能返回相同 receipt，并允许独立的 `unavailable`。取 \(k=524287\)，首轮构造仍得到 \(524288\) 个 heads，注册需 16,777,220 字节。`core/read.rs:817–846` 与 P5:277 支持该推导。G19 的真实运行仍待 Part 6。 |
| B5 | **部分关闭** | P6:235–253 分离查询与版本指纹。1,025 个 heads 只取到 1,024 个时重启，明确重新开始。超过注册上限同理。没有 `At` 的四种方法也分别绑定。30,000 个 ID 的算术正确，但新增的 `tree.resolve` 分页复现了原问题，见 R2。 |
| B6 | **部分关闭** | P6:197、201 允许跨后续行找 before heads。首轮 \(n+1\) 只改文档、\(n+2\) 才改树的情况可以恢复。缩略行和 gap 的原测试也得以保留。新增的 oracle 等式不成立，见 R3。 |
| B7 | **部分关闭** | P6:175–179、224–225、279–285 修正了丢失写入回复时的重新绑定、无设备密钥时的本地验证、adopt 的完整验证及同一 host key 的 author 固定。只剩分页读取时重新连接仍可能查错身份，见 R4。 |
| B8 | **部分关闭** | P6:97–104 解决了普通目录下继承 `umask 0777` 的原始崩溃窗口，也修正了现有 `Directory` 接受 0500 的问题。但 Linux 默认 ACL 可以重现完全相同的永久不可用状态，见 R5。 |

B1 的事务处理方向正确。[redb 5.0.0 的提交合同](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.commit) 明确区分已回滚的 `TransactionPoisoned` 与可能已经持久化的其他提交错误。[savepoint 恢复合同](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.restore_savepoint) 也支持恢复失败后停止服务。

**关于 O4 的专项复核**　未发现移动完整检查破坏 P4b:167–182 的合法 kill 窗口。store 已创建但尚无 record 时，仍须先确认未初始化，再冻结新记录。有 record 时才有可提前验证的对象，且仍须保留 open-only、instance 检查和发送前的持久化要求。adopt 的宽容处理应限于新增的完整检查失败，P4b:142、163 原有结构损坏和可信 RepoId 冲突仍须拒绝。现有实现的分流位置见 `apps/deve/src/init.rs:342–366,384–426`。

## 二、首轮 S1–S10 关闭检查

| 编号 | 结论 | 证据与剩余问题 |
|---|---|---|
| S1 | **部分关闭** | P6:112–146、161 已明确 idle、信号、pipe、关闭失败和 panic。重试表仍有遗漏，见 R6。 |
| S2 | **关闭原反例** | P6:226–230 明确无 ID 写入、非法 ID、重复 ID、非法 base64 的状态变化，以及超宽优先于 part count。畸形总长度仍需区分，见 R10。 |
| S3 | **关闭** | P6:203、237、362 明确检查实际 DAG、height、filter、offset 和重新计算的 live fingerprint，覆盖 `core/read.rs:575–619,892–897` 的风险。 |
| S4 | **关闭原反例** | P6:70、75、263、269–275、314 排除了普通调用等待信用形成的环，并明确最后一个 part 先返还信用、单 snapshot 和宽 scope 的 resume 拒绝。 |
| S5 | **关闭** | P6:211–218、295–297、312 保留借用接口和原始 occurrence index，差分覆盖最终 fixpoint，真实 IPC 行移至 Part 5。无须改变现有接口。 |
| S6 | **部分关闭** | P6:280 的独立线程与独立 runtime 可行，符合 [Tokio 的运行时限制](https://docs.rs/tokio/latest/tokio/runtime/struct.Handle.html#method.block_on)。但复用 author 规则缺少获准修改的入口，见 R7。 |
| S7 | **部分关闭** | P6:294、303、311–317 补齐 D69、完整 wire examples、receipt/missing 分页、P7 journal 和 N2。仍缺 multipart 严格二进制拒绝的明确验收归属，见 R9。 |
| S8 | **关闭** | P6:330、366 允许针对 heavy 行修改 `tools/acceptance/src/nextest.rs:213–218` 的 600 秒默认超时。 |
| S9 | **关闭原反例** | P6:204、326–332 明确隔离 server binary、跨 UID listener、真实锁探测点、实际写入前缀和 publication sync 注入点。尚无实跑证据。 |
| S10 | **部分关闭** | P6:333–335、383–385 保留 Linux CI、依赖成本和独立测量 artifact。macOS 唯一一次 sudo 运行的时间与阶段退出合同冲突，见 R11。 |

空帧的算术也已独立复核。4,194,294 个空帧的 canonical 请求为 16,777,215 字节，最短 JSON 数组为 12,582,883 字节。通过 framing 的数量上限为 226,718。64 位平台的借用切片数组占 67,108,704 字节。`crates/deve-model/src/request.rs:94–118`、`core/engine.rs:124–136` 和 `store/settlement.rs:325–339,397–468` 均允许只压缩 trial 内部结果。该切片数组仍须纳入瞬时解码内存预算，不能与 assembly 字节重复使用同一份额度。

## 三、增量引入或仍未消除的问题

### R1　BLOCKER — 有界 fatal 关闭无法保证所有客户端收到首因

**位置**　P6:162、167–174、315，Plan:518。

订阅者已收到一个 data frame 的前缀，随后停止读取，发送缓冲区占满。另一客户端触发 `StoreCorrupt`。此时 host 既不能越过未完成的 frame 发送 Close，也不能保证在短期限内发送完所有应答和关闭原因。

[tungstenite 0.30.0 的关闭合同](https://docs.rs/tungstenite/0.30.0/tungstenite/protocol/struct.WebSocket.html#method.close) 只保证排队关闭帧。[tokio-tungstenite 的 `poll_close`](https://docs.rs/tokio-tungstenite/0.30.0/src/tokio_tungstenite/lib.rs.html#388-407) 在写阻塞时仍需等待。

**影响**　实现只能在无限等待读者和违反“每个客户端都获知首因”之间选择。现有 idle subscriber 测试覆盖不了该情况。

**最小修复**　明确可写连接按应答、带首因的 Close 顺序发送。期限到达时强制断开，客户端将无完整关闭原因的断线视为结果未知，保留原请求和最后安装的 cursor。分别测试正常空闲订阅者与写阻塞订阅者。

### R2　BLOCKER — `tree.resolve` 的合法第一页无法保证续页

**位置**　P6:247–253、379，S2:934–939、1149、1226–1236，`core/read.rs:438–474`。

30,000 个文档 ID 的计算成立：

\[
67\times30000+1=2,010,001,\qquad
2^{21}-2,010,001=87,151.
\]

但 `tree.resolve` 的 `components` 只有单个名称的长度限制。

构造首个分量 `x` 有 33,000 个同名候选节点，其余均为合法名称，并将紧凑的 `at=tip` 请求填到接近 2 MiB。按照 S2，第一层立即返回 `AmbiguousPath`。仅候选 ID 的十六进制字符就有 2,112,000 字节，必须分页。

第二次调用必须重复完整 components，增加 `page` 并改用返回版本。消息超限。删掉无关后缀又会改变查询指纹。

**影响**　合法的歧义解析无法取齐所有候选，违反 S2 的完整分页要求。

**最小修复**　给歧义候选定义有界的专用续页参数，绑定 branch、版本、parent、分量位置、名称和候选排序位置。或者在首次接受前为所有可分页方法预留续页空间，并明确相应的输入限制。`ipc_ambiguous_path_pages` 必须包含接近消息上限的路径。

### R3　BLOCKER — N5 与 `subscribe` 的全称等式不成立

**位置**　P6:197–208，S1:304–309、690，`store/commits.rs:399–442`，`core/cache.rs:378–417,461–480`。

存在三个独立反例。

- `crates/deve-core/tests/views/commits.rs:588–618` 已经证明 MAIN、B、C 三个订阅收到同一个 `Arc<CommitEvent>`，其中含多个分支的视图。N5 每次只返回一个 branch 和 scope。
- 保持 `row_bytes` 足够大，将 `total_bytes` 设为 0。完整行仍可在写入事务中立即被逐出。常驻视图可以产生正常实时事件，但从原 cursor 调用 N5 必须得到 `Evicted`。
- 同一测试文件第 134–150 行的 gap 情况会产生 `reset=true`、空 views 的事件，即使对应 delivery 行本身未超行预算。

**影响**　正确实现也无法通过第 208 行声明的全部等式。按该等式实现测试还可能错误要求保留已经逐出的历史。

**最小修复**　仅比较仍可恢复的 \(n\to n+1\) 且实时事件未 reset 的情况。先按 branch、scope 投影，再重组页面，比较版本、位置和规范化后的变化。admissions 单独与 N1 比较。缩略、逐出和 gap 分别验收各自的 reset 行为。

对于 proposal，N1 应明确分别取得两个 cut 上 proposal 与 MAIN 的原始组头，再按 S1:306 的 R 覆盖关系合并。现有 `live_cut` 和 cache 代码支持这一做法。

### R4　BLOCKER — 已收到终态摘要的客户端重连后仍会查错 key

**位置**　P6:175–179、249、315，S2:199–204、214–237、1157，P2e:48–52，`store/requests.rs:632–653`。

配置 K 连接使用 H 的 host，完成绑定，提交一个包含 1,025 个合法 occurrence 的签名条目。客户端收到 committed 摘要及首 1,024 个结果，取最后一页时连接中断。

此时没有进行中的写入。按照第 177 行的条件，不必重新绑定 K。新连接默认使用 H，而 `request.detail` 没有显式 key 参数，实际查找的是 H 的记录。`request.missing` 在两页之间断线时也有同样的问题。

**影响**　合法 receipt 无法继续取页，甚至可能误报 `unknown` 或冲突。

**最小修复**　重连后，根据待恢复操作所属的原始 key 决定是否重新绑定，覆盖 `status`、`detail`、`missing` 和 resend。缺少原 key 时明确停止，禁止回退到 H。增加已收到终态摘要、仅剩分页的断线测试。

### R5　BLOCKER — `umask 0077` 不能保证 socket 从创建瞬间就是 0700

**位置**　P6:97–104、114、362，`apps/deve/src/acl.rs:113–146`。

在支持 POSIX ACL 的 Linux ext4 上，建立由当前用户拥有、访问权限为 0700 的 runtime directory，另设默认 ACL：

```text
default:user::r-x
default:group::---
default:other::---
```

该 ACL 没有赋予其他用户访问权。现有 Linux 检查读取的是 `system.posix_acl_access`，不会发现上述默认 ACL。

[Linux 的 Unix socket 创建路径](https://github.com/torvalds/linux/blob/v6.12/net/unix/af_unix.c#L1189-L1219) 先应用 umask，再调用 `vfs_mknod`。[ext4 的 inode 初始化](https://github.com/torvalds/linux/blob/v6.12/fs/ext4/ialloc.c#L1230-L1235) 仍会执行 ACL 初始化，[POSIX ACL 继承逻辑](https://github.com/torvalds/linux/blob/v6.12/fs/posix_acl.c#L599-L624) 可以进一步去掉 owner write。

结果是 0500 socket。普通 owner 连接需要 socket 的写权限，见 [Linux unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html)。在 `bind` 后杀死 host，即可重新得到 B8 的 `EACCES` 永久残留。

**影响**　符合 r2 目录条件的环境仍可能无法启动或恢复。

**最小修复**　在 `bind` 前通过已验证的目录描述符拒绝会屏蔽必要 owner 权限的默认 ACL。最简单的实现是拒绝 runtime directory 上的默认 ACL。保留现有只对 `ECONNREFUSED` 做清理的规则。

同时修正第 362 行的负控。继承 `0777` 后立即 kill 是正常产品必须通过的场景。应当失败的变体是删除 host 主动设置 `0077` 的步骤。

### R6　BLOCKER — 启动表遗漏已报告 `opening` 或 `ready` 后死亡的情况

**位置**　P6:112–127、138、143，S2:49，`flows.toml:4105–4116`。

两条轨迹仍未定义完整。

1. 子进程报告 `opening`，在 repair 中被杀。或者报告 `ready` 后、成功 `hello` 前被杀。此时 pipe 已有报告，不匹配第 122 行的无报告 EOF。表中也没有 `ready` 后死亡的分支。
2. 同库另一路径持续持锁。一次子进程返回 `StoreLocked`，CLI 重试，下一子进程刚报告 `opening` 时整体 deadline 到达。按“最后观察到的状态”可能返回 `opening`，违反 S2 要求的稳定锁拒绝。重试行还排在整体超时之前。

**影响**　合法的故障接管可能停滞，同库另一路径的错误也会取决于调度时序。

**最小修复**　分开保存最近一次确定失败和当前进度。没有成功 `hello` 时，明确处理各进度状态下的子进程退出。整体 deadline 在再次 spawn 前生效，保留已观察到的 `StoreLocked`，确认前一个子进程退出后再替换。

### R7　BLOCKER — 复用 ledger 的 author 规则超出允许修改范围

**位置**　P6:282、366、386，`store/identity.rs:57–69,212–254`，`apps/deve/src/identity_store.rs:114,151–152`。

实际的 author 推导逻辑在 `Store::identity_author` 内部，直接创建 redb 读事务并遍历 grants 与 revocations。`AuthorRead::session_author` 只根据两个 key 是否相同决定是否返回已有 author。

当前没有可直接应用于 `identity.grants` 分页结果的公共纯函数。P6 要求客户端不得维护第二份规则，同时只允许 ledger 为 N1、N2、N8 和 Part 4a 修改。

**影响**　IPC adopt 无法在现有边界内同时满足独占 store、复用规则和正确返回另一把 key 的 author。

**最小修复**　将现有唯一作者归纳逻辑抽为共享的纯函数或增量累积器，明确纳入 ledger 修改边界。ledger 和 IPC 在同一固定 cut 上复用，覆盖零个、一个、多个不同 author 以及撤销和跨页情况。保留另一把 key 的 session author 为 `None`。

### R8　SHOULD_FIX — `frontier_ref` 的计费遗漏空集合及索引开销

**位置**　P6:72、77、92、245、393，S2:1114–1122、1499，`crates/deve-model/src/frontier.rs:13`。

反复注册合法的 `u32(0)` 空 Frontier。每次若返回新的随机 ref，按每 head 32 字节计费，此项费用一直为零，实际 token、映射和 LRU 节点持续增加。AN3 的空版本也能产生相同问题。

此外，现有 `Frontier` 使用 `BTreeSet<OpId>`，32 字节只覆盖 ID 的内容。

**影响**　仅执行表中的计费规则不能证明 O10 承诺的结算前内存上界。

**最小修复**　增加 ref 数量上限或每项非零费用，计入实际容器开销，允许复用空集合引用。加入重复空注册和逐出测试。订阅数量与窗口总额的限制也应明确覆盖成功的 `stream.resume`。

### R9　SHOULD_FIX — H16 的严格二进制拒绝仍没有可执行的验收归属

**位置**　P6:38、296–297、311–312，P5:109–114，`flows.toml:4489–4500`。

非法 option tag、尾随字节和二进制长度溢出不能由合法的 single-write JSON 编码器产生。Part 4 的 `ipc_command_field_order` 无法覆盖这些输入。现有 `ipc_multipart_damaged_frame` 要求得到已记录的 B5 拒绝，与此处要求的未记录解码失败不同。

**影响**　现有各行均通过时，`write.finish` 仍可能错误接受非法 canonical 编码。

**最小修复**　将 H16 的二进制负例明确分配到 Part 5。使用合法 multipart 外层承载畸形请求字节，验证拒绝类型、无 claim、无 receipt，并确认该 request ID 随后仍可合法使用。

### R10　SHOULD_FIX — `FrontierTooWide` 与畸形长度的边界混合

**位置**　P6:230，S2:1118、1124–1125。

`total_bytes = 16,777,189` 仍在 16 MiB 内，却不可能等于任何整数 count 对应的 \(4+32\,count\)。r2 对其直接返回 `FrontierTooWide`，而 S2 将长度与 count 不一致归为 `InvalidParams`。

**影响**　同一畸形编码的错误分类取决于长度所在区间，现有 524,288 heads 的测试无法发现该差异。

**最小修复**　明确先区分不可能的编码长度与真正超宽的集合。保留 16,777,220 字节的合法宽度声明优先返回 `FrontierTooWide`，避免被 part count 错误遮蔽。

### R11　BLOCKER — Part 3 的唯一一次 macOS sudo 运行无法覆盖阶段退出

**位置**　P6:358–359、383–385，[D64.C](docs/research/2026-11-18-decision-log.md#L57)，[验收规则](docs/acceptance/README.md#L415-L420)，`flows.toml:4091–4102`。

`ipc_peer_uid_refusal` 仍是双平台自动化行。设 Part 3 在 SHA A 上运行唯一一次 sudo 脚本，之后 host、协议和二进制继续变化，阶段退出在 SHA B 上使用全新 `CARGO_TARGET_DIR` 和 `--no-reuse`。

A 的证据不能成为 B 的 fresh run。D64 明确禁止阶段退出复用证据，r2 没有列出对此规则的修订。

**影响**　即使所有功能正确，按当前时间安排仍无法同时满足 O7 和阶段退出合同。

**最小修复**　保留一次 sudo 的已决方案，把这次运行安排在阶段退出的最终候选上，之前该平台行保持未闭合。若坚持 Part 3 唯一一次执行，则需要明确列出 D64 的例外。

## 四、未验证范围

`NEEDS_VERIFICATION` — P6:419–425 所列的真实运行边界仍然成立。本次没有编译或运行产品，没有进行进程 kill、ACL 实机复现、跨 UID 测试、无锁文件系统挂载、G19 大规模构造或 768 MB 联合峰值测量。上述反例属于合同、源码和外部实现支持的推演。

另建议在 P6:259 将 receipt 保证限定为**因版本容量不足而无法交付 `next_base`** 的情况。若重发时需要的非 inline ops 页面已经损坏，`store/requests.rs:287–297` 会报告 `StoreCorrupt`，而 P2e:52 允许仅访问 inline 页的 `request.status` 仍然成功。此时应继续服从 fatal 规则，不能将损坏解释为普通的 `unavailable`。

未重新审查与本次增量无关的设计，也未重新讨论五项已决所有者选择。

Verdict: BLOCK
