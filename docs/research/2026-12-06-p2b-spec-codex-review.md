# P2b spec: Codex reviews (2026-12-06)

- **Under review:** `docs/work/2-p2b.md` r1 at `3e30225a1`, with that commit's edit of `docs/work/2.md`.
- **Reviewer:** `codex-reviewer`, `gpt-6.2-astra`, reasoning effort max, read-only, with web search; exit 0, 1381 s.
- **Verdict: BLOCK,** 6 blockers and 7 should-fix.
- **Claude's check:** every finding was checked against the code and the governing docs before r2. All 13 hold. Finding 3 was half closed already by P2c's spec r1 (`735fd5176`, after the review's baseline), which defines the stored-row-predicate counter.
- **What r2 changed:** every finding is answered in r2's "Changes in r2" table.
- **Paths:** home-directory paths are redacted.

## Claude's check of each finding

| # | Class | Holds? | Evidence |
|---|---|---|---|
| 1 | Blocker | Yes | `tests/settlement/model.rs` `Delivery::compare` asserts the whole `counters` table as four rows; `tests/settlement/mod.rs` `LEDGER_TABLES` has no `reach_*` table. r1 allowed only the shadow switch. |
| 2 | Blocker | Yes | `store/disk.rs` `tables!` has no `reach_*` table. `lifecycle.rs` opens through `ReadRows::read`, which needs every table in `Tab::ALL`; `rebuild_derived(&mut self)` needs an open `Store`. S1 §4 names the case "when only primary data is left". r1's mutant "reading a derived row during the rebuild" is wrong: the rebuild reads the rows it has just written (`control_levels`, parents' index rows). |
| 3 | Blocker | In part | The load path runs `decode_kept` → `Versions::stored` → `check_static` on every row (S1 §9 counts it). P2c's spec r1 adds that counter and gates it at 0; r1's sentence "the full A3 gate, with kernel replay at zero" was still incomplete. |
| 4 | Blocker | Yes | `engine.rs` `settle` judges each woken op apart; a per-call bound is wrong both ways. |
| 5 | Blocker | Yes | `ledger.rs` `is_visible` checks only the target kind and the branch, not the state. |
| 6 | Blocker | Yes | P1's `index.rs` `push`: the base root, then each dependency in `parents`-then-`auth` order, skipping the base, as trie then own leaf. The store's `dependencies` yields the same order, the order P1 read from spike 2's frames (`input.rs`). |
| 7 | Should-fix | Yes | S1 §9: index accesses are "recorded, not gated". |
| 8 | Should-fix | Yes | P1's policy is `max_by_key(size, Reverse(index))`; r1's only case has equal sizes. |
| 9 | Should-fix | Yes | No r1 test forces the entry scan. |
| 10 | Should-fix | Yes | r1's edge cases (lines 75–77) conflict for a direct dependency whose row is missing. |
| 11 | Should-fix | Yes | `store/settlement.rs`: the trial's `Engine` is dropped, the savepoint restored, and the same write transaction then writes the receipt. r1's "dropped with the transaction" is wrong there. |
| 12 | Should-fix | Yes | The plan's criterion names the spike 2 stream and P1's adversarial inputs; D44 names the whole-stream average with the maximum. |
| 13 | Should-fix | Yes | redb 5.0.0's `Cargo.toml` has `cache_metrics = []`, and `deve-ledger` does not enable it. |

## Review (verbatim)

BLOCK — 6 BLOCKER / 7 SHOULD-FIX / 0 NICE / 0 NEEDS-VERIFICATION

1. **BLOCKER — 新增计数器后，原样保留的 P2e 测试必败。** r1 要求现有套件只能打开 shadow 开关。实际的 `Delivery::compare` 把整张 `counters` 表与恰好四行做 `assert_eq!`。只要一次接纳写入 S1 要求的 L/R 索引计数器，即使所有值都正确，验收也会失败。最小修复是允许修改这处测试支持代码，继续精确校验原四行，另行校验四个索引计数器，并把七张 `reach_*` 表加入 P2e 的回滚快照。[docs/work/2-p2b.md:134](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:134) · [docs/work/2-s1.md:688](~/gitclone/Deve-Notebook/docs/work/2-s1.md:688) · [settlement/model.rs:316](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/settlement/model.rs:316) · [settlement/mod.rs:25](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/settlement/mod.rs:25)

2. **BLOCKER — 只剩主表的文件无法进入规定的重建入口。** S1 的 schema 1 **规定了**七张表，但该提交的 `tables!` **没有创建**它们。把表加入 `Tab::ALL` 后，普通 `open` 会在 `ReadRows::read` 因缺表返回 `StoreCorrupt`，而 `rebuild_derived(&mut self)` 必须先取得 `Store`。即使是将来由 P4b 正常创建的库，丢失一张派生表也会遇到同一问题。往已打开库的派生表里填错行，测不到这个入口故障。最小修复是保留普通打开的严格检查，给显式恢复提供接受外部 `RepoId` pin、只依赖主表的建索引入口，并在关闭后实际移除派生表再恢复。旧 `generation` 可读时用来排除原值，`delivery` 按新世代清空。第 186 行的变异应限定为“信任旧派生内容”，因为重建本身必须读取本轮刚生成的父索引和 `control_levels`。P4b 的首个正式库排在 P2b 之后，仍可作为交付顺序。[docs/work/2-p2b.md:58](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:58) · [docs/work/2-p2b.md:105](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:105) · [docs/work/2.md:141](~/gitclone/Deve-Notebook/docs/work/2.md:141) · [docs/work/2-s1.md:267](~/gitclone/Deve-Notebook/docs/work/2-s1.md:267) · [store/disk.rs:30](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/disk.rs:30) · [store/lifecycle.rs:119](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/lifecycle.rs:119) · [store/rebuild.rs:35](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/rebuild.rs:35) · [redb 5.0.0 写事务的建表行为](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.open_table)

3. **BLOCKER — P2c 可以让“完整 A3”全绿，同时仍对每条历史记录重跑 stage 3。** 冷加载的实际路径是 `log → decode_kept → Versions::stored → decode_body → stage3 → check_static`，之后才到内核 `apply`。只把最后一步换成 trusted replay，r1 的普通 `apply` 计数就会变成零，但有 \(N\) 条历史的文档仍会运行 \(N\) 次静态有效性检查。S1 §9 明确点出了这两处重验。最小修复是 P2b 分别记录历史静态检查、历史普通 `apply` 和物化事件，在现有 `log` 或解码调用边界即可计数。P2c 对前两项断言零，并用非空冷日志断言确实物化了 \(N\) 条。计划还应把跨事务热副本的三档复验明确留给 P2d，避免 P2c 提前签完冷热两组证据。[docs/work/2-p2b.md:121](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:121) · [docs/work/2.md:138](~/gitclone/Deve-Notebook/docs/work/2.md:138) · [docs/work/2.md:423](~/gitclone/Deve-Notebook/docs/work/2.md:423) · [docs/work/2-s1.md:445](~/gitclone/Deve-Notebook/docs/work/2-s1.md:445) · [store/engine.rs:424](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/engine.rs:424) · [store/lifecycle.rs:322](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/lifecycle.rs:322) · [decode.rs:97](~/gitclone/Deve-Notebook/crates/deve-ledger/src/decode.rs:97)

4. **BLOCKER — “每次调用最多读取所命名的 grant 帧”会误判正确实现，也会漏过错误读取。** 投递一个不命名任何 grant 的根签名授权 `X`，可在同一次调用里唤醒 \(N\) 个命名 `X` 的写操作。当前 fixpoint 逐个调用 `judge`，它们合法读取 `X`，按外层调用计算的上限却是零。另外，`judge` 内还会调用 `load_text`，按字面统计其全部 `dag_log` 读取，普通冷追加也必然越界。反过来，一个命名了 `g`、最终得到 `GrantNotInPast` 的操作，若白读一帧普通父操作，只比总数仍是 `1 ≤ 1`。最小修复是按**每个被判断的 op**记录决策读取的实际帧 ID，核对它是否为此次授权检查要读取的 grant。外层调用汇总唤醒次数，副本加载的帧另计，并把这个边界同步写进计划及 S1 §3 的勘误。[docs/work/2-p2b.md:111](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:111) · [docs/work/2-p2b.md:117](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:117) · [docs/work/2.md:133](~/gitclone/Deve-Notebook/docs/work/2.md:133) · [docs/work/2-s1.md:669](~/gitclone/Deve-Notebook/docs/work/2-s1.md:669) · [store/engine.rs:257](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/engine.rs:257) · [authz.rs:108](~/gitclone/Deve-Notebook/crates/deve-ledger/src/authz.rs:108)

5. **BLOCKER — heads 的产品公式正确，指定的参考算法会把已拒绝操作算成 head。** `Ledger::is_visible` 只检查目标类型和分支，对已存储的 rejected、parked、held 操作也可返回 `Some(true)`。例如 `MAIN` 只有已接纳的 `t`，随后存下一条以 `t` 为父、因 `OutOfRange` 被拒绝的 `q`。按第 160 行遍历，`q` 会消去 `t`，得到 `{q}`，正确答案是 `{t}`。最小修复是先取同一文档或树上 `state == Admitted` 且可见的集合，再只从该集合提取 `parents` 并消去父节点。把这个两操作反例加入 `k1` 测试。P2b 实现单 DAG 的 heads、P6 在同一读事务中组合提交高水位，这个分工成立。[docs/work/2-p2b.md:160](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:160) · [docs/work/2-s1.md:298](~/gitclone/Deve-Notebook/docs/work/2-s1.md:298) · [docs/work/2-s1.md:435](~/gitclone/Deve-Notebook/docs/work/2-s1.md:435) · [ledger.rs:605](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:605)

6. **BLOCKER — 共享 own leaf 和只写可达节点，尚不足以复用 P1 的节点数。** 取四个无 `parents` 的操作 `a,b,s,h`，其中 `auth(s)={a,b}`，`auth(h)={a,b,s}`。在 L 中，`s` 已存下包含 `a,b` 的分支。我用 P1 的“相等保留左输入”规则独立复算，构造 `h` 时按 `a,b,s` 合并会新存 **1 叶、2 分支**，按 `s,a,b` 合并只新存 **1 叶、1 分支**。两种顺序都共享 own leaf，所有节点都可达，查询答案也完全相同。最小修复是为继承 P1 数字固定其折叠顺序：先取续链接点的根，再按编码顺序处理其他 `parents`、随后 `auth_deps`，每项先合并 trie、再合并 own leaf。在真实 redb 跨重开断言同一 `(chain,pos)` 复用同一叶 ID；仅在磁盘适配器每次复制该叶的错误实现，能通过现列的答案和可达性比较。所提 `leaf: option<u64>` 适合现有表集下高效找回该叶，首次持久化时须在同一事务回填旧 op 行。**在节点数相同的前提下**，D44 固定槽口径的上界计算成立：`1.5 × 123.126 + 2 × 8 = 200.689` 字节/op。约 201 是保守上界，redb 实存与旧行重写的 I/O 要另外测量。勘误应同时更新 S1 §4 和 §7。[docs/work/2-p2b.md:41](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:41) · [docs/work/2-p2b.md:48](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:48) · [docs/work/2-s1.md:390](~/gitclone/Deve-Notebook/docs/work/2-s1.md:390) · [docs/work/2-s1.md:411](~/gitclone/Deve-Notebook/docs/work/2-s1.md:411) · [p1/index.rs:195](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/index.rs:195) · [p1/input.rs:64](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/input.rs:64) · [P1 原始数值:11762](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p1-reachability.json:11762)

7. **SHOULD-FIX — 索引读上界改成了硬门禁，且分母可由被测实现自行放大。** S1 §9 要求记录索引访问数。`1 + d·(⌈log₂ k⌉+2)` 可以解释为一个目标 reach-op 行，加上每个依赖一个 reach-op 行和至多 `⌈log₂ k⌉+1` 个 trie 节点，前提是链号从零稠密分配。若产品重复探测同一父节点，又把两次循环都计进 `d`，测试会随错误一起放宽。最小修复是按 S1 把它列为独立的结构检查，在底层取行处计实际逻辑访问，从输入的 L/R 依赖集取得 `d`，从独立检查过的链分配取得 `k`。写明空索引、提前命中、主表状态读取和 redb 页读取各自的口径。PATRICIA 的深度界依赖键的数值范围。[docs/work/2-p2b.md:118](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:118) · [docs/work/2-s1.md:456](~/gitclone/Deve-Notebook/docs/work/2-s1.md:456) · [p1/index.rs:186](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/index.rs:186) · [Data.IntMap 的实现复杂度说明](https://hackage-content.haskell.org/package/containers-0.8/docs/Data-IntMap-Strict.html)

8. **SHOULD-FIX — 全量 membership 对照抓不到选链时忽略表大小。** 按序接纳同 DAG 的根 `a,x,y`，再接纳 `b`，父为 `{x,y}`，最后接纳父为 `{a,b}` 的 `c`。此时 `a` 的 trie 有 0 项，`b` 有 1 项，S1 要求 `c` 续 `b`。一律选最小 `seq` 会续 `a`，但链仍合法，所有祖先答案不变，第 149 行的等大小测试也通过。最小修复是加入这个不等大小用例，再让原平局用例明确满足 `id(b)<id(a)`，并在因果重建顺序颠倒时仍按主表 `seq` 破平局。另可直接断言无合资格 `parent` 时，L 中仅由 `auth_deps` 引入的链尾不能捐链。[docs/work/2-p2b.md:149](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:149) · [docs/work/2-s1.md:397](~/gitclone/Deve-Notebook/docs/work/2-s1.md:397) · [p1/index.rs:149](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/index.rs:149) · [p1/check.rs:133](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/p1/check.rs:133)

9. **SHOULD-FIX — `NotAntichain` 缺一次必须由产品选择 entry scan 的断言。** 产品始终走 literal，也能通过“两种算法答案相同”、小 frontier 选择 literal，以及基准分别运行三种检查。取两个无依赖、不同链的授权根作为 frontier，两个存储根都是空的。此时 scan 代价为 0 项，literal 为 2 次有序对查找。最小修复是通过真实 anchor 判断断言选中 scan、literal lookup 为零，再保留一个 `Σsize > |F|(|F|−1)` 的反向用例。这样可直接杀死“永远 literal”的变异。[docs/work/2-p2b.md:156](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:156) · [docs/work/2-s1.md:404](~/gitclone/Deve-Notebook/docs/work/2-s1.md:404) · [docs/work/2-s1.md:460](~/gitclone/Deve-Notebook/docs/work/2-s1.md:460)

10. **SHOULD-FIX — 捷径遇到损坏行时，调用方可观察到的结果没有钉死。** 对已接纳的直接父 `g`，删除其 reach-op 行后，先做 ID 相等捷径会答 `true`，先加载必需行会报 `StoreCorrupt`。若行存在但根悬空，“零 trie 读”的捷径也无法发现该根。只在重建前灌错行、重建后才查询，发现不了吞掉缺行错误的实现。最小修复是约定以主表判断**查询目标**的状态，未知或未接纳目标返回 `false`，`created_in_replay` 对应返回 `None`。明确已接纳目标的必需 reach-op 行何时验证，以及实际解引用的缺失节点必须返回 `StoreCorrupt`。分别测试删除目标行、删除必经节点和未知目标。R 的直接捷径仅限 `parents`，可沿用 `rvL` 验证只有 `auth_deps` 的目标。[docs/work/2-p2b.md:73](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:73) · [docs/work/2-s1.md:386](~/gitclone/Deve-Notebook/docs/work/2-s1.md:386) · [rules.rs:38](~/gitclone/Deve-Notebook/crates/deve-ledger/src/rules.rs:38) · [docs/work/1b-b5.md:532](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:532)

11. **SHOULD-FIX — 失败 trial 后的断言杀不掉指定的分配器变异。** 假设 trial 从 `next_node=n` 分配一次，restore 后磁盘恢复为 `n`，句柄里的错误缓存仍为 `n+1`。此刻磁盘逐字节相等；下一次提交从 `n+1` 分配，留下一个洞，查询仍与 shadow 一致。最小修复是让失败 trial 确实分配节点、开链并回填已有 op 的 `leaf`，随后在原句柄提交同一条操作，与未经历该 trial 的对照库比较实际分配和计数器增量。缓存应随 trial 的 `Engine` 在 restore **之前**丢弃，同一个 redb 写事务在 restore 后仍继续写回执。只观测工作量的 A3 计数则应保留已做的工作。[docs/work/2-p2b.md:51](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:51) · [docs/work/2-p2b.md:164](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:164) · [docs/work/2-p2b.md:185](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:185) · [docs/work/2-p2e.md:64](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:64) · [store/settlement.rs:123](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/settlement.rs:123) · [redb 5.0.0 savepoint 契约](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.restore_savepoint)

12. **SHOULD-FIX — D44 的适用输入被缩窄，四倍告警的分子也有两种读法。** 原计划的预定输入包括 spike 2 和 P1 明列的对抗输入。D44 规定 L+R 按整条已接纳流取平均，并要求保留单 op 最大值和分文档成本。P2b 可把新增 F 流作为观察项，P2d 仍负责生产 spike 2 重跑。另一个具体风险是直接拿 `TableStats::stored_bytes()` 做“四倍”比较，它只算键值字节，会漏掉索引开销和碎片。最小修复是列明绑定输入、分母和最大值，按新持久化叶数计算 D44 的“行”，用各索引表的 `stored + metadata + fragmented` 对比 D44 逻辑字节。一次 `stats()` 是当前占用快照，P2d 的“写了多少页”还需要写入观测。[docs/work/2-p2b.md:193](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:193) · [docs/work/2.md:239](~/gitclone/Deve-Notebook/docs/work/2.md:239) · [docs/work/2.md:422](~/gitclone/Deve-Notebook/docs/work/2.md:422) · [决策记录 D44:161](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:161) · [P1 计量单位:257](~/gitclone/Deve-Notebook/docs/research/2026-12-02-p1-reachability.md:257) · [redb 5.0.0 TableStats 定义](https://raw.githubusercontent.com/cberner/redb/v5.0.0/src/table.rs)

13. **SHOULD-FIX — 当前验收命令拿不到 S1 要求的锚点缓存与 I/O 证据。** 当前依赖和第 216 行命令都没有启用 `redb/cache_metrics`。redb 5.0.0 在该配置下直接把 hits、misses 等字段返回为零；大型锚点真实读过存储，也可产出一份全零报告。最小修复是给该测量单独启用 feature，分别取三种检查前后的计数差，并在 `StorageBackend::read` 边界统计实际后端读取次数和字节。标明缓存初态以及操作系统页缓存的影响。[docs/work/2-p2b.md:201](~/gitclone/Deve-Notebook/docs/work/2-p2b.md:201) · [docs/work/2-s1.md:465](~/gitclone/Deve-Notebook/docs/work/2-s1.md:465) · [deve-ledger/Cargo.toml:17](~/gitclone/Deve-Notebook/crates/deve-ledger/Cargo.toml:17) · [redb 5.0.0 未启用指标时的实现](https://raw.githubusercontent.com/cberner/redb/v5.0.0/src/tree_store/page_store/cached_file.rs)

**已核实的核心行为。** 普通投递和唤醒经 `admit → project_admission`，请求复用该投递引擎，提高限额经 `raise → settle`，重建直接调用 `project_admission`。一个写入函数可以覆盖这些路径，保持 D55 的探针边界。own-chain 查询优先取 op 自身位置的规则成立。撤销取较小位置也正确，例如同链 `r1 → r2` 都撤销 `g`，稍后判断一条仅依赖 `r1` 的操作时，仍须判定 `g` 已撤销。对 heads，我另枚举了五个已接纳顶点、三个分支标签的 30,816 个合法图与标记组合，92,448 次分支查询均与直接遍历一致。[store/engine.rs:228](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/engine.rs:228) · [store/engine.rs:267](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/engine.rs:267) · [store/rebuild.rs:140](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/rebuild.rs:140) · [决策记录 D55:44](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:44)

审阅基线固定为 `3e30225a1`。期间 `main` 前移到 `735fd5176`，以上结论仍针对指定提交。本次仅做只读源码核对、P1 JSON 复算和内存反例检查，未修改文件。Cargo 门禁、Rust 全量枚举、实盘崩溃恢复和生产负载测量均未执行。

# Narrow re-review of r2 (2026-12-06)

- **Under review:** `docs/work/2-p2b.md` r2 at `a91696ade`, with its `2.md` edits, limited to the fixes for the 13 findings.
- **Reviewer:** `codex-reviewer`, `gpt-6.2-astra`, reasoning effort max, read-only, with web search; exit 0, 3283 s. The bundle left out this record's check table.
- **Verdict: BLOCK,** 1 blocker, 5 should-fix and 1 nice-to-have. Of r1's findings, 9 resolved and 4 partial (4, 7, 8, 12); the partial ones are the new findings 4, 7, 1–2 and 5–6.
- **Claude's check:** all seven hold. Finding 1 was checked against P1's `policy` (candidates are the tails at that moment) and `rebuild.rs` (children are queued in `OpId` order, FIFO). Finding 2 likewise: with `d` present, `d` takes `b`'s tail before `c` is replayed.
- **What r3 changed:** r3's "Changes in r3" table.

## Re-review (verbatim)

BLOCK — 1 BLOCKER / 5 SHOULD-FIX / 1 NICE / 0 NEEDS-VERIFICATION。唯一阻断项：r2 要求不同因果重放顺序产生相同的续链选择；三个合法操作就能推翻这个要求。

| r1 # | 结论 | r2 位置与依据 |
|---|---|---|
| 1 | RESOLVED | `docs/work/2-p2b.md:194`：保留原有四项比较，索引另行核对；不再用索引比较替代原断言。 |
| 2 | RESOLVED | `docs/work/2-p2b.md:132`、`docs/work/2-p2b.md:152`：普通打开仍严格；恢复入口先核对绑定，再从 primary 重建，在同一事务中替换派生数据，并排除可读的旧 generation。 |
| 3 | RESOLVED | `docs/work/2-p2b.md:182`：明确由 P2c 定义并对存储行 `check_static` 和普通 kernel apply 置零门禁。无需 P2b 重定义计数器。 |
| 4 | PARTIAL | `docs/work/2-p2b.md:166`：已按每个被判定的 op 计数，并区分加载和 shadow；但 S1 仍保留按外层 append 理解的承诺。 |
| 5 | RESOLVED | `docs/work/2-p2b.md:237`、`docs/work/2-p2b.md:239`：夹具使用同一 DAG 中已接纳的可见父项；拒绝 `q` 不再被当作删除 `t` 的证据。 |
| 6 | RESOLVED | `docs/work/2-p2b.md:45`、`docs/work/2-p2b.md:50`、`docs/work/2-p2b.md:214`：固定了依赖折叠顺序、排除被续链的父项、最后插入自身叶子，并检查重开后的节点复用。精确输入流的覆盖另见 #12。 |
| 7 | PARTIAL | `docs/work/2-p2b.md:175`：非空索引有了与依赖数无关的结构读上界；公式仍未定义 `k=0`。 |
| 8 | PARTIAL | `docs/work/2-p2b.md:48`、`docs/work/2-p2b.md:217`：单次重放中的候选资格、链长和 primary `seq` 决胜已明确；跨顺序等价断言不成立，且重建夹具漏检一种错误实现。 |
| 9 | RESOLVED | `docs/work/2-p2b.md:228`：两个独立根的依赖 trie 为空，夹具能区分预期的 0 与错误的 2。 |
| 10 | RESOLVED | `docs/work/2-p2b.md:102`：四步顺序与 `Probes` 调用相容；未知或未接纳项返回 `false` / `None`，必需的目标行先于捷径读取，实际读取的损坏不被吞掉。 |
| 11 | RESOLVED | `docs/work/2-p2b.md:243`、`docs/work/2-p2b.md:245`：D 组在失败后复用同一 handle 完成成功提交，再与无失败的 control store 比较约定的行字节；不只检查失败事务当下不可见。 |
| 12 | PARTIAL | `docs/work/2-p2b.md:285`、`docs/work/2-p2b.md:289`：三种字节口径已拆开，但 4× 分母仍有歧义，小规模 oracle 也没有验证指定的 P1 输入流。 |
| 13 | RESOLVED | `docs/work/2-p2b.md:292`、`docs/work/2-p2b.md:359`：缓存、I/O 与 warm 测量已移交 `docs/work/2.md:142` 的 P2d；未把新进程等同于 OS 冷缓存。 |

**发现**

1. **BLOCKER — 跨重建的续链选择并不稳定。** `docs/work/2-p2b.md:48`、`docs/work/2-p2b.md:131` 明称可变的是标签而不是链选择。P1 却先检查父项是否为**此刻**的链尾，选完就更新链尾；`seq` 只对仍有资格的候选决胜（`crates/deve-proto-bench/src/p1/index.rs:150`、`crates/deve-proto-bench/src/p1/index.rs:207`）。令 `x,y` 的唯一父项都是 `p`，存储顺序 `p,x,y`，而 `OpId(y)<OpId(x)`。在线得到 `{p,x}|{y}`；实际 FIFO Kahn 重建可按 `p,y,x`，得到 `{p,y}|{x}`（`crates/deve-ledger/src/store/rebuild.rs:120`、`crates/deve-ledger/src/store/rebuild.rs:148`）。**全程没有平局，两种划分也不是改标签能互换的。** 最小修复：保留每次重放内部的 `seq` 决胜，跨重建只要求查询答案相同，与 `docs/work/2-s1.md:270`、`docs/work/2-s1.md:277` 对齐；把这三个 op 加入 E 组。

2. **SHOULD-FIX — B 组重建时没有真正触发目标平局。** `docs/work/2-p2b.md:217` 的 `a,b,c,d` 夹具中，`c` 依赖 `a,b`，`d` 只依赖 `b`。按 `crates/deve-ledger/src/store/rebuild.rs:120`、`crates/deve-ledger/src/store/rebuild.rs:148` 的队列，重建顺序为 `b,a,d,c`。轮到 `c` 时，`b` 已被 `d` 续走，只剩 `a` 可选；错误地用重放次序代替 primary `seq` 也能通过。最小修复：在加入 `d` **之前**重建 `a,b,c`，令重放次序为 `b,a,c`，断言两个父项此刻均为链尾且 `c` 仍选 `a`；`d` 留作独立检查。

3. **SHOULD-FIX — “完整 A3”摘要漏了 judgment walk steps。** `docs/work/2-p2b.md:11` 和 `docs/work/2.md:138` 没有完整反映 `docs/work/2-p2c.md:127` 至 `docs/work/2-p2c.md:133` 的门禁。尤其 **judgment walk steps 必须为零**，不是只记录的 **cover walk steps**。若回归只让前者多一步，普通 apply、存储行谓词和 kernel judgment 次数仍可能全为零；照摘要验收就会漏报。最小修复：两处直接引用 P2c 的完整门禁，P2b 只列自己负责的指标；索引读取仍按结构上界检查，不要求为零。此项**不是**要求收回已移交 P2c 的计数器。

4. **SHOULD-FIX — S1 勘误没有随计量单位一起更新。** `docs/work/2-p2b.md:166` 正确地把凭证帧预算挂在每次 `judge` 上，但 `docs/work/2-s1.md:669` 仍称其为一次 append 唯一读取的依赖帧；`docs/work/2-p2b.md:338` 所列勘误未涵盖它。一次 append 唤醒多个 parked op 时，`settle` 可多次判定；即使每次都守约，外层也可累计读取多帧（`crates/deve-ledger/src/store/engine.rs:140`、`crates/deve-ledger/src/store/engine.rs:242`、`crates/deve-ledger/src/store/engine.rs:257`）。最小修复：在 S1 补一条勘误，写明按被判定的 op 计，`load_text` 物化另计，shadow 不计入生产计数。

5. **SHOULD-FIX — 小规模 oracle 不能证明指定输入流上的复用一致。** `docs/work/2-p2b.md:202`、`docs/work/2-p2b.md:289` 的成对比较覆盖穷举和最多 64 个 op 的随机历史；`docs/work/2.md:239` 与 P1 记录 `docs/research/2026-12-02-p1-reachability.md:303`、`docs/research/2026-12-02-p1-reachability.md:312` 指向指定的 spike2 及对抗输入。例：实现只在零起编号的链号达到 64 后错误复制原可复用的分支，查询仍正确，小语料也绝不触发，但持久化字节会变。最小修复：让已有成对 oracle 也跑指定输入流，或收窄 P2b 的证明声明并明确由哪一项接手这些流的成对比较。**按路径包含模块本身不是缺陷。**

6. **SHOULD-FIX — 4× 报告阈值缺少唯一分母。** `docs/work/2-p2b.md:285` 区分 D44 逻辑字节、完整序列化字节和 redb 物理字节，但 `docs/work/2-p2b.md:288` 的 “their logical bytes” 仍可指前两者之一。以同一快照的 200、260、900 B/op 为例，用 200 应报告，用 260 则不报告。D44 口径见 `docs/research/2026-11-18-decision-log.md:161`、`docs/work/2-s1.md:519`；redb 的 stored、metadata、fragmented 也是分别定义的统计量。citeturn129786view4 最小修复：将比较式直接写成“同一输入流和快照的 redb 三项之和 `> 4 × D44 logical bytes`”，完整序列化字节只旁报。

7. **NICE — 给空索引的结构上界补一个分支。** `docs/work/2-p2b.md:175` 的公式含 `log₂(k)`；`docs/work/2-s1.md:456` 的 `k` 是链数，可以为零。空索引查询未知目标应返回 `false` 且读取零个节点（`docs/work/2-p2b.md:102`），但若验收代码先计算 `ilog2(0)`，就会在断言前失败。最小修复：写成 `k=0` 时上界为 0，`k≥1` 才用现有公式。

**核验边界：**审查基线固定为 `a91696ade`。两组重建顺序已用独立内存模型复算；P1 的 `trie.rs`、`index.rs` 作为同一父模块下的兄弟模块，已用 Rust 2024 测试模式单独做类型检查，`super::trie` 可解析，符合 Rust 的路径规则。citeturn129786view0turn129786view1 未运行产品级 Cargo 集成测试，未实测 redb 字节、缓存或 I/O，未修改文件。

# Minimal check of r3 (2026-12-06)

- **Under review:** the r3 diff (`a91696ade`..`9719eee8e`), limited to the fixes for the re-review's 7 findings.
- **Reviewer:** `codex-reviewer`, `gpt-6.2-astra`, reasoning effort high, read-only; exit 0, 160 s.
- **Verdict: PASS,** no blocker; 2 should-fix and 2 nice-to-have, all fixed in place ("Changes after the r3 check"). Under the stop rule, no further round.

## Check (verbatim)

**PASS / no blocker — 0 BLOCKER / 2 SHOULD-FIX / 2 NICE / 0 NEEDS-VERIFICATION。** 基线为 `9719eee8e`。七项旧发现中，五项已解决，两项部分解决。另有两处新夹具的前提值得写明。

| r2 发现 | 结论 | r3 位置、核验与最小修复 |
|---|---|---|
| 1. 跨重建的续链选择 | **RESOLVED** | `docs/work/2-p2b.md:48`、`:131`、`:155`。在 `x、y` 随 `p` 同时就绪的三点图上，在线划分为 `{p,x}｜{y}`，重建划分为 `{p,y}｜{x}`。两次都只有先处理的子项能续 `p`，全程没有平局。要求两次查询答案相同，符合 `docs/work/2-s1.md:270`、`:277`。 |
| 2. B 组重建平局 | **RESOLVED** | `docs/work/2-p2b.md:215`、`:216`。`a、b` 的依赖相同，按 `OpId` 先后就绪入队为 `b、a`。弹出 `b` 后 `c` 还缺 `a`，弹出 `a` 后才把 `c` 加到队尾，故三者的重放顺序确为 **`b、a、c`**。此时两个父项都是等大的链尾，primary `seq` 选 `a`；误用重放顺序会选 `b`，夹具能检出。依据为 `crates/deve-ledger/src/store/rebuild.rs:70`、`:85`、`:120`、`:148` 和 `crates/deve-proto-bench/src/p1/index.rs:150`、`:155`、`:207`。 |
| 3. 完整 A3 门禁 | **PARTIAL · SHOULD-FIX** | `docs/work/2-p2b.md:180` 与 `docs/work/2.md:138` 已正确引用完整门禁，但 `docs/work/2-p2b.md:11` 仍把走访计数写成 `cover walk steps`。该提交的 P2c 对**任何精确 past walk** 计步，并要求加载期间为零。一次非 cover 的 `in_past` 走访就应失败，只按摘要统计会漏报。最小修复是删去第 11 行的计数器枚举，直接引用 `docs/work/2-p2c.md:111`、`:143–147`。 |
| 4. 授权帧计量单位 | **RESOLVED** | `docs/work/2-p2b.md:166`、`:369` 与 `docs/work/2-s1.md:669` 一致。一次 append 唤醒两个使用不同 grant 的 op，可以合计读取两份授权帧；每次 `judge` 仍各自最多读取所指的一份。副本加载另计，shadow 读取不计入。与 `crates/deve-ledger/src/store/engine.rs:140`、`:257` 相符。 |
| 5. P1 指定输入上的节点复用 | **PARTIAL · SHOULD-FIX** | `docs/work/2-p2b.md:200`、`:288` 已把逐 op 对照扩到 10⁵ 个 op，并说明没有运行 P1 原输入；`:29` 却仍断言原输入上的测量对移植实现成立。若移植实现在第 500,001 个 op 才错误复制可复用节点，A/F 均可通过，而有 1,108,076 个 op 的 I0 足以触发。`:359` 只把 spike 2 重跑交给 P2d，未指定谁对原对抗流做成对比较。最小修复是收窄 `:29` 的结论，并写明原输入成对核验的归属或待验状态。依据为 `docs/work/2.md:239`、`docs/research/2026-12-02-p1-reachability.md:31`、`:312`。 |
| 6. 4× 阈值的分母 | **RESOLVED** | `docs/work/2-p2b.md:284–287`。同一流、同一快照上，以 `reach_*` 的 stored、metadata、fragmented 三项之和严格比较 `4 × D44 逻辑字节`。若 D44、完整行、redb 分别为 200、260、900 B/op，因 `900 > 800` 必须报告。与 `docs/work/2-s1.md:519–520` 和 redb 的统计字段一致。[redb 5.0.0 `TableStats` 官方文档](https://docs.rs/redb/latest/redb/struct.TableStats.html) |
| 7. 空索引读上界 | **RESOLVED** | `docs/work/2-p2b.md:175–178` 明定 `k=0` 时上界为 0。按 `:102`，未知或未接纳目标在主表状态检查后即返回，索引行读取数确为 0，无需求 `log₂(0)`。 |

**修复新引入的两处夹具措辞**

- **NICE** — `docs/work/2-p2b.md:155` 将 `OpId(y) < OpId(x)` 写成 `y` 先重放的充分条件。重建同时等待 `parents` 和 `auth_deps`；若 `y` 另有尚未重放的授权依赖，`x` 可以先出队，夹具便无法展示链划分变化。最小修复是注明 `x、y` 的 `auth_deps` 均为空或完全相同，使二者同时就绪。依据为 `crates/deve-ledger/src/store/probes.rs:16`、`crates/deve-ledger/src/store/rebuild.rs:84`、`:148`。
- **NICE** — `docs/work/2-p2b.md:216` 的 “the store holds `a`, `b` and `c` only” 若按全库理解，三个文档 op 无法全部接纳。缺少共同的 `auth_deps` 会使文档根停在 `Parked`；省掉这些依赖又无法在过去中找到建文档的 move。改成“保留共同的建库前置操作；被测文档仅含 `a、b、c`，重建后才投递 `d`”即可。依据为 `crates/deve-ledger/src/rules.rs:112–125`、`crates/deve-ledger/src/views.rs:61–72`。

本次只读核对了固定提交，并用内存模型复算两组 FIFO 顺序。未运行产品级集成测试或实测存储字节。
