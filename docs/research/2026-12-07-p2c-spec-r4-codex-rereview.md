# P2c spec r4: narrow Codex re-review (the last round)

> Historical record. For current scope and status see [work/2-s1.md](../work/2-s1.md).

- **Artifact:** `docs/work/2-p2c.md`, spec r4: `0f7466c58`, reworded in `b46622f67` (wording only). Scope: r4's changes ("Changes in r4"), and new defects they bring.
- **Reviewer:** `codex-reviewer` agent, Codex CLI, `gpt-6.2-sol`, reasoning `xhigh`, read-only sandbox, `--search`, over an evidence bundle (the r4 spec, the r3 to r4 diff, governing excerpts, code snapshots, the r3 review verbatim; Claude's check of r3's findings left out).
- **First run (on `0f7466c58`):** refused. After about 30 minutes Codex stopped with "This content was flagged for possible cybersecurity risk", exited 1 and wrote no review. The owner chose one rerun with precise terms: "incorrect membership answers" for "lying", "corrupt rows" for "damage" (`b46622f67`). The reviewer charter kept its required wording.
- **Second run (on `b46622f67`):** exit 0, about 5 minutes.
- **Verdict:** BLOCKER (1 blocker, 5 should-fix, 1 to verify).
- **Outcome:** all confirmed against the code; folded into spec r5 ("Changes in r5"). By the owner's decision this was the last spec round: r5 goes to sign-off and the handoff without another.

## Claude's check of each finding

| Finding | Check against the code | Verdict |
|---|---|---|
| BLOCKER: a wrong count persists, and a later `move_to` fails in `shift` | `walker.rs` `move_to` calls `shift` for every retreated and advanced event; `shift` starts with `debug_assert!(r.kind.is_control() \|\| self.pc[..] == 0, "a moving primary op is not undone in P")`; the insert arm has `unreachable!("insert shift from {state:?}")`. A count set wrongly by an incorrect cover stays in `pc` | Confirmed. In release builds the assert is off, so the state goes wrong silently. r5 covers later calls and the walker's moves |
| SHOULD_FIX: reachable vs defensive points | `count_targets`'s `expect` on recorded targets, `lookup`'s coverage: the walker records every replayed op above the base, and an answer only names registered ops of the right kind | Confirmed as a classification. r5 splits them |
| SHOULD_FIX: B4's case masked by the membership question | With the reference `past`, `R` with no parents does not have `U` in its past, so the question refuses it first | Confirmed |
| SHOULD_FIX: `stats()` after success; the four-paths sentence | The four-paths sentence was still in group A | Confirmed |
| SHOULD_FIX: tree `Revert` source positive case | Group B named none for the tree | Confirmed |
| SHOULD_FIX: `join` after the message | `JoinHandle::join` waits for the thread to finish | Confirmed |
| NEEDS_VERIFICATION: evidence | Acceptance design point | Accepted; the implementation record holds it |

## The review, verbatim

Home paths redacted to `~`; search-citation artifacts stripped.

**BLOCKER — r4 暂不签收。** 树 `Revert` 的精确成员资格检查修复了 r3 的跨分支反例。文本仍有一个可构造的阻塞点：错误的 `ReplayPast` 可以让一次 `Undo` 返回 `Ok`，然后让下一次可信重放在移动 prepare 版本时 panic。r4 新增的即时翻转守卫挡不住这条路径。

以下 `file:line` 均指 `snapshot-b46622f67/` 中的文件。

1. **BLOCKER — 错误的 `past` 可在下一次 `move_to` 触发 panic。** `docs/work/2-p2c.md:52–58, :84, :185–188`；`egwalker.rs:1033–1045`；`walker.rs:706–715, :734–755, :777–790`。令 `I` 插入 `x`，同以 `I` 为父的 `D1`、`D2` 各删除 `x`，两者属于不同 intent。令 `U = Undo(intent(D2), parents={D1})`，只对 `D2 ∈ past(U)` 谎报 `true`。此时 prepare 中 `x` 已插入，`p.dels=1` 来自 `D1`，因此 `U` 对 `D2` 的错误减法仍能成功，`pc[D2]` 变为 `1`。全局 effect 中两个 delete 都已应用，`D1` 继续隐藏 `x`，所以这一步也可完成。随后提交 `Revert([U], parents={U,D2})`。它必走 control 路径，`move_to` 会推进 `D2`，在 `shift` 的 `pc[D2] == 0` 断言处 panic。**最小修复**是明确把 `move_to`、`shift` 和 rebuild 的传递调用纳入同一套可失败物化，在推进或回退 primary op 时检查该前置条件，并加入这条两步回归。该检查只读本地计数，普通 `apply` 可保留现有预检查及错误顺序，无需新增 past walk。依据见 [Eg-walker 原论文 §3.2、§3.6](https://arxiv.org/pdf/2409.14252)。

2. **SHOULD_FIX — 文本审计应区分可由错误 membership 触发的失败与内部结构损坏。** `docs/work/2-p2c.md:84, :188, :343`；`egwalker.rs:141–165, :981–999`；`walker.rs:607–624, :928, :1019–1035, :1086–1093, :1667–1673`；`control.rs:128–138, :164–182`；`store.rs:332–359`。从完好的前缀出发，谎报只能选中已注册且类型正确的旧事件。`low` 约束 base，walker 会物化 base 之后的 insert，并为每个 replayed delete 记录 targets。因此“事件不在 prepare 版本”本身无法让 `count_targets` 或 `delete_ranges` 找不到 targets，也无法让 insert 的记录凭空消失。effect 使用全部已应用事件，仍需分别审计 `char_number(Key::Base)`、范围定位和 `lookup` 的区间覆盖断言。`Store::rec/ctl` 与 `cascade.before` 的索引受已注册索引、类型及先登记再入堆的约束，我未找到仅靠 membership 回答触发这些索引失败的路径。**最小修复**是逐点写清可达条件。错误 `past` 的端到端用例继续断言首个失败原因，缺记录或坏 keymap 的防御用例用单元级故障注入验证。这样既能覆盖真正的失败，也能避免验收要求反复构造无法到达的用例。

3. **SHOULD_FIX — 树的 Lamport 负控可被新的精确成员资格检查遮蔽。** `docs/work/2-p2c.md:100, :186, :216`；`moveop.rs:338–356, :637–648`。在 Lamport 为 `1,2,1` 的原反例中，精确 `past` 已经会拒绝根 `Revert` 的目标。若沿用精确源，删掉 Lamport 守卫后测试仍会通过。**最小修复**是保留精确源的跨分支拒绝测试，另让 `1,2,1` 用例只对该目标谎报 `true`，并断言 Lamport 失败原因。删守卫时，该用例应因入口返回 `Ok` 而失败。依据见 [Lamport 原论文的 Clock Condition](https://lamport.org/pubs/time-clocks.pdf#page=3)。

4. **SHOULD_FIX — 越界用例需要直接证明失败时走了哪条路径。** `docs/work/2-p2c.md:178, :187`；`egwalker.rs:1233–1291, :1310–1318`；`walker.rs:1124–1135`；`doc.rs:181–218`。三条 primary 路径及 retained 的合法 `Doc::reinsert(End)` 分工成立，但当前 `stats()` 在物化成功后才发布对应增量，rebuild 的计数也先暂存。只对失败事件读前后 `stats()`，无法区分它在预定定位点失败，还是被更早的守卫拒绝。第 178 行也仍要求四条路径各自出现定位失败。**最小修复**是同步该句，并让三个错误用例用测试探针或路径专属错误原因确认实际分支。retained 保留合法 `End` 集成测试和 `Doc` 层的越界测试。

5. **SHOULD_FIX — 按来源计数仍缺树 `Revert` 的独立正控。** `docs/work/2-p2c.md:110–116, :181`；`moveop.rs:313–323, :338–356, :408–417`。文本的 `k*` 与 `k*−1` 边界正确，逐事件比较单一来源的增量也能排除 debug oracle 的干扰。但清单只指定文本 `Revert` 的成员资格遍历正控。若树 `Revert` 漏记自己的来源，文本 `Revert` 和树 `Undo` 仍能分别通过。**最小修复**是加一个树 `Revert`，以目标 `Undo` 为直接父节点，断言普通 `apply` 的树 `Revert` 来源至少访问该目标一次，并断言入口只问该目标一次且遍历增量为零。

6. **SHOULD_FIX — watchdog 的期限未覆盖收到消息后的 `join`。** `docs/work/2-p2c.md:185, :256, :347`。当前方案可以抓住发消息前的挂起。若 worker 发出完成消息后在线程清理中卡住，测试仍会阻塞在 `join`，只在发信前挂起的负控无法发现这一点。**最小修复**是让消息携带整个用例的结果，并让接收方直接据此结束。若验收要求整个测试进程在期限内退出，则单独运行挂起负控，由进程外的超时约束整次运行。依据见 [Rust `recv_timeout`](https://doc.rust-lang.org/std/sync/mpsc/struct.Receiver.html#method.recv_timeout) 和 [Rust `JoinHandle::join`](https://doc.rust-lang.org/std/thread/struct.JoinHandle.html#method.join)。

**已核对成立。** 在精确 `past` 下，树 `Undo` 的 cover 和 `Revert` 的 targets 都在各自的 replay past，后续 `check_revert` 所依赖的非空 reach 和因果闭包成立。V4 的因果可见性可省略，现有状态不变量只需要创建者存在、引用顺序有界，以及 `do_op` 维持无环。严格递增守卫也足以挡住重复 `listed_by`。对应 `moveop.rs:121–129, :173–209, :335–337, :424–428, :499–512, :565–574, :759–775`。无环论证与 [树 move 原论文 Fig. 4 和 §4](https://martin.kleppmann.com/papers/move-op.pdf) 一致。

**NEEDS_VERIFICATION — 实际验收记录。** `docs/work/2-p2c.md:139–151, :250–256` 的逐名结果、每站点非空 replay 增量和失败点记录，已补齐 r3-NV 的规格要求。实际 debug/release 用例、负控、release 溢出配置、WASM 编译、store 计数和宿主停止仍待验证。本轮只读快照并逐路径推演，未运行实现或修改文件。依据见 [rustc Book 的筛选与忽略规则](https://doc.rust-lang.org/rustc/tests/#cli-arguments) 和 [Cargo Book 的 release 默认配置](https://doc.rust-lang.org/cargo/reference/profiles.html#release)。
