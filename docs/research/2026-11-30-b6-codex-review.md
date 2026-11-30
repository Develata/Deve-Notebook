# B6 cross-model review (2026-11-30)

- **Reviewer:** codex-reviewer (Codex CLI 0.167.2, gpt-6.2-astra, effort `high`, read-only sandbox). It ran 7 min 55 s and exited 0.
- **Scope:**
  - `main@ea32adcc0`, with plan r2 as the contract;
  - `b6/spike2@7c49e19fb` (B6.1–B6.3);
  - `b6/b3@a46542b5c` (B6.4) and its Mac artifact.
- **Verdict: BLOCK** for the official host run. There are six blockers:
  1. missing memory evidence can pass;
  2. the keystroke gate can pass without the official host conditions;
  3. the run's actual inputs and load are not checked against D39's;
  4. a slow import pushes later imports out of their schedule;
  5. timing stops after `visible()`'s result is freed;
  6. `VmHWM` is sealed before the report is assembled.
- **Also:** 12 should-fix items and 1 needs-verification.
- **Claude's check:**
  - the cited lines for blockers 1, 2 and 5 were read and confirmed;
  - every other finding goes to the writers, who fix it or rebut it with evidence;
  - the B3 number corrections (findings 16–18) were checked against the artifact and applied to plan r2.

## Verbatim

**BLOCKER — 当前 `b6/spike2` 不适合 B6.6 正式主机运行。** 我找到了能让不合规运行得到 `pass` 的路径，也找到了会把合规运行判慢的计时错误。它们都可以在保留 D39 两个阈值、固定种子和原始 traces 的前提下修复。B3 的拟合算术可以复现，但 Mac 报告对旧删除和内存比值的解释需要更正。

已核对 `main@ea32adcc0`、`b6/spike2@7c49e19fb` 和 `b6/b3@a46542b5c`。两个分支的限定路径 diff 均与证据包逐字节一致，B3 JSON 也一致。以下 `spike2/`、`b3/` 均相对于对应分支的 `crates/deve-proto-bench/src/`。

### 阻断正式运行

1. **BLOCKER — 缺失的内存证据可以变成 `pass`。** `b6/spike2`，`spike2/sample.rs:116`、`spike2/harness.rs:905`、`:911`、`:1215`。反例是正确的两个 cgroup 限额、`VmHWM=400000000`，但 `memory.events` 读取失败。此时 `oom_kill=None` 不产生任何失败或缺证原因。swap 的所有观测也都可以缺失，再经 `unwrap_or(0)` 变为零。内存门会通过，而 D39 要求看到 `oom_kill 0`。反过来，非计划或不完整运行只要测到超限，`:911` 就会用 `fail` 覆盖 `not_evaluated`，还会丢掉原先的不可评估原因，与 r2 对非默认参数的承诺冲突。**最小修复**是保留未知值，要求 `oom_kill == Some(0)` 和可说明整个运行未用 swap 的证据，把诊断性超限与正式判定分开。被测进程自身遭 OOM kill 时，还要由进程外保留退出状态和 scope 计数。内核将 `oom_kill` 定义为实际被杀的进程数。[Linux cgroup v2 文档](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory-interface-files)

2. **BLOCKER — 按键门可以在正式主机条件缺失时通过。** `b6/spike2`，`spike2/harness.rs:854`、`:882`、`:1349`、`:1361`。默认负载若在 Mac 或无限额 Linux 上测出 9 ms，代码明确返回按键 `pass`；现有测试还把它固定成预期。Linux 上若使用正确的内存 scope，但数据库实际位于 tmpfs，两个门均有可能通过。`main` 的 `docs/roadmap.md:40` 把两个量放在同一次 768 MB cgroup 运行中，`docs/work/1b-b6.md:205` 起的主机流程还要求真实磁盘、release 构建和指定主机。**最小修复**是保留所有机器的原始 p95，增加两门共用的正式运行资格判定。由启动器记录并核验 scope、数据库挂载、主机和构建身份。任何一项缺证时只给诊断值。另见 `harness.rs:409`，当前 CLI 在正确性失败或正式门失败时仍可能以 0 退出，自动化必须读取 verdict，或使用单独的正式运行退出状态。

3. **BLOCKER — 代码检查了申报的参数，却没有确认实际负载就是 D39 的负载。** `b6/spike2`，`spike2/corpus.rs:307`、`:981`，`spike2/harness.rs:458`、`:778`、`:1193`、`:1203`。可以保留七个官方 trace 名和全部默认参数，通过 `--trace-dir`、`--sha-file` 提供短小、有效、各自 `endContent` 匹配的轨迹及配套摘要。setup 校验会成功，`plan_defaults` 仍可为真，S1、C2 的长历史和五次大导入却已消失。另一个直接反例是把 `--chunk-frames` 设得大于一整个导入段的帧数。判定把实际值原样填进“计划值”，`frames.rs:78` 就会把整段收进一个 `Vec`。**最小修复**是在生成正式 verdict 前，独立比对仓库固定摘要、预期文档和 section 清单、实际帧数及接纳数，核实冷文档 ID 数、热文档初始大小和 op 数，并为正式运行固定一个有界的 chunk 配置。可以在 setup 或启动器完成重哈希，避免污染被测峰值。

4. **BLOCKER — 慢导入会把后续负载移出原定窗口。** `b6/spike2`，`spike2/load.rs:567`、`:593`，`spike2/harness.rs:778`、`:952`。五个计划时刻的 `k/6` 算术正确，但 streamer 必须等上一段的 writer 回执才开始下一段。如果第一段从第 5 分钟跑到第 16 分钟，第 10 和第 15 分钟的导入都未按时施压；甚至最后一段可以等到所有人停止打字后才开始。五段最终完成且文本一致，仍可标为 `complete`，按键 p95 也仍可通过。**最小修复**是按独立的绝对时刻提交每次到达，并使重叠导入可分别归因。如果暂时保留单导入设计，发现上一段回执阻挡了下一次计划到达，就把正式运行标为不可评估，并保留迟到量。最后一段在窗口末尾正常排空与下一段根本未按时到达，是两种情况。

5. **BLOCKER — 按键和冷开计时都在 `visible()` 结果被释放之后才停止。** `b6/spike2`，`spike2/writer.rs:289`、`spike2/harness.rs:309`、`:327`。`let len = r.text.visible().len();` 的临时 `Vec` 在分号处析构，下一句才读时钟。例如结果在 15.9 ms 形成，释放耗时 0.3 ms，样本会记成 16.2 ms。长文档最容易跨过门槛。只消费长度也使优化器可以消去部分结果构造；本次没有认定主机二进制已发生该优化。**最小修复**是沿用现成的 B1/B2 写法，保留 `visible`，立即取结束时间，再 `black_box(&visible)`、取长度并释放。按键路径还应要求取得该热文档自己的完成时间，避免 `writer.rs:340` 在计时记录缺失时静默退回 commit 时间。[现有基准实现](../../crates/deve-proto-bench/src/measure.rs:426) · [Rust `black_box` 文档](https://doc.rust-lang.org/std/hint/fn.black_box.html)

6. **BLOCKER — “整进程峰值”在被测进程仍会大量分配时就封账。** `b6/spike2`，`spike2/harness.rs:774`、`:800`、`:1003`、`:1240`、`:406`。读取最终 `VmHWM` 后，进程还会为全部 import op 收集延迟、复制和排序样本、构造 JSON，并用 `to_string_pretty` 分配完整输出。如果采样时是 598 MB，随后汇总使它达到 605 MB，artifact 仍可给出内存 `pass`。若在这段时间遭 OOM kill，甚至没有最终 JSON。**最小修复**是让被测 worker 排空、完成规定的正确性检查后退出，由父进程取得其最终 resident high-water mark、退出状态及 cgroup 终值，再组装报告。若保留 `/proc` 的 `VmHWM` 为指定字段，可在 worker 退出前报告它，并用退出时高水位核对。采样的 `VmRSS` 最大值不能补这个洞。

### 应修正的测量、负载与验证问题

7. **SHOULD_FIX — r2 的 whole-run allocator peak 仍会丢失。** `b6/spike2`，`spike2/shared.rs:176`、`:190`，`src/alloc_count.rs:24`、`:98`。一次合法交错是先 fold 到 220 MB，另一线程分配到 260 MB 并释放回 215 MB，随后 `reset_peak()` 写入 215 MB。下次 sampler 再也看不到 260 MB。`SeqCst` 的 `run_peak.fetch_max` 无法把对另一个原子的读取与重置合成一步。**最小修复**是在 allocator 的 `add` 中同时更新永不重置的全程峰值和可重置的窗口峰值。这个问题直接影响用来解释 Linux allocator 缺口的数字，独立于 `VmHWM` 门。

8. **SHOULD_FIX — bulk 的 64 KiB 切批规则和“至少取一帧”均不成立。** `b6/spike2`，`spike2/writer.rs:247`、`:263`，`spike2/validate.rs:561`、`:572`。代码只检查已经取走的字节数。63 KiB 后再来 10 KiB 会一起提交。我还直接读取了摘要匹配的 S3，里面有一条插入仅 UTF-8 正文就有 **89,896 字节**，单帧已超过 64 KiB。反方向上，打开事务和表若用满 4 ms，回调第一次就返回 `None`，writer 会提交零帧事务，严重时反复空转。**最小修复**是先确保取到第一帧，其余帧在出队前检查预计总长；超大签名帧单独提交并计数。报告应区分正常批次和单帧例外。

9. **SHOULD_FIX — 按键完整性只对总数做饱和减法，无法发现双计和错归。** `b6/spike2`，`spike2/load.rs:282`、`spike2/writer.rs:400`、`spike2/harness.rs:1109`、`:1340`。若漏一条长文档慢样本，同时重复一条短文档快样本，`missing` 仍为零；即使完成数大于计划数，结果也是零。若确实缺一个按键，现有测试还允许内存门 `pass`。当前正常 admission 路径有逐项记录，我没有发现它必然重复；问题在于完整性检查无法证明它声称的性质。**最小修复**是按 `(client, sequence)` 或 `OpId` 核对计划、接纳和取得 `visible()` 时间的样本，并核对文档。独立按默认时间 RNG 重放后，我得到四个人在窗口内应有 **6,151、6,271、5,862、5,986** 个按键，合计 **24,270**。这组数可直接用作固定种子回归。

10. **SHOULD_FIX — 客户端的陈旧视图可能向前跳，控制操作也可能从自己的因果链中消失。** `b6/spike2`，`spike2/shared.rs:94`、`:103`，`spike2/load.rs:295`、`:315`、`:330`、`:438`。例如某文档上次发布在第 1 秒，下次在第 20 秒；发布后旧快照被删，查询第 15 秒会拿到第 20 秒的快照，使本应与最新操作并发的块变成顺序操作。人发出 Undo 后又清空 `tip`；若下一次编辑时它仍未获回执，延迟 sync 会保留一个早于自己 Undo 的基线。Redo 也固定只取 Undo 为父，即便中途已同步到含其他头的版本。位置可以合法，客户端“上次同步加上自己的所有操作”仍然失真。**最小修复**是保留滚动窗口左侧最近的前驱，找不到请求版本时记录缺口；控制操作后保留自己的因果头，必要时等覆盖该头的快照取得正确长度，同时保留原计划时间。记录实际 stale parent 和多头 merge 数，才能判断这次运行的并发压力。

11. **SHOULD_FIX — 差分测试对最终拒绝码有实质约束，对逐次响应、并发撤销和重开证据仍有缺口。** `b6/spike2`，`tests/spike2_authz.rs:474`、`:562`、`:579`、`:659`、`:709`。wrong signer、author、caps、`Revoked` 等结果都在必达断言里，三种投递顺序也确实构造了。但有效签名帧只要求参考侧返回 `New` 或 `Duplicate`，最后才比较状态；把重复响应误报成 `New` 而保持状态不变，测试仍可过。并发见证用 `OpId → 最后出现位置`，尾部重复副本可以把首次接纳位置推到撤销之后。`after_reopen` 也没有把拒绝与重开前已接纳的**同一条**撤销绑定，`walks > 0` 只能证明三类回退中至少一种被访问。**最小修复**是逐帧比较首判与重送的响应，使用首次接纳位置和显式依赖闭包证明并发，给三种 walk 各放一个独立正反例，并给重开前后的同一 grant/revocation 放固定见证。

12. **SHOULD_FIX — 两个 B5 支持边界比 r2 写的窄。** `b6/spike2`，`spike2/validate.rs:302`、`:437`、`:658`。第一，合法的 `New(Doc)` 放在已知目录下会直接中止，`MAIN` 上把新文档放到一个文档下面也得不到参考实现的 `NotADirectory`。过滤器却接受根下的 `New(Dir)`。第二，一个已验签但缺依赖的 op 只驻留内存。关闭并重新打开后它既没有 `Parked` 状态，也没有第一份已验证签名，重送会再次返回 `New`。差分测试在 `parked_len()==0` 才重开。**最小修复**是让支持矩阵明确到“仅根下创建、仅无 pending 的恢复”；若要维持现有较广的 B5 声明，则补齐创建位置检查及 parked 原件的持久化恢复。官方有效负载不需要为此实现全部 proposal 或 hold 机制。[B5 的签名保留与结果契约](../../docs/work/1b-b5.md:142) · [参考实现的目录检查](../../crates/deve-ledger/src/ledger.rs:210)

13. **SHOULD_FIX — setup 可覆盖在用数据库，run 的新鲜度检查又会放过中途失败的库。** `b6/spike2`，`spike2/store.rs:70`、`spike2/corpus.rs:607`、`spike2/frames.rs:23`、`spike2/harness.rs:491`。setup 在校验所有 trace 前删除现有 DB。在 Unix 上，旧 writer 还可持有原文件，新 setup 已在同一路径创建另一文件，B6.0 的同文件锁测试管不到这种替换。另一个反例是正式运行在首次导入前退出，热文档已有提交，但五个导入创建操作全不存在，下一次 run 能越过新鲜度检查。**最小修复**是让 setup 独占创建新输出，既有路径报错；run 在第一次负载变更前原子写入“一次运行已开始”标记，只接受未使用的 setup 或其新副本。

14. **SHOULD_FIX — 导入 writer 时间漏了导入收尾，部分分组也混入 warm-up。** `b6/spike2`，`spike2/writer.rs:332`、`:431`，`spike2/harness.rs:1014`、`:1078`。`finish_import` 在唯一 writer 上做最终 `visible()`、文本转换、oracle 比较和 eviction，这段时间会阻挡按键，却未进入该 import 的 `writer_ns`。此外，`cold_load` 按窗口过滤，`cold_open_lru_hit` 和 `materialize_cold_open` 却包含预热。**最小修复**是给收尾单独计时并计入 writer 总时间，按统一的窗口规则输出诊断分组，或在字段名上明确“全程”。`commit_share` 当前能说明整个 redb commit 的占比，不能进一步分解出单次 fsync 的独占时间。

15. **SHOULD_FIX — 冷文档大小统计记录的是抽样预算。** `b6/spike2`，`spike2/corpus.rs:323`、`:545`、`:560`、`:819`。多字节字符可以让每个 block 超出预算，随后的人类插删还会继续改变最终大小。例如抽到 2,048 字节又删除若干字符，最终文档可低于下界，`cold_bytes` 仍加 2,048。**最小修复**是记录最终可见 UTF-8 字节数，并在 setup 中核对实际分布与上下界。1–5 个块和 0–20 次编辑本身确实按计划抽取。

### B3 与 Mac 数字

16. **SHOULD_FIX — “撤销一个旧删除”实际可能撤销含 46 个操作的事务。** `b6/b3`，`b3/old_delete.rs:150`、`:158`、`:187`，Mac JSON 第 7079 行。我用实际 C2 patches 反查，`k=100` 选中事务 134425，其中有 **15 次删除和 31 次插入**；其余三个 `k` 各覆盖两次删除。断言只比较被覆盖 op 的数量，同数量的错误集合也能通过。因此时间与 replay 起点不能归因给那个被选中的删除。四组实际 `replayed` 是 **154、1,026、10,025、100,017**，相对请求的 `k` 是 **+54、+26、+25、+17**。`k=100000` 的三个已提交时间是 **55.55–56.87 ms**，r2 的 52–61 ms 不是这份 JSON 的样本范围。**最小修复**是把现有结果标为“撤销包含该删除的事务”，核对具体 covered IDs，并从 JSON 生成结果表；需要隔离单一删除成本时，给所选删除独立 intent。2b 已提供了更干净的独立场景。[Mac artifact](../../docs/research/2026-11-29-b6-b3-mac.json:7079) · [r2 结果表](../../docs/work/1b-b6.md:270)

17. **SHOULD_FIX — retained 的 `1.50×` 分母在 r2 中写错了。** `b6/b3`，`b3/retained.rs:171`，Mac JSON 第 7899 行。实际公式是 **68,720,037 / 45,846,917 = 1.498902**，分母是无 retained 条件下重建的**额外峰值**。它不是原始 replica 大小，也不是两个进程总峰值之比。反而从各自 root insert 前的 live heap 起算，两次 apply 的额外峰值恰好都是 **45,846,917 字节**。现有 kernel 的确到 commit 才释放 retained，测到的共存路径成立。**最小修复**是更正表头与分母，并保留三个原始量。若要在将来继续声称“两份状态同时存活”，应验证重建期间的重叠；仅检查 apply 前有状态、apply 后有新状态，不能排除未来实现提前释放旧状态。[比值原始数据](../../docs/research/2026-11-29-b6-b3-mac.json:7899) · [kernel 释放位置](../../crates/deve-crdt/src/text/egwalker.rs:1102)

18. **SHOULD_FIX — B3 artifact 无法绑定到确切的被测源码和输入字节。** `b6/b3`，`b3/mod.rs:154`、`:175`、`:261`，Mac JSON 第 13 行。B3 把 manifest 中的 SHA 抄进报告；若同名 `C2.json` 被替换，只要仍能重放，仍会套用 C2 的 B2 基线。Mac artifact 自报 `1fc054d4d` 且 `git_source_dirty=true`。我实算了当前主 checkout 的 C2，SHA 与固定值、artifact 相符，但无法由此倒推出历史进程打开了哪些字节或用了哪个 dirty 源码树。**最小修复**是对实际读入的字节计算 SHA，以摘要启用 B2 对比，并从干净的被审 commit 构建、记录二进制身份。B2 原始 artifact 还保留了精确的 **15,107,713** 字节，可取代硬编码的 15,100,000。[Mac 构建记录](../../docs/research/2026-11-29-b6-b3-mac.json:13) · [B2 原始基线](../../docs/research/2026-11-22-b2-C2.json:100)

19. **NEEDS_VERIFICATION — 正式种子没有给按键窗口提供 Redo 性能样本。** `b6/spike2`，`spike2/load.rs:188`、`:292`、`:322`、`:386`。按源码独立重放默认时间表，窗口内得到 **3 次 Undo、0 次 Redo**。这是从固定种子和概率推出的计划事件数，实际 host 接纳数仍待核。长分支按半开窗口安排在第 1–29 分钟，共 29 次；短于一分钟的测试中 `agent_long_branch` 可以始终是 `null`，现有测试只要求字段存在。**最小修复**是保留正式种子，报告各类实际计数，把 Redo 与长分支的路径见证放到独立诊断用例。最后 2 ms 的 `yield_now()` 没有移动计时起点，但循环在 Linux 上可能消耗 CPU；Mac 的 1.4 ms 唤醒数字不能代替主机观测。[Rust 调度语义](https://doc.rust-lang.org/std/thread/fn.yield_now.html)

### 已核实的正向结论与覆盖边界

- **开环与持久化主路径成立。** 人的计划时间取自独立 RNG，窗口是 `[warm_end,end)`。编码签名、迟醒、阻塞发送、验证和 writer 排队都落在从原计划时间开始的区间内。writer 对同批已接纳热文档去重物化，`Validator::batch` 显式设置 `Durability::Immediate` 并先提交，再回到 writer。redb 5.0.0 对该返回点给出持久化保证。固定 Rust 工具链在 Apple 上的 `sync_data` 路径使用 `F_FULLFSYNC`，Linux 上使用 `fdatasync`；实际主机磁盘仍需现场核验。[redb 5.0.0](https://docs.rs/redb/5.0.0/redb/enum.Durability.html) · [Rust 1.97.0 文件系统实现](https://github.com/rust-lang/rust/blob/1.97.0/library/std/src/sys/fs/unix.rs#L1316-L1336)
- **在有效持久化输入下，没有发现 `S(o)` 的集合算法或阶段 10 拒绝顺序错误。** `authority.rs:134` 的排序并集、无序对 cache、治理 op 的 `with_self` 和重开时的 ID 顺序，与 `validate.rs:761` 的递推相符。第 6 阶段先于第 5 阶段会重复验证完全相同的已知签名，但在已支持的版本及相同记录状态下，返回分类与 B5 一致。精确 walk 分别发生在文档存在性不能由直接依赖证明、被命名的已接纳非治理 op 需要区分 `NotAGrant` 与 `GrantNotInPast`、以及合法形状的 Revert target 不是直接 parent 时。`:1177` 的 `past_walks == 0` 确实参与运行正确性判定。三个回退不应从这一个零计数推断为已覆盖。
- **冷重放和 setup 的主要工作归属成立。** `store.rs:95` 以定长 DocId 和大端 `seq` 编键，`:469` 做单个范围扫描；`validate.rs:1109` 将拒绝帧写往独立 log。对正常生成的文档，扫描只遇到已接纳文本操作。保留一个格式边界：`REJECTED_LOG` 使用的 32 字节值并非 B5 保留的 NodeId，严格的键空间不交性需要 log 类型前缀；命中该指定哈希对于本次 corpus 没有现实影响。结束时八份热文本各自与 redb 重放比较。数据库摘要覆盖四张表的有序键值，setup 测试另比帧文件内容。默认 reader 分块读取；完整 trace JSON、重映射及签名在计划指定的 setup 进程中，运行进程仍执行验证、存储、kernel apply、完整树恢复及热副本加载。trace 作者按原 agent 索引派生，A1 的固定输入为 204 agents，七个 peer 的来源与源码一致。
- **B3 的拟合和 2b 原始计数可以复算。** 从每轮 `link_ns` 求和、取中位数再做对数最小二乘，我得到全范围 **2.616195**、`L≥32` **2.789250**、control edges **2.804340**。`L=128` 的中位总时间为 **14.785582 ms**，每一项的 `replayed` 都等于 `2j−1`。这支持已测区间的拟合。2b 的旧字符来自索引 22，全部样本都满足 `replayed=160679+k`；运行断言只要求下界，若以后要继续发布“恰好”，应区分机制断言和本次观测。每 intent 的两个主对照均为 **23,630,464 字节**，与每作者一个 key 的对照算出 **48.73395 字节/key**，是跨两个规模的平均增量。
- **实际执行范围。** 我运行了 worktree 里已有的测试二进制，12 个不写文件的 B3 测试、authority interning 测试和 verdict 表测试通过。它们没有从审查 SHA 重新构建。会创建数据库或 artifact 的差分、重开、完整 workspace gates、Linux 文件锁与主机负载均未重跑。没有修改文件，也没有联系正式主机。

**正式运行结论：先修复上述六项阻断，并用一份能核对输入身份、24,270 个计划按键、五次导入到达和进程最终峰值的诊断回执验证修复。届时这套 harness 适合执行 D39 的一次正式测量；主机能否达到 16 ms 和 600 MB，仍须由那次运行回答。**

## Delta review of the fix round (2026-11-30)

- **Scope:** `b6/spike2` `7c49e19fb..27a3b5cbc` and `b6/b3` `a46542b5c..a4a87ba28`, effort `high`. Codex ran 6 min 29 s and exited 0.
- **Verdict:** **PASS, no blocker, for a Linux diagnostic run. BLOCK for the official run,** with 8 blockers:
  1. an OOM-killed worker can lose its evidence;
  2. the worker is not bound to the cgroup being read;
  3. the database file's own mount is not checked;
  4. the host and the binary are not identified;
  5. the manifest and the load the worker actually ran can diverge;
  6. results carry no run identity;
  7. keystroke completeness does not reach the memory gate;
  8. imports are still released serially, with an unauthorized 1 s grace.
- **Also:** 6 should-fix items and 1 needs-verification.
- **Prior findings:** 9 of the 19 are fixed and 10 partly fixed; none is unfixed.

### Verbatim

**Linux 短诊断运行：PASS / no blocker。正式主机运行：BLOCKER。** 当前版本可以在已知输入、独立输出路径和已核实的 Linux scope 上采集诊断数据。正式运行仍有两类决定性反例：合规性检查能把较轻的负载或非持久存储判为合格，worker 遭 OOM 时又可能丢失唯一能解释失败的回执。鉴于 D39 只允许一次正式测量，且测得门槛失败本身不能作为重跑理由，这些问题应在 B6.6 之前解决。[D39](../../docs/research/2026-11-18-decision-log.md:44) · [r2 重跑规则](../../docs/work/1b-b6.md:254)

已核对 `spike2@27a3b5cbc`、`b3@a4a87ba28` 和 `main@2898e4cdc`。两份 delta 与 Git diff 逐字节一致，证据包中 spike2 的 21 个文件、B3 的 10 个文件也分别与目标 Git 对象一致。下文 `harness.rs` 等短文件名指 spike2 分支的 `crates/deve-proto-bench/src/spike2/`，`b3/` 指 B3 分支的同名源码目录。以下反例是从代码得到的可达路径，未将它们记成正式主机上已发生的事件。

## 正式运行阻断项

1. **BLOCKER | worker 被杀时，launcher 可能在读取 OOM 证据之前退出。** `harness.rs:956,968–975` 的顺序是等待子进程、解析 raw、读取 cgroup。`worker.rs:713–720,725–734` 将完整结果写成一行 JSON，读取时传播任何解析错误。若 worker 在写第一行中途被杀，文件存在且截断，`read_raw()?` 直接退出。此时子进程的退出状态其实已经拿到，但 artifact、`oom_kill` 和 cgroup 终值都丢了。若 raw 完整，launcher 也会先在同一受限 scope 中把整份文件读成 `String` 并反序列化，之后读出的 `memory.peak`、`anon` 和 `file` 已经包含报告解析的影响。正式五段导入共有 **611,735 帧**，raw 包含逐帧记录。**最小修复**是等待返回后立即采集退出状态和 cgroup 终值，再容错解析 raw；缺失、截断和解码失败都应生成失败回执。报告解析应在受测 scope 外执行。[launcher](../../crates/deve-proto-bench/src/spike2/harness.rs:968) · [raw 读取](../../crates/deve-proto-bench/src/spike2/worker.rs:725) · [Linux cgroup v2 计数语义](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory-interface-files)

2. **BLOCKER | 两个门采用 launcher 退出时看到的 cgroup，缺少 worker 与该 scope 的绑定。** `sample.rs:12–19` 把 `/proc/self/cgroup` 的路径直接拼到 `/sys/fs/cgroup`；`worker.rs:381,401` 没有把 worker 的 cgroup 身份或限额写入 seal，`harness.rs:848–863,971` 最终检查 launcher 自己的位置。普通 `fork/exec` 且无人迁移时，两者确实应相同。反例是 worker 被移入同级 scope，而 launcher 留在原处；此时按键负载可能在宽松限额下运行，结果却使用原 scope 的 `768000000/0`。子树 bind mount 或 cgroup namespace 还可能使直接拼接指向错误位置，或漏掉实际合格的 scope。另一个方向上，`oom_kill` 是层级计数，不标识受害 PID；历史事件或其他进程被杀，可能被归为本次 worker 的正式失败。没有 `memory.swap.peak` 时，`harness.rs:905–915` 的秒级零样本也无法独立证明两次采样之间一直为零。**最小修复**是使用本次专用的新 scope，由 scope 外观察者在启动时绑定 worker PID、cgroup 和初始计数，退出时从同一目录句柄取终值。把受害者未知、其他进程 OOM、worker OOM 分开。无 swap peak 时，需要能证明全程生效的零限额或等价证据。[采样路径](../../crates/deve-proto-bench/src/spike2/sample.rs:12) · [cgroup namespace 路径](https://man7.org/linux/man-pages/man7/cgroup_namespaces.7.html) · [内核对 OOM、swap 和组杀的定义](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory-interface-files)

3. **BLOCKER | 数据库实际可以在 tmpfs 或不持久的 overlay 上，两门仍可通过。** `harness.rs:607–609` 只 canonicalize 数据库的**父目录**。若 `/srv/db` 在 ext4，而 `/srv/db/run.redb` 是单文件 bind mount 或指向 tmpfs 文件的符号链接，检查得到 ext4。反向布置则会误拒真正位于磁盘的数据库。`harness.rs:633–651` 对同深度挂载选最后一行，忽略堆叠挂载的父子关系；`:865–869` 放过除 `tmpfs`、`ramfs` 外的一切类型，包括 `overlay,volatile`。Linux 明确说明 volatile overlay 会省略向 upper 文件系统的同步调用，这直接破坏了 16 ms 门所要求的持久化终点。**最小修复**是以实际打开的数据库文件取得 mount ID，再核对该挂载的 backing device、类型与选项；overlay 的 upper 层或持久性无法核实时保留诊断值。测试应包括文件级 bind、文件符号链接、堆叠挂载及 volatile overlay。[挂载检查](../../crates/deve-proto-bench/src/spike2/harness.rs:603) · [mountinfo 堆叠规则](https://man7.org/linux/man-pages/man5/proc_pid_mountinfo.5.html) · [statx 挂载标识](https://man7.org/linux/man-pages/man2/statx.2.html) · [OverlayFS volatile 语义](https://docs.kernel.org/filesystems/overlayfs.html#volatile-mount)

4. **BLOCKER | 任一满足局部参数的 Linux 主机，以及从另一源码树构建的二进制，都可能取得正式资格。** `harness.rs:838–889` 没有检查 D39 指定的 `hostdare-e`；hostname 在 `:1388` 才写入报告。`src/host.rs:74–98` 的 SHA、dirty 和 rustc 均在运行时从当前工作目录或 `PATH` 取得，`profile` 仅由 `debug_assertions` 推断。把旧二进制放到干净的新 checkout 中运行即可产生错配，即使操作员没有改动任何源码。**最小修复**是把已核实的主机身份、被审提交及其构建产物摘要作为正式运行的输入，并与实际执行文件比对。r2 指定的磁盘、文件系统、其他负载等现场信息也应随运行保存。[资格判定](../../crates/deve-proto-bench/src/spike2/harness.rs:838) · [构建信息来源](../../crates/deve-proto-bench/src/host.rs:74) · [主机流程](../../docs/work/1b-b6.md:204)

5. **BLOCKER | 默认参数、setup manifest 与 worker 实际使用的负载仍可分离。** 有两个不依赖性能波动的反例。
   - **减少实际人数。** `harness.rs:882–885,945–947` 把 manifest 中的实际人数和 agent 数回填进计划值再比较；`worker.rs:539–554` 按实际列表启动线程。保留默认 `meta.params`，将 `meta.people` 从四条缩为一条，剩余人的计划与完成记录仍可逐项相等。把 `cold-docs` 中的一个合法 ID 重复 10,000 次，也能通过 `harness.rs:937–942` 的字节长度检查，但冷开负载会变成反复命中同一文档。
   - **摘要与被解析字节可分离。** `corpus.rs:325–331` 先按路径启动摘要程序，随后第二次按路径打开 JSON。两次打开间替换文件，就能把第一份文件的 SHA 赋给第二份内容。`harness.rs:521–534` 只检查 manifest 中出现的 oracle，没有要求七个固定名字各出现一次并与对应 section 绑定。setup 已计算数据库内容摘要，但只输出到 setup 回执；launcher 没有消费它，也没有验证实际 frame 文件摘要。worker 在每段导入时重新按路径打开 frame 文件。
   
   **最小修复**是仿照 B3 对同一份字节做散列和解析；在 worker 峰值之外核对可信 setup 回执、DB 和 frame 摘要，并绑定传交给 worker 的文件身份。独立检查 4 人、8 agents、唯一冷 ID 集、七项 oracle、热文档实际初始 ops/大小。已复算仓库固定 traces，两份长历史的大小和五段帧数常量本身均正确。[资格回填](../../crates/deve-proto-bench/src/spike2/harness.rs:882) · [setup 摘要](../../crates/deve-proto-bench/src/spike2/corpus.rs:1096) · [B3 对同一份字节的处理](../../crates/deve-proto-bench/src/b3/mod.rs:181)

6. **BLOCKER | raw、seal 和正式 launcher 没有运行身份，可以串用两次运行的结果。** `harness.rs:429–433,948–951` 从 `--out` 推导固定 raw 路径，并删除已有文件。`worker.rs:725–734` 按路径读取两行，均无 run ID。具体交错是，正式 worker A 已写完，launcher A 尚未读；另一个使用独立 DB、同一 `--out` 的诊断 launcher B 删除并重建 raw；A 随后读到 B 的结果。若 B 使用完整 corpus 和较短窗口，`harness.rs:1028–1037` 会使用 **B 的窗口**筛样本，而资格判定仍用 **A 的参数**。A 的正常退出码不能证明文件来自 A。失败时也可能留下上次的最终 artifact。**最小修复**是为每次调用独占创建输出，使用私有 raw 文件或继承的描述符，把 run ID、实际窗口和输入身份写入回执并校验，最后原子发布对应 artifact。[输出路径与启动](../../crates/deve-proto-bench/src/spike2/harness.rs:948) · [窗口来源](../../crates/deve-proto-bench/src/spike2/harness.rs:1028)

7. **BLOCKER | 按键完整性只约束按键门，内存门仍能给不完整负载 `pass`。** `harness.rs:212–216` 只将身份错误加入按键门，`:238–270` 的内存门看不到它；`:1474–1483` 的测试明确要求“缺按键”甚至“无按键”时内存仍 `pass`。此外，计划侧 `window_keys` 到 `load.rs:470–479` 构造完操作才登记，所以生成侧和完成侧同时缺少一个人的负载时，两集合仍相等。**最小修复**是由独立计划提供正式期望集合及每人数量，把缺失、额外、重复和错归并入两门共用的负载完整性。固定种子的期望值已经可以复现，四人分别为 **6,151、6,271、5,862、5,986**，合计 **24,270**。[判定表中的反例](../../crates/deve-proto-bench/src/spike2/harness.rs:1474) · [固定种子回归](../../crates/deve-proto-bench/tests/spike2_schedule.rs:49)

8. **BLOCKER | 导入仍由上一次回执串行放行，新设的 1 秒宽限会接受被推迟的负载。** `load.rs:773–781,799–811` 等待上一段 writer 回执后才能进入下一段；`harness.rs:109,889–897` 只拒绝迟到 **超过** 1 秒的运行。若第 5 分钟的导入直到第 10 分钟加 900 ms 才排空，第二段仍合格，这 900 ms 内原定的第二次到达没有发生。反过来，上一段很早就完成、仅 streamer 调度晚了 1.1 秒，也会被归为不可评估。当前 `start` 还取在打开文件和读取首块之前，不能据此知道首帧何时到达 bulk 队列。**最小修复**是记录独立的绝对到达事件、首帧提交和前段完成时间；暂时保留串行实现时，直接用前段完成是否越过下一次计划到达来标记阻塞。末段正常排空继续单列。D39/r2 没有规定这条 1 秒资格线。[streamer](../../crates/deve-proto-bench/src/spike2/load.rs:773) · [资格线](../../crates/deve-proto-bench/src/spike2/harness.rs:889)

## 其余发现

9. **SHOULD_FIX | worker 的大额报告分配已移出 seal 之后，但 seal 仍早于进程退出。** `worker.rs:691–705` 先写并释放 raw，再读 `VmHWM`，此后仍会打开文件、分配 seal 字符串、写入并同步。未发现旧版那样的大额后续分配，也没有证据表明这几步在本次负载上实际抬高了峰值。对于接近 600 MB 的读数，当前实现仍无法核对退出时高水位。**最小修复**是保留 D39 指定的 `/proc` 字段，同时在等待该 worker 时用 `wait4` 取得其退出资源用量，与 seal 一并记录。Linux man-pages 也明确标注了 `VmHWM` 的精度限制。[worker seal](../../crates/deve-proto-bench/src/spike2/worker.rs:695) · [proc_pid_status(5)](https://man7.org/linux/man-pages/man5/proc_pid_status.5.html) · [wait4(2)](https://man7.org/linux/man-pages/man2/wait4.2.html) · [ru_maxrss 单位](https://man7.org/linux/man-pages/man2/getrusage.2.html)

10. **SHOULD_FIX | 等待控制操作的时间已计入延迟，但超时可以丢掉因果头后继续通过。** `load.rs:423–445,480–489` 的正常等待保留原计划时间 `t`，`writer.rs:452` 从 `t` 计到该文档完成，等待确实由主机承担。问题在超时分支：它清空 `view.head` 后继续发操作。agent 缺历史时，`shared.rs:111–115` 也会返回请求时点之后的快照。`harness.rs:1115–1122` 只报告这两类计数，`:1319–1329` 不据此否决；使用较旧但合法的父版本仍可能通过接纳和文本回放。**最小修复**是遇到无法覆盖的控制头或无法提供的陈旧版本时，将该次负载标为不完整，保留等待和迟到记录。另有一个独立的固定种子偏移：`load.rs:389,415` 在首次 burst 前多抽了一次随即覆盖的 intent。我按源码重放，person-0 首个实际 intent 从 `48071ad0…` 变为 `7b2d6b85…`；删除无用抽样即可恢复这部分内容序列。[人的等待与回退](../../crates/deve-proto-bench/src/spike2/load.rs:423) · [最终正确性判定](../../crates/deve-proto-bench/src/spike2/harness.rs:1319)

11. **SHOULD_FIX | 全程 allocator peak 已修复，单次导入的窗口 peak 仍有竞态。** `src/alloc_count.rs:26–30` 在每次增加 live 时更新永不重置的 `RUN_PEAK`，旧 #7 的全程丢峰交错已关闭。但 `:108–109` 仍是分开的 `LIVE.load` 和 `PEAK.store`。若另一个线程在两者之间完成一次分配并维持该分配，旧 live 值可覆盖新 peak，甚至低于窗口开始时仍存活的字节数。`load.rs:778–780` 又单独读取 `live_before`。这影响 `merge_peak_added_bytes`，不影响 `VmHWM` 门。**最小修复**是让窗口基线、重置及跨边界分配有一致的交接语义，并加该交错的定向测试。[allocator](../../crates/deve-proto-bench/src/alloc_count.rs:108)

12. **SHOULD_FIX | 差分测试仍不能发现少报一次重复响应。** `tests/spike2_authz.rs:750–759` 遍历 validator **实际输出**逐项比较，`:939` 最后只断言 `responses > 0`。若一个已存 op 的重送不产生任何响应，最终状态不变，其余响应均正确，测试仍可通过。固定重开见证在 `:1008–1010` 保留同一 `Arc<Database>`，验证了 validator 内存索引重建，未覆盖 redb 文件真正关闭再打开。**最小修复**是要求每个已验证 delivery index 恰好对应一次首判或重复响应，并让固定见证释放最后一个 DB 句柄后按路径重开。三类 walk 的正反例和同一撤销的身份绑定已实际补上。[逐次比较](../../crates/deve-proto-bench/tests/spike2_authz.rs:750) · [重开见证](../../crates/deve-proto-bench/tests/spike2_authz.rs:1006)

13. **SHOULD_FIX | r2 的 Mac 时间表仍来自上一次运行。** 我用摘要与 artifact 相符的本地 B3 release 二进制执行 `b3 --table`，并直接重算 JSON 样本。新版记录 `low_power_mode=true`，`L=128` 中位总时间为 **35.267 ms**，全区间和 `L≥32` 指数为 **2.551、2.820**；`k=100000` 的三次旧删除事务 Undo 为 **141.573–141.967 ms**；2b 的 `k=0` 为 **230.402–230.458 ms**。r2 仍写 **14.8 ms、2.62、2.79、55.55–56.87 ms、约 92 ms**。覆盖集与 replay 数保持一致。**最小修复**是从已提交 JSON 更新结果表及引用这些耗时的正文，附上本次电源模式。现有记录不足以把全部时间差归因于电源模式。[r2 结果表](../../docs/work/1b-b6.md:271) · [新版拟合](../../docs/research/2026-11-29-b6-b3-mac.json:7063) · [新版旧删除样本](../../docs/research/2026-11-29-b6-b3-mac.json:7425)

14. **SHOULD_FIX | 新旧 B3 artifact 同名 `v1`，新版读取器无法读取上一提交的真实 `v1`。** 我把 `a46542b5c` 已提交的 JSON 直接送入新版 `b3 --table /dev/stdin`，实际报错 `missing field 'cover_indices' at line 7165 column 7`。`b3/mod.rs:57,393–396` 保留旧 schema 名并按新结构严格反序列化。**最小修复**是给新结构升版，或让旧版缺少的证据显示为“未记录”，避免将历史缺值呈现为零或空覆盖集。[读取入口](../../crates/deve-proto-bench/src/b3/mod.rs:393) · [新增必需字段](../../crates/deve-proto-bench/src/b3/old_delete.rs:99)

15. **NEEDS_VERIFICATION | Linux 诊断能看到总峰值，但当前采样无法定位所有阶段的 allocator/RSS 缺口。** `worker.rs:277–309` 在 sampler 启动前已恢复 validator，并完成八份热副本的加载、释放和重载；sampler 在 `:392–409` 才启动，又在 `:624–625` 停止，早于 raw 序列化。若峰值出现在启动重放或结果写出，seal 可以保留高水位，秒级序列却无法指出发生阶段。**最小修复**是在打开 DB 前、恢复后、热副本加载后、排空后及 raw 写完后记录带阶段名的 RSS/HWM 和 allocator 读数。主机上的差距及成因仍待诊断实测。[热副本加载](../../crates/deve-proto-bench/src/spike2/worker.rs:277) · [采样起点](../../crates/deve-proto-bench/src/spike2/worker.rs:392)

## 前次 19 项逐项复核

状态针对前次发现要求解决的问题。`fixed` 表示源码已关闭原反例，运行证据的边界另列于表后。

| 旧编号 | 状态 | 新提交证据与结论 |
|---|---|---|
| 1 | partly fixed | `harness.rs:237–270,905–915` 保留缺值并区分诊断超限；`worker.rs:725–734` 的截断回执和全程 swap 证据仍有缺口。 |
| 2 | partly fixed | `harness.rs:838–889` 已共用 Linux、限额及构建检查，普通 Mac 不能通过；实际挂载、指定主机和构建身份仍未绑定。 |
| 3 | partly fixed | `harness.rs:460–462,502–595,1285,1328` 固定正式 chunk、形状和接纳数；`corpus.rs:325–331` 及 `harness.rs:882–885,937–942` 仍允许输入身份或负载错配。 |
| 4 | partly fixed | `load.rs:773–811`、`harness.rs:889–897,1279–1285` 分开报告迟到和末段排空；上一段阻塞仍有 1 秒未授权宽限。 |
| 5 | fixed | `writer.rs:328–341,383–396`、`worker.rs:213–217,229–238` 均在释放 `visible()` 前取结束时间；缺本热文档完成时间会留下异常。 |
| 6 | partly fixed | `worker.rs:691–705` 已在 raw 写出和大对象释放后封账；`harness.rs:956–971` 尚缺退出高水位复核与可靠失败回执。 |
| 7 | fixed | `src/alloc_count.rs:26–30,100–109` 的全程峰值在分配路径直接更新且永不重置。剩余竞态限于导入窗口。 |
| 8 | fixed | `writer.rs:63–65,272–305,356–365` 保证首帧，后续按预计总字节及耗时切批，超大单帧独立标记。 |
| 9 | partly fixed | `harness.rs:731–805` 能检出已登记按键的漏计、重复和错文档；`:1474–1483` 仍允许不完整负载取得内存 `pass`。 |
| 10 | partly fixed | `shared.rs:94–115` 保留历史窗口左前驱；`load.rs:494–525` 保留控制头并从当前 view 取 Redo 父集。但 `:432–445` 的超时回退仍能丢头。 |
| 11 | partly fixed | `tests/spike2_authz.rs:554–617,750–759,821–845,1006–1017` 已有正反例、首次判定位置、依赖闭包和同一撤销；缺逐 delivery 响应基数及真实文件重开。 |
| 12 | partly fixed | `validate.rs:23–36`、`tests/spike2_support.rs:148–152,206–234` 明确并测试“仅根下创建、parked 不恢复”；治理文档 `1b-b6.md:39–41` 的认证范围仍比源码宽。最小修复是同步该支持矩阵。 |
| 13 | fixed | `store.rs:72–81`、`frames.rs:23–29` 独占创建 setup 输出；`worker.rs:72–85,687–691` 在负载变更前提交一次性标记。第 6 项是新增的报告输出竞争。 |
| 14 | fixed | `writer.rs:513–521` 把完成检查和 eviction 纳入该 import 的 writer 时间；`harness.rs:1131–1142,1228–1233` 对冷开分组一致应用窗口。 |
| 15 | fixed | `corpus.rs:583–597,675–721,953–972` 跟踪实际 UTF-8 字节、限制编辑后的大小，并与内核 `visible()` 的字节数核对。 |
| 16 | partly fixed | `b3/old_delete.rs:183–193,218–225,259–264` 逐 ID 核对整笔事务及其 Undo；`k=100` 确为 15 删、31 插。`1b-b6.md:272` 仍引用旧耗时。 |
| 17 | fixed | `b3/retained.rs:85–95,185–203` 和 Mac JSON `:7975–7980` 给出 `68,720,037 / 45,846,917 = 1.498902`。两次 apply 各自的额外峰值均为 `45,846,917`；峰值时 retained 存活量明确标为推断。 |
| 18 | partly fixed | `b3/mod.rs:181–185,297–306,332–334` 对实际输入和可执行文件散列，B2 基线为 `15,107,713` 字节。本地可执行文件摘要与 JSON 一致，`8660b899e` 到 `a4a87ba28` 只改 artifact；运行时 Git 查询仍不能独立证明构建来源。 |
| 19 | fixed | `tests/spike2_schedule.rs:49–52` 已复现默认窗口 **3 Undo、0 Redo**；`harness.rs:1093–1113` 报告各类实际接纳数，`tests/spike2_run.rs:221–225` 要求独立诊断中的 Redo 与长分支见证。正式主机实际计数待测。 |

**执行与覆盖边界。** 全程只读，未修改文件，未联系 `hostdare-e`。我运行了已有测试二进制中 8 个 spike2/allocator/计划测试和 14 个 B3 测试，均通过；它们没有从审查 SHA 重新构建。另行实算了本地 trace 摘要、事件数、B3 覆盖计数和时间范围，并与已提交 artifact 交叉核对。会写数据库或 artifact 的端到端、差分与重开测试、完整 workspace gates、真实 Linux mount/cgroup/OOM 场景均未执行。因此本审查能判断 harness 是否适合出具判定，不能判断主机本身能否达到 **16 ms / 600 MB**。

## Second delta review (2026-11-30)

- **Scope:** `b6/spike2` `27a3b5cbc..d4a9f9932` and `b6/b3` `a4a87ba28..a4d2422c5`, effort `high`. Codex took about 40 min and exited 0.
- **Threat model given to the reviewer:** an honest operator following the documented procedure; deliberate tampering is out of scope.
- **Verdict:** **BLOCK for the D40 official run.** There are 6 blockers:
  1. evidence is lost when the documented output path is in the container's writable layer;
  2. the exit and OOM evidence are not persisted before the raw file is parsed;
  3. an import's completion time is taken on the receiving thread;
  4. nothing tells an official run from a diagnostic one;
  5. the build's provenance is not verified;
  6. a memory pass is possible without the parent's read after the seal.
- **Also:** 3 should-fix items (the build command and a preflight; OOM attribution needs `SIGKILL`; fsync of the parent directory), 1 nice-to-have, and 1 needs-verification (a rehearsal with the final image).
- **Prior findings:** of the 15, 7 are fixed and 8 partly fixed.
- **Confirmed sound:** the container's cgroup path `/`, and the ext4 volume passing the mount check.

### Verbatim

**结论：D40 正式运行仍有阻断项，不建议消耗这次只跑一次的机会。** 容器内的 cgroup 路径 `/` **不是**阻断项；按契约配置的 ext4 named volume 也可以通过数据库挂载检查。真正的问题是：照文档操作可能在容器退出时丢掉 JSON 和 raw；launcher 没有先持久化退出与 OOM 证据；导入完成时间取错了线程；此外，主机角色、构建来源和最后一次 `VmHWM` 读数仍有误判路径。另有一个确定的可复现性缺口：**只执行文档写出的 `--locked` release 构建，不会自动得到正式资格。**

以下均为**只读源码审查**，不是 D40 实测。为使行号可定位：`H`、`W`、`L`、`Y`、`S`、`C` 分别指 `snapshots/spike2/crates/deve-proto-bench/src/spike2/` 下的 `harness.rs`、`worker.rs`、`load.rs`、`writer.rs`、`sample.rs`、`corpus.rs`；`host.rs`、`alloc_count.rs` 在同一 crate 的 `src/`。`J` 指 `snapshots/b3/docs/research/2026-11-29-b6-b3-mac.json`。

### 发现（按严重性）

| 级别 | 位置与证据 | 诚实运行的失败机制与影响 | 最小修复 |
|---|---|---|---|
| **BLOCKER** | `spec/1b-b6.md:223`、`:231`；`H:471`、`:487`、`:1288`；`W:792`、`:832` | 示例只把 named volume 挂到 `/data`，却要求把 JSON 写到相对路径 `docs/research/…`。若镜像工作目录是常见的仓库目录，操作者即使把 DB 和 frames 正确放在 `/data`，JSON 和紧邻它的 raw 仍在容器可写层；程序能打印“wrote”，随后 `--rm` 删除容器及这两份证据。另一个不需崩溃的反例是输出父目录不存在或不可写：launcher 的前检只查最终文件是否已存在，worker 已标记数据库用过，到写 raw 才失败。Docker 明确区分自动删除的容器文件系统与保留的 named volume。([docs.docker.com](https://docs.docker.com/reference/cli/docker/container/run/)) | 把正式命令写完整：setup 与 run 指向同一 `/data`，预建持久化证据目录，显式传 `--out-dir /data --out /data/evidence/<run>.json`；退出后再复制到仓库。标记 DB 前验证输出目录可创建文件及硬链接。 |
| **BLOCKER** | `H:1382`、`:1395`、`:1428`、`:1510`；`W:849` | worker 退出后，代码确实**先取了**退出状态和 cgroup 终值；但这些值仍只在 launcher 内存。随后 launcher 在同一个 768 MB cgroup 中反序列化完整 `RawRun`、聚合、发布。流式读取省去了整文件 `String`，没有省去完整结果对象。若此阶段 launcher 被杀或 VM 中断，即使卷上的 raw 完好，也不能从 raw 还原 worker 的退出信号和当时的 `oom_kill` 差值。若 launcher 先于 worker 被杀，则连这次采集都不会发生。这里没有声称正式输入必然导致第二次 OOM。([docs.kernel.org](https://docs.kernel.org/admin-guide/cgroup-v2.html)) | 至少在读 raw 前把 run ID、退出状态、首末 cgroup 读数写成小回执并同步到持久卷；大报告移到限额外生成。若要求覆盖 launcher 本身被杀，退出观察者也必须位于受测 cgroup 外。 |
| **BLOCKER** | `Y:519`、`:521`；`L:832`、`:843`；`H:1247`、`:1260` | writer 只发送导入编号 `k`；`end_ns` 是 **streamer 收到回执、重新获得 CPU 之后**的时间。反例：writer 在下一次计划到达前 1 ms 完成，streamer 在计划到达后 1 ms 恢复。前一次导入没有阻塞下一次，代码却将其标为 blocked，使两个正式门都变成 `not_evaluated`。`finish_ns` 是耗时，不是同一时钟上的完成时刻，不能补证。 | writer 在完成点用共享时钟生成时间戳，随 `k` 发回；以该时间与下一次 `scheduled_ns` 比较。保留接收、首次入队时刻作独立诊断。加一个“按时完成、迟收回执”的定向用例。 |
| **BLOCKER** | `spec/1b-b6.md:206`、`:213`；`H:1165`、`:1213`、`:1906`；`host.rs:80` | D40 是唯一正式机，而同一份文档还让操作者在 `hostdare-e` 做一次**非门控**运行。代码没有角色输入；Linux、内存限额、构建和负载等局部条件相同就可正式出判。只要诊断机也提供匹配的 checkout，其单核引起的迟延就可能被发布为正式 `fail`。反过来，D40 漏设 cpuset 也不会因此失去资格。不是要求操作者伪造机器。 | 默认 diagnostic，诊断模式无条件禁止正式 verdict；D40 入口显式选择 official 并预检 arm64、有效 cpuset、限额。宿主 Low Power Mode 等容器不能自证的事实，随 run ID 记录宿主侧证据。 |
| **BLOCKER** | `host.rs:80`、`:96`、`:104`；`H:1213`、`:1231`；`spec/1b-b6.md:218` | 编译进二进制的是一个**提交字符串**；源码清洁度却在**运行时**从当前 checkout 读取。诚实反例：在有一个未提交测试改动的树里用正确 HEAD 编译，之后还原文件，把之前的二进制装进同 SHA 的干净镜像。两项检查都通过，正式门测的却不是指定源码。无需故意伪造 SHA。`option_env!` 的确只在编译期取值。([doc.rust-lang.org](https://doc.rust-lang.org/std/macro.option_env.html)) | 官方构建从该 bundle 的全新 checkout 开始，构建前拒绝脏输入，自动取得完整 HEAD，并记录实际编译器、profile 和二进制摘要；正式入口验证这份构建回执。 |
| **BLOCKER** | `W:804`、`:823`；`H:1371`、`:903`、`:1922`；`S:34` | 握手方向是 **worker 向 stdout 写 `sealed\n`，然后在 stdin 等 EOF**。正常路径上，父进程可以在子进程仍存活时读 `/proc/<pid>/status`。但父读失败返回 `None`，`worker_ok()` 不要求父读成功，最后把 seal 和父读取值 `flatten().max()`。若 seal 读数在门限下、写入并同步 seal 时跨过门限，而父读恰好不可用，仍可能给内存 `pass`。没有证据说明这次 D40 实际会跨线；缺证仍可通过是确定的。([man7.org](https://man7.org/linux/man-pages/man5/proc_pid_status.5.html)) | 正常完成的内存 **pass** 必须有 seal 后的有效父读数，或等价的退出峰值证据。任一可信读数已经超线仍可判 `fail`；读数缺失且未见超线只能 `not_evaluated`。 |
| **SHOULD_FIX** | `spec/1b-b6.md:218`；`host.rs:104`；`H:1213`、`:1417`、`:1429` | 文档写了 pinned、`--locked`、release，却没有提供编译期 `DEVE_BUILD_COMMIT`。普通干净环境照做，编译成功，两门最终因缺 SHA 而 `not_evaluated`；`docker run -e` 补救已来不及。拒判本身正确，问题是可预知的错误直到用掉一次性 DB 后才显露；若完整性和正确性通过，CLI 还可退出 0。([doc.rust-lang.org](https://doc.rust-lang.org/std/macro.option_env.html)) | 给出从干净 checkout 构建的完整命令，如 `DEVE_BUILD_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release -p deve-proto-bench`；正式入口在启动 worker 前预检。命令成功与两门通过要分开报告。 |
| **SHOULD_FIX** | `H:877`、`:891`、`:1400`、`:1484` | `oom_kill` 是计数，不含受害 PID。代码把“**任意**退出信号且差值为正”归作 worker OOM，并用 `saturating_sub` 将终值小于初值变成零；无 raw 时还跳过 worker 身份核对。专用、新建且无人迁移的 D40 已排除了多数混淆，所以不把故意迁移或制造另一受害者列为 blocker。但一个 `SIGTERM` 本身不能证明 worker 被 OOM killer 杀死。([docs.kernel.org](https://docs.kernel.org/admin-guide/cgroup-v2.html)) | 计数倒退判 unknown；至少要求 `SIGKILL` 才视为相容，并把“专用组内推定”与“受害 PID 已确认”分开记录；首末绑定同一 cgroup 身份。 |
| **SHOULD_FIX** | `H:1510`、`:1522` | `create_new`、文件 `sync_all`、同目录 `hard_link` 的确防止覆盖既有报告。但成功返回前没有同步父目录；**不覆盖**不等于 VM 异常断电后最终文件名已经持久化。([man7.org](https://man7.org/linux/man-pages/man2/fsync.2.html)) | 发布最终链接后同步父目录；对需要独立恢复的退出回执同样处理。 |
| **NICE_TO_HAVE** | `C:1134`、`:1199`；`H:583`、`:638`、`:1323` | setup 的逻辑内容摘要没有被 launcher 独立消费；热文档初始 ops、尺寸来自 manifest，不是从 worker 将打开的 DB 独立重算。现有检查已排除多项真实错配。没有找到按文档在新卷正常 setup、无人改库仍能利用此缺口的具体反例，故不把篡改 manifest/DB 当 blocker。 | 如需更强的输入证明，在限额外验证独立 setup 回执和 DB 内容摘要，不把扫描成本计入 worker。 |
| **NEEDS_VERIFICATION** | `spec/1b-b6.md:209`、`:218`、`:223` | bundle 中没有可核对的 D40 镜像定义或该镜像的运行回执。文档所记两项限额探测不是对 Git、构建、输入、procfs、输出持久化的联合验收。 | 用**最终镜像、相同入口/用户/工作目录、一次性测试卷**做只读资格预检和独立的输出留存演练，不消耗正式 setup。逐项条件见下表。 |

### 上轮 15 项复核

状态表示**该项原问题是否关闭**，不等于修复代码已经实机通过。

| ID | 状态 | 快照证据与判定 |
|---|---|---|
| B1 | **PARTLY FIXED** | `H:1382` 先 wait 和采末值，`W:849` 分别返回 raw、seal 的解析结果，`H:1395` 保留错误。缺文件、坏第一段、完整 raw 加截断 seal 不再因 `?` 提前退出；但回执持久化和限额外解析未完成。 |
| B2 | **PARTLY FIXED** | `S:25` 正确处理命名空间 `/`；`W:780`、`:804` 与 `H:1484` 核对 worker 起点和 seal 路径；`H:1175` 检查首末限额，`H:1272` 不再靠秒级零样本推断零 swap。无 raw 的身份缺口和 OOM 受害者推断仍在。 |
| B3 | **FIXED**（D40 威胁模型） | `H:730` 对 **DB 文件** canonicalize 和 stat；`H:746` 用设备号和解码后的路径匹配 mountinfo；`H:1205` 采用磁盘文件系统白名单。原先的“父目录 ext4、文件实际在 tmpfs/overlay”反例不再成立。这不是对 named volume 来源的认证。([man7.org](https://man7.org/linux/man-pages/man5/proc_pid_mountinfo.5.html)) |
| B4 | **PARTLY FIXED** | `host.rs:104` 与 `H:1213` 排除多数旧 SHA 二进制，但 `H:1165` 没有 D40/诊断角色，`host.rs:80` 不能证明构建时源码清洁。 |
| B5 | **PARTLY FIXED** | `C:354` 对同一份字节散列和解析；`H:583` 核对七项 oracle、分段绑定、固定帧数和唯一冷 ID；`H:1323` 核对 frames 摘要与设备/inode；`H:1224`、`:1498` 核对 4/8 及 worker 身份。剩余是数据库初态对 manifest 的独立验证。 |
| B6 | **FIXED**（串用与覆盖） | `H:1294`、`:1336` 产生并传递时间加 PID 的 run ID；`W:798`、`:804`、`:832` 将 ID 写入结果与 seal，并独占创建 raw；`H:1462` 核对 ID，`:1522` 以硬链接拒绝覆盖。即使撞名也应失败而不是复用旧结果。输出留存是另一个问题。 |
| B7 | **FIXED** | `H:950` 从 setup seed 和每人的 `person_plan` 独立于发送记录生成窗口期望集；`H:981`、`:1018` 比较计划、完成身份及重复，`:1796`、`:1803` 汇入共同的不完整原因；`H:252` 两门都不能因共同漏记按键而 `pass`。这不证明 `person_plan` 自身符合外部参考实现。 |
| B8 | **PARTLY FIXED** | `H:1260` 已取消一秒宽限，只比较相邻段，使用严格 `>`，不会把最后一段跨窗口误称为阻塞下一段。`L:843` 的完成时刻仍取自接收线程。 |
| 9 | **PARTLY FIXED** | `W:823`、`H:1371` 新增了有效的正常握手；`H:903`、`:1922` 却仍允许缺少 seal 后父读数的内存 `pass`。 |
| 10 | **FIXED** | `L:393`、`:447`、`:647` 的缺历史/控制回执超时分支停止相应生成并记不完整，不再清空因果头继续；`H:1803`、`:1892` 把它传到正确性和两门。 |
| 11 | **PARTLY FIXED** | `src/alloc_count.rs:109` 在 store 后再次 `fetch_max`，能补回仍存活的分配；交接期间已分配又释放的瞬时峰仍可能漏掉，窗口基线也不是同一原子快照。影响单次导入诊断，不是全程 `RUN_PEAK` 或 `VmHWM` 门。 |
| 12 | **FIXED** | `tests/spike2_authz.rs:750`、`:804` 不再只遍历实际输出，而是核对每项已验证 delivery 的响应；`:1019` 的固定见证按文件路径重开 DB。这里核对的是测试内容，未执行测试。 |
| 13 | **PARTLY FIXED** | `spec/1b-b6.md:280` 已注明新版 artifact、构建来源及 Low Power Mode off；`J:23`、`:7063`、`:7425` 可对照。尚有小而确定的误差：全区间指数 `2.564859…` 保留两位为 **2.56**，不是 `spec/1b-b6.md:286` 的 **2.57**；跨轮“约 25%”也不能由这一份 JSON 单独验证。最小修复是从表生成器转录数值，并指明比较轮次。 |
| 14 | **FIXED** | B3 快照 `crates/deve-proto-bench/src/b3/table.rs:25` 区分旧记录与新结构；`crates/deve-proto-bench/tests/b3.rs:390` 用真实旧版 fixture 和摘要约束兼容性，而非用当前结构伪造旧输入。 |
| 15 | **FIXED**（埋点）；**实测待验** | `W:780`、`:341`、`:374`、`:727`、`:804` 分别记录打开 DB 前、恢复后、热副本后、排空后和 raw 写完后，`H:1949` 汇入报告。阶段边界已有证据位；阶段间瞬时峰和 Linux 上的真实 RSS/allocator 差距仍不能从源码得出。 |

### D40 资格与可行性

**YES** 表示契约中的布置与实现相容，不表示本次已实测；**NO** 表示仅照已写出的命令、没有额外镜像准备或参数，不能满足；**UNKNOWN** 表示需要最终镜像、输入或一次真实运行。表中特意区分**拒绝启动、失去正式资格、门不能通过、仅作诊断**，因为代码对这四种情况的行为不同。

| 条件 | 实施位置 | 可满足？ | 依据／必须核验的事实 |
|---|---|---:|---|
| Linux；D40 是指定的 Debian 13/arm64 Docker Desktop，虚拟机有 CPU 0、1，Mac 未开低电量模式 | `H:1172`；`spec/1b-b6.md:206` | **YES**（配置）；**UNKNOWN**（实际） | Docker 命令明确选 `--cpuset-cpus=0,1`。程序硬查的只有 Linux，不硬查发行版、D40 身份、有效 CPU 集或宿主电源模式。不能以 `eligible=true` 反证这些环境要求。([docs.docker.com](https://docs.docker.com/reference/cli/docker/container/run/)) |
| cgroup v2 可定位；`0::/` 对应容器自己的 `/sys/fs/cgroup` | `S:13`、`:25`；`H:1175` | **YES** | 代码去掉路径开头的 `/` 再 join，结果是 `/sys/fs/cgroup` 本身，并检查 `memory.current` 是否存在。不会把它拼成宿主机路径。前提是镜像启动时确有对应的 cgroupfs 挂载。([docs.kernel.org](https://docs.kernel.org/admin-guide/cgroup-v2.html)) |
| 启动和结束时均为 `memory.max=768000000`、`memory.swap.max=0` | `S:134`；`H:1175` | **YES** | 官方命令将 memory 与 memory-swap 设为相同值；契约还记载了这两个文件的探测值。代码要求**两端**精确相等，不接受 `max` 或 768 MiB 的近似值。([docs.docker.com](https://docs.docker.com/reference/cli/docker/container/run/)) |
| `memory.events` 的 `oom_kill` 首末可读，退出状态可解释 | `S:134`；`H:877`、`:1198` | **UNKNOWN** | 最终运行用户须可读两次计数。正差加正常退出→归入其他进程、失格；零差加信号→原因未知、失格；正差加信号→实现认定 breach，归因局限见上。历史非零而本轮零差不会直接造成失败。([docs.kernel.org](https://docs.kernel.org/admin-guide/cgroup-v2.html)) |
| 有覆盖全程的零 swap 证据 | `H:1272`、`:1914`、`:285` | **YES** | 首选 `memory.swap.peak`；无该文件时接受首末 `memory.swap.max=0`。在专用、运行中不改限额的 D40 与契约相容；不是依靠瞬时 `memory.swap.current=0`。([docs.kernel.org](https://docs.kernel.org/admin-guide/cgroup-v2.html)) |
| 数据库实际文件位于可认可的磁盘挂载 | `H:707`、`:730`、`:746`、`:1205` | **YES** | 必须把实际 DB 指到 `/data`。容器由其自己的 `/proc/self/mountinfo` 取得挂载点、类型和 `major:minor`，与该文件 `st_dev` 匹配；ext4 在白名单内。cgroup 路径 `/` 不参与这个判断。若 DB 留在默认 overlay，同一个 Docker 命令仍会失格。`findmnt -T` 是文档的独立检查，不是代码实现。([man7.org](https://man7.org/linux/man-pages/man5/proc_pid_mountinfo.5.html)) |
| 已正确 setup 的新 DB、可打开的 frames、可写 DB；不得重复消费 | `H:1288`、`:1305`、`:1323`；`W:788`、`:792` | **UNKNOWN** | 新建空卷**不等于**已做 setup。须先把 setup 结果放进同一卷，把相同路径交给 launcher/worker，并保留正确属主和权限。已用过的 DB 会被拒绝。 |
| SHA 工具、七份正确 trace、对应 oracle 与分段 | `C:289`、`:310`、`:354`；`H:156`、`:583` | **UNKNOWN** | setup 须能读到实际 trace，且有可执行 `sha256sum` 或 `shasum`；launcher 也须能计算 frames 摘要。正式检查用**编译内置**的 pins，不因操作者改传 `--sha-file` 而放宽。热 oracle 是 S1/C2；五个 import 的名字、顺序、分段归属、帧数均须吻合。 |
| setup 是默认参数、输入形状正确 | `C:117`；`H:583`、`:638`、`:1240` | **YES**（默认 setup） | 包括默认 seed、两份长热文档和六份短热文档、热文档 ops/尺寸条件、10,000 个不重复冷 ID、冷尺寸范围与统计、五段导入。不可只提供一份自称默认的任意 manifest；也不可把已有检查误说成已独立扫描全部 DB 内容。 |
| frame 内容和 worker 读取的文件身份一致 | `H:1323`、`:1454`；`W:792`；`L:843` | **YES** | 启动时对比 frames 摘要及散列前后文件身份，向 worker 传设备/inode；同一不变卷、同一文件满足。只复制 DB、漏带或混用 `imports.frames` 不能算正式输入。 |
| 构建时有完整 `DEVE_BUILD_COMMIT`，与运行时 Git HEAD 精确一致 | `host.rs:96`、`:104`；`H:1213` | **NO**（仅文档构建）；**UNKNOWN**（现成镜像） | `--locked --release` 不会设置这个变量，运行时 `-e` 也无效。镜像只有在**构建时**已嵌入对应完整提交时才可能通过。([doc.rust-lang.org](https://doc.rust-lang.org/std/macro.option_env.html)) |
| 运行时 Git 可用且指定源码范围干净 | `host.rs:80`、`:96`；`H:1234` | **UNKNOWN** | 不能只复制 release 二进制。运行用户的 `PATH` 须有 Git，工作目录须使 `rev-parse HEAD` 和 scoped `git status` 成功，`.git`、对象、权限和仓库所有权配置都须可用。建议从仓库根运行。检查使用 `--untracked-files=no`，并非全树构建证明。 |
| release、锁文件、指定工具链 | `host.rs:96`；`H:1231`；`snapshots/spike2/rust-toolchain.toml:2`；`spec/1b-b6.md:218` | **UNKNOWN** | 构建阶段须有可用的 **Rust 1.97.0**、锁定依赖及可在目标 arm64 镜像执行的产物。硬门用 `debug_assertions` 区分 profile；既不验证实际编译器，也不验证是否用了 `--locked`。运行时 `rustc -V` 是信息字段，**运行镜像无 rustc 本身不会失格**。 |
| 完整正式负载参数与生成器数 | `H:538`、`:1224`、`:1243`、`:1498` | **YES** | 默认 4 人、8 agents、120 s 热身、30 min 窗口、在第 5/10/15/20/25 分钟安排导入、每秒冷开、LRU 16、chunk 1024、burst 20–200、undo 2%、redo 25%、60 s 长分支。实际参数必须等于 plan，worker 启动的生成器必须与 setup 相符。 |
| raw、seal、DB、窗口和 cgroup 属于本次 worker | `H:1336`、`:1454`、`:1462`、`:1484`；`W:798`、`:804` | **YES**（正常继承） | launcher 生成 run ID；核对 raw/seal、canonical DB 路径、窗口、文件、worker 起点及 seal 的 cgroup 路径。在不迁移进程的专用容器里，父子同为 `/` 完全正常。raw 缺失时不能声称已完成这些身份核对。([docs.kernel.org](https://docs.kernel.org/admin-guide/cgroup-v2.html)) |
| 没有被上一段导入阻塞的到达 | `H:1247`、`:1260`；`L:832` | **UNKNOWN** | 这是运行结果，不是镜像属性；当前实现还混入接收线程调度延迟。 |
| worker 完整退出、raw 和 seal 可解码、能采 worker `VmHWM` | `W:804`、`:823`、`:849`；`S:34`；`H:903`、`:1371`、`:1922` | **UNKNOWN** | 镜像须允许父进程读活着的子进程 `/proc/<pid>/status`，且该文件有可解析 `VmHWM`。worker 写 stdout，launcher 关闭 stdin，不需要人工输入或 TTY。结束码 0、raw 和 seal 皆有才算正常完成；当前实现对内存 pass 错误地允许只用 seal。`VmRSS` 不是门。([man7.org](https://man7.org/linux/man-pages/man5/proc_pid_status.5.html)) |
| 窗口期望按键、负载完整性、运行内正确性 | `H:950`、`:981`、`:1796`、`:1871`；`H:252` | **UNKNOWN** | 期望集和完成记录须匹配，不能漏、重或出现意外身份；生成器不能报告不完整。另查 rejected/parked/duplicates、writer 异常与拒绝、最终 parked、往返与导入 oracle、最终文本、实际接纳帧数和不应发生的 past walk。都需要真实运行。 |
| 正式门本身 | `H:147`、`:252`、`:285`、`:1906` | **UNKNOWN** | 按键 p95 ≤16 ms；worker `VmHWM` ≤600,000,000 字节、无本轮 OOM、无 swap。`eligibility.eligible` 不等于两门通过；在其余正式资格成立时，已证实的内存 breach 即便运行不完整仍可出 `fail`。`memory.peak`、`memory.stat`、磁盘型号等诊断字段不是独立硬门。 |
| JSON/raw 可成功发布，并在 `--rm` 后取回 | `H:471`、`:487`、`:1510`；`spec/1b-b6.md:223` | **NO**（按示例仅挂 `/data`，输出在仓库）；**YES**（显式置于持久卷） | 最终名须不存在，目录须可写、空间足够、支持硬链接。DB 在卷上并不能保护放在别处的证据。这是交付成功的前提，不在 `eligibility()` 中。([docs.docker.com](https://docs.docker.com/reference/cli/docker/container/run/)) |

**最终判定：D40 有 blocker。** 应先修持久输出与退出回执、writer 完成时间、正式/诊断角色、构建来源验证，以及 seal 后缺读数仍可通过的路径。**不需要为容器的 `0::/` 改写 cgroup 路径，也没有理由仅因 Docker 根文件系统是 overlay 就拒绝 `/data` 上的 ext4 DB。**

**`hostdare-e`：只作诊断，不门控。** 通过可以记作补充证据，失败不能否决 D40；当前实现不会自动保证这一点。

**未覆盖：**未修改文件，未构建或运行 Cargo、Docker、测试或基准，未联系 `hostdare-e`；未验证最终镜像、真实卷、procfs 可读性、断电恢复、实际 OOM 受害者或 16 ms／600 MB 结果。既有探测与 JSON 只作为已提交记录使用，没有当作本轮实测。

## Third check (2026-11-30)

- **Scope:** `b6/spike2` `d4a9f9932..50565277d`, with gpt-6.2-sol at effort `high`. Codex ran 413 s and exited 0.
- **Verdict: BLOCK, with 4 blockers.**
  1. A long output name gives a receipt file name over 255 bytes.
  2. There is no exit record from outside the container if the launcher dies before its receipt.
  3. A missing raw file loses the reasons a run is ineligible, so the run could be given an official memory fail.
  4. The worker's last memory growth could come after the parent's read.
- **Also:** 3 should-fix items (build-time cleanliness, host conditions for D40, the import report interval and disconnects) and 1 needs-verification (the image rehearsal).
- **Prior items:** of the nine, 5 are fixed and 4 partly fixed.
- **Report soundness:** the reviewer confirms the report cannot give a pass from a receipt alone.

### Verbatim

**BLOCK｜`50565277d` 仍不适合启动 D40 正式运行。** 第三轮修复了导入阻塞时间的来源、诊断角色默认值、正常退出后的回执持久化，以及内存门缺少任一读数仍能通过的问题。仍有四条阻断路径：合法输出名能让退出回执写不出来，launcher 中断后没有独立的退出证据，报告缺少 raw 时能把失格运行判为正式内存失败，以及最后一次内存读数仍可能早于 worker 的最后一次内存增长。

已核对 `b6/spike2@50565277d` 工作树干净，`main@eb9b651f9` 与指定基线一致，所给补丁与 `git diff d4a9f9932..50565277d` 逐字节一致。以下行号指审查分支 HEAD，主线计划单独注明。

## B / 对抗性发现

1. **BLOCKER — 输出探测通过，退出回执仍可能因文件名超长而丢失。** `probe_out_dir` 测试的最长后缀是 `.probe-link`，实际的 `.receipt.json` 更长。以 18 字节 run ID 和 225 字节输出 basename 为例，探测链接名是 255 字节，raw 名是 254 字节，receipt 名是 257 字节。ext4 允许前两者，拒绝第三者。操作者可按文档选一个合法文件名，worker 也可正常跑完，launcher 却在数据库已被标记使用后才首次尝试创建 receipt。report 随即失去必需的输入。**最小修复**：在打开数据库前验证实际派生路径，或让 raw、receipt 和临时文件使用仅由 run ID 派生的短文件名。[探测路径](../../crates/deve-proto-bench/src/spike2/receipt.rs#L353) · [回执派生与发布](../../crates/deve-proto-bench/src/spike2/harness.rs#L1519) · [ext4 文件名上限](https://docs.kernel.org/filesystems/ext4/directory.html)

2. **BLOCKER — 唯一退出观察者仍在受测容器内。** 正常路径确实是 `wait`、采 cgroup 末值、写 receipt、同步文件和目录，然后退出。若 worker 已经退出而 launcher 在同步前被杀，或者 launcher 先于 worker 消失，卷上可能只有 raw、半份 receipt，甚至没有可恢复的退出记录。磁盘耗尽也有同样的证据缺口：探测只写入几字节并删除，raw 可以用掉余量，随后 receipt 写入失败。当前 `--rm` 流程没有容器外的持久退出记录可补证。**最小修复**：启动前在限额外持久登记 run ID 和容器身份，独立记录容器退出及可取得的 OOM 证据，并让 report 能据此生成基础设施失败件。为小回执预留写入空间，并以同步后发布的方式避免把半份 JSON 留在最终路径。[等待与持久化](../../crates/deve-proto-bench/src/spike2/harness.rs#L1578) · [回执写入](../../crates/deve-proto-bench/src/spike2/receipt.rs#L395) · [Docker `--rm`](https://docs.docker.com/reference/cli/docker/container/run/) · [Linux cgroup v2 OOM 行为](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory-interface-files)

3. **BLOCKER — 同一份 receipt 可以因 raw 丢失而从失格变成正式内存 `fail`。** 反例是一次第 5 分钟导入越过第 10 分钟到达点，worker 最终正常退出，launcher 也读到超过 600 MB 的 `VmHWM`。raw 完好时，`blocked_imports` 使该次失格，内存门为 `not_evaluated`。若 raw 丢失，或操作者误传了不存在的 `--raw`，report 用空 `RawRun` 继续，空导入列表消除了失格理由。`complete=false` 能阻止 `pass`，但只要 `ineligible` 为空，内存越线仍优先给出正式 `fail`。这会把同一次失格运行变成按计划不能因失败而重跑的结果。**最小修复**：将导入资格区分为已满足、已违反和未知。缺 raw 时保留越线和 OOM 证据，资格记为未知。若要让某类提前 OOM 直接判门，应明确它在缺少导入证据时适用的条件。[缺 raw 的处理](../../crates/deve-proto-bench/src/spike2/receipt.rs#L510) · [资格判断](../../crates/deve-proto-bench/src/spike2/harness.rs#L1393) · [内存判门优先级](../../crates/deve-proto-bench/src/spike2/harness.rs#L410)

4. **BLOCKER — 两份 `VmHWM` 都存在，仍可能漏掉退出前的新峰值。** worker `flush("sealed\n")` 后才首次调用 `stdin()`。父进程可以先读到通知并抓取 `VmHWM`，随后 worker 才初始化 Rust 的缓冲 stdin、等待 EOF 并退出。若后续触页使峰值跨过 600 MB，两份必需读数都可能仍在阈值内。源码确认这个调度顺序可发生，尚无证据表明本次负载会处于这个临界区间。**最小修复**：在发送 `sealed` 前完成握手所需的初始化，并在 Linux 上保存该 worker 的 `wait4` 退出峰值作为最后一道校验。保留计划规定的两次 `/proc` 读数。[worker 握手](../../crates/deve-proto-bench/src/spike2/worker.rs#L820) · [父进程采样](../../crates/deve-proto-bench/src/spike2/harness.rs#L1559) · [Rust 1.97.0 的 `stdin()` 实现](https://github.com/rust-lang/rust/blob/1.97.0/library/std/src/io/stdio.rs#L319-L327) · [Linux `wait4`](https://man7.org/linux/man-pages/man2/wait4.2.html)

5. **SHOULD_FIX — 构建回执绑定了可执行文件，清洁度仍只在构建后检查。** `spike2-build-receipt` 和 `--mode build-receipt` 等价。正式入口核对当前二进制的 SHA-256、编译进的提交和 release 状态。独立回执命令仍可为一个旧二进制签发回执：在同一 HEAD 有未提交改动时编译，随后恢复源码，误用先前的二进制生成 receipt，所有现有字段都能匹配。`rustc -V` 与命令字符串也是事后记录。**最小修复**：在同一个 Docker 构建步骤中，构建前检查预期完整 SHA 和清洁度，从空构建目录执行锁定构建，构建后立即签发回执。做成这样后，移除运行时 Git HEAD 与 dirty 门是合理的，运行目录只能说明当下 checkout 的状态。[构建回执实现](../../crates/deve-proto-bench/src/spike2/receipt.rs#L194) · [运行时校验](../../crates/deve-proto-bench/src/spike2/receipt.rs#L124) · [Rust `option_env!`](https://doc.rust-lang.org/std/macro.option_env.html) · [Git `status`](https://git-scm.com/docs/git-status)

6. **SHOULD_FIX — 当前命令可通过容器预检，却漏掉 D40 的宿主条件。** 主线计划要求 Mac 关闭低电量模式。新流程没有这一步，Linux 容器中的 `low_power_mode` 固定为 `null`。操作者照新命令在低电量模式下运行，仍可得到正式 verdict。命令也依赖当前 Docker context 和平台默认值。**最小修复**：正式命令显式指向已确认的 Docker Desktop context 和 `linux/arm64`，在启动前检查宿主电源模式，将结果与 run ID 一起保留。[D40 命令](../../crates/deve-proto-bench/src/spike2/harness.rs#L54) · [宿主字段](../../crates/deve-proto-bench/src/spike2/harness.rs#L1244) · [Docker CLI 环境变量](https://docs.docker.com/reference/cli/docker/#environment-variables)

7. **SHOULD_FIX — 导入边界的 verdict 已改正，报告区间和断连处理仍有缺口。** 报告的导入期间按键集合和 `drained_past_window_s` 仍使用 streamer 收信时刻 `end_ns`。writer 按时完成而 streamer 晚获调度时，报告会把之后的按键算进来，甚至误报排空跨窗。另一个异常路径是 writer 发送端断开却未设置 `shared.fail`，例如线程 panic。`Disconnected` 会被当作可重试错误无限循环，worker 又先 join streamer。**最小修复**：用 `completed_ns` 截断导入诊断区间，单独保留收信时间。断连立即结束该次运行并记录缺失的完成回执。[完成回执接收](../../crates/deve-proto-bench/src/spike2/load.rs#L835) · [join 顺序](../../crates/deve-proto-bench/src/spike2/worker.rs#L637) · [导入报告区间](../../crates/deve-proto-bench/src/spike2/harness.rs#L2031)

8. **NEEDS_VERIFICATION — 文档里的 fresh clone 加 `COPY . .` 可以通过 clean 检查，最终镜像尚未验收。** `docker build -f - .` 的 `.` 是本地目录上下文，stdin 只提供 Dockerfile。指定提交没有 `.dockerignore`。正常 fresh clone 的 `.git` 是随上下文复制的真实目录，`COPY` 到 `/src` 并不会使 Git 状态变脏。构建生成的 `target/` 被 Git 忽略，`/build-receipt.json` 又在工作树之外。换成链接 worktree、远程 Git 上下文默认丢掉 `.git`，或自行把 Dockerfile 放进工作树，都可能改变结果。**最小验证**：用文档原命令构建最终 arm64 镜像，核对容器内 HEAD、空 `git status`、工具链和二进制摘要，再用一次性卷验收 preflight、seal、正常 report、缺 raw 的失败件及 `--rm` 后取证。[Docker 构建命令](../../crates/deve-proto-bench/src/spike2/harness.rs#L63) · [Git 清洁度检查](../../crates/deve-proto-bench/src/spike2/receipt.rs#L230) · [Docker 本地与 Git 构建上下文](https://docs.docker.com/build/concepts/context/) · [Docker `COPY` 语义](https://docs.docker.com/reference/dockerfile/#copy)

## A / 上轮九项复核

`H`、`R`、`W`、`L`、`Y` 分别指 `spike2/` 下的 `harness.rs`、`receipt.rs`、`worker.rs`、`load.rs`、`writer.rs`。

| 上轮 | 状态 | HEAD 证据 |
|---|---|---|
| 1. 持久输出与写入前检 | **部分修复** | `H:89–116` 把三份证据写入 `/data/evidence` 并安排取回。`H:1460–1488` 在打开数据库前探测创建、硬链接、删除及目录同步。实际 receipt 名未覆盖，见发现 1。 |
| 2. 退出证据先持久化 | **部分修复** | `H:1579–1624` 在 wait 后取末值并同步 receipt，无 raw 解析。`R:481–556` 可在限额外用有效 receipt 生成缺 raw 的失败件。launcher 丢失及缺 raw 导致资格变化仍有问题。 |
| 3. 导入完成点 | **已修复** | `Y:515–523` 在最终物化、核对和驱逐后打时间戳。`L:835–848` 匹配导入编号并保留收信时刻。`H:1408–1413` 用严格 `>` 比较 writer 完成与下一计划到达。两者在同一进程用同一个 `Instant` 原点。缺字段会导致 raw 解析失败，缺一整段使 `W:703–712` 标记运行不完整。单线程顺序和编号检查约束正常路径。Linux 上 Rust `Instant` 使用单调时钟，墙钟调整不进入比较。[Rust `Instant`](https://doc.rust-lang.org/stable/std/time/struct.Instant.html) |
| 4. 正式与诊断角色 | **部分修复** | `R:49–64` 默认 diagnostic，`H:1318–1324` 保证诊断角色永远失格。`H:1462–1488` 与 `R:300–336` 在开库前检查 `aarch64`、有效 CPU 数恰好为 2、两项内存限额及构建回执。D40 宿主条件仍缺记录，见发现 6。[Linux `cpuset.cpus.effective`](https://docs.kernel.org/admin-guide/cgroup-v2.html#cpuset-interface-files) |
| 5. 构建来源 | **部分修复** | `main.rs:155–158` 提供入口，`R:230–263` 检查当下 checkout 并记录二进制摘要，`R:124–183` 在运行时核对。旧二进制仍可被事后签发，见发现 5。 |
| 6. 内存门要求 seal 后父读数 | **已修复原反例** | `H:374–417,2138–2151` 同时要求 seal 的值和父进程的值，缺一份便无法通过。两份读数之后的退出窗口是发现 4。 |
| 7. 构建命令和启动前检 | **已修复** | `H:72–78` 显式设置 `DEVE_BUILD_COMMIT`，使用 `--locked --release` 并生成回执。`H:1462–1488` 在开库前拒绝无效构建。最终镜像尚待演练。 |
| 8. OOM 信号和倒退计数 | **已修复原反例** | `H:991–1035` 仅在 `SIGKILL` 且计数上升时推定 worker OOM，倒退或读不到判 unknown。`R:526–538` 在没有 raw 时仍核对父进程看见的 worker cgroup。内核计数涵盖该组被任何 OOM killer 杀掉的进程，代码也将受害者标为推定。[Linux `memory.events`](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory-interface-files) |
| 9. 发布后同步父目录 | **已修复** | `H:1708–1736` 同步报告文件、发布硬链接并同步目录。`R:395–406` 同步回执文件和目录。正常流程中，回执的目录同步也覆盖同目录的 raw 文件名。[Linux `fsync`](https://man7.org/linux/man-pages/man2/fsync.2.html) |

## C / 正式运行判定

**现有 report 无法仅凭有效 receipt 给出 `pass`。** 缺少可解码的 raw 或 seal 会让 `complete=false`，两门都无法通过。诊断角色即使用正式镜像生成报告也无法升级。找到的报告错误是**缺证时可能给出正式内存 `fail`**，以及两份内存读数都存在时仍可能遗漏退出峰值。

先关闭发现 **1–4**，再用最终镜像完成发现 **8** 的独立演练，并记录发现 **6** 的宿主条件。届时这轮窄审查才支持启动 D40，实际的 16 ms 和 600 MB 结果由正式运行给出。

**未覆盖**：没有修改文件，没有运行 Cargo 构建、测试或基准。Docker daemon 只读查询被本机 socket 权限拒绝，镜像 manifest 查询也被网络权限阻止。未验证精确基础镜像标签、最终镜像构建、真实 ext4 卷、procfs 握手、OOM 受害者、断电留存或正式负载的门控结果。

## Fourth check: the D41 integration (2026-11-30)

- **Scope:** `b6/spike2` `50565277d..f0e7f1ef1`, with gpt-6.2-sol at effort `high`. Codex ran 401 s and exited 0.
- **Verdict: BLOCK, with 2 blockers.**
  1. When an import's completion record is missing (a writer failure mid-import), the blocked-import check sees only completed pairs. A run whose eligibility is unknown could then still get an official memory fail.
  2. The two procedure texts disagree (`--rm` in the plan), and `docker inspect`/`rm` are not tied together.
- **Should-fix:**
  - a writer panic can hang the run;
  - pin the Docker context, and take power evidence at both ends;
  - put the D41 definition into the plan's Gates section and the receipts.
- **Needs verification:** a read of the peak at exit.
- **D41 itself passes:** every hot-document op is reported and applied in order, the timing ends after the fsynced commit and the rope update, and the ropes are checked at load and at the end.

### Verbatim

**BLOCK｜`f0e7f1ef1` 还不适合启动 D40 正式运行。** D41 的热文档更新和按键计时通过静态审查。阻断点在判门和取证：一次已失格的运行仍可能得到正式内存 `fail`，正式流程也仍有丢失容器退出证据的路径。

已核对 `b6/spike2` 的 `HEAD` 为 `f0e7f1ef17e55b931a139f1bc86a72c6b4c89c59`，工作树干净。指定范围有八个 `spike2` 源文件变更。仓库根目录没有匹配的测试，但实际 diff 修改了 crate 下的 `crates/deve-proto-bench/tests/spike2_run.rs`，本审查也读取了它。以下源码行号均指该提交。

## 发现

1. **BLOCKER** — **raw 可以完整写出，但导入记录缺一项时，仍可能误判正式内存 `fail`。** 假设 S2 到第 10 分钟后才完成，随后 S3 的 redb 提交报错。writer 设置失败状态，streamer 返回已完成的 S2 记录，worker 仍可以写出 `complete=false` 的 raw 和 seal。`blocked_imports` 只比较相邻的两条**已完成**记录，缺少 S3 就看不到它已被阻塞。raw 可解码，首条导入也保留了正确的文件身份，因此这两项检查都无法补上资格缺口。若 `VmHWM` 超过 600 MB，其余资格检查通过，JSON 会给出正式内存 `fail`。**最小修复**是将每次导入的完成戳与计划中下一次的到达时间比较，并在缺少必要记录时将资格标为未知，保留越线诊断。用这条反例补测。[load.rs:833](../../crates/deve-proto-bench/src/spike2/load.rs:833) · [worker.rs:756](../../crates/deve-proto-bench/src/spike2/worker.rs:756) · [harness.rs:1456](../../crates/deve-proto-bench/src/spike2/harness.rs:1456) · [harness.rs:1491](../../crates/deve-proto-bench/src/spike2/harness.rs:1491) · [harness.rs:465](../../crates/deve-proto-bench/src/spike2/harness.rs:465)

2. **BLOCKER** — **照任一份随附流程操作，仍可能丢掉容器外的退出证据。** 主计划仍写 `docker run --rm`，容器退出时会被自动移除。源码操作指南保留容器，但 `inspect`、`logs` 和 `rm` 是彼此独立的命令。若 launcher 未留下最终回执、第一次 `inspect` 短暂失败，下一条 `rm` 仍可能成功。重定向留下的空 JSON 又会让 `spike2-report` 在读取预留回执前退出。即使 `inspect` 成功，Docker 卷满时，默认写回同一卷的报告仍可能发布失败。**最小修复**是统一两份流程，启动时在宿主保存容器 ID，成功保存并校验退出证据后才删除容器。让 report 把辅助证据读取错误写入失败件，并为卷满场景提供独立文件系统上的 `--out`。[1b-b6.md:220](../../docs/work/1b-b6.md:220) · [harness.rs:127](../../crates/deve-proto-bench/src/spike2/harness.rs:127) · [receipt.rs:763](../../crates/deve-proto-bench/src/spike2/receipt.rs:763) · [Docker `--rm` 与 `--cidfile`](https://docs.docker.com/reference/cli/docker/container/run/) · [Linux `fsync` 的 `ENOSPC`](https://man7.org/linux/man-pages/man2/fsync.2.html)

3. **SHOULD_FIX** — **writer 在 streamer 等待完成通知之前退出，运行仍可能挂住。** 若 writer 在一段大导入中途 panic，完成通知的发送端会断开，但 panic 绕过了 writer 的 `Err` 分支。bulk 队列填满后，verifier 卡在 `push_bulk`，streamer 随后卡在同步 `send`，到不了新增的 `recv_timeout(Disconnected)` 分支。worker 又先等 streamer，之后才 join writer。**最小修复**是在 writer 异常退出时立即设置共享失败状态，并唤醒队列等待者，覆盖队列尚有空间和已经填满两种情形。[writer.rs:234](../../crates/deve-proto-bench/src/spike2/writer.rs:234) · [shared.rs:315](../../crates/deve-proto-bench/src/spike2/shared.rs:315) · [load.rs:816](../../crates/deve-proto-bench/src/spike2/load.rs:816) · [worker.rs:678](../../crates/deve-proto-bench/src/spike2/worker.rs:678)

4. **SHOULD_FIX** — **报告可以把另一套 Docker 环境的运行认作 D40。** 指南显式指定了 `linux/arm64`，但命令仍随当前 Docker context。若 Mac 上另一个本地容器引擎也提供相同的架构、文件系统和 cgroup 读数，预检可以通过。报告记录 context 和版本，却只用 `pmset` 判宿主资格。`--container-state` 可省略，即使提供，检查也只比较退出码和单向 OOM 证据。若 Mac 在运行中切换电源，单次启动前采样也无法说明整个窗口的电源模式。**最小修复**是对所有命令显式使用已核实的 Docker Desktop context，将该容器的已退出状态与运行身份绑定，并在消耗 fresh setup 前校验电源模式。若运行中允许切换电源，保留模式变化记录。[harness.rs:117](../../crates/deve-proto-bench/src/spike2/harness.rs:117) · [harness.rs:1461](../../crates/deve-proto-bench/src/spike2/harness.rs:1461) · [receipt.rs:624](../../crates/deve-proto-bench/src/spike2/receipt.rs:624) · [Docker Desktop for Mac 的 context](https://docs.docker.com/desktop/setup/install/mac-permission-requirements/) · [Apple 的电源模式说明](https://support.apple.com/en-euro/101613)

5. **SHOULD_FIX** — **D41 定义没有贯穿文档和证据格式。** 当前 harness 和正常报告准确表达了 D41 的两个结束条件，仍使用 16 ms 门槛。回执没有记录门定义或计时版本，基础设施失败件只写门名。工作项的 B6.7 段正确，但前面的 Gates 和 Known risk 仍把完整 `visible()` 写成当前结束点。一个实际后果是，误用 `50565277d` 的 `--mode report` 可读取相同 v1 schema 的新证据。旧 reader 会忽略新增字段，用旧定义解释 rope 延迟，也不会检查新增的 viewer 正确性结果。**最小修复**是把 D41 结束条件写进主 Gates 段，将旧定义标为历史，并用有版本的回执或明确的计时版本拒绝这类混读。[harness.rs:278](../../crates/deve-proto-bench/src/spike2/harness.rs:278) · [receipt.rs:492](../../crates/deve-proto-bench/src/spike2/receipt.rs:492) · [receipt.rs:894](../../crates/deve-proto-bench/src/spike2/receipt.rs:894) · [1b-b6.md:135](../../docs/work/1b-b6.md:135) · [1b-b6.md:274](../../docs/work/1b-b6.md:274)

6. **NEEDS_VERIFICATION** — **`sealed` 后的读数仍早于 worker 退出。** 原反例中的 stdin 延迟初始化已移到 seal 读数前。父进程收到 `sealed` 时，worker 仍可能尚未进入首次阻塞 `read`。两份 `VmHWM` 都不覆盖这之后的读取和进程退出路径。若这些路径带来新的驻留页，且峰值恰处于门槛附近，才会影响 verdict。本轮没有观测到这种增长。**最小验证**是在最终 Linux 镜像中保留两份 `/proc` 读数，再用针对该 worker PID 的 `wait4` 记录退出 `ru_maxrss` 并核对三者。[worker.rs:859](../../crates/deve-proto-bench/src/spike2/worker.rs:859) · [harness.rs:1699](../../crates/deve-proto-bench/src/spike2/harness.rs:1699) · [Rust 1.97.0 标准 I/O 源码](https://github.com/rust-lang/rust/blob/1.97.0/library/std/src/io/stdio.rs) · [Linux `wait4`](https://man7.org/linux/man-pages/man2/wait4.2.html) · [Linux `ru_maxrss`](https://man7.org/linux/man-pages/man2/getrusage.2.html)

## 第三轮 1–7 复核

| 原项 | 状态 | HEAD 证据 |
|---|---|---|
| 1. 派生文件名超长 | **已修复** | `receipt.rs:360–423` 只用 run ID 派生文件名，以最长后缀探测创建和硬链接，并单独探测 `--out`。原来的长 basename 反例已关闭。[ext4 文件名上限](https://docs.kernel.org/filesystems/ext4/directory.html) |
| 2. 退出回执和容器外证据 | **部分修复** | `receipt.rs:430–470` 在启动前写入并同步预留文件，退出后覆盖、同步、rename、同步目录。`receipt.rs:854–927` 能用容器状态或预留文件生成失败件。文档和异常流程仍有发现 2 的缺口。 |
| 3. 缺 raw 被判正式门失败 | **已修复原反例** | `receipt.rs:798–838` 将缺失或不可解码的整份 raw 标为未读到。`harness.rs:1456–1459,465–471` 令两门均为 `not_evaluated`，保留越线诊断。raw 可读但导入证据不全另见发现 1。 |
| 4. 最后一次 worker 内存增长 | **部分修复** | `worker.rs:859–898` 提前初始化并使用 stdout、初始化并锁定 stdin，改用固定栈缓冲。原来的首次 `stdin()` 分配路径已关闭，退出读数仍待核验。 |
| 5. 构建前检查清洁度 | **已修复文档流程** | `harness.rs:84–101` 在 Docker 构建步骤中先检查 Git 清洁度，再执行 `--locked --release` 并立即签回执。`receipt.rs:242–273` 复查 HEAD 和清洁度，并记录二进制摘要。预期 SHA 由外层 `git checkout <commit>` 选定，独立签发命令仍只能证明签发时的 checkout。 |
| 6. D40 宿主条件 | **部分修复** | `harness.rs:117–152,1465–1474` 记录 `pmset`、context 和版本，Low Power Mode 开启或未知时取消正式资格。当前 context 仍未固定，电源证据只采启动前一次。 |
| 7. 导入区间和断连 | **部分修复** | `harness.rs:1900–1904,2167–2191` 使用 `completed_ns` 划分导入期间按键和跨窗排空，单独保留收信时刻。`load.rs:821–854` 关闭了已进入完成等待后的无限重试，发送阶段仍有发现 3 的挂起路径。 |

## D41 集成判定

- **操作覆盖和顺序正确。** Insert、Delete、Undo、Revert 走同一热文档 `apply_reporting` 路径，agent block 是 Insert。每次成功 apply 把该次变更按原序追加到文档自己的向量。普通准入和唤醒准入都会登记 `touched`，重复 op 在进入 kernel 前返回。对同一文档的 `A₁ → B₁ → A₂` 批次，A 的 rope 依次应用 `A₁`、`A₂`，B 的 rope 应用 `B₁`。跨文档更新顺序不会改变任一 rope 的位置坐标。`touched` 去重，`take_reported` 取走向量，提交失败则退出该路径。按给定 kernel 契约，未发现漏用、重复应用或错序路径。[store.rs:412](../../crates/deve-proto-bench/src/spike2/store.rs:412) · [validate.rs:598](../../crates/deve-proto-bench/src/spike2/validate.rs:598) · [validate.rs:1072](../../crates/deve-proto-bench/src/spike2/validate.rs:1072)
- **实际计时符合 D41。** `Durability::Immediate` 的 `commit()` 成功返回后，同一 writer 同步更新 rope，紧接着取该文档的结束戳。`record` 从按键计划时间计算延迟。同文档同批次的按键共享该结束戳，前面的按键也承担同批后续变更的应用时间。计时覆盖了事务提交和该文档的 rope 更新。[writer.rs:306](../../crates/deve-proto-bench/src/spike2/writer.rs:306) · [writer.rs:467](../../crates/deve-proto-bench/src/spike2/writer.rs:467) · [redb 5.0.0 `Durability::Immediate`](https://docs.rs/redb/5.0.0/redb/enum.Durability.html#variant.Immediate)
- **加载和排空后均检查 viewer。** 两处按字符顺序与 `visible()` 比较，Ropey 的编辑坐标也是字符索引。报告要求两组检查都覆盖全部热文档且全部相等，否则 `correctness.passed=false`，两门均无法给出 `pass`。当前报告的结束条件准确，载体之间的定义和版本问题见发现 5。[worker.rs:398](../../crates/deve-proto-bench/src/spike2/worker.rs:398) · [worker.rs:707](../../crates/deve-proto-bench/src/spike2/worker.rs:707) · [harness.rs:2226](../../crates/deve-proto-bench/src/spike2/harness.rs:2226) · [Ropey 1.6.1 编辑 API](https://docs.rs/ropey/1.6.1/ropey/struct.Rope.html#editing-operations)

**D40 启动判定仍为 BLOCK。** 关闭两个阻断项后，应在最终 arm64 镜像和一次性卷上演练正常报告、缺回执、缺 raw、导入中断和宿主取证，再使用正式 setup。

**覆盖范围。** 本轮只读核对了指定 diff、相关调用路径、随附文档、测试源码和外部一手资料，`git diff --check` 通过。当前 Mac 的 `pmset -g` 显示 `lowpowermode 0`，Docker 客户端显示 `desktop-linux`，daemon socket 拒绝访问。未修改文件，未运行 Cargo 构建、测试或基准，也未复审 `apply_reporting` 内核。最终基础镜像及其 arm64 manifest、真实 ext4 卷、退出时 RSS、OOM 与磁盘故障恢复、以及正式负载的 16 ms 和 600 MB 结果均未验收。

## Fifth check, before the official run (2026-11-30)

- **Scope:** `b6/spike2` `f0e7f1ef1..70ac52651`, with gpt-6.2-astra at effort `high`. Codex ran about 7 min and exited 0.
- **Exit bar:** a finding blocks only if it gives a wrong official verdict, or loses evidence, under the documented procedure.
- **Verdict: BLOCK, with 3 blockers.**
  1. An early-stopped generator is not among the eligibility reasons, so a breach could become an official memory fail.
  2. The inspect validation accepts a container that is still running, so the evidence of its exit could be lost.
  3. Two `pmset -g` snapshots can't cover a power-source switch in the window.
- **Should-fix:** validate the host evidence before the setup is consumed.
- **Needs verification:** a reading of the peak at exit.
- **State of this Mac,** checked by Claude: `pmset -g custom` shows `lowpowermode 0` for both battery and AC, and AC is attached.

### Verbatim

**BLOCKER — `b6/spike2@70ac52651` 暂不适合消耗唯一一次正式运行。** 我找到三条符合退出标准的路径：报告能把已知不完整的负载判成正式内存 `fail`，退出取证流程能在保存终态前删除容器，两次电源快照也能漏掉测量窗口内的低电量模式。三项均不需要篡改文件。

已核实工作树干净，六文件补丁与指定 Git diff 逐字节一致，r3 副本也与 `be14e7c1e:docs/work/1b-b6.md` 逐字节一致。以下以该 r3 和 `harness.rs` 的操作步骤为准。

### 发现

1. **BLOCKER | 已知负载不完整，仍能得到正式内存 `fail`。** `harness.rs:237` 明确把“没有生成器提前停止”列为正式资格。实际存在这样的路径：一个 agent 落后到取不到计划中的历史版本，在 `load.rs:651–658` 写入 `incomplete` 后单独返回；其余生成器和五次导入仍可完成，raw、seal 和回执均可正常写出。报告在 `harness.rs:2274–2276` 已经知道负载不完整，却没有把这条原因放进 `eligibility.reasons`。若 worker 同时测得 `VmHWM=610000000`，`:506–509` 仍会产生 `eligible=true`、按键 `not_evaluated`、内存正式 `fail`。这在 r3 下会影响是否允许重跑。**最小修复**是把已知的 `load_incomplete` 纳入两门共用的资格原因，保留实际峰值和诊断越线。增加“五次导入按时、一个 agent 提前停止、内存越线”的组合测试。现有判定表只单测了负载不完整和内存越线。[资格契约](../../crates/deve-proto-bench/src/spike2/harness.rs:237) · [生成器提前返回](../../crates/deve-proto-bench/src/spike2/load.rs:651) · [组装资格与门输入](../../crates/deve-proto-bench/src/spike2/harness.rs:2386) · [内存判定](../../crates/deve-proto-bench/src/spike2/harness.rs:506)

2. **BLOCKER | `docker inspect` 的校验接受运行中快照，随后可能丢失真正的退出证据。** 我把 `Status="running", ExitCode=0, OOMKilled=false` 的快照喂给 `harness.rs:154` 原样的 `jq` 谓词，结果是 `true`。Rust 解析器也只要求退出码和 OOM 标志类型正确；虽读取 `Status`，核对回执时却不用它。具体时序是前台 `docker run` 的连接中断，操作者按下一行用已保存的 CID 取证，`inspect` 此时拍到 `running`。`docker logs` 读取当时已有的日志。若容器随后才退出、恰在 `rm` 前停止，删除就会成功。此时宿主只有提前拍的快照；若 launcher 最终遭 OOM 且只留下预留回执，真正的 Docker 终态便无法重取。**最小修复**是在同一 CID 上先执行 `docker wait`，再要求 inspect 的完整 `.Id` 等于 cidfile、`.State.Status == "exited"`，之后才保存日志和删除；报告也应拒绝非终态。正常非零退出仍须走完整取证链。[操作链](../../crates/deve-proto-bench/src/spike2/harness.rs:148) · [解析与核对](../../crates/deve-proto-bench/src/spike2/receipt.rs:609) · [Docker Engine 状态字段](https://raw.githubusercontent.com/moby/moby/master/api/docs/v1.56.yaml) · [Docker wait](https://docs.docker.com/reference/cli/docker/container/wait/) · [Docker logs 的快照语义](https://docs.docker.com/reference/cli/docker/container/logs/)

3. **BLOCKER | 两端电源读数都是 `0`，窗口中仍可能启用过低电量模式。** r3:224 要求正式机在运行中关闭 Low Power Mode。流程仅在启动前及 `inspect/logs/rm` 后执行 `pmset -g`，报告用读数是否同时出现过 `true` 和 `false` 推断模式变化。若 Mac 配置为接电关闭、用电池开启，运行中供电中断、结束前恢复，两份文件都会正确记录 `lowpowermode 0`，报告也会给出 `low_power_changed=false`。若受影响的按键使 p95 超过 16 ms，报告会给正式 `fail`。Apple 明确说明 `pmset -g` 显示当前生效配置，且电池与适配器可以分别设置模式。**最小修复**是在消耗 setup 前验证当前模式，并覆盖窗口内的电源切换。对这个反例，预检 `pmset -g custom`，确认可能使用的两种供电配置均关闭低电量模式，且运行期间保持配置不变即可；若允许配置变化，则需保存覆盖窗口的变化记录。[采样流程](../../crates/deve-proto-bench/src/spike2/harness.rs:125) · [变化判定](../../crates/deve-proto-bench/src/spike2/receipt.rs:714) · [Apple 的 pmset 手册](https://github.com/apple-oss-distributions/PowerManagement/blob/main/pmset/pmset.1) · [Apple 对不同供电模式的说明](https://support.apple.com/en-euro/101613)

4. **SHOULD_FIX | 启动前的宿主取证命令只保存输出，不验证内容。** 本次受限会话里，`pmset -g` 实际返回 **0**，却只打印 `System-wide power settings` 和 `SleepDisabled`，没有 `lowpowermode`。这不能证明正式宿主终端也会如此，但证明仅检查命令成功仍可能消耗 fresh setup，直到报告阶段才得到 `unknown`。同样，本机 `docker context inspect desktop-linux` 返回了含 `Name`、`Endpoints.docker.Host` 的 JSON 数组，而 daemon socket 权限拒绝后，`docker version` 仍已打印 Client 段。报告不校验这两份 Docker 文件。旧诊断里的正常版本输出确有独立的 `Server: Docker Desktop …` 段。**最小修复**是在启动前验证一条可识别的 `lowpowermode 0`、预期的本地 context endpoint，以及成功取得的 Desktop 服务端信息；电源解析只接受明确的 `0`、`1`，其余值归入未知。同步修正 r3:235 的 `context show`，使它与实际使用的 `context inspect desktop-linux` 一致。[宿主命令](../../crates/deve-proto-bench/src/spike2/harness.rs:130) · [当前解析器](../../crates/deve-proto-bench/src/spike2/receipt.rs:718) · [Docker context 输出格式](https://docs.docker.com/engine/manage-resources/contexts/) · [Docker Desktop 上的 version 输出示例](https://docs.docker.com/reference/cli/docker/version/)

5. **NEEDS_VERIFICATION | 最后一次 `VmHWM` 仍早于 worker 退出。** launcher 在 `harness.rs:1831–1839` 先读 `/proc`，再关闭 stdin 并 `wait`。worker 随后从阻塞读取返回并退出。源码缩小了这段路径，但“没有新的堆分配”不足以证明退出代码不会使新页驻留。本轮没有观察到退出峰值增长，也没有证据将其升级为实际误判。**最小验证**是在最终 Linux 镜像的一次诊断中，对同一 worker PID 取得退出 `ru_maxrss`，将 KiB 转成字节，与 seal 和两次父进程读数比较。[worker 退出路径](../../crates/deve-proto-bench/src/spike2/worker.rs:914) · [launcher 读数与等待顺序](../../crates/deve-proto-bench/src/spike2/harness.rs:1831) · [Linux wait4](https://man7.org/linux/man-pages/man2/wait4.2.html) · [Linux ru_maxrss 的单位](https://man7.org/linux/man-pages/man2/getrusage.2.html)

### 上一轮六项状态

| 项 | 状态 | 当前代码与文档证据 |
|---|---|---|
| 1. S2 晚完成、S3 缺记录 | **fixed** | 现在逐一用计划中的后继到达时间比较 writer 完成戳。原反例会同时得到“S3 被阻塞”和“再下一项资格未知”，越线留作诊断；已有原反例测试。上面的发现 1 来自独立的生成器资格路径。[实现](../../crates/deve-proto-bench/src/spike2/harness.rs:1597) · [反例测试](../../crates/deve-proto-bench/src/spike2/harness.rs:2957) |
| 2. 容器外退出证据及卷满退路 | **partly fixed** | r3:237 和源码流程均已保留受测容器并使用 cidfile。普通 inspect 失败会阻止 `rm`；辅助证据解析失败可写入失败件；卷满有宿主 `--out`。剩余缺口是发现 2 的非终态快照。[流程与异卷输出](../../crates/deve-proto-bench/src/spike2/harness.rs:153) · [辅助证据错误处理](../../crates/deve-proto-bench/src/spike2/receipt.rs:866) |
| 3. writer panic 导致 streamer 挂住 | **fixed** | 就原死锁而言，guard 在展开时设置共享失败并唤醒队列，满队列的 verifier 能退出并释放接收端；对应测试通过。有一处注释说得过强：队列尚有空间时 `push` 仍可能成功，直至生产者结束或队列填满。可把失败检查移到容量判断之前，使行为与注释一致。[guard](../../crates/deve-proto-bench/src/spike2/writer.rs:273) · [队列判断顺序](../../crates/deve-proto-bench/src/spike2/shared.rs:321) · [满队列测试](../../crates/deve-proto-bench/src/spike2/writer.rs:600) |
| 4. D40 环境、容器身份和电源模式 | **partly fixed** | 操作命令固定了 `desktop-linux`，报告要求容器状态，并以完整 ID 的前缀匹配 launcher hostname。旧诊断中的 12 字符 hostname 与实际完整 ID 相符。终态验证、启动前校验和窗口电源覆盖仍有上述缺口。[身份比较](../../crates/deve-proto-bench/src/spike2/receipt.rs:640) · [正式资格入口](../../crates/deve-proto-bench/src/spike2/harness.rs:1522) |
| 5. D41 与旧证据混读 | **fixed** | r3:147–152 给出两个结束条件，r3:289 将旧风险标为历史。writer 在提交返回、该文档的 rope 更新完成后取戳。回执和 artifact 升至 v2，当前 reader 检查 schema 和 timing；也核实了 `50565277d` 的旧 reader 会拒绝 v2。另有一处非门控文案可修：r3:95 的线程概述仍沿用整文档 `visible()`。[writer 取戳](../../crates/deve-proto-bench/src/spike2/writer.rs:378) · [回执版本检查](../../crates/deve-proto-bench/src/spike2/receipt.rs:834) · [r3 Gates](../work/1b-b6.md) |
| 6. `sealed` 至退出的峰值 | **partly fixed** | 新增关闭 stdin 前的第二次父进程读数，并将可用读数取最大值；仍缺同一 PID 的退出峰值对照。[最后一次采样](../../crates/deve-proto-bench/src/spike2/harness.rs:1828) · [报告取最大值](../../crates/deve-proto-bench/src/spike2/harness.rs:2405) |

**验证边界。** 全程只读。运行了工作树中已有测试二进制的四项定向测试，覆盖导入阻塞、正式预检、判定表和 writer panic，全部通过；未从当前 SHA 重建。旧诊断 JSON 的实际值是 **6,709,900 ns** 和 **420,192,256 字节**，两门均为 `not_evaluated`，符合其 diagnostic 角色。本次没有执行正式运行、重建最终镜像、运行完整 Cargo gates，或在真实容器中注入 OOM、断连、电源切换。**当前决定是暂缓正式运行，先关闭前三项会改变判定或销毁终态证据的路径。**

## Fix checks after the fifth check (2026-11-30)

- **`70ac52651..d828dbcd8`:**
  - fixed: items 1 and 2;
  - partly fixed: item 3 (readings at the ends don't cover the window) and item 4 (the plan's procedure text). The plan text was synced in `7facb1d1e`.
- **`d828dbcd8..3a172bbaf`:**
  - partly fixed: the window sampler. A toggle between samples can't be seen. The sampler's first and last samples aren't confirmed synchronously. The bounds cross the VM and host clocks.
  - Answered by a synchronous first and last sample, host-side run bounds, a 15 s gap limit, and an operating condition the operator confirms: on AC, with no power-mode automation.
- **Checked by Claude on this Mac:**
  - plain `pmset -g` prints `lowpowermode 0`, and the sampler's `awk` reads it;
  - the Docker VM's `date +%s` equals the host's.

### Verbatim: fix check of `d828dbcd8`

**仍有 1 个 BLOCKER，来自原第 3 项。** 两种供电配置的首尾检查已经修好，但宿主在测量窗口内自动开启、随后恢复低电量模式时，报告仍可能给出正式 `fail`。原第 1、2 项已修复，第 4 项只剩流程文档不一致。没有发现这四个文件引入其他达到退出标准的回归。

已核对 `b6/spike2` 的 HEAD 为 `d828dbcd8`，工作树干净。证据包中的补丁与指定 Git 差异逐字节一致，r3 副本也与 `be14e7c1e:docs/work/1b-b6.md` 一致。

| 原项 | 状态 | `d828dbcd8` 的证据 |
|---|---|---|
| 1. 已知负载不完整与内存门 | **已修复** | 报告收集每个生成器的 `incomplete`，将它列入两门共用的资格原因。即使 `VmHWM=610000000`，内存门也返回 `not_evaluated`，并将越线保留在 `diagnostic_breaches`。判定表覆盖了这一组合。[收集负载缺失](../../crates/deve-proto-bench/src/spike2/harness.rs:2328) · [资格原因](../../crates/deve-proto-bench/src/spike2/harness.rs:1589) · [内存判定](../../crates/deve-proto-bench/src/spike2/harness.rs:531) · [组合测试](../../crates/deve-proto-bench/src/spike2/harness.rs:2659) |
| 2. 容器终态与 cidfile | **已修复** | 流程对同一 CID 先 `wait`，再验证完整 `.Id`、`exited` 和字段类型，成功保存状态和日志后才 `rm`。我执行了文档原样的 `jq` 谓词：运行中快照、错误 CID 均被拒绝，同一 CID 的 `exited / 137 / OOMKilled=true` 被接受。Docker `wait` 将容器退出码写到 stdout，因此正常取到非零退出码仍会继续取证。报告端独立复核终态和 CID，缺少 cidfile 也会取消正式资格。[操作链](../../crates/deve-proto-bench/src/spike2/harness.rs:163) · [报告复核](../../crates/deve-proto-bench/src/spike2/receipt.rs:642) · [错误进入资格判定](../../crates/deve-proto-bench/src/spike2/harness.rs:1543) · [Docker CLI 的 wait 实现](https://github.com/docker/cli/blob/master/cli/command/container/wait.go) |
| 3. 两端及窗口内的低电量模式 | **部分修复** | 首尾两份 `pmset -g custom` 都必须在 `Battery Power` 和 `AC Power` 下明确给出 `lowpowermode 0`。这堵住了原先“电池配置为开，测量中短暂断电”的反例。但 `low_power_changed` 仅根据已收集的值中是否同时出现 `0` 和 `1` 计算，窗口内没有观测。[采集起点](../../crates/deve-proto-bench/src/spike2/harness.rs:138) · [采集终点](../../crates/deve-proto-bench/src/spike2/harness.rs:172) · [变化判定](../../crates/deve-proto-bench/src/spike2/receipt.rs:790) · [逐配置检查](../../crates/deve-proto-bench/src/spike2/receipt.rs:802) |
| 4. 宿主预检与 context 命令 | **部分修复** | 预检已验证电源内容、context 数组里的 `Name` 和 `Endpoints.docker.Host`，以及版本输出中以 `Server: Docker Desktop` 开头的行。报告重做这些检查。本机 `context inspect` 的真实输出符合解析路径；沙箱拒绝 daemon 连接时，`docker version` 只打印 Client 段，按代码会被拒绝。剩余差异是 r3 仍写 `docker context show`。[预检实现](../../crates/deve-proto-bench/src/spike2/receipt.rs:855) · [报告复查](../../crates/deve-proto-bench/src/spike2/harness.rs:1568) · [Docker context inspect](https://docs.docker.com/reference/cli/docker/context/inspect/) · [Docker Desktop 的 version 输出示例](https://docs.docker.com/reference/cli/docker/version/) |

**BLOCKER | 原第 3 项残留：两端均为零，窗口中仍可开启低电量模式。** 具体场景是 Mac 已配置日常电量自动化。开始时两个配置都是 `0`，运行中电量跌破阈值，自动化开启低电量模式，结束前接回电源，自动化恢复原配置。已有 macOS 工具明确实现了这一完整行为，操作者无需改动取证文件。Apple 的 `pmset` 手册说明 `-g custom` 读取各电源的配置，`-g batt` 读取电池状态；两次调用都没有提供期间的变化历史。因此这次运行和全程关闭会留下相同的四个模式值。若实测按键 p95 为 17 ms 且其余检查通过，报告会给正式 `fail`，而 r3 第 224 行要求这次运行失去正式资格。这个反例未在目标 Mac 上制造。最小修复是把“测量期间两种配置保持不变”落实为正式操作条件，开始前确认并暂停会改写模式的自动化；若允许它们运行，则需记录覆盖窗口的有效模式变化，记录中断或曾开启都应取消资格。[正式资格入口](../../crates/deve-proto-bench/src/spike2/harness.rs:1568) · [按键判定](../../crates/deve-proto-bench/src/spike2/harness.rs:473) · [Apple 的 pmset 手册](https://github.com/apple-oss-distributions/PowerManagement/blob/main/pmset/pmset.1) · [自动开启及接电恢复的实现说明](https://www.sakesalverda.nl/powermode/support) · [Apple 的有效模式变化通知](https://developer.apple.com/documentation/foundation/nsnotification/name-swift.struct/nsprocessinfopowerstatedidchange)

**SHOULD_FIX | 原第 4 项残留：r3 的命令摘要与权威流程不同。** r3 第 235 行写的是 `docker context show`，它只输出当前 context 名称；实际步骤用 `docker context inspect desktop-linux` 取得含 endpoint 的 JSON。只照摘要采集证据会在预检阶段被拒绝，尚未消耗正式运行。最小修复是同步 r3 第 235、240 行，把 context 命令和前后两次电源采集命令写成与模块文档一致。[r3 流程摘要](../work/1b-b6.md) · [权威流程](../../crates/deve-proto-bench/src/spike2/harness.rs:138) · [Docker context show](https://docs.docker.com/reference/cli/docker/context/show/)

**队列与验证范围。** `push` 在检查容量前先读失败标志，满队列被唤醒后会重新检查；正常路径仍在同一把锁下检查容量、`push_back` 并更新高水位。writer 的 panic guard 先标记失败，再唤醒等待者。我直接运行了现有本地测试二进制中的四项只读测试，writer panic 唤醒、门判定表、容器状态、分配置电源解析均通过。没有重新构建或运行会写文件的集成测试，也没有启动 D40 正式负载。当前沙箱中的 `pmset -g custom` 只返回 AC 段，预检会按设计拒绝这份证据。未修改文件。[队列实现](../../crates/deve-proto-bench/src/spike2/shared.rs:321) · [panic guard](../../crates/deve-proto-bench/src/spike2/writer.rs:273) · [唤醒测试](../../crates/deve-proto-bench/src/spike2/writer.rs:600)

**最终判定：`d828dbcd8` 暂不适合正式运行，须先补齐测量窗口内低电量模式保持关闭的条件。**

### Verbatim: fix check of `3a172bbaf`

**原 BLOCKER 部分修复，仍然阻塞正式运行。** `3a172bbaf` 能拒绝采样时读到的 `1`，但一次完整的“开启再关闭”仍可发生在两个合法样本之间。已核对干净的 `b6/spike2@3a172bbaf`，证据包中的补丁和 r3 规范分别与指定 Git diff 和 `be14e7c1e` 的原文一致。

### BLOCKER 1｜采样间隙仍可产生错误的正式判定

假设测量期间相邻两行是 `1000 0` 和 `1010 0`。电量自动化在 `1001` 开启低电量模式，在 `1009` 恢复。前后两次配置检查、全部样本和收据边界都可以通过。若其余条件满足、D41 按键 p95 为 17 ms，代码会给出正式 `fail`，而 r3 第 224 行要求这次运行失去正式资格。这个反例不需要漏采、时钟偏差或操作者改动文件。[采样命令 harness.rs:169](../../crates/deve-proto-bench/src/spike2/harness.rs:169) · [间隔检查 receipt.rs:767](../../crates/deve-proto-bench/src/spike2/receipt.rs:767) · [正式判定 harness.rs:491](../../crates/deve-proto-bench/src/spike2/harness.rs:491)

10 秒是每轮查询后的休眠时间。报告只拒绝时间倒退或间隔 **大于** 30 秒，因此恰好 30 秒也通过。单元测试明确接受 20 秒空档，集成测试则从收据时间直接合成全零文件。最小修复是把运行期间保持两种电源配置不变列为正式操作条件，启动前确认并暂停会改写模式的自动化。若要允许自动化继续运行，就需要能检出期间每次切换的证据，并在记录中断时取消资格。[单元测试 receipt.rs:1536](../../crates/deve-proto-bench/src/spike2/receipt.rs:1536) · [集成测试 spike2_run.rs:241](../../crates/deve-proto-bench/tests/spike2_run.rs:241)

### BLOCKER 2｜正式运行可以先消耗 setup，事后才发现没有取得窗口证据

预检读取 `pmset -g custom`，后台采样改读普通 `pmset -g`。我在当前 arm64 Mac 的只读审查环境中分别执行了两条命令。`custom` 的 AC 配置显示 `lowpowermode 0`，普通 `-g` 只显示 `SleepDisabled 0`，文档中的 `awk` 实际返回空串。Apple 的手册说明普通 `-g` 查询当前设置；其实现允许当前设置不可读时省略整段输出，在部分机型上还会使用 `powermode` 字段。目标 Mac 的普通登录终端是否出现同样结果，尚未实测。[预检 harness.rs:137](../../crates/deve-proto-bench/src/spike2/harness.rs:137) · [Apple `pmset` 手册](https://github.com/apple-oss-distributions/PowerManagement/blob/main/pmset/pmset.1#L143-L152) · [Apple 当前设置读取实现](https://github.com/apple-oss-distributions/PowerManagement/blob/main/pmset/pmset.m#L1414-L1426) · [Apple 字段选择实现](https://github.com/apple-oss-distributions/PowerManagement/blob/main/pmset/pmset.m#L1063-L1072)

**启动顺序和路径可以正常工作，但没有首尾样本就绪确认。** 主机先建 `$EV/host`，后台进程向其中追加文件，报告再把同一目录挂到 `/host:ro`。若实际读数有效且调度及时，可以生成合格文件。具体的失败场景是预检通过后，实时查询持续缺字段，`printf` 每轮仍写入“时间戳加空格”，前台照常启动 Docker。首样本也可能因调度而晚于启动。末端在容器退出、取证后再 `sleep 10; kill`，给了采样机会，但没有确认末行已经写入。报告会正确拒绝缺文件、空文件、缺值、首样本过晚或末样本过早，给出 `not_evaluated`。达到阻塞门槛的原因是这次正式运行所缺的证据事后无法补采。最小修复是启动前同步写入并校验首个有效零样本，退出后同步取末样本，确认写入并等待采样器退出。[启动 harness.rs:169](../../crates/deve-proto-bench/src/spike2/harness.rs:169) · [停止及挂载 harness.rs:184](../../crates/deve-proto-bench/src/spike2/harness.rs:184) · [缺值和边界处理 receipt.rs:723](../../crates/deve-proto-bench/src/spike2/receipt.rs:723)

### 收据边界与时钟

| 检查 | 结论 | 证据 |
|---|---|---|
| `launched_unix` 起界 | **通过。** launcher 在预检及派生 worker 之前取时，覆盖测量开始。 | [取时 harness.rs:1727](../../crates/deve-proto-bench/src/spike2/harness.rs:1727) · [启动 worker harness.rs:1851](../../crates/deve-proto-bench/src/spike2/harness.rs:1851) |
| `ended_unix` 止界 | **通过。** 最终收据在 `child.wait()` 返回后重新取时，覆盖 worker 的全部测量。 | [等待退出 harness.rs:1918](../../crates/deve-proto-bench/src/spike2/harness.rs:1918) · [最终取时 harness.rs:1933](../../crates/deve-proto-bench/src/spike2/harness.rs:1933) |
| 与主机 `date +%s` 比较 | **纪元和单位通过；同一时钟检查未通过。** 收据在 Linux VM 内取 `SystemTime` 的 Unix 整秒，采样在 macOS 取 Unix 整秒。Docker 明确说明 VM 有独立时钟，流程没有测量两者偏差。 | [host.rs:109](../../crates/deve-proto-bench/src/host.rs:109) · [边界比较 receipt.rs:752](../../crates/deve-proto-bench/src/spike2/receipt.rs:752) · [Docker 对 Mac 与 VM 时钟的说明](https://www.docker.com/blog/addressing-time-drift-in-docker-desktop-for-mac/) |

**SHOULD_FIX｜跨时钟比较可能误拒已有完整记录。** 例如主机在 `1000` 已采首样本，launcher 在主机时间 `1001` 启动，若 VM 慢 3 秒，收据会写 `998`，报告便把首样本判为过晚。这个场景保留了原始证据，结果是 `not_evaluated`。最小修复是用同一主机时钟记录绑定本次运行的 Docker 调用前、返回后边界，并据此检查主机样本覆盖。目标 D40 VM 的实际偏差未测量。[比较位置 receipt.rs:754](../../crates/deve-proto-bench/src/spike2/receipt.rs:754)

本次只读核对了指定修复、相关判定路径和主机查询。未运行 Cargo 测试或 D40 正式负载，未切换真实电源模式，也未复审其余基准逻辑。

**最终判定：不适合正式运行。**
