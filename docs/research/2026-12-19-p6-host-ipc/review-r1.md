> Record. Design review of the P6 spec, draft r1 (`56ba6382b`), by `codex-reviewer` (`gpt-6.3-astra`, max, read-only), 2026-12-19. BLOCK, eight blockers. In Chinese, as the reviewer wrote it. Local paths are shortened.

**BLOCK。建议暂缓签署 r1。** 我发现了 8 个会影响正确性或违背已签合同的阻塞项。最严重的是提交后的错误分类、内存承诺、分页恢复，以及新订阅接口与既有验收行为之间的冲突。

## 审查基线

- 已核实分支 `p6-spec`，HEAD 为 `56ba6382b3b276bfb6b1c28961ad623e69767f8f`。
- 仓库中的 [2-p6.md](docs/work/2-p6.md) 共 361 行，工作树文件与提交中的 Git blob 均为 `501524b05acc33606e49b04314bcaddb73a9bf8c`。逐段核对用户贴文，未发现差异。
- 解析 `flows.toml` 并与 Parts 表交叉核对，82 个现有 P6 ID 全部匹配，无遗漏、重复或多余 ID。
- 全程只读。审查结束时工作树仍然干净。

以下 `P6`、`S1`、`S2`、`P5`、`P4b` 分别指 `docs/work/` 下对应文件，`Plan` 指 `2.md`。行号均针对上述提交。

---

## 一、阻塞项

### B1　`BLOCKER` — 提交后更新视图失败丢失首个错误，违反 P5 和 C30

**证据**　P6:131–145、320，P5:255–259，S1:449–450，Plan:518，`crates/deve-core/src/engine.rs:67–85,121–134,198–202`。

P6 规定提交成功后视图更新失败，调用者收到 `OutcomeUnknown`。P5 已明确规定：

> this call answers `StoreCorrupt`

普通存储错误也明确要求：

> its original `StoreError` class is kept

**反例**

1. 请求 R 的事务提交成功，receipt 已持久化。
2. 第一个视图更新成功，第二个视图重放时发现损坏。
3. 现有 `after_commit` 设置共享停止状态、清空视图、返回原始错误，不发布事件。
4. 按 r1，host 将错误统一改为 `OutcomeUnknown`。请求者不知道发生了损坏。
5. 另一个仅持有订阅、没有待答 RPC 的客户端，也没有明确规定的消息可以收到首因。

同样，结算过程中读取损坏的已有记录、计数器溢出，以及 signer 失败后恢复 savepoint 又失败，都没有可靠的分类路径。现有 `store/stop.rs:7–25` 只保存布尔值，不能事后恢复首因。

[redb 5.0.0 的提交文档](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.commit) 确认，部分提交错误确实可能发生在持久化之后。它同时区分了已回滚的 `TransactionPoisoned`。提交返回成功后的视图错误具有更明确的事务状态。

**最小修复**　保留首个底层错误类别，另外表达事务结果是否确定。明确正常 signer 失败仅在完整恢复成功后可继续服务。为没有待答 RPC 的连接定义有界的 fatal 通知或关闭原因。增加损坏发生于写入、第二个视图、后台订阅读取三处的测试。

O5 当前没有授权改写 P5 的错误合同。

### B2　`BLOCKER` — `deve recover` 承诺超过现有恢复能力

**证据**　P6:148–153，`2-p2b.md:95`，S1:37–38，`store/lifecycle.rs:268–294`、`store/rebuild.rs:82–122`、`store/requests.rs:523–541`。

P6 声称：

> reports damaged primary data without writing

P2b 已经给出明确反例：

> a terminal receipt's missing request page

**反例**　一个终态请求的 `request_chunks` 页面丢失。主表都存在，`recover_derived` 可以成功打开。`rebuild_claims` 只遍历 waiting 记录的列表，重建提交后 generation 已经改变。随后访问那个终态请求的页面，仍然会发现损坏并触发 C30。

此外，S1 已说明 redb 的打开和修复本身可能写文件头。

**影响**　恢复命令可以报告成功、使全部旧 live cursor 失效，同时原始损坏仍在。客户端自动重连后可能重复触发停机。

**最小修复**　限定恢复保证为重建派生表、保持 primary 逻辑数据不变、报告重建过程中实际发现的损坏。明确成功不证明 primary 完整，持续性损坏须停止自动重试并指向备份恢复。分别测试可修复的派生表缺失和不可由此修复的终态页面缺失。

### B3　`BLOCKER` — O10 的内存拒绝保证无法在规定的时间点实现

**证据**　P6:62–76、161–171、306、331，P5:234–237、254，S1:309、459，`store/command.rs:461–487`、`store/commits.rs:316–335,386–457`、`store/mod.rs:565–572`、`deve-core/src/cache.rs:335–354,393–480`。

P6 将超预算请求定义为：

> `ResourceExhausted`, unrecorded, before settlement

但至少有四类费用无法由输入字节数和连接 reservation 决定。

| 放大路径 | 实际发生的位置 |
|---|---|
| 约 13 MB 的百万单字符 splice 请求 | P5:237 明确要求提交百万个生成 op。预检同时建立 occurrence 数组及 `HashSet` |
| 一个很小的请求唤醒大量先前 parked 的 op | 结算 fixpoint。上界取决于已有 pending dependents |
| 超过 delivery 行预算的提交 | `commits.rs:323–332` 继续累积 admissions，只丢弃 heads 收集。缩小持久行并没有限制事务工作集 |
| 巨大 MAIN 树及视图重放 | MAIN 树明确在 P5 的缓存预算之外，启动和提交后的更新均会分配 |

**反例**　收到一个很小的依赖补全请求，顺利通过所有连接、解码和队列预算。进入事务后唤醒大量 op，产生庞大的 admissions。此时才发现无法容纳。现有 `finish_write` 对结算错误停止 handle。若在提交后的视图更新才耗尽预算，事务甚至已经持久化。

**影响**　违反 O10 的“拒绝并继续服务”，严重时进程直接因内存耗尽退出。

**最小修复**　分别制定解码、排队、事务、视图重放、启动常驻状态和编码输出的预算。对只有进入 trial 才能确定的费用，必须规定可恢复的、无记录的完整回滚路径，或者由所有者明确缩小保证。N1–N8 和当前 ledger 修改范围尚不足以支持这一点。

### B4　`BLOCKER` — `next_base` 可能在事务提交后无法兑现

**证据**　P6:70–71、193、209、319–320、359，S2:753–764、1112–1126，P5:77–91、277、289、334–337，ADR 0025:109–112，`deve-core/src/read.rs:819–846`。

这里存在一个比背景研究中的候选更直接的 G19 构造。

**构造。** 取 \(k=524287\)，在 `MAIN` 上使用一个一直有效、权限充分的 grant。

1. 用合法签名条目依次建立 \(k\) 个活文档。第 \(j\) 个创建 Move 记为 \(C_j\)，其树 parent 为前一个创建 Move。
2. 每个文档只有一个 Insert \(I_j\)，以自己的创建 Move 为依赖。所有 Insert 使用同一 `(target_author, target_intent)`。
3. 令 \(C_{j+1}\) 额外通过 `auth_deps` 依赖 \(I_j\)。最后再建立一个不同 intent 的树 Move \(H\)，依赖 \(C_k,I_k\)。
4. 由 ADR 0025，跨 DAG 的 `auth_deps` 合法。此时所有目标 Insert 都在 `closure_L({H})` 中。
5. 以单头 \(B=\{H\}\) 调用真实 `undo.intent`。按 P5 的最小依赖规则，每个文档产生一个控制 op \(U_j\)，其 parent 是 \(I_j\)，授权和创建证明都已在过去中。

各 \(U_j\) 互不支配，也不支配 \(H\)。因此

\[
\operatorname{next\_base}
=\operatorname{heads}_L(\{H\}\cup\{U_1,\ldots,U_k\})
=\{H,U_1,\ldots,U_k\}.
\]

这是一条 **200 字节**的 canonical command，产生 **524,288 个 heads**。重新注册需要 \(4+32\times524288=16,777,220\) 字节，超过 16 MiB。将 \(k\) 继续增大还会超过任意固定的 ref 容量。

这是按签署规则推导出的构造，尚未经过完成后的 P5-6 实现实跑。

**反例**　事务成功，host 开始从分页 receipt 的全部 ops 计算 `next_base`，发现无法保留该集合。O5 的 `ResourceExhausted` 只允许发生在 settlement 之前，而终态 receipt 已存在。原样重发仍然遇到同一个问题。

**最小修复**　明确 `next_base` 的资源保证及无法交付时的独立结果。终态 receipt 必须始终可取。若要求每次成功都带有效 ref，必须在提交前获得足够的资源保证，并覆盖重新发送的路径。G19 应保留原验收目标。

### B5　`BLOCKER` — 恢复分页的规则对合法输入无法成立

**证据**　P6:193–211，S2:934–939、1057–1058、1120–1126、1140–1157、1498–1499。

存在三个独立反例。

- **请求已接近上限。** `view.get` 的显式文档集合在 `at=tip` 时刚好接近 2 MiB。第一页成功。下一页需重复集合，加 `page` 和 `frontier_ref`，超过 2 MiB。S2 没有 multipart read。
- **客户端尚未得到完整集合。** 版本有 1,025 个 heads，客户端通过 `frontier.heads` 取得前 1,024 个后 host 重启。它没有完整集合可供重新注册。超过 524,287 个 heads 时，即使已经取得全集也不能自行注册。
- **参数指纹不稳定。** 第一页使用 `tip` 或 `anchor(A)`，第二页使用返回版本的 ref。若绑定原始 arguments 的 fingerprint，两次必然不同。若忽略版本检查，则可能拼接不同 cut。

此外，`branch.alias.list`、`request.detail`、`request.missing` 和新 `frontier.heads` 都没有通用的 `at` 参数。

**最小修复**　按方法定义 continuation。查询指纹绑定规范化后的查询参数，版本指纹另验。为续页预留请求空间或提供有明确生命周期的查询句柄。仅在版本仍可重新命名时保证续页，其他情况明确返回过期并重新开始。区分独立读取的 `UnknownBase` 与已有分页的 `FrontierUnknown`。

### B6　`BLOCKER` — N1、N3、N5 无法同时实现所述重放和原有测试断言

**证据**　P6:161–171、217–221，P5:244、278–279，S1:304–309，`store/commits.rs:181–236`、`deve-core/tests/views/commits.rs:134–150,179–204`。

**反例一，历史 cut。** 订阅停在 \(n\)，第 \(n+1\) 次提交只修改文档，第 \(n+2\) 次才修改树。现在恢复 \(n+1\) 时，该行没有树的 before heads。当前树又已经包含 \(n+2\)。现有 `live_cut` 的正确做法是继续寻找该组第一次出现的后续 before heads。

因此 N1 的 “Bounded by one row” 若限制读取范围，就无法返回所需状态。若仅限制结果大小，仍需明确历史 cut 的读取机制。

**反例二，既有断言。** `views_abbreviated_commit_updates_resident_views` 将 `row_bytes` 设为 0，确认订阅仍收到完整 admission 事件，同时旧 `live_cut` 已不可用。r1 在提交后只保存最新 position。订阅者下一次拉取时，原始 admissions 已不在 delivery 行中，无法满足：

> with the same assertions

另一个 `views_gap_drops_entries_and_reports_a_reset` 还区分了漏掉实时提交信息与普通增量交付。

**最小修复**　N1 明确复用完整的历史 cut 恢复规则，N5 固定重建 \(n\) 和 \(n+1\) 的状态，包含 proposal 与 MAIN 的合并。将 P5 实时观察断言和 S2 可恢复订阅断言分开。保留一个有界、同步的提交观察点即可，无须恢复每订阅者无界队列。若放弃原有行为，需列明被修改的签署合同。

### B7　`BLOCKER` — 会话重连和 `InitDeviceChanged` 存在不可达或查错身份的路径

**证据**　P6:111、148、185–187、225–228，S2:65–92、199–204、917，P4b:144–163，`apps/deve/src/init.rs:359–367,384–400,424–439`、`identity_store.rs:89–118`。

**反例一。** Host 使用 H，另一配置证明持有 K 并提交条目。回复丢失，重新连接后默认绑定 H。按 P6 的恢复步骤直接询问 `request.status`，收到的可能是 H 命名空间的 `unknown` 或冲突。该方法没有显式 key 参数。

**反例二。** 存在 `init.request`，设备密钥丢失，没有运行中的 host。新的 host 在 Device 状态退出。目前 `init` 先 `open_store`，之后才 `record.verified`。按 r1 的同步 seam，无法到达 O4 所要求的带有已验证 ActorId、OpId 和 `unavailable` 的回答。

**反例三。** 当前 adopt 分支在 `record.verified` 之前分流。若直接扩展为报告旧记录中的身份，会绕过 P4b 要求的完整检查。

**最小修复**　每次重连重新确认 instance，再使用新 challenge 绑定原 creating key，之后才能查询、取页或重发。为无 host 的密钥丢失路径显式规定本地完整记录检查及错误优先级。adopt 读取旧记录身份时也必须验证。O4 需要记录这些流程变化。

D69 还明确留给 P6 一个问题。证明绑定回 host 自己的 key 时，应保留 `hello` 时的 author，包括当时没有 author 的情况。P6 应直接写明并测试。

### B8　`BLOCKER` — 启动状态机存在永久失去可用端点的崩溃窗口

**证据**　P6:80–88、94–104、110–121，`apps/deve/src/key_file.rs:95–131`。

**反例。** 已有正常 store、设备密钥和 0700 runtime directory。进程继承一个屏蔽 owner write 的 umask。

1. Host 获得 redb 锁。
2. `bind` 成功创建 socket。
3. 在 `chmod 0600` 前被杀。
4. 下一个 CLI 连接该残留 socket，Linux 返回 `EACCES`。
5. CLI 仅在不存在或 `ECONNREFUSED` 时启动。即使手动启动 host，发布规则也明确要求其他错误保留文件并停止。

Linux 在创建 pathname socket 时应用 umask，连接 stream socket 需要对该 socket 的写权限。[Linux unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html) 和 [connect(2)](https://man7.org/linux/man-pages/man2/connect.2.html) 均对此有明确规定。

另有一处事实错误。`Directory::open_private` 当前只检查 `mode & 0o077 == 0`，因此 0500 也能通过，并没有保证精确的 0700。

**最小修复**　在建立线程前确定 host 的安全创建权限，保证 `bind` 后立即可由 owner 连接。收紧 runtime directory 检查。对 `--runtime-dir` 还须保证目录祖先无法由其他 UID 替换，否则一次路径检查无法保护后续按路径执行的 bind、chmod 和 unlink。

---

## 二、需要修正的设计与验收缺口

### S1　`SHOULD_FIX` — 启动重试、关闭和 panic 的状态转换互相冲突

**证据**　P6:97–104、115–121、136，S2:49，`store/lifecycle.rs:76–81,203–233`、`store/reader.rs:56–76,90–93`。

A 正在 repair，B 阻塞于 publication lock。A 被杀，A 的父 CLI 收到 EOF 时，B 尚未完成接管。第 100 行要求再探测一次后报告失败，第 101 行却要求重启。

另一种情况是 B 取得 `StoreLocked` 后已经退出，但 A 尚未建立 endpoint。重复执行第 101 行可以产生多轮子进程，超出所称的 N−1。若是同库另一路径，永远等不到对应 endpoint，最终仍应返回稳定的 `StoreLocked`。

此外，`Engine::close()` 可以失败，现有 `DatabaseOwner::drop` 会调用 `close_inner()`，所以 panic 后“never touches the store again”并不由当前 Rust unwind 行为保证。

**最小修复**　给 EOF、`opening`、`ready`、`StoreLocked`、启动超时和子进程退出建立一张优先级表。明确 idle 与 accept 的线性化点、启动期间收到信号如何退出、pipe 读端消失后的处理、关闭失败的非零状态及 panic 策略。继续使用 redb 锁即可，无须新增 election lock。

### S2　`SHOULD_FIX` — 消息检查顺序缺少具有状态副作用的例外

**证据**　P6:129、185–189，S2:926–928、947–955、976–979、1282–1289，P5:109–114。

- 已存在 upload 的 `write.part` 携带非法 base64。S2 要求 `AssemblyBroken:InvalidBase64` 并销毁 assembly。若严格 JSON 类型解码先统一返回 `InvalidParams`，原 assembly 会错误地存活。
- 没有 `id` 的 `write.begin` 不得执行。若以“decoded”为准提前关闭 bind 窗口，即使没有提交，也产生了可观察副作用。
- `id:null`、重复 ID 与一般参数错误需要明确优先级，前两类有特别的关闭规则。
- `frontier.begin` 没有独立的 count 参数。524,288 个 heads 同时导致超字节和超 part count，需要明确从 `total_bytes` 判宽的顺序。

**最小修复**　Part 0 给出包含连接状态、assembly 状态和错误优先级的判定表。每个拒绝例都检查下一条合法调用能否继续及是否留下状态。

### S3　`SHOULD_FIX` — 无密钥 token 的验证要求不足，N7 的检查粒度过粗

**证据**　P6:167、195–206，`deve-core/src/read.rs:154–178,280–300,576–623,873–899`，`store/commits.rs:110–135`。

在同 UID 信任边界内，无密钥 checksum 可以用于发现损坏。但它不能证明 token 内容曾由 host 发出。

现有 history continuation 先访问客户端带回的 `(h, OpId)`，随后才按目标文档扫描。`visit` 检查 closure、branch、filter 和 payload 类型，未检查该 op 的目标 DAG 及真实高度。某个含跨文档因果依赖的合法 Frontier 可以同时覆盖 A、B 两个文档。仅验证 offset 范围不足以保证返回 A 的历史。

`Revert.targets.len() - offset` 还有直接的越界风险。

**最小修复**　提供经过验证的 cursor 重建入口，检查真实 DAG、排序键、过滤条件、字段类型、偏移与完整版本。live cursor 同时校验 scope 对应的真实历史 Frontier，不能只比较两个客户端回传的 fingerprint。加入校验和正确、语义错误的负例。

### S4　`SHOULD_FIX` — 信用控制可能被普通调用的背压截断

**证据**　P6:68、217–221，S2:1067–1091，`flows.toml:4802–4813`。

S2 要求：

> Cancellation, credit and reset use a small bounded control channel of their own.

P6 却在普通 calls 达限时停止读取整个连接。如果一个普通调用槽位等待流传输完成，流又等待后续 `stream.ack`，该 ACK 将无法进入控制通道。若所有普通调用均在等待信用之前释放，才可以排除这个环。

**最小修复**　明确控制消息的独立接收和调度、普通调用槽位释放点、同一客户端只组装一个 snapshot，以及多个 subscription 的窗口总和。O3 同时规定宽 scope 的 `stream.resume` 行为。

**已核实算术**　最大 run 分三份时，最大一份至少为 349,334 个字符，余量确为 1,148 字节。三个 data part 之外还需单独发送计费的 `commit.end`。必须测试最后一个 part 用尽窗口时，客户端先返还信用，再等待 end。只发送 `commit.end` 的连续无可见变化提交也须持续返还信用。

### S5　`SHOULD_FIX` — 空帧优化的语义可行，但边界和所属 part 不完整

**证据**　P6:161–179、239–240、254、306，`deve-model/src/request.rs:44–46,94–118`，`deve-core/src/engine.rs:122–132`，`store/settlement.rs:325–339,393–468`。

重新计算得到：

- 最多 4,194,294 个空帧，canonical 请求为 16,777,215 字节。
- 通过 framing 的最小帧是 70 字节，加上 blob 长度后，上限为 226,718 个。
- 即使所有帧都是空字符串，JSON 数组也至少为 12,582,883 字节。

因此 `ipc_empty_frames` 不可能由只支持 single write 的 Part 4 关闭。现有模型、引擎和 bootstrap 检查还要求 `&[&[u8]]`，只修改 ledger 的 occurrence 数组仍会留下约 64 MiB 的切片数组。

**最小修复**　允许 N2 穿过 model、core 和 bootstrap 的借用入口，保持 canonical 编码不变。Part 4a 保留内部差分，真实 IPC 行移至 Part 5，并预先初始化 store。差分必须比较最终 fixpoint 下原始 occurrence index 的最早拒绝，以及 hold、waiting、`rejected_seen` 和全部 receipt 字节。

保留首个 framing 失败、继续处理全部合法 framing 的设计本身成立。

### S6　`SHOULD_FIX` — 同步 `IdentityStore` 与单线程异步运行时缺少可行的桥接

**证据**　P6:51、225–227，`apps/deve/src/identity_store.rs:89–118`，Plan:91。

当前同步 `open/create` 入口甚至没有接收设备目录和客户端运行时上下文的位置。如果顶层进入 current-thread runtime，同步方法再调用 `block_on` 会遇到嵌套运行时问题。直接阻塞等待同线程的 IPC，I/O 无法推进。

[Tokio `Handle::block_on` 官方文档](https://docs.rs/tokio/latest/tokio/runtime/struct.Handle.html#method.block_on) 明确列出了这两个限制。

**最小修复**　明确选择异步 seam，或让独立阻塞线程执行同步身份流程、由运行时驱动 IPC。另一把 key 的 author 推导应复用一处纯规则，避免 CLI 和 ledger 分别维护授权语义。

### S7　`SHOULD_FIX` — Parts 的依赖和新验收行没有覆盖全部交接

**证据**　P6:233–262、314，P2e:307–310，P4b:429–431，P5:109–114，S2:516–525、1492，D62、D69。

82 个 ID 的归属正确，但存在以下无法由当前分工直接证明的义务。

| 缺口 | 最小调整 |
|---|---|
| Part 3 要求真实 host 完成 `hello`，D69 的 opaque engine session 尚未落地 | 将真实会话验收依赖 D69。允许独立协议工作提前开始 |
| `ipc_wire_examples` 要覆盖所有方法及结果，Part 4 尚无完整读、流和错误处理 | 分阶段绑定，最终完整闭合放在 Part 8 |
| H2 缺少完整的 wire receipt 分页证据 | 增加 45,000 次 occurrence 的 44 页、超过 64 KiB 的拒绝详情、restore 后相同及不同 fingerprint、超过 1,024 个 missing 的跨页测试 |
| 严格 multipart 二进制拒绝、命令字段首错顺序 | 补 P5:109–114 的负例，检查无记录 |
| P4b 两配置交错要求 A 冻结并 journal，B 抢先成功 | P6 验证冻结条目通过真实 host 重发，P7 单列真实 journal 恢复及零新增签名 |
| H10 只写了记录请求 ID 和耗时 | 明确测量 anchor check 自身，排除排队和其他耗时，并开放必要的计时接口 |

尤其是两个配置交错，当前 D62 将 CLI journal 恢复交给 P7，仍须有可追踪的具体测试承接。

### S8　`SHOULD_FIX` — 真实十分钟 idle 测试会撞上验收工具超时

**证据**　P6:271、293–299、306，`docs/acceptance/README.md:35,219–225,314–328`，`tools/acceptance/src/nextest.rs:213–218`、`command.rs:32`。

当前 nextest 默认设置为：

```toml
slow-timeout = { period = "60s", terminate-after = 10 }
```

仓库没有覆盖它的 `.config/nextest.toml`。真实的启动、断开、等待 600 秒和确认退出必然还需要额外时间。`heavy` 只改变构建及 ignored-test 的处理。外部命令同样默认 600 秒。

**最小修复**　允许仓库为该测试单独设置足够长的 nextest timeout，并将配置路径纳入修改边界。保留真实十分钟和注入时钟两种证据。

### S9　`SHOULD_FIX` — 四类测试可以在没有证明目标行为时显示成功

**证据**　P6:253、267–273、295，`apps/deve/Cargo.toml:13–15`，`store/lifecycle.rs:297–324`、`store/backend.rs:106–122,193–217`、`store/crash.rs:163–202`。

| 测试 | 误判机制 | 最小修复 |
|---|---|---|
| `ipc_server_build_host` | 指定产品构建命令默认启用 `owner`。之后单独 build 无法证明此前运行的是 server binary | 隔离 target，记录并实际启动准确的 no-default binary |
| `ipc_peer_uid_refusal` | Linux 仅放开目录仍会被 0600 socket 拒绝。客户端自己的 UID 检查也可能先退出 | 测试专用可达 listener，证明 host 在读取任何字节前观察到不同 UID，另验生产权限。[Linux unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html) |
| `ipc_locks_unsupported` | `ObservedFile` 包装发生在真实锁探测之后，现有 backend 注入不到此处 | 将注入点移至实际 probe，覆盖 publication lock 可用而 data file 不支持锁的情形 |
| partial reply crash | 客户端只读一个字节时，host 可能已经将完整回复写入内核 | transport 注入限制实际写入前缀，阻塞剩余字节，然后 kill |

N8 的方向正确。必须使用已有 primary-bit 翻转和随后成功 sync 的识别逻辑，在引擎线程安装注入，避免把增长或预备 flush 当成发布完成。

### S10　`SHOULD_FIX` — 平台与测量证据存在未列入 O1–O10 的合同变化

**证据**　Plan:96、101、551，P6:274–275、298–299、323，`flows.toml:4010–4021,4192–4237,4422–4435`，验收 README:28–32、60–73、197–217。

- Q6 明确要求 “CI covers Linux”。本地 Debian 13 容器满足特定 D40 测量环境需求，不能自行替代 Linux CI。若要替代，需明确授权。
- `ipc_peer_uid_refusal` 目前是自动化双平台行。O7 的一次手动 sudo 操作需要自动化 runner 可消费的证据，或明确批准调整验证模式。
- `ipc_host_tail_latency` 属于 `external` lane。现有四个测量行依赖独立 artifact，`check --no-reuse` 不会自动生产这些证据。
- D68 明确写了 “The main line, the acceptance matrix and P5 are unaffected.” 它未撤销 Q8 的新增依赖成本测量。

**最小修复**　列明每项测量的实际命令、二进制身份、工作负载、结果文件及审核方式。保留 CI 要求，或者将平台替代列为所有者决策。检查所有 due 行的状态和证据，不能只读取 `check` 的退出码。

---

## 三、可简化项与尚未验证的主张

### `NICE_TO_HAVE` — 缩小所有者需要重新决定的范围

**证据**　P6:314–331，Plan:95、103，S1:33–38，P5:277。

- **O6** 的实际锁语义已经由 S1 签署。保留矩阵文字修正即可。
- **O10** 的 host 与一次默认 unlock 联合峰值已经由 Q5 要求。需要签署的是容量边界、超限结果和资源默认值。
- **O5** 的 `next_base` 数学定义已经由 P5 签署。新决策集中在 wire 表达及交付失败行为。
- **O9** 应写为给 `serde_json` 启用 `raw_value` feature。

建议继续采用单引擎线程、按游标拉取、现有 redb 独占锁。现有证据没有要求提前增加 reader thread、优先级调度、第二把选主锁或独立持久事件队列。

### `NEEDS_VERIFICATION` — 仍需真实产品或平台证据

| 主张 | 当前能确认的范围 |
|---|---|
| 最大消息和连接 reservation | [tungstenite 0.30.0 FrameCodec 源码](https://docs.rs/tungstenite/0.30.0/src/tungstenite/protocol/frame/mod.rs.html#178-194) 确认单帧检查后会 reserve。连续消息、碎片、JSON 临时对象及读写同时占用的峰值未验证 |
| 超限后发送 `MessageTooLarge` | [tokio-tungstenite 0.30.0 源码](https://docs.rs/tokio-tungstenite/0.30.0/src/tokio_tungstenite/lib.rs.html#303-389) 显示读取错误会结束 Stream，写入另有 Sink 路径。仍需分别实测超大帧和累计超大消息的实际错误交付 |
| 512 字节最大 envelope | 1,148 字节算术成立，尚无 Part 0 完整编码产物证明 512 字节 |
| macOS 权限及边界 | [Apple XNU 的 `sockaddr_un`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/un.h#L77) 确认数组为 104 字节，103 字节加 NUL 的预算合理。[Apple `getpeereid`](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man3/getpeereid.3.html) 确认有效 UID 语义。sudo 客户端是否真正到达检查点尚未实跑 |
| 整条消息的绝对 deadline | [Tokio timeout 文档](https://docs.rs/tokio/latest/tokio/time/fn.timeout.html) 明确不让出执行权的 future 可能超过 deadline。需验证连续碎片、控制帧和单线程编码路径 |
| G19、双平台无锁文件系统、两种 repair 模式、768 MB 联合峰值 | 只完成合同与源码层面的检查，未取得产品实跑证据 |

## 四、签署建议

优先修正 B1–B8，再把修正涉及的合同变化逐项映射回所有者决策。尤其需要明确三件事：

1. **错误类别、事务持久性和恢复动作分别如何表达。**
2. **资源耗尽发生于事务前、事务中和提交后时，各自允许什么结果。**
3. **可恢复订阅与即时提交观察分别保证哪些行为。**

本次没有编译、运行测试、启动 host、注入故障、挂载文件系统或执行性能测量。未将任何尚不存在的产品能力认定为已通过。上述结论属于签署前的设计审查。

BLOCK
