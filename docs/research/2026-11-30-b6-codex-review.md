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
