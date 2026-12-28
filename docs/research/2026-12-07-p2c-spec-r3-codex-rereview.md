# P2c spec r3: narrow Codex re-review

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

- **Artifact:** `docs/work/2-p2c.md` at `df7d4e686` (spec r3). Scope: r3's changes ("Changes in r3"), and new defects they bring.
- **Reviewer:** `codex-reviewer` agent, Codex CLI, `gpt-6.2-sol`, reasoning `xhigh`, read-only sandbox, `--search`, over an evidence bundle (the r3 spec, the r2 to r3 diff, governing excerpts, code snapshots at `df7d4e686`, the r2 review verbatim; Claude's check of r2's findings left out). Exit 0, about 5.5 minutes.
- **Verdict:** BLOCKER (2 blockers, 4 should-fix, 1 to verify).
- **Outcome:** all confirmed against the code; folded into spec r4 ("Changes in r4"). Under the stop rule, a round with a blocker gets another narrow re-review.

## Claude's check of each finding

| Finding | Check against the code | Verdict |
|---|---|---|
| BLOCKER: tree `Revert` cross-branch target under an exact `past` | `moveop.rs` invariant 2: "`effective` … is well defined because a `Revert` lists only ops in its past"; `apply_control`'s doc step 1: "no applied op lists it yet, because a `Revert` lists only ops in its past". r3 answered the tree target's past by the Lamport guard alone | Confirmed. r3's item l (Lamport order suffices for invariant 2) was wrong. r4: answered by `past` |
| BLOCKER: `count_targets` underflow under a lying `past` | `walker.rs` `count_targets`: `.expect("every applied delete has recorded targets")`, `assert!(p.ins, "delete counted on a character not in P")`, `p.dels - 1`; reached from `apply_prep_flips`'s `Kind::Delete` arm | Confirmed. r4 makes the rule general, with the audited list |
| SHOULD_FIX: tree targets strictly ascending | `moveop.rs` `ControlOp::Revert` doc: "strictly ascending"; `apply_control` inserts the event into each target's `listed_by` per listed target | Confirmed |
| SHOULD_FIX: retained walker unreachable by primary ops | Codex cites `apply_control` as the only taker of `retained`; consistent with r2's reading of `egwalker.rs` | Confirmed. r4 re-targets the range cases |
| SHOULD_FIX: per-source assertions; a cover that visits | `Past::contains` floor at `k*`; the debug oracle adds to totals | Confirmed |
| SHOULD_FIX: watchdog must not block on `join` | `std::thread::JoinHandle::join` waits for the thread | Confirmed |
| NEEDS_VERIFICATION: per-name evidence | Acceptance design point | Accepted |

## The review, verbatim

Home paths redacted to `~`; search-citation artifacts stripped.

**BLOCKER — r3 暂不签收。** 空列表守卫修复了 r2-B1。仍有两个阻塞点：树的 Lamport 守卫允许准确 `ReplayPast` 下的跨分支 `Revert` 破坏因果不变量，文本的假 past 还可触发一处独立的删除计数下溢。以下反例均从 `df7d4e686` 快照源码推演。未修改文件，未运行实现或验收命令。

### 发现

1. **BLOCKER — 树的 `Revert` 可以通过全部守卫，却破坏不变量 2。** `docs/work/2-p2c.md:56`、`:99`、`:189`、`:333`；`crates/deve-crdt/src/tree/moveop.rs:128`、`:182`、`:338`、`:565`、`:637`、`:659`。先应用 `M → U`，其中 `M` 是 Lamport 1 的 `New`，`U` 是 Lamport 2、覆盖 `M` 的 `Undo`。另起一支 `A → B → R`，Lamport 分别为 1、2、3，`R` 的唯一 target 是 `U`。`U` 已应用、类型正确、列表非空且 `2 < 3`，所以 r3 允许 `R` 返回 `Ok`。准确的 past 中只有 `A、B`，入口没有询问 `U` 的成员资格。此时 `effective` 仍可唯一求解，但 `ControlOp` 的因果约束和普通 `apply` 声明的前置条件已经被破坏。再用普通 `apply` 提交 `S = Revert([R], parents=[R])`，`check_revert` 会通过，而 `reach(S)` 会沿 `R → U` 包含 `S` 的 past 之外的 `M`。C 组只查不 panic，并且明确要求跨分支 case 得到 `Ok`，会放过这个反例。**最小修复**是在构造树 `Revert` 时用现有 `ReplayPast` 逐目标点查，成员资格缺失即返回 `LogCorrupt`，并将该反例改为确定性的拒绝用例。严格递减的 Lamport 编号足以保证引用无环和遍历顺序，其因果关系只有单向蕴含。 [Lamport 原论文，Clock Condition](https://lamport.org/pubs/time-clocks.pdf#page=3)

2. **BLOCKER — 假 past 还会触发 `count_targets` 的独立下溢。** `docs/work/2-p2c.md:54`、`:84`、`:187`、`:215`；`crates/deve-crdt/src/text/egwalker.rs:1033`；`crates/deve-crdt/src/text/egwalker/walker.rs:271`、`:777`、`:816`、`:964`。令 `I` 插入 `x`，`D` 以 `I` 为父删除 `x`，`U` 也只以 `I` 为父，撤销 `D` 的 intent。让 `ReplayPast` 对 `D ∈ past(U)` 谎报 `true`。prepare 退到 `{I}` 后，`x` 已插入，`p.dels == 0`。`U` 对 `D` 的撤销计数是加法，随后 `apply_prep_flips` 的 `Delete` 分支进入 `count_targets(D, false)`，在 `p.dels - 1` 下溢。r3 列出的插入断言和 `contribute` 减法都挡不住它。**最小修复**是在 `count_targets` 的减法处返回 `LogCorrupt`，并增加单独的 debug、release 回归和负控。现有 `contribute` 负控宜令 `R.parents=[I]`，只对缺席的 `U` 谎报 `true`，使 `I` 在 prepare 中，避免删除算术守卫后又被 `p.ins` 守卫截住。Cargo 默认 release 关闭溢出检查，验收应记录实际配置。 [Rust Reference，整数溢出](https://doc.rust-lang.org/reference/expressions/operator-expr.html#overflow) · [Cargo Book，profiles](https://doc.rust-lang.org/cargo/reference/profiles.html#default-profiles)

3. **SHOULD_FIX — 树的公开入口漏写了 targets 严格递增的构造约束。** `docs/work/2-p2c.md:38`、`:81`、`:96`、`:182`；`crates/deve-crdt/src/tree/moveop.rs:128`、`:340`、`:502`。直接调用内核传入 `Revert([U,U], parents=[U])`，其 targets 非空、确在 past、类型及 Lamport 都正确。按树表的守卫，`apply_control` 会把同一个引用者插入 `U.listed_by` 两次，也会保存违反 `ControlOp` 文档的 targets。**最小修复**是像文本入口一样，在构造树 `ControlOp` 时线性检查严格递增，并用直接内核调用断言重复和逆序 targets 均返回 `LogCorrupt`。

4. **SHOULD_FIX — `End` 规则成立，但非法位置用例无法覆盖 retained 路径。** `docs/work/2-p2c.md:78`、`:177`、`:186`；`crates/deve-crdt/src/text/egwalker.rs:1020`、`:1225`、`:1255`、`:1310`；`crates/deve-crdt/src/text/egwalker/walker.rs:1126`。只有带 `Undo/Revert` 的 `apply_control` 会取用 `retained`。非法位置的 `Insert/Delete` 只能走 fast、kept 或 rebuild。因此“四条路径都用 `Delete(pos=1,len=2)` 命中定位失败”的验收目标不可达。**最小修复**是让三条 primary 路径各自证明越界和耗尽时的失败点。retained 用单头 `Insert → Undo → Revert` 命中 `Doc::reinsert` 的合法 `End`，并在 `Doc::reinsert` 层独立测试越界。若声称覆盖了 retained 分支内的越界失败，测试需在该分支注入错误的 effect 位置。

5. **SHOULD_FIX — `k*` 边界正确，按来源计数的正控还需钉死。** `docs/work/2-p2c.md:112`、`:115`、`:180`；`crates/deve-crdt/src/text/egwalker.rs:819`、`:1105`、`:1110`；`crates/deve-crdt/src/text/egwalker/walker.rs:1824`。`k*` 是前缀长度，索引 `< k*` 直接命中，`== k*` 必须查询。但“同 intent 有候选高于 `k*`”不足以保证普通 `Undo` 真有遍历步数。取同 intent 的链 `I₀ → I₁ → I₂`，再提交只以 `I₀` 为父的 `Undo`。此时 `k*=1`，cover 包含 `I₀`，`I₂` 高于阈值，却因唯一父索引 0 被过滤而使 cover 遍历访问数为零。debug oracle 仍可令总数非零。**最小修复**是为各来源分别断言计数增量，选能实际访问节点的 cover 正例，并分别断言单 target 在 `k*` 和 `k*−1` 时的查询对象及次数。 [Gentle 与 Kleppmann，Eg-walker §3.5–3.6](https://arxiv.org/pdf/2409.14252#page=8)

6. **SHOULD_FIX — watchdog 需要一个可验证的超时退出路径。** `docs/work/2-p2c.md:184`、`:255`、`:331`。标准 `JoinHandle::join()` 会一直等线程结束。单独启动 watchdog 后仍在测试线程里阻塞 `join()`，挂起反例依然会挂住验收。**最小修复**是用有期限的完成通知，成功后再 `join`，超时则结束该次测试运行。加一个故意挂起的负控，证明测试进程在期限内以失败退出。 [Rust `JoinHandle::join`](https://doc.rust-lang.org/std/thread/struct.JoinHandle.html#method.join) · [Rust `Receiver::recv_timeout`](https://doc.rust-lang.org/std/sync/mpsc/struct.Receiver.html#method.recv_timeout)

7. **NEEDS_VERIFICATION — 验收记录须证明指定用例实际执行。** `docs/work/2-p2c.md:138`、`:147`、`:211`、`:250`、`:255`。四个加载站点的正向测试要求已补齐。`--list` 加非零总数只能排除整个过滤器跑空，某个关键 C/E 用例仍可因改名或 `#[ignore]` 漏跑。**最小验收**是逐名核对必跑用例的实际结果，并记录每个站点一次非空冷加载的 trusted replay 增量、预期行数及 A3 零计数。负控记录还应指明实际命中的失败点。 [rustc Book，libtest 过滤、列表和忽略规则](https://doc.rust-lang.org/rustc/tests/#cli-arguments)

### 已核对成立的部分

- **空列表与 S1 §9 兼容。** cover 本来就要为 undo 状态构造。文本需要由它计算 `low`，树需要非空 reach 来支撑后续 `check_revert` 省掉的检查。在这些使用点消费已经物化的列表，空则返回 `LogCorrupt`，符合 §9 和 N-f。owner 项 2 的措辞宜写成「`ControlOp` 的构造契约要求非空」，因为当前 `Vec` 能表示空列表。证据见 `docs/work/2-s1.md:447`、`:450`、`:631`，`docs/work/2-p2c.md:270`，`crates/deve-crdt/src/text/egwalker.rs:934`，以及 `crates/deve-crdt/src/tree/moveop.rs:121`、`:335`。
- **不变量 3 和 V4 的树形守卫成立。** `covering[o]` 在最后一个有效 Undo 移除时删键，所以保留的每个键都对应非空集合。针对 V4，已创建节点的检查和 `do_op` 的环检查足以保住当前整棵树的形状。因果可见性仍是独立条件。证据见 `docs/work/2-p2c.md:94`、`:333`，以及 `crates/deve-crdt/src/tree/moveop.rs:187`、`:200`、`:533`、`:759`。
- **E 组末行等长替换修复成立。** 最后一行的因果尾插走 fast path，位置由完整父版本决定，不受并发同位字符的 ID 排序影响。用保持语法合法、散列确实变化的替换值，断言真实冷加载产生预期文本即可覆盖该场景。证据见 `docs/work/2-p2c.md:125`、`:207`、`docs/work/2-s1.md:109`，以及 `crates/deve-crdt/src/text/egwalker.rs:1233`。

证据包未含 P2c 实现或 store loader 源码。本轮未验证实际落库行为、计数、mutant、WASM 编译或宿主停止，也未重审 r3 以外的设计。
