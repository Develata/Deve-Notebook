# P6 独立研究报告：Host 进程与本地 IPC

> 历史记录。现行范围与状态见 [work/2-p6.md](../../work/2-p6.md)。

## 最重要的十个结论

| # | 结论 | 置信度 |
|---|---|---|
| 1 | **保留 Q3 的 crate 边界。** `deve-model` 拥有完整的 typed wire catalog 和严格 JSON 编解码，`deve-protocol` 拥有双向会话，`deve-core` 拥有仓库语义，`apps/deve` 拥有进程、资源和操作系统集成。无需新增 workspace crate。 | 很高，98% |
| 2 | **第一版采用一个 Tokio I/O 线程、一个同步 writer 线程。** 所有需要访问 Engine 的操作，包括分页读取，先在 writer 上串行执行。预留以后拆出独立读线程的接口。 | 高，85% |
| 3 | **订阅应以持久化的 delivery cache 为交付依据。** Writer 发布有界的高水位通知，订阅者按 cursor 拉取。当前 `mpsc::channel()` 必须改，单纯换成有界消息队列仍不够。 | 很高，97% |
| 4 | **Q7 对 WebSocket 内存的判断成立。** 两个 0.30.0 库的公开 API 都无法在解析帧头后、分配帧体前插入准入判断。必须在开始轮询连接以前预留最坏情况，并把分片累积和缓冲容量算进去。 | 很高，99%，已核上游源码 |
| 5 | **768 MB 是整个进程及其共存负载的约束。** 当前实现还无法证明满足它。最危险的放大来自常驻树、commit 信息、事件构造、超多空 frame 的 signed entry，以及合法的大型命令。 | 很高，96% |
| 6 | **CLI 启动选举、store 发布锁、redb 排他锁分别承担不同职责。** 建议增加一个临时的启动选举锁，由获胜 CLI 交给子进程，最终所有权仍完全服从 redb。 | 高，93% |
| 7 | **当前 `prepare` 与签署的会话语义冲突。** 作者必须在 `hello` 时固定，写入时只重新检查授权。最后一个 grant 被撤销后，现有会话的正确结果通常是可记录的 `SigningRefused:Revoked`。 | 很高，99%，已核草稿源码 |
| 8 | **Live cursor 和固定版本的 page cursor 应能跨普通重启。** 推荐持久化用户级随机 HMAC 密钥。`frontier_ref` 和 waiting judgment 使用进程内随机引用，随重启失效。 | 高，94% |
| 9 | **所有 ledger 操作统一经过 host，包括首次授权。** `init` 保留本地密钥和记录流程，`grant`、`revoke` 本地签名后通过 `entry.submit` 提交。当前存在旧设备密钥丢失时无法按 S2 查询原状态的合同缺口。 | 很高，97% |
| 10 | **P6 可以分成九个独立交付部分，外加一个贯穿各部分的 bootstrap 适配任务。** 已将现有 82 条 P6 验收行逐一分配，覆盖全部 78 条 gate 和 4 条 observation。真正的 CLI journal 恢复继续留给 P7。 | 高，95% |

**总体判断**：P6 的架构方向已经足够稳定，可以开始写详细 spec。现在最值得先解决的是内存准入、事件重放接口、会话作者生命周期、超宽版本的返回方式，以及 bootstrap 的身份恢复。这些会直接影响后续模块接口和验收设计。

---

### 研究基线与证据范围

本研究只读完成，没有修改仓库、检出分支、运行性能测试或生成文件。

| 对象 | 本次核对的版本 |
|---|---|
| `Deve-Notebook`，`main` | `8dfc1d14eb52002375d66538eb9ea2a5313e2f5a` |
| `Deve-Notebook-p56a`，`p5-6a-commands` | `b95167bfcdd58a5df29129ac11df81eb0407a84f` |
| WebSocket 实现 | `tungstenite` 和 `tokio-tungstenite` 0.30.0 的公开源码 |
| 验收矩阵 | P6 共 82 行，P7 共 22 行 |

两个检出在最后复核时仍是上述 HEAD，工作区没有显示未提交变更。引擎结论针对这个草稿快照，不能当作最终 P5 实现结论。

以下使用这些文件简称，数字均为本次基线的行号。

| 简称 | 文件 |
|---|---|
| A | `docs/architecture.md` |
| P | `docs/work/2.md` |
| S1、S2 | `docs/work/2-s1.md`、`docs/work/2-s2.md` |
| P4b、P5 | `docs/work/2-p4b.md`、`docs/work/2-p5.md` |
| ADR24 | `docs/adr/0024-remote-client-mode.md` |
| M、R | `docs/acceptance/flows.toml`、`docs/acceptance/README.md` |
| D | `docs/research/2026-11-18-decision-log.md` |
| L | `crates/deve-ledger/src/store/` |
| E | `../Deve-Notebook-p56a/crates/deve-core/src/` |
| App | `apps/deve/src/` |

**证据标记**：下文的「已签署」表示合同已有决定，「源码」表示本次实际核对，「建议」表示我的独立设计判断，「待验证」表示需要实现或验收证明。所有新资源数字都是设计起点，没有实测含义。

---

# 1. Boundaries：模块边界

## 1.1 推荐的模块划分

**建议，置信度 98%。**

Q1、Q3、Q8 已决定 crate 方向。P6 应把职责细化到模块，避免随着 WebSocket 接入出现第二套命令模型。

依据 P:91–98，A:75–95，S2:943–955、1135–1166。

```text
apps/deve
├── cli/
│   ├── bootstrap
│   ├── connect
│   ├── spawn
│   └── recovery
├── host/
│   ├── supervisor
│   ├── endpoint
│   ├── startup
│   ├── writer
│   ├── dispatch
│   ├── admission
│   ├── subscriptions
│   ├── tokens
│   └── shutdown
└── 现有 device / key_file / init / entries / root_* 等模块

deve-protocol
├── handshake
├── transport
├── limits
├── session
├── multipart
├── credit
├── stream
├── token
└── client/
    ├── session
    ├── calls
    ├── uploads
    └── staging

deve-core
├── engine
├── command
├── read
├── events
├── cache
├── version
└── delivery                建议新增模块

deve-model
├── request                 已有 canonical 编码
├── session                 已有本地证明消息
├── code
├── catalog
├── wire/
│   ├── envelope
│   ├── commands
│   ├── reads
│   ├── events
│   ├── receipts
│   └── errors
└── json/
    ├── decoder
    ├── fields
    ├── primitives
    └── encoder
```

这里的目录名可以调整，归属应固定。

### `deve-model`

负责所有具有跨适配器语义的类型及其纯函数。

- 十二种 durable command、signed entry、read、session method、事件和错误。
- JSON-RPC envelope、typed params 和 result。
- `RequestId`、`CallId`、`Digest`、限长标识符。
- `At`、`Scope`、不透明 token 的 wire 表示。
- receipt summary、detail page、missing page。
- 已签署的 request canonical encoder 和严格 binary decoder。
- JSON 字段合法性、规范化编码、协议级错误分类。
- 纯计算的指纹及签名消息编码。

现有 `crates/deve-model/src/request.rs:37–146` 已有 `RequestV1`、命令解码和请求编码。`request/command.rs:192–202,537–605` 已经做了部分长度、顺序和集合验证，可以直接延续这种风格。

应补充完整的 signed-entry canonical decoder。尤其不能让 multipart 的解析另写一套命令规范。

### `deve-protocol`

负责与某个连接有关的全部状态。

- WebSocket 配置、HTTP upgrade、`deve.v1` 协商。
- 连接级 `hello` 和能力协商状态机。
- Call ID 的生命周期。
- `session.bind` 的调用顺序、挑战是否已使用。
- multipart 的状态、截止时间、part 校验。
- credit、ack、消息序号、客户端 staging。
- 按完整 JSON 字节数切分消息的算法。
- client session、响应分发、重连后的重新协商。
- token 的类型化编码格式与版本检查。

它可以接收一个抽象的 token 验证或签发接口，但不读取用户密钥文件，也不直接访问 Engine。

### `deve-core`

保留仓库语义的唯一实现。

- 本次绑定使用的默认作者查询。
- 写入时的授权和当前状态判断。
- command 和 signed entry 结算。
- 固定版本读取、版本投影、`next_base`。
- delivery 的回放与事件生成。
- 读缓存、视图更新和错误后的停止语义。

`deve-core` 不知道连接、socket、JSON、Tokio 或客户端 credit。

### `apps/deve`

负责把前面三者组合成可用进程。

- 设备密钥与 `DeviceSigner`。
- Unix socket、UID、文件权限。
- 配置、pin、store 开关和进程生命周期。
- 所有按 host 计算的资源预算。
- writer 调度、连接数、任务取消和故障广播。
- 持久化 token 密钥。
- `frontier_ref` 和 waiting judgment 的进程内缓存。
- CLI 启动 host、离线 recovery。

当前 `App/main.rs:1–5` 仍是入口占位，`App/lib.rs:13–40` 已经有基本 feature 分隔。直接在现有 `deve_app` library target 中组织 host 模块即可。

不需要现在就建立 `deve-host` crate。

## 1.2 严格 JSON decoder

这是整个 wire 实现中最容易因成熟库默认行为而偏离合同的部分。

**建议采用 `serde_json::Deserializer` 加手写的 schema visitor，并在需要保留原始 JSON 拼写的字段使用借用的 `RawValue`。**

不应经过 `serde_json::Value` 后再转换为 typed request。重复成员在这个阶段可能已经被覆盖。

例如：

```json
{"doc":1,"\u0064oc":2}
```

这两个成员解码后的名字相同。必须在插入任何 map 之前拒绝。S2:941–964。

具体设计如下。

| 层次 | 做法 |
|---|---|
| 整条消息 | 先执行 WS 大小限制，检查单条完整 UTF-8 JSON，拒绝尾随内容 |
| Envelope | 手写 `MapAccess` visitor，每个已知字段具有一个 seen bit |
| 字段名 | 先做 JSON unescape，再匹配字段枚举和检查 seen bit |
| `params` 先于 `method` | 暂时借用其 `RawValue`，知道方法后重新进入对应 schema |
| 所有嵌套对象 | 使用同样的重复字段检查，不能只检查最外层 |
| 数值 | 检查原始数字 token 的语法及范围，明确拒绝 `-0`、小数和指数 |
| `u64` | 只接受规范十进制字符串，检查前导零和溢出 |
| 标识符 | 固定长度、小写 hex，解码成定长数组 |
| Base64 | 标准 alphabet、规范 padding、零 pad bits，严格解码后核对规范形式 |
| set | 按解码后的原始字节比较，严格递增，再构造集合 |
| list | 保持顺序，先检查元素总数与字节预算 |
| text | 接受 surrogate pair，拒绝孤立 surrogate，不执行 NFC、换行或 BOM 归一化 |
| optional | 缺失为 `None`，显式 `null` 拒绝，保留 error response 的特殊 `id:null` |
| 长度 | 每次 `reserve`、乘法、展开前先检查，使用 checked arithmetic |

`RawValue` 只承担延迟解析。借用一段原始 JSON 本身不能证明其中的所有字符串和嵌套成员已经通过 S2 的检查。后续必须全部进入 typed visitor。

相关公开接口见 [serde_json RawValue](https://docs.rs/serde_json/latest/serde_json/value/struct.RawValue.html)。

我还建议单独规定解析错误的优先级。

1. WS 或消息上限。
2. JSON 语法及顶层类型。
3. envelope 中可判定的无效或重复调用 ID。
4. 连接状态，如 `HelloRequired`。
5. method、params、canonical 字段及长度。
6. S2 §1.5 的 creating key、digest、repo 等结算顺序。

顶层数组无论内部是什么，都只产生一次 `-32600`、`id=null`，其内容绝不 dispatch。无 ID 的合法通知不得执行有副作用的操作。非法 ID 和重复的在途 ID 直接关闭连接，不返回 JSON-RPC 响应。

S2:923–938、1272–1294 已经决定这些结果。

### 关于单一 dispatch

建议以 `deve-model` 的 `Call` 枚举为完整 catalog，在 `apps/deve::host::dispatch` 使用一次穷尽匹配。

协议本身只消费会话状态、上传和控制消息所需的通用动作。业务命令不再通过多个 `match method.as_str()` 分散派发。

P7 的 CLI parser 产生相同的 typed input，重用相同的字段检查和 canonical encoder。共享 fixtures 同时验证 typed input、canonical bytes、digest 和稳定错误码。

## 1.3 wasm 和后续阶段

**已签署。**

- `deve-model` 继续构建到 `wasm32-unknown-unknown`，不引入文件系统、socket、Tokio、redb 或私钥读取。
- `deve-protocol` 在 Phase 2 可以是 native async crate。保持 transport 参数为 `AsyncRead + AsyncWrite + Unpin`。
- `deve-core` 和 host 在 Phase 2 无需支持 wasm。
- 独立轻客户端构建不能出现 redb，按 P8 单独 Cargo invocation 检查，避免 feature unification 造成错误结论。

P:93、98、595–597，A:89–95。

为 Phase 5 和 6 留出的主要接口如下。

| 后续要求 | P6 现在应做的事 |
|---|---|
| TCP + TLS | transport 接受已经建立的字节流，UnixStream 留在 app |
| 不同身份来源 | dispatch 接收已经验证的身份上下文 |
| Remote frozen delivery proof | 结算入口显式接收 verified creating key |
| 远程 enrollment、只读会话 | capability 和 session 权限独立于 transport |
| Remote revocation | session 有关闭和失效通道，权限仍然逐命令检查 |
| Desktop embedding | host 入口接受配置及停止通知，返回运行结果，内部不调用 `process::exit` |
| Mobile client | client session 只依赖 protocol/model，不持有本地 ledger |
| Remote overlay | receipt、已安装版本、`view.inclusion` 三项状态分开 |

ADR24:61–90、97–107、184–222、277–280 已明确协议复用、签名域、离线写入和 WSS 方向。P6 不应提前实现远程账户、TLS、outbox 或授权签发记录。

## 1.4 依赖及成本

| 依赖 | 建议与成本 |
|---|---|
| `tokio` | 按 Q8 的 `rt, net, io-util, sync, time`，使用 current-thread runtime，避免多线程 runtime 的常驻线程和栈 |
| `tokio-tungstenite`、`tungstenite` | 固定 `=0.30.0`，关闭默认 features，仅启用 `handshake` |
| `serde`、`serde_json` | 按 Q8 进入 model 的生产依赖，启用 `raw_value`，主要成本为解码代码和临时缓冲 |
| `futures-util` | 建议直接声明最小 `sink, std`，上游本身已依赖，用于公开 Stream/Sink 接口 |
| `base64` | 建议复用 lockfile 的 0.22.1，严格 codec，避免维护自制解析器和额外整块字符串 |
| `hmac` | 建议复用 lockfile 的 0.12.1，配合已有 `sha2`。每个 token 计算使用固定大小状态，不引入异步设施 |
| `libc`、`getrandom` | App 已有，复用 Unix 权限和随机接口 |

`Cargo.lock:125,755,851` 已存在后三个新增直接依赖涉及的 package。它们进入服务器和轻客户端的实际链接成本仍需 P6 分别记录。

上游 feature 依据 [tokio-tungstenite 0.30.0 Cargo.toml](https://raw.githubusercontent.com/snapview/tokio-tungstenite/v0.30.0/Cargo.toml) 和 [tungstenite 0.30.0 Cargo.toml](https://raw.githubusercontent.com/snapview/tungstenite-rs/v0.30.0/Cargo.toml)。

另一个已经明确的修订是 `similar`。P:98 和 A:98 仍提到它，S2:1496 及 P5:665–667 已由冻结的 diff v1 取代。P6 不应重新引入它。

**主要替代方案**是让 protocol 同时拥有 JSON DTO 和业务 dispatch，model 只保留 canonical encoder。这样能减少 model 中的 schema 代码，但 CLI、wasm、IPC 会逐渐拥有不同的校验路径，而且违反 Q1 的意图。

**改变判断的条件**是未来浏览器实现证明 `serde_json` 的体积不可接受。届时可以给纯 JSON 部分增加 feature，保留同一个实现及同一套 fixtures。

---

# 2. Threads and queues：线程与队列

## 2.1 推荐运行模型

**建议，置信度 85%。**

```text
                         Tokio current-thread
               ┌───────────────────────────────────┐
Unix listener ─► accept / peer UID / handshake      │
               │                                   │
               │ connection A  ─┐                  │
               │ connection B  ─┼─► bounded jobs ──┼──┐
               │ connection C  ─┘                  │  │
               │                                   │  ▼
               │ response / credit / cancellation  │ writer OS thread
               │                 ▲                 │ ├── scheduler
               │                 └─────────────────┼─┤── Engine + Store
               │                                   │ ├── read pages
               │ delivery high-water ◄──────────────┼─┘── post-commit
               └───────────────────────────────────┘
```

每个 host 初始只有两个长期必需线程。

1. **I/O 线程**处理 socket、握手、会话、控制消息、定时器、准入和响应发送。
2. **Writer 线程**独占 `Engine` 和 `Store`，处理所有 ledger 操作。

不使用每连接一个 OS 线程，不在 Tokio 上直接执行阻塞 redb 操作，不给每个请求创建 `spawn_blocking` 工作。

如果严格 JSON 解码、1 MiB 级签名验证、16 MiB canonical 解析或响应编码影响其他连接，增加一个固定 codec worker。这个 worker 拥有待解析的数据，不持有 Store，不得形成无界任务队列。我倾向于将大消息的 codec worker 作为 P6 可实现的第三线程，普通消息保留快速路径。

### 为什么读取也先放 writer

源码 E/read.rs:383–545 的多种读取需要 Engine 的可变视图缓存。

独立 Reader 已存在。L/reader.rs:128–165 使用 `Weak` 数据库和 in-flight admission，关闭时等待已进入的 reader，见 60–76 行。

但独立 Reader 只能解决数据库生命周期。它无法单独解决以下观察窗口：

```text
redb commit 已 durable
    ↓
Engine 尚未完成视图更新
    ↓
视图更新失败，StoreStopped
```

如果另一线程在窗口中读取 committed 状态并向客户端发布事件，旧 host 已经违反 P5 的失败语义。

P5:255–259 明确要求视图更新全部完成后才能发布该 commit 的事件。

第一版全部进 Engine 的请求串行化，可以消掉这一类竞态，减少额外缓存和读写协调。

### 代价

- 冷加载和历史页可能阻塞后续写入。
- 大事务正在运行时，即使轻量的 `request.status` 也要等待。
- 每个读取 job 必须有合理的工作上界，不能把整个 checkout 放进一个 job。

所以分页工作单元必须从一开始就设计好。

## 2.2 队列及准入

以下为建议的初始值，最终随 P6 验收确定。

| 资源 | 初始上限 |
|---|---:|
| 活跃连接 | 14，另受全局内存 admission 限制 |
| 每连接在途 RPC | 8 |
| 每连接已进入 writer 的普通 job | 2 |
| 每连接大型写入 | 1 |
| 全局普通 job 数 | 32 |
| 全局大型 writer 候选 | 4，受上传和字节预算限制 |
| 每连接已编码待发的大数据消息 | 1 |
| 每连接控制消息 | 16，另有小字节上限 |
| 同一订阅的同时生成页 | 1 |

所有队列同时限制条目数和字节数。

一个装着 `Arc<[u8]>` 的 Rust job 即使只有几十字节，也必须按其仍然持有的 backing allocation 计费。

建议提供资源 permit，随所有权移动。

```rust
struct WriterJob {
    connection: ConnectionId,
    call: CallId,
    payload: OwnedRequest,
    reservation: Reservation,
    reply: ReplyPort,
}
```

`Reservation` 使用 RAII。解析、入队、执行、响应各阶段转移或增补 permit。断开连接、拒绝、异常返回都释放资源。

这里尤其适合 Rust 的所有权模型。某一份 16 MiB 上传缓冲从 assembler 移交给 writer 时，它的内存责任也随之移交。避免在 `finish` 时再复制一份 canonical bytes。

## 2.3 16 MiB 请求与小命令之间的公平性

S1:314–328、P5:243、S2:1006 已签署一个请求只在一个事务内执行。不能把一个 16 MiB command 的结算分成多次 commit。

公平性只能在**进入事务前和事务之间**保证。

我的建议是：

- 每连接维护 FIFO。
- 只调度各连接当前可执行的队首。
- 区分普通命令、bulk 写入、page/replay 三类。
- 各类内部按连接轮转。
- 一轮最多优先处理四个普通 job，然后至少给已经等待的 bulk 或 read 一个机会。
- 在读和 bulk 之间交替选取。
- 对等待超过一个轮次上限的任务进行提升，防止持续到达的小请求让 bulk 永远无法运行。
- 第一版将 canonical 大于 256 KiB、需要大规模重建、`whole` 和跨 DAG 控制等纳入高成本队列。大小分类只是估计，不能保证短命令一定便宜。

重要的是同时测两个场景：

1. 客户端传输 16 MiB 时，其他客户端的小命令是否受影响。
2. Writer 已经进入 16 MiB 请求的事务时，小命令等待多久。

后者是 `ipc_writer_latency` 单独存在的原因。M:4206–4219。

不能承诺只靠调度就在单笔大事务期间满足 16 ms 的延迟。

## 2.4 取消与断开

建议明确区分四个边界。

| 请求阶段 | 连接断开时 |
|---|---|
| 未完成 multipart | 立即丢弃，释放全部资源 |
| 尚未交付 writer 的读取或计算 | 取消 |
| 已交付 writer 的读取 | 尚未开始可以取消，已开始则完成当前有界页后丢弃结果 |
| 已接受的写入或 `write.finish` | 继续完成原子结算，丢弃无人接收的响应 |

建议将成功移交到 writer admission queue 定义为写入的不可撤回点。`write.abort` 在此前可以取消 upload，之后按 S2:979 处理。

连接关闭不能向正在执行的事务注入异步取消。用户重连后以原请求身份查询。

## 2.5 正常关闭

正常关闭使用如下顺序。

1. Supervisor 将状态改成 `Draining`。
2. 关闭 listener，停止接纳新的工作和上传。
3. 停止产生新的读页和事件，取消未开始的读任务。
4. 完成已接纳的写入，受限地排空结果。
5. 释放读事务、订阅缓存和连接。
6. 在仍持有 redb 锁时，核对 endpoint 身份并清理自己发布的 socket。
7. `Engine::close()`，等待 reader drain，再关闭 redb。
8. 等待线程结束，返回退出状态。

发生致命存储错误时不执行第 4 步的待写队列，详见第 9 节。

**主要替代方案**是 writer 加一个固定 Reader 线程，独立处理历史、receipt、冷加载和 replay，I/O 线程保持轻量。它可以降低读写相互阻塞，但需要定义读取可见性边界、共享停止状态和额外工作集。

**改变判断的条件**是成品验收能够把较大部分小命令尾延迟归因于可并行的读页，并证明额外 Reader 的内存和失败语义可控。届时优先拆出无缓存的 receipt、history 和固定版本读取。

---

# 3. Live events：实时事件

## 3.1 当前实现的问题

**源码已核实，置信度 99%。**

E/events.rs:88–166 的关键结构为：

- `CommitEvent` 复制 `commit.admissions`。
- 每个订阅使用 `std::sync::mpsc::channel()`。
- 每次 publish 创建一个 `Arc<CommitEvent>`。
- 为每个 listener 发送一份 Arc。
- listener 的清理由后续操作触发。

这意味着一个永远不读取的订阅者，可以保留整个进程启动以来的事件。

即便每个 commit 的 payload 在多个订阅者之间共享，只要有一个消费者停住，它之前未读取的所有 Arc 就不会释放。

另一个独立问题在 E/cache.rs:335–391、421–476。

- 缺失的 watched view 会被重建。
- Text update 构造完整 edits。
- Tree diff 在 444、449 行分别读取旧、新的整个节点集合。
- 一次更新还会为 watched scope 和发生变化的 scope 构造事件。

P5:578–591、599–605 已记录这些成本和 D67 的有限修复。

**只把 channel 改成 `sync_channel(1)` 无法解决全部问题。** 单个事件本身可能很大，阻塞发送还会把订阅者直接变成 writer 的阻塞条件。

## 3.2 推荐的事件模型

**建议，置信度 97%。**

利用 S1 已经持久化的 delivery cache，构建按 cursor 拉取的实时流。

```text
                       successful commit
                              │
                  Engine 完成全部视图更新
                              │
                  publish latest position
                              │
                  bounded watch / notification
                     ┌────────┴────────┐
                     ▼                 ▼
              subscriber A       subscriber B
              applied = 15       applied = 8
              credit > 0         credit = 0
                     │                 │
               read n = 16        无 replay job
                     │            无事件积压
               encode one part
                     │
             release read handle
                     │
                  send / ack
```

高水位通知可以被合并。即使连续十次提交只产生一次唤醒，订阅者仍能通过它自己的 cursor 和 delivery rows 获取所有尚未消费的提交。

不能通过高水位通知直接跳过中间提交。

## 3.3 Engine 必须改变的 API

建议分为四个变更。

### A. 提供成功发布后的 commit position

当前 E/engine.rs:121–135 中，`settle_entry_with_commit` 返回的 commit 在 `after_commit()` 后丢失。host 只得到 `Settlement`。

建议统一生产入口的返回形态。

```rust
pub struct EngineOutcome<T> {
    pub answer: T,
    pub published: Option<DeliveryPosition>,
}
```

适用于：

- `command`
- `settle_entry`
- `deliver_product_slice`
- open 阶段的 limits raise

`published` 只有在 commit 和所有必须的视图更新均成功之后返回。它不拥有 admissions 或文档变化的完整列表。

普通启动也要读取已经持久化的当前 position。这样即使上一个 host 在提交后、通知前被杀死，新 host 也能恢复。

### B. 在 ledger 增加有界 delivery 读取

当前 L/commits.rs:94–135 提供：

- `Reader::live_tip(groups)`
- `Reader::live_cut(position, groups)`

它们能恢复给定位置的原始 head groups。

但 `visit_before_heads` 在 L/commits.rs:241–252 直接跳过了 ordered OpId 列表。对 P6 来说，现有公开接口无法提取某次历史提交需要重放的 first admissions。

建议由 ledger 新增类似能力：

```rust
fn delivery_after(
    &self,
    position: DeliveryPosition,
    groups: &[HeadGroup],
) -> Result<DeliveryStep>;
```

`DeliveryStep` 包含：

- 输入 position 的有效性。
- 下一次 commit 的 position。
- 本次 commit 的有序 first admissions。
- 重建前后视图所需的 head 信息。
- 同一读取点的 high-water。

验证、读取、缺行处理、fingerprint 比较都留在 ledger。host 和 protocol 不解释 redb 内部表格式。

已有 delivery 单行默认 1 MiB，预算见 L/mod.rs:280–299。可以对单行解码明确实施内存上界。

### C. Engine 提供可恢复的分页事件生成

例如：

```rust
fn open_stream_cut(
    &mut self,
    branch: BranchId,
    scope: &Scope,
) -> Result<StreamCut>;

fn replay_page(
    &mut self,
    from: DeliveryPosition,
    branch: BranchId,
    scope: &Scope,
    position: &EventPosition,
    budget: PageBudget,
) -> Result<ReplayPage>;
```

这组 API 的语义要求：

- 输入是一个已验证的 committed boundary。
- 按 `n+1` 读取 delivery。
- 按正确 branch、scope 和 `MAIN` 可见性恢复前一版本。
- 通过现有 trusted replay 和 `ChangeSink` 重放有序的 first admissions。
- 能停在 edit、scalar run、tree change 的内部。
- 只返回受预算控制的 owned page。
- 不把 redb borrow、读事务、view guard 或热 replica 交给连接任务。

现有 L/view_replica.rs:169–245 已有 `update_text` 和 `update_tree` 所需的大部分原语，且检查 commit position 是否仍可用。

需要补足的是历史 commit 的读取、可重入分页，以及完整 delta 的内存控制。

### D. 修改现有 in-process subscription

P6 应移除以完整事件为单位的无界队列。

推荐将 Engine 的长期订阅接口改成 position-based subscription，配合上述 pull API。

如果 P5 的现有调用方仍依赖 `Subscription::try_recv`，可以在迁移期间保留一个有界的兼容实现：

- 最多一个有限大小的通知。
- `try_send`，writer 永不等待。
- 追不上时保留最新的 position 和需补读状态。
- 原先完整事件超过预算时，通过 delivery 回放或明确 reset。

这个兼容层不能再为每个订阅维持一份历史事件队列。

## 3.4 N 个订阅者的成本

采用上述模型后，长期工作集为：

\[
O(\text{resident caches}+\text{active encoding work}
+\sum_{i=1}^N(\text{scope}_i+\text{bounded counters}_i)).
\]

它不会随暂停时间或暂停期间提交数量增加。

注意 `scope` 本身也必须有预算。S2:1143 允许显式文档集合和 repository cut。如果连接一次提供大量文档 ID，仅限制订阅个数仍会留下放大路径。

建议每连接最多 16 个订阅，同时限制所有 scope 的实际总字节数。超过时拒绝新订阅，原订阅不受影响。

成本是多个客户端在同一个位置时可能重复做 replay。可增加一个**全局共享、按字节淘汰的短期 delta cache**，只缓存已经成功构造的小事件。首版可以不做，正确性始终依靠 delivery cache。

## 3.5 Snapshot handover 与 credit

S1:431–435、S2:1063–1102 已经决定基本语义。

`stream.open` 在同一个 redb read cut 得到：

\[
(F_0,n_0,fp_{n_0}).
\]

所有 snapshot page 固定在 \(F_0\)，第一条 live 变化严格晚于 \(n_0\)。

暂停或断开不保留读事务。若 snapshot 完成时 delivery 已无法覆盖 \(n_0\)，应明确 reset 并要求新 snapshot，不能悄悄从新的 tip 开始。

建议每个订阅保存：

```text
scope
snapshot_id / commit position
next part position
last sent sequence
last consumed sequence
last applied cursor
bounded outstanding (sequence, encoded_bytes, boundary)
window and in_flight counters
```

`W` 初始 2 MiB，建议首版允许协商到 4 MiB，同时为整条连接设置总 credit 上限。

另外限制 outstanding 消息的条数，例如 64。即使客户端在 2 MiB 窗口内发送大量极小消息，记录字节数的队列也有上界。

- `consumed_message` 释放已验证并 staged 的消息所占额度。
- `applied_cursor` 只有在整份 snapshot 或整次 commit 原子安装后才能前进。
- 重复 ack 幂等。
- 超前 ack 返回 `InvalidAck`。
- 非完整边界、未发送过的 cursor、错误订阅的 ack 也应拒绝。
- 无可见变化的 admission 仍产生版本前进的 commit boundary。
- 错误、关闭、取消和 reset 使用独立的小控制通道，但仍受发送截止时间控制。

### 一个必须认真实现的边界

M:4586–4599 要求 1,048,000 个 U+0000 在 2 MiB 窗口下通过三部分发送。

正文转义后需要：

\[
1{,}048{,}000\times 6=6{,}288{,}000
\]

字节。三条最大消息合计：

\[
3\times2{,}097{,}152=6{,}291{,}456.
\]

只剩 **3,456 字节**容纳三条消息的所有 JSON 引号、metadata、ID 和 envelope。

因此每一个 part 的重复 metadata 必须非常紧凑。不能给每部分重复附带完整 Frontier 或整个 commit 描述。

切分器应通过实际 JSON encoded length 得到可放入的最大 scalar 前缀，保持 `(inserting OpId, offset, len)` 的连续 run。`commit.end` 的独立控制信息也需在 spec 中明确如何计入 credit。

`axb → x` 的两次删除、undo 恢复原始字符 ID 和 author，都必须通过客户端安装后的独立视图比较验证。

**主要替代方案**是 writer 主动将完整事件广播到固定容量队列。正常负载下 CPU 成本更低，慢客户端的内存和 reset 边界更难定义，且重启仍需另一套回放机制。

**改变判断的条件**是实测证明大量订阅者重复重放占据主要成本。届时增加按字节预算的共享 event cache，保留当前的 pull 和 resume 合同。

---

# 4. Memory：768 MB 的完整预算

## 4.1 上游 WebSocket 源码核对

**已验证，置信度 99%。**

Q7 不能只靠配置两个 2 MiB 上限满足准入要求。

### `tungstenite` 0.30.0

在 [`protocol/frame/mod.rs` 第 124–146、168–240 行](https://docs.rs/tungstenite/0.30.0/src/tungstenite/protocol/frame/mod.rs.html#124-240) 中，流程为：

1. `FrameCodec::new` 创建具有初始容量的 `BytesMut`。
2. 调用 `FrameHeader::parse`。
3. 将已消费的 header 从输入缓冲移走。
4. 以 `u64` 比较 `max_frame_size`。
5. 在读取完整帧体之前执行：

```rust
self.in_buffer.reserve(len);
```

6. 数据足够后，使用 `split_to(len)` 取出 payload。

这里有三个重要细节。

- 声明超过单帧上限的长度，在 `reserve(len)` 前就被拒绝。
- 合法的 2 MiB 帧只需要先发送很短的 header，就可能让库为完整 payload 分配容量。
- `reserve(len)` 的含义是增加可用容量。它的实际容量可能高于声明的 payload 长度，且 `BytesMut` 的分割可能继续共享原 backing allocation。

`read_in` 每次实际从 socket 读取的长度由 `in_buf_max_read` 限制。把 read buffer 设成 4 KiB 不能把一条合法大帧的峰值压到 4 KiB。

### Fragmented message

在 [`protocol/mod.rs` 第 580–665 行](https://raw.githubusercontent.com/snapview/tungstenite-rs/v0.30.0/src/protocol/mod.rs) 中，完整 frame 读取完成后才根据 opcode 和 FIN 位决定如何处理。

- 单帧消息在这里检查 message 长度。
- 初始非 FIN 帧创建 `IncompleteMessage`。
- continuation frame 交给 `IncompleteMessage::extend`。

[`protocol/message.rs` 第 110–135 行](https://docs.rs/tungstenite/0.30.0/src/tungstenite/protocol/message.rs.html#110-135) 在向累计消息追加之前检查 aggregate message 大小。

所以可能出现这个瞬间：

```text
已经累计接近 2 MiB 的分片
+
新读取的一整帧，最多 2 MiB
+
codec 的 capacity、扩容和 temporary allocation
```

随后才会判断累计消息已经超限。

同时，控制帧可以插入分片之间。Ping 的 payload 还可能被自动 Pong 路径短暂持有。

### `tokio-tungstenite` 0.30.0

[`lib.rs` 第 297–335 行](https://docs.rs/tokio-tungstenite/0.30.0/src/tokio_tungstenite/lib.rs.html#297-335) 的 `poll_next` 内部调用 `s.read()`，底层通过 [`compat.rs` 第 139–159 行](https://raw.githubusercontent.com/snapview/tokio-tungstenite/v0.30.0/src/compat.rs) 把 `AsyncRead` 适配给同步读取。

应用能够观察到的阶段是：

```text
调用 poll_next
    → 库内部解析 header
    → 库内部 reserve
    → 可能再次请求底层 AsyncRead
    → 得到 Message / Error / Pending
```

**应用没有可用的公开回调，在 header 解析结束和 reserve 之间获取 permit。**

在 `AsyncRead` 外面包一层流量限制器也不足以实现这个目的，因为它再次收到读取请求时，reserve 可能已经发生。

同样，`timeout(next())` 后释放 permit 是错误的。Future 被取消时，WebSocketStream 对象内部仍可能持有未完成的 frame 或 fragmented message。

### 出站缓冲

[`protocol/frame/mod.rs` 第 250–266 行](https://docs.rs/tungstenite/0.30.0/src/tungstenite/protocol/frame/mod.rs.html#250-266) 在加入 frame 前检查逻辑缓冲长度，然后对 output buffer 调用 `reserve` 和格式化。

因此 `max_write_buffer_size = 2 MiB + 64 KiB` 限制的是待写数据的逻辑长度。它不是 allocator capacity 或整个出站路径的物理内存上限。

### 关于超限错误的发送

`tokio-tungstenite` 遇到读取错误会将读取端标记为 ended。P6 不能在错误后假设能够继续正常解析下一条消息。

建议在仍可写时，尽力发送 `MessageTooLarge`、`id=null`，随后发送 close code 1009，再关闭连接。需要真实 socket 测试验证这一组合在 0.30.0 的行为，并给发送设置短期限。

RFC 6455 对应 [§7.4.1 状态码](https://www.rfc-editor.org/rfc/rfc6455.html#section-7.4.1)。

## 4.2 推荐准入策略

**建议，置信度 97%。**

采用连接生命周期的最坏情况 reservation。

```text
accept
  → peer UID
  → reserve connection budget
  → bounded HTTP upgrade
  → create WS codec
  → hello
  → poll frames
  → drop WS codec and all retained buffers
  → release connection budget
```

必须在任何 WebSocket frame 可能被读取前完成 reservation。为了简化证明，我建议放到 upgrade 之前。

HTTP 握手另有时间和字节上限。上游 [handshake/machine.rs 第 138–170 行](https://raw.githubusercontent.com/snapview/tungstenite-rs/v0.30.0/src/handshake/machine.rs) 已包含 65,536 字节及 512 packet 的防御性限制。P6 仍应给握手设置独立的短 deadline。

建议初值：

- handshake + hello 各 5 秒。
- 一条已经开始的应用消息在 30 秒内完成。
- 卡住的写出在 15 秒内取得进展，并有整体完成期限。
- multipart 严格按签署的 60 秒，从 `begin` 单调计时。
- 对空闲连接使用独立 idle/liveness 管理。

应特别处理不停发送空 continuation 或 Ping 的连接。它们不能通过反复制造小进展无限推迟一条未完成数据消息的 deadline。

公开 WS API 对半条消息的可见性有限。详细 spec 需要明确 deadline 是从第一次允许读取、第一次接收数据，还是上一个完整应用消息起算。最简单可验证的实现是对一次完整的数据消息等待设置绝对期限，空闲策略另设，并让必要的 client liveness 消息显式完成该等待。

## 4.3 建议的内存账本

D40 的实际目标是 **768,000,000 bytes，约 732.42 MiB**。

下面给出第一版设计预算。它包含应用主动管理的资源和估算的不可直接精确管理部分。

| 项目 | 初始预算 MiB | 说明 |
|---|---:|---|
| redb cache | 64 | 当前生产值，L/lifecycle.rs:24、326 |
| Ledger hot judging replicas | 16 | 可淘汰 LRU，当前默认 0 |
| Engine views、rope 和 run cache | 16 | 与 ledger hot 分开计算 |
| 常驻树、held 状态、事务、冷加载、临时视图 | 120 | **初始规划空间，尚无硬上界** |
| WebSocket 连接 | 280 | 最多 14 × 20 MiB 的保守 reservation |
| Multipart assemblies | 64 | S2 固定 |
| 普通在途请求、队列及额外 payload | 20 | 已计入 assembly 的所有权转移不重复收费 |
| Codec、单页生成和临时序列化 | 16 | 限制同时进行的大工作 |
| `frontier_ref` 集合及索引 | 40 | packed set，按容量和索引收费 |
| Waiting missing cache | 20 | packed IDs，含索引和 token |
| Runtime、线程、日志、其他基础开销 | 24 | 初始预留 |
| **合计** | **680** | 约 713 MB |
| **距 D40 硬上限余量** | **52.42** | 还要应对 allocator、文件缓存及内核费用 |

**680 MiB 是各池规划上限的和。它不能直接作为可同时使用的生产目标。**

第一版还应增加一个总准入阈值，建议先以 **528 MiB** 为常规工作区目标。各池有自己的上限，但申请时还要通过总额度检查。未使用的空间可以供临时工作使用。

`14` 是并发规划上限，考虑 B6 的 4 人、8 agent 和额外客户端。它不是必须始终接纳 14 条连接的承诺。

### 连接的 20 MiB 怎么来

| 组成 | 规划空间 |
|---|---:|
| Inbound frame buffer、read ahead 和容量余量 | 4 MiB |
| 分片累积和扩容 | 4 MiB |
| 正在交给应用的消息及短暂保留 | 2 MiB |
| WS write buffer、容量余量 | 4 MiB |
| 正在发送的序列化对象 | 2 MiB |
| 自动控制帧、call 状态、过渡与 allocator 余量 | 4 MiB |
| 合计 | 20 MiB |

这是由源码行为推导的保守设计数，**没有证明它是 0.30.0 各种输入序列下的严格物理上界**。

需要针对实际锁定的 `bytes` 版本、缓冲增长路径、连续大小交替、碎片、Pong、背压和同时断开进行 allocator 级验证。仅验证 RSS 在某次运行低于 768 MB，不能单独证明 admission 正确。

## 4.4 Multipart

S2:970–996 已经规定：

- 单次 canonical request 最大 16 MiB。
- 每部分解码后最大 256 KiB。
- 至多 64 部分。
- 最后一部分以外均满。
- 每连接一个 assembly，write 与 frontier 注册共享。
- 总 assembly 不超过 64 MiB。
- 从 begin 起 60 秒，不因重发续期。

建议 `begin` 先验证描述，再一次性取得全部声明字节的 permit，随后申请精确容量。

每个 upload 仅保留：

```text
upload_id
kind
identity
digest
declared_total
next_index
deadline
owned canonical byte buffer
```

已收 part 的位置由 index 和固定 part 长度推导，重复 part 直接比较缓冲中对应的原始字节。无需为每部分再保留一份副本。

`finish` 时严格解码并流式重编码到比较器和 digest sink，避免另建一份 16 MiB canonical buffer。

无效 base64、index gap、identity 改变、内容不同的重复上传按 S2 销毁 assembly。重复相同内容返回进度。

64 MiB 用尽时返回 `AssemblyLimit`。

## 4.5 源码中已经存在的内存放大

这一部分比 WebSocket 本身更值得提前写入 spec。

### A. Signed entry 中大量空 blob

**源码与编码推导，置信度 99%。**

S2:127–139 的 signed entry 具有 39 字节固定开销。每个 blob 即使长度为零，也有 4 字节长度前缀。

因此 16 MiB 请求最多可以包含：

\[
\left\lfloor\frac{16{,}777{,}216-39}{4}\right\rfloor
=4{,}194{,}294
\]

个空 blob。

空 blob 不能通过 B5 frame 检查，但在外层 `list<blob>` 中是可编码的。`crates/deve-model/src/request.rs:164` 也有包含空 blob 的测试输入。

L/settlement.rs:388–409 当前为每一项保存：

```rust
Vec<(Option<OpId>, Response)>
```

并调用：

```rust
Vec::with_capacity(frames.len())
```

`&[u8]` 在 64 位机器上每个引用占 16 字节。光是四百多万个 borrowed slice 接口就约 64 MiB，再加 occurrence、外层 payload、serde 临时对象、其他视图和连接，放大非常明显。

**推荐的修复**：

- 在 model 提供可重遍历的 `SignedFrames<'a>`，按长度前缀逐个借用。
- ledger 入口允许从这种有界 iterator 或对应接口读取。
- 对不能通过 stage 1 的 frame，仅保存判定所需的紧凑信息。
- 保留所有必须参与 trial、D51 和 rejection 判定的有效 occurrence。
- 使用 differential test 验证与原先的 first rejection、hold、pending、claim、`rejected_seen` 完全一致。

不能把空 frame 统一改为 assembly error。S2:996 已决定损坏的内部 frame 属于可记录的 B5 rejection。

### B. 大命令和 CommitInfo

L/commits.rs:316–344 表明 delivery row 的 head 信息超预算时会停止保留完整 heads，但 `Admissions::Info(Vec<Admission>)` 仍然继续增加。

P5:232–237 的合法压力输入包括约 \(10^6\) 个 op 的单笔命令。

即使每个 `Admission` 仅含 ID、target 和 branch，它也可能占据几十到上百 MiB。E/events.rs:89–95 还会克隆 admission 列表。

建议 P6 消除 host 路径上的 admission 副本，并对已知会产生 abbreviated delivery 的提交提供紧凑的 cache invalidation 路径。

如果需要保留完整 commit info 来更新受影响的常驻视图，也应在 writer 内消费后立即释放。不能交给连接队列。

### C. 常驻树和 tree diff

S1:427 和 A:90 明确常驻树。P5:254 明确 `MAIN` tree 的成本不计入普通 view LRU。

此外，P5:589、605 与 E/cache.rs:444–449 均确认每次 tree diff 仍有两次全量节点集合构造。

因此表中的 120 MiB 不能被视为一个已经证明的上界。大树、历史和 undo 可能使这一项单独突破预算。

推荐：

- 没有相应 live interest 时不产生完整 delta。
- replay 和 tree diff 尽量使用 borrowed traversal、按 NodeId 合并和分页输出。
- 缓存只保存可被预算管理的结果。
- 无法在预算内完成的巨大历史状态，需要明确的资源错误或支持范围。

这部分需要与 P5-7 的 `charge`、百万节点和 commit 场景联合确定。

### D. 16 MiB command 的解码展开

`crates/deve-model/src/request/command.rs:576–596` 将集合 materialize 到 Frontier，将 splices collect 到内存。

最小的 splice 编码只需要 12 字节，不含 text。合法输入可能含超过一百万个 splice。

同理，524,287 个 OpId 的 packed bytes 接近 16 MiB，转换到 `BTreeSet` 还会增加节点和 allocator 开销。

**canonical bytes 的声明长度无法代表解码后的工作集。**

应对 decoded representation 单独做预估、checked allocation 和 admission。必要时采用借用型的集合、splices iterator 和多遍遍历。

## 4.6 Snapshot、frontier 和 missing

### Snapshot

建议客户端首版采用：

- 64 MiB 总 decoded snapshot 预算。
- 16 MiB 单次 live commit staging 预算。
- 最多一个正在装配的 snapshot。
- 同一连接的 staging 总量再设联合上限。

这些是待验证的产品数字。

预算包含 UTF-8 文本、展开后的字符 ID、author、run、树节点、heads、索引和所有 temporary arrays。上一份仍然显示的版本也占内存。

服务端按页产生 snapshot，不为每个客户端保留完整副本。

过大 snapshot 返回 `SnapshotTooLarge`，保留旧版本，并允许固定版本的分页读取或 checkout。

### `frontier_ref`

建议使用按原始字节排序的紧凑连续存储，例如 `Arc<[OpId]>`，不为每个引用存一个 `BTreeSet`。

- 40 MiB 全局缓存初值。
- 1024 个引用的数量上限。
- 5 分钟 inactivity expiry。
- 相同集合可按 fingerprint 查找后验证并共享。
- 容量不足时先淘汰过期和 LRU 引用。
- 活跃 read 临时 pin 的对象仍然计费。
- 注册和 read response 都需在宣布成功前保证所返回的引用确实可以解析。

524,287 个头的 packed set 约为 16 MiB。40 MiB 至少为测试中相邻的大集合及索引留出空间，但并不代表任意宽集合都可以长期驻留。

### `request.missing`

- 20 MiB 全局。
- 建议 256 个 judgment 上限。
- 60 秒固定 TTL。
- 存储 sorted unique 的 packed OpId。
- 每次重新判断创建全新 token。
- 缓存 key 绑定 `(repo, creating_key, request_id, digest, judgment)`。
- `request.status` 遇到 claim 只回答 `waiting`，不伪造 missing list。

S2:233–238。

一份 signed entry 的直接依赖 ID 来自其输入 frame，原始 ID 总量受到 16 MiB 请求限制。但 trial 中为维护顺序和去重而构造的 `BTreeSet` 仍会放大。该 transient 工作集也要计入 writer budget。

## 4.7 各资源耗尽时的行为

| 资源 | 推荐行为 |
|---|---|
| 连接 permit | 升级前拒绝或关闭，CLI 退避，不能因此另起 host |
| read deadline | 关闭该连接，释放 codec 和所有未完成资源 |
| 单条消息 | `MessageTooLarge`，关闭 |
| assembly | `AssemblyLimit`，不创建 claim |
| writer 普通输入队列 | 有界等待，超过期限返回未记录的资源错误 |
| 大型 writer 工作集 | 暂缓 admission 或拒绝，绝不把资源压力写成业务 rejection |
| view LRU | 淘汰，可冷加载 |
| delivery cache | 按 S1 淘汰，旧 cursor 得到 `CursorInvalid:Evicted` |
| outbound buffer | 停止生成，等待写出，超时关闭该连接 |
| snapshot | `SnapshotTooLarge`，继续保留旧客户端状态 |
| live staging | 明确 reset，重新 snapshot |
| `frontier_ref` | 淘汰后 `FrontierRefExpired` |
| missing cache | 淘汰后 `PageCursorInvalid:WaitingExpired` |
| 无法容纳强制常驻状态 | 启动失败或受控停止，需要专门的稳定资源错误 |

这里的通用资源错误尚未签署。建议补充 `ResourceExhausted` 及有限的 reason，见最后的 owner 决策。

## 4.8 Owner 与 host 同机运行

Q5 明确需要在同一台 768 MB 机器上考虑 root unlock。

P:95 的旧数据给出 `logN=17` 约 136 MB，`logN=18` 约 270 MB。D:179–183 指定同一 OS 用户的解锁互斥。

即使只在同一时刻解锁一次，host 使用 680 MiB 时仍然很可能无法容纳额外一次默认 unlock。

因此：

- 默认运行目标应低于所有池的理论上限。
- 必须对 host 与一次 `logN=17` 解锁执行联合验收。
- 对显式 `logN=18` 需要额外降载或单独的恢复条件。
- 多个 repository host 同机时，预算进一步叠加。Q10 没有授予每个 host 各自独占 768 MB 的能力。

我不建议 P6 现在加入跨仓库预算守护进程。先明确 768 MB 的工作负载范围，并对单 host 加 owner CLI 的组合落实证据。

**主要替代方案**是自写 frame reader，逐帧头准入并重用缓冲。这能得到更强的精确内存控制，但会承担 WebSocket 状态机、mask、fragmentation、UTF-8、控制帧和协议兼容工作，重开 Q7 的成本很高。

**改变判断的条件**是完成上述有界实现后，0.30.0 的实际 allocator 行为仍无法满足冻结的混合负载预算。届时按 Q7 考虑编码或底层 framing 的调整，先保存反例。

---

# 5. Endpoint：数据库实例到 Unix socket

## 5.1 实例身份

S2:39–54 已签署：

\[
I=(\mathrm{RepoId},\mathrm{realpath}(\mathrm{store\ directory})_{\rm raw}).
\]

必须使用原始 Unix 路径字节。

建议 socket 的名称使用：

\[
d=\mathrm{SHA256}(
\texttt{"deve-notebook.endpoint.v1\textbackslash0"}
\parallel RepoId
\parallel |P|_{\rm u32be}
\parallel P).
\]

文件名为：

```text
<64 lowercase hex>.s
```

启动锁为同一 digest 的 `.l`。

完整 digest 避免人为选取过短 hash 的碰撞风险，文件名固定 66 字节，不随 repository 原路径增长。

该算法只用作本机 rendezvous，不进入 Op、请求 digest 或持久化 ledger。

## 5.2 Runtime directory

**建议，置信度 90%。**

| 平台 | 推荐位置 |
|---|---|
| Linux | 安全、绝对且可验证的 `$XDG_RUNTIME_DIR/deve`，标准目录通常为 `/run/user/<uid>/deve` |
| Linux 无可用 XDG runtime | `/tmp/deve-<uid>`，仅在受检查的本地 sticky 父目录下创建 |
| macOS | `/private/tmp/deve-<uid>`，使用真实系统路径，避免 `/tmp` 这个系统 symlink 带来的额外解析 |

Linux 的 XDG runtime 必须属于该用户、模式 0700，并满足本地文件系统要求。依据 [XDG Base Directory Specification](https://specifications.freedesktop.org/basedir/latest/)。

必须规定所有 CLI 和 host 使用同一个选择算法。

如果 XDG 变量指向不安全目录，应拒绝并报告。若目录安全但过长，可以按明确规定使用短目录 fallback。不能遍历任意临时目录猜测某个 repository 的 socket。

**环境不同可能产生两个 rendezvous 路径。** 即使发生这种情况，redb 仍阻止二次服务，CLI 报告 `StoreLocked` 和候选目录诊断，不可删除别处 endpoint。

对于同一用户在 SSH、GUI、shell 下存在多种环境的机器，详细 spec 可以进一步优先固定 `/run/user/<uid>` 或提供显式统一 runtime root。

## 5.3 长度检查

macOS 的 `sockaddr_un.sun_path` 是 104 字节，Linux 是 108 字节。

- [Apple XNU `sys/un.h`](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/sys/un.h)
- [Linux unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html)

建议所有平台统一限制完整路径为最多 103 个原始字节，为尾零留出空间。

使用上述 66 字节文件名时，runtime directory 最多可占：

\[
103-1-66=36
\]

字节。

判断必须基于 `OsStrExt::as_bytes()`，不能使用字符计数。

测试需要含 UTF-8 多字节路径和非 UTF-8 路径。103 字节成功，104 字节在调用 bind 前稳定失败。

## 5.4 安全检查

建议复用 App/key_file.rs:96–180 的目录描述符和权限处理经验，单独实现 runtime directory policy。

1. 使用实际 `euid`。
2. 按目录组件检查 ownership、type、mode 和适用的 ACL。
3. 私有目录固定为 0700。
4. 不能跟随 runtime 子目录、锁文件或 socket 名的 symlink。
5. 已存在目录属主不符或权限过宽时拒绝，不尝试顺手修复。
6. 锁文件固定为用户拥有的普通文件，0600。
7. 创建 socket 时使用私有 umask，目标权限 0600。
8. 通过已打开的 dirfd 执行尽可能多的文件核验和 `unlinkat`。
9. `bind` 和 `connect` 仍然涉及 pathname，前后复核目录和 endpoint 身份，不能宣称已经彻底消除了目录替换竞态。

第 9 点与 P4b:432、P5:459 尚未归属的 G24 问题相关。

仓库路径本身允许 symlink 经 `realpath` 合并，这是 S2 的实例定义。runtime endpoint 的 symlink 应拒绝。两种路径的规则要分开写。

## 5.5 Collisions 和 stale socket

建议保留一个只含公共信息的实例说明文件，或将完整实例写入启动锁文件的有界 metadata 区域。

内容包含版本、RepoId 和完整原始路径。以检查过的格式发布。

发现以下情形时拒绝操作：

- 同名文件是普通文件、FIFO 或 symlink。
- endpoint 属主不符。
- 旧 metadata 指向另一个完整实例。
- endpoint 能连接，但 `hello` 报告不同实例。
- 无法确认残留文件与当前实例有关。

只有真实获得匹配数据库的 redb 排他锁之后，进程才有权处理已确认失效的 socket 文件。

一个不存在的 endpoint 与一个 `ECONNREFUSED` 的旧 endpoint 都可以进入启动流程。`EACCES`、超时、协议不兼容、backlog 满、未知 I/O 错误都不能作为删除依据。

## 5.6 双向身份确认

Host 在读升级请求的任何字节前检查 peer UID。

CLI 在发送升级请求前检查服务器 UID。

- Linux 使用 `SO_PEERCRED`。
- macOS 使用 `getpeereid`。

公开依据为 [Linux unix(7) 的 SO_PEERCRED](https://man7.org/linux/man-pages/man7/unix.7.html) 和 [Apple getpeereid(3)](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man3/getpeereid.3.html)。

接着 CLI 核验：

- 返回的 WebSocket subprotocol 确实是 `deve.v1`。
- protocol version 和所需 capabilities。
- `hello.repo` 等于本地受信任 pin。
- `hello.instance` 严格等于期望的 raw realpath。
- `host_key` 与预期本地主机身份兼容。
- challenge 格式为 32 字节。
- 协商的 limit 在本客户端的安全范围内。

使用另一个 device 的合法客户端不能因为其自身 key 不等于 `host_key` 被拒绝。它应按 S2 执行 `session.bind`。

同 UID 的其他进程已经在 Q6 的信任范围内，无需再设计 bearer token 作为本地鉴权。

**主要替代方案**是使用 RepoId 截断 hash 或直接把 socket 放到 store 目录。前者无法区分备份副本，后者容易超过 macOS 路径上限并带来目录权限和清理问题。

**改变判断的条件**是后续 macOS sandbox 或 Linux service manager 要求显式 runtime root。这只改变目录选择，不改变实例身份和校验算法。

---

# 6. Start、spawn 和 exit：完整进程状态机

## 6.1 三层锁

**建议，置信度 93%。**

| 锁 | 作用 | 生命周期 |
|---|---|---|
| Runtime 启动选举锁 | 合并 N 个 CLI 的并发启动 | 从选举到确认 ready 或失败 |
| `.ledger.redb.lock` | S1 的 store 创建和打开发布 | 由 Store 内部获取，持有到 redb 完成打开 |
| redb 实际数据文件排他锁 | 唯一 writer 的最终依据 | 整个 Store 生命周期 |

现有 L/lifecycle.rs:32–92、203–232、297–345 已经实现后两项的主要流程。

启动选举锁不能用来替代 redb 锁。另一个路径、另一个 runtime root、直接手动启动的 host 可能绕过这次选举。

## 6.2 CLI 状态机

```text
ResolveInstance
       │
       ▼
ProbeEndpoint ──成功──► VerifyPeer / Upgrade / Hello ──► Connected
       │
       ├──不兼容、权限错误、实例不符──► Error
       │
       └──不存在或明确拒绝连接
                    │
                    ▼
             TryStartupLock
                │       │
              busy     acquired
                │       │
          WaitAndProbe  Reprobe
                │       │
                │       ├──已有服务──► Connected
                │       │
                │       └──仍无服务──► Spawn
                │                        │
                └──────────────────► WaitReady
                                         │
                                  ConnectAndVerify
```

### 详细流程

1. CLI 根据受信任配置、pin 和 store directory `realpath` 得到实例。
2. 尝试连接现有 endpoint。
3. 已连接就完成 peer、WebSocket 和 `hello` 校验。
4. 只有明确没有服务时才尝试启动选举。
5. 使用 runtime 锁的非阻塞排他获取。
6. 获胜者在锁内重新 probe endpoint，避免上一个启动刚刚成功。
7. 如果仍无 host，启动当前安装版本的 `deve host` 子进程。
8. 其他 CLI 以有界退避等待 endpoint 或选举锁，同时可以接收启动结果。
9. 启动失败时优先报告原始错误，不启动无穷循环。

建议首次使用 10–100 ms 的短退避，随后增加到不超过 500 ms；总启动等待建议 30 秒，可为明确的 repair 场景提供进度和更长上限。

这些是可调整的运行参数。

### 如何避免启动 CLI 自己崩溃造成重复 spawn

我推荐让获胜 CLI 将已经持有的启动锁文件描述符传给子进程。启动过程中使用继承的同一 open-file description 保持锁。

可以通过专用 fd 或明确的 `Stdio` 映射实现，避免引入额外 daemonization crate。父进程在 spawn 成功后关闭自己的副本，不显式 `unlock` 共享的锁。

Rust [`File` locking API](https://doc.rust-lang.org/std/fs/struct.File.html#method.try_lock) 说明了复制及继承文件描述符与锁释放的关系。Unix 具体语义见 [Linux flock(2)](https://man7.org/linux/man-pages/man2/flock.2.html) 和 [Apple flock(2)](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/flock.2.html)。

这个 fd 交接必须在 macOS 和 Linux 上分别有真实进程测试。

## 6.3 Spawn 与 readiness

子进程只接收：

- 已规范化的路径。
- 受信任的 RepoId pin。
- 必需的公开 descriptor，且仅允许 init 创建路径使用。
- 已验证的运行参数。
- 启动选举 fd。
- 一个有界 readiness pipe。

不得传入 root seed、passphrase、解密后的 key、paper card。

auto-spawn 的 host 应脱离 CLI 的终端输入和正常 stdout。建议子进程在启动的很早阶段建立独立 session，关闭无用的继承 fd，设置受限日志输出。

建议 readiness 协议使用独立 pipe 上的短小、版本化、长度受限结构。

```text
Starting
Ready { instance, protocol_version, pid }
Failed { stable_code, bounded_detail }
```

`Starting` 可选，用于长时间 repair 的有限进度报告。

这个 pipe 只服务于启动者，其他客户端仍通过正常 endpoint 和 `hello` 确认。

不能把 pipe 中的 `Ready` 当作服务验证的终点。CLI 最后仍必须完成一次真实连接。

## 6.4 Host 状态机及每一步崩溃

| 状态 | 正常动作 | 此时崩溃后的状态和恢复 |
|---|---|---|
| H0 `Spawned` | 接收配置和继承锁 | 数据库未打开，子进程退出释放选举锁 |
| H1 `Validated` | 校验 runtime、实例、设备公开身份、配置 | 尚无 endpoint，重新选举 |
| H2 `Opening` | 进入 Store create/open，取得 publication lock | publication lock 随进程退出释放 |
| H3 `CreatingTemp` | init 创建临时库并写 meta | 后续 init 在 publication lock 下清理可识别临时文件 |
| H4 `PublishingStore` | link 最终名称、清理临时名、fsync 目录 | 可能已有完整 final store，下次 open 先同步目录并验证 |
| H5 `ProbingLocks` | 对实际数据文件探测锁 | 尚未允许 redb 写数据，重试探测 |
| H6 `OwningStore` | redb 完成排他打开，检查 schema、pin、limits | 重启由 redb repair，其他进程仍需重新获得真实锁 |
| H7 `Recovering` | 加载树、执行必要 raise、初始化 Engine 和 high-water | 已 durable 的 raise 必须出现在下次 delivery 语义中 |
| H8 `CleaningEndpoint` | 在仍持 redb 锁时确认并删除 stale socket | 可能没有 socket 文件，下一次安全重建 |
| H9 `Bound` | bind、listen、权限复核、启动 accept loop | 可能留下 stale socket，下一个 redb owner 清理 |
| H10 `Ready` | 通知启动者、释放选举锁 | 如果 readiness 字节丢失，CLI 重新 probe |
| H11 `Serving` | 处理读写、事件、连接 | S1 的事务恢复和 S2 的重发规则 |
| H12 `Draining` | 停止接纳，完成正常关闭 | 仍可能留下旧 endpoint，下一 owner 处理 |
| H13 `Unpublished` | 在 redb 锁内删除当前 socket | 新 CLI 可启动，短暂锁冲突允许有界重试 |
| H14 `Closed` | close Engine、释放 redb | 无服务，新 CLI 正常选举 |

只有 H9 完成所有基本检查并能接受请求后才能进入 H10。

S1:19–55 已经决定 store 的大部分启动步骤。尤其 ordinary open 必须保持 `StoreMissing`，不能意外创建数据库。

### Startup 错误分类

| 错误 | CLI 行为 |
|---|---|
| `StoreMissing` | 普通启动失败，引导 `init`，涉及既有初始化记录时遵循 `LedgerLost` |
| `StoreLocked` | 在同实例已知启动或退出过渡期短暂重试，否则返回稳定拒绝 |
| `LocksUnsupported` | 立即停止，不能绕过锁 |
| `SchemaUnsupported` | 报告版本要求 |
| `PinMismatch` | 停止，不能尝试用 store 自己报告的 pin 重试 |
| `LimitsLowered` | 报告配置与需要的最低限制 |
| `StoreCorrupt`、`DerivedMissing` | 提供明确 recovery 路径 |
| 子进程意外退出或 readiness EOF | 先重新 probe，再报告启动失败或进行一次有界重试 |

并发等待者收到相同的永久失败时，不宜每人再自动启动一次。建议启动锁 metadata 附带有界的最近一次启动 attempt 标识和结果，同一批等待者消费该结果。后续用户的独立调用仍可重新尝试。

## 6.5 stale socket 与真实锁

处理顺序必须固定：

```text
验证实例
→ 获取 redb 实际排他锁
→ 完成 Store 和 Engine 初始化
→ 再次探测 endpoint
→ 检查旧文件的类型、属主、实例和 inode
→ 只删除可以确认的 stale socket
→ bind 新 socket
```

如果另一个现存 endpoint 能提供同一实例的有效服务，但当前进程也成功获得了 redb 锁，说明路径替换、文件系统或身份状态存在异常。

建议拒绝继续发布并保留诊断，不能自动踢掉原进程。

同一个数据文件通过 Linux bind mount 或不同实例名称打开的结果按 S2:49 返回 `StoreLocked`。不必为了发现原 host 猜测其他路径。

## 6.6 Idle exit 与并发连接

**已签署**：只有 CLI 自动启动的 host 在没有客户端、没有工作满十分钟后退出。手动启动的 host 保持运行。P:100，M:3471–3484。

以下操作必须由同一个 supervisor 状态机线性化：

```text
accept 成功
writer 工作开始或完成
read/replay 工作开始或完成
最后一个连接关闭
idle timer 超时
开始 shutdown
```

建议状态为：

```text
Serving
Idle { since, generation }
Draining
Stopped
```

任何新连接或新工作使 `generation` 改变，已有计时事件自动失效。

当 idle timer 到期：

1. 重新核验 generation、连接数和工作数。
2. 原子地转入 `Draining`。
3. 停止接纳，关闭 listener。
4. 按正常关闭顺序退出。

发生几乎同时到达的连接时：

- `accept` 先在线性化点获胜，取消 idle exit。
- `Draining` 先获胜，连接可能得到 EOF、关闭或可重试的停止错误。CLI 重新 probe 并在必要时启动新 host。

不能承诺操作系统已经完成 `connect()` 就代表应用已经接受会话。

## 6.7 不同版本的 CLI 和 host

P:97、S2:900–917 已决定互操作基础。

- 现有 host 支持 `deve.v1` 和所需 capabilities，就允许不同产品版本协作。
- subprotocol 不兼容时 HTTP 400。
- `hello` 不兼容时 `IncompatibleClient` 并关闭。
- CLI 对兼容性失败不得触发删除 socket、强行升级 host 或再启动一个相同实例。
- 启动器与 host 的 readiness 协议有自己的版本，不能假设它与业务 wire 永远一起升级。
- 旧 journal 仍以原始 canonical 请求和 method version 重放。

Phase 2 不需要自动接管正在运行的旧版本 host。明确报告版本和让用户正常关闭已有 host 即可。

**主要替代方案**是每个 CLI 都立即 spawn 一个候选 host，所有候选依靠 redb 竞争。代码少，但多个候选进程会同时加载 binary、初始化资源，并且启动错误和 CLI 等待状态更复杂。

**改变判断的条件**是传递启动锁 fd 在目标平台无法可靠验证。届时可让子进程自行竞争独立启动锁并在锁内重新 probe。仍保留 redb 最终裁决。

---

# 7. Sessions：绑定与授权

## 7.1 会话必须保存的状态

**已签署，置信度 99%。**

依据 S2:56–110，建议 session state 具有以下信息：

```rust
struct LocalSession {
    host_key: SignerKey,
    bound_key: SignerKey,
    bound_author: Option<ActorId>,
    initial_author: Option<ActorId>,
    challenge: [u8; 32],
    bind_attempted: bool,
    write_seen: bool,
}
```

`bound_author` 在建立默认 session 时计算一次。

\[
A(k)=
\bigcup_{\substack{g\text{ admitted}\\
g.grantee=k\\
g\text{ has no admitted revocation}}}
\operatorname{authors}(g).
\]

如果 \(|A(k)|=1\)，绑定这个唯一作者，否则绑定 `None`。

这里不按 lease、scope 或 capability 过滤。

L/identity.rs:212–253 的 `identity_author` 已经实现了适合这个目的的查询。建议由 Engine 暴露产品入口给 host 使用。

会话建立的观察点建议定义为 writer 处理成功 `hello` 的 committed cut。

## 7.2 `session.bind`

- 每个连接新生成 32 字节 challenge。
- 客户端自行构造 99 字节消息，再加 `TAG_LOCAL_SESSION` 完成验证。
- 使用已有 B5 Ed25519 验证能力，不能只调用语义不同的宽松签名验证接口。
- `repo` 必须取自客户端期望的可信配置。
- root key 始终禁止绑定。
- 证明 host 自己的 key 得到初始默认绑定，不重新推导作者。
- 证明另一个 key 只得到该 key，`bound_author=None`。
- 强制一次性和首次写入前的调用顺序。
- `BadSessionProof` 后关闭，绝不回退默认设备身份。

参考 `crates/deve-model/src/session.rs:6–9`，`App/device.rs:143–155`，`App/identity_tests/recovery.rs:118–129`。

建议将 `write.begin` 视为首次写调用，一旦到达合法的有 ID 写方法入口即 seal binding，包含随后因参数、预算或 digest 失败的写入。`frontier.begin` 按 S2:1119 属于读取相关注册，不 seal binding。

## 7.3 当前 Engine 草稿的具体冲突

**源码已验证。**

E/engine.rs:139–179 的方法接受 `session_key`，但没有接受绑定时固定的作者。

它将：

```rust
author: method.author()
```

传递给 `command::Session`。

随后 E/command/mod.rs:143–161 执行：

```rust
let grants = cut.grants(session.key)?;
if !auth::bound(&grants, session.author) {
    return Ok(Prepared::Unrecorded(Code::AuthorNotBound));
}
```

E/command/auth.rs:11–17 的 `bound()` 重新检查当前 grant 的作者集合是否唯一。

这相当于每个命令都重新建立 session。

### 三个直接反例

| 开始会话时 | 后续 grant 变化 | S2 的正确结果 | 当前草稿推导结果 |
|---|---|---|---|
| 唯一作者 A | 最后一个 A grant 被撤销 | A 仍绑定，找不到授权，通常 `SigningRefused:Revoked`，terminal、recorded | `AuthorNotBound`，未记录 |
| 唯一作者 A | 增加一个作者 B 的 grant，A 的授权仍有效 | 仍可用 A 写入 | 作者不再唯一，`AuthorNotBound` |
| 没有作者 | 新增 A 的有效 grant | 本会话仍无作者，须重新建立会话 | 可以在当前会话中开始使用 A |

还可能发生第四种情况，A 被全部撤销、仅剩 B 的 grant，当前绑定的会话有机会直接通过请求中的 `author=B` 切换作者。

这些差异会改变 terminal receipt、journal 生命周期和重发行为，必须作为高优先级修正。

## 7.4 建议的 Engine 接口

```rust
pub struct CommandSession {
    pub key: SignerKey,
    pub author: Option<ActorId>,
}
```

```rust
pub fn command(
    &mut self,
    session: CommandSession,
    request_id: RequestId,
    request: &RequestV1<'_>,
) -> Result<CommandAnswer, CommandError>
```

在 writer 的 row 5 中：

```rust
if session.key != signer.public_key() {
    return CommandNeedsHostSession;
}

if session.author != Some(request.author()) {
    return AuthorNotBound;
}
```

通过后才进入当前 grant 选择。

grant 的有效性仍按 S2:813–836、P5:285–290 实时判断：

- 当前 committed 状态。
- 已 admitted 的 revocation。
- branch 和 capability。
- 非过期 lease。
- 一次命令只取一次时钟。
- 候选中优先 L 偏序的 maximal grant，再取最小 OpId。
- 不可用时钟单独处理为非终态 `ClockUnavailable`。

## 7.5 必须保留的优先级

S2:154–174、1492 以及 L/command.rs:170–178：

```text
1   protocol / params / limits
2   creating key
3   digest
3a  repository
4a  matching terminal receipt
4b  conflict
4c  bootstrap eligibility
5   command session
6+  current authorization / trial / settlement
```

命令的原作者检查不能提前到 protocol 的 row 2 前面。

一个已经提交的请求，即使后来 grant 被撤销、作者无法重新绑定，只要仍满足对应 creating key 的命名空间约束，就应先返回原 receipt。

Signed entry 不需要当前 session grant。即使最后一个设备的授权丢失，仍应能够经 possession proof 提交 root-signed recovery grant。内部 op 由 B5 判断。

Phase 5 的远程设备 session 另有撤销和失效规则，不能把远程 session 撤销策略直接移植到本地同 UID 的会话。ADR24:104–107、132–166。

**主要替代方案**是每次 grant 变化强制关闭所有相关本地会话，再重新 `hello`。实现相对直接，但会改变 S2 已签署的会话生命周期和错误语义。

**改变判断的条件**只有 owner 主动修订 S2 §1.2。现有文本没有重新解释成动态绑定的空间。

---

# 8. Tokens：Cursor、page 和 frontier 引用

## 8.1 哪些需要跨重启

| Token | 普通 host 重启 | in-place restore | `rebuild_derived` |
|---|---|---|---|
| Live cursor | 必须可验证并尝试 resume | 校验 generation、n、prefix 和状态 | 新 generation，失效 |
| History page cursor | 应继续可用 | 原 F 不存在则 `FrontierUnknown` | 同一 F 继续可用 |
| 固定版本的普通 page cursor | 建议继续可用 | 按固定版本重新检查 | 不依赖 live generation |
| Alias page cursor | 映射内容相同即可继续 | 重新计算全表 fingerprint | 以实际内容判断 |
| Receipt page locator | 继续可用 | 重新检查 receipt fingerprint | 原 record 不变则继续 |
| `frontier_ref` | 明确失效 | 失效 | 建议清理进程内引用 |
| Waiting judgment | 失效 | 失效 | 清理 |
| Upload ID / session challenge | 失效 | 失效 | 连接状态随 host 消失 |

依据 S2:224–238、1016–1058、1112–1133、1216，S1:431–435、483–486。

Live cursor 必须能跨重启的直接证据是 M:4572–4585 要求 host 在 commit 之后、发送任何字节前死亡，客户端从此前有效 cursor 恢复该 commit。

History cursor 的理由不同。S2:1057–1058 明确它与 live generation 无关，并要求 restore 之后仍能判断缺失的 Frontier。

## 8.2 推荐的完整性保护

**建议，置信度 94%。**

使用标准 HMAC-SHA-256，实现优先选 RustCrypto [hmac 0.12.1](https://docs.rs/hmac/0.12.1/hmac/)，按 [RFC 2104](https://www.rfc-editor.org/rfc/rfc2104.html) 的成熟构造。

建议 token 为：

```text
version
kind
key_id
instance_digest
typed canonical payload
HMAC-SHA256(domain || preceding_bytes)
```

使用 S2 规范的 base64 传输。

- 不对任意 JSON 文本计算 MAC。
- 不复用 Op、root、device 的签名域。
- 不把 MAC 验证当作权限验证。
- 对输入先做长度和版本检查。
- 使用标准库提供的 MAC 验证方法。
- 固定各 token kind 的 domain，防止跨类型误用。

### 密钥放在哪里

建议每个 OS 用户一份独立 32 字节随机密钥，放在持久化的私有状态目录。

```text
<private persistent application state>/cursor-key.v1
```

要求：

- 0700 目录，0600 文件。
- 独占创建、原子发布、必要的文件和目录 fsync。
- 多仓库 host 并发首次运行时使用现有 key-file 级别的互斥发布机制。
- 不存进 repository ledger。
- 不存临时 runtime directory。
- 不依赖 root key 解锁。
- 不使用 device Ed25519 key 的私钥材料派生。

MAC 输入包含完整实例的 digest，各仓库和路径不会混用 token。

密钥丢失可以使旧 cursor 全部失效，客户端根据明确的错误重新 snapshot 或重新开始分页。它不影响任何已提交 ledger 数据。

密钥文件格式错误或读取失败不应静默生成另一份覆盖旧文件。

## 8.3 Live cursor

至少绑定：

```text
instance
generation
branch
normalized scope / filters
order or format version
commit number n
prefix fingerprint fp_n
installed Frontier fingerprint
```

S2:1022–1041 已经固定 delivery prefix 指纹的计算。不得改变该算法。

Resume 检查建议按以下次序：

1. token 版本、长度、MAC、实例。
2. branch、scope、filters。
3. 客户端回传的 Frontier fingerprint。
4. generation。
5. `n <= high_water`。
6. `n >= evicted_through`。
7. prefix fingerprint。
8. 重建所需的 head groups。

L/commits.rs:110–134 已实现 storage 部分的检查顺序。

`n == evicted_through` 是有效边界，只要 fingerprint 对应。严禁写成 `n <= evicted_through` 就拒绝。S1:688–690。

## 8.4 Page cursor

建议绑定：

- read type 和版本。
- query、branch、scope 和 filters。
- 实际固定的 Frontier fingerprint。
- 该读取的顺序版本。
- 下一逻辑位置，包括条目、字段、元素、scalar offset。
- 必要的结束条件或版本说明。

History 的顺序固定为 `(h, OpId)`，不是 `received_ms_local` 或 delivery order。S2:1044–1058、1172–1177。

Alias page 绑定完整 alias 映射 fingerprint，包含虚拟的 `main` 行，按 S2:1498 计算。修改后又恢复原样的 alias table 必须允许继续分页。

### 一个必须补齐的缺口

**只有 Frontier fingerprint 无法恢复 Frontier 集合。**

例如一页历史查询固定在 10 万个头的 F 上，host 重启后：

- page token 中仍有 F 的 fingerprint。
- 原 `frontier_ref` 已失效。
- 当前 tip 已发生变化。

任何仅凭 fingerprint 恢复原集合的设计都缺少信息。

建议：

1. 小型 F 可以内嵌到有长度上限的 page cursor。
2. 大型 F 的 continuation 明确要求客户端同时提供原始 `At`，包括重新注册得到的 ref。
3. 服务端核对集合 fingerprint，并重新确认查询和权限。
4. 客户端没有原集合且旧 ref 已失效时，返回明确的不可继续结果。
5. 已知原集合中有头不再 admitted 时，返回 `PageCursorInvalid:FrontierUnknown`。

对于超过 524,287 个头、客户端又没有可重新注册方法的 F，S2:1122 已承认其在失去 host ref 后可能无法再次命名。Page contract 也需要承认同一限制。

不能把「不能恢复集合」和「已证明集合中有未知头」混成同一个错误而不加说明。

## 8.5 `frontier_ref` 和 judgment

建议使用版本化的随机 handle，例如 32 字节 OS 随机值，绑定进程实例及其缓存条目。也可以采用一次性进程密钥验证 handle。

引用的完整性来自不可预测的 handle 和精确的缓存查找。

它们没有跨重启的需求，无需为自身持久化密钥或集合。

每次消费 `frontier_ref` 都重新执行方法自身的 containment、branch 和 permission 检查。它只代表精确 ID 集合。

S2:1118–1126、1499。

注册的边界严格为：

\[
4+32\times524{,}287=16{,}777{,}188.
\]

524,288 个头的注册需要 16,777,220 字节，在 `frontier.begin` 即返回 `FrontierTooWide`。这个场景要优先于通用的 `RequestTooLarge`，否则 M:4264 无法成立。

## 8.6 `next_base` 的超宽版本问题

S2:250、852–855，P5:277：

\[
\operatorname{next\_base}
=\operatorname{heads}_L(B\cup\mathrm{ops}).
\]

不能改成提交完成后的 tip。

Anchor 和零 op 命令保留原 B，alias 没有 next base。

E/read.rs:819–847 的草稿实现已经接收原命令和完整 receipt ops 计算 next base，这个方向正确。

问题是 S2 §6 没有规定 host 在什么响应中返回这个新版本的 `frontier_ref`。

我的建议是：

- 在成功 command 的响应中附带一个非持久化的 `next_base` 元数据字段。
- 使用原调用的 B 和 receipt 全部 ops，包括分页部分，计算精确版本。
- 返回指纹、计数和有效 ref。
- 重发原命令时，允许根据原始 B 和已记录 receipt 重新签发 ref。
- 该字段不进入 receipt fingerprint 或 `requests` 表。
- `request.status` 仅凭 request ID 和 digest 无法恢复没有被持久化的 B，不能要求它无条件返回 next base。

### 可用于 G19 的测试构造

这是推导出的候选 fixture，未实际运行。

令 `undo.intent` 的输入 B 包含 524,282 个相互不可比较的可见头。

按照 S2:128–139、1490 的编码，`undo.intent` 除集合元素外的固定开销为：

\[
35+(4+11)+2+32+16+4+16+32+16=168.
\]

请求总长为：

\[
168+32\times524{,}282
=16{,}777{,}192,
\]

仍小于 16 MiB。

在 B 中安排一个可见 head 经 `auth_deps` 覆盖八个相互独立的 document DAG 上、属于同一作者和 intent 的 primary edits。其余大批 head 位于不受这次 undo 影响的 DAG，且不被后续控制 op 支配。

根据 S2:753–764，跨文档 undo 会生成八个控制 op。其各自的 parents 来自各自的 replay DAG，原先将它们覆盖在一起的 head 可以仍然保持 maximal。

在这个因果图成立时：

\[
|\operatorname{next\_base}|
=524{,}282+8=524{,}290.
\]

它超过单次客户端注册的上界，但每个新控制 op 的 G9 仍可以很小。

`auth_deps` 可以包含任意类型的额外因果依赖，依据 `docs/adr/0025-op-v1.md:112`。

实际 fixture 需要验证：

- 八个目标文档均满足创建和可见性要求。
- 额外 head 没有把目标 intent 引入其他 DAG。
- 控制 op 没有通过 grant 或 parents 意外支配相关 head。
- 确实经生产 `undo.intent` 构造八个控制 op。
- 普通注册失败，host-issued ref 对应精确的 524,290 个 ID。

另一个工程风险在 L/command_cut.rs:392–422。当前 `maximal` 对不同高度的候选存在逐对 probes 的路径。构造大规模同高度的并发头可以减少这类成本，但真实验收不能用伪造的集合替代真实版本验证。

**主要替代方案**是将 token 状态全部持久化为本地数据库。它使恢复超宽集合更容易，但增加不可控的状态增长、清理、备份和写放大，也与 `frontier_ref` 不持久化的签署决定冲突。

**改变判断的条件**是 owner 将跨重启恢复任意宽历史版本提升为硬要求。届时需要明确新的持久化数据或重新描述版本的接口。

---

# 9. Failure：失败语义和关闭顺序

## 9.1 总原则

**已签署，置信度 99%。**

S1:470–486、P:518、533–536、P5:255–259。

只有以下条件全部满足时，旧 host 才能发布 terminal receipt 和本次 commit 的事件：

1. 结算完成。
2. 存储提交成功返回。
3. 所有必须的 after-commit 视图更新成功。
4. 未观察到对应的 fatal stop。
5. 结果通过有界的发布路径。

客户端收到 TCP/UDS 字节、writer 完成 trial、redb 实际已经 durable、host 成功返回结果，是四个不同事实。

## 9.2 失败分类

| 失败 | 发起请求的客户端 | 其他客户端 | Host 行为 |
|---|---|---|---|
| 参数错误、无效上传 | 已签署的 protocol error | 无影响 | 继续 |
| `AuthorNotBound` 等 session error | 未记录错误 | 无影响 | 继续 |
| `SigningRefused`、业务 rejected | terminal receipt | 无对应 admission event | 继续 |
| 可证明成功 rollback 的 signer failure | 可重试、未记录 | 无影响 | 保留可用 handle |
| 冷读取 `StoreCorrupt` | 完整错误或连接关闭 | 广播停止原因，停止新工作 | 停止并退出 |
| 已停止后的 `StoreStopped` | host unavailable | 相同 | 不再操作该 Store |
| commit 在 durability 前返回错误 | 无 terminal receipt | 无本次事件 | 停止并退出 |
| commit 在 durability 后返回错误 | 同样无 terminal receipt | 同样无本次事件 | 停止并退出 |
| commit 成功后视图更新失败 | 保留原错误类别，无对应 terminal receipt | 不发布本次事件 | 停止并退出 |
| Writer panic | 连接错误或 EOF | 所有 session 失效 | 进程失败退出 |
| 普通读取临时 I/O 错误 | 返回对应错误 | 依据分类处理 | 仅在 Store 被标记停止或状态不可靠时全局停止 |
| 磁盘满导致 write/commit 失败 | 未确认，原请求保留 | 不发布该请求事件 | 停止并退出 |
| 单客户端停止读取 | 最终连接关闭 | 无影响 | 释放该连接全部资源 |

L/mod.rs:565–578 的 `finish_write()` 会在 judgment 开始后的错误上设置 stop。L/stop.rs:7–26 对读取的自动停止条件较窄。因此不能把所有普通 read I/O 错误都改报为 `StoreCorrupt`。

对于 P5 的 signer failure，应沿用其已签署的完整 restore 和允许继续使用的语义，不能因为一切错误都方便地走全局 fatal 而破坏它。

## 9.3 致命错误状态机

建议 supervisor 保存首个 fatal cause 和一个全局不可逆的停止状态。

```text
Running
   │
   ├── ordinary shutdown ──► Draining
   │
   └── fatal ──────────────► Failed(cause)
                                │
                          StopAdmission
                                │
                         SuppressPublishing
                                │
                        NotifyAndCloseClients
                                │
                         CloseOwnedEndpoint
                                │
                             CloseStore
                                │
                           ExitNonZero
```

具体要求：

1. 保留首个根因，例如 `StoreCorrupt("live cut delivery sequence")`，不让后续 `StoreStopped` 覆盖。
2. 立即阻止新 writer job。
3. 拒绝尚未执行的 pending writes。
4. 取消未开始的 page、replay 和 snapshot。
5. 不再为失败事务产生 receipt 或 event。
6. 对已连接客户端尽力发送一个 bounded fatal notification 或错误。
7. 给最后的控制消息很短的排空期限，例如一秒。
8. 无法写出时直接断开。
9. 清理 endpoint 后释放 redb。
10. 以失败状态退出，不在同一进程中复活 Engine。

客户端需要把「错误通知未能成功送达」视为可能情况。系统无法保证一个已停止读取或已断线的客户端收到最后的 JSON 消息。

### 关于已经发送了部分答案的情况

例如 snapshot 已经发出若干页，后续冷读取发现损坏。之前写入 UDS 的字节无法撤回。

C30 的「无 partial answer」应具体定义为：

- 单条 response 在完整构造和检查成功后发送。
- Snapshot 和一次 commit 在客户端只有完整验证后才能安装。
- 中途中断或错误使 staging 作废，上一完整状态仍可见。
- Checkout 等跨页产物必须由 P7 的输出层保证不发布不完整最终文件。

这与 S2:1067–1071 的设计一致。

## 9.4 Writer panic

Writer 外侧可以放置单一故障报告边界，例如在线程入口使用 `catch_unwind` 将 panic 转换为 supervisor fatal 状态。

但：

- 不从 panic 中恢复 Engine。
- 不处理剩余 writer jobs。
- 不尝试对已经 unwind 的 Store 强行继续写入。
- 如果 panic 已经导致 Store drop、释放 redb 锁，不能再删除旧 endpoint。留给下一次合法 owner 清理。
- 如果出现双重 panic 或 abort，按真实进程崩溃处理。

## 9.5 客户端恢复

重新连接必须重新进行 `hello` 和需要的 `session.bind`。

写请求遵循：

```text
request.status(original ID, digest)
      │
      ├── committed / rejected → 使用原 receipt
      ├── waiting              → 原字节重新 settle
      ├── unknown              → 原字节首次/再次 settle
      └── RequestConflict      → 报告并停止自动重试
```

订阅者使用最后一次已安装的 cursor 恢复。不可用则安装新 snapshot。

P7 承担真实 journal 的恢复和永久保存 rejected material。P6 验收直接使用保留原始字节的 raw IPC client。

## 9.6 Recovery command

P5:452 和 `docs/work/2-p2d.md:331` 把 recovery CLI 交给 P6。

建议提供独立的离线命令，概念上如：

```text
deve recover rebuild-derived --store <path> --repo <trusted-id>
```

它应：

- 显式接收可信 pin。
- 使用与正常 Store 等价的实际数据文件锁。
- 有运行中的 host 时返回 `StoreLocked`。
- 不自动覆盖原文件或删除备份。
- 指引首先保留可恢复的数据库副本。
- 只重建可重建的 derived tables。
- 保留 primary corruption 的明确失败。
- 成功后重建 delivery generation，并要求 live cursor reset。

L/lifecycle.rs:268–295 已有 `recover` 的基础能力。

普通 `deve host` 启动不得把发现 corruption 当作自动重建许可。

**主要替代方案**是在 fatal 后保持 host 存活并降级为只读。P:518 和 S1:483 已经决定停止退出，而且损坏后的读取也不能保证可靠，因此不建议重开。

**改变判断的条件**是未来 ledger 提供可以证明隔离的只读 recovery handle，并由 owner 修改 C30 的恢复合同。

---

# 10. Bootstrap commands：init、grant、revoke、restore

## 10.1 现有实现和 P6 的职责

**源码已验证。**

App/identity_store.rs:89–118 的 `IdentityStore` 目前混合了：

- create/open/close。
- repo 和 empty 查询。
- status。
- governance cut。
- author。
- settle。

App/init.rs:261–296、319–438、490–535 通过它打开 Store 和提交。

App/entries.rs:120–158、202–258 直接依赖这个同步接口构造授权和撤销。

另一个检出的 `apps/deve/src/identity_store.rs:139–163` 已经将 empty 和 settlement 调到 `initialized()`、`settle_entry()` 的新产品路径。

P6 必须以 P5 合并后的产品入口为准，不能把 main 现在 App/identity_store.rs:157–190 中的旧 genesis precheck 再复制进 host。

## 10.2 推荐职责表

| 操作 | CLI 本地 | Host |
|---|---|---|
| `init` 新建 root、nonce、device | 完成 | 不参与私钥生成 |
| `init` 创建 store | 提供公开 descriptor 和外部 pin | 按 S1 create/open |
| `init` 读取 initialized、status | 调用协议 | 在独占仓库上读取 |
| 首次 `Grant` | 本地冻结、签名、展示卡片、保存记录 | `entry.submit`，原子判断 row 4c |
| `init` adopt | 验证受信任身份和恢复的 key | 只打开既有库并读取设备状态 |
| `grant` | 读取治理 cut，解锁 root，构造签名 frame | 提供读取，结算 signed entry |
| `revoke grant` | 校验目标并签名 | 固定读取、结算 |
| `revoke device` | 枚举、分批、冻结、签名 | 读取固定 cut 和逐批结算 |
| Root key/card restore | 本地完成 | 无需打开 store |
| Ledger 文件恢复 | 离线维护 | 必须确认没有运行中的 owner |
| `rebuild-derived` | 显式离线命令 | 不能与运行中的 host 并存 |

根私钥永远不进入 host。Q5，P:95。

## 10.3 建议重构现有端口

将 `IdentityStore` 的职责拆开。

- `RepositoryLauncher` 负责找到、创建或启动 host。
- `IdentityClient` 只包含类型化的 repo 状态、governance cut、status 和 submit。
- 本地 owner 模块负责根密钥文件、签名、纸卡和 durable 记录。

现有同步 owner 逻辑可以通过独立的 CLI 边界调用 async client。建议在顶层 CLI runtime 中完成 async 化，避免在 Tokio 任务内部嵌套 `block_on`。

P6 阶段可以保留面向测试的直接 Store 实现，生产入口统一经过 host。

## 10.4 `init` 的原子性

P4b:141–158、428–431，S2:1479–1482、1492 已决定大部分流程。

建议详细 spec 写成：

1. CLI 持有配置的 `.init.lock`。
2. 检查 pin、descriptor 和 `init.request`。
3. 按有无记录决定设备 key 是否允许创建。
4. 本地打开或创建 root，验证公有身份。
5. 发布公开 pin、descriptor。
6. 解析实例并连接 host。
7. 无记录允许启动 `CreateOrOpen`，已有记录只允许 `OpenExisting`。
8. 确认 initialized 状态。
9. 必要时生成并永久冻结第一条请求。
10. 查询原状态。
11. 向用户展示或验证纸卡，确认记录目录 durable。
12. 按原字节经 `entry.submit` 结算。
13. Writer 在 receipt lookup 之后执行最终 row 4c。

这意味着 CLI 的两次提前检查用于用户体验和避免不必要签名，最后的资格判断与结算仍在同一 writer transaction 中执行。

两个配置 A、B 的竞态：

```text
A 读取未初始化
A 冻结第一条请求
B 读取未初始化
B 提交并初始化成功
A 发送原始请求
```

A 得到 `InitLedgerNotEmpty`，未记录，不重新签名，保留原 `init.request`。

若 A 已经提交成功，随后 B 也有记录，再重发 A，应先返回 A 自己的匹配 terminal receipt。

`initialized` 的判据是 `dag_log` 存在 admitted row。不能沿用「没有 claim 或 receipt 才算空」的旧条件。S2:1492 已明确修订。

## 10.5 设备密钥丢失时的冲突

这是我认为必须由 owner 明确决定的合同问题。

P4b:144、154、326 要求：

- 存在 `init.request` 时不创建新设备 key。
- 完整验证原记录。
- 缺失或改变的设备返回 `InitDeviceChanged`。
- 答案携带已验证的 ActorId、Grant OpId 和原请求状态。

App/init.rs:424–432 的代码也确实在检查 device mismatch 之前查询原 key 下的 status。

但 S2:199 明确规定：

> `request.status` 在当前 session 的 key namespace 中读取。

如果旧设备 key 已经丢失，且正在运行的 host 使用另一个 key，那么客户端无法完成旧 key 的 possession proof。

因此它无法通过现有 S2 方法查询原请求的真实 status。

我推荐：

- 保持 session 命名空间隔离。
- 明确 `InitDeviceChanged` 可以携带 `status_unavailable`。
- 保留已验证的原 ActorId 和 Grant OpId。
- 如果原 namespace 确实可用再附带 status。
- 不允许自动使用新 key 重发、推断原 key 状态，或扫描所有 key。

如果 owner 坚持 status 在此场景下必须可得，需要批准一个范围明确的、本地专用的 bootstrap 状态查询能力。

还有一个独立边界。`init` 有原记录但设备 key 文件已经丢失、也没有正在运行的 host 时，普通 host 若强制加载设备 key，可能在 CLI 完成 `InitDeviceChanged` 诊断之前就失败。建议把原记录的离线验证与可取得的诊断信息前移，明确哪些检查在此情形下不需要启动有签名能力的 host。

## 10.6 `revoke device`

S2:1181–1202、1483 已经决定：

- 一次固定 governance cut。
- 只撤销该 cut 上未撤销的目标 grant。
- 默认全部原子提交。
- 检查实际 frame 的 G9 和 signed entry 的 16 MiB 限制。
- `--batch` 逐批形成同一条链，每批有独立请求身份。
- 完成后在新 cut 上检查后来新增的 grant，并向用户提示。

P6 必须保证 `identity.grants` 的分页读取始终使用同一固定版本、返回真正的 governance heads，并能配合另一个配置持有的设备 key。

cut 文件、batch journal、CLI 展示和恢复属于 P7，不能在 P6 用内存记录替代这些持久化承诺。

**主要替代方案**是检测现有 host 后让它临时退出，由 bootstrap CLI 直接打开 store。这样可以保留更多现有代码，但会破坏订阅、并发 CLI 和同一仓库的持续服务，也违反 P4b:430。

**改变判断的条件**仅限于明确的离线维修操作，例如 ledger 文件恢复、derived rebuild。日常 bootstrap 不需要这类例外。

---

# 11. Tests：怎样取得可信的验收证据

## 11.1 测试二进制与产品二进制隔离

**建议，置信度 97%。**

使用现有 `apps/deve` 的 library target 和集成测试 target，不新增 workspace crate。

```text
生产构建
cargo build --locked -p deve

独立测试构建
apps/deve/tests/ipc_*.rs
    ├── child host harness
    ├── raw IPC client
    ├── parent process controller
    └── independent checker
```

生产 host runtime 接受通常需要的依赖，例如：

- 配置。
- clock。
- 已建立的 listener 或 transport。
- 明确的生命周期控制。
- 产品服务入口。

测试 target 在自身实现特殊 backend、transport wrapper 和观察器。利用 `deve-ledger/testkit`，通过 dev-dependency 在单独 Cargo invocation 启用。

不要添加以下产品入口：

```text
deve host --crash-after-commit
DEVE_TEST_KILL_POINT=...
```

更不能依赖 release 模式下仍可通过环境变量触发的测试路径。

P5:319–322、650–663 已经建立 feature 隔离要求。应扩展 `docs/research/2026-12-15-p5-diff/check-product-features.sh:2–9,47–60` 的检查逻辑，同时覆盖 core、ledger 和新增 protocol 测试设施。

三个产品选择分别检验：

```bash
cargo build --locked -p deve
cargo build --locked -p deve --no-default-features
cargo build --locked -p deve --all-features
```

`--all-features` 也不能把产品测试钩子带进来。

## 11.2 确定性 crash barriers

源码 L/crash.rs:25–66、99–112、163–222 已经提供：

- `CrashEvent`。
- `BeforeCommit`、`DuringCommit`、`Published`。
- thread-local observer。
- `with_commit_failure`。
- 执行 redb commit 的受观察路径。

**一个容易犯的错误**是把 observer 安装在 process main 或 Tokio 线程上，实际 commit 在 writer 线程执行。

必须在真正的 writer OS 线程入口安装 thread-local observer。

### 推荐 crash 点

| Barrier | 如何实现和断言 |
|---|---|
| 进入 settlement 前 | 测试输入队列的接收边界 |
| savepoint、lookup、trial、写 record | 已有 ledger testkit |
| commit 前 | `commit/before` |
| commit 内 | 已有 backend 记录的真实写和 sync 边界 |
| durable 后、视图更新前 | `Published` 或实际 commit 成功返回后的 barrier |
| view 更新期间 | 复用现有 cache fault injection |
| 返回任何响应字节之前 | 测试 transport 阻塞 outbound write |
| 返回恰好 k 字节之后 | AsyncWrite wrapper 限制实际写入长度，再阻塞 |
| snapshot 切点之前 | 调度 barrier 在 cut 创建前 |
| cut 之后、第一页之前 | 保留固定 F，允许独立 writer 先提交 |
| 最后 snapshot part 后、ack 前 | 客户端阻止 ack，独立连接提交 |
| stale 清理及 endpoint 发布 | host 启动阶段的外部观察、fd 和进程协调 |

父进程通过独立 pipe 收到确切 barrier 事件后杀死子进程，等待收尸，再启动新 host。

不能用 `sleep(20ms)` 猜测执行点。

Partial reply 测试还要让真实客户端证明已经读取至少一个属于该响应的字节，同时没有读到完整 JSON 消息。

P:70–72、522–536 要求固定点与随机点并存。随机测试使用固定 seed 和可复现的注入位置。证据范围是 process crash，不延伸到断电。

## 11.3 必须增加真正的 post-durability commit failure

**源码已验证。**

L/crash.rs:163–167 的 `with_commit_failure` 在调用真正的 `txn.commit()` 之前直接返回错误。

它可以覆盖一种 pre-durability failure。

它不能证明 M:3569–3624 要求的「commit 调用在 durability 后返回错误」。

L/backend.rs:193–217 已经能够识别实际 `sync_data`，并在成功同步、primary header 已写入后记录 `synced`。

建议扩展测试 backend：

1. 在目标提交发生前失败，确认未写出新的 durable 状态。
2. 在真正完成发布所需的 `sync_data()` 后向 redb 返回注入错误。
3. 证明调用者确实收到了 commit error。
4. 独立 reopen 验证第二种情况下的记录确实 durable。
5. 检查旧 host 没有发送 terminal receipt、对应事件或成功的可见结果。
6. 同一原始请求重发后只有一次业务效果。
7. 订阅者按此前 cursor 获得事件，或在 delivery 不可用时安装正确 snapshot。

简单地在成功 commit 后返回一个上层人为错误，可以作为补充对照，不能替代上述 redb backend 证据。

## 11.4 Recovery 的用例矩阵

至少覆盖：

| 原请求 | commit 前 kill | commit 内 kill | durable 后无响应 | partial response |
|---|---|---|---|---|
| 多 op command | 无 record | 旧状态或完整新状态 | 匹配原 receipt | 匹配原 receipt |
| 已有 waiting claim，依赖后来到达 | 保留 claim | claim 或完整 terminal | 原 terminal receipt | 原 terminal receipt |
| Terminal rejected | 未记录或原状态 | 原状态或完整 rejection | 同一 rejection | 同一 rejection |

另外加入：

- 以前 rejected request 的 dependent request，覆盖 D51。
- Restore 到 unknown、waiting、terminal 三种备份。
- 相同 ID 不同 digest。
- 同一 repo 不同 instance。
- 真实 `StoreCorrupt` 触发的全 host 停止和重新连接。
- 当旧 backup 重新使用 commit number 时的 prefix mismatch。
- 强制缩小 delivery row budget。
- Limits raise 产生 admission 后的跨重启 resume。
- `rebuild_derived` 保留 history 页面，作废 live cursor。

不能仅比较重发的 receipt。需要独立读取文档、树、op 集合和应用结果，核对没有重复业务效果、没有半笔事务。

## 11.5 第二 OS 用户的 peer UID 拒绝

M:3794–3807 和 P:547 要求至少一次真正到达 peer-credential 分支。

建议两层证据。

**生产权限测试**

- 真实 0700 runtime 和 0600 socket。
- 第二用户无法访问。
- 保留权限拒绝证据。

**实际 peer credential 测试**

- 测试 harness 在隔离 fixture 中创建第二用户可进入的目录和可连接的 socket。
- 将已经建立的 listener 交给与产品共享的 accept/UID 检查路径。
- 第二用户使用真实进程和实际不同 UID 连接。
- 客户端确认连接建立，发送或等待升级。
- 服务端观察到不同 euid 并在读取握手字节之前关闭。
- 同一 fixture 下同 UID 连接必须成功，作为 positive control。

Linux 可使用预配置的 CI 测试用户或容器内不同 UID。macOS 需要一台允许执行该测试、已有第二账户或受控权限的 runner。

如果 Mac 没有这样的环境，记录 `BLOCKED`。不能用 mock UID、文件访问被拒绝或同用户进程替代。

## 11.6 文件系统无锁

需要至少区分：

| 环境 | 期望 |
|---|---|
| 正常支持 OFD | 成功 |
| OFD unsupported，flock 支持 | 成功 |
| 实际锁被其他进程持有 | `StoreLocked` |
| 两种方式均不可用 | `LocksUnsupported` |
| 锁文件在支持锁的 FS，数据库在不同的无锁 FS | `LocksUnsupported` |
| 解锁失败 | `LocksUnsupported` |

推荐先实现 test-only backend 的确定性注入，覆盖全部分支和错误映射。

然后使用实际测试挂载：

- Linux 使用专门 CI runner 或可控制挂载的 VM。
- macOS 使用经过确认会在实际数据库 fd 上拒绝这些锁的隔离文件系统。
- 启动前用独立 probe 记录该文件系统对实际锁调用的行为。
- 不假定任何 FUSE、网络共享或者 Docker bind mount 一定不支持锁。

某些环境会由内核在本地实现锁，即使底层远程存储本身没有锁。只有实际证据才能确定场景成立。

在找不到真正无锁文件系统之前，可以提交并通过注入层的行为测试，但不能把 `ipc_locks_unsupported` 整行判为已通过。该行文字自身还有矛盾，见后文。

## 11.7 从 Mac 获得 Linux 证据

按照 Q6 和 D40 分开处理。

| 范围 | 环境 |
|---|---|
| macOS 原生 UDS、权限、长度、进程 | 本机原生执行 |
| Linux 平台行为 | Linux CI 或原生 Linux VM |
| Linux mount、UID、锁测试 | 有对应能力的独立 runner |
| D40 workload | Mac 上 Docker Desktop 的 Debian 13 arm64 容器 |
| 真实磁盘和锁语义 | 容器内部 Linux 文件系统，记录实际 FS 类型 |

D40 配置为：

```text
--memory=768000000
--memory-swap=768000000
--cpuset-cpus=0,1
```

依据 D:241–242，`docs/work/1b-b6.md:219,305–308`。

性能验收的数据库和 socket 不应直接放在 macOS 共享目录上再声称获得了原生 Linux 文件系统证据。应把 fixture 放在容器本地 Linux 文件系统，记录 mount 信息。

普通 Linux CI 不能自动替代 D40。D40 的结果也不能替代 macOS 的 `sun_path` 和 peer credential 验证。

## 11.8 P6 完成后必须测什么

本次研究没有进行任何性能测量。

现有四条 observation：

| 验收行 | 必须测量的内容 |
|---|---|
| `ipc_buffer_idle_measurement`，M:3976–3989 | 0.30.0 两种 Q7 profile 的 idle memory/connection |
| `ipc_buffer_latency_measurement`，M:3992–4005 | 两种 profile 在 bulk transfer 中的小命令 p99 |
| `ipc_host_tail_latency`，M:4008–4021 | D40 中经过真实 host 的 keystroke p99 |
| `ipc_writer_latency`，M:4206–4219 | 16 MiB 单事务后面排队的小命令延迟 |

此外，签署的交接内容要求记录：

- 正常和 kill 后的 host-ready 时间。
- quick repair 两种模式的恢复时间，生产默认仍关闭。
- 从进程启动到真实 `hello` 成功的完整时间。
- idle、碎片、恶意长 header、同时大消息的峰值和实时 admission。
- 多个 16 MiB assembly 并存。
- 524,287 个头的注册和更宽的 host-issued ref。
- 等待列表缓存、snapshot staging、慢客户端和零 credit。
- 视图缓存、热副本、树、冷加载、百万 op 结算的独立峰值。
- `logN=17` 和显式 `logN=18` 的 host + owner CLI 联合峰值。
- anchor check 超过两秒的报告行为，S1:522–530。
- `VmHWM`、进程 RSS、allocator 峰值、cgroup `memory.peak`、`memory.stat`、OOM 事件和文件缓存。
- 任务正确性、吞吐、排队时间、事务时间与最终 viewer 安装时间。

D41 的 keystroke 计时终点要求 commit 已完成，并且相应变化已应用到 viewer。`docs/work/1b-b6.md:125–154`。

B6 的 p95 ≤16 ms 和 `VmHWM` ≤600 MB 依据 P:73–75 是需报告的历史基准。不能自行将它们变成 Phase 2 新增的硬性门槛。

## 11.9 Acceptance evidence

P6 的所有现有行都为 `automated`，当前为 planned。

- 80 行 `linux+macos`。
- `ipc_subscriber_queue_bound` 为 `pr`。
- `ipc_host_tail_latency` 为 `external`。
- 4 行 observation 不能绑定普通 `tests`。

依据 R:28–48、67–73、178–196、293–313。

每项交付都应：

1. 把对应行从 planned 绑定到精确 nextest key 或 automated external contract。
2. 维持真实的 IPC/CLI surface。
3. 增加能够发现故障的 negative control。
4. 对跨提交的测试保存 candidate-bound 证据。
5. 检查 observation 的真实 artifact 和字段，不能仅检查 exit code。

验收 artifact 至少保留现有 `source_sha`、`toolchain`、`binary_identity`、`inputs_sha256`、seed、workload、command、OS、hardware、profile、samples、exit_code，再补充场景特定数据。

`ipc_idle_exit` 有十分钟等待，而 acceptance 的默认 nextest fallback 是十个 60 秒周期，见 R:305–307。应使用可控 clock 做精确边界和竞态测试，并为真实十分钟产品进程测试设置足够的独立超时。

最终验收使用新 `CARGO_TARGET_DIR` 和 `--no-reuse`。缺环境、未绑定、外部证据缺失、跳过 heavy 都不算通过。

**主要替代方案**是在产品 binary 中放任意测试开关，所有场景都直接测试该 binary。编写更方便，却破坏 feature 隔离，还可能将故障注入接口带到真实 host。

**改变判断的条件**是能完全通过进程外控制取得某个 barrier 的确定性证据。能这样做的场景应优先采用，例如 N 个生产 CLI 自动启动、真实版本拒绝、UID 和部分 endpoint 测试。

---

# 12. Parts：P6 的独立交付拆分

## 12.1 推荐顺序

**建议，置信度 95%。**

建议 9 个部分，按依赖顺序可以分别实现、审查和合并。另将 bootstrap client port 作为 D/E/F 三部分共同完成的明确交付，避免它因为当前矩阵缺专属行而被遗漏。

每个部分只开放已经具备完整合同的能力。尚未实现的业务操作不能对客户端宣称支持。

### P6-A：Typed wire、严格 decoder 和 fixtures

范围：

- `deve-model::wire`、`json`。
- 完整 canonical signed-entry decoder。
- JSON-RPC envelope 与错误优先级。
- Wire examples、canonical vectors、字段拒绝。
- `deve-protocol` 最小 transport harness。

**不依赖剩余 P5 命令。**

风险中等，主风险是重复字段、数值拼写、allocation 和与已有 canonical encoder 产生漂移。

### P6-B：WebSocket 和双方 session

范围：

- `deve-protocol` 的 handshake、client session、hello、capabilities、call IDs。
- session proof 与绑定状态。
- Engine `CommandSession` 和默认作者查询接口。
- 修复动态作者推导。

传输和 proof 可以提前完成。grant 变动的端到端命令测试依赖可工作的 P5 writer。

**高风险。** 作者错误会改变 ledger 记录语义。

### P6-C：启动、endpoint、supervisor

范围：

- `deve host` 产品入口。
- 生产 CLI 的最小 `repo.status` 或等价实际连接命令。
- runtime directory、锁、readiness、stale、idle exit。
- UID 和平台验证。
- Store open 及故障生命周期基础。

可以用现有 `repo_status`、真实 Store 打通整个进程流程，无需等待所有文档命令。

**高风险。** 多进程、不同路径和崩溃窗口的组合复杂。

### P6-D：Writer、资源 admission、单条写入和 receipt

范围：

- 有界队列、调度和 cancellation。
- command、signed entry 统一结算。
- status/detail/missing。
- 超限、错误优先级。
- 连接预算和读 deadline。
- bootstrap client 的 submit/status 端口。

优先利用已完成的 create 命令和 signed entries。完整 catalog 的穷尽接入在 P5-6 完成后收齐。

**很高风险。** 主要是错误顺序、停止语义和内存放大。

### P6-E：Multipart

范围：

- 共享 assembly。
- Write 与 Frontier upload 的通用状态机。
- 64 MiB 预算和 60 秒期限。
- 零额外整块副本的 `finish`。
- 损坏 frame、竞态和丢失响应。
- Signed-entry 紧凑解析及大输入控制。

纯 assembler 可以在 P5 未完成时独立开发。

**高风险。** 外层合法、内层损坏必须正确进入 B5。

### P6-F：固定版本读取、token、Frontier 和 bootstrap 集成

范围：

- HMAC 和 page cursor。
- `At`、`frontier_ref`、注册和所有 read response。
- history、tree、anchor、grant、alias、receipt 的 byte-aware pagination。
- `next_base` 的 host-issued reference。
- `init`、`grant`、`revoke` 经过运行中的 host。
- `--no-default-features` host 实际运行。

**很高风险。** 需要处理超宽版本、单个字段大于消息上限，以及旧设备的状态读取。

### P6-G：Live stream 和有界订阅

范围：

- ledger delivery 读取。
- Engine publication 和 replay。
- 移除无界 subscription。
- Snapshot、credit、ack、resume、reset。
- Client staging 和实际安装。

**最高风险。** 同时涉及 ledger、Engine 和协议，正确性与资源限制高度相关。建议内部再按 G1 delivery、G2 Engine、G3 transport 三次审查，每次都保持仓库可合并。

### P6-H：故障、crash barriers 和恢复工具

范围：

- 真实 commit failure 注入。
- Process kill、partial response、restore。
- Fatal shutdown。
- `rebuild-derived` CLI。
- 从上一 cursor 恢复 durable 的提交。

Barrier harness 可以在 C/D 部分开始。最终验收依赖 G。

**很高风险。** 最容易产生测试看似成功、实际没有触及 durability 分界的错误。

### P6-I：最终资源配置和双平台收口

范围：

- 两种 Q7 profile。
- D40。
- 完整内存、联合 unlock、host-ready。
- 所有 required rows 的候选版本证据。
- 更新设计、运行和恢复文档。
- 检查生产 feature、依赖树和跨平台证据。

只有成品实现后才能完成。

---

## 12.2 全部 82 条验收行的分配

为便于核对，下表编号按当前 `M` 中 `due = "P6"` 的出现顺序，从 1 开始，对应 `M:3457–4611`。下表省略共同的 `ipc_` 前缀，`cli_spawn_race` 保留原名。

| 部分 | 行号 | 验收 ID | 数量 |
|---|---|---|---:|
| A | 19、34、66、74–75 | `batch_refusal`、`wire_examples`、`request_vectors`、`call_id_length`、`call_id_alphabet` | 5 |
| B | 1、18、24、42、69–72、77 | `hello`、`subprotocol_refusal`、`version_refusal`、`hello_required`、`session_proof_vector`、`session_bad_proof`、`session_bind_after_write`、`session_bind_root`、`capability_missing` | 9 |
| C | 2、4、20、25–28、33、41 | `idle_exit`、`stale_socket`、`macos_socket_limit`、`peer_uid_refusal`、`one_database_two_paths`、`two_databases_one_repo_id`、`host_lock_before_endpoint`、`cli_spawn_race`、`locks_unsupported` | 9 |
| D | 13–14、17、37、65、67、73、76 | `largest_legal_op`、`message_limit`、`read_admission_budget`、`request_missing_expiry`、`digest_mismatch`、`repository_mismatch_single`、`creating_key_mismatch`、`call_id_receipt_size` | 8 |
| E | 15–16、44–53、68 | `multipart_limit`、`multipart_retry`、`multipart_last_missing`、`multipart_total_plus_one`、`multipart_max_size`、`multipart_too_many`、`multipart_repeat`、`multipart_changed_repeat`、`multipart_deadline`、`multipart_race`、`multipart_lost_reply`、`multipart_damaged_frame`、`repository_mismatch_multipart` | 13 |
| F | 35–36、43、57–60、62–64、82 | `frontier_ref_issued`、`frontier_reference`、`history_page_cursor`、`frontier_exact_limit`、`frontier_too_wide`、`frontier_expired`、`frontier_volatile`、`alias_page_changed`、`alias_page_restored`、`history_frontier_unknown`、`next_base_registration_bound` | 11 |
| G | 21–23、29–31、55–56、61、78–81 | `subscription_credit`、`subscriber_queue_bound`、`slow_subscriber_transactions`、`snapshot_handover`、`resume_applied_cursor`、`invalid_cursor_snapshot`、`restore_reused_number`、`delivery_budget_reset`、`resume_state_mismatch`、`snapshot_before_cut`、`snapshot_before_ack`、`stream_kill_before_send`、`stream_multipart_window` | 13 |
| H | 3、5–12、32 | `corruption_stop`、`resend`、`waiting_resend`、`commit_atomicity`、`restore_request_status`、`commit_error_no_receipt`、`commit_error_no_event`、`commit_error_resend`、`commit_error_resume`、`rejected_resend` | 10 |
| I | 38–40、54 | `buffer_idle_measurement`、`buffer_latency_measurement`、`host_tail_latency`、`writer_latency` | 4 |
| **总计** | **1–82** | **82 个不同 ID，无重复分配** | **82** |

这是验收责任归属。某些早期部分拥有的行仍需依赖后续集成才能取得完整的产品 surface 证据。

例如 A 的 `wire_examples` 必须最终穿过真实 IPC。只有 model unit test 时，该行仍然没有完成。

## 12.3 现有矩阵之外的必要补充

以下行为已经来自签署合同和 P4b/P5 的交接，建议补充矩阵行或在现有行绑定的测试中显式包含。

| 建议补充 | 责任部分 |
|---|---|
| grant 变化期间的固定作者与错误记录语义 | B、D |
| duplicate in-flight ID、notification 无副作用、嵌套重复字段 | A、B |
| writer panic、disk full、post-commit view failure | H |
| host 已运行时 `init`、中途重启、两配置首次授权竞态 | F、H |
| 无 root key 的 host 启动，server feature 运行 | C、F |
| 原设备丢失的 bootstrap 诊断 | F |
| snapshot decoded 上限和 staging reset | G |
| 超大单字段分页、`AmbiguousPath` 全候选 | F |
| reopen 两种 repair 模式和 limits raise resume | G、I |
| `recover rebuild-derived`、generation 变化 | H |
| Root unlock 联合峰值、anchor 超两秒报告 | I |
| 大量空 blob、百万 splice、连续大帧容量放大 | D、E、I |
| 完整生产 binary 不包含 hooks 的检查 | H、I |

这些不能因为 82 行已有明确数量而省略。R:28–48 和项目 `AGENTS.md:15–17` 要求 observable flow 与验收合同同步维护。

## 12.4 P7 的边界

P:554–575、D:69–73、P5:450–458 已确定：

| P6 | P7 |
|---|---|
| 真实进程和生产 auto-spawn | 完整 CLI catalog 与 `--json` |
| Raw IPC 的原始请求重发 | Durable CLI journal 重放 |
| IPC 故障和崩溃语义 | 用户改动原路径或输入文件后的恢复 |
| Shared wire fixtures | A4 CLI/IPC request、error parity |
| 固定版本 checkout 数据流 | 目标文件发布、覆盖和数据目录保护 |
| Host 的 bootstrap entry | CLI journal 与 rejected genesis recovery chain |
| Session、read、multipart、receipt | Draft 保存、重做、list、abandon 和完整用户流程 |

核对的 P7 共 22 行，M:4616–4921。

其中前四条正是 journal resend 的正常、commit 前、waiting、commit error 四种情况。P6 不应提前复制一套临时 journal 来制造通过证据。

但 `cli_spawn_race` 仍明确由 P6 负责。它要求 N 个实际的 CLI 进程共同走生产自动启动路径，不能用预启动 host 的 N 个 socket client 代替。

## 12.5 哪些工作可提前进行

| 任务 | 需要等待 P5 剩余命令吗 |
|---|---|
| JSON schema、strict decoder、基础 token 格式 | 否 |
| WebSocket handshake 和客户端状态机 | 否 |
| Endpoint、启动选举、readiness | 否 |
| Multipart 和资源 permit | 否 |
| Crash harness 与 peer credential fixtures | 否 |
| 默认作者接口和 `prepare` 修正 | 应尽早和 P5-6a 对齐 |
| Delivery 读取原语及事件分页设计 | 可提前设计和做独立验证 |
| 完整 command dispatch 和授权集成 | 是 |
| G19 使用真实跨 DAG undo | 是 |
| `whole` 的产品通过测试 | 等待 P5-7 的 diff limits 正式冻结 |
| 最终内存和延迟配置 | 是 |

D:81 仍规定正式 P6 在 P5 之后。上述提前工作是对技术依赖的判断，没有改变现有合并授权和阶段顺序。

**主要替代方案**是按 crate 切成 model、protocol、app 三个大块。它会使多处关键语义在最后集成时才暴露，尤其是 session、delivery 和 `next_base`。

**改变判断的条件**是 P5 最终 API 发生显著变化。届时调整模块依赖和分批顺序，继续按 observable flow 分配验收责任。

---

# 13. 签署文本中的矛盾、缺口和错误

以下分为实际合同冲突、实现偏差、需要补充的合同，以及已经由 errata 解决的旧文字。严重性是我对 P6 可实施性的判断。

## 13.1 必须先处理的合同冲突

### BLOCKER 1 — `ipc_locks_unsupported` 的字面条件无法由现有 S1 实现

**已核文本和源码。**

- M:4024–4036 要求在 **before any writable open** 拒绝。
- S1:32–38、682 要求以 read+write 打开实际数据文件，再对该 `FileBackend` 探测支持。
- L/lifecycle.rs:84–91、218、297–322 正是先取得读写 fd，随后调用 `try_lock_range`。
- S1:564 还用了容易被读作相同含义的表述。

排他写锁的探测需要能够支持相应操作的数据文件 fd。

当前设计能够保证：

> 支持性检查发生在任何 redb open、数据写入或 repair 之前。

它不能保证没有以写权限打开数据文件。

建议修正矩阵和 S1 的验收措辞，保留已签署的真实文件探测算法。验收同时比较文件内容和 backend 调用，独立验证没有引起写入。

---

### BLOCKER 2 — `InitDeviceChanged` 所需的旧 key 状态无法通过 S2 查询

**已核文本和源码。**

- P4b:144、154、326。
- S2:36、84、90、199。
- App/init.rs:424–435。

旧 key 不可用时，无法通过 possession proof 进入旧 namespace。若 host 自身也没有绑定该 key，现有方法没有获得原 status 的权限或参数。

建议选择允许 `status_unavailable`，或者批准专门的 bootstrap 查询能力。

---

### BLOCKER 3 — `next_base` 的宽版本要求缺少对应 wire 输出

**已核合同，存在明确的构造性风险，fixture 尚未执行。**

- S2:250、852–855、1112–1126、1147–1166。
- P5:277、452。
- M:4600–4611。

合同要求超过 524,287 个头的 next base 可以通过 host-issued ref 读取，但没有明确针对该版本的 RPC 或结果字段。

`request.status` 没有原始 command B，receipt 也没有持久化 result Frontier。

建议通过原 command 成功响应和其原字节重发返回独立 `next_base` reference metadata。

---

### HIGH 4 — 固定版本 page cursor 缺失大 Frontier 的恢复输入

**已核合同，属于信息不足。**

- S2:1057–1058、1118–1126、1141–1143。
- S1:431–434。
- M:4348–4360。

Fingerprint 只能验证集合，无法用于恢复集合。普通重启后 release 的 host ref 与 page cursor 的继续使用存在缺失的协议步骤。

建议明确内嵌小 F、重新提供大 F、重新注册、不可恢复时的错误及其优先级。

---

### HIGH 5 — 大字段分页缺少完整的请求和结果合同

**已核文本和源码。**

- S2:934–939、1057、1148–1157、1175、1236。
- P5:262。
- E/read.rs:143–186、433–476、558–747。

具体问题：

1. `tree.resolve` 在 §6 的 catalog 没有 continuation 参数，但 §7 要求 `AmbiguousPath` 带全部候选，可分页。
2. 单个 history row 的 parents、auth_deps、target list 或 payload 可超过消息限制。
3. `anchor.list` 的单个 Frontier、`identity.grants` 的单条 grant 也可能需要字段内部继续。
4. 协议必须能枚举宽 Frontier 的头，目前 §6 没有独立、明确的 heads paging 方法。
5. `branch.alias.list` 的名字本身没有明确的长度约束，可能大于一条 JSON 消息。

建议为分页统一定义 section、row、field、element 和 scalar offset，并给 `AmbiguousPath` 补充 continuation 形式。可以加入明确的 `frontier.page`，或将版本头分页作为所有 fixed-cut response 的标准组成部分。

---

## 13.2 已确认的实现偏差

### HIGH 6 — Engine `prepare` 动态重新绑定作者

- S2:65–71、96–106。
- P5:286–288。
- E/engine.rs:139–179。
- E/command/mod.rs:143–161。
- E/command/auth.rs:11–17。

已经在第 7 节给出三个直接反例。

这是 moving draft 的具体偏差，S2 的签署语义本身明确。

---

### HIGH 7 — 现有 subscription 无界，delivery API 不足以直接完成 P6

- S2:1088–1091。
- M:3752–3765。
- P5:591。
- E/events.rs:88–166。
- E/cache.rs:335–391、421–476。
- L/commits.rs:94–135、241–252。

当前实现存在无界队列和 eager event 工作，同时没有面向 protocol 的 ordered historical commit 获取接口。

P5 已承认这项交接。P6 必须修改 Engine 及 ledger 接口，无法只在 apps/deve 外层添加一个有界 channel 完成。

---

### HIGH 8 — 16 MiB 的 wire 限制不能推出 768 MB 的运行内存限制

- S2:127–139、955、981–996。
- P5:232–237、254、317。
- L/settlement.rs:388–409。
- L/commits.rs:316–344。
- `crates/deve-model/src/request/command.rs:576–596`。

空 blob、百万 splice、百万 admission 和全量树 diff 都是具体的放大路径。

这属于生产实现和资源合同尚未闭合，不能仅依靠 message limit 宣告完成。

---

### MEDIUM 9 — Current main 仍存在旧的 bootstrap 检查路径

- P4b:6–8。
- S2:1492。
- App/identity_store.rs:142–190。
- 草稿检出的 `apps/deve/src/identity_store.rs:142–163`。

main 仍使用 `identity_empty()` 和手写检查，草稿已经迁移到 `initialized()` 与 `settle_entry()`。

P6 按 P5 最终产品入口接入即可，不应维护两套代码。

---

## 13.3 需要在 P6 冻结的合同缺口

### HIGH 10 — Store 启动、停止和资源错误码不完整

- S2:1272–1308、1345、1500。
- P5:482、489、493。
- L/mod.rs:171–193。

`DerivedMissing` 已在 store 中存在，并且判断顺序已被批准，但仍未进入 S2 host startup code list。

此外，以下情况仍需确定稳定表现：

- Store I/O 故障。
- `StoreStopped`。
- 已经不允许可靠回复的 host failure。
- Startup readiness EOF 和 timeout。
- Unsafe runtime directory。
- Socket path 过长。
- Endpoint instance mismatch。
- Memory admission 和 queue saturation。
- 失效或损坏 token。

S2:1500 明确保留未记录错误在 P6 冻结，这恰好是制定完整 catalog 的时点。

---

### HIGH 11 — Scope 的支持范围超过现有 Engine 类型

- S2:1034–1037、1063–1066、1143、1163。
- E/read.rs:72–77。

S2 包含 document、tree、显式文档集合和 repository cut，当前 `Scope` 只有 document 和 tree。

不能由实现自行简化为只支持前两项。需要明确两种宽 scope 的内容、返回 Frontier、订阅边界、分页顺序和 admission。

---

### HIGH 12 — 超宽 host-issued Frontier 的物理极限

- S2:1071–1072、1120–1126。
- P5:452。
- A:90。

S2 一方面要求引用集合驻留在有界内存，一方面说持有有效 ref 时可以读取任意宽版本。

二者对已经成功发行的引用可以同时成立，但没有说明：

- 当单个集合本身超过整个缓存预算，host 应如何生成第一条响应。
- 在发行新引用时，哪些旧引用可被驱逐。
- 同一大集合能否被多个 ref 共享。
- 资源不足时应给什么错误。

建议明确资源失败独立于 `FrontierTooWide`。该错误只用于已经签署的客户端注册上限。

---

### MEDIUM 13 — `BindNotAllowed` 是否关闭连接

- S2:85–90。
- S2:587–589。
- S2:1286–1287。

§1.12 概述使用了“failed bind closes”这一较宽的描述。§1.2 和 §8 明确标出 `BadSessionProof` 关闭，`BindNotAllowed` 只有 error。

建议采用较具体的 §8：

- `BadSessionProof` 返回错误并关闭。
- `BindNotAllowed` 返回错误，连接保持原状态。
- 客户端请求绑定其他 key 时若收到任何失败，不在原会话上继续发起原意图的写入。

同时冻结非法 root bind 是否消费一次 bind 机会。

---

### MEDIUM 14 — Page、live token 本身无效时缺少错误名称

- S2:1034–1039、1057、1092、1301–1304。

已有 cursor 失效原因主要描述语义不再成立。

未知 token version、错误 MAC、损坏的二进制结构、换实例后使用 token，以及 page query 与原 token 不一致，没有完整映射。

建议给 `CursorInvalid`、`PageCursorInvalid` 分别补充 `InvalidToken`，并为 page 增加 `QueryMismatch`。或者统一将不能解析的 token 归入 `InvalidParams`。

需要明确区分向客户端指示「重新发送正确参数」和「重新取得版本」。

---

### MEDIUM 15 — Alias 名称的最大长度和分页语义

- S2:1204–1217。
- P5:482。

除 `main` 保留名之外，没有冻结 alias name 的普遍合法性规则。

在存在 16 MiB multipart write 时，仅规定单条 outbound message 2 MiB 并不足以保证任意合法 alias 能被列出、resolve 或回显。

owner 可以选择定义 alias 输入长度上限，或者保留现有输入范围并实现字段内部切分。前者改变既有合法输入集合，不能由 P6 擅自决定。

---

### MEDIUM 16 — `init` adopt 的 author read 不是简单的 `hello.author`

- P4b:163、234。
- S2:65–71、90、1481。

Adopt 需要报告本地设备是否已有 grant，以及假如它作为默认 host key 会绑定的作者。

当已有 host 使用另一把设备 key，`hello.author` 只代表原 host。`session.bind` 绑定另一个 key 又明确不给作者。

可用 `identity.grants` 在一个固定 cut 上读取目标设备的完整 grant 状态，再调用同一份纯作者推导逻辑。建议把该推导抽成 model/已有共享逻辑，保持只有一个 owner。

---

### MEDIUM 17 — D62 与 P4b 的 journal 交接范围

- P4b:429–431。
- P:519–535、570。
- P5:452–458。
- D:69–73。
- M:3906–3919、4616–4671。

P4b 的场景要求 A 冻结并 journal、B 抢先初始化、A 经 journal 恢复。

D62 已将真实 journal 重放移至 P7。

建议分层：

- P6 用冻结的原始请求、真实 host 和 `entry.submit` 验证 A/B 竞争。
- P7 加入实际 journal、恢复锁、进程重启和未重新签名的验证。
- `cli_spawn_race` 保持 P6。

---

### MEDIUM 18 — 全平台规则与矩阵 lane 不完全一致

- P:551。
- M:3752–3765、4008–4021。
- R:33、67–73、178–184。

P 要求每个测试运行在 macOS 和 Linux。

但 `ipc_subscriber_queue_bound` 是 `pr`，`ipc_host_tail_latency` 是 D40 external。

我的解释是：

- 所有功能 gate 都要有两平台实际运行证据，包括该 pr 行。
- D40 的单独观察受专门的运行环境合同控制。
- macOS 上可以运行对应的功能和延迟路径作为补充，但不能把它伪装成 D40 数据。

建议把这个解释写入 P6 spec。

---

### MEDIUM 19 — 同一提交的确认和事件顺序需要明确作用域

- A:102。
- S2:1012–1015、1074–1092。
- ADR24:75–85。
- P5:255–259。

A 中给出「确认 → 事件」的抽象顺序。但原提交者可能在 durable commit 后断开，其他订阅者仍须收到这个提交。

建议将这项顺序定义为 host 内部的成功处理和发布顺序。不能要求所有其他客户端必须等到原提交者在网络上真正收到 receipt 才能取得事件。

同一连接应通过一个发送 owner 保证已决定的消息顺序。不同连接没有接收时序保证。

---

## 13.4 已有 errata 解决的旧文字

这些事项无需重开设计。

| 旧文字 | 当前有效决定 |
|---|---|
| P:98、A:98 仍引用 `similar` | S2:1496 和 P5:665–667 已采用 diff v1 |
| S2:173、1251 表示状态判断通常 terminal | S2:1492 明确 row 4c 是例外 |
| S2:1482 以无 op、record、claim 判断 bootstrap | S2:1492 改为是否已有 `dag_log` row |
| S2:182–183、509、513 的部分 g1 duplicate 示例 | S2:1492 限定到 store 层，产品路径使用有依赖的 grant |
| S2:1127 给出约 32,000 个 anchor heads | S2:1491(g) 明确取决于实际 `auth_deps` 和 G9 编码 |
| S2:1123 的通用 branch containment | S2:1499 对 `identity.grants`、`anchor.list` 和 anchor read 给出细化 |
| S2 的历史 `committed_after` 表述 | S2:1497 固定为集合关系，不能解释为提交时间先后 |
| P6 原含真实 journal 的 crash 恢复 | P:531、570 和 D62 已划给 P7 |

---

# 14. 建议由 owner 作出的决定

我建议将真正需要 owner 选择的事项收敛到以下九项。其余如模块命名、队列内部表示、线程唤醒方式、测试 helper 布局，可以由实施者在已签边界内决定。

## O1. 无锁文件系统的验收措辞

**选项 A，推荐。** 保留 S1 的真实数据文件读写 fd 探测，将要求改为在任何 redb 打开、repair 或可能修改数据内容的操作之前拒绝。

**选项 B。** 坚持在任何 writable fd 打开前判断。需要给出平台上等价、可证明的实际数据文件锁探测方法，现有 S1 算法无法满足。

**建议批准 A。置信度 99%。**

---

## O2. 丢失原设备 key 后的 `init` 状态

**选项 A，推荐。** 保留 session namespace 规则，允许 `InitDeviceChanged` 报告经验证的 ActorId、Grant OpId 和 `status_unavailable`。

**选项 B。** 一个仅限本地 UID、只用于 bootstrap 的受限状态查询，可以跨指定 creating key 读取原初始化请求。

**选项 C。** 将普通 `request.status` 放宽到指定任意 creating key。

A 的权限边界最清晰，只需修订 P4b 的诊断合同。B 增加一种特殊能力。C 影响原有 namespace 约束和未来远程协议，不建议。

**建议批准 A。置信度 94%。**

---

## O3. `next_base` 的返回形式

**选项 A，推荐。** 原 command 的成功响应和原命令重发返回独立的 `next_base` metadata，包含 fingerprint、count、host-issued ref。

**选项 B。** 新增 `request.next_base`，客户端需要同时提供原始 command 的必要内容，可能再次涉及大输入。

**选项 C。** 将结果 Frontier 持久化进 receipt。

A 无需修改 primary record 格式，能实现 G19。C 会重新打开 S1、S2 的持久化合同。

**建议批准 A。置信度 96%。**

---

## O4. Page cursor 与大 Frontier 的跨重启恢复

**选项 A，推荐。** 小 F 内嵌，大 F 在 continuation 期间由客户端提供原集合或重新注册的 ref，无法再次命名时明确失效。

**选项 B。** 所有 page cursor 都只依赖进程内原集合，重启全部作废。

**选项 C。** 持久化大集合的恢复状态。

A 保留 history 与 delivery generation 独立的既有设计，也符合超宽 ref 可能失效的产品限制。B 会削弱已有 restore 合同。C 引入额外持久化状态。

**建议批准 A。置信度 92%。**

---

## O5. Token 密钥生命周期和无效 token 错误

**选项 A，推荐。** 用户级持久 32 字节独立 HMAC key，绑定实例，volatile handle 使用进程随机空间，补齐 `InvalidToken` 和 query mismatch 等错误。

**选项 B。** 每个 repository 单独持久化一份本地密钥，管理更复杂，但密钥损坏影响范围较小。

**选项 C。** 每次启动生成新密钥。

C 无法满足正常重启后的 live resume。A 和 B 都不需要 root key 或新 ledger 表。

**建议批准 A。置信度 95%。**

---

## O6. 资源耗尽的产品语义和 768 MB 的支持范围

**选项 A，推荐。** 固定工作负载目标，加有界的连接、解码、队列及缓存 admission。对合法但当前资源无法承受的请求提供非终态、未记录 `ResourceExhausted`，明确常驻状态无法容纳时的启动或停止行为。

**选项 B。** 承诺任意符合 S2 与规则 v1 的合法输入、任意规模仓库均能在 768 MB 内完成。

B 与当前常驻树、完整视图以及合法的超大操作集合存在根本困难，需要引入外存视图或重新设计多个算法，现阶段没有实现证据。

建议同时确认：

- 768 MB 的基本验收对象为单 host 加指定客户端负载。
- 默认一次 owner unlock 的联合验收必须成立。
- 多 host 和显式 `logN=18` 采用额外的资源条件。
- 不因内存压力改变 ledger 的合法性规则。

**建议批准 A。置信度 98%。** 本文的具体预算数值置信度约 65%，需要 P5-7 和 P6 成品证据调整。

---

## O7. 宽 Scope 和大字段的分页合同

**选项 A，推荐。** 实现 S2 全部 Scope，统一字段内部 continuation 和 heads 分页能力，给 `AmbiguousPath` 增加 continuation 形式。

**选项 B。** Phase 2 只支持 document、tree，显式文档集合和 repository cut 推迟。

B 需要正式修改 S2:1143 的支持范围，并说明后续阶段的依赖。

另需明确 alias name 的上限。我建议优先保留既有合法集合，完善分页。在 owner 希望限制 alias 长度时再通过明确的规范修订引入字段上限。

**建议批准 A。置信度 90%。**

---

## O8. 未记录错误的完整 catalog 和会话失败行为

**选项 A，推荐。**

- `BindNotAllowed` 返回错误，不自动关闭。
- `BadSessionProof` 返回错误并关闭。
- `write.begin` 封闭后续 bind。
- 补充 `DerivedMissing`、资源拒绝、启动和 endpoint、fatal、token 等稳定错误。
- 保留 `RequestConflict` 在 write 和 status 上的不同结果类型。
- 对无法可靠发送的 fatal 错误允许 EOF 恢复路径。

**选项 B。** 所有 bind 失败都关闭连接，将运行时错误统一折叠为 `StoreStopped`。

B 的实现较简单，但丢失原始诊断和 §8 中已经存在的错误区分。

**建议批准 A。置信度 93%。**

---

## O9. P6 关闭标准及平台例外的解释

**选项 A，推荐。**

- 当前 82 行全部保留。
- 功能 gate 均提供 macOS 和 Linux 证据。
- D40 的 external observation 使用专用环境。
- 增加遗漏的合同场景或绑定相应独立测试。
- 真实第二 UID 和无锁文件系统缺失时保持 `BLOCKED`。
- 真实 journal 与 rejected genesis recovery 继续归 P7。

**选项 B。** 只按现有 matrix lane 取得最少运行结果，未明确绑定的交接事项留到后续。

B 会遗漏已经签署的 P4b、P5 和 S1 交接内容，并产生关闭 P6 后仍然无法验证 bootstrap 和 recovery 的风险。

**建议批准 A。置信度 97%。**

---

**最终建议**：先确定 O1–O9 的合同边界，然后按 P6-A 至 P6-I 编写详细 spec。最先需要固定的代码接口是 `CommandSession`、成功发布后的 `DeliveryPosition`、有界的 `delivery_after/replay_page`，以及能够对真实 allocation 负责的资源 permit。

这四项一旦明确，WebSocket、进程管理、bootstrap 和后续 CLI 就可以围绕同一套仓库语义实现。现有 Q1、Q3、Q4、Q6、Q7、Q8、Q10 的总体决定都无需重开。

本次结论基于签署合同、当前两个检出的源码和指定上游源码。**没有运行 P6 成品、跨平台测试或性能测量，也没有证明建议的内存数字和 G19 构造已经通过验收。** 这些是详细 spec 应落实的验证任务。
