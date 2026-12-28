# P6 Host 与本地 IPC 联合裁决记录

> 历史记录。现行范围与状态见 [work/2-p6.md](../../work/2-p6.md)。

**建议保留 Q7 的连接生命周期预留，首版最多 14 个连接，取消独立启动选举锁和持久化 token 密钥。宽 Scope 按 S2 实现，空帧输入放大必须在开放产品入口前修复。**

两份研究中，A 对资源放大、会话授权和恢复合同的分析更完整。B 找到了有效的帧头准入办法，也正确质疑了启动锁和 HMAC 的必要性。但 B 的原型尚不足以支持 64 个连接的预算。

最终建议只留下 **4 项需要 owner 确认的合同选择**，列在文末。

## 核查范围

- 主仓库 `8dfc1d14eb`，引擎草稿 `7f159785cd`，结束前重新核对过 HEAD，草稿工作区干净。
- 已读取 A、B、共同 brief、指定签署文本、引擎草稿、Gate 原型及两套 WebSocket 0.30.0 源码。
- `Cargo.lock` 与原型均使用 `bytes 1.12.2`。
- 全程只读。没有执行性能测量，也没有重新运行原型。下文引用的测量值均来自已有记录。
- 下文的容量数字是**设计预算或条件推导**，不代表已通过 D40。

为缩短引用，使用以下简称。

| 简称 | 文件 |
|---|---|
| P | `docs/work/2.md` |
| S1、S2、P4b、P5 | `docs/work/2-{s1,s2,p4b,p5}.md` |
| M | `docs/acceptance/flows.toml` |
| D | `docs/research/2026-11-18-decision-log.md` |
| L | `crates/deve-ledger/src/store/` |
| E | `Deve-Notebook-p56a/crates/deve-core/src/` |
| App | `apps/deve/src/` |
| T、TT | 指定源码中的 `tungstenite/src/`、`tokio-tungstenite/src/` |

---

## 1. 分配前准入

### 裁决

**B 证明了扣住帧头在技术上可行。A 关于 `AsyncRead` 包装器无能为力的判断过强。**

但我仍建议首版采用生命周期预留，不在生产路径引入按帧等待 permit 和反复重建 WebSocket codec 的机制。

理由有三个。

1. Q7 已明确选择每连接最坏情况预留。
2. B 的按声明长度收费无法覆盖分片累积、扩容和跨消息保留。
3. 14 个连接的需求可以先通过更精确的容量核算满足，无须承担额外状态机的正确性风险。

### 1.1 上游源码究竟允许什么

`T/protocol/frame/mod.rs:169–240` 的读取顺序已核对。

```text
从 in_buffer 解析 header
→ 消耗 header
→ 用 u64 检查 max_frame_size
→ in_buffer.reserve(payload_len)
→ 必要时再次读取
→ split_to(payload_len)
```

A 正确指出，一旦库收齐 header，下一次底层 `read` 已经来不及阻止分配。

但 B 的 Gate 在这之前扣住 header，使库无法进入 `reserve(payload_len)`。原型的结果与源码一致。

还有一点两份研究都可以简化。`FrameHeader` 已公开导出，`FrameHeader::parse` 和 `FrameHeader::len` 都是公开方法，可以复用解析器，只在外层负责有限缓存、校验和放行。

依据 `T/protocol/frame/mod.rs:10–12`、`T/protocol/frame/frame.rs:73–91,138–203`。

### 1.2 试图击穿 Gate

| 检查项 | 裁决与必须补齐的条件 |
|---|---|
| 半个 header 后 EOF | 原型 `Wire` 把数据耗尽模拟成 `WouldBlock`，没有覆盖 EOF。真实连接应终止，丢弃未完成输入，不得产生消息。 |
| header 中途 I/O error | 保留已经读取的字节。`Interrupted` 可重试，`Pending` 保留状态，永久错误关闭。逐字节位置注入错误。 |
| permit 到达后的唤醒 | 原型用 `Rc<Cell<u64>>` 检查数字，没有扣减、归还或注册 waker。手动重试成功不能证明异步实现会被唤醒。 |
| 超大声明长度 | 先以 `u64` 检查上限，再转换为 `usize`。超过上限直接拒绝，不能等待一个永远拿不到的 permit。 |
| 非法 header | 检查最高位、最短长度编码、RSV、opcode、控制帧 FIN 和 125 字节上限、双方 mask 方向。原始 mask 交给库处理一次。 |
| 分片 | 控制帧不计入数据消息长度。每条数据消息累计长度需做 checked arithmetic。库的消息总长检查发生在当前帧读完之后。 |
| 等待 permit 时到达 Ping/Close | 已经到达的控制帧要能写出。被阻塞 payload 后面的控制帧无法越过字节流读取，只能靠有界等待解决。 |
| 自动 Pong 写阻塞 | `read` 遇到写 `WouldBlock` 仍可继续读取。接收任务必须独立推进 flush，并有写期限。 |
| 重建时存在输出 | `into_inner()` 不保留 WS 的输出缓冲、自动回复、关闭状态和未完成分片。仅凭收到 Text 不足以证明可安全重建。 |
| 握手后残留字节 | 服务端 0.30.0 拒绝 `JunkAfterRequest`。客户端会把 HTTP 尾部经 `from_partially_read` 直接交给 codec，升级之后才安装 Gate 会漏掉这部分。 |
| 两个连接互等 | 两条分片消息各占一部分额度，再各等剩余额度，可以死锁。首帧应一次取得完成整条数据消息所需的最坏额度。 |
| 慢发送者 | 从首字节到完整消息使用绝对期限，包含等待额度的时间。空 continuation、Ping 和微量进展都不能续期。还需限制单次 poll 的工作量。 |

依据原型 `gate/src/main.rs:32–55,58–122,183–208,233–257`，`T/protocol/mod.rs:449–477,539–581,630–711`，`TT/compat.rs:87–95,153–163,194–201`，`TT/lib.rs:263–265,303–327,345–385`，以及 `T/handshake/{client.rs:92–104,server.rs:256–258}`。

协议约束见 [RFC 6455 §5.2](https://www.rfc-editor.org/rfc/rfc6455.html#section-5.2) 和 [§5.5](https://www.rfc-editor.org/rfc/rfc6455.html#section-5.5)。

**原型的 27 条消息比较有价值，但覆盖范围有限。** 它验证了 18 条 Text 和 9 条 Ping 的接收序列。底层写操作永远成功，且没有记录写出的字节，因此不能证明 Pong、Close、输出顺序和背压正确。

### 1.3 内存收费的下界和条件上界

先看现有反例。

令 \(M=2\text{ MiB}\)。长度为 \(M-1,1\) 的两个分片，可能同时存在以下缓冲。

| 缓冲 | 近似容量 |
|---|---:|
| Frame backing allocation | 2 MiB |
| 分片累积旧缓冲 | 2 MiB |
| 分片累积扩容后的新缓冲 | 4 MiB |
| 合计 | 8 MiB |

这解释了原型的 8,188 KiB 峰值，直接否定了 B 的每条消息 4 MiB 上界。

**还有一个跨消息反例。** 先收一条略小于 \(M\) 的完整消息，释放消息对象但保留 codec。再收 \(M-1,1\) 两个分片。

在 header 单独到达、常见的翻倍扩容策略下，前一条消息可以使下一次 frame backing 从接近 \(M\) 扩到接近 \(2M\)。此时分片累积仍可能同时持有接近 \(3M\)。

入站峰值因而可以接近 **10 MiB**。再加已扩容的出站缓冲，整个 codec 可以接近 **14 MiB**。这是源码推导的候选反例，尚未运行。

原因在于：

- `BytesMut::reserve` 申请的是额外空间，已有的 read-ahead 仍然占容量。
- `split_to` 共享底层分配，一个很小的 `Bytes` 也可能保留大块内存。
- `IncompleteMessage` 另有 `String` 或 `Vec` 累积数据。
- `max_write_buffer_size` 限制逻辑长度，不能直接当作 `Vec::capacity()` 上限。

依据 `bytes-1.12.2/src/bytes_mut.rs:412–430,615–809`，`T/protocol/message.rs:13–73,114–145`，`T/protocol/frame/mod.rs:250–287`。

#### 建议的收费规则

真正可靠的收费对象是**同时存活的不同底层分配容量**。

- 共享同一块 backing 的切片只收费一次，直到最后一个引用释放。
- 扩容搬迁期间同时计算旧分配和新分配。
- 已经转交其他队列的内容仍然占用额度，随所有权转移计费。
- 独立计算序列化、JSON 解码、集合展开和业务工作空间。

对于首版，可以作一个条件性的容量推导。

令

\[
R\le16\text{ KiB},\quad H=14,\quad
W=M+64\text{ KiB},\quad D=M+2(R+H).
\]

假定锁定版本的扩容策略满足常见的 `max(2C, required)` 规则，并且下一次读取前已经释放上一条消息的全部 backing 引用，包括自动 Pong。

| 连接持有的缓冲 | 条件容量上界 |
|---|---:|
| Frame backing，含 read-ahead | \(2D\) |
| 未完成的数据消息 | \(2M\) |
| WS 出站缓冲 | \(2W\) |
| 常驻合计 | 约 12.19 MiB |

`2D` 的理由是，需要增长的唯一所有者 backing 要么容量不足，要么前部可回收空间小于仍持有的有效数据。两种情形下，增长前需要考虑的容量均小于 \(M+2(R+H)\)。

因此，建议暂定 **每连接 13 MiB 常驻额度，另给单线程 WS runtime 3 MiB 公共扩容额度**。同一线程上的同步扩容不会互相重叠。引擎线程和其他 worker 的扩容另计。

这个估算要求：

- 连接只有一个 codec owner，读写都经过它。
- 已接收的消息在再次读入前消费、释放，或转移到另一个已收费的有界池。
- 自动控制帧及时 flush，不无限保留之前的 frame。
- 禁止生产环境记录完整帧的 trace。`T/protocol/frame/frame.rs:376–405` 的格式化会额外生成十六进制字符串。

**目前无法证明某个固定 MiB 数是无条件、最小的物理内存上界。** Rust 公开接口明确不保证 `Vec` 的增长策略，allocator 保留、碎片和 RSS 也不能由逻辑容量推出。[Rust `Vec` guarantees](https://doc.rust-lang.org/std/vec/struct.Vec.html#guarantees)

首版验收需要做以下验证，才能冻结数值。

1. 对锁定工具链、`bytes` 和 WS 源码建立分配容量推导，包括增长搬迁和异常路径。
2. 使用测试 allocator 记录每块 allocation 的存活期，强制 `realloc` 搬迁，检查每次分配前已有足够额度。
3. 对分片排列、跨消息预热、read-ahead、缓慢写、Ping、断开和取消做生成式差分测试。
4. 两种 Q7 buffer profile 分别跑满连接数，并验证没有残留的 backing 引用。
5. 在完成的 host 上取得 macOS、Linux 和 D40 的实际内存证据。

有限测试可以推翻上界，完整证明仍需要源码条件和容量约束。

### 1.4 建议的首版整机内存表

D40 的限制为 **768,000,000 bytes，约 732.42 MiB**。

| 项目 | MiB | 耗尽时的行为 |
|---|---:|---|
| redb cache | 64 | 按现有规则逐出 |
| Ledger hot judging replicas | 0 | 首版沿用当前默认值，冷加载 |
| Engine 视图及 rope cache | 16 | LRU 逐出 |
| 常驻树、held、事务、冷加载、重放与临时视图 | 112 | 待 P5-7 校准，不能容纳时拒绝启动或受控停止 |
| 14 条 WS 连接 | 182 | 第 15 条升级前拒绝，CLI 退避 |
| WS 公共扩容额度 | 3 | 只适用于单线程 WS runtime |
| Multipart assemblies | 64 | `AssemblyLimit` |
| 普通请求、已解码参数、队列 | 24 | 有界等待或未记录的资源错误 |
| 单页生成、快照输出、临时序列化 | 16 | 停止生产，释放读事务 |
| `frontier_ref` 集合及索引 | 40 | 逐出，后续 `FrontierRefExpired` |
| `request.missing` 缓存 | 20 | 逐出，后续 `PageCursorInvalid{WaitingExpired}` |
| runtime、线程、日志及其他固定开销 | 24 | 有界管理 |
| **规划合计** | **565** | |
| **距 D40 上限** | **167.42** | |

建议正常运行的总准入目标先取 **528 MiB**，各池不保证同时用满。14 是连接上限，实际接纳还要通过总预算检查。

另给同机一次默认 owner 解锁预留约 144 MiB。P4b:614 已记录 `init` 在 `logN=17` 时的 Max RSS 为 134.6 MiB。显式 `logN=18` 需要进一步降载，尚无联合运行通过证据。

客户端另建议最多一个 64 MiB decoded snapshot，以及 16 MiB 的单次 live commit staging。超过前者返回 `SnapshotTooLarge`，超过后者 reset。host 按页生成，不为每个客户端保留完整快照。

**整张表最不确定的项目是 112 MiB 的引擎工作空间。** `docs/work/2-p2d.md:535–554` 已有某些极端拒绝详情达到 706 MB `VmHWM` 的记录。D67 等后续改动会改善部分路径，但不能据此宣称所有合法工作负载均能运行于 768 MB。

A 的 280 MiB 连接额度偏保守且没有证明。B 的约 270 MiB 总计漏掉了引擎工作集、已扩容 codec、解码放大和同机解锁，64 个连接缺乏成立依据。

---

## 2. 启动选举

### 裁决

**不增加独立 startup lock，不传递选举 fd，不保存最后一次启动的 metadata。采用修订后的 B。**

A 的锁确实可以防止大量 CLI 同时拉起候选进程，减少重复初始化和资源耗尽。但它没有提供额外的单 writer 正确性保证。

### 2.1 B 忽略了现有发布锁的阻塞

`L/lifecycle.rs:52–81,203–233,297–345` 的顺序是：

```text
阻塞取得 .ledger.redb.lock
→ 检查并打开数据文件
→ 探测数据文件锁
→ create_with_backend，包括必要的 repair
→ 释放发布锁
→ 初始化其余状态
```

所以在 repair 期间启动的其他候选可能阻塞在发布锁，长时间收不到 `StoreLocked`。

S1:55–75 的历史记录有 11.5 秒修复。P2d:554 的 D40 记录还有 14.1 秒修复。两者均不能当作未来上限。

B 所说的“其他进程很快退出”在这里不成立。

### 2.2 推荐状态机

1. CLI 计算 instance 和唯一 endpoint，尝试连接并验证。
2. 只有路径不存在或明确 `ECONNREFUSED` 才进入自动启动。
3. 每个 CLI 最多保留一个尚未退出的候选子进程。
4. 候选优先以非阻塞方式争用现有 S1 发布锁。忙则向父进程报告启动竞争，退出。取得锁后仍完整执行 S1 的检查及 redb open。
5. 数据文件的真实排他锁决定唯一 host。其他候选即使通过不同路径进入，也不能成为第二个 writer。
6. CLI 同时监听 readiness 和轮询 endpoint，带抖动退避。失败候选退出后，重新 spawn 的间隔至少两秒。
7. 初始总等待期限建议 30 秒。到期报告明确诊断，不杀死仍在 repair 的进程。已确认锁竞争但始终没有目标 endpoint 时，保留稳定的 `StoreLocked` 语义。
8. `Ready` 只是提示。成功条件是实际连接、peer UID、升级和 `hello` 全部通过。

现有阻塞式 `Store::open` 可以保留。自动启动入口需要一个复用同一发布锁逻辑的非阻塞变体，不能把普通锁竞争错误地报告成 `LocksUnsupported`。

真实 repair 进度只有在接入 redb repair callback 后才能报告。目前 `L/lifecycle.rs:325–335` 的相关配置受 testkit、metrics 条件控制。生产路径暂时只报告 `Opening`。

### 2.3 故障检验

| 场景 | 结果 |
|---|---|
| CLI 在 spawn 前死亡 | 没有需要恢复的启动记录 |
| CLI 在 spawn 后死亡 | 子进程独立完成启动，readiness 的 `EPIPE` 不应使它失败 |
| 子进程取得发布锁后死亡 | OS 释放锁，S1 执行既有恢复 |
| redb 已打开、尚未发布 | 第二个 host 被拒绝，CLI 等待 |
| 发布后、报告 Ready 前死亡 | CLI 重探测，后继合法持锁者处理 stale socket |
| 旧 host 正在关闭 | 新候选可能暂时 `StoreLocked`，退避后重探测 |
| 多个 CLI 同时遇到永久错误 | 各自报告原始错误，禁止循环重启 |
| 临时目录清理了额外选举锁 | A 的旧 fd 和新文件可以形成两次选举。取消该锁便消除了这个状态 |
| 前一版本 host 不兼容 | 报错并保留旧 host，不自动终止或替换 |

readiness pipe 意外关闭也应先重新探测。B 直接认定子进程崩溃并结束，可能漏掉已经成功发布的 host。

空闲退出采用 A 的单 supervisor 线性化方案。仅 CLI 拉起的 host 在无连接且无工作十分钟后退出。`accept` 先发生则取消退出，`Draining` 先发生则新客户端重试。进入 `Draining` 后不再重新发布。

**剩余风险**是初始 N 个候选的进程开销。若真实生产启动竞争证明这一点不可接受，再增加合并启动的机制。当前不为它增加持久状态。

依据 P:100,519–521，S1:23–43，M:3471,3808–3844,3906。

---

## 3. Token 完整性

### 裁决

**采用 B 的无密钥方案，使用明确版本、类型域和 SHA-256 checksum。取消每用户持久随机密钥文件。**

在当前合同下，我没有找到一种通过伪造 token 获得、而通过同一方法的等价显式参数无法获得的额外权限。

关键条件是服务端把 token 中的全部数据视作不可信输入。

### 3.1 反例检验

| 伪造内容 | 服务端必须如何处理 |
|---|---|
| 把 scope 改成另一个文档 | 对目标文档重新鉴权，重建该 scope 的版本 |
| 把 `n` 改到更早的位置 | 验证 generation、位置范围和存储中的真实前缀指纹 |
| 复用 restore 前相同的 `n` | 前缀不同则 `PrefixMismatch` |
| 同时改 token 和客户端回传的 Frontier 指纹 | 从真实 cut 重建该 scope 的 Frontier，并与两者核对 |
| 修改历史页内偏移 | 验证查询、版本、边界、元素、UTF-8 scalar 和位置合法性 |
| 修改 judgment | 必须命中当前缓存中与完整请求四元组绑定的那次判断 |
| 伪造 ACK | 只按本连接实际发送记录返还信用，不接受超前位置 |

伪造者可以故意跳过自己的历史页，也可以谎称已经应用了某个允许读取的版本。现有协议没有证明客户端本地状态真实应用的机制，HMAC 也不能证明应用发生过。

但 B 的论证需要一个重要限定。

**Phase 5 若引入只能从授权生效后的位置读取、只能恢复服务器曾签发的具体 cursor，或授权依赖历史时段的规则，判断就可能改变。** 此时凭另一 scope 的旧前缀合成从未签发的历史位置，可能绕过新的限制。

目前 ADR 0024:69–88,154–166 要求独立鉴权、撤销会话和订阅，没有把 cursor 规定成授权凭证。

S2 的 `integrity-checked` 可以明确为完整性校验和语义复验。HMAC 额外提供持钥方认证，见 [RFC 2104](https://www.rfc-editor.org/rfc/rfc2104.html)。现阶段没有足够理由承担它的文件创建竞争、丢失、备份、迁移和恢复规则。

### 3.2 生命周期

| 对象 | 重启语义 |
|---|---|
| Live cursor | 普通重启有效，前提是 delivery 仍覆盖位置。重建 generation 后失效 |
| History/page cursor | 独立于 live generation。固定版本仍可取得时允许继续 |
| Alias cursor | 重算整个 alias table 的 fingerprint |
| Receipt 页 | 绑定原 receipt fingerprint |
| `frontier_ref` | 仅当前 host 内存有效，重启后 `FrontierRefExpired` |
| Waiting judgment | 仅当前判断缓存有效，失效后 `WaitingExpired` |

`L/commits.rs:110–134,154–179` 还有一个容易写错的边界。`n == evicted_through` 可以利用 predecessor fingerprint 恢复，只有更早的位置才因淘汰失效。

### 3.3 大 Frontier 的历史页

B 的“64 个头以下内嵌，否则只存 ref”可以作为编码优化，不能作为完整恢复协议。

建议 page token 绑定规范化查询、顺序版本、精确 Frontier fingerprint 和下一位置。小集合可以内嵌，大集合允许通过原方法的 `At` 再提供同一集合或重新注册的 ref。

- 重新提供的版本必须与原 fingerprint 相同。
- 原集合仍在，但 restore 后缺失其中某个 head，返回 `PageCursorInvalid{FrontierUnknown}`。
- 只有过期 ref，无法取得集合，返回 `FrontierRefExpired`。
- 超过 524,287 个头且没有有效 ref 时，遵循 S2 已签署的重新命名限制。

绝不能重新解析一次 `tip`，然后把结果接到旧页之后。

依据 S2:1031–1041,1057–1058,1092,1112–1133,1216，M:4051,4349。

---

## 4. Runtime directory 与名字

### 裁决

**采用第三种方案。macOS 与 Linux 都默认使用系统账户数据库给出的 home 下的 `.deve/run`，支持显式统一覆盖。**

| 系统 | 默认位置 |
|---|---|
| macOS | `getpwuid_r(uid).pw_dir/.deve/run` |
| Linux | `getpwuid_r(uid).pw_dir/.deve/run` |
| 两者的覆盖参数 | `--runtime-dir <absolute-private-local-directory>` |

这个选择有仓库自身的先例。`App/unlock.rs:18–33,38–82` 已使用系统账户记录取得 home，原因正是避免 `HOME` 和 `XDG_STATE_HOME` 的变化把同一个用户的锁拆开。

可以抽出公共查询函数，供不含 `owner` feature 的 host 使用。保留原先的系统账户查询方式，避免运行目录依赖 root-key 模块。

### 4.1 为什么不选两份研究的原默认值

| 候选 | 问题 |
|---|---|
| A 的 `$XDG_RUNTIME_DIR` | 同一用户的服务、GUI 和 shell 可能使用不同环境 |
| B 的 `/run/user/<uid>`，不存在时切换 `/tmp` | 用户最后一次 logout 可能删除 runtime directory，仍在运行的 host 与新 CLI 失去联系 |
| `/tmp/deve-<uid>` | 其他用户可以抢先占名。正确权限检查可以拒绝使用，仍然存在拒绝服务问题 |
| Linux 临时目录 | `PrivateTmp` 可能让两个进程看到不同目录 |
| macOS 用户临时目录 | 路径较长，且当前没有足够材料证明 `dirhelper` 如何处理长期存活的 socket |
| macOS `/private/tmp` | 已知 `tmp_cleaner` 的行为较有利，但仍有抢先占名问题 |

公开依据见 [pam_systemd(8)](https://man7.org/linux/man-pages/man8/pam_systemd.8.html)、[systemd.exec(5) 的 PrivateTmp](https://man7.org/linux/man-pages/man5/systemd.exec.5.html) 和 [getpwuid(3)](https://man7.org/linux/man-pages/man3/getpwuid.3.html)。

账户 home 也有边界。网络 home、未挂载 home、只读服务账户及过长路径需要显式选择另一处私有本地目录。不能悄悄切换到另一个默认目录。

### 4.2 名字

保留 A 的完整摘要。

\[
d=\operatorname{SHA256}(
\texttt{"deve-notebook.endpoint.v1\textbackslash0"}
\parallel \mathrm{RepoId}
\parallel \operatorname{u32be}(|P|)
\parallel P).
\]

其中 \(P\) 是 store directory 的 raw `realpath` 字节。

文件名为 `<64 lowercase hex>.s`。两平台统一限制完整路径不超过 103 字节，因此 runtime directory 最长为 36 字节。超过时明确报错并允许覆盖，不自动截断。

B 的 128-bit 摘要具有足够低的意外碰撞概率，但 `hello.instance` 只能发现仍然活着的错误监听者，无法在删除陈旧文件前验证一个已经消失的实例。这里保留完整摘要的成本可以接受。

### 4.3 权限及重新发布

- runtime directory 必须属于当前用户，0700，拒绝 symlink 和放宽权限的 ACL。
- 检查父目录的可替换性，尽量使用已检查的 dirfd。
- socket 使用私有 umask，目标权限 0600。
- 双方在 WebSocket 升级前核对 peer UID。
- 客户端继续检查 `deve.v1`、协议版本、能力、pin 和 raw `hello.instance`。
- 使用另一设备密钥的合法客户端允许按 S2 进行 `session.bind`。

依据 `App/key_file.rs:96–132`、`App/acl.rs`、S2:39–54,58–90,900–917，以及 [Linux unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html)、[Apple getpeereid(3)](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man3/getpeereid.3.html)。

**建议周期性检查 socket 是否仍然存在。** 由 supervisor 执行低频检查，例如每 30 秒一次。

- 原名消失，目录仍可信，且仍持有数据库锁，可以重新 bind、listen、发布。
- 路径已经指向其他 inode、普通文件或不可信目录，停止自动修复，报告明确错误并受控退出。
- 保留原有已连接客户端，不因重新发布重建其会话。
- 进入关闭过程后禁止重新发布。

剩余风险是 pathname 重新解析竞态。P4b:432、P5:459 的 G24 仍需独立处理，不能把上述权限检查写成已解决 G24。

---

## 5. Socket 发布

### 裁决

**首版采用 A 的直接 bind。B 的 rename 在 Linux 本地 pathname socket 上具有合理的系统语义支持，但不值得为 P6 增加临时名字和清理状态。**

| 属性 | A 的直接 bind | B 的临时 bind 后 rename |
|---|---|---|
| 需要处理旧 endpoint | 需要 | 仍然需要 |
| 可见但尚未 listen 的窗口 | 有 | 可以避免 |
| 临时 socket 残留 | 无 | 有 |
| 覆盖普通文件、symlink 的风险 | bind 自身会失败 | 普通 rename 可以原子覆盖 |
| 崩溃恢复 | 缺失或 stale 两种常规状态 | 还要识别和处理临时名 |
| 客户端重试 | 已经需要 | 同样需要 |

Linux 的 [rename(2)](https://man7.org/linux/man-pages/man2/rename.2.html) 支持同一文件系统内原子替换名字，[unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html) 说明 pathname socket 具有正常的 unlink 生命周期。

据此推断，在支持该语义的 Linux 本地文件系统上，rename 保留绑定的 socket 对象，使用新名称连接是可行的。这里没有取得 Linux 实机 rename 后连接的独立证据，不能把这个推论扩大到所有 Unix 文件系统。

更重要的是，**原子替换本身不检查目的文件是否属于本实例**。

推荐发布流程：

1. 已取得真实 redb 锁，完成引擎初始化。
2. 重新探测最终 endpoint。
3. 对缺失路径直接 bind。
4. 对明确拒绝连接的旧 socket，检查目录、类型、UID 和 inode，删除前再次核对身份。
5. 遇到可连接的监听者、权限错误、超时、普通文件、symlink 或身份变化，拒绝删除。
6. bind，确认权限，listen，记录该 pathname 的设备号及 inode，然后报告 `Ready`。
7. 正常退出时，在释放 redb 锁之前，仅删除仍属于自己的 pathname。

崩溃最多留下缺失路径或陈旧 socket。两种情况都已经由启动协议覆盖。

依据 P:519–521，M:3499–3506。

---

## 6. 宽 Scope

### 裁决

**保留 S2 已签署的两类宽 Scope。可以复用窄读取，不需要为每类 Scope 新建一种 replica，但需要一个统一的版本计算入口。**

单纯让 host 循环调用现有 `Scope::Document` 不足以满足合同。

### 6.1 决定性反例

P5:267,274 已给出明确例子。

原始 Frontier 为

\[
F=\{t0,tm\}.
\]

读取文档 `c0` 后，返回的文档版本可能是

\[
F_{c0}=\{t0,m1\}.
\]

这个版本重新读取 `c0` 是正确的，但用它读取另一份文档时会丢失 `tm`。

因此既不能在循环里反复读取 `tip`，也不能把第一份文档返回的版本当作整个宽 Scope 的版本。

### 6.2 最小实现

建议在 core 增加一个共同的 cut 解析操作，复用 `E/version.rs:183–238` 的实现。

| Scope | 返回版本 |
|---|---|
| 单文档 | \(heads_L(T\cup D_i)\) |
| 树 | \(T\) |
| 文档集合 \(S\) | \(heads_L(T\cup\bigcup_{i\in S}D_i)\) |
| 分支上的 repository cut | 树和该分支全部文档 heads 的 ledger-order 极大元 |

先取得并固定整个 Scope 的版本，再用它分别读取文档或树。外层页面、游标、ref 和快照始终绑定共同的版本。

现有 `E/read.rs:790–815` 的 `view_inclusion(branch,at,[])` 已经能够取得全分支的版本。适合抽取其共用逻辑，避免让 host 借一个业务查询间接计算版本。

仍需在 P6 规定文档 ID 的规范顺序、集合重复项、未知文档、已删除文档、全仓库导出的成员和记录格式。repository cut 在这里按分支上的文档与树理解，治理读取继续遵守 P5:268–269 的独立规则。

### 6.3 流不能只过滤事件

S1:435 要求 `stream.open` 在同一个 redb read transaction 中读取 scope heads 和提交高水位。

宽 Scope 还要求：

- 一次跨文档提交只产生一个原子应用边界。
- 按 `MAIN` 和 proposal 的可见性计算各文档变化。
- 一次提交没有可见文本变化时，仍正确维护提交位置及适用的 Frontier。
- 全仓库订阅必须处理后续新建、移动、删除及恢复文档。
- live 和从 delivery 恢复的路径具有相同的提交语义。

所以 host 可以负责分页、过滤和发送，core 必须提供按确定提交位置取得版本及变化的能力。

### 6.4 Phase 2 到底谁需要

| 用途 | Phase 2 需求 |
|---|---|
| 跨文档 undo、redo 取得共同的 B | 明确需要。S2:753–764,1154 |
| 多文档一致读取 | S2 §6 已提供，原始 IPC 和 CLI 可以消费 |
| 全分支版本和逐 op reconciliation | 已有 `view.inclusion` 的直接用途 |
| 整仓库一致导出 | 有合理用途，具体输出格式尚缺 |
| 宽 Scope 长期在线订阅 | 目前没有找到必须依赖它的独立 P6/P7 验收旅程 |

A 正确识别了 Scope 缺口，但无需把它扩大成全新的引擎类型体系。B 的“引擎只改两处”低估了固定版本和分页接口的工作。

**不建议主动延期。** 如果 owner 希望缩减 Phase 2，最适合单独延期的是宽 Scope 的长期订阅，必须明确修改 S2，不能让实现静默拒绝已签方法。

---

## 7. 输入展开与空帧攻击性用例

### 裁决

**A 的算术成立。这是产品入口开放前必须修复的资源缺陷。可以在已签语义内修复。**

### 7.1 输入大小

`crates/deve-model/src/request.rs:46–69,94–118` 的编码给出：

| 字段 | 字节 |
|---|---:|
| version | 2 |
| RepoId | 32 |
| form | 1 |
| frame count | 4 |
| 每个空 blob 的长度 | 4 |

因此

\[
N=\left\lfloor\frac{16\,777\,216-39}{4}\right\rfloor
=4\,194\,294.
\]

对应请求实际长度为

\[
39+4N=16\,777\,215.
\]

还剩一个字节。把其中一个空 blob 改成长度 1 的损坏帧，就能构造正好 16 MiB、64 个 multipart part 的输入。

测试必须在已初始化的仓库上进行，并使用正确的 repo、key 和 digest。未初始化仓库会先命中 `NotInitialized`，无法触发目标路径。

### 7.2 预计峰值

`L/settlement.rs:388–410` 对 `frames.len()` 直接预分配：

```rust
Vec<(Option<OpId>, Response)>
```

随后为每个空帧保存一个 occurrence。

| 同时存活的对象 | 容量估计 |
|---|---:|
| canonical 输入 | 16 MiB |
| `&[u8]` 引用数组，每个 16 字节 | 64 MiB |
| occurrence 数组，按每项约 40 字节估算 | 160 MiB |
| **小计** | **约 240 MiB** |

实际 occurrence 大小取决于具体 Rust 类型布局，需在锁定工具链上确认。若实现额外构造 `Vec<Vec<u8>>`，仅外层 Vec 描述符还可能增加约 96 MiB。

这尚未包括 engine、事务、其他连接或 allocator 的开销。

### 7.3 最小修复

`crates/deve-ledger/src/frame.rs:22–46` 已明确 stage 1 通过条件。

\[
\operatorname{frame\_len}\ge4+2+64=70.
\]

考虑外面的 4 字节 blob 长度，16 MiB 中通过 stage 1 的帧最多有

\[
\left\lfloor\frac{16\,777\,216-39}{74}\right\rfloor
=226\,718.
\]

这给出了一个非常便宜的结构性限制。

建议：

1. 在 `deve-model` 提供可重复遍历的借用型 frame 序列，直接遍历 canonical bytes。
2. Engine 和 ledger 接口允许使用这种序列，消除四百多万个 slice 描述符。
3. `Trial` 只为通过 stage 1 的 occurrence 保存紧凑结果及原始下标。
4. stage 1 失败统一隐式表示。保存第一个失败位置和 framing 原因即可，必要时可以从输入重遍历恢复各 occurrence 的语义。
5. 禁止按外层 frame count 分配结果数组。实际预留受输入字节和通过 framing 的数量约束。

**不能遇到第一个坏帧就结束 trial。**

例如早先的合法帧先 parked，后面的帧使它进入最终 rejected 状态。那么最先报告的错误可能仍然是前面的帧。

此外，所有通过 stage 1 的帧都可能影响 `rejected_seen`，即使它们出现在第一次 framing 失败之后。

必须保留：

- 每次合法 occurrence 的 `New`、`Duplicate` 和其他判决。
- 原始下标及第一个应报告的 rejection。
- 完整 fixpoint。
- claim、pending、hold 及 `DependsOnRejectedRequest`。
- rollback 后正确的 `rejected_seen`。

依据 S2:179–192,252–264,996,1492，`L/settlement.rs:419–458,504–537`。

A 的方向正确。B 没有把这个展开路径纳入预算。

### 7.4 关闭条件

- 最大空帧输入及恰好 16 MiB 输入。
- 有效帧、重复帧、坏签名、坏 framing、前置 parked 后置唤醒的混合输入。
- 与原 trial 在可承受规模上的 differential test。
- 比较 receipt、failing index、claim、最终 ledger、`rejected_seen` 和重发。
- 对 ledger 修改执行仓库要求的 property/differential test 和 cross-model review。

修复无需增加 frame 数量的产品限制，也无需改 Op v1。尤为重要的是，不能把它改成 `AssemblyBroken`，否则会改变记录和重试语义。

其他待查放大路径仍包括百万级 splices、宽 Frontier 的集合展开、`CommitInfo` 的 admission 数组及其复制。`L/commits.rs:316–344` 超出 delivery row budget 后仍继续收集 admissions，`E/events.rs:89–95` 又进行一次 clone。

---

## 8. 引擎完成前能开始什么，以及统一交付顺序

### 裁决

**技术上可以提前准备前三个实现部分以及测试设施。正式阶段顺序仍遵守 D56 的 P5 后 P6。**

`P:146–148`、`D:81` 已签署阶段顺序。B 把能够并行开发直接推到了可以立刻开始正式实施，这两件事需要区分。

建议统一为以下顺序。数量按当前 82 个 P6 验收 ID 分配，每行只计一次。

| 部分 | 交付内容 | P6 行数 | 引擎依赖 |
|---|---|---:|---|
| 0 | 精简规格、合同勘误、wire examples、资源和故障表 | — | 无 |
| 1 | `deve-model` typed wire、严格 JSON、canonical 与 wasm fixtures | 5 | 无 |
| 2 | `deve-protocol` 升级、双端 session、credit、超时、准入、assembler | 9 | 可先用内存双工流 |
| 3 | endpoint、自动启动、readiness、idle、权限与进程测试 | 9 | 真实集成需要 `Engine::new`、`repo_status` |
| 4 | writer、输入放大修复、会话绑定、单次写入和 receipt | 8 | 与 P5-6 协调 |
| 5 | Multipart 完整 settlement、竞争、损坏帧及丢回复 | 13 | 部分 4 |
| 6 | 固定版本、分页、ref、宽 Scope、bootstrap、G19 | 11 | P5-6 对应命令完成 |
| 7 | delivery 拉取、快照交接、resume、reset、慢订阅者 | 13 | 部分 4、6 |
| 8 | C30、commit 故障、确定性 crash、恢复工具 | 10 | 完整读写和流 |
| 9 | 最终资源值、联合 unlock、双平台、D40 | 4 | 全部完成 |
| **合计** | | **82** | |

提前准备还包括 crash harness、第二 UID fixture、无锁文件系统 fixture，以及原型所缺的异步差分测试。

### 与 P5-6 的具体冲突

`P5:638` 把 P5-6 分成五步。当前草稿已经有 create plumbing 和纯 diff，后续仍有 `doc.edit`、其他树命令及 anchor/alias、undo/redo。

| 共享位置 | 冲突来源 |
|---|---|
| `deve-core/src/engine.rs`、`lib.rs` | command 入口、session binding、公开接口 |
| `deve-core/src/command/{mod,auth,graph,tree}.rs` | 各 builder、授权和临时依赖图 |
| `deve-core/src/{diff,cache,read,version,events}.rs` | edit、投影、订阅、共同 cut 和 next base |
| `deve-core/tests/{commands,views,oracle_commands}` | 当前命令语义与新增长期会话测试 |
| `deve-model/src/request.rs` 及 `request/command.rs` | canonical、借用输入和参数边界 |
| `apps/deve/src/{device,identity_store,init}.rs` 及 identity tests | signer、bootstrap 和 IPC 移交 |
| workspace manifest、`Cargo.lock`、`scripts/check-product-features.sh` | crate wiring、feature 隔离 |
| `docs/acceptance/flows.toml`、S2、P5 | 验收绑定和合同勘误 |

建议这些共用文件由在做 P5-6 的部分继续拥有，P6 先固定所需接口和独立 fixtures。避免两个实现同时改 command 入口。

`whole` 的生产结果仍需等待 P5-7 的 `D_max`、`W_max` 冻结。G19 需要真实的跨 DAG 命令及重发证据。

---

## 9. 联合记录不得重复的其他错误

### 9.1 高优先级判决

| 项目 | 核查与裁决 |
|---|---|
| 会话作者 | S2 已决定打开时绑定，完整会话内不变。两份研究的方向正确，不必重开 V1。 |
| 第二个作者的 grant | B 的现状描述不准确。`E/command/auth.rs:11–17` 要求所有可见作者都等于请求作者。加入另一作者后，现有实现会拒绝两者。 |
| 撤销后的重发 | 必须先查原记录。不能在 host 入口提前按当前授权拒绝已结算请求。 |
| 无作者变为有作者 | 当前会话仍无作者，需重新连接。现有草稿会动态改变结果。 |
| `session.bind` | 按 S2:1286–1287，`BadSessionProof` 关闭连接，`BindNotAllowed` 只返回错误。修正 §1.12 的概括性文字。 |
| 严格 JSON | B 推断 serde derive 默认拒绝未知字段，错误。自描述格式默认忽略未知字段，需要 `deny_unknown_fields` 或等价 visitor。[Serde 官方文档](https://serde.rs/container-attrs.html) |
| `init` 开库 | B 建议 CLI 先建空库再关闭。P4b:428–431、S2:1145 已将产品 store 创建、打开和首 grant 的原子检查交给 host。 |
| 空库定义 | 使用是否已有 `dag_log` 行，遵循 S2:1492 的 row 4c。旧的 `ops`、pending 和 requests 三表空条件已被修订。 |
| `adopt` 作者查询 | `hello.author` 只代表 host key，不能替代对指定 grantee 的作者读取。 |
| 磁盘满 | B 将磁盘满全部归为 commit error，过宽。需按发生阶段及 store 返回的错误分类。 |
| 恢复工具 | P5:452–459 已把恢复命令行给 P6。真实 journal resend 和被拒绝的首次 genesis 恢复仍在 P7。 |

会话入口建议由引擎接收已经冻结的 `(session_key, bound_author)`，请求的 `author` 仍由 digest 覆盖，并与绑定值比较。

每次签名依然在 writer 的当前 cut 检查 grant、revocation、capability 和 lease。旧作者被撤销且无其他候选时，依照既有优先级产生记录型 `SigningRefused{Revoked}` 或 `AliasNotAuthorized`。

依据 S2:65–107,156–173，P5:285–288，`E/engine.rs:139–180`、`E/command/mod.rs:143–161`。

草稿 `docs/work/2-p5.md:726` 的低层 `Engine::settle_command` 可见性仍是 P5 的既有待决项。我的建议是产品只暴露经过完整检查的命令入口，测试计划注入留在 testkit。P6 不依赖公开的低层绕行入口。

### 9.2 订阅与 delivery

两份研究对拉取式订阅的方向一致，建议保留。

- Engine 成功更新全部视图后，只发布最新 `(generation,n)` 和必要的快速访问数据。
- host 可以使用 `watch`，core 继续保持同步，不引入 Tokio。
- Ledger 提供有界的 `delivery_after` 类读取，按 admission 顺序取得后续提交，而不是从 receipt ops 重建。
- Core 提供按旧位置重建 scope 初始状态，并连续推进若干提交的接口。
- 热环可选，按字节限制。热环 miss 后继续查 delivery，不能直接 reset。

`E/events.rs:120–167` 当前仍是无界 `mpsc::channel()`。`L/commits.rs:94–134,241–252` 的 `live_cut` 可以验证旧位置并重建 heads，但读取过程跳过了 admission IDs，单独使用它无法交付后续全部提交。

B 要求快路径与冷路径逐字节相等，作为固定配置的测试标准很好。合同所必需的是相同提交序列、原子边界、字符身份、位置及最终版本。合法的窗口协商不同可以导致消息分片不同。

信用按完整 JSON 字节收费。消费 part 可以归还信用，应用 cursor 只在整份 snapshot 或 commit 安装完成后前进。两者混用会让大于窗口的提交死锁。

依据 S2:1061–1092。

### 9.3 错误、停机和提交故障

| 故障 | 正确结果 |
|---|---|
| 检测到损坏 | 当前调用 `StoreCorrupt`，后续 `StoreStopped`，停止服务并退出 |
| commit 返回错误，持久性未定 | 无终局 receipt，无该次事件。重新打开后按原 ID 和 digest 恢复 |
| commit 已成功，更新视图时发现损坏 | commit 保留，旧 host 不发布该事件，重发得到原 receipt |
| commit 后读取出现普通 I/O 错误 | 保留原错误类别，触发共享停止 |
| writer panic | 停止接受请求，按结果未定处理，不复用原 Engine |
| 慢读客户端 | 有界输出和信用，写期限到关闭该连接，释放相关资源 |

P5:255–259 和 `E/engine.rs:67–85` 已对 commit 后的视图失败作出区分。

现有 `L/crash.rs:163` 的 `FAIL_COMMIT` 在真实 `txn.commit()` 之前触发。它不能单独证明持久化之后 commit 调用仍返回错误的路径。

P6 需要在测试 backend 的实际同步点后注入错误，并独立验证 reopen 后的存储状态。`L/backend.rs:193–217` 已有相关观察位置。

同一连接可以保证已经决定的响应及事件发送顺序。其他订阅者无需等待提交者实际收到网络确认，否则提交者断线就会阻塞所有订阅。

### 9.4 G19 与分页

A 对 G19 的识别成立。

\[
next\_base=\\operatorname{heads}_L(B\cup ops)
\]

其中 `ops` 必须包含完整 receipt 的所有分页内容。anchor 和零 op 命令保留原始 B，alias 不产生 next base。

建议成功 command 响应及同一原请求重发时，提供独立的 `next_base` 元数据，包括 count、fingerprint 和有效 ref。它不进入持久 receipt 或其 fingerprint。

`request.status` 只有 request ID 和 digest，通常无法恢复未持久化的原始 B，不能要求它无条件返回 next base。

A 的 524,282-head undo 候选在编码长度上成立，约 16,777,192 字节。但产生超过 524,287 个 maximal heads 的因果图仍需通过真实命令验证，不能把候选构造算成 G19 已证实。

依据 S2:250,852–855,1120–1126，P5:277,452，`E/read.rs:819–847`，M:4600。

此外，当前 `PageCursor` 是进程内私有状态。`E/read.rs:154–179,869–902` 的字段内位置操作依赖合法 cursor。恢复 wire token 时必须先检查边界，特别是 `Revert` targets 的 offset，避免让伪造位置进入未经检查的下标或减法。

`tree.resolve` 的 `AmbiguousPath` 还要求分页返回全部候选，但现有签署方法缺少明确的 continuation 输入。S2:1147,1236 需要一起补齐。

### 9.5 验收证据

重新统计 M 的结果如下。

| 类别 | 数量 |
|---|---:|
| `due = "P6"` | 82 |
| Gate | 78 |
| Observation | 4 |
| `linux+macos` lane | 80 |
| `pr` lane | 1 |
| `external` lane | 1 |
| 当前 `planned` | 82 |

`ipc_subscriber_queue_bound` 的 `pr` lane 不能自动取消 P:552 的双平台要求。D40 的 external observation 保留其指定环境。

- `cli_spawn_race` 必须是 N 个真实生产 CLI 进程。
- 第二 UID 必须是真实另一用户的进程，而且至少一次实际到达 peer credential 检查。
- 不支持文件锁必须覆盖真实不支持或具备等价、可核验文件系统语义的环境。
- crash hooks 与产品构建隔离。不得把含 testkit 的集成测试二进制当作生产 spawn 证据。
- Linux 可以在符合规格的本地容器中取证，不需要为了获得 CI 而推送。
- 缺少环境时保留 blocked，不把模拟或跳过计为通过。

D62 已明确划分 raw IPC 重发和 P7 真实 journal 恢复。这里没有需要重新讨论的阶段选择。

---

## 10. 真正需要 owner 确认的四项

| 需要决定的合同 | 推荐 | 成本与影响 |
|---|---|---|
| **1. 无锁文件系统的验收措辞**。M:4025 要求在任何 writable open 前失败，S1:29–40 则要求使用同一个 read-write fd 探测数据文件的真实锁 | 将验收改为在 redb 打开、修复或写入数据库之前失败。允许为锁探测取得不会截断文件的 R/W fd | 修改一条验收措辞并补充负向控制。保留现有 S1 和 fail-closed 行为 |
| **2. 旧设备密钥丢失时的 `InitDeviceChanged`**。P4b:144,154,326 要求附带原请求状态，S2:199 限定当前 key namespace | 完整验证 `init.request` 后返回已核实的 ActorId、Grant OpId。旧 namespace 无法访问时允许 `status_unavailable`，保留原记录，不生成替代密钥 | 极端恢复场景少一项诊断信息。避免新增跨 key 查询权限。若坚持状态必得，需要另行批准本地专用查询能力 |
| **3. S2 的 wire 补充**。G19、宽 Scope 及超大字段分页 | 批准 command 响应的非持久 `next_base` 元数据，统一固定版本 continuation，补上 `AmbiguousPath` 分页及本文的宽 Scope 定义 | 增加少量 wire 字段和 fixtures。原始 Op、request digest、receipt 和存储格式保持不变 |
| **4. 768 MB 支持边界及资源不足行为** | 以单 host 加一次默认 owner 解锁作为首版联合目标。允许资源不足时在结算前返回未记录的 `ResourceExhausted`，已有已签专用错误继续优先使用。明确超宽 host-issued Frontier 无法容纳时的行为 | 资源不足时客户端可能需要重试或减少负载。需要完成联合峰值、极端输入及失败恢复验收。不能承诺任意规模仓库在 768 MB 下均可服务 |

第一项还有直接的系统依据。Linux 的写锁要求文件已按可写方式打开，见 [fcntl 锁手册](https://man7.org/linux/man-pages/man2/F_SETLK.2const.html)。因此验收目前的字面条件与现有探测设计确实冲突。

---

**最终判断**

P6 最大的正确性风险依次是输入展开造成的资源失控、有效 cursor 的完整重放、commit 持久性不确定时的故障处理，以及冻结会话作者与动态授权的组合。

启动选举、token 密钥和 socket 原子替换都可以选用较简单的实现。Gate 原型值得保留为后续优化证据，等真实 host 的双平台资源验收表明生命周期预留确实成为限制，再决定是否引入。

这次联合记录完成了源码及合同核查。**内存条件上界、Linux socket rename 行为、异步 Gate 的完整正确性和最终生产验收仍未取得运行证据。**
