# C3: the reference ledger wakes pending ops in OpId order, Codex reviews (2026-12-04)

- **Why.** S1 r5 section 6 (D52) has the store wake pending ops in `OpId` order, so that a reopen reproduces the reference's order without new primary data. The reference `Ledger::settle` woke them in arrival order. AGENTS.md requires a cross-model review for a `deve-ledger` change.
- **The change:** `Ledger::settle` keys its work list by `(OpId, position)`. `Ledger::revocations_of` sorts by position, so its arrival-order contract holds. S1 section 6 gains an errata table.
- **Tests,** each shown to fail with its change reverted:
  - `ops_woken_together_take_the_room_in_op_id_order`;
  - `raise_runs_one_work_list_in_op_id_order`;
  - `revocations_of_keeps_arrival_order_when_woken_together`.
- **Gates on the final tree:** fmt, clippy, workspace tests (517 passed, 0 failed, 4 ignored that predate this work), and the wasm build.
- **Reviews** (`gpt-6.2-sol`, high, read-only):
  - **The first** found 1 BLOCKER (`revocations_of` order) and 2 SHOULD_FIX (the raise as one list; the docs). All three were fixed.
  - **The narrow re-review: PASS / no blocker.** Its should-fix items were then applied without another round (`review-convergence-stop-rule`):
    - an index append with the sort at the query, instead of an ordered insert;
    - narrower docs;
    - a misplaced doc comment;
    - S1's order guarantee, narrowed.
- **Paths:** home-directory and scratch paths are redacted.

## 1. First review (verbatim)

**BLOCKER：C3 的工作队列排序正确，但补丁会在限额内改变公开查询 `Ledger::revocations_of` 的返回顺序，违反它按到达顺序返回的契约。**

- **BLOCKER** — [公开查询 `revocations_of`](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:655)、[撤销索引写入](~/gitclone/Deve-Notebook/crates/deve-ledger/src/state.rs:227) — 用 B5 的根签名撤销 `r1`，再构造一条同样撤销 `g2`、理由为 `LeaseExpired` 的撤销 `r2`。按规范编码复算，`r1` 的 `OpId` 以 `435e` 开头，`r2` 以 `e0ad` 开头。按 `r2, r1, g2` 投递，两条撤销先停放，随后一起接纳。旧实现返回 `[r2, r1]`，新实现返回 `[r1, r2]`，因为索引按接纳顺序追加。这个反例完全发生在治理 DAG，授权判定的 `.any()` 结果相同，公开查询的顺序发生回归。最小修复是在公开查询中按记录位置排序，再映射到 `OpId`，并用这三次投递做回归测试。[B5 撤销向量](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:469)
- **SHOULD_FIX** — [S1 §6 升限步骤](~/gitclone/Deve-Notebook/docs/work/2-s1.md:338)、[`raise_limits`](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:512) — S1 的步骤 3、4 可以读成先按 `OpId` 扫完原有 held，再处理新唤醒。反例是已有单字符 `d`，`p`、`r` 都依赖 `d`，`q` 依赖 `p`，三者各插入一个字符，且 `q < p < r`。把首个非法总量从 2 升到 4。参考实现先检查 `q`，接纳 `p` 后把 `q` 放回同一队列，于是接纳 `p,q`；两阶段实现会接纳 `p,r`。我用新夹具的 `d,x,y` 加一条 intent `1033` 的 `q` 复算了这个 ID 顺序，并用独立的状态模型复核了两条轨迹。最小修复是把步骤 3、4 写成同一个动态队列，用这条历史锁定升限结果。
- **SHOULD_FIX** — [模块说明](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:24)、[新测试说明](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_holds.rs:499)、[三层测试说明](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_holds.rs:268) — 新夹具保持相同的触发点，只交换两条停放操作的到达顺序。若先交付 `d`，随后让较大 `OpId` 的操作先到，它会直接占掉最后一个名额，即使最终保存的操作 ID 集合相同。另一个边界是较小 ID 可以在本轮稍后才入队，或像升限反例中的 `q` 一样被重跑两次。当前注释会误导持久层的重开和调度实现。最小修复是明确重开恢复已记录状态，后续同一触发沿用相同限额和队列规则。每轮取**当前队列**最小 ID，并同步更新升限次数、三层测试及 [S1 当前仍写作按到达排序的状态说明](~/gitclone/Deve-Notebook/docs/work/2-s1.md:337)。

**核心行为。** `deliver` 对新增记录完成首次判定后，用反向依赖索引覆盖所有需要重跑的 pending。`raise_limits` 清除文档 hold，并将全部 held 加入初始队列。此后每次状态变化都会把仍 pending 的直接依赖者入队。在 B5 的依赖 DAG 前提下，接纳和拒绝是终态，单次调用内文档 hold 只能重新置位，沿依赖图逐层可得状态变化有限，队列会清空并达到静止。在容量充足的历史中，阶段 7 的拒绝优先级和阶段 8–11 所读的因果过去均未变化。未发现 B5 接纳、拒绝、停放或物化结果的限额内回归。`ops()` 仍按记录位置枚举。Rust 的元组逐字段比较，`pop_first` 取最小键，记录位置只在 ID 相等时参与比较，而存储中每个 ID 只有一条记录。[交付与队列](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:438) · [Rust 元组排序](https://doc.rust-lang.org/std/primitive.tuple.html) · [Rust `pop_first`](https://doc.rust-lang.org/std/collections/struct.BTreeSet.html#method.pop_first)

**成本。** 在本机 64 位布局下，键从 8 B 增至 40 B。每次入队多一次按位置读取记录并复制 32 B ID，树比较改为固定长度字节序比较，单次插入仍为 `O(log W)`，其中 `W` 是队列大小。若一次变化唤醒 `k` 条操作，还要计入 `k` 次入队。初始 `collect` 在锁定的 Rust 1.97 中先收集到临时 `Vec` 再排序，大批量同时唤醒时也应计入这部分峰值。本次未测实际 RSS 或吞吐。[Rust 集合复杂度](https://doc.rust-lang.org/std/collections/index.html#cost-of-collection-operations) · [Rust 1.97 集合源码](https://github.com/rust-lang/rust/blob/1.97.0/library/alloc/src/collections/btree/set.rs#L1412-L1429)

**验证边界。** 从 `/tmp` 运行现有测试二进制，`ledger_holds` 7/7 通过，P3 默认 5 项通过、1 项重型测试跳过。源码追踪和 ID 复算也确认，旧实现会在 `y,x` 的到达顺序下选错胜者。现有 P3 已逐次对照限额内响应和快照，新夹具覆盖 C3 的同批竞争。最小的补充是上面的撤销与升限用例，无需新增一套随机生成器。本次未重新编译、未重跑旧版或全工作区门禁，也未验证真实存储重开。审查前后 `main` 的 HEAD 均为 `b3fffa9f70c5992945a58d088586e7326019991d`，`git status --short` 和完整 diff 指纹一致，`git diff --check` 通过。
## 2. Narrow re-review (verbatim)

**PASS / no blocker。** 原三项为 **2 项 RESOLVED、1 项 PARTLY**。撤销查询的返回顺序和升限调度均已修正。改动行新增了两项应修问题和一处测试注释错挂。

##### 原三项复审

| 原问题 | 结论 | 核对结果 |
|---|---|---|
| `revocations_of` 按到达顺序返回 | **RESOLVED** | 索引从空表开始按记录位置插入，每条撤销只在首次接纳时入索引。复算确认 `r1 < r2`，所以投递 `r2, r1, g2` 确实会按 `r1, r2` 接纳，查询仍返回 `[r2, r1]`。[索引写入](~/gitclone/Deve-Notebook/crates/deve-ledger/src/state.rs:228) · [回归测试](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_scenarios.rs:573) · [Rust `partition_point`](https://doc.rust-lang.org/std/primitive.slice.html#method.partition_point) |
| 升限使用一条动态队列 | **RESOLVED** | S1 §6 明确将全部 held 操作放入同一队列，唤醒项也进入原队列。复算夹具满足 `q < p < r`，逐步推演为 `q → p → q → r`，接纳 `p,q`，物化 `abc`。按到达顺序或分两阶段则接纳 `p,r`。[S1 §6](~/gitclone/Deve-Notebook/docs/work/2-s1.md:337) · [参考实现](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:493) · [回归测试](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_holds.rs:561) · [Rust 元组排序](https://doc.rust-lang.org/std/primitive.tuple.html) · [Rust `pop_first`](https://doc.rust-lang.org/std/collections/struct.BTreeSet.html#method.pop_first) |
| 模块与测试说明 | **PARTLY** | 重开时恢复已记录状态、每步取当前队列最小 ID、同批竞争测试的适用范围都已写清。模块末尾仍把队列优先级写成整轮容量分配保证，三层测试的说明也仍可读成整轮按 ID 单调执行。[模块说明](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:28) · [容量竞争说明](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:58) · [三层测试说明](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_holds.rs:268) |

##### 改动行中的新问题

- **SHOULD_FIX** — `ledger.rs:60`、`ledger_holds.rs:273` — 沿用 `q < p < r` 的夹具，把首个非法总量设为 3，先投递 `p,r,q`，最后投递 `d`。`d` 唤醒 `p,r`，`p` 先占掉最后一个名额，随后才唤醒 ID 更小的 `q`。三层夹具的实际 ID 也给出 `q → h → p → q`，末尾重新执行的 `q` 比 `p` 小 — 照新增注释实现整轮排序或按最小 ID 分配容量，会得到不同接纳结果 — 删去整轮容量胜者的保证，统一写成「每步取当前队列的最小 `OpId`，重新唤醒的操作可以再次执行」。[模块说明](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:58) · [三层测试](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_holds.rs:268)
- **SHOULD_FIX** — `state.rs:238` — 用不同 intent 构造 `n` 条撤销同一 grant 的合法根签名操作，按 `OpId` 降序交付，再交付 grant。接纳按 ID 升序，索引每次都在表头插入，累计移动 `n(n−1)/2` 个位置。校验要求根签名，但没有实施注释所称的单 grant 数量上限 — 一次唤醒的索引维护由线性追加退化为二次成本 — 恢复内部追加，只在公开 `Ledger::revocations_of` 查询时按位置排序，并把到达顺序契约保留在公开查询上。授权检查只用 `.any()`，可以继续读原索引。[索引写入](~/gitclone/Deve-Notebook/crates/deve-ledger/src/state.rs:238) · [撤销校验](~/gitclone/Deve-Notebook/crates/deve-ledger/src/views.rs:141) · [授权查询](~/gitclone/Deve-Notebook/crates/deve-ledger/src/authz.rs:129) · [Rust `Vec::insert`](https://doc.rust-lang.org/std/vec/struct.Vec.html#method.insert)
- **NICE_TO_HAVE** — `ledger_scenarios.rs:565` — 插入新测试后，原来解释 `Send + Sync` 的两行 `///` 跟着挂到了撤销测试上 — 两个测试的文档归属错误 — 把这两行移回 `ledger_is_send_and_sync_with_testkit` 上方。[测试位置](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_scenarios.rs:565) · [Rust 外部文档注释规则](https://doc.rust-lang.org/reference/comments.html#doc-comments)

##### 改动行之外

- **SHOULD_FIX** — `2-s1.md:335`、`ledger.rs:52` — S1 仍称完整唤醒顺序由存储集合决定。相同的 `x,y,d` 集合，按 `x,y,d` 交付会由 `d` 唤醒两项，按 `d,y,x` 交付则逐条直接判定。模块终止性说明仍写每条 held 操作重跑一次，新升限夹具中的 `q` 实际跑两次 — 两处旧文字仍会误导持久层实现 — 将顺序保证限定到相同恢复状态、限额和触发，将 `once` 改为「所有 held 操作进入初始队列」。[S1 旧说明](~/gitclone/Deve-Notebook/docs/work/2-s1.md:335) · [终止性说明](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:48)

**验证边界。** 核对了实际 `main@b3fffa9f7` 和五个文件的 diff，`git diff --check` 通过，审查前后工作树状态和 diff 指纹一致。从 `/tmp` 运行现有二进制，`ledger_holds` **8/8**、`ledger_scenarios` **15/15** 通过。旧二进制也复现了所述断言失败，其编译输入未经独立确认。本次未重新编译、未重跑全工作区门禁、未验证实际持久存储重开，也未测量性能。全程只读，未调用其他 AI。

