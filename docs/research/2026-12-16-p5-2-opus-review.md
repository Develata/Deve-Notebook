> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Independent review of P5-2 (Codex-authored, `08c3557d9..e0fe3ab41`) by a fresh Opus subagent with the codex-reviewer charter. Local paths are shortened; links point to the files in the repo, whose line numbers may have moved since.

# P5-2 评审：派生表 `heights`、`history_order`、`intents`（Opus，独立对抗式）

- **评审对象：** `~/gitclone/Deve-Notebook-p5`，分支 `p5-2-derived-tables`，范围 `08c3557d9..e0fe3ab41`。其中 `84930dd20` 是 store 部分，`e0fe3ab41` 是 `apps/deve` 的一处测试期望。
- **依据：**
  - `docs/work/2-p5.md`：第 139–145 行（P5-2）、owner item 7（第 433 行）、"Eight parts"、"Boundaries"、第 472 和 482 行；
  - `docs/work/2-s1.md`：§3（第 98–133 行）、§4（第 263–310 行），以及 S1 errata 中 U10 的那一行；
  - `docs/work/2-p2b.md` 第 84、152 行；`docs/work/2-p4b.md` 第 331、567 行；
  - `AGENTS.md` 的 Gates。
- **草稿目录：** `<scratchpad>/p5/review-p5-2-1797380522/`。所有改动只在这里的副本里做，原 worktree 未改动。

## 结论

**BLOCK：1 个 blocker。它是门禁缺口，不是代码缺陷，判定只依据 `AGENTS.md` 的 Gates。**

- **没有发现代码缺陷。** 三张表的字节布局、高度定义、唯一投影、open 检查和两种修复，都与签字规格一致。
- **签字规格的测试清单齐全。** P5:145 列出的测试全部存在。集成方报告的两个高度负对照（只看 `parents`；忽略依赖）都被杀死。
- **独立 oracle 与实现一致。** 我写了一个独立的差分 oracle（附录 A，60 行，只改测试），接入已有的随机、崩溃和恢复测试，让它们检查这三张表。在真实代码上，327 个测试全部通过（含 `--include-ignored`）。
- **缺口：** 按提交状态，没有任何随机测试或对照参考实现的差分测试覆盖这三张表。唯一独立于 `project_admission` 的检查，是 `derived_tables.rs` 里的 `expected_rows`：固定夹具，最多 6 个 op，高度手写。因此一个只计入前两个依赖的变异体，能通过全部 327 个测试（317 个常规 + 10 个 ignored），而附录 A 的 oracle 能杀死它。
- **为何仍判 BLOCKER：** `AGENTS.md` 要求，`deve-ledger` 的改动要有 property 或 differential 测试才能落地。如果 owner 认为手写夹具已算 differential，可以把这条降为 SHOULD_FIX。即便如此，附录 A 的修复成本很低，且已验证。

## 发现（按严重度）

### B1 · BLOCKER（门禁）：三张新表没有随机测试或参考差分测试覆盖

**证据：**
- **参考 oracle 未扩展。** `tests/persistent/mod.rs:424` 的 `compare_derived` 是 P2a/P2b 的参考 oracle，约有 10 处调用，覆盖随机投递、随机批次、reopen、崩溃 oracle（`crash/oracle.rs:124`）和 P2b 恢复测试。它只比对 `docs`、`waiting`、`grants_by_grantee`、`revocations_by_grant`、`control_levels`、`heads` 六张表，没有扩展到三张新表。
- **trial 失败比对不含新表。** `tests/settlement/mod.rs:25` 的 `LEDGER_TABLES` 用于 trial 失败后和拒绝后的 "settlement changed ledger tables" 比对（`mod.rs:203–222`、`isolation.rs:138–145`、`storage.rs`），同样不含三张新表。
- **P2b 恢复测试破坏了新表，却不检查恢复结果。** 本次提交把三张表加进了 `reachability/recovery.rs:28–30` 的 `OTHER_DERIVED`，所以 P2b 的两种破坏模式都会破坏它们。但重建之后只调用 `compare(&db)`，也就是 `compare_derived`（`recovery.rs:213–216, 303`），所以这三张表是否恢复正确，从未被检查。
- **读者清单。** 在 `crates/deve-ledger/{src,tests}` 中 grep 表名和 `Tab::Heights|HistoryOrder|Intents`，能读到这三张表内容的只有 `derived_tables.rs` 和 `crash/tests.rs:457` 的杀进程测试。`vectors*.rs` 里的 "intents" 是无关的 JSON 键。
- **剩下的检查：** 一是 `expected_rows`（独立，但只是固定夹具）；二是 online 与 rebuild 的相等比较（不独立，两边都经过同一个 `project_admission`）。

**失效机制：** 高度计算的错误如果只在依赖多、DAG 深或某些随机跨 DAG 形状下才出现，就不会被发现。固定夹具里，任何 op 的第三个依赖都不会改变它的高度，下面变异体能存活就是证明。

**复现：**
- 在副本 `mut1/` 中，把 `crates/deve-ledger/src/store/engine.rs:523` 改成 `dependencies(op).take(2).try_fold(...)`。
- 运行 `cargo test --locked -p deve-ledger --features store,testkit`：exit 0，317 passed（`<scratchpad>/p5/review-p5-2-1797380522/mut1.log`）。
- 再运行 `-- --ignored`：exit 0，10 passed（`<scratchpad>/p5/review-p5-2-1797380522/mut1-ignored.log`）。

**修复（已验证）：** 附录 A，另存为 `<scratchpad>/p5/review-p5-2-1797380522/oracle-extension.diff`。
- **做法：** 在 `compare_derived` 中，从参考 `Ledger` 出发，对每个 admitted op 用备忘递归计算 `h`。依赖取 `parents ∪ auth_deps`；没有依赖时 `h = 0`，否则 `h = 1 + max h(d)`。然后按 S1 §4 的布局生成三张表的期望字节，逐表比对。另外，把三个表名加进 `LEDGER_TABLES`。
- **在真实代码上：** 副本 `ext/`，运行 `-- --include-ignored`，exit 0，327 passed（`<scratchpad>/p5/review-p5-2-1797380522/ext.log`）。
- **在 `take(2)` 变异体上：** 副本 `mut3/` 中，`random::crash_random_delivery` 在 `persistent/mod.rs:522` 失败，报 `heights`：某个 op 期望 5，实际 3（`<scratchpad>/p5/review-p5-2-1797380522/mut3.log`）。
- **注意：** 附录 A 未经 `cargo fmt`，落地前需要格式化。

**影响：** 按字面，`AGENTS.md` 的门禁没有满足。代码本身在已有的随机历史上与独立 oracle 一致。

### S1 · SHOULD_FIX：`DerivedMissing` 与其他派生表缺失时的 `StoreCorrupt`，优先级没有写明，并改变了 P2b、P4b 已测的错误码

**证据：**
- `disk.rs:42` 把三张表声明在 `derived {}` 的最前面。`ReadRows::read`（`disk.rs:98–105`）按 `Tab::ALL` 顺序打开各表，遇到第一个缺失的表就返回。
- **全部派生表缺失的店：** 原来报 `StoreCorrupt("docs")`（`2-p2b.md:84, 152`："`StoreCorrupt`, naming the table"），现在报 `DerivedMissing`。`reachability/recovery.rs:272–280` 的期望已随之修改。
- **pre-P2b 的店：** 原来报 `StoreCorrupt("reach_L_op")`，现在报 `DerivedMissing`。这就是 `e0fe3ab41` 修改 `apps/deve` 的原因。

**判断：**
- 这是 `2-p2b.md:84/152` 与 P5:143/433 之间的规则冲突。P5 是现行契约。owner item 7 写的是，缺少这三张表的店以 `DerivedMissing` 拒绝打开；全部缺失的店属于这种情况，所以现在的行为符合 P5。
- 冲突的解法没有写在任何地方。

**关于 `apps/deve` 的改动：**
- **正确。** 新期望就是实际行为；"refused, logically untouched" 的断言（文件、表名、逐行内容）全部保留，满足 `2-p4b.md:331, 567` 的契约。那份契约没有钉死错误码。
- **必要。** 这是 owner item 7 字面规则的直接结果。不改它，工作区门禁就会失败。
- 它位于 P5-2 的文件列表之外，记录里应当写明原因。

**不对称：**
- 缺表在 `ReadRows::read` 阶段就报错，排在 `LimitsLowered` 和 frame-count 检查之前。
- 行数不足要到 `check_admission_counts` 才报错，排在这两项之后（`lifecycle.rs:114–128`）。
- 两种顺序都可以接受，但都是没有写明的选择。

**修复：**
- **(b) 推荐：** 在 P5-2 的 implementation record 里写明优先级："缺任一 admission 表时，`DerivedMissing` 优先于其他派生表的 `StoreCorrupt`；pre-P2b 店因此报 `DerivedMissing`；admission 行数检查在 frame-count 之后"。owner 可以推翻。同时给 `2-p2b.md:84/152` 加注，说明这一点已被 P5 改变。
- **(a) 备选：** 把三张表移到 `derived {}` 末尾，并撤回两处测试期望。代价是：全部缺失的店会报 `StoreCorrupt("docs")`，与 owner item 7 的字面规则冲突。这一项只读过代码推断，没有运行。

### N1 · NICE_TO_HAVE：没有"行数过多"的测试

- **证据：** 在副本 `mut2/` 中把 `disk.rs:91` 的 `!=` 改成 `<`，317 个常规测试仍全部通过（exit 0；`<scratchpad>/p5/review-p5-2-1797380522/mut2.log`）。
- 已有测试只覆盖行数不足（`derived_open_refuses_each_short_table`）、行数相等（compensating）和零行。
- **修复：** 向某张表多插一行，例如一个不存在的 `OpId` 的 `heights` 行，然后断言 open 返回 `DerivedMissing`。

### N2 · NICE_TO_HAVE：缺少同提交的文档

- **现状：** 本范围内除了 `tests/fixtures/README.md`，没有修改任何文档。
- **为何只是 NICE_TO_HAVE：** P5:472 规定 implementation record 要包含评审，P5-0 的记录也是在评审之后才落地的。
- **剩余要求：** 这份记录必须写明 S1 的裁定，以及 `apps/deve` 那处越界改动的理由。

### N3 · NICE_TO_HAVE：P5-2 自己的 online/rebuild 测试只对三张新表施加两种破坏

- P5:145 要求 "on one store, with P2b's two corruption modes"。`derived_online_and_two_causal_rebuild_orders` 的 wrong-rows 模式只替换三张新表，missing 模式也只删除这三张。
- P2b 的全表两模式在 `reachability/recovery.rs`，但正如 B1 所说，那里不检查这三张表的内容。B1 修复后，这一条自然解决。

### N4 · NICE_TO_HAVE：`derived_recovers_pre_p5_store` 对原文件调用 `inspect_store_copy`

- `derived_tables.rs:164, 173` 直接用 redb 打开 `dir/ledger.redb`，但函数名暗示操作的是副本。
- 测试做的是逻辑比较，结论不受影响。建议先 `fs::copy` 再 inspect，与函数名一致。

### N5 · NICE_TO_HAVE（观察）：重建中的 `CounterOverflow` 不会停止 handle

- `rebuild.rs:48–51` 只在 `Commit` 或 `StoreCorrupt` 时调用 `write_exit(true)`；delivery 路径遇到任何错误都会停止。S1 §3 说 `CounterOverflow` "stops the host"。
- P5-2 给重建新增了一个溢出来源（heights）。事务会 abort，`held`、`hot`、`tree` 在 `result?` 之前都没有被修改，所以状态一致。
- 这是已有设计，记录在此，不要求修改。

## 逐项核对（通过）

1. **布局逐字节符合 S1 §3、§4 和 U10。**
   - `heights` 的值是 `[VERSION=1] ‖ h.to_be_bytes()`，共 9 字节（`engine.rs:531–533`）。
   - `history_order` 的键是 `dag[33] ‖ h_be[8] ‖ OpId[32]`，共 73 字节（`disk.rs:248–253`）。
   - `intents` 的键是 `author[32] ‖ intent[16] ‖ dag[33] ‖ OpId[32]`，共 113 字节（`disk.rs:256–263`）。
   - 两张索引表的值为空。`dag` 由 `bytes::dag` 编码：`00‖0³²`、`01‖0³²`、`02‖DocId`。
   - 高度用大端编码，所以字节序等于数值序；同高度的兄弟按 `OpId` 排序。
   - 附录 A 的 oracle 独立生成了同样的字节。

2. **高度定义正确。**
   - 计算是在 `parents ∪ auth_deps` 上做 `try_fold(0, max(1 + h(d)))`；没有依赖时为 0。
   - 加法用 `checked_add`，溢出时返回 `CounterOverflow`。
   - 依赖缺少 heights 行时，由 `required` 返回 `StoreCorrupt("heights")`。
   - 跨 DAG 的情况由测试里的 `high` 固定：它的 parents 是 `t0`、auth_deps 是 `tm`，高度为 4。

3. **只有一个投影入口。**
   - 写 `dag_log` 的地方只有 `engine.rs:385`，它属于 `Engine::admit`，后者调用 `project_admission`。
   - `Engine::admit` 的调用点有三类：新投递（`:185`）；settle 和 wake（`:437`）；limit raise 经 `raise` → `settle` 到达。
   - 重建走 `reproject` → `project_admission`（`rebuild.rs:257`）。
   - op header 取自参数 `op`，三张表的写入发生在 `reach::admit` 之前。
   - 出错时写事务在 drop 时 abort（redb `transactions.rs:2635–2656`），delivery 同时停止 handle。溢出和缺依赖两种情况，测试都验证了没有任何提交。

4. **open 检查的顺序与语义正确。**
   - 顺序是：`binding`（schema、pin）→ `ReadRows::read`（检查存在性；三张表缺失时报 `DerivedMissing`）→ `LimitsLowered` → frame count → `check_admission_counts` → 加载树 → limit raise。
   - 全程是只读事务，不会创建或填充任何表。
   - `len()` 是 O(1)：`ReadOnlyTable` 的实现在 redb `table.rs:757, 771–773`，调用 `Btree::len`，后者在 `btree.rs:1226–1228`，直接返回 `self.root.map_or(0, |x| x.length)`。
   - `create` 遇到已存在的店会走 `open_locked`，同样被拒。
   - `recover` 只检查 PRIMARY 表是否存在，然后直接 `rebuild`，不做行数检查。
   - 在 `open_locked` 之外打开 redb 的，只有 testkit 的 `inspect_store_copy`（`store/crash.rs:246`）和 proto-bench 的 spike（`deve-proto-bench/src/spike2/store.rs`）。

5. **两种修复都正确。**
   - 离线修复 `recover_derived` 在一个 `Immediate` 事务中完成（`mod.rs:585–589`）。
   - redb 的 `delete_table` 对不存在的表返回 `Ok(false)`（`transactions.rs:1590–1600`），所以 pre-P5 的店可以修复。
   - 在线修复 `rebuild_derived` 会清空 `hot`、重新加载树，并由 `commits::reset` 换上新的 generation。
   - testkit 钩子不会泄漏到产品构建：
     - `cargo tree -p deve -e normal,build,features -i deve-ledger` 只显示 `default` 和 `store`；
     - `cargo clippy -p deve-ledger --features store --all-targets -- -D warnings` 和 `--features store-metrics` 均无警告，覆盖了非 testkit 的 cfg 分支。

6. **测试确实测到了要测的东西。**
   - 两种因果序确实不同：chain 断言能区分 FIFO 和 reverse。
   - 同高度的兄弟按相反顺序投递。
   - 杀进程测试中，`select_barriers` 对未到达的 barrier 和缺少的 middle 都有断言（`crash/tests.rs:56–64`），不会空转；测试比较的是整个 inspection 与 `old` 相等。

7. **fixture 可以复现。**
   - 按 README 从 `08c3557d9` 重新生成：`git archive` 到草稿目录，单独指定 `CARGO_TARGET_DIR`。
   - 结果的 SHA-256 为 `0a03a26669350408fa3075c00425ff66545221a11e2680b0f39f3767ccf12eca`，与提交的文件逐字节一致（`<scratchpad>/p5/review-p5-2-1797380522/fixture-build.log`）。

## 未覆盖

- release profile 下的测试和崩溃套件。
- `store-metrics` 特性下的测试执行（只跑了 clippy）。
- `apps/deve` 的测试没有重跑，只审了 diff。
- Windows；redb 在断电（不同于 kill）下的语义。
- online 重建期间并发读者的行为。
- 三张表的磁盘和内存成本，以及 A3 热路径上每个依赖多出的一次 heights 查找（属于 P5-7 的 `tables`）。
- `derived_tables.rs` 中手写的高度，没有逐项对照 `World` 的定义人工核算。它们与实现一致，而实现在随机历史上与独立 oracle 一致，这只是间接支持。

## 附录 A：oracle 扩展（只改测试，未经 `cargo fmt`）

```diff
--- crates/deve-ledger/tests/persistent/mod.rs
+++ crates/deve-ledger/tests/persistent/mod.rs
@@ -475,7 +475,43 @@
                 .map(move |id| ([key.as_slice(), id.0.as_slice()].concat(), vec![]))
         })
         .collect();
+    // Review-added oracle: S1 §4 heights, history_order, intents from the reference.
+    let mut memo: BTreeMap<OpId, u64> = BTreeMap::new();
+    fn height_of(reference: &Reference, id: OpId, memo: &mut BTreeMap<OpId, u64>) -> u64 {
+        if let Some(h) = memo.get(&id) {
+            return *h;
+        }
+        let op = reference.op(&id).unwrap();
+        let deps: Vec<OpId> = op.parents.iter().chain(op.auth_deps.iter()).copied().collect();
+        let h = deps
+            .into_iter()
+            .map(|d| height_of(reference, d, memo) + 1)
+            .max()
+            .unwrap_or(0);
+        memo.insert(id, h);
+        h
+    }
+    let mut heights_rows = Expected::new();
+    let mut history_rows = Expected::new();
+    let mut intent_rows = Expected::new();
+    for (id, state) in reference.ops() {
+        if state != State::Admitted {
+            continue;
+        }
+        let op = reference.op(&id).unwrap();
+        let h = height_of(reference, id, &mut memo);
+        let dag = dag_bytes(op.target);
+        heights_rows.insert(id.0.to_vec(), versioned(&h.to_be_bytes()));
+        history_rows.insert([dag.as_slice(), &h.to_be_bytes(), &id.0].concat(), vec![]);
+        intent_rows.insert(
+            [op.author.0.as_slice(), &op.intent.0, &dag, &id.0].concat(),
+            vec![],
+        );
+    }
     for (table, want) in [
+        ("heights", heights_rows),
+        ("history_order", history_rows),
+        ("intents", intent_rows),
         ("docs", doc_rows),
         ("waiting", waiting),
         ("grants_by_grantee", grants),
--- crates/deve-ledger/tests/settlement/mod.rs
+++ crates/deve-ledger/tests/settlement/mod.rs
@@ -22,7 +22,10 @@
 const REQUEST_TABLES: [&str; 4] = ["requests", "request_chunks", "rejected_seen", "claim_ops"];
-const LEDGER_TABLES: [&str; 19] = [
+const LEDGER_TABLES: [&str; 22] = [
+    "heights",
+    "history_order",
+    "intents",
     "meta",
     "ops",
     "dag_log",
```
