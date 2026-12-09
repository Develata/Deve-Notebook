# P2d spec r3: codex-reviewer final narrow re-review

- Reviewer: Codex `gpt-6.2-sol`, xhigh, read-only, via `codex-reviewer`, 2026-12-10, on `8850ee828`. Exit 0, 559 s. Scope set by the owner: the fixes of r1's 6 and r2's 5 blockers, and r3's new or changed text. Verdict: **BLOCK** (1 blocker: the debug reference walk `reaches_all` on the admission path, confirmed by Claude at `crates/deve-crdt/src/text/egwalker.rs` `latest_critical`; 4 should-fix; 1 needs-verification). Of the 11 earlier blockers: 5 fixed, 6 partly fixed.
- The report follows verbatim; only the home directory is replaced by `~`. Per the owner, no further round runs without the owner's decision.

---

**BLOCK**

| 旧阻断项 | 状态 | 本轮核对 |
|---|---|---|
| B1 | PARTLY FIXED | 已按事务确定崩溃前缀，升限也先检查磁盘状态。`content n` 记录的多个时钟值仍无法直接喂给现有单时间值模型。 |
| B2 | PARTLY FIXED | R 索引可以回答准入前的 V4、cover 和 Revert 成员查询。r3 仍允许 debug 路径实际走历史而通过 A3 零门槛。 |
| B3 | FIXED | `deliver_slice` 恢复了 B6 的 64 KiB、4 ms、首帧无条件和事务间交回调度器。计时从开写事务前开始，符合 B6 writer 的取点。 |
| B4 | PARTLY FIXED | 同库 MVCC 短读、冷物化和 16 项读 LRU 均已写清。关闭与新读取得数据库强引用之间的竞态仍缺确定性验收。 |
| B5 | PARTLY FIXED | 无效运行已排除出 D41、D44，补回了导入阻塞、起止 rope 和内存证据。B6 的独立计划核对只覆盖窗口内的人类按键，无法直接覆盖 r3 要求的全部请求。 |
| B6 | FIXED | C30 的延期已成为显式 owner 决策。若采纳，签字提交须同时修订计划、P2c 交接和 P6 验收，C30 在 P6 的 host 测试通过后关闭。 |
| r2-1 | PARTLY FIXED | `content n` 放在 `deliver_queued` 实际截断之后、`commit()` 之前，并等待确认。帧集歧义已消除，时钟与独立裁判的接口仍有缺口。 |
| r2-2 | FIXED | 锁定的 redb 在默认独占模式下拒绝只读打开待恢复文件。副本上的普通可写打开可先完成 redb 修复，随后以读出的 limits 调用 `Store::open`，跳过应用层升限。 |
| r2-3 | PARTLY FIXED | 围绕 `judge` 的所有内核分派取累计差值，能抓住回退到普通 `apply`。debug `reaches_all` 的豁免仍违反同一计数定义。 |
| r2-4 | FIXED | S1 §3、`Engine::admit` 和 `scan_log` 均以 `seq = 0` 起步。健康单帧正控和 `0 → 1` 移行负控与现有编码一致。 |
| r2-5 | PARTLY FIXED | `Weak`、关闭前排空在途读、单次消费 `Database` 和单调停止位的目标正确。现有测试仍可漏掉读准入竞态和其他写入口清除停止位。 |

已核对干净的 `main@8850ee8284afd13c41ee35b7e4f9dae9f3c49257`。参考包中的 r3、两份旧评审和 r2→r3 diff 均与仓库版本逐字节一致。redb 源码以与 `Cargo.lock` 校验和一致的发布包为准。 [r1 评审](~/gitclone/Deve-Notebook/docs/research/2026-12-10-p2d-spec-codex-review.md:12) · [r2 评审](~/gitclone/Deve-Notebook/docs/research/2026-12-10-p2d-spec-r2-codex-rereview.md:29) · [Cargo.lock](~/gitclone/Deve-Notebook/Cargo.lock:1378) · [redb 发布包](https://crates.io/api/v1/crates/redb/5.0.0/download)

### r3 新增或改写部分

1. **BLOCKER — P2d-2「The A3 gate」188–189 行 — debug 路径可以走历史，同时报告零步。** `latest_critical` 的 `reaches_all` 通过 `counted_closure` 实际遍历事件，当前 `PastWalkSteps::total()` 也包含 `oracle`。在已有一条插入的文档上，以它为唯一父事件再追加，若保留这次 debug 校验，就至少访问一个旧事件。第 189 行允许把它移出计数，因而可以在真实遍历发生时通过门槛，违反计划对每次精确历史访问的定义及 S1 §9。**最小修复**是让 checked 和 reporting-checked 在 debug、release 都跳过该参考遍历，把交叉校验放在测试调用方。对原有普通入口保留全来源计数，并加一条 debug 文本负控。 [规格](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:188) · [计划的 A3 定义](~/gitclone/Deve-Notebook/docs/work/2.md:290) · [S1 §9](~/gitclone/Deve-Notebook/docs/work/2-s1.md:442) · [reaches_all](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker.rs:870) · [计数汇总](~/gitclone/Deve-Notebook/crates/deve-crdt/src/replay.rs:96)

2. **SHOULD_FIX — P2d-0「The mechanism / The oracle」76、98、101 行 — 崩溃裁判需要明确时钟和事务的单位。** 生产代码分别给新帧、请求记录和 `delivery` 行读时钟。现有模型的 `batch` 和 `settle` 各只收一个 `Option<u64>`。一笔合法提交的三处时间若分别为 `10`、`11`、`12`，握手即使完整，直接套用现有模型也会把正确恢复判错。此外，一次普通 `Store::open` 至多调用一次应用层升限事务。redb 修复中的内部提交与应用层前缀是两个单位。**最小修复**是在崩溃夹具中给每笔应用层事务固定一个可复用的时钟值，保留 `None` 用例，并明定 `n` 只编号应用层事务。如果有必要测试事务内异值，再扩展独立模型。 [规格](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:76) · [新帧时间](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/engine.rs:123) · [请求时间](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/settlement.rs:175) · [提交时间](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/commits.rs:105) · [独立模型](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/settlement/model.rs:35) · [升限调用](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/lifecycle.rs:138) · [redb 打开与修复源码](https://raw.githubusercontent.com/cberner/redb/v5.0.0/src/db.rs)

3. **SHOULD_FIX — P2d-2「Measurement-only store entries / Tests」196、210 行 — 关闭测试漏掉读准入的交错。** 如果实现把停机检查、`Weak::upgrade()` 和登记在途读分开，读线程可以通过检查后暂停。关闭线程标记关闭并看到在途数为零后，读线程仍可能在最后一个强引用被取走前升级成功。空闲 reader 和已进入事务的 reader 两个用例都能通过，实际关闭仍可能取不出 `Database`，使重开或 `recover_derived` 失败。当前 `settle_signed_entry`、`rebuild_derived` 和 `write_test_record` 也各有能把停止位写回 `false` 的赋值。**最小修复**是让关闭与读准入共用一个同步点，在途计数覆盖至读事务和强引用全部释放。所有写出口共用只置位的停止函数，并补关闭卡在读准入处、以及 settlement 成功返回的屏障用例。 [规格](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:196) · [测试](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:210) · [Store 关闭](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/mod.rs:343) · [settlement](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/settlement.rs:58) · [rebuild](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/rebuild.rs:25) · [独立记录写入](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/requests.rs:139) · [Rust `Weak::upgrade`](https://doc.rust-lang.org/std/sync/struct.Weak.html#method.upgrade) · [redb `Database::close` 源码](https://github.com/cberner/redb/blob/v5.0.0/src/db.rs)

4. **SHOULD_FIX — P2d-3「Validity first」250 行 — 复用 B6 reporter 仍可能漏检计划中的请求。** B6 的独立计划核对按 `(client, seq)` 比较测量窗口内的人类按键。Agent 的 `Block`、`Edit`、`Long` 则在自己的确定性调度里生成，reporter 只收集生成器自己报告的提前终止。若 writer 静默丢弃最后一笔 agent 请求，生成器已经成功提交到队列，rope 和冷回放也可能同时缺少该请求，所以两者相等仍可通过。**最小修复**是复用 B6 的现有门槛，并从 seed 和调度独立产出计划请求身份。明确多帧请求如何绑定计划事件，再逐个对账到提交、receipt 和 viewer 完成。以丢弃最后一笔 agent 请求做负控。 [规格](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:250) · [B6 独立计划](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/harness.rs:1277) · [reporter 汇总](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/harness.rs:2373) · [agent 调度](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/load.rs:551)

5. **SHOULD_FIX — P2d-0「The barriers, per write path」89、91 行 — 全重复和 claim 替换的屏障取决于实际结果。** 先直接投递一个缺父事件的帧，使其成为 `Parked`，再用新请求 ID 只提交这个帧。试投递会返回 `Duplicate(Parked)`，settlement 会写 `waiting` 并恢复保存点。另一个例子是 `waiting → rejected`，会删除旧 claim 页，但普通 signed entry 的拒绝记录没有新页。把这些路径归进固定屏障清单，会把正常行为判成漏触发，也可能漏掉真实的 restore 路径。**最小修复**是把无 restore 的全重复夹具限定为全 `Duplicate(Admitted)`。分别列出 `waiting → committed` 的删旧写新与 `waiting → rejected` 的只删旧，并用至少 2,049 个不同 `OpId` 构造三页 claim。 [规格](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:89) · [重复帧保留既有状态](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/engine.rs:109) · [settlement 判定](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/settlement.rs:230) · [旧页删除与新页写入](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/requests.rs:237) · [claim 去重和分页](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/codec.rs:182)

6. **NEEDS_VERIFICATION — P2d-1「The corrupt case」149 行、P2d-2「Integrity」208 行 — 合法准入历史上的单行 R 污染仍待证明。** 现有 text fixture 强制让 `Undo` 覆盖一个不在其父事件闭包里的删除，最后通过 `apply_admitted` 触发结构错误。它支持错误成员答案能留下坏副本的结论。实际 store 还需证明一条合法准入历史可由单个可解码的 R 行变更触发同类后果，并区分开库失败、当次索引查询失败和热副本后续判断失败。**最小修复**是按 r3 的约定分别记录 text 和 tree 的复现证据。缺少合法 fixture 的 kernel 保持未验证。 [规格](~/gitclone/Deve-Notebook/docs/work/2-p2d.md:208) · [现有 fixture](~/gitclone/Deve-Notebook/crates/deve-crdt/tests/trusted_replay.rs:1155) · [索引错误优先返回](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/replay.rs:36)

**未覆盖。** 本轮是只读静态复核，未修改文件，未运行 Cargo 门槛、SIGKILL、关闭竞态测试或 D40 容器。未验证尚未实现的 P2d feature 图、M7 页归因、性能结果和 P6 的 host 验收。r2 未改动且不影响这 11 项修复的文字不在本轮范围内。