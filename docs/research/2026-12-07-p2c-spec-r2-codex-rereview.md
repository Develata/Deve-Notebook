# P2c spec r2: narrow Codex re-review

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

- **Artifact:** `docs/work/2-p2c.md` at `578341750` (spec r2). Scope: r2's fixes of the r1 findings (`2026-12-06-p2c-spec-codex-review.md`), and new defects they bring.
- **Reviewer:** `codex-reviewer` agent, Codex CLI, `gpt-6.2-sol`, reasoning `xhigh`, read-only sandbox, `--search`. Exit 0, about 4123 s, 780,909 tokens.
- **Verdict:** BLOCKER (1 blocker, 4 should-fix, 1 to verify, 1 nice).
- **Outcome:** all confirmed against the code; folded into spec r3 ("Changes in r3"). Under the stop rule, a round with a blocker gets another narrow re-review.

## Claude's check of each finding

| Finding | Check against the code | Verdict |
|---|---|---|
| BLOCKER: empty tree cover or targets break the invariant `apply` relies on | `moveop.rs`: `ControlOp::Undo`'s doc says "Non-empty (V1)", `Revert`'s "non-empty"; `check_revert`'s doc: "The reach rule of V1 needs no check … every target's reach is non-empty"; `reaches` builds an `Undo`'s reach from its covers. r2's tree table accepted both empty | Confirmed. r3: `LogCorrupt` where the `ControlOp` is built |
| SHOULD_FIX: end vs out of range; four walker paths | `doc.rs` `boundary`: `seq.find` miss returns `self.seq.end()` for both; `reinsert`, `delete` guard only by `debug_assert!` | Confirmed. r3 separates `End` and `OutOfRange`, with the delete rule, and tests per path |
| SHOULD_FIX: probes only at or above `k*`; zero on `apply`'s totals impossible | `egwalker.rs` `Past::contains`: `if i < self.floor { return true; }`; r2's text table said "one question per target" | Confirmed. r3: `>= k*` everywhere, walk counter per source, a `== k*` case |
| SHOULD_FIX: negative control masked by membership; `assert!(p.ins)` under a lying `past` | `walker.rs` `apply_prep_flips`: `assert!(p.ins, "an op undone in P is in P")`; an exact `past` refuses the B3 target before `contribute` | Confirmed. r3: both points of use fallible; one lying-`past` case each, counted only if it fails there |
| SHOULD_FIX: same-length replacement not isolated | `decode.rs` `stage3`: `let id = op_id(body)`, so the body's bytes make the `OpId` | Confirmed. r3: the last row, causally after all, at the end |
| NEEDS_VERIFICATION: acceptance as evidence | Design point, not a code claim | Accepted. r3: a positive test per load site, `--list` and run counts, a watchdog |
| NICE: `reaches`/`propagate` orders; capacity not from `Limits` | `reaches`: `order.sort_unstable()` ascending; `propagate`: `work.pop_last()` descending; `store.rs` `has_room` is the kernel's bound | Confirmed. Wording fixed; `has_room` kept |

## The review, verbatim

Home paths redacted to `~`; search-citation artifacts stripped.

**BLOCKER：r2 还不能签收。** 用完全准确的 `ReplayPast`，空树上的空 cover `Undo` 仍能通过冷加载；之后普通 `apply` 会接受一个按 V1 应拒绝的 `Revert`。这不是 panic，而是 r2 承诺的「加载成功即结构健全」不成立。

已只读核对 `main`、`HEAD` 和 `578341750` 指向同一提交，工作树干净；对照了 `735fd5176` 的 r1、逐项复核记录和基线代码。以下反例是源码推演，不是 r2 实现的实测结果。

**发现**
- **BLOCKER — SF1 / c：空树控件破坏普通 `apply` 依赖的不变量。** `docs/work/2-p2c.md:95`、`docs/work/2-p2c.md:96` 允许保存空 cover 和空 targets；`crates/deve-crdt/src/tree/moveop.rs:124`、`crates/deve-crdt/src/tree/moveop.rs:128` 明定两者非空，`crates/deve-crdt/src/tree/moveop.rs:335` 据此省掉了普通 Revert 的 V1 可达性检查。最小反例：空树冷加载根操作 `U = Undo(不存在的 intent, parents=[])`，得到空 cover 并返回 `Ok`；随后普通 `apply` 提交 `R = Revert([U], parents=[U])`。`U` 确在 `R` 的 past、类型正确、Lamport 更小，但 `reach(U) = reach(R) = ∅`（`crates/deve-crdt/src/tree/moveop.rs:338`、`crates/deve-crdt/src/tree/moveop.rs:637`、`crates/deve-crdt/src/tree/moveop.rs:647`），违反 `docs/work/1b-undo.md:183` 的 V1。`propagate`、`replay_prefix` 或 `control()` 不必 panic，所以现有 C 的「后续操作不 panic」断言抓不到它（`docs/work/2-p2c.md:183`）。**最小修复：**在保存树控件前对已算出的空列表返回 `LogCorrupt`，不用走图；给空 cover 和空 targets 各加确定性回归，并按 `docs/work/2-p2c.md:259` 的停线规则确认。
- **SHOULD_FIX — B1 / SF3：把定位失败下沉是对的，但还没规定清楚终点语义，也没证明测试命中四条路径。** `docs/work/2-p2c.md:78`、`docs/work/2-p2c.md:176`、`docs/work/2-p2c.md:185`；`crates/deve-crdt/src/text/egwalker/doc.rs:135` 对恰好到尾和越界返回同一哨兵。例：`Insert("ab")` 后 `Delete(pos=1,len=2)`，第一段合法，消费 `b` 后仍有剩余长度；只挡 `pos > len` 不够。Walker 删除每段必须找到字符，但插入恰好在尾端合法；控件派生的 `reinsert` 也有独立边界（`crates/deve-crdt/src/text/egwalker/doc.rs:186`、`crates/deve-crdt/src/text/egwalker/doc.rs:224`、`crates/deve-crdt/src/text/egwalker/walker.rs:889`、`crates/deve-crdt/src/text/egwalker/walker.rs:1128`、`crates/deve-crdt/src/text/egwalker/walker.rs:1186`）。**最小修复：**区分 `End` 与 `OutOfRange`，明确删除还有剩余时遇 `End` 即失败；对 fast、kept、retained、rebuild 分别证明命中了预期分支和失败点（`crates/deve-crdt/src/text/egwalker.rs:981`、`crates/deve-crdt/src/text/egwalker.rs:1008`、`crates/deve-crdt/src/text/egwalker.rs:1233`、`crates/deve-crdt/src/text/egwalker.rs:1288`）。使某条坏操作触发 rebuild，不等于测到了 rebuild 内部的失败。
- **SHOULD_FIX — B2 / B3 / SF3：probe 次数和零计数断言互相冲突。** `docs/work/2-p2c.md:83`、`docs/work/2-p2c.md:159` 写成每个文本 target 都 probe，`:179` 却只查位置 `>= k*` 的 target。后者才与现行 `Past::contains` 一致：位置 `< k*` 直接命中（`crates/deve-crdt/src/text/egwalker.rs:948`、`crates/deve-crdt/src/text/egwalker.rs:1110`）。同一条测试若要求**普通**路径的总计数为零，也不成立：普通路径还有重复项判定，debug 模式另有临界前缀 oracle（`crates/deve-crdt/src/text/egwalker.rs:819`、`crates/deve-crdt/src/text/egwalker.rs:870`）。**最小修复：**统一为只 probe `>= k*`；普通路径只断言该 target 不触发 membership walk/probe，可信路径仍断言两个 A3 总计数均为零；用恰好 `== k*` 的用例防止边界写反。
- **SHOULD_FIX — B3：现有负控会先被 membership 挡住，不能证明算术守卫有效；假阳性还有独立的 panic 路径。** `docs/work/2-p2c.md:54`、`docs/work/2-p2c.md:79`、`docs/work/2-p2c.md:182`、`docs/work/2-p2c.md:212`。对无父节点的 Revert，准确的 R 会先拒绝非 past target，未必触达减法（`crates/deve-crdt/src/text/egwalker.rs:1033`、`crates/deve-crdt/src/text/egwalker.rs:1045`、`crates/deve-crdt/src/text/control.rs:170`）。反方向也有问题：根 `I = Insert(...)`、根 `U = Undo(intent(I))`，若测试 R 谎报 `I ∈ P(U)`，计数从 0 加到 1 不会溢出，但 walker 尚未装入 `I`，会命中 `assert!(p.ins)`（`crates/deve-crdt/src/text/egwalker/walker.rs:799`、`crates/deve-crdt/src/text/egwalker/walker.rs:809`）。**最小修复：**用确定性假阳性分别命中减法和未装入字符的使用点，断言 `LogCorrupt`；若前置守卫遮住减法，就下沉测试，不把它计作杀死该 mutant。Cargo 默认 release 关闭溢出检查，debug 通过不能代替 release 证据。
- **SHOULD_FIX — e：等长替换不是隔离的负控。** `docs/work/2-p2c.md:204`、`docs/work/2-p2c.md:309`。修改 body 会改变 `OpId`（`crates/deve-ledger/src/decode.rs:98`）；即使没有后续引用，两个并发的同位置根插入仍可能因包含 `OpId` 的 `CharId` 排序而交换顺序（`crates/deve-crdt/src/text/egwalker/walker.rs:1241`、`crates/deve-crdt/src/text/egwalker/walker.rs:1273`）。**最小修复：**用没有竞争插入的末尾因果追加，断言预期文本，并显式允许该行 ID 改变。
- **NEEDS_VERIFICATION — NV / g / h / j：验收设计不是运行证据。** `docs/work/2-p2c.md:137`、`docs/work/2-p2c.md:191`、`docs/work/2-p2c.md:246`、`docs/work/2-p2c.md:268`。基线的 probe 仍会展开 past 并解码，加载仍走普通 `apply`（`crates/deve-ledger/src/store/probes.rs:46`、`crates/deve-ledger/src/store/probes.rs:74`、`crates/deve-ledger/src/store/probes.rs:115`、`crates/deve-ledger/src/store/engine.rs:434`、`crates/deve-ledger/src/store/engine.rs:447`）。**最小验收：**给冷启动、失败 trial 后落定、读和 judge 各记录可信入口实际被调用的正向证据，再看两个 A3 零计数；用 `--list` 核对 release C/E 选中项并记录非零执行数；活性测试用能中断挂起的 watchdog。WASM 编译只算编译覆盖。Rust 测试过滤器按名称匹配，命令成功本身不证明跑到了目标用例。
- **NICE_TO_HAVE — B4 / i：修正两处论证措辞。** `docs/work/2-p2c.md:98` 应写明 `reaches` 按 Lamport 升序先处理 target，`propagate` 按降序先处理引用方（`crates/deve-crdt/src/tree/moveop.rs:569`、`crates/deve-crdt/src/tree/moveop.rs:637`）；排序守卫本身正确。`docs/work/2-p2c.md:134` 不宜用 `Limits::default` 证明容量检查冗余：内核还有独立容量界，证明应落在实际 admission 路径及保留的守卫上（`crates/deve-crdt/src/text/egwalker/store.rs:457`、`crates/deve-crdt/src/text/egwalker.rs:1197`）。

**逐项结论**

B2 的核心修复成立：对**已正常接纳的历史**，精确 R 的 parent-past 点查可保留 cover 的内容和顺序；文本 Revert 对 `k*` 以下直接接受、其余点查，保留 `low`、walker 选择和 `stats()` 的输入。A3 禁止的是重新做历史有效性判定或为此展开精确 past，不禁止为构造 cover 做 R 点查；如果实现内部仍展开 past，就必须计数，不能借「物化」改名规避。这是设计判定，不是计数签收（`docs/work/2-p2b.md:93`、`docs/work/2-s1.md:443`、`docs/work/2.md:290`、`crates/deve-crdt/src/text/egwalker.rs:924`、`crates/deve-crdt/src/text/egwalker.rs:948`、`crates/deve-crdt/src/text/egwalker.rs:1008`、`crates/deve-crdt/src/text/egwalker.rs:1279`）。

其余映射：**B1、B3、SF3** 方向正确，仍有上述守卫契约或验收缺口；**B4、k** 的严格 Lamport、目标类型及 V4 creator 守卫结清原问题，合法环仍走 `Skipped`；**SF2、d** 的解码与静态判定分离成立，`"."` 是有效负控；**a、b、f** 已补上相应设计约束；**SF4** 正确保留 host/C30 为待验收，不算通过。**SF1/c** 是本轮阻塞项，**e、i、NV/g/h/j** 如上。我没有证实准确 R 下另有 panic，也没有把未发现当作任意损坏日志的安全证明；未运行 r2 的差分、mutant、release 或 host 门禁。
