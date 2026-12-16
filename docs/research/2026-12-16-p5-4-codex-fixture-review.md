> Record. codex-reviewer's review of Claude's mechanical fix to the store's unit fixture (`6c0a3fa99`, `crates/deve-ledger/src/store/tests.rs`). **Disposition: no action.** Its BLOCKER concerns fixture fields that already differed from production at `c75f22a6a`, deliberately (`FailSync`, a 2 MiB cache, an independent `io` counter); it arose because the brief over-stated the contract as "exactly as production". The reviewer's own table confirms that the two changed fields (`db`, `command_reads`) match production. Its NEEDS_VERIFICATION point is covered by P5-4's acceptance commands #7, #8 and #20. Local paths are shortened; links point to the files in the repo, whose line numbers may have moved since.

**BLOCKER — 按 `spec.md` 的字面要求，`6c0a3fa99` 未达到 fixture 与生产构造完全等价。** 提交本身是机械编译修复。它补齐了父提交引入的两个字段变化，且两处初始化都与生产一致。阻塞来自 fixture 原有的 `db` backend 和 `io` 接线差异。我没有发现这些差异改变现有四项断言的执行路径。

## Findings

- **BLOCKER — `db` 和 `io` 存在可观察的生产差异。** Fixture 用 2 MiB cache 和 `FailSync` 构造 redb，生产用 64 MiB cache，在 `testkit` 或 `store-metrics` 下还把同一个 `Arc<Counts>` 接到 `ObservedFile`。Fixture 的 `io` 则是独立的默认计数器。例如，一次实际到达 backend 的 `sync_data` 会增加生产的 `storage_io().syncs`，fixture 的该计数仍为零。在 `testkit` 下，两者发出的底层观察事件也不同。现有测试不读取这些计数或事件，且刻意依赖 `FailSync` 在真实同步入口返回错误。另一个直接反例是，fixture 只写了 `limits` 等初始化数据，把该文件交给 `Store::open` 会因缺少 `meta.schema` 报 `StoreCorrupt`。最小修复是让 `spec.md` 明确允许保留原有的故障注入、最小数据库初始化和观测差异，并要求本次改动的字段与生产一致。如果完整生产等价是硬要求，则应复用生产构造路径，在 backend 同步入口保留故障注入和生产计数接线。 [fixture backend](../../crates/deve-ledger/src/store/tests.rs:89) · [生产 backend](../../crates/deve-ledger/src/store/lifecycle.rs:297) · [同步计数](../../crates/deve-ledger/src/store/backend.rs:193) · [元数据校验](../../crates/deve-ledger/src/store/lifecycle.rs:236) · [redb 5.0.0 backend API](https://github.com/cberner/redb/blob/v5.0.0/src/db.rs#L2479-L2493)
- **NEEDS_VERIFICATION — 编译和运行结果未独立复现。** `evidence.md` 只有退出码陈述。`--all-targets --features store` 会因 self dev-dependency 同时启用 `testkit`，因此这条命令即使成功，也无法证明纯 `store` 库分支通过编译。我用只读 Cargo unit graph 确认了下面六组的实际 feature 选择，未执行编译、Clippy 或测试。最小补证是用固定工具链在该 SHA 上保留无 dev-dependency 的 `store`、`store-metrics` 库检查输出，以及两种实际 fixture feature 集合的定向测试输出。 [Cargo resolver 的 dev-dependency 规则](https://doc.rust-lang.org/cargo/reference/resolver.html#feature-resolver-version-2)

## 逐字段核对

行号对应 `6c0a3fa99`。字段定义、fixture 字面量与生产字面量中的门控逐一对应。 [字段定义](../../crates/deve-ledger/src/store/mod.rs:343) · [fixture 字面量](../../crates/deve-ledger/src/store/tests.rs:120) · [生产字面量](../../crates/deve-ledger/src/store/lifecycle.rs:157)

| 字段 | 额外门控 | Fixture 与 `open_locked` |
|---|---|---|
| `db` | 无 | 同为 `reader::DatabaseOwner::new(db)`，都创建初始开放、零在途读的 gate。传入的 redb backend 与 cache 不同，见阻塞项。 |
| `io` | `testkit` 或 `store-metrics` | 同为默认 `Arc<Counts>`。生产在 open 前创建并接入 backend，fixture 的计数器独立，见阻塞项。 |
| `repo` | 无 | Fixture 从固定公钥和零 nonce 算出 `repo`。生产使用经校验的 `pin`。给定相同描述符和 pin，ID 相同。 |
| `root_key` | 无 | Fixture 从 `[1; 32]` 派生。生产从持久描述符读出并校验。给定相同描述符，公钥相同。 |
| `versions` | 无 | 同用 `Versions::new(options)`。Fixture 对固定有效选项 `unwrap`，生产在进入 `open_locked` 前传播错误。默认支持 `[1]`，`testkit` 下模拟版本为空。 |
| `limits` | 无 | 同为 `options.limits`。Fixture 预先写入同一 limits 值，对应的生产空库无需执行提限。 |
| `budget` | 无 | 同为 `options.delivery`。 |
| `retained_delivery_bytes` | 无 | Fixture 为 `0`。生产累加 `Delivery` 表值的字节数，空表结果为 `0`。 |
| `entropy` | 无 | 同为 `options.entropy`。 |
| `tree` | 无 | Fixture 为 `MoveTree::default()`。生产从同一默认值开始，重放空的 tree 日志后仍是该初始状态。 |
| `held` | 无 | Fixture 为 `BTreeSet::new()`。生产扫描 `Docs` 表，空表也返回空集合。 |
| `stopped` | 无 | 同为默认 `Arc<Stop>`，初始为 active。 |
| `hot` | 无 | 同为 `Hot::new(options.replica_budget)`。 |
| `command_reads` | 无 | 同为默认 `ReadCounters`，原子计数全部为零。该测试调用 `deliver`，不会进入创建 `CommandCut` 的命令路径。 |
| `settlement_fault` | `testkit` | 同为默认 `Fault`，初始无注入。 |
| `observations` | `testkit` | Fixture 用默认值。生产 `Observations::new(options.a3_counting)` 在默认选项下等于 `new(false)`，其余状态沿用默认值，open 的 `load` 包装不会累计计数。 |
| `rebuild_fault` | `testkit` | 同为 `false`。 |

## Feature 矩阵与构造点

`store-metrics` 蕴含 `store` 和 `redb/cache_metrics`。`testkit` 自身只启用 `deve-crdt/testkit`。测试构建还会通过 `deve-ledger` 的 self dev-dependency 启用本 crate 的 `testkit`。`Store` 由 `store` 门控，内部测试模块另受 `cfg(test)` 门控。下表由当前 checkout 上的只读 Cargo unit graph 验证，相关 manifests 和 lockfile 与目标提交一致。 [feature 定义](../../crates/deve-ledger/Cargo.toml:19) · [self dev-dependency](../../crates/deve-ledger/Cargo.toml:30) · [Cargo Features](https://doc.rust-lang.org/cargo/reference/features.html) · [Rust 条件编译](https://doc.rust-lang.org/reference/conditional-compilation.html#test)

| 请求 features | 普通库有效 features | 单元测试有效 features | Fixture |
|---|---|---|---|
| none | none | `testkit` | 不编入 |
| `store` | `store` | `store,testkit` | 编入，17 个字段 |
| `store-metrics` | `store,store-metrics` | `store,store-metrics,testkit` | 编入，17 个字段 |
| `testkit` | `testkit` | `testkit` | 不编入 |
| `store,testkit` | `store,testkit` | `store,testkit` | 编入，17 个字段 |
| `store-metrics,testkit` | `store,store-metrics,testkit` | `store,store-metrics,testkit` | 编入，17 个字段 |

- **父提交与修复后的门控。** 在 `52729eb09`，fixture 的非 metrics 分支仍传裸 `Database`，metrics 分支仍引用已移除的 `metrics::DatabaseOwner`，两个分支都漏了 `command_reads`。`6c0a3fa99` 消除了这三个静态错误。`reader`、公开 `Reader` 和命令计数随 `store` 一同编入。`MetricsReader` 只在 `store-metrics` 下编入，包装同一个 `Reader`。Reader 的 `site` 字段、初始化和访问都受 `testkit` 门控，`metrics_close` hook 要求两个 feature 同时启用。目标提交中已无 `metrics::DatabaseOwner` 引用。我在这些符号的门控链上未找到孤立引用。 [Reader 与 owner](../../crates/deve-ledger/src/store/reader.rs:24) · [MetricsReader](../../crates/deve-ledger/src/store/metrics.rs:321) · [命令计数入口](../../crates/deve-ledger/src/store/command.rs:108)
- **断言与其他构造点。** 指定 diff 与 bundle 的 `diff.patch` 逐字节相同。唯一变更是 fixture 字面量里的 `db` 和 `command_reads`，测试体其余部分及四项断言均未变。源码路径仍是首次 `deliver` 的提交错误触发 stop，失败发生在写回 `retained_delivery_bytes` 前，随后 `deliver` 和 `state` 都先检查 stop。crate 中持久化 `Store` 只有这处 fixture 和 `open_locked` 两个直接字面量。`create`、`open`、`open_with_commit` 与 `metrics_open` 最终汇入 `open_locked`。`state.rs` 中的同名 `Store` 是内存账本类型，另由 `Ledger` 用 `Default` 构造。 [四项断言](../../crates/deve-ledger/src/store/tests.rs:143) · [提交和 stop 路径](../../crates/deve-ledger/src/store/mod.rs:638) · [生产构造入口](../../crates/deve-ledger/src/store/lifecycle.rs:26) · [内存 Store](../../crates/deve-ledger/src/state.rs:93)

审查限于这个 fixture、相关构造点和 feature 门控。未运行 P2d/P2e 套件，也未验证父提交的并发行为。工作区未修改。
