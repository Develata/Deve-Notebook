# P2d-3: Codex's implementation reports
Codex (`gpt-6.2-sol`, xhigh) wrote these as its final messages; they are the author's claims, checked by Claude (see the implementation record in `docs/work/2-p2d.md`). Links point to local evidence under `/tmp` that is not kept; paths under the home directory are shown as `~`.

---

## P2d-3a

**P2d-3a 已交付。** Spike 2 已接入生产 `deve-ledger`，十条验收命令均退出 `0`。两次 `diagnostic` 都完成了负载和取证，但缩短窗口内 C1 都跨过了 A1 的计划到达时间，reporter 按 B6 规则将两次诊断标为 `invalid`。D44 正式判定均为 `not_evaluated`。

### 实现与验证

| 项 | 交付与验证 |
|---|---|
| 1. Feature | `metrics` 默认关闭，转发 `deve-ledger/store-metrics`。四条 feature-tree 检查全部通过。 |
| 2. Corpus | seed 182 经生产交付路径生成 466,400 条 setup op。两次 setup 的 corpus 元数据均与 B6 官方收据逐字段相等。五个导入分段的帧数、偏移、摘要、签名、创建 Move、heads 和 oracle 文本均已核对。 |
| 3. Writer | 每个请求经过一次生产 Immediate settlement。导入使用 64 KiB / 4 ms 的 `deliver_slice`，计时从打开写事务前开始，切片间优先服务交互队列。双帧请求和切片回归均通过。 |
| 4. Cold reader | 并发 `metrics_reader()` 保留每秒一次冷打开及 16 项 LRU。两次窗口各有 180 个 `cold_load` 样本。 |
| 5. D41 | 从计划时刻量到 rope 应用提交后的变更，同时记录 commit-return。pending 扫描计入区间，占累计按键时间的 Mac 0.00143%、Docker 0.00302%。 |
| 6. 生成器视图 | 每次热文档提交后用生产 `MAIN` heads 与 rope 字符数发布 `Snapshot`。两次均有 8/8 热文档通过开始和结束时的冷回放核对。 |
| 7. 独立计划 | 两次均对上 3,428/3,428 条请求、持久回执及 viewer 完成记录，窗口按键均为 2,114/2,114。静默丢弃最后一条 agent 请求的负控通过。 |
| 8. D44 | 在同一最终提交快照核对接纳流和持久回执，逐段、逐文档归因索引成本，并与最终索引表逻辑字节对账。工件含逐表物理字节和整文件后端写入计数。 |
| 9. 容器 | 脚本已走通 arm64 构建、独立 setup、ext4 命名卷、受限 worker、`wait`、`inspect`、日志和独立 reporter。核实 CPU `0,1`、内存限制 768,000,000 B、零 swap，以及 28 个低功耗模式样本全部为 `0`，最大采样间隔 11 秒。 |
| 10. 参数 | 两次均为 60 秒预热、3 分钟窗口。收据记录 96 MiB 读取文本预算、64 MiB redb cache、0 B clone budget，以及单独的 512 MiB `replica_budget`。后者按 store 的估算单位计费，以容纳长历史和大导入。 |

[23 个变更文件](/tmp/p2d3-diag-p2d3a/files-changed.txt) · [README](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/README.md:158) · [Dockerfile](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/Dockerfile) · [容器脚本](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/run-spike2-ledger.sh)

### 两次诊断

两次均接纳 611,735 个导入帧，五条导入的文本均与 oracle 一致。最终接纳流都是 1,081,563 op，parked、rejected、held 和 duplicate 均为 0。两次 launcher 均退出 `0`，reporter 均因导入阻塞退出 `1`。下表数值均为诊断样本。

| 观测 | Mac `diagnostic` | Docker `diagnostic` |
|---|---:|---:|
| 启动前 `uptime` load average | 2.40 / 3.18 / 4.02 | 1.52 / 1.79 / 2.81 |
| A1 因 C1 未完成而推迟 | 10.035 秒 | 3.571 秒 |
| 按键 p50 / p95 / p99 / max | 9.475 / **19.662** / 245.677 / 874.510 ms | 4.563 / **11.958** / 14.522 / 786.704 ms |
| D44 平均新增叶行 / 字节每 op | 0.309467 / 155.988 B | 0.309472 / 156.036 B |
| D44 单 op 最大新增叶行 / 字节 | 4 / 1,420 B | 4 / 1,384 B |
| redb 物理字节 / D44 字节 | 2.0969× | 2.0972× |
| 进程峰值 | RSS 391,151,616 B，`time -l` | `VmHWM` 386,895,872 B |
| allocator 峰值 | 269,730,603 B | 269,723,328 B |

Docker cgroup 峰值抵达 768,000,000 B，OOM 和 swap 均为 0。[Mac 工件](/tmp/p2d3-diag-p2d3a/mac/spike2.json) · [Mac 峰值日志](/tmp/p2d3-diag-p2d3a/mac/launcher.log) · [Docker 工件](/tmp/p2d3-diag-p2d3a/docker/results/spike2.json) · [Docker 容器证据](/tmp/p2d3-diag-p2d3a/docker/host/container-state.json)

### 验收

| 命令 | 退出码 | 结果 |
|---|---:|---|
| Workspace fmt | 0 | 通过 |
| Workspace clippy | 0 | 通过 |
| Workspace test | 0 | 821 通过，13 忽略 |
| Bench metrics clippy | 0 | 通过 |
| Bench metrics test | 0 | 85 通过，1 忽略 |
| Metrics bench feature tree | 0 | 检出 `cache_metrics` |
| Ledger `store` feature tree | 0 | 未检出 `cache_metrics` |
| `deve` feature tree | 0 | 未检出 `cache_metrics` |
| 默认 workspace feature tree | 0 | 未检出 `cache_metrics` 或 `store-metrics` |
| Ledger `hot` / `integrity` | 0 | 338 通过，6 忽略 |

[逐条命令、退出码和完整输出](/tmp/p2d3-diag-p2d3a/acceptance-results.md) · [Metrics `--list`，86 项](/tmp/p2d3-diag-p2d3a/final/11.log) · [默认 `--list`，83 项](/tmp/p2d3-diag-p2d3a/final/12.log)

```text
test spike2::production::tests::p2d3_two_frames_settle_once_and_release_ordered_viewer_changes ... ok
test spike2::production::tests::p2d3_committed_cut_reconciles_reach_bytes_with_final_tables ... ok
test spike2::production::tests::p2d3_last_agent_request_dropped_by_writer_fails_the_plan_even_with_equal_ropes ... ok
```

改动留在 `p2d-measure` 工作树，HEAD 仍为 `4f996c4be`。容器诊断使用干净基线克隆加本地候选补丁，补丁、构建摘要与诊断证据均保存在 scratch。正式构建和 30 分钟运行留待你审阅提交后执行。M1–M3、M5–M8、H4、A1、K6、S3 留在后续 handoff。
---

## P2d-3a review fixes

B1 和审查项均已处理，**8 条验收命令全部退出 `0`**。改动只在 `p2d-measure` 工作树，HEAD 为 `50285607a`。本次只跑了测试和静态检查，正式计时与 Docker 运行尚未执行。

### 逐项结果

| 项目 | 处理结果与回归覆盖 |
|---|---|
| **B1** | **本次修复。** Writer 到达导入结束标记就发送完成信号。独立 reporter 在 worker 退出后，从最终已提交的 store 冷重放并逐字比较 setup oracle。正文不匹配会使报告 `invalid`。移除了生产路径的 `import_final` 计时，eviction 占位值改为 `null`。`p2d3_import_op_samples_end_at_the_slice_commit` 验证了完成信号、writer 时间和等长正文不匹配的负例。 [writer.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/writer.rs:267) · [report.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/report.rs:315) |
| **S1** | **本次修复。** 每个 slice 都从队列补足上一次时间切割留下的帧。`p2d3_import_slice_refills_after_a_time_cut_until_the_next_slice_limit` 验证下一片能跨过旧预取边界，分别覆盖 64 KiB 和 256 帧上限。 [writer.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/writer.rs:112) |
| **S2** | **部分已修。** `50285607a` 的 `p2d3_d44_counts_admissions_only_in_each_segment` 已用真实 settlement 验证 duplicates、rejections 和 `waiting` 排除在分母之外。本次补上 `committed_cut` 的报告断言，覆盖 32／24／36、叶枝计数、warm-up／window 归属和每 op 最大值。另测了两项 D44 上限恰好相等，以及 4× 阈值下方、相等和上方。 [report.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/report.rs:100) · [tests.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/tests.rs:392) |
| **S3** | **本次修复。** 负对照走真实的 `collect` 和报告装配路径。漏掉最后一个 agent 请求时，rope 仍与 cold replay 一致，但 `correctness.passed` 为 `false`，`validity` 为 `invalid`。补交该请求后，同一夹具报告 `valid`。另测了 extra、repeated 和 misattributed。 [harness.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/harness.rs:2514) · [tests.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/tests.rs:210) |
| **S4** | **已由 `50285607a` 修复。** 正式预算固定为 184 MiB 的 judging replica charge，`plan_parameters` 检查该值，启动入口也拒绝其他预算。本次补测了预算只增加 1 字节时，正确性仍通过，但报告失去资格并判为 `invalid`。 [harness.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/harness.rs:870) · [启动检查](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/harness.rs:1867) |
| **S5** | **部分已修。** `50285607a` 已填充 `ops_by_class.import_op` 和 `groups.import_op_whole_run`，`7d3e44c92` 已将生产 `fsync_share` 置为 `null`。本次给未测的 walk、writer cold load、verify 和 apply／commit 字段显式输出 `null` 及说明，移除生产路径上恒真的 `past_walks == 0` 检查，保留真实的 import slice commit 数据。导入报告测试覆盖这些字段。 [harness.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/harness.rs:2694) · [throughput.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/throughput.rs:116) |
| **N1** | **本次补测。** 注入时钟在事务开始时推进 4 ms。如果计时起点移进事务闭包，测试会错误地接收第二帧并失败。 [metrics.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-ledger/src/store/metrics.rs:277) · [observation.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-ledger/tests/hot/observation.rs:290) |
| **N2** | **本次修复。** 报告说明起点检查的是从 cold replay 初始化的 rope 及 setup 长度。终点由 `viewer_at_end` 比较增量 rope 与独立 cold replay，重复的生产 `round_trip` 字段为 `null`。导入报告测试覆盖说明和字段值。 [worker.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench-p2d/crates/deve-proto-bench/src/spike2/worker.rs:948) · [report.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/report.rs:302) |
| **N3** | **本次补文档和测试。** `reach_L_revoke` 仍未做逐 op 归属。整表字节对账包含它，出现该行就拒绝给出 D44 结果。`p2d3_committed_cut_fails_closed_with_unattributed_revocation_bytes` 用真实已提交的撤销验证了该路径。 [disk.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-ledger/src/store/reach/disk.rs:261) · [tests.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/tests.rs:706) |
| **N4** | **本次修复。** 报告从 launch receipt 读取 redb cache 和 text budget。导入报告测试注入两个不同的预算值，验证 `production.store` 和 `memory` 从 receipt 取值。 [harness.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/harness.rs:1881) · [report.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/report.rs:294) |

### 验收输出

| 命令 | 退出码 | 实际计数 |
|---|---:|---|
| `cargo fmt --all --check` | 0 | 无输出 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | 0 | 0 warnings |
| `cargo test --locked --workspace` | 0 | 821 passed，0 failed，13 ignored |
| `cargo clippy --locked -p deve-ledger --all-targets --features store-metrics,testkit -- -D warnings` | 0 | 0 warnings |
| `cargo test --locked -p deve-ledger --features store-metrics,testkit --test hot --test integrity -- --include-ignored` | 0 | `hot` 325 passed，`integrity` 21 passed，0 failed，0 ignored |
| `cargo clippy --locked -p deve-proto-bench --all-targets --features metrics -- -D warnings` | 0 | 0 warnings |
| `cargo test --locked -p deve-proto-bench --features metrics` | 0 | 91 passed，0 failed，1 ignored（需要外置 C2 trace 的手动用例） |
| `cargo test --locked -p deve-proto-bench --features metrics -- --list` | 0 | 92 tests，0 benchmarks。逐名核对，9 项 P2d-3 测试均已列出并通过 |

新增、改写及本次用来确认已有修复的测试结果行如下。 [验收日志](/var/folders/hp/f92qcyq13vl60r97clcqkv8w0000gn/T/p2d3-review-njl6imyy)

```text
test observation::hot_slice_clock_starts_before_the_write_transaction ... ok
test spike2::production::report::tests::p2d3_d44_bounds_are_inclusive_and_redb_warning_is_strict ... ok
test spike2::production::tests::p2d3_committed_cut_fails_closed_with_unattributed_revocation_bytes ... ok
test spike2::production::tests::p2d3_committed_cut_reconciles_reach_bytes_with_final_tables ... ok
test spike2::production::tests::p2d3_d44_counts_admissions_only_in_each_segment ... ok
test spike2::production::tests::p2d3_import_op_samples_end_at_the_slice_commit ... ok
test spike2::production::tests::p2d3_import_slice_refills_after_a_time_cut_until_the_next_slice_limit ... ok
test spike2::production::tests::p2d3_last_agent_request_dropped_by_writer_invalidates_the_report ... ok
test spike2::production::tests::p2d3_request_plan_detects_extra_repeated_and_misattributed_requests ... ok
test spike2::production::tests::p2d3_two_frames_settle_once_and_release_ordered_viewer_changes ... ok
```
---

## P2d-3b-1

P2d-3b-1 已完成。全长容器运行标记为 `diagnostic`，worker 和 reporter 均退出 `0`。Reporter 判定 **`valid`，D44 `pass`**。候选构建的 patch、三个新增 Rust 文件和二进制 SHA-256 均已核对。工作树仍在 `p2d-measure` 的 `7d3e44c92` 基线上，改动未提交。

## 校准与预算

- **M5** 把 charge 系数从 `(600, 8, 32, 4096)` 冻结为 **`(108, 5, 40, 4644)`**。22 组输入的 charge/heap 为 **1.0063×–1.4944×**，最大误差出现在 S1，低于 2× 停止线。拟合按最大观测 heap/base 比例统一放大，再逐项向上取整。每个输入的释放 heap、新旧 charge、比值和平均 B/op 都已记录。[Mac 校准表](/tmp/p2d3-diag-p2d3b1/mac-measurements.md) · [原始输出](/tmp/p2d3-diag-p2d3b1/m5-final.json)
- **冷读**各有 440 个样本。到可用 judging replica 的 p50 / p95 / p99 / max 为 **0.290 / 1,670.212 / 1,903.252 / 2,314.070 ms**。到 `visible()` 为 **0.345 / 1,671.640 / 1,906.009 / 2,315.563 ms**。
- **`replica_budget` 冻结为 184 MiB，即 192,937,984 calibrated charge B**，已写入 receipt。八个 hot 文档加五个完整导入合计 167.1 MB charge，留出约 25.8 MB 给增长。把整个新预算和 9.8 MB 导入采样缓冲加到上一轮的 386.9 MB VmHWM，得到约 589.6 MB 的量级比较，供 600 MB 观测线核对。上一轮 cgroup 已触及 768 MB。本轮实际峰值见下表。[运行 receipt](/tmp/p2d3-diag-p2d3b1/docker/results/18f0e7b036c5b64a-1.receipt.json)
- 热副本的精确 charge 断言已更新。差分套件的小预算为 **4,643 B**，低于固定 charge 项。新增测试验证连续文本事务之间没有驻留副本，后续事务实际走可信冷回放。

## 全长诊断

120 秒热身、30 分钟窗口和五次正式间隔导入均已核对。运行前 `uptime` 记录为已开机 33 天 53 分钟，load average 为 **4.71 / 6.22 / 7.81**。共享 Mac 上的耗时和吞吐均属于诊断观测。

| 项目 | 结果 |
|---|---:|
| D44 全流 | 1,108,076 个 admitted ops |
| D44 平均 | **0.309457** 新叶行/op，**156.393034 B/op** |
| redb 物理字节 / D44 metric | **2.0969×**，低于 4× |
| Keystroke，24,270 个样本，p50 / p95 / p99 / max | **4.040 / 10.489 / 45.542 / 2,399.914 ms** |
| VmHWM / allocator peak / cgroup peak | **472,768,512 / 356,193,321 / 768,000,000 B** |
| OOM kill / swap | **0 / 0 B** |

资格和正确性检查均通过。29,941 个计划请求逐一对上事务、持久 receipt 和 viewer 完成记录，24,270 个窗口 keystroke 全部对上。八个 rope 的起点、终点和冷回放一致。五次导入的帧数及 oracle 均匹配，且均按时完成。拒绝、暂存、重复、waiting 和 verifier refusal 都为零。逐项检查、D44 分段、最大单 op 费用和每文档费用见报告及原始 artifact。[逐项诊断报告](/tmp/p2d3-diag-p2d3b1/diagnostic-report.md) · [完整 artifact](/tmp/p2d3-diag-p2d3b1/docker/results/spike2.json)

## M4 与报告修复

- 窗口 offered 和 completed 均为 **28,160 个请求，15.644 req/s**。重试与 waiting 均为 0，平均 **1.000 op/request**。Backlog 峰值 **35**，窗口末为 0，越窗 drain 为 0。导入活跃段合计 **3,032.14 frames/s**，摊到整个窗口为 **339.85 frames/s**。
- **20,926 个切片**逐条记录了帧数、字节数和 writer 时间。每片 p50 为 **29 帧、10,269 B、9.422 ms**。cut、finalize、Immediate commit 的 p50 分别为 **4.053、0.020、5.339 ms**。按总耗时计，**42.16%** 在 cut 内，**57.38%** 在 Immediate commit。上一轮的 11.7 ms 是整个 store call。B6 的切片 p50 约 121 帧，本轮切片更常先到时间切点，切片参数保持原值。
- 补齐了 **611,735 个 import-op 样本**。p50 / p95 / p99 / max 为 **3.607 / 6.649 / 8.967 / 11.511 s**。独立读取 raw 后，逐帧确认 chunk 时间戳加 latency 等于对应切片的 commit return。复用的 B6 资格检查所读取的 keystroke 组一直有数据，生产 reporter 现在也会核对 import-op 样本数。[原始数据交叉核对](/tmp/p2d3-diag-p2d3b1/independent-diagnostic-checks.json)
- 旧 `import_final` 的 **1.538 s p95** 混计了冷回放、`visible()` 和字符串转换。修正计时口径后，本轮 `visible()` p95 为 **20.914 ms**，B6 为 **37.158 ms**。冷回放单列，p95 为 **2,395.262 ms**，并与本轮最慢 keystroke 的排队区间重叠约 **2.387 s**。冷回放仍用于 oracle 校验。
- 独立饱和命令在 Mac 上 20 秒完成 **3,909** 个事务和同数后端同步调用，两种每秒速率的 p50 / p95 / p99 / max 均为 **197 / 200 / 201 / 201**。容器计时前的独立步骤完成 **20,714** 个事务和同数同步，每秒速率对应为 **1,052 / 1,078 / 1,082 / 1,082**。两次均退出 `0`。[Mac 输出](/tmp/p2d3-diag-p2d3b1/measurements/mac-saturation.json) · [容器输出](/tmp/p2d3-diag-p2d3b1/docker/saturation.json)

## 验收与交付

**11 条指定验收命令全部退出 `0`**。Workspace 为 **821 通过、13 忽略**，ledger debug 为 **319 通过**，release hot/integrity 为 **344 通过**，bench metrics 为 **87 通过、1 忽略**。Metrics `--list` 退出 `0`，列出 **88 项**。[逐命令日志和退出码](/tmp/p2d3-diag-p2d3b1/acceptance.md) · [完整 `--list`](/tmp/p2d3-diag-p2d3b1/acceptance/current/12.log)

```text
test lifecycle::hot_budget_small_drops_each_judging_replica_between_transactions ... ok
test spike2::production::tests::p2d3_import_op_samples_end_at_the_slice_commit ... ok
test spike2::production::tests::p2d3_d44_counts_admissions_only_in_each_segment ... ok
```

D44 新测试通过实际 store 构造混合尝试，检查重复帧、拒绝回执和 waiting claim 均未增加分母，并逐段核对 setup、warm-up、window 和 import 的统计。

共改动 **21 个文件**，范围为 bench harness、Docker 流程和 README、ledger 的 `store-metrics` 测量入口、charge 系数及 hot 测试。[完整文件清单](/tmp/p2d3-diag-p2d3b1/files-changed.txt) · [容器启动命令](/tmp/p2d3-diag-p2d3b1/docker.command)

正式运行留给 owner review 后执行。其余测量留在后续 handoff，所有本轮证据均保存在 `/tmp/p2d3-diag-p2d3b1/`。
---

## P2d-3b-2

已实现并运行全部 10 个剩余测量。Mac 结果按共享机器诊断记录，容器五项后置测量最终均退出 0，要求的 10 条验收命令也全部退出 0。改动保留在 `p2d-measure` 工作树，HEAD 仍为 `a7b164e2c`。

[完整报告、逐项命令与输出](/tmp/p2d3-diag-p2d3b2/report.md) · [独立复算](/tmp/p2d3-diag-p2d3b2/independent-verification.json) · [验收退出码与计数](/tmp/p2d3-diag-p2d3b2/closeout.log)

| 行 | 实测结果 |
|---|---|
| M1 | 容器中 `TreePositions` 编码到 176.2 MB、2,689 页，heap 峰值 752.9 MB。`BaseConflict` 编码到 117.5 MB、1,793 页，heap 峰值 679.7 MB。两者的 cgroup 峰值均达 768 MB，正常退出。Mac 的 `BaseConflict` 最后一次 RSS 达 787.9 MB。 |
| M2 | 不可见 move 后拒绝、唤醒 tree move 后进入 `waiting`，两例各丢弃并重载 1 个 text replica，各重放 1 行树日志。其余两例为 0。三档树历史的 `replayed_entries()` 为 1,996、19,996、199,996，计时已拆出扫描、解码、索引和 kernel。clone **0 次、0 B 为 inferred**，依据所有权路径。 |
| M3 | 45,000 份 `g1` 得到 1 个 new、44,999 个 duplicate，共 44 页、1,485,000 B。settlement 0.879 s，整例 1.180 s，heap 峰值 6.78 MB，RSS 峰值 31.9 MB。重开和重发的回执一致。 |
| M6 | 两端使用相同的 10,000 文档 fixture，各检查独立打开副本，cache 正控均通过。literal 检查做了 99,990,000 次查找，产品选择 entry scan。容器中产品检查为 16.0 ms，`read_bytes` 增量为 0。 |
| M7 | Mac 回放 50,867 笔事务，写入 **25,990,897,600 B**。容器回放 16,054 笔事务，写入 **19,585,012,608 B**。逐笔 trace 的写次数、字节和 sync 与后端计数对账，报告包含各 `reach_*` 表的 committed snapshot `stats()`。 |
| M8 | 一次 `rebuild_derived` 用时 75.43 s，heap 峰值 391.6 MB，写入 7,648,884 个 reach row。报告列出了各类主表读取量。前后稳定回答的摘要一致。 |
| H4 | 15 个样本均符合预期。budget 0、强制 miss 和 eviction 后首次访问各扫描完整文档历史，warm hit 和 eviction 后第二次访问均扫描 0 行。100,000-op 的三个 miss 为 535–707 ms，两次 hit 为 3.95 和 5.66 ms。 |
| A1 | 所有样本 `judgment_kernel_walk_steps = 0`。三档 tree chain 各为 1 个问题、2 次索引读取。text cover 为 2/3，tree V4 为 1/3。三档 Group F 用例也逐名通过。 |
| K6 | Mac dirty full / quick reopen 分别为 15.80 s / 89.1 ms，容器为 13.54 s / 118.0 ms。两端均验证了 SIGKILL、redb 恢复标记、I4 行数和随后的 clean reopen。 |
| S3 | P1 原顺序的 10 个输入均通过 D44 平均值门槛，逐 op 的链、位置和节点计数与 P1 OwnDagOnly 对齐。最大的平均值为 **164.933 B/op** 和 **0.50830 leaf/op**，各输入的平均值、最大值和 L/R 链数见 [S3 明细](/tmp/p2d3-diag-p2d3b2/mac/s3-final.json)。 |

**M7 的 owner item 8 仍为 unverified。** redb 5.0.0 的 `flush_lowest_priority` 向 backend 交付 offset 和 bytes，页可能在提交发布 table root 之前已刷出、释放或复用。容器 trace 实测有 496,588 次事务内重复页覆盖，全部在 header 页之外。现有 trace 缺少写入时的表身份与分配代次，准确归属需要 redb 内部观测。Mac 原始 JSON 的函数名笔误已在最终代码和报告中更正。

短容器 worker 退出 0，五段导入均完成。原 reporter 因其中两段错过计划到达时刻而退出 1，timed verdict 保持 `invalid`，正式 D44 尚未评估。后置步骤使用同一 cut 完成。M7 首次在受限容器内重建 setup 时触发 OOM，后来将 setup 移至独立准备进程，受 768 MB 限制的回放退出 0。初跑的脚本读取错误也保留在证据中，重试使用了固定脚本副本。

| 验收测试 | 退出码 | 通过 / 失败 / 忽略 |
|---|---:|---:|
| workspace | 0 | 821 / 0 / 13 |
| ledger `store,testkit` 含 ignored | 0 | 319 / 0 / 0 |
| release `hot` + `integrity` 含 ignored | 0 | 345 / 0 / 0 |
| bench `metrics` | 0 | 92 / 0 / 1 |

`fmt`、四项要求内的 Clippy 检查与 feature tree 检查均退出 0。新增测试 `p2d::writes::tests::m7_counts_cross_page_and_rewritten_page_spans` 在 `--list` 中逐名核对，结果为 `ok`。release 的 324 个 hot 和 21 个 integrity 测试也逐名核对通过。

文件改动集中在 [bench 命令及 README](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/README.md)、[容器主流程](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/run-spike2-ledger.sh)、[独立后置流程](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/run-spike2-measurements.sh) 和 ledger 的 `store-metrics` 仪器。完整路径清单见报告。初始跨文件搜索返回了禁读小节的一条匹配摘要，该条未用作实现或验证依据。
---

## P2d-3c

**P2d-3c 已完成。** 从 `p2d-measure` 的 `cd560fafa` 加工作树补丁跑了一次全长 `diagnostic`。worker、reporter 和全部后处理均退出 `0`，reporter 判定 `valid`，D44 判定 `pass`。官方 D40 尚未执行。

按键 p99 从 **45.542 ms** 降到 **12.366 ms**，最大值从 **2.400 s** 降到 **29.353 ms**。五段导入在最后一次 commit return 后 **3.083–5.208 µs** 发出 done。新增采样同时确认，**全程 VmHWM 仍包含最终热文档核对阶段的峰值**。核对前为 `399,093,760 B`，核对及收尾后升至 `459,976,704 B`，写出 raw 后没有再升高。 [完整诊断](/tmp/p2d3-diag-p2d3c/diagnostic-report.md) · [原始报告](/tmp/p2d3-diag-p2d3c/docker/results/spike2.json) · [24 项独立复算](/tmp/p2d3-diag-p2d3c/independent-checks.json)

### 有效性与 D44

- **环境与负载通过。** Apple M6，Linux/arm64、ext4、CPU `0,1`，内存和 memory-swap 均设为 `768000000`。120 s warm-up、30 min 窗口，导入位于窗口第 5、10、15、20、25 分钟。worker 启动前 Mac 接着 AC，`uptime` 为 `12:02 up 33 days, 9:12`，load average `4.82 / 3.70 / 3.91`。193 次 Low Power Mode 采样均为 `0`。 [宿主证据](/tmp/p2d3-diag-p2d3c/docker/host)
- **身份与完整性通过。** 候选补丁与验收源码逐字节一致。构建、输入摘要、CID、退出状态、raw 和 seal 均通过校验。`29,941/29,941` 个请求的身份、commit、durable receipt 和 viewer completion 对齐。窗口按键 `24,270/24,270`，无遗漏、额外、重复或错配。redb positive control 为 `26` hits、`6` misses。 [worker 回执](/tmp/p2d3-diag-p2d3c/docker/results/18f102e976864ad3-1.receipt.json)
- **内容与安全边界通过。** 8 个 hot rope 的起点和终点均通过核对。5 段导入的 admitted count、oracle SHA-256 和最终精确文本均匹配，全部赶在下一次计划到达或窗口结束前完成。`611,735` 个 import-op 样本逐条对齐切片 commit return。异常、拒绝、暂存、等待、重复、OOM 和 swap 均为零。 [复算结果](/tmp/p2d3-diag-p2d3c/independent-checks.json)

D44 全流共 **1,108,076 ops**、**342,940 新叶行**，即 **0.309491 leaves/op** 和 **156.504124 B/op**，均低于上限。redb 为 `363,581,440 B`，相当于 D44 计量值的 **2.0966×**，低于 `4×`。 [分段结果](/tmp/p2d3-diag-p2d3c/diagnostic-report.md)

### 延迟、内存与导入

| 按键延迟（ms） | N | p50 | p95 | p99 | 最大 |
|---|---:|---:|---:|---:|---:|
| 3c 窗口整体 | 24,270 | 5.027 | 8.682 | 12.366 | 29.353 |
| 3b1 窗口整体 | 24,270 | 4.040 | 10.489 | 45.542 | 2,399.914 |
| 3c 导入期间 | 1,695 | 7.523 | 13.461 | 14.531 | 22.131 |
| 3b1 导入期间 | 2,762 | 6.613 | 13.378 | 905.755 | 2,399.914 |

旧 run 最慢按键与导入冷回放重叠 **2.387 s**。现有修复把这段回放移到独立 reporter。新 run 最慢按键发生在导入区间外，其中 **24.468 ms** 是唤醒延迟。导入切片补帧也让同一批帧的切片数从 `20,926` 降至 `9,798`，中位数从 `29` 增至 `59` 帧。导入耗时下降同时包含结束处理移出和切片效率变化。 [旧诊断时间线](/tmp/p2d3-diag-p2d3b1/independent-diagnostic-checks.json) · [新 raw](/tmp/p2d3-diag-p2d3c/docker/results/18f102e976864ad3-1.raw.jsonl)

| 峰值（B） | 3c 核对前 | 3c 全程 | 3b1 全程 |
|---|---:|---:|---:|
| Worker VmHWM | 399,093,760 | 459,976,704 | 472,768,512 |
| Allocator run peak | 280,235,559 | 354,382,729 | 356,193,321 |
| Cgroup peak | — | 768,000,000 | 768,000,000 |

3c 最终核对及收尾阶段使 VmHWM 增加 **60,882,944 B**、allocator run peak 增加 **74,147,170 B**。3b1 缺少同一采样点，因此无法按这个边界分解旧峰值。两次都触及 cgroup 限额，3c 的 OOM 事件、OOM kill 增量和 swap 均为 `0`。

| 导入 | 3c done（启动后 s） | 3c 到达至 done（s） | 3b1 到达至 done（s） | 3c `writer_ns`（换算为 s） |
|---|---:|---:|---:|---:|
| S2 | 431.753 | 11.753 | 13.388 | 11.462 |
| S3 | 735.245 | 15.245 | 39.597 | 14.963 |
| C1 | 1,052.344 | 32.344 | 52.513 | 31.762 |
| A1 | 1,332.162 | 12.162 | 26.301 | 11.883 |
| automerge-paper | 1,675.179 | 55.179 | 69.955 | 54.136 |

生产 done 和 `writer_ns` 均止于 end marker。B6 的 `completed_s` 和 `writer_ns` 还包含最终 `visible()` 与驱逐，两套口径无法直接比较。

**M4** 窗口 offered/completed 均为 `28,160`，即 **15.644 req/s**。全程完成 `29,941` 个请求，每请求 `1` op，重试、waiting 和 drain 均为 `0`，backlog 峰值 `20`。导入活跃期 **4,829.06 frames/s**，整窗 **339.85 frames/s**。切片 writer p95 **14.237 ms**，Immediate commit p95 **10.178 ms**。独立饱和测量完成 `20,830` 次事务和同数 fsync，每秒中位数均为 `1,040`。 [M4 完整分布](/tmp/p2d3-diag-p2d3c/diagnostic-report.md) · [饱和原始结果](/tmp/p2d3-diag-p2d3c/docker/saturation.json)

### 后处理

| 步骤 | 退出码 | 实测结果 |
|---|---:|---|
| M1 | 0 | 两种 detail 各 26 样本，最大编码 `176,173,904 B` 和 `117,465,330 B` |
| M5 cold | 0 | 8 个文档、160 样本，judging / visible p95 `1,069.891 / 1,078.574 ms` |
| M6 | 0 | NotInPast `4.319 ms`，literal `13.680 s`，scan `5.984 ms`，product `7.309 ms` |
| M7 setup | 0 | `466,400` setup ops，五段输入均验证通过 |
| M7 | 0 | `39,739` 个事务回放，`5,880,385` 次写入、`23,937,554,880 B`、`39,740` 次 sync，与 backend counters 对账通过 |
| K6 | 0 | full dirty / clean `14.374 s / 286.063 ms`，quick dirty / clean `64.996 / 74.512 ms` |

[各步骤 JSON、日志和退出码](/tmp/p2d3-diag-p2d3c/docker/results/measurements) · [M7 写入跟踪](/tmp/p2d3-diag-p2d3c/docker/results/measurements/m7-writes.jsonl)

### 改动与验收

- [worker.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/worker.rs:942) 在最终核对前采样。[harness.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/harness.rs:2736) 并列输出两种峰值，并声明 `materialize_import_final*` 未测。
- [setup.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/setup.rs:359) 为每段 oracle 的 UTF-8 文本记录 SHA-256。[report.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/report.rs:327) 对照启动回执校验，摘要缺失或不符都会使报告无效。
- [README.md](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/README.md:233) 说明生产与 B6 的计时边界。[tests.rs](~/gitclone/Deve-Notebook-p2d/crates/deve-proto-bench/src/spike2/production/tests.rs:1207) 新增两项测试。

| 验收命令 | 退出码 | 输出摘要 |
|---|---:|---|
| `cargo fmt --all --check` | 0 | 无输出 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | 0 | 0 errors / 0 warnings |
| `cargo test --locked --workspace` | 0 | 821 passed / 0 failed / 13 ignored |
| `cargo clippy --locked -p deve-proto-bench --all-targets --features metrics -- -D warnings` | 0 | 0 errors / 0 warnings |
| `cargo clippy --locked -p deve-proto-bench --all-targets --features measurement-fixtures -- -D warnings` | 0 | 0 errors / 0 warnings |
| `cargo test --locked -p deve-proto-bench --features metrics` | 0 | 94 passed / 0 failed / 1 ignored |
| `cargo test --locked -p deve-proto-bench --features metrics -- --list` | 0 | 95 tests / 0 benchmarks |
| `cargo tree` metrics 正向 feature 检查 | 0 | `cache_metrics` 命中 1 行 |
| `cargo tree` workspace 排除 feature 检查 | 0 | 两个指定 feature 均为 0 命中 |

两条 feature 管道均启用 `pipefail`，两个新测试均在 `--list` 中出现。 [完整命令、退出码及日志](/tmp/p2d3-diag-p2d3c/acceptance.md)

```text
test spike2::production::tests::p2d3_report_carries_memory_peaks_before_the_end_check ... ok
test spike2::production::tests::p2d3_tampered_import_oracle_file_invalidates_the_report ... ok
```

诊断采用默认 `192,937,984 B` replica budget，复用经摘要核对的现有 trace。改动保留在工作树。最终数据库、输入帧和原始证据已保留，本次生成的后处理工作副本已清理，命名卷占用从 `19,321 MiB` 降至 `2,058 MiB`。 [清理记录](/tmp/p2d3-diag-p2d3c/volume-cleanup.log)
---

## P2d-3d

P2d-3d 的测量复核已完成，**13 条验收命令均退出 0**。Owner item 8 可以使用 M7 已验证的提交快照归因。完整历史逐表写入量仍为 `unverified`。M8 的加强摘要也发现了真实差异，完整重建一致性仍为 `unverified`。[完整回执、变更文件、重跑命令和输出](/tmp/p2d3-diag-p2d3d/report.md)

### M7 与 owner item 8

在 Mac 上重放了 **39,739 笔事务**。每笔提交后，从 redb 5.0.0 的 durable primary slot 遍历用户表和系统表目录，按 buddy order 展开文件页，将每页的最后一次写入归到已提交快照。逐笔重算与 backend hook 对齐，整文件计数也与 P2d-3c 容器结果一致。

| 已归属的最后写入 | 页数 |
|---|---:|
| `reach_L_op` | 1,295,354 |
| `reach_L_chain` | 119,365 |
| `reach_L_node` | 37,077 |
| `reach_L_revoke` | 0 |
| `reach_R_op` | 1,287,815 |
| `reach_R_chain` | 119,365 |
| `reach_R_node` | 36,285 |
| 其他表、目录、系统状态和 header | 2,471,962 |

**5,367,223** 个已归属页，加上 **3,877** 个提交时不可达的最后写入和 **509,664** 次被后续写入覆盖的页访问，等于 **5,880,764** 次整文件页访问。

重复写入来自提前写回后的再次修改或地址复用。redb 的 `Immediate` 提交结束后可执行非持久化 epilogue，留下写缓冲标记。下一笔事务读缺页时，`flush_buffered_pages` 可以写回共享缓冲中的当前脏页。第 5 笔事务的调用栈确认了这条取页路径。最终根无法恢复被覆盖或已不可达版本的表归属。轨迹和计数共用一个 hook，对账验证的是采集窗口完整性。 [M7 输出](/tmp/p2d3-diag-p2d3d/m7.json) · [逐笔重算](/tmp/p2d3-diag-p2d3d/m7-independent.json) · [redb 取页路径](~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/redb-5.0.0/src/tree_store/page_store/cached_file.rs:851) · [提交 epilogue](~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/redb-5.0.0/src/transactions.rs:2074)

### 其余结果

- **M8** 重建执行、稳定投影、8,896 对候选的 L/R 答案和单行破坏负对照均为 `verified`。保留在摘要里的四个 reach 分配计数器都发生了变化，例如 L/R 的 `next_chain` 均从 `30,337` 变为 `26,933`，因此完整摘要不相等。重建用时 **41.134 秒**。[M8 输出](/tmp/p2d3-diag-p2d3d/m8.json)
- **M5、M6、H4** 均用最终 Mac 二进制重跑。M5 补齐 160 个冷加载样本，M6 四组检查通过，H4 的 15 组、75 次采样均通过驻留和重放断言。10⁴ warm hit 最大值为 **29.0 ms**，10⁵ 组仍有一次 **208.3 ms**。时延均作为共享主机诊断。[Mac 命令、结果和负载记录](/tmp/p2d3-diag-p2d3d/mac-evidence.json)
- **后置脚本** 逐项记录 worker verdict。无效运行的输出标为 `diagnostic_of_invalid_run`，有效运行的后置失败用退出码 `3` 表示。四种模拟流程均通过。P2d-3c 的五项容器后置测量已通过当时提交的脚本，均退出 0。[脚本验证](/tmp/p2d3-diag-p2d3d/procedure-tests.log) · [容器证据](/tmp/p2d3-diag-p2d3d/container-evidence.json)

**S3 输入偏差。** 首次额外复跑误用可写方式打开了 P2d-3b-2 的两份 P1 副本，改变了文件级摘要。已用本轮新副本补跑。只读核对确认旧副本四张用户表的所有可达页与 P1 原件逐字节一致，10 组图摘要和 D44 分布也与历史结果一致。旧副本未再写入。[偏差与核对证据](/tmp/p2d3-diag-p2d3d/s3-incident.json)

验收计数为 workspace **821 通过、13 忽略**，ledger debug **319 通过**，release hot／integrity **324／21 通过**，bench 两套 feature 各 **96 通过、1 忽略**。四条 Clippy 和三个 feature gate 均通过。两项新增 Rust 测试的实际结果如下。[逐条验收命令、退出码与计数](/tmp/p2d3-diag-p2d3d/acceptance.md)

- `test p2d::writes::tests::m7_distinguishes_early_writeback_from_ordered_drain ... ok`
- `test p2d::redb_pages::tests::m7_walks_redb_committed_directory_and_buddy_leaf ... ok`

改动保留在 `p2d-measure` 工作树，HEAD 仍为 `c66d257cb`。本轮创建的数据库副本已清理，原始轨迹、二进制和验收日志均保留。
---

## P2d-3e (summary)

P2d-3e 已完成。唯一一轮全长 Linux/arm64 容器诊断判定为 **`valid`**，D44 判定为 **`pass`**。worker、reporter、launcher 和五项 post-run 均退出 0。五项输出的 `machine.source` 与最终候选构建一致，`run_validity` 均为 `valid`。

| 项目 | 实测结果 |
|---|---|
| D44 | 1,108,076 个 admitted op，平均 0.309520 新叶/op、156.423271 B/op，低于 4 和 256 的界限。单 op 最大值分别为 6 新叶和 1,480 B。redb 为 D44 字节数的 2.0957×。 |
| 键击和内存 | 24,270 次窗口键击，p95 **9.029 ms**。worker 整轮 VmHWM **460,668,928 B**，结束检查前 **399,810,560 B**。OOM、OOM kill 和 swap 均为 0。 |
| 导入 | 五项共 611,735 帧，全部按计划完成，oracle 全部匹配。 |
| M7 | 最终容器的 reach 页访问区间为 **2,916,772–3,429,737**，占全部页访问的 **49.2693%–57.9342%**。已提交 last writes 标为 `verified`，精确逐表历史标为 `unverified`。旧 Mac trace 重算区间为 2,895,261–3,408,802。 |

M8 的稳定摘要和 8,896 对抽样答案一致，包含 42 对同文档并发。已签名传递祖先的假阴性为 0，四个分配计数器均通过行不变量检查。一行 L 负控使一个已知正例翻转。S3 的 10 个 D44 输入全部通过，8 张用户表摘要与事故记录一致。容器诊断后再次核对，`target/p1` 的哈希和 mtime 清单仍与 S3 前相同。两项 Mac 耗时均按共享机器诊断记录。

**13 条验收命令全部退出 0，10 项程序模拟测试全部通过。** 逐项修复、14 个改动文件、每条命令的计数和新测试结果均已归档。N9 采用省略 overflow-checks 字段的选项，N10 按要求仅记录。改动保留在 `p2d-measure` 工作树，HEAD 为 `87718b9d5`。本轮卷和镜像已删除，P2d-3c 卷已确认保留。正式轮次由 owner 排期。

[完整报告](/tmp/p2d3-diag-p2d3e/report.md) · [修复明细与文件清单](/tmp/p2d3-diag-p2d3e/fixes.md) · [验收台账](/tmp/p2d3-diag-p2d3e/acceptance.md) · [容器原始报告](/tmp/p2d3-diag-p2d3e/docker/results/spike2.json) · [程序测试输出](/tmp/p2d3-diag-p2d3e/procedure-tests-final.log) · [清理记录](/tmp/p2d3-diag-p2d3e/cleanup.log)
---

## P2d-3e (full report)

# P2d-3e 验证结果

唯一一轮全长容器诊断的有效性为 `valid`，D44 诊断判定为 `pass`。worker、reporter、launcher 分别退出 0、0、0。五项 post-run 均退出 0。 [完整报告](/private/tmp/p2d3-diag-p2d3e/docker/results/spike2.json) · [worker raw](/private/tmp/p2d3-diag-p2d3e/docker/results/18f11c388f466531-1.raw.jsonl) · [worker receipt](/private/tmp/p2d3-diag-p2d3e/docker/results/18f11c388f466531-1.receipt.json) · [launcher 日志](/private/tmp/p2d3-diag-p2d3e/docker-launch.log) · [独立复核](/private/tmp/p2d3-diag-p2d3e/container-checks.json)

基线为 `p2d-measure` 的 `87718b9d5fe818e0e043ee313447c4a80a994276`。容器 candidate digest 为 `28d081d32ed7f027372cd814196ba5ac7e00c7c617d79bb23e9e0f9fcd0eb0cc`。它绑定了最终补丁和未跟踪文件归档，worker receipt 同时绑定了运行二进制。镜像与五项 post-run 的源码身份已核对。 [最终补丁](/private/tmp/p2d3-diag-p2d3e/accepted-source.patch) · [容器构建清单](/private/tmp/p2d3-diag-p2d3e/docker/diagnostic-build.sha256) · [脚本清单](/private/tmp/p2d3-diag-p2d3e/launcher-scripts.sha256)

环境为 Linux/arm64、ext4、768,000,000 B 内存、零 swap、CPU 0,1。预热 120 s，测量窗口 30 min。以下时间是共享 Mac 上 Docker Desktop 的 diagnostic。正式轮次由 owner 安排。 [实际命令](/private/tmp/p2d3-diag-p2d3e/docker.command) · [启动前 uptime](/private/tmp/p2d3-diag-p2d3e/uptime-before-launch.txt) · [启动前电源](/private/tmp/p2d3-diag-p2d3e/power-before-launch.txt) · [启动前电源设置](/private/tmp/p2d3-diag-p2d3e/power-settings-before-launch.txt) · [worker 前后和窗口内电源证据](/private/tmp/p2d3-diag-p2d3e/docker/host)

Mac 在 launcher 和 worker 启动前的 1 分钟负载分别为 13.81 和 7.06。worker 前后均为 AC 供电。从 worker 启动前到退出后共 193 条低电量模式采样，读数均为 0。 [worker 前 uptime](/private/tmp/p2d3-diag-p2d3e/docker/host/uptime-before.txt) · [电源模式采样](/private/tmp/p2d3-diag-p2d3e/docker/host/pmset-window.txt)

逐项修复、标签和 14 个改动文件见 [修复明细](/private/tmp/p2d3-diag-p2d3e/fixes.md)。

## D44 和 D41

整条 admitted 流有 1,108,076 个 op。L/R 合计平均 0.309520 新叶/op 和 156.423271 B/op，各自界限为 4 和 256。新叶数与 D44 字节数的单 op 最大值分别为 6 和 1,480 B。逻辑字节 250,164,960 B。reach 表的 redb 存储、元数据和碎片合计 363,241,472 B，为 D44 173,328,872 B 的 2.0957×。4× 检查未触发。各表与各文档分项见 [production.d44_measurements](/private/tmp/p2d3-diag-p2d3e/docker/results/spike2.json)。

| 段 | admitted op | 新叶 | 新分支 | D44 B | 逻辑 B |
| --- | --- | --- | --- | --- | --- |
| setup | 466,400 | 208,309 | 1,530,989 | 89,964,620 | 126,233,063 |
| warmup | 1,781 | 708 | 3,084 | 242,000 | 370,338 |
| window | 28,160 | 8,978 | 62,506 | 4,267,928 | 6,365,054 |
| import:S2 | 67,621 | 2 | 1 | 4,327,828 | 7,438,455 |
| import:S3 | 84,636 | 3 | 2 | 5,416,848 | 9,310,224 |
| import:C1 | 146,076 | 124,797 | 1,018,924 | 49,025,256 | 65,542,000 |
| import:A1 | 53,623 | 173 | 622 | 3,458,416 | 6,329,906 |
| import:automerge-paper | 259,779 | 2 | 2 | 16,625,976 | 28,575,920 |

独立计划 29,941 个请求，报告对账 29,941 个请求。键击从计划时刻量到 Immediate commit 后的 viewer rope 应用完成。以下分位按 raw 的 window 与 import 区间重算。

| 键击样本 | n | p50 ms | p95 ms | p99 ms | max ms |
| --- | --- | --- | --- | --- | --- |
| 窗口 | 24270 | 5.119 | 9.029 | 12.779 | 26.868 |
| 导入中 | 1870 | 7.885 | 13.687 | 15.906 | 26.868 |

D41 的窗口 p95 观察值 9.029 ms，目标 16 ms。worker 整轮 VmHWM 460,668,928 B，目标 600,000,000 B。冷回放结束检查前 VmHWM 399,810,560 B。allocator 对应两处的整轮峰值分别为 354,381,433 B、279,400,097 B。cgroup 峰值 768,000,000 B，`oom=0`、`oom_kill=0`、`OOMKilled=false`、swap 峰值 0 B。 [Docker inspect](/private/tmp/p2d3-diag-p2d3e/docker/host/container-state.json) · [raw phase 和 seal](/private/tmp/p2d3-diag-p2d3e/container-checks.json)

## 导入和饱和单 writer


| 导入 | 计划 s | 完成 s | 耗时 s | 帧 admitted / offered | 切片数 | writer s | Oracle / blocked |
| --- | --- | --- | --- | --- | --- | --- | --- |
| S2 | 420.000 | 431.880 | 11.880 | 67,621 / 67,621 | 908 | 11.540 | True / False |
| S3 | 720.000 | 735.449 | 15.449 | 84,636 / 84,636 | 1153 | 15.163 | True / False |
| C1 | 1020.000 | 1055.864 | 35.864 | 146,076 / 146,076 | 2776 | 35.178 | True / False |
| A1 | 1320.000 | 1332.975 | 12.975 | 53,623 / 53,623 | 1013 | 12.659 | True / False |
| automerge-paper | 1620.000 | 1681.403 | 61.403 | 259,779 / 259,779 | 4694 | 60.028 | True / False |

总计 611,735 帧、10,544 个切片，按导入活动区间合计为 4446.72 帧/s。独立单 writer 饱和 20 s、19,169 笔事务、19,169 次数据 sync。每秒桶 p50 为 970 笔事务、970 次 sync。 [饱和样本](/private/tmp/p2d3-diag-p2d3e/docker/saturation.json) · [饱和前 Mac uptime](/private/tmp/p2d3-diag-p2d3e/docker/saturation.uptime) · [M4 切片和逐次导入计数](/private/tmp/p2d3-diag-p2d3e/docker/results/spike2.json)

窗口内按独立计划 offered 15.6444 请求/s，按 viewer 完成计 15.6444 请求/s。整轮 retries 0，waiting 0。 [M4 请求对账](/private/tmp/p2d3-diag-p2d3e/docker/results/spike2.json)

## 容器 post-run


| 步骤 | exit | run validity | 结果 |
| --- | --- | --- | --- |
| m1 | 0 | valid | [m1.json](/private/tmp/p2d3-diag-p2d3e/docker/results/measurements/m1.json) |
| m5-cold | 0 | valid | [m5-cold.json](/private/tmp/p2d3-diag-p2d3e/docker/results/measurements/m5-cold.json) |
| m6 | 0 | valid | [m6.json](/private/tmp/p2d3-diag-p2d3e/docker/results/measurements/m6.json) |
| m7-setup | 0 | setup | [m7-setup.json](/private/tmp/p2d3-diag-p2d3e/docker/results/measurements/m7-setup.json) |
| m7 | 0 | valid | [m7.json](/private/tmp/p2d3-diag-p2d3e/docker/results/measurements/m7.json) |
| k6 | 0 | valid | [k6.json](/private/tmp/p2d3-diag-p2d3e/docker/results/measurements/k6.json) |

五个测量步骤均以 worker 的 report/receipt 绑定 `run_validity=valid`，并记录 `machine.source`。 [命令、uptime、日志、exit、JSON 和容器状态](/private/tmp/p2d3-diag-p2d3e/docker/results/measurements)

| M1 shape | n | 最大 detail B | 最大页数 | allocator 峰值 B | 进程 VmHWM B |
| --- | --- | --- | --- | --- | --- |
| TreePositions | 26 | 176173904 | 2689 | 752966493 | 630169600 |
| BaseConflict | 26 | 117465330 | 1793 | 679704924 | 714268672 |


| M5 cold | n | p50 ms | p95 ms | p99 ms | max ms |
| --- | --- | --- | --- | --- | --- |
| 至可 judging | 160 | 41.221 | 1046.008 | 1049.218 | 1421.815 |
| 至 visible | 160 | 41.723 | 1050.818 | 1054.107 | 1439.646 |


| M6 check | 单次 ms | 逻辑 node 读取 | backend reads | backend B | proc 物理 read B 增量 |
| --- | --- | --- | --- | --- | --- |
| NotInPast | 5.412 | 0 | 2508 | 10272768 | 0 |
| literal | 14047.388 | 99990000 | 1204 | 4931584 | 0 |
| scan | 6.226 | 30000 | 1204 | 4931584 | 0 |
| product | 7.483 | 40000 | 1204 | 4931584 | 0 |

M6 的 product path 使用 entry scan。文件后端读可由 OS 页缓存提供。

| K6 模式 | handle | 单次 ms | redb 完整修复回调 |
| --- | --- | --- | --- |
| full | dirty | 12626.681 | 3 |
| full | clean | 65.114 | 0 |
| quick | dirty | 64.608 | 0 |
| quick | clean | 64.561 | 0 |


## M7 页访问区间


| trace | 全页访问 | reach 下界 | reach 上界 | 占全页访问 |
| --- | --- | --- | --- | --- |
| 既有 Mac P2d-3d | 5,880,764 | 2,895,261 | 3,408,802 | 49.2327%–57.9653% |
| 最终容器 P2d-3e | 5,920,054 | 2,916,772 | 3,429,737 | 49.2693%–57.9342% |

- 容器成功 write 次数为 5,919,679。
- 容器写入字节数为 24,095,669,824。
- 容器sync 次数为 40,486。
- 容器被覆盖的页访问数为 509,049。
- 容器各事务不同页数之和为 5,411,005。

容器 commit 时无法从已提交根归属的 last writes 为 3,916。归属标签 `verified` 依据 redb 5.0.0 durable roots、页格式和两次提交测试。完整历史标签为 `unverified`。上界假定全部被覆盖访问和不可达 last writes 都属于 reach。下界只计有归属的 reach last writes。核对脚本对 calls/bytes/syncs 复算，对二进制产出的 owner 页列表做重加总与划分检查。 [旧 Mac 复算](/private/tmp/p2d3-diag-p2d3e/m7-mac-resum.json) · [最终容器复算](/private/tmp/p2d3-diag-p2d3e/m7-container-resum.json) · [最终容器 JSONL](/private/tmp/p2d3-diag-p2d3e/docker/results/measurements/m7-writes.jsonl)

Mac 的 M7 区间由既有 trace 重算。现行页归属规则沿用 committed roots 对 last writes 的归属，区间公式使用 trace 已记录的归属、重写和残差。最终容器另跑了一次全量 M7 重放。

## M8 重建

M8 与 S3 使用最终补丁的 Mac release metrics 构建。两个命令在 ledger 验收仍运行时完成，耗时均标为共享 Mac diagnostic。 [Mac 源码身份](/private/tmp/p2d3-diag-p2d3e/source-identity.txt) · [Mac 二进制哈希](/private/tmp/p2d3-diag-p2d3e/mac-bin.sha256)

| 索引 | 指标 | 重建前 | 重建后 |
| --- | --- | --- | --- |
| L | next_chain | 30,337 | 26,933 |
| L | next_node | 1,520,972 | 1,459,993 |
| L | chain_rows | 30,337 | 26,933 |
| L | node_rows | 1,520,972 | 1,459,993 |
| L | op_rows | 1,108,076 | 1,108,076 |
| L | sum_chain_lengths | 1,108,076 | 1,108,076 |
| R | next_chain | 30,337 | 26,933 |
| R | next_node | 1,440,608 | 1,421,349 |
| R | chain_rows | 30,337 | 26,933 |
| R | node_rows | 1,440,608 | 1,421,349 |
| R | op_rows | 1,108,076 | 1,108,076 |
| R | sum_chain_lengths | 1,108,076 | 1,108,076 |

两侧 admitted 均为 1,108,076。每侧重建后的 op rows 均等于重建前和 admitted，next_chain 等于 chain rows、next_node 等于 node rows、链长之和等于 admitted。标签为 `re-derived, verified by row invariants`。计数依据是 `reach/disk.rs` 的 reset、Writer::new_chain / allocate 和 `reach/mod.rs::push` 对链长与 op 行的更新。分配数量随拓扑处理顺序改变是源码推断。

1,112 个 questioner 产生 8,896 对候选。签名传递祖先 L/R 分别为 2,224/2,162，重建前后 false 都是 [0, 0]。重建前的 L 双向并发资格覆盖 5,838 对，其中同文档 42 对。必须命中跨链 trie 的正例 L/R 由 [204, 146] 变为 [190, 132]。stable digest 覆盖稳定行、完整可见文本和控制结果，membership digest 覆盖固定抽样，两个 digest 均相等。

负控将被抽样 L 行 `947ee91237ebdcd09061142f91ad470c14960637c56b358c57c7b9df36e11062` 的 chain 写成 18446744073709551615，导致 L 的 1 个已知抽样正例变成 false，membership digest 改变，stable digest 与 allocation 保持一致。覆盖范围为该一行 L，R 控制覆盖为零。重建 40.109 s，重建窗口 allocator 峰值 392,441,807 B，成功 reach puts 7,650,276 次。输入为 P2d-3c 诊断卷的只读导出，valid 标签继承该轮 worker report，SHA-256 `b87a472fc54d110dc602212990a56d9fc8c64d2e49ac188160dc6602602f75b0`。 [M8 输出](/private/tmp/p2d3-diag-p2d3e/m8.json) · [M8 stderr 和 RSS](/private/tmp/p2d3-diag-p2d3e/m8.log) · [M8 前 uptime](/private/tmp/p2d3-diag-p2d3e/m8.uptime)

M8 整次命令的最大 RSS 为 924,844,032 B。重建成功读到 2,216,152 次投影帧、3,464,880 次 op 行、29,941 次 request header、0 次 claim page 和 10,013 次 tree-log 行，含重复读取。 [计数](/private/tmp/p2d3-diag-p2d3e/m8.json) · [整次 RSS](/private/tmp/p2d3-diag-p2d3e/m8.log)

## S3 P1 输入和 D44


| 输入 | redb 打开前的 SHA-256 | 原始 mtime ns |
| --- | --- | --- |
| spike2.redb | 747502acf55d7b41cf5484269db0f8083f7f2cb07945203789b53c4a3ae9afc1 | 1796211644452496832 |
| setup.redb | 680f230d3021a31a348c3c7794134aaaec98ea564175c502db10acce85acbe70 | 1796211611887750928 |
| P1 record JSON | fe20dc57cb1aa678bb17a3e74e1093b2ef7a4a97b655a779f44a5d2f2a8f957f | 仓库记录 |


| 输入 | 用户表 | 可达页 | 可达物理内容 SHA-256 |
| --- | --- | --- | --- |
| setup.redb | doc_ops | 186119 | af750ab7e1f4d58822e6a0cd5b4a8a766b059acc9bd259b65085ab71f86724c3 |
| setup.redb | docs | 194 | 8e03a8650f2576739ec583d54910a72b065c0c68c1cd75fea7f2b512e71ba3c8 |
| setup.redb | meta | 532 | df18bbf47f236d68583c6e7a6826bdf7f794df31655dfc577607899085d588cc |
| setup.redb | ops | 21337 | 7b57b56e34f2b366d69d2a1dae2cf5493f10b071f237747dd4fe2e8e61870af1 |
| spike2.redb | doc_ops | 447351 | 66055d94b200183daf397a3a1d3dca090f1f67218d947d1a22886fbd59cf84b7 |
| spike2.redb | docs | 194 | 86088d9bdeb65727effb5a2c4cba32e8ea2859fd077bf6f907defc938c90d538 |
| spike2.redb | meta | 533 | ae459566d8e2f3f17c98ba539bb3b33b741276d970d1b379328a06933aa0da9e |
| spike2.redb | ops | 50606 | 45b2a44ea67ececf981eecad634140649a10eff9e6ab9c32b83312fb2ab14347 |

全部 8 个摘要及页数与事故记录一致。`target/p1` 的 18 个文件和目录条目的前后清单完全相同，包括文件 SHA-256、mtime ns、大小和 mode。 [前](/private/tmp/p2d3-diag-p2d3e/p1-before.json) · [后](/private/tmp/p2d3-diag-p2d3e/p1-after.json) · [S3 原始输出](/private/tmp/p2d3-diag-p2d3e/s3.json)

| 输入 | ops | 平均新叶 | 最大新叶 | 平均 D44 B | 最大 D44 B | L/R 链数 | D44 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| I1-anchors | 1,108,084 | 0.318585 | 10,009 | 162.522939 | 627,208 | 30340/30340 | pass |
| I2-periodic-anchors | 1,108,186 | 0.319035 | 658 | 162.340203 | 42,280 | 30340/30340 | pass |
| I3-concurrent-anchors | 1,108,079 | 0.318563 | 10,018 | 163.090105 | 692,044 | 30325/30341 | pass |
| I4-cross-doc | 1,108,076 | 0.315231 | 7 | 164.933037 | 61,864 | 30069/30340 | pass |
| I5-governance-chain | 201,119 | 0.508301 | 1,998 | 107.227542 | 120,592 | 1117/1117 | pass |
| I6-anchor-8 | 34 | 0.500000 | 8 | 92.941176 | 544 | 10/10 | pass |
| I6-anchor-64 | 258 | 0.500000 | 64 | 93.860465 | 3,904 | 66/66 | pass |
| I6-anchor-512 | 2,050 | 0.500000 | 512 | 93.982439 | 30,784 | 514/514 | pass |
| I6-anchor-4096 | 16,386 | 0.500000 | 4,096 | 93.997803 | 245,824 | 4098/4098 | pass |
| I6-anchor-10000 | 40,002 | 0.500000 | 10,000 | 93.999100 | 600,064 | 10002/10002 | pass |

逐 op 对照本次可执行文件重跑的 P1 算法。对既存 P1 JSON 做汇总对照。各图 SHA-256、分布、最大值和链数与此前诊断逐项相等。 [Mac 校验](/private/tmp/p2d3-diag-p2d3e/mac-checks.json) · [各图开始时的 uptime 和 RSS](/private/tmp/p2d3-diag-p2d3e/s3.log)

## 验收

修正 P1 的 2PC 读取后，在同一工作树用独立 Cargo 构建目录重跑前三项 workspace 门槛。其余项目使用工作树的常规 Cargo 目录。两组验收完成后才启动容器诊断。

| # | Command | Exit | Actual output and counts |
|---|---|---:|---|
| 01 | `cargo fmt --all --check` | 0 | No stdout/stderr |
| 02 | `cargo clippy --locked --workspace --all-targets -- -D warnings` | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 8.62s |
| 03 | `cargo test --locked --workspace` | 0 | 61 suites, 821 passed, 0 failed, 13 ignored, 0 measured, 0 filtered |
| 04 | `cargo clippy --locked -p deve-ledger --all-targets --features store-metrics,testkit -- -D warnings` | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 2.18s |
| 05 | `cargo test --locked -p deve-ledger --features store,testkit -- --include-ignored` | 0 | 25 suites, 319 passed, 0 failed, 0 ignored, 0 measured, 0 filtered |
| 06 | `cargo test --locked --release -p deve-ledger --features store-metrics,testkit --test hot --test integrity -- --include-ignored` | 0 | 2 suites, 345 passed, 0 failed, 0 ignored, 0 measured, 0 filtered |
| 07 | `cargo clippy --locked -p deve-proto-bench --all-targets --features metrics -- -D warnings` | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 8.19s |
| 08 | `cargo clippy --locked -p deve-proto-bench --all-targets --features measurement-fixtures -- -D warnings` | 0 | Finished `dev` profile [unoptimized + debuginfo] target(s) in 7.05s |
| 09 | `cargo test --locked -p deve-proto-bench --features metrics` | 0 | 15 suites, 98 passed, 0 failed, 1 ignored, 0 measured, 0 filtered |
| 10 | `cargo test --locked -p deve-proto-bench --features measurement-fixtures` | 0 | 15 suites, 98 passed, 0 failed, 1 ignored, 0 measured, 0 filtered |
| 11 | `cargo tree --locked -p deve-proto-bench --features metrics -e features -i redb --prefix none \| tee "$E/feature-tree-$id.txt" \| awk '/redb feature "cache_metrics"/ { found = 1 } END { exit !found }'` | 0 | 1 matching feature lines |
| 12 | `cargo tree --locked --workspace -e normal,features --prefix none \| tee "$E/feature-tree-$id.txt" \| awk '/redb feature "cache_metrics"/ \|\| /deve-ledger feature "store-metrics"/ { found = 1 } END { exit found }'` | 0 | 0 matching feature lines |
| 13 | `cargo tree --locked -p deve-proto-bench --features metrics -e normal,features -i deve-ledger --prefix none \| tee "$E/feature-tree-$id.txt" \| awk '/feature "testkit"/ { found = 1 } END { exit found }'` | 0 | 0 matching feature lines |

完整命令、stdout/stderr、退出码和 feature 树见 [验收台账](/private/tmp/p2d3-diag-p2d3e/acceptance)。

- 09-bench-metrics-test `test p2d::tests::p2d_invalid_run_relabels_results_at_every_depth ... ok`

- 10-bench-fixtures-test `test p2d::tests::p2d_invalid_run_relabels_results_at_every_depth ... ok`

- 09-bench-metrics-test `test p2d::redb_pages::tests::m7_resolves_two_commits_with_unchanged_user_and_pending_free_system_pages ... ok`

- 10-bench-fixtures-test `test p2d::redb_pages::tests::m7_resolves_two_commits_with_unchanged_user_and_pending_free_system_pages ... ok`

程序测试退出 0。

```text
test procedure_valid ... ok (launcher exit 0)
test procedure_invalid ... ok (launcher exit 1)
test procedure_post_failure ... ok (launcher exit 3)
test procedure_invalid_and_post_failure ... ok (launcher exit 1)
test procedure_missing_report ... ok (launcher exit 1)
test procedure_malformed_report ... ok (launcher exit 1)
test procedure_reporter_nonzero ... ok (launcher exit 1)
test procedure_wrong_report_id ... ok (launcher exit 1)
test procedure_wrong_report_raw ... ok (launcher exit 1)
test procedure_invalid_nested_label ... ok (launcher exit 1)
10 procedure tests passed
Evidence: /private/tmp/p2d3-diag-p2d3e/procedure-_un3v0xv
```

容器诊断后再次核对 `target/p1`，18 个条目的清单仍与 Mac S3 前一致。 [诊断后清单](/private/tmp/p2d3-diag-p2d3e/p1-after-diagnostic.json)

本轮 Docker 卷与镜像已在证据复制和复核后删除。P2d-3c 源卷继续保留。 [保留卷 inspect](/private/tmp/p2d3-diag-p2d3e/m8-source-volume.after.json) · [清理记录](/private/tmp/p2d3-diag-p2d3e/cleanup.log)

[各修复项和范围说明](/private/tmp/p2d3-diag-p2d3e/fixes.md) · [清理记录](/private/tmp/p2d3-diag-p2d3e/cleanup.log)
