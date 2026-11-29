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
