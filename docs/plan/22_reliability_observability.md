# 22_reliability_observability.md - Reliability & Observability (可靠性与可观测性)

## Metadata

- `Layer`: `Governance Contracts (non-layer ownership-axis slice)`
- `Status`: `Current MUST`
- `Version`: `0.1.0`
- `Last Review`: `2026-08-26`
- `Authority Owns`: `SLO/SLI catalog / telemetry schema / metrics taxonomy / tracing span boundary / observation-to-health mapping / alerting tier 映射 / resilience playbook index`
- `Authority Defers To`: `04_repository#repo-health-and-repair (degraded 状态全集与状态迁移), 03_storage/watcher#watcher-contract (process-local RepoMountState / WatcherFailure), 13_i18n#i18n-error-code-catalog (错误码), 17_tech_stack#performance-profiles-and-feature-matrix (profile), 18_release#runtime-observability (运维观测 endpoint), 21_perf_budget (latency/RSS budget), 06_backup (Remote Projection / Remote Import 状态与 authority 边界)`
- `Counterpart Feature`: `docs/features/operation-coverage.md (release / observability flows)`
- `Counterpart Acceptance`: `docs/acceptance-cases/12_tech_release.md (REL-013)`
- `Primary Code Areas`: `crates/core/src/` 各 runtime 的 tracing / log / metric 实现位置；`apps/cli/src/server/` observability endpoint

## 1. Scope & Authority {#reliability-observability-scope}

本章是**可观测性契约唯一权威**：定义遥测/指标/追踪的结构标准与告警映射。

- **Owns**：SLO/SLI catalog（§2）、telemetry schema（§3）、metrics taxonomy（§4）、tracing span boundary（§5）、observation-to-health mapping（§6）、alerting tier 映射（§7）、resilience playbook index（§8）。
- **Defers To**：health 状态全集与状态迁移规则归 `04_repository#repo-health-and-repair`（本章只做观测→health 的**映射**，§6）；process-local `RepoMountState`、watcher failure 与 cleanup 语义归 `03_storage/watcher#watcher-contract`；错误码定义归 `13_i18n#i18n-error-code-catalog`（§7 只映射 tier）；latency/RSS 目标归 `21_perf_budget`；profile 归 `17_tech_stack#performance-profiles-and-feature-matrix`；运维观测 endpoint 归 `18_release#runtime-observability`；Projection Backup 文件传输合同归 `06_backup`；repo degraded/quarantine 修复路径归 `04_repository#repo-health-and-repair`（§8 Resilience Playbook Index）。
- **边界**：本章 **MUST NOT** 定义 health 状态、错误码、budget 数值或新增调用层；只承载观测/映射/边界声明。

## 2. SLO / SLI Catalog {#slo-sli-catalog}

SLO 目标与其 SLI 度量。Error Budget 耗尽即触发治理动作（降级发布节奏 / 优先修复）。

| SLO | SLI | Target | Error Budget |
|---|---|---|---|
| Edit-ack 可用性 | `ack` 成功率（非 `SYNC_EDIT_REJECTED` 协议错误占比） | ≥ 99.5% / 7d | 0.5% / 7d |
| Edit-ack 延迟 | P99 edit→ack（对照 `21_perf_budget`） | 达标率 ≥ 99% | 1% / 7d |
| Sync 成功率 | sync-transfer apply 成功 / 总尝试 | ≥ 99% / 7d | 1% / 7d |
| Repair 收敛 | repair 后 repo 回到 `Healthy` 占比 | ≥ 95% / 30d | 5% / 30d |
| Cold mount 可用性 | cold mount 成功且 ≤ P99（§ `21_perf_budget`） | ≥ 99% / 7d | 1% / 7d |

SLI 的 latency 阈值唯一引用 `21_perf_budget` §2；本章不复制数值。

## 3. Telemetry Schema {#telemetry-schema}

> P8 (D117): of this section, mutation_outcome is replaced (ipc_commit_errors.rs::ipc_commit_error_no_receipt). The rest stays for Phase 5.

结构化日志/事件字段标准。每条可观测事件 **MUST** 携带下列规范字段；自然语言 message 仅用于人工排查，不得作为分支判断依据。

| Field | Type | 必填 | 语义 |
|---|---|---|---|
| `ts` | RFC3339 | MUST | 事件时间戳 |
| `level` | enum(`error`/`warn`/`info`/`debug`) | MUST | 级别 |
| `runtime` | string | MUST | 产生事件的 runtime（authority/projection/watcher/repair/sync/auth…） |
| `flow_id` | string | SHOULD | 对应 `20_operations_catalog` 的 operation-flow（如 `flow.doc.edit-confirmed-op`） |
| `repo_scope` | string | SHOULD | 当前 repo scope（脱敏后） |
| `scope_nonce` | int | SHOULD | 当前 `scope_nonce`（写路径事件 MUST） |
| `repo_id` | string | SHOULD | repo 机器身份；repo 相关 degraded / repair / lifecycle 事件 MUST |
| `repo_alias` | string | MAY | 当前 host-local alias；仅用于人工识别，不得作为机器身份、metric label 或跨宿主字段 |
| `error_code` | string | 条件 | 失败事件 MUST；取值唯一引用 `13_i18n#i18n-error-code-catalog`，本章不定义 |
| `span_id` / `trace_id` | string | SHOULD | 关联 §4 tracing span |
| `mutation_outcome` | enum | 条件 | repo authority writer 结果：`not_committed` / `committed` / `projection_degraded` / `committed_partial` |
| `recovery_cause` | string | 条件 | typed projection recovery 事件原因；不得携带正文 |
| `connection_epoch` | int | 条件 | browser incoming gap / reconnect / session retirement 事件 |
| `watcher_generation` | int | 条件 | watcher start/stop/failure 事件；只进 tracing，不进入公开 node-role response |
| `watcher_phase` | string | 条件 | typed watcher failure phase；禁止由自然语言 error 解析 |
| `watcher_failure_kind` | string | 条件 | typed repo-local/host-fatal failure kind；禁止字符串分类 host shutdown |
| `cleanup_error` | string | 条件 | stop/final-scan/join cleanup 诊断；不得覆盖 primary error |
| `remote_import_phase` | string | 条件 | prepare/review/apply/discard/repair phase；只取低基数 typed 值 |
| `remote_import_state` | string | 条件 | `Preparing/Ready/Stale/Failed/Applied/Discarded` 的低基数投影 |
| `remote_import_failure_kind` | string | 条件 | typed failure kind；禁止解析 raw detail |
| `cleanup_pending` | bool | 条件 | Remote Import terminal record 是否仍需显式 cleanup |

规则：字段名稳定、snake_case；新增字段 SHOULD 复用既有语义而非另造同义字段。

## 4. Metrics Taxonomy {#metrics-taxonomy}

指标命名与类型规则。命名前缀 `deve_<runtime>_<subject>_<unit>`。

| 类型 | 用途 | 命名示例 |
|---|---|---|
| counter | 单调累计（次数/字节） | `deve_sync_transfer_total`、`deve_ledger_append_failed_total` |
| gauge | 瞬时值（在用资源） | `deve_runtime_rss_bytes`、`deve_pending_overlay_entries` |
| histogram | 分布（延迟/大小） | `deve_edit_ack_latency_ms`、`deve_open_doc_latency_ms` |

规则：
- latency histogram 的 budget 对照唯一引用 `21_perf_budget`；本章不定义阈值。
- 维度标签 SHOULD 含 `runtime` 与（写路径）`repo_scope`；高基数标签（如 doc_id）**MUST NOT** 作为标签。
- repo mutation runtime 至少观测 permit wait/hold latency、committed-degraded/partial 次数、每次 mutation
  enqueue 的 recovery 数；transport 至少观测 critical queue retirement、broadcast lag 与 browser
  incoming gap。doc id、request id 与正文不得作为 metric label。
- watcher runtime 至少观测 aggregate expected/running/unavailable gauge、startup scan pass、reconcile latch、
  terminal failure 与 shutdown cleanup failure；repo id、path 与 generation 不得作为公开或高基数 metric label。
- Remote Import 只使用低基数 aggregate：prepare/apply/failure/cleanup counter、active/cleanup-pending gauge 与 phase latency histogram。`session_id`、revision、`entry_id`、locator、provider host/path、blob path、digest、credential 与 raw detail 禁止成为 metric label或公开 health 字段。
- 周期性 host filesystem / Redb 指标采集必须在 async reactor 之外执行，同一 broadcaster 同时最多存在一次采集；
  shutdown 必须等待已开始的采集结束，不得遗留 detached blocking task。文档计数只能流式扫描 node metadata，
  不得为了一个 aggregate gauge 构造并排序完整文档路径列表。
- 容器内的 runtime resource gauge **MUST** 以当前可见 cgroup hierarchy 为资源域：
  memory 使用当前 cgroup usage；CPU 使用当前 cgroup usage delta，并按可见祖先中最严
  quota 与 effective cpuset 的较小 capacity 归一化到 `0..=100%`。每个 metric 应按
  cgroup v2 → 对应 v1 controller → host `/proc` 的顺序选择完整数据源；usage 或 capacity
  任一不可用时必须整条回退，不得混用不同资源域的 numerator / denominator。cgroup
  namespace 隐藏的宿主祖先不属于进程可观测边界，不得被宣称为已测量的 effective quota。

## 5. Tracing Span Boundary {#tracing-span-boundary}

追踪跨度边界，沿 `00_engineering_constitution` 四层调用链。

- 每个 **Flow Coordination**（第三层）入口开一个 **root span**，span 名 = 对应 `20_operations_catalog` 的 `flow_id`。
- Instruction Interface 与 Execution Domain 内部为 child span；不得脱离 root 单独成树。
- span 属性 SHOULD 含 `flow_id` / `repo_scope` / `scope_nonce`；失败 span MUST 记 `error_code`（引用 `13_i18n`）。
- 跨 Web↔CLI 的写确认链（edit→ack）SHOULD 透传 `trace_id`，使一次用户编辑在前后端可关联。

## 6. Observation-to-Health Mapping {#observation-to-health-mapping}

> P8 (D117): of this section, damage of the ledger or its derived data is replaced (cold_replay/corruption.rs::trusted_corrupt_tree_missing_parent, ipc_fatal.rs::ipc_corruption_stop, cli_recover.rs::cli_recover_derived), and damage of the catalog is retired (R9). The locator, the folder, the watcher and the durable fault stay for Phase 3.

把可观测信号映射到 `04_repository#repo-health-and-repair` §2.4 **已定义**的 health 状态。**状态全集、状态迁移（含 `Degraded* → Quarantined`、`→ Repairing → Healthy`）与准入/禁止规则唯一归该章**；本节只声明「什么观测对应哪个已定义状态」，不新增状态、不定义迁移。

| 观测信号 | 映射到（04 §2.4 已定义状态） |
|---|---|
| structure projection 缺 parent / 断链 / 脏 path cache | `DegradedProjection` |
| Structure Facts authority 引用缺失 / cycle / identity mismatch | `DegradedProjection`（是否升级 `Quarantined` 由 04 repair/quarantine gate 决定） |
| Projection Locator 缺失 / 冲突 | `DegradedLocator` |
| catalog / identity drift / duplicate metadata / blank selector | `DegradedCatalog` |
| durable projection fault pending（writeback / explicit workspace relocation / rebuild interrupted） | `DegradedProjection` 或 `DegradedLocator`，按 fault kind 映射 |
| 全部校验通过、authority 与 projection 一致 | `Healthy` |

迁移条件（如何从 `Degraded*` 进入 `Repairing` 或 `Quarantined`）不在本章定义，唯一见 `04_repository#repo-health-and-repair` §4.3。

watcher start/worker/final-reconcile failure 映射到 `03_storage/watcher#watcher-contract` 的
`RepoMountState::Failed`，**不映射到任何 `RepoHealth::Degraded*`**，也不得写
`DurableProjectionFault`。只有独立 projection/locator evidence 同时成立时，才按上表映射
对应 RepoHealth；不得从 watcher failure 推断 authority 或 projection 损坏。

### 6.1 Remote Import Health Mapping {#remote-import-health-mapping}

> P8 (D117): retired (R7).

`Preparing/Ready/Stale/Failed/Applied/Discarded` 是 Remote Import session state，不是 `RepoHealth`。pre-commit provider/capture/session failure 与 `cleanup_pending` 不映射 `DegradedProjection`，也不得写 projection fault journal；`cleanup_pending` 只是 remove/lifecycle blocker。只有 Ledger transaction 已提交、随后 Projection writeback 失败时，才按既有 `DurableProjectionFault` 映射为 `DegradedProjection`。

### 6.2 DurableProjectionFault Boundary

`DurableProjectionFault` 是 repo-local Redb v4 中的 host-local recovery evidence，用于记录“authority 已提交，但 projection/workspace 物理副作用尚未完成或完成状态未知”的可恢复故障。它的唯一表/API/原子性合同归 `03_storage/projection#durable-projection-fault-contract`；本节只定义观测映射。它的目标是让重启后的 repair runtime 能精确知道要重试什么，而不是从路径名、repo name 或 URL 猜测身份。

它 **不是** ledger authority，不能新增、撤销或改写业务事实；所有重放动作都必须先重新验证 `RepoId`、当前 Projection Locator 与 `.notegit` identity marker。host-local alias 不参与 replay admission。字段、key、codec、typed origin 与 transaction schema 只由 `03_storage/projection#durable-projection-fault-contract` 定义，本章不得复制第二份 schema。

要求：

- `ProjectionWritebackFailed`、`WorkspaceRelocationFailed`、`ProjectionRebuildInterrupted` 这类 ledger-committed 后的物理故障 **MUST** 写入 repo-local durable fault store；Remote Import origin 还必须绑定 exact session/revision/request identity。普通 alias set/import 绝不能创建 fault。
- 进程启动顺序固定为：验证 Redb v4 required tables → 逐 repo 加载
  `PROJECTION_FAULTS` 与 Applied/Pending receipt → 幂等恢复 Pending receipt →
  materialize/scan → 发布 `RepoHealth`。坏 value、RepoId mismatch、required table
  缺失或 settlement 失败必须 fail-closed；无 fault 但仍有 Pending receipt 时不得发布
  `Healthy`。
- repair 成功后必须删除对应 pending fault；不得仅清内存 degraded gate，也不得把历史 Remote Import `Degraded` receipt 改写为 `Written`。
- `ledger/.host/projection-faults.toml` 不再是 live contract；禁止双写、fallback 读取或把一个 host-wide 文件恢复为第二 authority。

## 7. Alerting Tier {#alerting-tier}

错误码 → 告警等级映射。错误码与 HTTP 状态定义唯一归 `13_i18n#i18n-error-code-catalog`；本节只映射 tier，不重定义码或状态。

| Tier | 触发类别 | 示例码（13_i18n） | 动作 |
|---|---|---|---|
| `T1` 紧急 | 5xx；或显式列入的数据完整性/解密失败码 | `STORAGE_PERSIST_FAILED`、`STORAGE_DB_LOCKED`、`SYNC_DECRYPT_FAILED`（数据完整性，显式纳入） | 立即 page + 阻断发布 |
| `T2` 警告 | 409 冲突 / 作用域失效；显式列入的 repo-local 可隔离 503 | `SC_REPO_NOT_SELECTED`、`SC_STALE_SCOPE`、`SC_CONFLICT_TARGET_MISSING`、`SYNC_REPO_UNBOUND`、`SYNC_VERSION_MISMATCH`、`STORAGE_WORKSPACE_INGESTION_UNAVAILABLE` | 工单 + 观察 Error Budget |
| `T3` 提示 | 4xx 客户端可纠正（含 not-found） | `AUTH_INVALID_PASSWORD`、`DOC_NOT_FOUND`、`SC_DOC_NOT_FOUND`、`SC_COMMIT_NOT_FOUND` | 仅记录，不告警 |

某具体码的 HTTP 状态以 `13_i18n#i18n-error-code-catalog` 为准；本表按状态类归 tier，`SYNC_DECRYPT_FAILED` 与 repo-local 可隔离的 `STORAGE_WORKSPACE_INGESTION_UNAVAILABLE` 为显式例外。单 repo watcher `Failed` 或存在local repo但bootstrap零Mounted → `T2`；零local repo的healthy `NoScope`不告警；只有typed host-fatal → `T1`。**health 信号**（非错误码，来源 `04_repository#repo-health-and-repair`）单独映射：`Quarantined` → `T1`，其余 `Degraded*` → `T2`。

Remote Import 映射：provider/prepare/session pre-commit failure 与 cleanup-required → `T2`；stale/blocked/not-found/invalid-state 等 4xx → `T3`；authority apply/storage transaction failure → `T1`；post-commit projection degraded 沿既有 projection fault tier。具体 HTTP 状态仍只引用 `13_i18n`。

## 8. Resilience Playbook Index {#resilience-playbook-index}

> P8 (D117): of the playbooks, the recovery of a repository is replaced (ipc_kills.rs::ipc_restore_request_status; docs/guide/host.md has the steps), and Remote Projection and Remote Import are retired (R7).

可靠性手册索引。Remote Projection / Remote Import 不是 Ledger history disaster recovery：

- Remote Projection locator/profile 与 push：`06_backup#remote-projection-transport-contract`。
- immutable prepare/review/state：`06_backup#remote-import-session-contract`、`05_diff_logic#remote-import-diff-contract`。
- lost-response Apply：重发同一 exact request 并读取 stored receipt；`Pending` outcome 必须从 Ledger 幂等恢复 projection writeback，再单调收敛为 `Written/Degraded`，不得重新 append 或按 UI detail 猜测。
- stale/new remote content：显式 Discard 后重新 Prepare；Refresh 只能读 sealed blobs。
- cleanup：先 dry-run `remote-import repair`，经人工核验后显式 `--apply`；不得自动裁剪 `cleanup_pending`。
- repo 级 degraded/quarantine 后的恢复路径：`04_repository#repo-health-and-repair`。
- workspace ingestion failure 首版 operator recovery：重启服务；不提供 public watcher restart endpoint，具体 failure detail 只查 structured tracing。

本章不复制恢复步骤，只索引权威章节。

## 9. Related Configuration (本章相关配置)

- 运维观测 endpoint（健康/就绪探针、debug 开关）：归 `18_release#runtime-observability`。
- 日志级别 / 采样率配置：定义归 `15_settings`；本章只引用其对 telemetry 输出的影响。
