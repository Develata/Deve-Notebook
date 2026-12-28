> 历史记录。现行范围与状态见 [work/2-s1.md](../work/2-s1.md)。

# P2d-3: the Opus reviews
Each review is a fresh Opus reviewer (general-purpose, `model: opus`) on a neutral bundle, read-only. The texts are as written (in Chinese); paths under the home directory are shown as `~`. Bundle paths under `/tmp` and the scratchpad are not kept.

---

## P2d-3a (`7d3e44c92`): Opus review

**结论：有一个 BLOCKER，不涉及 D44，但会把一个 harness 自身的开销算进两个 headline 观测值，应在唯一一次 official run 之前修掉。** 我没有找到能让无效 run 通过、或把 D44 归错段的缺陷。`deve-ledger` 的改动全部只在 measurement 构建里生效。下面每条都标明：读代码看到的（observed）、据此推断的（inferred）、未核实的（unverified）。

流程说明：
- 我按 brief 直接做了审查。charter 文件把这个 agent 写成"转交 Codex 的信使"，但 brief 只借用它的标准和格式，所以我没有启动 Codex。
- 我没有运行 cargo。
- 我在 grep 和 `sed -n 334,470p` 时意外看到了 P2d-0、P2d-1 的 Implementation record，以及 P2d-2 记录的第 512 行（"Observation::check scans all of pending_frames … P2d-3 must count it or keep it outside"）。除此之外没有读 Implementation record。

## BLOCKER

**B1. 导入结束时，writer 线程上跑了一次完整的冷回放。它污染了 D41 的尾部、VmHWM，以及 import 完成时刻。**
- **位置**：`crates/deve-proto-bench/src/spike2/production/writer.rs:246-268`。
- **B6 原来怎么做（observed）**：`writer.rs:550-570` 的 `finish_import` 只对常驻副本调用 `visible()`，耗时约 37 ms。
- **现在怎么做（observed）**：`store.metrics_reader().text(doc)` 对整个导入文档做一次 trusted 冷回放（最大约 26 万 op），而且是在 writer 线程上跑。
- **诊断数据（observed，docker 诊断 run）**：
  - 这一步 p50 432 ms，最大 1.54 s（automerge-paper）。
  - 按键最大延迟 787 ms，`keystroke_writer_queue` 最大 785 ms；C1 收尾的 `finish_ns` 是 903 ms，两者吻合。
  - 整个 run 的最大 RSS 采样（371.9 MB）和最大 heap 采样（242 MB）都出现在 t=265.02 s，正好落在 automerge-paper 收尾期间（`completed_s` 265.08）。
- **后果**：
  - 一个仅用于校验的回放挡住了交互队列。它被计入按键区间和 `keystroke_during_import` 组，p99 和 max 已经被污染。p95 大约只受 0.2% 的样本影响（inferred）。
  - 整个 run 的 VmHWM 和 `merge_peak_added_bytes` 很可能就是由这个 harness 额外副本定下的（inferred）。
  - 导入的 `done` 时刻因此推迟，`ir.writer_ns` 也虚增。
  - 这项被标成 `materialize_import_final`，但它和 B6 的同名项不可比。
- **为什么必须先修**：真正的 host 在 P2d 里没有 view replica，不会做这件事。F14 规定 run 只跑一次，事后修就要重跑。
- **修复**：把 oracle 校验挪出 writer，可以放到 reader 线程（`MetricsReader` 是 `Send + Sync`），或者放到 run 结束后在最终 snapshot 上做。B6 的 `import_final` 物化计时如果保留，要单独命名。
- **相关的桩值（observed）**：`live_after_evict = live_before_evict`（`writer.rs:263-264`）是个桩值，看起来却像真测出来的。

## SHOULD_FIX

**S1. 导入 slice 多了一种 B6 没有的切分点。**
- `writer.rs:128-147` 只在 `pending` 为空时才补货（一次最多 64 KiB / 256 帧）。`deliver_slice` 拿到的永远只是 `pending` 的余量。
- 所以每批预取的最后一个 slice，切点是预取边界，而不是 4 ms 或 64 KiB 规则。B6（`writer.rs:378-390`）是直接从队列取帧的。
- 影响：导入的 commit 和 fsync 次数变多，吞吐下降，M4 的逐 slice 数据部分是 harness 造成的。从 percentile 估不出量级（均值约 53，p50 是 56），这一点未核实。
- 修复：每个 slice 之前把 `pending` 补满到切分上限，或者直接从队列送帧。

**S2. 有约束力的 D44 算术没有任何测试。**
- `report.rs:28-41` 的 `Cost::push` 和 `maximum`、`committed_cut` 里的分段归属（`report.rs:300-348`）、`within_d44_bounds` 和 `exceeds_4x`（`report.rs:377-386`）都没被测试调用过。
- `p2d3_committed_cut_reconciles_reach_bytes_with_final_tables`（`tests.rs:294-330`）自己重新累加 `index_op`，不经过 `committed_cut`。
- 因此把 64 改成 32、24 和 36 互换、warm-up 和 window 归错、`<=` 改成 `<`，这些变异全部能通过现有 3 个测试。
- 逐项读下来，当前算术是对的（observed）：
  - L+R 合计 `64 + 24l + 36b` 正确。
  - window 段可以复算：64·2513 + 24·1066 + 36·5122 = 370,808。
  - 各段 op 数之和等于 1,081,563。

**S3. 负控没有走真实的对账路径。**
- `tests.rs:183` 直接调用 `check_requests`。`collect` → `load_incomplete` → `correctness.passed` → `validity: invalid` 这条接线没有测试。比如 `collect` 漏掉 `failures.extend(errors)`，所有测试照样通过。
- `check_requests` 里只有 "missing" 分支被测到。"extra or repeated" 和 "misattributed" 两个分支没有测试。
- 现在的接线读下来是对的（`harness.rs:2478`、`:2639`），诊断里那次意外的 blocked import 也确实走到了 invalid。

**S4. `replica_budget` 不在计划参数检查里。**
- `plan_parameters`（`harness.rs:871`）对 production 接受任意值。`P2D_REPLICA_BUDGET`（`run-spike2-ledger.sh:124`）可以在 official run 里随便设，结果仍然 eligible。
- 默认值 512 MiB（`harness.rs:839`）并没有写在 contract 里。
- 这个预算直接决定按键是否需要冷载 hot 文档，也就是决定 D41 观测值。建议像 text budget 那样，在 official run 前冻结并加入检查。

**S5. 报告里有不少看起来像测量值、其实是 0 或 null 的字段。**
- `ops_by_class.import_op = 0`，`import_op_whole_run = null`。production writer 从不对 import 调用 `record`。
- 我确认过没有任何有效性检查读这个组（`harness.rs:2299-2323` 只做报告）。导入的完整性由三处保证：`admitted_matches_frames`、oracle，以及 committed cut 的 per-import 帧数。
- 但 B6 把 import 作为单独一组报告，现在这里写 0，而实际导入了 611,735 个 op。
- 其他同类字段：`validator.past_walks` 和 `walks_*` 恒为 0（production 从不赋值，`correctness.passed` 里的 `past_walks == 0` 检查也就成了空检查）；`keystroke_verify` 为 0；`writer_cold_loads` 为 0；`fsync_share` 为 null；apply 和 commit 的拆分丢失。
- 修复：这些字段写成 null 或 "not measured"。

## NIT

- **N1.** 4 ms 计时起点前移到开事务之前（`metrics.rs:202`），这是对的，但没有测试锁住。P3 用的是注入时钟，计时器挪回闭包内照样能通过。
- **N2.** 开局的"rope 等于冷回放"有一半是同义反复（`worker.rs:543`），rope 本身就是由那段文本构造的。真正起作用的是与 setup meta 比较 chars 和 bytes，加上 DB digest 固定。结尾那项（`worker.rs:949`）的 `round_trip` 和 `viewer_at_end` 是同一个值。
- **N3.** `measure_index_op` 的公式（`reach/disk.rs`）没有计入 `reach_L_revoke` 的行（40+9 字节）。本 workload 里这类行为 0。即使出现，总量对账也会失败，属于 fail closed。
- **N4.** 报告里的 `redb_cache_bytes` 和 `text_budget` 是硬编码数字（`report.rs:230-231`），不是从 store 读出来的。目前与 `lifecycle.rs:22` 一致。

## 逐题回答

**1. 边界：通过。**
- `mod metrics` 在 `store/mod.rs:16` 受 `store-metrics` 门控；`measure_index_op` 及其 re-export 同样门控；导出也受门控；`deve-ledger` 的 Cargo.toml 没有改动。
- 非 metrics 构建的行为、存储字节和应答都不会变。命令 06、07、15 支持这一点。

**2. 有效性：基本通过。**
- B6 原有的检查仍在：`keystroke_identity`、`plan_against`、各类计数、oracle、导入调度检查。在它们之上，加了以 store 计数为准的几项：`states == [setup+admitted,0,0,0]`、请求数、持久 receipt 的 digest、节点分配顺序。
- 丢弃、重复、错配三种情况都能被抓到：重复 settle 会得到 `new: false` → 中止；请求丢失 → missing；class、scheduled、signer 不符 → misattributed。
- 计划由 launcher 在 spawn 之前，仅凭 seed 和 schedule 算出（`plan_digest`），不依赖 writer 做了什么。它与生成器共用 `person_plan` 和 `agent_plan`，这正是 contract 要求的"from the schedules"。
- 计划绑定的是身份，不是内容。
- 负控测的是真实的 `check_requests`，但没有走 `collect` 之后的链路（见 S3）。

**3. D44：按规格计算，各段正确。**
- 行布局我逐项核对过：op 行 51（root 存在时 +8）；每个 leaf 34（26 字节节点行 + 8 字节 owner memo，并且每个 leaf 都恰有一个 owner，见 `trie.rs:142`、`:395`）；每个 branch 43；每条 chain 17。这些与 P2b 的 `scale.rs:45-50` 一致。
- 与最终表的对账是可靠的：要求节点按 postorder 连续，节点表行数等于 `next`，逻辑字节总量相等。
- duplicate、rejected、waiting 都会让 run 中止，所以分母天然不含它们。没有任何测试走过非零的情况。

**4. 区间：通过。**
- 区间从 `m.scheduled` 到最后一次 rope apply（`writer.rs:351-371`、`writer::record`），commit-return 时间单独记录。
- 每个计划内的按键都有结果：缺失由计划检查捕获，出错时整个 run 中止。
- pending 扫描计在区间内，并报告了它占用的份额，满足 contract 的"count it"。

**5. slice：计时起点正确，切分有偏差。**
- 计时从开事务之前开始。交互请求在 slice 之间优先处理。
- 每个 slice 约 11.7 ms，与代码一致：4 ms 收帧，加上 commit 和 fsync（B6 是 4.0 + 8.8 ms）。约 56 op/slice 符合 store 内联验签的成本。这不是缺陷。
- 剩余问题是 S1 的余量 slice。

**6. 容器：通过。**
- 先做干净 clone。Dockerfile 检查 HEAD 与 porcelain 状态，official stage 只构建 `-p deve-proto-bench --features metrics --locked --release`。traces 用 sha256 校验。
- setup 在单独的容器里、在新建的 ext4 卷上跑。worker 带上 768,000,000 字节内存、零 swap、cpuset 0,1 三项限制。
- `--candidate` 只允许 diagnostic，而且不带 build receipt，所以不可能 eligible。
- 唯一的漏洞是 S4（`replica_budget`）。

**7. 报告缺口。**
- `import_op` 不是有效性依赖，是报告缺口（S5）。
- 1.5 s 的 import_final 是 harness 缺陷（B1）。

**8. 没有测试保护的性质**：S2、S3、N1；非零的 duplicate/rejected/waiting；`agent()` 改写成 `agent_plan` 之后的等价性。最后一项我逐步追过取数顺序和同时刻排序规则，结论是保持不变，但没有测试锁住。B6 official 的计数（1024 / 3078 / 29 / 25807 / 3）可以直接拿来做回归测试。

## 未检查
- 诊断用的二进制是否与 `tree/` 一致：bundle 里没有 `diagnostic-build.sha256`。
- `complete`、`worker_ok`、`ContainerState::disagreements` 的计算细节。
- `harness.rs` 的模块文档和 host-preflight。
- P2d-2 的 observation 在 `judge` 里的释放路径，包括没有可见变化的 op 是否也产生条目。如果不产生，结果是 fail closed，不会误判通过。
- `Store::open` 在 reporter 里是否会写入。

所有引用路径都在 `/private/tmp/claude-501/s/185573719446/scratchpad/p2d-impl/review-3a/tree/` 下。
---

## P2d-3a fixes (`50285607a..a7b164e2c`): narrow Opus re-review

**结论：没有 BLOCKER。B1 已修好，而且是 fail closed 的：oracle 校验移到了 worker 退出之后的独立 reporter 容器里做，比对不一致会让报告变成 invalid。** 这一轮修复没有改动 `store` 构建的行为，我也没有找到能让无效 run 判为通过的新路径。剩下一条 SHOULD_FIX：VmHWM 的归属问题。它在 official run 之前可以低成本补上，否则那一次 run 的 VmHWM 无法归因。另外有几条 NIT 和证据缺口。

我只读了代码和日志，没有跑 cargo，也没有改任何文件。下文路径都相对 `tree/`。

## Findings

### SHOULD_FIX

**S-A. 运行结束时对 8 个 hot 文档的冷回放仍发生在 worker 进程内，没有任何读数能区分它对 VmHWM 的贡献。**
- **位置**：`crates/deve-proto-bench/src/spike2/worker.rs:941-956`。
- **时序（observed）**：
  - 这段 `reader.text(d)` 用于 `viewer_at_end` 校验。它在 writer join 之后、`phases.push(phase("after_drain"))`（`:1000`）之前执行。
  - headline VmHWM 和 allocator run peak 都取自 `:1121` 的 `phase("after_raw_written")`，在这段回放之后。
  - 中间没有任何 phase 读数。
- **规模（observed）**：hot 文档每个约 16 万 op（`harness.rs:880-883`，S1 166,296，C2 160,700），与 C1、automerge-paper 这类导入同一量级。round 1 测到 automerge-paper 冷回放时 heap 峰值是 242 MB。
- **失败场景（inferred）**：这次回放发生时，store 的判定副本还在内存里，最多到 184 MiB 预算。harness 自己的回放可能定下整个 run 的 VmHWM 和 run peak，报告里却分不出来。
- **为什么不算 BLOCKER**：contract 要求在结束时比对 cold replay（"each rope equal to a cold replay … at the end"），B6 prototype 分支（`:897-913`）也是在进程内这样做的，所以与 B6 可比。这段代码在本轮之前就存在，不是新引入的。
- **修复**：在 `:941` 之前加一个 `phases.push(phase("after_writer_join"))`，报告里把"校验前"的 VmHWM 和 run peak 与 headline 并列。这只是测量代码，不需要改设计。

### NIT

1. **导入完成时刻和 `writer_ns` 的含义与 B6 不同了（observed）。**
   - B6 的完成时刻和 `writer_ns` 包含最终 `visible()` 和 evict（`writer.rs:600-625`），production 现在在遇到 end marker 时就打时间戳（`production/writer.rs:267-269`）。
   - README `:233` 写了新语义，但没有写明"与 B6 的 `completed_s`、`writer_ns` 不可直接比较"。
   - 这会让"导入被阻塞"的判断略微偏宽松。偏差在几十毫秒量级，而导入之间相隔数分钟，所以我推断没有实际影响。
2. **oracle 文本没有用 digest 绑定（observed）。**
   - reporter 在报告时才读 `ledger-setup.json` 的 `oracles`（`report.rs:325`）。约束它的只有两项：`meta.imports` 与 receipt 相等，以及 oracle 的条数。
   - 修复前 worker 读的也是同一个文件，所以信任模型没有变，只是从读取到使用的时间窗变长了。
   - 可以在 setup audit 里加一项 oracles 的 sha256。
3. **`validator` 置 null 的断言（`tests.rs` 末尾）**：用 `validator[field] = Null` 赋值，即使字段原本不存在也会插入，所以断言本身不能区分。我对照了 `validate.rs:188-209`，五个字段名都存在，因此当前不是空测试（observed）。
4. **production 不再输出 `materialize_import_final*` 键**：报告里直接缺这一项，而不是写成 null（`harness.rs:2460-2474`，因为 `rep.materialize` 为空）。`unmeasured_fields` 也没有列它。这样做是诚实的，只是格式不统一。

## 逐项核对 round 1

**B1：fixed。**
- writer 线程上的 `ImportEnd` 现在只做两件事：读窗口峰值、发 done（`production/writer.rs:267-270`）。整个 production writer 里已经没有 `metrics_reader`、`load` 或 oracle 调用（observed）。
- oracle 移到 `collect` → `check_import_oracles`（`report.rs:265-272`、`:315-350`）。reporter 是 `spike2-report`，在 worker 容器 `docker wait` 并 `rm` 之后，起一个独立的、不限内存的容器来跑（`run-spike2-ledger.sh:143-171`，`receipt.rs:1292`）。所以它不进入按键区间、VmHWM、cgroup 峰值，也不影响导入的 done 时刻（observed）。
- fail closed 的依据：
  - `collect` 开头先把所有 `text_matches_oracle` 置为 false，并清空 chars、evict、finish 几个字段（`report.rs:148-154`）。
  - 打开 store 失败、`ensure!` 不通过、`admitted != frames` 被跳过、记录缺失（`harness.rs:2576-2584` 里的 `is_some_and`），这些情况都会让 oracle 保持 false，于是 `passed` 为 false，validity 为 invalid。
  - 测试做过反向验证：故意给一个长度相同、内容不同的 oracle，并预先把 `text_matches_oracle` 设成 true，结果仍判为 invalid（`tests.rs:871` 起的末段）。
- 在最终 store 上比对等价于在导入完成时比对。理由是 agent 和 person 只写 hot 文档（`load.rs:502/537/643`），而且 committed cut 会核对每个导入的帧数（inferred）。

**S1：fixed。**
- `next_work`（`production/writer.rs:112-148`）在每个 slice 之前把 `pending` 补到 `MAX_OPS` 或 `BULK_BYTES`，不会越过 `ImportEnd`，并且交互请求仍然优先。
- 测试 `tests.rs:521` 覆盖两种上限，不是空测试。

**S2：fixed。**
- `d44_bytes` 和 `Totals::report` 已经抽出（`report.rs:49`、`:100`）。
- 边界测试 `report.rs:486` 锁住了 `<=` 和严格 `>`。
- `assert_d44_report`（`tests.rs:392`）按段独立重算 setup、warmup、window，并断言 `warmup ≠ ∅`、`warmup ≠ window`、`leaves ≠ branches`。因此 64→32、24↔36 互换、段归属错误都会被抓到。

**S3：fixed。**
- 负控现在走完整链路：`collect` → `assemble` → `validity: invalid`，并且断言 `d44_verdict = not_evaluated`（`tests.rs:210`）。
- 补交请求后同一个 fixture 判为 valid。把预算改错时判为 invalid。
- extra、repeated、misattributed 三个分支都有测试（`tests.rs:469`），我对照 `plan.rs:95-141` 核过预期字符串。

**S4：fixed。**
- 修复不在 `fixes.diff` 里，来自中间的 commit 50285607a（observed）。
- `plan_parameters` 在 production 下要求 `LEDGER_RUN_REPLICA_BUDGET = 184 MiB`（`harness.rs:870-876`，`mod.rs:44`），launcher 在 official run 前也会拒绝其他值（`:1868-1874`）。
- 它的 `production` 参数来自 `request_plan.is_some()`，ledger run 一定为 true（`:1901`）。

**S5：fixed。**
- `import_op` 的样本来自 50285607a，测试断言 whole_run 为 2。
- 其余字段都改为 null，并列在 `unmeasured_fields` 里（`harness.rs:2694`）。`batch_bulk_commit` 现在用的是真实 commit 时长。

**N1：fixed。**
- 真实路径和测试路径都在 `run_delivery_with` 之前启动时钟（`metrics.rs:213-277`）。
- `crash::begin()` 紧挨在 `begin_write` 之前（`store/mod.rs:474-475`）。所以把计时起点挪进事务之后，`observation.rs:290` 的测试会消费 2 帧而失败，这个测试不是空测试。

**N2：fixed（文档性质）。**
- production 下 `round_trip` 改为 None（`harness.rs:2598`）；prototype 分支仍会写入，不是空检查。
- `viewer_checks` 的说明如实写出了 at_load 是同义比较。

**N3：fixed。** 加了注释，并新增 fail closed 测试（`tests.rs:706`）：存在 revoke 行时对账报错。

**N4：fixed。**
- 预算来自 `TEXT_BUDGET` 和 `Store::METRICS_REDB_CACHE_BYTES`（= `lifecycle::CACHE_BYTES`）。
- reporter 从 receipt 读取预算。测试把它改成 123 和 456，验证报告里确实读到这两个值。

## 第 2、3 题

**边界：通过（observed）。**
- `deve-ledger` 的改动只有三处：整体受 `store-metrics` 门控的 `metrics.rs`（`store/mod.rs:16`）、`reach/disk.rs` 里的一条注释、测试。
- `test_deliver_slice` 只在 testkit 下存在。
- `Cargo.toml` 没有改动。

**新缺陷：除了上面几条，没有发现。**
- 测试里 `Role::Official` 的 eligible 结论，是靠 fixture 手写一个干净的 receipt 得到的。`assemble` 确实读取了 `input_failures` 和 `official_preflight`（`harness.rs:1545`、`:1614`），所以这不是真实路径上的漏洞。

**是否阻塞 official run：没有代码 blocker。** 建议先补 S-A 的 phase 读数，并补齐下面几项证据缺口。

## 未核实 / 未检查

- **日志的 commit 归属（unverified）**：`verify-logs` 里没有任何一行写出 commit。说它们来自 a7b164e，是我根据新测试名出现在 27、28、31、32 号日志里推断的。
- **负向 `cargo tree | awk` 检查（09–13、15）**：日志里只有命令，没有输出。awk 遇到空输入也会返回 0，所以无法确认当时用了 `pipefail`。不过修复没有改依赖。
- **P2d-1 的验收命令（`--release -p deve-crdt … apply_checked_`）** 不在这 33 条里。diff 没有碰 `deve-crdt`，所以这只是证据缺口，不阻塞。
- **修复后没有跑过诊断容器**：round 1 看到的 787 ms 按键尾部和 1.5 s 的 import_final 已经消失，这一点是从代码推断的，没有实测。
- **其他未查项**：
  - reporter 里的 `Store::open` 是否会写库；
  - `MAX_OPS` 与 B6 批量切分规则是否一致；
  - 50285607a 的其余改动（我只核对了它在 tree 里的最终状态）；
  - Dockerfile 和 run script 中 diff 之外的部分。
---

## P2d-3b-2 (`a7b164e2c..cd560fafa`): Opus review

**结论：没有 BLOCKER。** 有 4 个 SHOULD_FIX，均与测量的证明力和标注有关，不涉及 store 行为。最需要先处理的是 M7 的"不打补丁无法归属"这一说法：它在 pinned redb 5.0.0 源码上没有立住，必须修正后才能作为 owner item 8 的依据交给 owner。全程只读，没有运行任何构建或命令。

## Q1 边界

- **不开 `store-metrics` 时：observed，行为等价。** 改动只有两类：
  - `lifecycle.rs`、`disk.rs`、`engine.rs` 的 closure 重构，以及 `codec::encode`→`encode_with`。错误顺序不变，依次是 binding → `LimitsLowered` → `check_frame_count`（`dag_log`、`pending`、`ops` 的 `len()` 顺序与原来相同）→ tree → holds/delivery；`connect` 里 lock probe 的错误与 barrier 顺序也不变。
  - 唯一的语义差异：read `txn` 现在在 `primary` closure 结束时就 drop，而不是在 block 末尾。`ReadOnlyTable` 自己持有 `Arc<TransactionGuard>`（redb `table.rs:696-700`），`ReadTransaction` 也没有 `Drop` impl，所以快照仍然保持。这一点从源码 observed，等价性属 inferred。
  - `REPLICA_CHARGE`/`COEFFICIENTS` 未改；stored bytes、wire、hash、错误均无变化。
- **开 `store-metrics` 但未启用测量时：不改变行为（observed），开销可忽略（inferred，没有 A/B 实测）。** 插桩只有这些：
  - thread-local 的 None 检查：`metrics_rebuild::count` 在每次 `record`/`frame`/`put`/scan row 调用；`metrics_open::timed` 和 `primary_counts` 只在 open 时调用。
  - 每次 write/sync 一次 `AtomicBool` load，以及 `Query::count` 的 Option 分支。
  - `metrics_open::configure` 只在 `PROFILE` 为 Some 时才注册 repair callback。
  - spike2 worker 没有调用任何 `metrics_trace_writes`、`metrics_open` 或 `metrics_rebuild`（已 grep）。
- **timed binary 没有带上 `testkit`（observed）。** `Dockerfile:16,23` 两个 stage 都只用 `--features metrics`；`measurement-fixtures` 只用于 Mac 上的 M2、H4、A1；gate 36 的 rc=0。

## Findings

### SHOULD_FIX

1. **M7 的"不改 redb 就无法做 per-table 归属"没有成立。** 位置：`writes.rs:223-224`，`README.md:343-350`。
   - 给出的理由是：页在 commit 前被驱逐，随后被释放或复用。但在 5.0.0 里，commit 前写盘只有两条路径（observed）：
     - rule 1：写缓冲超过 cache 的一半（`cached_file.rs:1052-1080`）。`CACHE_BYTES` 为 64 MiB，阈值即 32 MiB，而 Mac 上单个事务最多只写 2,220,352 B，这条路径大概率触发不了（inferred）。
     - `flush_buffered_pages` 只对非持久化 commit 生效。
   - 同一事务内释放的未提交页会取消其待写（`page_manager.rs:2104-2105`）。因此 commit flush 写出的页，就是 commit 时仍存活的页，可以通过离线解析 5.0.0 文件格式、从已提交的 root 遍历来归属，无需给 redb 打补丁（inferred）。`cache_stats().evictions` 还能检测是否发生过提前 flush。
   - 反方向的证据：`rewrites_within_tx` 不为零（Mac p95 49；容器 p50 32），说明同一页在一次 commit 内被写了两次，来源没有解释（unverified）。如果它来自 commit 前的写盘，作者的担忧对这部分写是成立的。
   - 失败场景：owner 依据一个错误的前提，接受了"无法归属"的缺口。
   - 修复：二选一。
     - 实现有界归属：每张 `reach_*` 表的归属页数，加一个"已写但 commit 时不存活"的残差，与 backend 总量对账，并解释 rewrites 的来源。
     - 或者把对 owner 的表述改为"未尝试；可借助格式解析器完成；残差未知"。
   - 另外，README:343 的 "three independent backend counters" 说法过度：trace 与计数器在同一个 `ObservedFile::write` hook 里（`backend.rs:150-166`），这个对账只能证明 trace 窗口没有漏抓。

2. **M8 的 answer digest 对 reach 索引的检出力很弱，标 "verified" 偏强。**
   - `metrics_rebuild.rs:46` 整表排除了 `reach_*` 和 `Counters`，而 `Counters` 里也存着 reach 的 node/chain 计数器。
   - `:72-86` 只抽样 1/997 的 op，问的候选也很有限：
     - parents：先读一次 row 是否存在，然后被 `reach/disk.rs:390-393` 的 shortcut 直接答 true；
     - L 上的 auth_deps：同样走 shortcut；
     - self：恒为 false。
   - 结果是 L 索引上"非直接父代的祖先"从未被问到。
   - 失败场景：rebuild 把某些 L 行的 chain/pos 写错，digest 不变，仍报 "verified"。
   - 这里要给 R 记功：对每个文档做 `load_text`，确实间接检查了 R 索引。
   - 修复：
     - 对每个抽样 op，从整个已 admitted 集合里取 K 个候选（既有传递祖先也有并发 op），在 L、R 两个索引上都提问。
     - `Counters` 只排除 delivery generation 相关的 key。
     - 加一个负控：在副本上改坏一行 L 索引，digest 必须改变。

3. **证据来源与标注不对应本次 commit。**
   - Mac 上 M6、M7、H4 只有预最终二进制（`mac/metrics`、`mac/fixtures`）的输出，没有源码 digest 能把它们和被审 tree 对上。
   - Mac 上的 M5 cold 输出缺失。
   - 容器证据来自 candidate 构建：docker-first 与 post-build 的 patch hash 不同，bundle 里的构建源码只是骨架。
   - 已提交的 `run-spike2-measurements.sh` 从没有按提交版本完整跑过（inferred）：docker-first 的 m7 用的是旧命令（带 `--trace-dir`），两个目录里也都没有当前脚本会写出的 `.exit`/`.uptime` 文件。
   - 修复：用最终二进制重跑 M5（Mac）、M6、M7、H4，或者为每个二进制记录源码 digest。

4. **post-run 测量的门槛是 `complete`，不是有效性（validity）。** 位置：`run-spike2-ledger.sh:178-179`。
   - docker-first 的 report 以 correctness 失败结束，但各测量步骤照样运行，并输出 `"label":"verified"`。
   - 契约要求：无效 run 的诊断结果要标注为 invalid。
   - 修复：把 report 的 verdict 传给各步骤并打进输出，或者只在 run 有效时才跑。

### NIT

- **M2 的克隆依据写错了**（`replicas.rs:429`）。依据文本写的是 "non-Clone Text wrappers"，但 `MoveTree`（`moveop.rs:217`）和 `EgWalkerText`（`egwalker.rs:365`）都 derive 了 `Clone`。真正的依据是那份源码扫描（`m2-clone-source-sites.txt`；grep 未发现任何 replica clone）。"inferred" 这个标签本身是诚实的。可以补一个运行时上界：在 10⁵ 规模的 tree 上做一次被拒绝的 trial，看堆峰值的增量。
- **M8 计数器命名**：`index_rows_written` 实际是 put 调用次数（7.65M，而 reach 行约 5.2M）；`primary_rows_read.ops` 实际是读调用次数（3.46M，对应约 1.1M 行）。
- **S3 的 `per_op_match`** 比对的是在本 binary 里重跑的 P1 代码；已记录的 JSON 只在聚合量上比对。措辞应写清楚。
- `disk.rs:103` 先做字符串比较、再检查 `WORK`，顺序可以调换。
- `machine()` 里的 toolchain 取自运行时的 `rustc -Vv`（rustup 按 cwd 解析），`overflow_checks` 是一句固定文字，并不是实际记录。
- **同名 NAME 重试会失败**：`/data/$name-$row` 已存在时 `create_dir` 报错（fail closed）。README 应写明重试需要新的 NAME。
- report 通过而某个测量失败时，脚本以非零退出，容易被误读成"官方 run 失败"，进而触发 F14 规则之外的重跑。
- 在 testkit 加 store-metrics 的构建里，`metrics_open::configure` 会覆盖 `crash::configure` 设置的 repair callback；目前没有调用方同时用到两者。
- **K6 的 quick 模式**只由 `metrics_checkpoint` 设置，生产路径从不调用 `set_quick_repair`，记录里应注明这一点。
- **H4 每个 case 只有一个样本**，10⁴ 的时间不单调：warm_hit 为 71.7 ms，而 10³ 和 10⁵ 分别是 4.3 ms 和 3.9 ms（共享的 Mac）。

## Q2–Q4 要点

- **M7 对账**：trace 与计数器的总量确实对上了（observed），但这是同源对账，见 SHOULD_FIX 1。
- **S3**：每个 op、L 和 R 两个索引都做了逐 op 的 `ensure`，没有抽样（observed）。D44 的判定用 sums：新 leaf 数 ≤ 4n，且字节 ≤ 256n，其中字节 = 每个索引 32 + 24×leaves + 36×branches 之和，量取得正确。I1–I6 的所有 OwnDagOnly 输入都覆盖到了。
- **H4、A1**：都是断言，不只是打印（`a3()` 加上各 case 的 `ensure!`；mutation X3 被抓到）。A1 中 walk_steps 为 0、questions 和 index_reads 都被断言。
- **M8**：见 SHOULD_FIX 2。
- **K6**：两种模式下的 dirty reopen 都是真 dirty（observed）。kill 之后断言 `recovery_required` 为 true；full 模式下 repair callbacks > 0，quick 模式下 two_phase 为 true 且 callbacks = 0。容器里的结果一致。
- **M2**：clone 计数标 "inferred" 是诚实的，但依据写错了（见 NIT）。
- **Q3 标注**：M7 归属标 unverified、M2 克隆标 inferred 都是对的。M8 的 "verified" 偏强（SHOULD_FIX 2）；M6、M7、H4 的 "verified" 对应的是预最终构建，不是本次 commit（SHOULD_FIX 3）。其余各行与证据一致。
- **Q4 容器步骤**：都在 reporter 运行、evidence 拷出之后才执行，不会干扰 timed run 或它的有效性检查。全部在副本上运行：K6、M5、M7-retry 各自记录的 `/data/ledger.redb` sha 都是 `c0a5d3…`，彼此相同（observed）。

## 逐行结论

| 行 | 结论 |
|---|---|
| M1 | sound |
| M2 | sound；clone 依据的文本有误（NIT） |
| M3 | sound |
| M5 cold | sound；Mac 输出缺失（SHOULD_FIX 3） |
| M6 | sound；只有预最终构建的证据（SHOULD_FIX 3） |
| M7 | issue（SHOULD_FIX 1、3） |
| M8 | issue（SHOULD_FIX 2） |
| H4 | sound；只有预最终构建的证据（SHOULD_FIX 3） |
| A1 | sound |
| K6 | sound |
| S3 | sound |

## 未检查

- M4、S1、S2，以及 M5 的 charge 校准那一半（不在本 diff 内）。
- `deliver_batch` 与 `deliver_slice` 的事务构成是否等价。
- `rewrites_within_tx` 的真实来源。
- M6 的 fixture 是否与 P2b 的形状一致。
- 插桩开销的 A/B 实测。
- 按要求没有读 "Implementation record"。
---

## P2d-3c and P2d-3d (`cd560fafa..87718b9d5`): narrow Opus review

# C3c + C3d 窄审(`git diff cd560fafa 87718b9d5`)

审阅者:Opus(独立、对抗)。全程只读:没有构建、没有跑测试、没有提交。
本文件是我创建的唯一文件。审阅中途我误建过一个空目录 `scratchpad/p2d-impl/review-3cd-scripts`,当时就用 `rmdir` 删了,里面从没写过东西。
我在 shell 里只做了读操作:
- `git show`/`git diff`/`rg`/`sed`/`jq`、`shasum`(包括对 `target/p1/*.redb` 只读算哈希);
- 用 `python3 -I` 读 `/tmp/p2d3-diag-p2d3d/work-m7/successful-writes.jsonl`。

## 结论

**没有 BLOCKER。**

- **边界:** 守住了。`store-metrics` 关闭时,store 行为不变。打开了但没有测量在跑时,也不变。
- **M7:** 离线归属与 redb 5.0.0 的文件格式一致。我逐项对了源码:头部、slot、页号编码、目录叶、表定义和分支页的偏移。
  - 早写前缀是合法的下界。
  - rewrites 的来源解释成立。我在原始 trace 上复核过:509,664 次被覆盖的访问全部发生在 header 写之前。
- **M8:** 计数器变小基本可以判为重建时重新分配所致,不是 store 缺陷(inferred,依据见 Q4)。但标签逻辑有问题:真实的答案不一致和预期的计数器差异,现在得到的是同一个 `unverified`,而且都以退出码 0 结束。

有 6 个 SHOULD_FIX。最要紧的三个:

1. `run-spike2-ledger.sh:179` 是 C3d 引入的 `set -e` 回归。
2. 容器证据和已提交的 post-run 脚本没有按最终 tree 在真实 Docker 里跑过。容器证据来自 C3c candidate。post-run 可以续跑,能缓解一部分风险。
3. M8 不再对答案不一致 fail-closed。

**Mac 证据与最终 tree 一致(observed):**

- 把 `c66d257cb..87718b9d5` 的已跟踪 diff 和两个新文件按 README 的 untracked 格式拼起来,算出的 sha256 正好是 `34070f18…`。
- Mac 上所有 `p2d-*` 输出都带这对 (commit, digest)。

---

## 发现(按严重度)

### SHOULD_FIX

**S1. `run-spike2-ledger.sh:179`:`validity=$(jq -r … "$report_path")` 在 `set -e` 下是裸赋值(C3d 回归)。**

- **observed:**
  - 基线只在 `if` 条件里读 `spike2.json`,所以免于 `set -e`。
  - 现在,只要 `spike2.json` 缺失或解析失败,jq 就以 2 退出,脚本在打印 "Artifacts: …" 摘要之前中止。
  - 退出码 2 与 usage 的退出码 2 撞在一起,落在约定的 0/1/3 之外。
- **inferred:** reporter 确实存在不发布 artifact 就退出的路径。见 `spike2/receipt.rs`:
  - `read_receipt` 里的 `check_versions(...)?`(:1135);
  - `infra_failure` 在缺 state、缺 reserved receipt 时的 bail;
  - `assemble` panic;
  - `publish` 失败。
- 现有的 mock 测试 `test-procedure.py` 没有覆盖"报告文件缺失"这种情况。mock reporter 也总是以 0 退出,所以 launcher 的 `status != 0` 分支从没被执行过(observed)。
- **修法:** 改成 `validity=$(jq -r '…' "$report_path" 2>/dev/null) || validity=unavailable`,或者先做 `[[ -f $report_path ]]` 检查。再补一个缺失报告的 procedure test,期望退出码 1 并打印摘要。

**S2. M8 不再对真实答案差异 fail-closed,预期差异和缺陷差异共用一个标签。**

- **位置:** `store_cut.rs:224`。代码是 `"label": if before == after {"verified"} else {"unverified"}`,原来的 `ensure!(before == after)` 被删掉了。
- **observed:**
  - `before`/`after` 比的是 `AnswerDigest` 的全部字段。其中 `counters` 只含 4 个 reach 分配计数器(证据里 `counter_rows` 只有这 4 个键),而这 4 个计数器本来就依赖顺序(见 Q4)。所以本次输出必然是 `match:false` 加 `unverified`。
  - 如果重建真的改错了 stable 行或 membership,输出也一样是 `unverified`,进程退出码 0。owner 拿到的 M8 标签区分不了这两种情况。
- **修法:**
  - `stable` 或 `membership` 不等时,`ensure!` 失败。
  - `counters` 单独给标签,补一个不变量检查:重建后 `reach_*_op` 行数不变,`next_chain == |reach_*_chain|`,`next_node == |reach_*_node|`,各链长之和等于 admitted 数。
  - 这些检查通过后,顶层标签写成 `answers: verified (sampled)` 加 `counters: re-derived, verified by row invariants`。

**S3. 容器证据,以及最终版 post-run 脚本在真实 Docker 中的执行,都不对应被审 tree。**

- **observed:**
  - `container-evidence.json` 记的是 `source_commit cd560fafa` 加 candidate digest,`script_sha256 f611f149…`。这个哈希等于 `cd560fafa` 和 `c66d257cb` 版本的 `run-spike2-measurements.sh`。最终版 `87718b9d5` 的哈希是 `167d50c1…`。
  - 容器里的 `spike2.json` 已经带有 `worker_vm_hwm_before_end_check_bytes`(399,093,760)。所以容器构建是 C3c candidate,时间在 C3d 之前。S-A 已在真实容器里跑过。
  - 容器里的 `m7.json` 中,`.machine.source` 和 `.run_validity` 都是 null,`index_attribution` 只有 `label`/`reason`,还是旧实现。
- **结果:** C3d 新增的这些东西都只跑过 `test-procedure.py` 的 mock docker,从没在真实容器里执行过:
  - REPORT 参数;
  - validity 绑定(`run-spike2-measurements.sh:28-32`);
  - 输出校验(:71-78);
  - 1/3 退出码;
  - 容器内的 M7 逐表归属和 M8。
- `m7-cross-platform.json` 只比了 whole-file stats。
- **风险(inferred):** 官方 run 只有一次,F14 只允许列出的几种理由重跑。好在 report 会在 post-run 之前先拷出,post-run 也可以用新的 NAME 续跑,所以风险主要有两点:
  - 最终代码在 768 MB 容器里的 post-run 数字还不存在。Mac 上 M7 的最大 RSS 是 440,123,392 B(`/tmp/p2d3-diag-p2d3d/m7.log`)。
  - S1 这类问题会先在官方 run 上暴露。
- **建议:** 在官方 run 之前,用最终 commit 做一次容器 diagnostic run,把容器 M1、M5-cold、M6、M7、K6 换成带 `source` 和 `run_validity` 的输出。在那之前,record 里要把容器数字标成 "C3c candidate build (pre-C3d)"。

**S4. M7 交给 owner 的缺口应该给出区间,而不是只给 last-write 数。**

- **位置:** `writes.rs:313-327`、README "The offline reader…"。
- **observed:**
  - reach 六张表的 last-write 页合计 2,895,261。
  - 被覆盖访问 509,664,commit 时不可达的页 3,877,这两部分都没有表归属。
- 所以 "reach 表写入的页" 的可证区间是 **[2,895,261, 3,408,802]**,占全部 5,880,764 次页访问的 49.2%–58.0%。
- owner 第 8 项要的就是这个数和它的缺口。现在要读者自己从 JSON 里拼。
- **修法:** 在输出里加 `reach_pages_written_bounds:{lower, upper}`,写进 README 或 record。

**S5. S3 的 `sources.*_sha256` 是可写打开之后才算的,不能标识输入(不在本 diff 内,但影响交给 owner 的数字)。**

- **observed:**
  - `s3.rs:113` 的 `Spike2::read` 经 `spike2::store::open` 用 `Builder::open` 读写方式打开文件,redb 会在打开时写头部。
  - `s3.rs:135` 在这之后才 `sha256_file(db)`。
  - `s3-incident.json` 显示:每次打开后哈希都会变(历史值 `1ba6a…`,首次打开后 `16e408…`,纠正重跑 `bd344…`)。
  - `s3.json` 报的是 `bd344…`。
  - 我只读地算了 `~/gitclone/Deve-Notebook/target/p1/` 两个文件的哈希:spike2.redb 是 `747502ac…`,setup.redb 是 `680f230d…`(mtime 都是 Dec 2 19:40,没有近期改动)。
  - 这两个值与 S3 记录过的任何一个哈希都不同,包括事故记录里标为 "historical" 的 `1ba6a…` 和 `09da92…`。所以 S3 的 `sources` 从来没有标识过真正的 P1 输入。
- 事故记录用 "reachable user table bytes" 证明了内容一致,但这一证据不在 S3 输出里。
- **修法(二选一):**
  - 打开前先算哈希,并且只打开一份新拷贝;
  - 或者在 S3 输出里直接给出用户表内容 digest(就是事故记录里的那组)。

**S6. 嵌套标签在 invalid run 中仍是 "verified"。**

- **位置:** `p2d/mod.rs:100-103` 只改写了 `result.label`。
- **observed:** 以下嵌套字段在无效 run 的输出里会原样保留 "verified":
  - M7 的 `index_attribution.committed_last_writes_label`(`writes.rs:316`);
  - M8 的 `rebuild_execution_label` 和 `negative_control.label`(`store_cut.rs:225,234`)。
- 顶层已经是 `diagnostic_of_invalid_run`,还有 `run_validity` 字段,所以不至于误导整体结论。但如果有人单独引用这些子字段,就会拿到错误的标签。
- 我把它列为 SHOULD_FIX,因为契约要求 invalid run 的诊断"labelled invalid"。
- **修法:** 在 invalid 时递归改写所有以 `label` 结尾的键,或者把它们移进 `measurement_labels`。

### NIT

- **N1:M7 的 "reconciled" 第二句是恒等式,不是对账(observed)。**
  - 位置:`writes.rs:287,331`。
  - `unsupported = distinct − (assigned + residual)` 是用差值定义的。`owners()` 本身就把剩余页全部归进 `unreachable_at_commit`,所以 unclassified 恒为 0。"distinct + rewrites = visits" 同样是构造出来的。
  - 第一句(同一个 hook 的计数器对账,检查 trace 窗口完整)是诚实的。第二句应改成"partition by construction"。
- **N2:`verify-m7.py` 只能独立核对总量,核对不了归属(observed)。**
  - 它的输出键 `last_write_pages_per_owner_recomputed_from_raw_trace` 说过了头:owner 列表就来自二进制自己写进 JSONL 的 `last_write_page_owners`,脚本只是重新求和,并检查这些页构成一个划分。
  - 它没有独立解析 redb 文件。
- **N3:`redb/data_pages_unreachable` 和 `redb/system_pages_unreachable` 是 redb 的系统表名(observed)**(`transactions.rs:64,68`),和 `unreachable_last_write_pages`(commit 时不可达)很容易混淆。README 应注明。
- **N4:事务中途还有一次 sync,README 没有提到。**
  - observed:batch 20272 在第 53 个写之后有一次 sync,header 在第 55 个写。
  - inferred:这次 sync 来自文件增长时的 `sync_file`(`page_manager.rs:2428`)。
  - 它是一次 sync,不是写,所以不影响前缀逻辑(下界仍成立)。但 README 对 commit 前存储操作的描述不完整。
- **N5:M8 的覆盖面比表述弱(inferred)。**
  - 传递祖先取自已签名依赖的 BFS,每个 op 只取前 2 个(`metrics_rebuild.rs:73-103`)。多半是深度 2、和直接父在同一条链上的祖先,走的是 `lookup` 的 `row.chain == chain` 快速路径。跨链的 trie 正向命中不能保证出现在样本里。
  - "并发" 候选是在全体 admitted 上均匀抽取的(`:154-170`),按 OpId 排序,基本等于随机,所以大多是跨文档的对。同文档内的并发对(真正需要靠 index 判别的情形)不能保证出现。
  - "并发" 是用被测的 pre-rebuild L 索引自己判定的,不是 ground truth。
  - 建议:对 `transitive_l`/`transitive_r` 候选断言 before 的答案为 true(ground truth 来自签名依赖,成本很低);再按同一 DAG 或文档抽并发候选。
- **N6:M8 负控的证明范围。**
  - 它改的是被抽中候选 `control.candidates[0]` 自己的 L 行,所以必然能检出。它证明的是:L 答案确实进了 membership digest(Z3 变异被杀死,印证了这一点),并且 stable digest 不含 reach 表。
  - 它证明不了对任意 L 行或 trie 节点行都敏感,R 索引也没有负控。README 的措辞基本准确,可以再补半句说明这个范围。
- **N7:`metrics_corrupt_l_chain`(`metrics_rebuild.rs:270`)没有任何守卫(observed)。**
  - 任何 `store-metrics` 构建都能对任意 Store 调用它,包括计时 worker 二进制。
  - commit 失败时不会调用 `write_exit(true)` 停掉 handle,而 `rebuild_derived` 会。
  - 目前唯一的调用点是 M8 在 `cut.copy(work)` 上调用,生产 `deve` 不带 `store-metrics`(gate 12/13),所以实际风险很低。
  - 另外,M8 跑完后工作目录里留下的是一个被改坏的 store。
- **N8:`source_identity()` 在 calibrate/saturate 中不 fail-closed(observed)。**
  - `calibrate.rs:140` 和 `saturate.rs:120` 没有走 `machine()`,缺 `DEVE_BUILD_COMMIT` 时会静默输出 `commit: null`。
  - `working_tree_diff_sha256: null` 也区分不出"干净 tree"和"操作者没算"。该 digest 是操作者提供的环境变量,只有 commit 被强制检查。
- **N9:`DEVE_P2D_PROFILE` 取自 Cargo 的 `PROFILE`,反映不了 overflow-checks 的覆盖设置(observed)。**
  - 原 NIT 的处理方式是删掉那句固定文字,没有改成真实记录,算部分修复。
- **N10:`metrics_open::configure` 覆盖 `crash::configure` 的 repair callback 这一条没有处理(observed:diff 没有涉及)**(原 NIT,目前没有调用方同时用两者)。
- **N11:H4 的缓存条件变了,`warm_hit` 不能和旧数比。**
  - 现在每个 trial 都是新拷贝加新 redb handle,只靠一次 untimed append 预热。
  - `warm_hit` 的 p50:10³ 为 18.7 ms,10⁴ 为 21.9 ms,10⁵ 为 25.9 ms(10⁵ 的 max 是 208 ms)。旧数是 4.3、71.7、3.9 ms。
  - 数字和缓存条件是 observed。10⁴ 的非单调已经消失。
  - 时间变长,我推断是新 handle 的 redb page cache 冷读所致(inferred)。`cache` 字段写得诚实,record 里应注明这一点。
- **N12:身份不符会被报成"post-run 失败"(observed,读脚本所得)。**
  - `run-spike2-measurements.sh:28` 的 validity 选择在 report 和 receipt 的 run_id/raw 不一致时,jq `-e` 会让 `set -e` 在写 `run-validity.txt` 和任何 `.exit` 之前中止。
  - launcher 随后按 "valid run, post-run failed" 以 3 退出。这其实是身份不符,应该给出明确的消息。
- **N13:`redb_pages` 的单测只覆盖单次 commit(observed)。**
  - 跨 commit 的剪枝和系统树遍历没有测。
  - 好在剪枝出错的方向是保守的(inferred):漏掉的页会落进 `unreachable_at_commit`,使标签变成 unverified,不会错归属。

---

## 逐题回答

### Q1 边界

- **`backend.rs`**
  - 新字段 `sampled_write_stack` 和 trace 结构的改动都在 `#[cfg(feature="store-metrics")]` 下。
  - 栈采样(:172-180)只在 `trace_enabled` 时、且每个 handle 至多一次才发生。
  - `metrics_cache_evictions` 只读 redb 的原子计数。
  - 关闭测量时没有行为变化(observed)。
- **`disk.rs:103`** 只是先判 `counting()` 再做字符串比较,`count()` 内部本来就有同样的检查,语义不变。
- **`commits.rs`** 只加了一个 cfg 常量。
- **`mod.rs`** 只改了 cfg 下的 re-export。`mod metrics_rebuild` 本身是 cfg 门控的(mod.rs:20-21)。
- **`metrics_rebuild.rs`**
  - 采样和 digest 都是只读事务。
  - `metrics_corrupt_l_chain` 是唯一的写入:可达但没有守卫(见 N7)。只在 `store-metrics` 下编译,生产 `deve` 不带这个 feature。唯一的调用点是 M8 的一次性拷贝。
- 没有看到对 stored bytes、wire、hash、错误类型、op 格式、`deve-crdt` 或 charge 系数的改动。
- **`build.rs`**
  - 只在 `CARGO_FEATURE_METRICS` 下执行 `$RUSTC -Vv`,失败时 panic,构建失败,不会静默。
  - 不加依赖。`rerun-if-changed=build.rs` 反而收窄了重跑条件。rustc 升级会让 Cargo 的指纹整体失效,不会留下过期字符串(inferred)。
  - 风险很低。
- 计时二进制不含 testkit:verify-summary 的第 36 条为 rc=0(我没有复跑)。

### Q2 逐条

**Part A(C3c)**

| 编号 | 结论 | 依据 |
|---|---|---|
| S-A | 已修 | `worker.rs:942` 在冷回放之前写 `phase("before_end_check")`,位置在 `writer_h.join()`(约 :869)之后;`harness.rs` 的 memory 并列给出 `*_before_end_check_*` 与整 run 峰值;有测试 `p2d3_report_carries_memory_peaks_before_the_end_check`;C3c 容器 run 已产出这两个字段 |
| NIT 1 | 已修 | README:233-238 |
| NIT 2 | 已修 | `setup.rs` 写入 `oracle_text_sha256`;`report.rs:330-344` 在报告时比对;有篡改测试 |
| NIT 4 | 已修 | `harness.rs:2702` |
| 最终验证 | 已修 | verify-summary 第 38 条 `apply_checked_` 为 rc=0 |

**Part B(C3d)**

1. **M7 不可归属的前提:已修(大部分)。**
   - 实现了离线有界归属(`redb_pages.rs`;`writes.rs:82-105,214-258,282-327`)。
   - 解释了 rewrites 的来源。
   - 删掉了 "three independent counters" 的说法,改成"同一个 hook"。
   - 剩余问题见 S4、N1、N2。
2. **M8 检出力:部分修复。**
   - 已做到:传递和并发候选、L 与 R 两个索引都提问、`Counters` 只排除 delivery 的 4 个键(`metrics_rebuild.rs:204-210`)、负控(`store_cut.rs:213-221`)。
   - 新问题:标签和 fail-closed 逻辑(S2);覆盖面(N5)。
3. **证据来源:Mac 已修,容器未修。**
   - Mac 的全部输出带 `machine.source`,digest 我已复算一致(observed)。
   - 容器侧仍是 `cd560fafa` 上叠加 C3c 的 candidate 构建,脚本也是旧版(S3)。
4. **post-run 以 validity 为门槛:代码已修,但只在 mock 下验证过,并且引入了 S1。**
   - 涉及位置:`run-spike2-measurements.sh:28-35,71-78`;`p2d/mod.rs:76-103`;`run-spike2-ledger.sh:176-196`。
   - 无效 run 的输出被改标为 `diagnostic_of_invalid_run`,但嵌套标签仍保留 "verified"(S6)。

**原 NIT**

| 原 NIT | 结论 | 依据 |
|---|---|---|
| M2 依据 | 已修 | `replicas.rs:472` |
| M8 命名 | 已修 | `store_cut.rs:228-230`;README |
| S3 措辞 | 已修 | `s3.rs:103-104` |
| `disk.rs` 判断顺序 | 已修 | |
| toolchain | 已修 | `build.rs` |
| overflow_checks | 部分修复 | 删掉了固定文字,没有改成真实记录(N9) |
| NAME 重试 | 已在 README 写明 | |
| 退出码 | 已修 | 1 与 3 分开 |
| `metrics_open::configure` | 未修 | N10 |
| K6 quick | 已修 | `store_cut.rs:162`;README |
| H4 | 已修 | 每格 5 个样本;但缓存条件变了(N11) |

### Q3 M7 / owner 第 8 项

**格式解析与 redb 5.0.0 源码逐项一致(observed):**

- **头部**(`header.rs`):page size 在 12,region header/data 在 16 和 20,god byte 的 PRIMARY 位是 1。slot 偏移为 64+128·primary。slot 内部:version 在 +0,user/system non-null 在 +1/+2,user root 在 +8,system root 在 +40,transaction id 在 +104。`0b1100` 检查 2PC 和 PRIMARY_UNFLUSHED 两位,也正确。
- **页号**(`base.rs`):order 在 >>59,region 在 >>20,index 用 `& (0xFFFFF >> order)`,单位是 2^order 个基本页。地址为 `page_size + region·(rh+rd)·ps + rh·ps + index·ps`,与 `page_manager.rs:2095` 里 free 路径的 `address_range(page_size, …)` 吻合。
- **页类型字节、目录叶、表定义、分支页子指针:** 都对。
  - 页类型:LEAF=1,BRANCH=2。
  - 目录叶:变长键值的 key_end 位于 `4+4i`,value_end 位于 `4+4(n+i)`,value 段从最后一个 key_end 开始(`btree_base.rs:573-637`)。
  - 表定义:type 3 = Normal,root 在偏移 10。
  - 分支页子指针:`8 + 16·count + 8·i`。

**归属逻辑本身(inferred,但我认为成立):**

- 用户表依赖 COW:只要某页在本事务被写过,它到根的路径上的页都是本事务分配的,也就都写过。即便父页先被早写、之后子页原地修改,父页仍在本批的写集合里。
- 剪枝出错时,错误方向是把页漏进残差,不会错归属(N13)。
- 系统树做全量遍历,正好覆盖 epilogue 跨批次的情形。

**早写前缀是合法下界(observed):**

- `flush_write_buffer`(`cached_file.rs:612-647`)按 stripe 0..130 的顺序冲刷。stripe 由 `offset % 131` 决定,131 是素数,和 4096 互素,所以页对齐的偏移"整除 131"等价于页号整除 131。
- header 在 offset 0,属于 stripe 0。单阶段 commit 里,两次 `write_header` 都进同一个缓冲项,只落盘一次(`page_manager.rs:1844-1869`)。
- 因此 drain 里所有非零 stripe 的写都在 header 之后。header 之前出现的非零 stripe 写一定是提前写回。

**rewrites 的解释成立:**

- 早写的机制有源码支撑:epilogue 的 `non_durable_commit` 会调用 `write_barrier`(`transactions.rs:2074-2160`),设置 `committed_pages_buffered`。之后读未命中时触发 `flush_buffered_pages`,刷出共享缓冲里的页,其中包括当前事务的脏页(`cached_file.rs:841-856,954-1008`)。
- 刷出后,这些页不会转进读缓存。再次修改时要重新读盘、重新缓冲,commit 时就会再写一次。
- 栈采样(`flush_lowest_priority ← get_page ← … ← judge`)与此一致(flush_buffered_pages 被内联是我的推断)。
- **我自己的复核(observed):** 在原始 trace 上统计,509,664 次被覆盖访问全部在 header 写之前。其中 509,622 次落在已确认的非零 stripe 前缀里。其余 42 次全是 header 之前的 stripe-0 写。drain 对每个偏移只写一次,所以这 42 次也必然是 drain 之前的写。

**标签判断:**

- "committed last writes verified" 可以接受,前提是写明依据:格式核对、单测、Z1 变异被杀死。`verify-m7.py` 不能算对归属的独立复核(N2)。
- "full per-table history unverified" 是正确的,应补上区间(S4)。
- 对账表述:第一句诚实,写明了是同一个 hook。第二句是恒等式(N1)。
- 合理性检查:`counters`、`header`、`user_directory`、`system_directory` 每个事务各 1 页,共 39,739,和小表的形态一致。

### Q4 M8

**计数器变小属于预期,不是 store 缺陷(inferred,置信度较高)。**

- **增量路径没有泄漏(observed):** 重建前的计数器与 M7 `original_snapshot` 里的表行数完全相等:chain 30,337(L 和 R 相同),L node 1,520,972,R node 1,440,608。
- **重建采用 Kahn FIFO 拓扑序**(`rebuild.rs` 的 ready 队列),而增量路径按到达顺序,其中 pending op 会在唤醒后才 admit。
- **链的分配依赖顺序**:`reach/mod.rs::policy` 只有当父节点在那一刻正好是链尾(`pos+1 == chain_len`)时才延长它的链,同分时按 trie 大小和 seq 决胜。所以链数取决于 admit 顺序,node 数随链编号和 trie 合并而变。
- **L 和 R 的链数在重建前后都相等**(30,337 和 26,933)。这与 policy 只用带 seq 的父依赖一致。
- **membership 语义与链编号无关**,8,896 个答案和 stable digest 都一致。
- 我没有找到任何测试把重建后的 reach 行或计数器钉成和增量路径一致。`rebuild_derived` 的测试只验证可用性和停止行为。

**样本覆盖:**

- **传递的非直接祖先:确实有。** ground truth 来自签名依赖:L 有 2,224 个,R 有 2,162 个。但它们偏向深度 2、同一条链(N5)。
- **并发 op:有。** 5,838 个,但并发是由被测索引判定的,而且多为跨文档的对(inferred,N5)。
- **负控:** 只证明 L 答案进了 digest、stable digest 不含 reach 表,不能证明对任意 L 行都敏感(N6)。

**M8 应带的标签:**

| 部分 | 应带标签 |
|---|---|
| 答案(stable 加 8,896 个抽样 membership) | verified(within sample) |
| 计数器差异 | inferred: order-dependent re-allocation;补上 S2 的行数不变量后可升为 verified |
| 重建执行 | verified |
| 负控 | verified,限于被抽中的那一行 |

不应该是一个笼统的 `unverified`,也不应该在答案真不一致时仍以 0 退出(S2)。

### Q5 post-run 有效性

- **输出与 validity 的绑定:** `run-spike2-measurements.sh:28-32` 绑定了 report 的 `complete`、`run_id`、`raw` 和 validity。每一步都传 `--run-validity`。:71-78 检查输出里的 `run_validity`、`source.commit`,并在 invalid 时检查顶层标签。这部分基本可靠。
- **退出码:** 正常路径区分得清:0 是有效且全部成功,1 是报告失败或 run 无效,3 是 run 有效但某个 post-run 步骤失败。四种组合在 mock 下验证过。
- **validity 与 reporter 退出码一致(observed):** `harness.rs:2691` 定义 `valid_production = eligible && complete && correctness.passed`。`cmd_report` 的三个非零退出(未完成、正确性失败、官方 run 不合格)都会使 validity 为 invalid。所以不会出现 "post-run 标 valid 而 reporter 失败" 的组合。不过 mock reporter 总是以 0 退出,launcher 的 `status != 0` 分支没有被测到。
- **`set -e` 漏洞:**
  - `:179`(S1),这是新引入的。
  - `run-spike2-measurements.sh:28` 的身份不符会被报成 3(N12)。
  - 其余 docker cp 等步骤失败时也会中止,这是旧问题。
- **invalid 的输出仍保留 "verified" 的地方:** 嵌套标签(S6)。

### Q6 源码身份

- 每个 `p2d-*` 输出都经过 `machine()`。`p2d/mod.rs:36-38` 在缺 `DEVE_BUILD_COMMIT` 时 fail-closed,`source` 里有 commit 和 diff digest。
- calibrate 和 saturate 用的 `source_identity()` 不 fail-closed(N8)。
- **Mac 输出(observed):** 全部是 `c66d257cb` 加 `34070f18…`。我复算了 digest:`c66d257cb..87718b9d5` 的已跟踪 diff,加上 `build.rs` 和 `redb_pages.rs` 以 `git diff --no-index /dev/null` 格式追加,sha256 正好是 `34070f1869aa…`。所以 Mac 的二进制源码等于最终 tree。
- **容器输出:** 不对应最终 tree。它们来自 C3c candidate,时间在 C3d 之前(S3)。

### Q7 其它

- S5:S3 的输入哈希是打开之后算的。
- N11:H4 的缓存条件变了。
- Mac 的 M5/M7/M8/K6 用的 `--run-validity valid` 指向 p2d3c 容器 run 的报告。那个 worker 是 `cd560fafa` 上叠加 C3c 的 candidate 构建(早于 C3d)。这些行应理解为"诊断 run 上的测量",record 里应写明是哪一个 run。

---

## 我没有核对的部分

- 没有复跑任何构建、测试或测量。verify-summary 的 38 条命令、测试计数、mutation-summary 都按给定的原样采信。
- 没有读 "## Implementation record",也没有核对按名逐条的测试清单。
- 没有逐行审 `harness.rs` 和 `report.rs` 中 C3c 之外的旧逻辑,也没有审 `test-procedure.py` 的 mock 是否忠实于真实 Docker 的行为。
- 归属与 COW 相关的结论有两条只做了推断,没有在源码里逐路径证明:
  - `allocated_since_commit` 在 epilogue 之后不会让用户表页原地修改。
  - epilogue 只碰系统表。
- 链数和 node 数的差异,我只从 policy 的顺序依赖做了推断,没有用重建后的表行数去验证(我没有那份数据)。
- 没有量化 M8 样本里跨链 trie 正向命中和同文档并发对各有多少(N5 是推断)。
- 早写栈里 `flush_buffered_pages` 被内联,是从栈形状推断的。
- 没有审 `Dockerfile` 的 candidate digest 方案与 Mac 方案是否等价,只确认两者不同且 README 写明了这一点。

---

## P2d-3b-1 (`7d3e44c92..50285607a`): retroactive Opus review, after the merge and the official run

# P2d-3b-1 追溯审查（`git diff 7d3e44c92 50285607a`）

审查者：Opus，只读。没有运行 cargo、测试、构建或 Docker。证据来自 `git show` / `git diff`、`rg`，以及用 `python3 -I` 读取的 JSON/TSV。

## 结论

**没有 BLOCKER。** 不带 `store-metrics` 的 `store` 构建里，唯一的行为变化是 charge 系数（`engine.rs:556`、`:646-649`），在边界允许的范围内。所有计时钩子都只在 measurement 构建中存在。不请求计时时，`deliver_slice_with` 的行为与改动前完全相同。M5 的数字可以从 `m5-final.json` 精确复现：22 行的 `store_charge` 全部重算一致，charge/heap 介于 1.006309x（automerge-paper）和 1.494386x（S1）之间，没有任何输入 under-charge。184 MiB 的算术正确，它只是 run 的配置，没有成为生产默认值（默认仍为 0），并且记录在正式 run 的 receipt 和报告中。官方 run 是 `official` 角色，下文的 SHOULD_FIX 不改变交给 owner 的正式数字。

不过有四处需要修，三处至今仍在最终树（`2822122bc`）里：

- 生产诊断 run 现在可以被判为 `valid`，并给出 `d44_verdict: pass`。
- `hot_budget_small` 退化成了另一条路径上的 budget 0，差分测试套件因此失去了多条目 LRU 淘汰的覆盖。
- M5 的「保守」只在 14 个终态点上成立。
- 校准证据没有绑定源码。

## Findings

### SHOULD_FIX

**S1. 生产诊断 run 被判 `valid` 并给出 D44 判定，诊断标签被弱化。** `harness.rs:1540-1541`、`:1654-1660`、`:2654-2683`、`:2755`（均为 50285607a 的行号），`receipt.rs` 中的 `check_build_for_run`（harness.rs:1803）。【observed，代码与证据】
- `eligibility` 被改写，没有按原样复用：只要是 production（`request_plan.is_some()`），`--role diagnostic` 就不再产生 "never an official verdict" 这条理由。`valid_production` 不检查角色，于是诊断 run 也得到 `validity: "valid"`、`d44_verdict: "pass"|"fail"`，gate 的 `classification: "observed"`（原值为 `"diagnostic"`）。
- 同一路径允许 `--candidate` 源码 overlay，也就是脏树构建（`check_build_for_run(…, production && role == Diagnostic)`）。诊断 run 还跳过了 operator confirmation（`confirmation_failures` 只对 Official 检查）。
- 证据：`/tmp/p2d3-diag-p2d3b1/diagnostic-report.md` 第一行写着「角色 diagnostic，reporter 判定 valid，D44 判定 pass」，而这个 run 是 candidate overlay 构建的。
- 合同要求：B6 的 qualification 检查「reused as they are」；正式 run「Once, … after review」；「Diagnostic runs before it are labelled as such」。现在角色只留在 receipt 和 `certifies` 文本里，`production.validity`、`production.d44_verdict` 字段本身不带角色。下游只读这两个字段的人，会把诊断 run 当成具有约束力的 D44 结果。
- 最终树仍然如此（`harness.rs` 的 `eligibility` 与 `valid_production` 未改）。官方 run 的 receipt 是 `role: official`，不受影响。
- 建议：生产诊断 run 输出 `validity: "diagnostic_checks_passed"`、`d44_verdict: "diagnostic_pass|diagnostic_fail"`，或者至少让这两个字段带上 role。

**S2. `SMALL_BUDGET = 4_643` 退化为 budget 0，差分测试套件失去多条目 LRU 淘汰覆盖。** `tests/hot/main.rs:56-60`、`tests/hot/lifecycle.rs:270`，对照 `store/hot.rs:38-46`。【observed】
- 4,643 小于固定项 d = 4,644，所以 `Hot::publish` 中 `filter(|charge| *charge <= self.budget)` 会过滤掉每一个副本。淘汰循环（`while self.bytes > self.budget - charge { pop_first … }`）永远不会执行。`hot_budget_small` 与 `hot_budget_zero` 唯一的区别是一次 charge 计算。新测试 `hot_budget_small_drops_each_judging_replica_between_transactions` 恰好证明了这一点（`resident []`，trusted replay 随历史增长）。
- 原来的 20,000 在旧系数下能容纳约 4 个小副本，于是 cold_replay、reachability、settlement、store_cases 四个差分套件会在「部分容量、多条目、按最近使用顺序淘汰」的状态下运行，并在每个事务后做 testkit 的 Invariant H 检查。
- 现在全树用到的有限预算只有 0、4,643、5,100 和 `u64::MAX`。5,100 只装得下一个副本，因此没有任何测试在两个以上常驻副本中挑选 LRU 尾部淘汰。
- AGENTS.md 要求 `deve-ledger` 的改动带差分测试，这个用例的覆盖实际上退化了。最终树未改。
- 建议：恢复一个能装 3-4 个小副本的中间预算，例如新系数下的 20,000，相当于 4 个约 4.8 KB 的副本。4,643 可以作为第四个预算保留。

**S3. M5 的「保守」只在 14 个终态点上成立；hot 文档只做了 setup 态的冷回放。** `calibrate.rs:18`、`:71-117`、`:122-131`。【observed 的部分：输入集合与余量；inferred 的部分：外推风险】
- 22 个样本中只有 14 个互不相同。8 个 hot 文档在 `after_setup` 和 `after_imports` 两个 cut 中逐字节相同，都是 `cold replay`，`resident_heap_bytes` 为 null。没有任何 hot 文档在工作负载之后采样，也没有测量增量构建的 hot 常驻副本。
- 合同要求在 spike 2 的 hot 文档上校准。字面上做到了，但只用了 setup 态。
- `FIT_SHAPE = (95, 4, 35, 4096)` 是没有推导来源的先验形状，只做了统一放大（1.133666629，由 automerge-paper 决定）。因此约束输入 automerge-paper 的余量只有 0.63%，几乎全部来自向上取整。各单父历史的平均 heap/event 在 110 到 157 B 之间，与 chars 没有单调关系。
- 单父的 insert 按 153 B 计费，单父的 delete 按 148 B 计费，而 automerge-paper 的平均值是 150.6 B/event。由键入增长的 hot 文档在 run 中是否仍满足 charge ≥ heap，是 inferred，没有测量。
- 6 个增量构建的输入（imports 和 control）resident 与 cold 完全相等，这降低了风险，但没有覆盖 hot 文档。
- 这不影响任何答案，因为 budget 约束的是 charge 的和，不是 heap。但交给 owner 的「保守，最大误差 1.4944x」只对这 14 个点成立。
- 建议：在官方 run 结束后的 store 拷贝上，对 8 个 hot 文档各做一次 `spike2-calibrate` 式的 drop 测量（冷回放加 resident）。同时记录 `FIT_SHAPE` 的来源，或者改为在约束 charge ≥ heap 下求最小最大比的拟合。

**S4. 冻结系数所依据的校准证据没有绑定源码。** `calibrate.rs:139`。【observed】
- `m5-final.json` 只有 `profile`，没有 commit、源码 digest 或 toolchain。toolchain 单独放在 `mac-toolchain.txt`。
- 校准是在脏 worktree（`Deve-Notebook-p2d`，见 `worktree-status.txt`）上构建运行的，02:36 开始。02:40 的 `mac-build.log` 又重新编译了 `deve-proto-bench`，因此校准所用的二进制是否等于 50285607a，是 unverified。
- 对照：Docker 诊断的 candidate.patch 与本 commit 的 tracked diff sha256 一致，3 个新文件也与 commit 逐字节相同。这是我验证过的，但它不覆盖 Mac 校准。
- 合同的 Instruments 一节要求每项测量写明 toolchain 和输入（附 digest）。后续 commit 给校准输出加了 `source` 和 `toolchain`，但没有在最终树上重跑 M5。
- 缓解：50285607a 到 2822122bc 之间 `deve-crdt` 没有改动，`engine::Text` 结构也没有改动。`scan_log` 新增的 `metrics_rebuild::count` 和 testkit profile 都不在副本里分配内存。所以系数本身不会过时（observed）。
- 建议：在 2822122bc 上重跑一次 `spike2-calibrate`，它现在会记录 source，并把结果放进 artifact。

### NIT

**N1. 饱和测量在宿主证据窗口之外运行。** `run-spike2-ledger.sh:105-113`。饱和测量在 `uptime-before` 和 pmset 采样之前运行，用 `--rm`，没有 cidfile 和 inspect。50285607a 的 `saturate.rs:118` 也没有源码身份，最终树已补上。因此 M4 的饱和数字没有 Low Power Mode 证据覆盖。【observed】最终树相同。

**N2. 汇总的冷加载表是混合分布。** `calibrate.rs:146`，`mac-measurements.md` 中「440 个样本」那张表。p50 = 0.290 ms 来自短文档，p95 = 1,670 ms 来自长历史，8 个 hot 文档还被计了两次。只有逐输入的 `cold_to_judging` 有意义。【observed】

**N3. 3b-1 的 `ImportEnd` 在 writer 线程上冷回放。** `production/writer.rs:285-311`。这是此前就有的，本 commit 只把计时拆开，没有移除。
- 诊断 run 的最大键入时延 2,399.9 ms，与最长的导入冷回放重叠 2,387 ms（`independent-diagnostic-checks.json`）。
- 导入完成时间戳 `cx.done.send` 打在冷回放之后，所以诊断中每个导入的 `wall_ns` 和 `frames_per_second` 都包含 oracle 回放，最多约 2.4 s。
- 最终树已把这次回放移出 writer。这意味着 3b-1 诊断的键入尾部和导入吞吐不能与官方 run 比较。【observed】已修复，仅作记录。

**N4. 几个字段在合法 run 上取值恒定，或在无 commit 时含义不准。**
- `throughput.rs:85`：`retries_whole_run: 0` 是常量，不是测量值（标注为 policy）。
- `waiting_whole_run`：`settle` 遇到 Waiting 就 bail，所以合法 run 上只能是 0。
- `metrics.rs:241`：slice 没有 commit 时，`finalize` 报 0，但 `engine.finish` 实际执行了。导入 slice 都会 commit，所以不影响本 run。

【observed】

**N5. README 的容量估算把 charge 当作 RSS 量级。** charge 按 counting allocator 的 `layout.size()` 校准（`alloc_count.rs`），不含 malloc 头部和碎片，所以 charge ≥ 计数 heap 不等于 charge ≥ RSS。README 已标注为「量级比较」。【observed】

## 逐题回答

### 1. 边界

- **不带 `store-metrics` 的 `store` 构建**：只改了 `engine.rs:556` 的 `REPLICA_CHARGE` 常量和 `charge()`（`:646-649`），并删了一段注释。
  - `metrics_totals` 有 `cfg(store-metrics)`。`metrics` 模块整体在 `cfg(store-metrics)` 下（`mod.rs:16-17`）。`run_delivery_with` 新增的 `timing` 参数也有 cfg（`mod.rs:468`）。
  - 默认 `replica_budget` 仍为 0（`mod.rs:283`）。在 0 预算下 `Hot::publish` 直接返回（`hot.rs:38`），所以默认构建下系数不影响任何行为。预算大于 0 时，系数只改变哪些副本留在 hot 中，不改变任何答案（Invariant H），这在 owner 条目 5 的允许范围内。
- **计时钩子**：`mod.rs:504-521` 的三个 `Instant::now()` 都在 `if let Some(timing)` 里，并且只在 `cfg(store-metrics)` 下编译。`deliver_slice_with` 传 `None` 时与改动前逐语句等价。
  - `elapsed` 工厂仍在 `run_delivery_with` 开写事务之前调用，所以 4 ms cut 依旧从写事务打开之前开始计时。
  - `MetricsReader::read_judging` 每次多一次 `Instant::now()`，只发生在测量读句柄上。
  - `metrics_take_replica` 从 hot 中移出条目。Invariant H 允许条目缺失。
- **testkit**：本 diff 没有新增 testkit 依赖。bench 的 `metrics` 只转发 `deve-ledger/store-metrics`（Cargo.toml）。后续 commit 中 `engine.rs` 的 profile 钩子是 `all(store-metrics, testkit)`，同样不进计时二进制。
- 没有新 crate 或依赖，没有改动存储字节、wire、hash 或 op 格式。【observed，读代码】

### 2. 校准（M5）

- **方法**：
  - 单线程进程，全局原子计数分配器按 `layout.size()` 计数，`realloc` 只计差值（`alloc_count.rs:26-80`）。
  - 把一个 detached 的 `JudgingReplica(engine::Text)` 在两次 `live_bytes()` 读数之间 drop，窗口内没有事务、迭代器或输出（`calibrate.rs:240-251`）。`EgWalkerText` 不含 `Arc`/`Rc`，所以 drop 释放的就是它自己的 heap。
  - 取 20 次冷回放中的最大值；有 resident 时再与 resident 比较取大。
- **输入**：
  - 8 个 hot 文档（setup 态）。
  - 5 个导入，经 `deliver_batch` 完整导入后同时测 cold 和 resident。
  - 1 个 control-heavy 历史：2048 × (insert, undo, revert(undo), revert(revert), revert) = 10,240 个事件，单父链。
  - 输入 digest 与官方 setup 一致：setup frames `21e3ca80…`，imports `49e02451…`。
- **推导**：
  - `FIT_SHAPE` 先验（95, 4, 35, 4096）。scale 取 max heap/base = 1.133666629（automerge-paper），逐项向上取整得到（108, 5, 40, 4644），等于 JSON 中的 `fit.coefficients_rounded_up`。
  - `REPLICA_CHARGE` 是硬编码。命令检查 fitted 比值 ≤ 2，并检查每个输入的 store charge 落在 [heap, 2·heap]。
- **复现**：22 行全部重算一致，范围 1.006309x 到 1.494386x，exit 0。没有任何输入 under-charge。
- **局限**：见 S3 和 S4。D40 上只测了冷加载时间（官方 `m5-cold.json`），没有 heap 对 charge 的测量。计数分配器的 layout 大小与平台无关，这是 inferred。

### 3. 预算

- **算术**：
  - `184 << 20` = 192,937,984 ✓。
  - 13 个文档（8 hot 加 5 imports，`after_imports` cut）的 charge 和为 167,120,185 ✓，余量 25,817,799 ✓。
  - 386,895,872 + 192,937,984 + 9,787,760 = 589,621,616 ✓。
  - 9,787,760 / 611,735 = 16 B，等于 `OpRec` 的两个 u64 ✓。
- **只是 run 配置**：
  - `LEDGER_RUN_REPLICA_BUDGET` 定义在 bench 中（`spike2/mod.rs:44`），store 默认值不变。
  - 官方角色强制使用该值（harness 的 `ensure`），脚本对 official 拒绝 `P2D_REPLICA_BUDGET`。
- **记录**：
  - 官方 receipt：`params.replica_budget` = 192,937,984，`replica_charge_coefficients` = [108, 5, 40, 4644]。
  - 报告：`production.store` 中是同样的值，加上 unit。
  - `saturation.json` 有 `replica_budget_bytes`。
- **未能确认**：计时二进制没有副本淘汰计数器（`hot.rs:46` 不计数，报告中也没有），所以「run 中预算从未成为约束」是 inferred。

### 4. Run 级测量

- **M4**：
  - offered 来自独立计划，completed 来自 viewer 时间戳，backlog 用 offer − completion 扫描，边界语义已注明。
  - 每个 slice 的 cut、finalize、commit 分解合理。cut 从写事务打开前开始计时。
  - reporter 新增了 import-op 样本数检查：必须同时等于 admitted 和计划帧数（`report.rs`）。
  - D44 改为按 committed receipt 中 `new` 的 op 计入，有 `p2d3_d44_counts_admissions_only_in_each_segment` 测试，分母规则与合同一致。
- **饱和测量**：按事务返回时间放进一秒桶，sync 数来自 backend，replay 有自检。问题见 N1。
- **冷读者**：本 diff 未改 run 中的冷读者。M5 的冷加载时间问题见 N2。
- **import-op**：从 chunk 计划时间到 slice 的 commit return，有测试，诊断中独立核对 611,735 条全部相符。
- **错误标注**：N3 和 N4。`import_final` 在本 commit 中只计 `visible()`，与 B6 的标签语义一致；冷回放单独记为 `import_final_cold_replay`。

### 5. 测试

- `lifecycle.rs` 的新期望值我逐项验算过：
  - 4,762 = 1 event + 2 chars。
  - 4,757 = 1 + 1。
  - 4,915 = 2 + 3 + 1 link。
  - 5,068 = 3 + 4 + 2。
  - 下一次是 5,221，大于 5,100，所以被丢弃。
- A-B-A、too-large 和「超出预算即丢弃」这几个转换，在 5,100 下依旧成立，证明的东西与改动前相同。三预算差分里的 5,100 仍是「只装得下一个副本」。
- 4,643 不是有意义的独立用例，见 S2。

### 6. 其他

- 没有发现改变生产行为、越出边界的内容。
- 诊断构建的 candidate 机制（`DEVE_DIAGNOSTIC_SOURCE`、`candidate_source_sha256`）只对 production 诊断放行，official 路径会拒绝它（`check_build_for_run`）。

## 未检查

- 没有运行任何构建或测试，测试是否通过是 unverified。
- 没有逐行审读 `deve-crdt` 的 `EgWalkerText` 内部结构，只用 `rg` 确认没有 `Arc`/`Rc`。
- 没有核对 `harness.rs` 中除 diff 片段以外的 qualification 逻辑。
- 没有重算官方 run 的 M4 或 D44 数字。
- 没有在官方 run 后的 store 上测量 hot 副本的 heap，这正是 S3 建议补做的测量。
- 另外：比较 candidate.tar 时，我在 scratchpad 的另一个临时目录里解包了一次，用完已删除。审查 bundle 里只新建了本文件。
