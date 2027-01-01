# Deve-Notebook 重建路线图

[目标架构与依据标记](architecture.md) · [决策索引](adr/README.md) · [工作项状态](work/README.md)

## 原则

- 每个阶段结束时都有能运行、能测试的东西；风险最高的部分最先做。
- 门槛是可执行的测试或命令，写在"验收门"里，不是文字检查。
- 文档随阶段逐步更新（见"文档轨道"）。【定 D17】
- 一次只推进一小块。【定 D16】
- **验收顺序**为 2 → 3 → 4 → 5 → 5b。各线可以并行开发。Phase 2 已验收。后续阶段的代码可以分部分进入 `main`，每部分先过自己的验收；阶段本身仍按这个次序验收。【定 D112、D149、D175】
- 6a 的证据分三级报告。库可独立验收，之后分别报告各平台壳和 Deve 全链。完整门等 Phase 3 的真实发布文件，远程模式等 Phase 5，历史回收等 5b。Deve 独立排期。【定 D57、D59】

## 阶段

### Phase 0 — 地基（已完成）

旧实现保存在 `legacy/v0`（`85e6554f1`），新工作区从算法骨架与轻量 CI 起步。见[重建决定](adr/0016-rebuild-on-a-new-core.md)（D18、D19）。

### Phase 1a — 纯算法内核（已通过）

参考解释器与优化回放通过一致性和收敛测试。Loro 仅在排序一致的历史上作对照（D28）。可选的 Lean 规格未做。见[执行记录](work/1a.md)。

### Phase 1b — 持久化原型与格式冻结（已完成）

[持久化原型](work/1b-b6.md)通过 spike 2，格式相关的 spike 5 用例已覆盖。[Op v1](adr/0025-op-v1.md) 冻结为规则版本 1（D42）。历史回收由 Phase 5b 验收。

### Phase 2 — 账本、单机引擎与 host 进程（已验收，2026-12-29，D175）

结果见[退出记录](work/2-p8.md)。两项缺口经所有者同意留着（D174）：测量（A–D、据此确定的两个数和九条 `engine_*` 行）按需另跑，不支持文件锁的文件系统没有实测。服务器投入使用前的门仍在 Phase 5（D157）。

- `deve-ledger`、`deve-core`：物化、锚点、分支、基本撤销、能力检查、命令接口 v1（单一类型化目录，手写适配器，D43）、事件。
- **host 进程**与本机 IPC；CLI 作为 host 的客户端（必要时自动拉起 host）。IPC 协议按“同一客户端协议、两种传输”设计，日后远程模式经 WebSocket 复用同一套命令、事件与错误码。【定 ADR 0024，D38】
- 身份：所有者根密钥、设备密钥登记、能力签发与吊销。
- CLI：`init`、文档创建/编辑/查看、历史、锚点、检出。
- 验收门：
  - A1：重发同一请求返回原确认且只落账一次；基线过期的写入不丢草稿（返回冲突或在新基线重做）；重命名后 `DocId` 不变；
  - A2：解析后目录被同路径新目录替换，旧删除命令不作用于新 `NodeId`；
  - A3：统计每次追加实际重新校验的历史 Op 数，它不随文档总历史增长；不同历史长度下的追加耗时只作观测记录；
  - A4：错误码在 CLI 与 IPC 两端一致（后续阶段扩展到 MCP、WS）。
- **可用**：无界面的单机笔记本，通过 CLI 使用。

### Phase 3 — Markdown 投影与外部编辑

- 待投影版本由 heads 与文件记录导出，随 Op 的事务一起变（D125）；后台投影；发布前保全磁盘分歧（architecture.md §6）；watcher + 周期重扫；基线锚定 diff 摄取（见[摄取规格](work/3-intake.md)，D125、D132、D151；spike 6：vim `backupcopy` 两种设置、VS Code）；同名与大小写碰撞的消歧投影；歧义外改存为可持久查看的候选分支（CLI 可列出与查看 diff）。
- 验收门：
  - A1：漏掉 watcher 通知、截断写、编辑器用旧缓冲回存、确认后立即杀进程——恢复后外部版本与应用内版本都能取回；投影失败后已确认编辑可恢复；
  - 编辑器在交换前一刻保存 `E`，交换完成、`E` 入账前杀进程：重启后 `E` 恰好入账一次，待发布版本 `N` 的作者不变；
  - 写盘后、推进记录前杀进程（期间无外部保存）：重启后不产生额外 Op；
  - 没有原子交换时走两次改名，其间出现的新文件不被覆盖；两种操作都没有的目录在绑定时拒绝（D120）；
  - A3：阻塞某文档的投影时，其他文档仍能提交；
  - 两个离线来源各建 `计划.md`，两种交付顺序都能读回两份正文；
  - host 运行期间，CLI 与真实文件保存交错，再重启 host，内容与作者正确。
  - ADR 0022 Consequences 中标为 Phase 3 的门，具体断言见该 ADR：
    - 任意合法 UTF-8 字节往返不变；
    - 只改换行的外改按摄取规格验证最小 CR/LF 增删、整段替换与暂停的边界；
    - 非 UTF-8 的新文件与已跟踪文件的各种情形，含本阶段自定的恢复状态与重启点；
    - 失去候选资格：`a.md` 改名为 `a.txt` 后再新建 `a.md`。
  - 按[验收行](work/3-rows.md)检查非 UTF-8 恢复、失去候选资格、首次发布前路径已被占用。
- **可用**：CLI + 用任意编辑器直接改 Markdown 文件，历史与作者都在账本里。

### Phase 4 — Agent 接口与审阅

- stdio MCP（连接 host）、CLI 补全、skill 文档；agent 凭据生命周期（签发、范围、期限、吊销）；提案分支、审阅、部分采纳与 adoption receipt；按作者撤销；跨文档的整段撤销作为一条签名记录；从选定版本开始、不跟随主线的分叉，以及分支之间的明确合入（D178）；Phase 3 的歧义候选并入审阅界面（CLI）。
- 验收门：
  - 前置：采纳收据随一个新规则版本引入（D33，`docs/work/adoption.md`；Op v1 中保留但无效），先有模型检查与审查，再跑 spike 4；
  - spike 4，用两份独立存储模拟两台设备：agent 写两段，只采纳第二段 → 人改一字 → 全量合并原提案 → 另一"设备"撤销 agent 事务；内容只出现一次、人的修改仍在、原作者与批准者可区分；
  - spike 4 另加五个场景（D96，细节见 `docs/work/adoption.md`）：拒绝一次插入、一次删除、一次替换各自的一半，再全量合并并撤销；在保留段的段首也改字；拒绝先到而收据未到；两位审阅者选择相反；没有 `ADOPT` 的人恢复被拒部分，或撤销 agent 自己的删除，都被拒绝；
  - 人和 agent 基于同一 Frontier 写入，重叠时 agent 收到新基线并重做；
  - MCP 会话保持期间，CLI 审阅与真实文件保存同时进行；
  - A4：错误码在 CLI、IPC、MCP 一致。
- **可用**：第一个日常可用的里程碑——Claude Code / Codex 通过 MCP 在提案分支上写，人用 CLI 审阅合并，文件可用任意编辑器改。在这之前先有 MCP 的第一版：agent 写主线，署自己的名【定 D150】。

### Phase 5 — 服务器、同步与部署

- `deve serve`：客户端 API（WS/HTTP）、HTTP MCP（按 MCP 授权规范）、同步端点；peer 协议（heads + Bloom、按缺失哈希分页续传；规格 `docs/work/5-sync.md` 与 `5-sync-authority.md`，D153 签字）；服务器作为一直在线的 peer；Docker Compose；数据卷之外的一致备份。
- 导出仓库的全部操作，按顺序，不装 Deve 也能读（`docs/work/2-p8.md`，G4）。【定 D117】
- 只读 Web 视图推迟到 Phase 7；在那之前浏览器里看不到笔记。【定 D154】
- 每台设备一个进程管自己的全部仓库，服务器和个人电脑一样；空闲仓库释放缓存，具体开关时机待定；部署与备份逐个仓库处理（ADR 0029，`docs/work/5.md`）。【定 D169、D171】
- 分享以仓库为单位；每台设备可以单独关掉某个仓库的连接，以后再打开并补齐；要永久停止就撤销对方的授权。【定 D170】
- 附件（图片等非 `.md` 文件）的同步：账本之外的内置模块，两台设备能同步正文之后做，先写短规格与 ADR；压缩、图床等增强留给插件。【定 D160】
- 验收门：
  - A5：单一来源超过 16,384 条、16 MiB，中途断开后续传，按缺失哈希精确补齐；构造 Bloom 假阳性，确认被误判为已有的操作仍被补齐；纯局域网（静态 peer 列表）与仅经服务器中继两种拓扑都收敛，heads 与原作者一致；
  - spike 5 其余部分：同号异文、缺父、乱序下诚实节点接纳相同集合，缺失依赖在重启后继续补齐；
  - spike 4 的部分采纳与跨设备撤销场景经真实同步重跑，逐步核对正文、原作者与批准者；
  - 从部署网络之外经 HTTPS 反向代理：已授权访问成功、未授权被拒、MCP 令牌越权被拒；
  - A4：错误码在 CLI、IPC、MCP、WS 一致；
  - host 启动规则：先由 CLI 拉起 host，再启动 `deve serve`，得到显式移交或可操作的占用错误；
  - A1：从数据卷之外的备份恢复到空目录，核对 ID、签名历史、锚点、adoption receipt 与未决候选；恢复后重发一个已确认的请求，返回原确认且不重复落账；
  - A6：512 MB 限制下（D104）完整服务的冷启动、长历史打开、连续编辑、追赶期间 P50/P99 与峰值 RSS，记录负载参数。
  - 投入使用之前：大量导入期间按键到答复的 p95 不超过 16 ms，或由所有者重新决定（D137 (3)，Phase 2 记录为未达标）；定下加载历史的工作上限（D114 (3)、D137 (7)）。
  - A1 的空目录恢复同时核对尚未丢弃的非 UTF-8 版本（ADR 0022）。
- **可用**：服务器部署 + 多设备同步 + agent。

### Phase 5b — 在本机手动删除旧历史

- 一台设备删掉自己存的一篇文档 x 版之前的历史（D162、D164、D166、D167，ADR 0028）。规格 `docs/work/5b-cut.md`；不改操作格式，不需要新的规则版本；规格与两台设备之间要多传的三样东西的字节已签字，可以写代码，验收后再冻结（D168、D184）。它仍是首次发布前的门（D31）。
- 存储 schema 1 → 2：加上起点和保留的事实，离线迁移，不改任何签名字节（D86）。D86 原定的按段分组是为归档准备的，是否还需要随实现定。
- 每把密钥“我已有这一段”的签名说明；会面时先比较各自的起点；把写在起点之前的编辑连同所需历史一起交出；从别的设备取回已删的历史；本机上给 agent 的开关；超过上限的提醒；默认关闭的自动删一半。
- 验收门：删过历史的档与完整档跑相同的后续操作，正文、树、作者、撤销结果逐步相同，任意两次写入之间崩溃也一样；各设备起点不同，任意次序同步后结果仍相同；一台设备长期离线后带着旧编辑回来，精确合并；被移除再授权回来的，旧编辑或被收下，或在它那里显示为未送出，不丢失；agent 与自动设置停在最早的命名版本。

### 并行线

跨线接口先写明，经评审和接受后再据此实现。各线分别负责自己的 crate、规格和验收行（D112）。
[文件投影](work/3.md)、[本机 MCP](work/4-mcp.md)、[同步](work/5.md)、[编辑器、渲染和客户端](work/6a.md)与 [macOS 桌面壳](work/6b.md)可并行开发（D149、D150、D152、D153）。Phase 2 已验收（D175），各部分过了自己的验收就可以合进 `main`。组字接口仍等输入探针。

### 输入探针（6a 固定组字接口之前）

D68：探针记录各平台输入法实际发来的调用，作为组字接口的设计输入，不测性能；延迟只在 6a 验收时对 Deve 自己的编辑器测一次。

- **桌面**：在 StickyMD 上实测真实拼音组字、候选窗位置、10 万字文档的事件到上屏延迟；Windows 与 Linux 各留一份实测记录。D64 起先把这些问题对照 StickyMD 已有的证据汇总一遍（它已在 Windows 上自动化测了微软拼音与微信输入法，在 macOS 上测了系统拼音与微信输入法），只补空缺。第一步的对照见 `docs/research/2026-12-17-desktop-probe/`；第二步范围见 D65：Linux 以 Wayland 为必测，原生 X11 只调查；组字期间的远端修改归 6a 的接口设计；先做 Mac 上的各项。Mac 的第二步止于彩排（D68）：虚拟机可达、权限齐全、三个场景彩排通过，没有跑延迟实测，见 `experiments/ui-spike/results/RESULTS.md`。
- **浏览器**：隐藏 textarea 组字桥——候选提交、取消、emoji 前后的选区、组字期间的远端插入。
- **Android**：在所有者真机上安装签名 APK，记录 Gboard 拼音（26 键、9 键）与搜狗的 `InputConnection` 调用序列；验证 ART 接受全 native 方法的 dex；据此定 dex 版本与最低 API。
- **iPad**（D58）：在 iPad 真机上记录系统拼音（屏幕键盘与外接键盘）和第三方输入法经 `UITextInput` 的调用序列与候选窗位置；验证 winit 在 iPadOS 上能否送出组字事件、自绘栈能否运行；据此定 iOS 壳的输入桥、是否需要自写 Swift 或 Objective-C 源码，以及最低系统版本。同一次真机工作里试引擎（D111）：打开账本后挂起、杀进程、锁屏，看账本锁与文件保护是否导致进程被终止，记录峰值内存与重新打开的耗时。

### Phase 6 — 编辑器内核与桌面客户端（自绘）

- 界面参考稿（Penpot 导出与界面清单）：`docs/research/2026-11-ui-reference/`。
- 实时渲染 spike 已在阶段 B 结束，延迟按下列 6a 门槛验收（D66、D68）。
- 6a `deve-editor` + `deve-render`：组字协议、选区、撤销接线、Markdown 与 RaTeX 渲染（含 `\(…\)`、`\[…\]`，以及移植自 StickyMD 的一键转 `$` 命令【定 D21】；按 ADR 0021、0022 逐项移植）；编辑模式以实时渲染为默认和首要模式，源码、分屏、预览为次要模式，预览不可编辑【定 D141】；起点行为继承旧版 Hybrid Decoration（ADR 0021）；表格默认只有光标所在单元格显示源码，可设为整表；伴随预览按极短间隔合并更新，间隔在 6a 定【定 D82，ADR 0021】。`deve-editor`、`deve-render` 可被外部宿主直接链接，依赖树里没有 `deve-core`、`deve-ledger`、`redb`【定 D57，ADR 0026】。多行多列分页视图：断页与页面几何在 `deve-render`【定 D60，ADR 0021】。
- 6b 桌面壳：macOS 优先。Windows 先做 host 部分的设计和输入法试验（D183），壳等 Mac 版定型（D165，TSF 有缺口），Linux（先 Wayland，X11 XIM 较脆弱）；目录树、文档的标题目录（D122）、审阅界面。macOS 版已有保留文字面板、VoiceOver 接口、按需加载网络图片、文件夹拖放与本地应用包。仍待完成正文内组字（6b-6）、图标选择、虚拟机可见窗口验收及真人试用，详见 [6b](work/6b.md)。
- 仓库的显示名：只属于本机，不同步，可导入、导出（`docs/work/2-p8.md`，G1；ADR 0013）。【定 D117】
- 从本机移除一个仓库的命令，不动用户的文件；在此之前由 host 指南说明该删哪些目录（G2）。【定 D117】
- 复制文档（G3）。【定 D117】
- 投影方言以 ADR 0022 为准：生成集 G、识别集 R、可见性与激活规则。等号行合并的规则在移植时定义（该 ADR §6）。
- 验收门：先由 CLI 拉起 host 再开桌面应用，桌面作为客户端连接；每个已支持平台上真实拼音组字通过（实时渲染模式下也要通过）；10 万字文档在实时渲染与源码两种模式下打字与滚动 p99 ≤ 16.7 ms；应用内 RaTeX 正确渲染测试公式集（以 LaTeX 为参考，起点是 `docs/research/2026-12-21-math-coverage/`【定 D87】）；ADR 0022 Consequences 中标为 Phase 6a 的门：
  - 规范符合性：基础配置 652 例，产品配置 646 例官方结果加 6 例固定结果；
  - 视图用例与远程请求；
  - Enter 规则；
  - 语法命令与定界符转换。
- Windows 上的 Markdown 文件夹（6b，D125 从 Phase 3 移来）：`ReplaceFileW` 返回 1177（原文件已改名、新文件仍在原名）时可恢复。
- 可嵌入边界（ADR 0026）：外部渲染宿主夹具的 `cargo tree` 不含 `deve-core`、`deve-ledger`、`redb`；两个内存宿主重放同一串输入（其中一个拒绝写入）。
- 分页视图（ADR 0021，D60）：6a 用差分测试验断页规则，10 万字文档在分页视图下打字与滚动 p99 ≤ 16.7 ms；6b、7、8 各壳验改列数、跳页、平移、缩放与导出。
- 远程模式（【定 ADR 0024，D38】）：桌面不启动本地 host，经 WS 连服务器。验收门的逐步脚本见 `docs/work/remote-mode-gates.md`，要点如下：
  - 编辑带本机设备签名与正确作者；
  - 远程窗口及其子进程不启动 host、不开账本，只写待发队列及其控制元数据；
  - 重发按 A1 只落账一次，复合命令只凭整条命令的终局回执出队，备份恢复点前后分别验证；
  - 杀进程与写失败按 D26（经 D30 收窄）处理，未发送文字始终可见；
  - 断线时的组字、A4 错误码一致、协议版本与授权拒绝；
  - 订阅不漏不重，对账给出“已含于快照、已提交但不在快照闭包内（D56 勘误：集合关系，不是时间先后）、未知”三种回答，快照重组有上限；
  - 吊销后未发的旧编辑留在设备上，重新授权后才能交付。再按 Op 的因果过去判定，与吊销并发的 Op 可被接受，吊销在因果过去中的被拒，被拒前展示可恢复材料（D163）；
  - 登记会话只读、挑战不可重放、授予可从账本单独重放；
  - 模式切换有交接点；
  - 与完整模式比较峰值 RSS 与磁盘。
- **可用**：桌面应用，经本机 host 与服务器同步；或以远程模式只连服务器。

### Phase 7 — 浏览器编辑

- 依浏览器探针结果定 O2；O8（浏览器签名方式）在本阶段前定稿。最小的浏览器编辑纵向流程可与 Phase 6 并行。【议】
- 验收门：真实浏览器经外网完成编辑、断线重连、读回，Op 作者正确。首次对外暴露前，跑 ADR 0022 的四组门：远程请求、安全视图、激活与源码揭示（自 Phase 5 移来，D154）。
- **可用**：外网浏览器可编辑。

### Phase 8 — Android 与 iOS/iPadOS

- dex 输入法桥、纯 Rust APK 打包（或经评估后的退路）、Android 壳。
- iOS/iPadOS 壳（D58、D111）：与 Android 同期交付，首版就在 App 进程内运行完整引擎（iOS 不允许常驻 host 进程），远程模式按仓库可选。输入桥与壳的形态按 iPad 探针的结果定。验收门：iPad 真机上系统拼音组字通过；完整模式不连服务器也能编辑、关闭再打开后历史与作者正确，并与服务器同步；编辑途中被挂起、被系统终止或设备锁定后重新打开，已确认的编辑都在，每个请求只落账一次；从旧的系统备份恢复后，设备不会在旧的 Op 链上继续签名；远程模式通过 Phase 6 的同一组远程验收，双模式平台的行也包括在内；另加 iOS 专项：密钥的保存方式与真机签验、备份排除、被系统终止后补发且只落账一次（脚本见 `docs/work/remote-mode-gates.md`）。
- 验收门：所有者真机上 Gboard 与搜狗拼音组字通过；与服务器同步；远程模式（【定 ADR 0024，D38】）通过 Phase 6 的同一组远程验收，另加：后台进程被系统回收后，待发队列在下次启动时补发且只落账一次；设备密钥在所有者真机与最低支持配置上生成、重启后取回、签名并由 host 验签，并记录功能版本、provider 与安全级别；恢复旧的系统备份不会带回待发队列及其旁路文件（脚本见 `docs/work/remote-mode-gates.md`）。

### Phase 9 — 扩展

- AI chat 插件、Git 桥（导入、导出、镜像）、搜索索引、局域网发现（mDNS）、Windows TSF。
- 验收门：插件以自己的 Actor 在提案分支上写入并可被审阅；Git 镜像失败不影响账本回放与导出重试。

## 旧代码复用

旧代码不整体搬运。需要时从 `legacy/v0` 读取（`git show legacy/v0:<路径>`），把逻辑移植进新 crate 并补上测试；旧测试的场景可直接改写成新验收门。

| 旧路径（`legacy/v0`） | 可复用的内容 | 预计阶段 |
|---|---|---|
| `crates/core/src/sync/watcher/`、`crates/core/src/watcher_ignore.rs`、`crates/core/tests/watcher_rename_pairing.rs`、`watcher_platform_fs.rs`、`watcher_internal_ignore.rs`、`tools/patches/notify/8.2.0-windows-overflow-rescan.patch` | 各编辑器的保存方式、重命名配对、忽略规则、Windows 通知溢出后的重扫 | 3 |
| `crates/core/src/ledger/ops/write_generated.rs`、`apps/cli/src/server/tests/edit/edit_idempotency_test.rs` | 事务内的幂等去重键与对应测试场景 | 2 |
| `crates/core/src/utils/path.rs` | 跨平台路径规范化 | 2–3 |
| `crates/core/src/security/auth/` | Argon2 口令校验、会话、生产模式缺配置即拒绝启动 | 5 |
| `crates/core/src/config/` | 配置加载、低配预设 | 5 |
| `apps/web/src/i18n/` | 中英文界面文案 | 6 |
| `crates/core/src/sync/projection_io.rs` | 反面参照：直接覆盖写盘（新设计改为原子交换） | 3 |

不复用：账本、同步、Source Control、Remote Import、Leptos 前端、Tauri 壳——它们依附的架构已经改变。

## 文档轨道

决定 2（D43）保留架构、路线图、ADR 与研究记录。按模块把旧计划改写成 `docs/design/` 下的短文档，功能与用例由验收测试和简短用户指南接手。Phase 2 的规格在 `docs/work/`，退出时完成 [core.md](design/core.md)。新设计文档落地时应补 CI 链接检查。

下表列出各阶段的替代目标。旧行为以 [P8 映射](work/2-p8.md)为准（D117）。在替代文档或测试落地的同一批提交中更新或标注退役。没有新测试覆盖的行为，删除文档前须经所有者批准（D172）。

| 旧路径 | 阶段 | 去向 |
|---|---|---|
| `plan/00_engineering_constitution`、`02_positioning`、`17_tech_stack`、`deve-note plan.md`；`features/02_positioning`、`14_tech_stack`、`deve-note features.md`；`acceptance-cases/02_positioning` | 0 | 由 `architecture.md`、ADR 取代 |
| `overview/`、`registry/`、`tasks/`、`coverage-matrix.md`、`acceptance-matrix.md`、`features/operation-coverage.md`、`features/operations/00_schema.md`、`features/operations/remote_*`（Remote Import / Remote Projection 在新架构中不存在）、`acceptance-cases/00_index`、`14_operation_flow_refs`、`15_settings_operation_refs`、各目录 `AGENTS.md` | 0 起逐行 | `overview/`、`tasks/`、各目录 `AGENTS.md` 随治理更换退役；`registry/`、各矩阵与覆盖索引逐行退役：某行的行为被新测试接手时删除该行，未接手的行保留到对应阶段（如 `flow.ai.chat` 留到 Phase 9）；Remote Import / Projection 相关行直接退役 |
| `report/` | 0 | 作为历史证据保留或移入 git 历史（决定 2） |
| `plan/01_terminology`；`features/01_terminology`；`acceptance-cases/01_terminology` | 1a | `architecture.md` §3 概念表 |
| `plan/05_diff_logic`、`03_storage/authority`、`03_storage/index`；`features/07_diff_logic`；`acceptance-cases/04_diff` | 1b | design 层 `crdt.md`、`ledger.md` |
| `plan/04_repository`、`20_operations_catalog`、`22_reliability_observability`（账本与恢复部分）；`features/06_repository`、`04_storage`、`operations/repo_*`、`operations/cli_*`（`cli_server_runtime` 除外）、`operations/doc_*`；`acceptance-cases/07_storage_repo` | 2 | design 层 `core.md`；命令目录；验收门测试 |
| `plan/03_storage/projection`、`watcher`、`repair`；`06_backup`（投影部分）；`operations/external_*` | 3 | design 层 `projection.md` |
| `plan/16_ai_agent`、`12_source_control_ui`（审阅语义；其余交互退役）、`14_commands`（命令部分）；`features/10_ai_agent`、`12_commands`、`operations/sc_*`、`operations/trusted_*`、`operations/command_*`；`acceptance-cases/11_commands_settings`（命令部分）；`reference/source-control/` | 4 | design 层 `agents.md`、`review.md`；skill 文档 |
| `plan/07_network`、`08_auth`、`23_threat_model`、`06_backup`（其余）、`18_release`（服务器、Docker 与 CLI 分发；桌面、Web、Android 分发分别在 6、7、8）、`21_perf_budget`、`22_reliability_observability`（运维与遥测）、`09_web_thin_client_ledger`（退役）；`dev-runbook.md`；`features/05_network`、`09_auth`、`15_release`（服务器与 Docker 部分；桌面、Android 打包与签名部分分别保留到 Phase 6、8）、`16_web_thin_client_ledger`、`operations/cli_server_runtime`、`net_*`、`auth_*`、`release_*`（同上按平台）、`tech_*`；`acceptance-cases/06_network`、`08_auth`、`12_tech_release`（同上按平台） | 5 | design 层 `sync.md`、`deploy.md`；运维手册 |
| `plan/10_rendering`、`11_ui_design/02_desktop`、`18_release`（桌面分发）、`11_ui_design/index`、`13_i18n`、`15_settings`、`14_commands`（界面部分）；`features/03_rendering`、`08_ui_design*`（桌面）、`11_i18n`、`13_settings`、`operations/rendering_*`、`settings_*`、`i18n_*`、`locale_*`、`ui_*`；`acceptance-cases/03_rendering`、`05_ui`、`09_i18n`、`11_commands_settings`（设置部分） | 6 | design 层 `editor.md`、`ui.md`；用户指南 |
| `plan/11_ui_design/01_web`、`18_release`（Web 部分）；`features/08_ui_design_01_web` | 7 | design 层 `web.md` |
| `plan/11_ui_design/03_mobile`、`18_release`（Android 与 iOS 部分；iOS 行由 D58 从退役改为留到本阶段）；`features/08_ui_design_03_mobile`；`acceptance-cases/13_ui_mobile_chat_regression`（移动壳部分）、`17_mobile_surface_switcher` | 8 | design 层 `android.md`、`ios.md` |
| `plan/19_plugins`、`plan/plugins/`、`ai-chat-streaming.md`；`features/17_plugins`、`operations/plugin_*`、`operations/ai_*`、`operations/search_*`；`acceptance-cases/10_plugins`、`16_search`、`13_ui_mobile_chat_regression`（chat 部分） | 9 | design 层 `plugins.md`、`search.md` |

重建流程的测试绑定维护于 `docs/acceptance/flows.toml`（D61、D64）。替代旧行时登记旧 ID、替代范围及执行证据；后移行保留至指定阶段。

## 迭代流程（agent 自迭代）【定 D19】

- **Work item**：目标、所属阶段、验收命令、改动边界、需要更新的文档。
- 测试、跨模型审查和所有者批准范围以 [AGENTS.md](../AGENTS.md) 为准。审查由另一模型家族 antigravity（Gemini）承担（D172）。
- **棘轮**：概念表受控增长；每个 crate 的依赖数记录在案；Op 格式带版本号。
- **文档**：架构文档保持短；阶段结束时更新本路线图与文档轨道表。

## 需要所有者决定的事项（按影响排序）

- Phase 7 前确定浏览器形态与签名方式（O2、O8）。
- L2、L3、L5 尚未确定的部分见[架构 §11](architecture.md#11-未决问题)。首版 MCP 按 D150 执行。
