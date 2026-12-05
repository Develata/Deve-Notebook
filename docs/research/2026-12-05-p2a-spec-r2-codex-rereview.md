# P2a spec r2: Codex narrow re-review (2026-12-05)

- **Under review:** `cc6951221..40860ac33`, the r2 spec, S1 and S2 errata, and the plan changes.
- **Reviewer:** `gpt-6.2-astra`, max, read-only; exit 0, 1,311 s.
- **Verdict: BLOCK,** with 1 blocker: the detail size bound.
  - Of r1's 14 findings: 10 resolved, 4 partly.
  - **Second encoder:** records 3, 4 and X8 were reproduced byte for byte from the specs' text.
- **The owner's decision:** fix everything in r3 and use it without another round.
- **Paths:** redacted.

## Review (verbatim)

**BLOCK。r2 有 1 个阻断项。** 一个合法的双 splice 请求按 F2 必须编码出 **699 字节**的冲突 detail，S1 修订后的上界却只有 **585 字节**。原审查 14 项中，10 项 `RESOLVED`，4 项 `PARTLY`。独立编码的记录 3、4、X8 均与 `vectors.json` 逐字节一致，三组指纹也全部一致。

### 阻断项

**BLOCKER** — **S1 §3 的 F2 与 S-a 对同一缺失字符的计数相矛盾** — 取 `B=LabR`，并发删除原字符 `a` 后 `C=LbR`。请求先删除 `[1,2)`，再在 `[2,2)` 插入 `X`。S2 允许这两个位置相接的 splice。第一个产生 `RunBroken`，第二个产生 `GapBroken`。按 F2，两条 hunk 的 `missing` 都必须包含原来的 `a`，最近的存活邻居都是 `L,b`。两条的 `splice_index` 不同，D4 去重后仍须保留。 — 我用四个单元素 Frontier 编码，实长为 `192 + 17 + 2×12 + 2×119 + 2×114 = 699`。按 S-a「每个目标只列一次」计算则为 `585`。按上界拒绝会拒绝合法回执，跨 hunk 删掉第二个 `a` 会改变分页字节和指纹。 — **最小修复**是保留 F2 的逐 hunk 内容，按缺失字符在各 hunk 中的**出现次数**计费，并重新给出由 splice、gap 和文档规模推出的总界。把这条 699 字节的反例加入冻结向量。该反例推翻了现有上界，尚未显示 `u64` 会溢出。[S1 大小上界](~/gitclone/Deve-Notebook/docs/work/2-s1.md:237) · [F2、D4、S-a](~/gitclone/Deve-Notebook/docs/work/2-s1.md:650) · [S2 多 splice 次序](~/gitclone/Deve-Notebook/docs/work/2-s2.md:653)

### r1 的 14 项复核

状态针对原 finding 所指的问题。后续工项的验收是否已经执行，另行注明。

| r1 | 状态 | r2 的落点与判断 |
|---|---|---|
| 1 | RESOLVED | P2a 现在负责同事务写提交号、`delivery` 和提交前 heads。A→B、B→A、同批、raise 均有具名用例。随机批次的跨 DAG 顺序仍有下述缺口。[提交用例](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:145) |
| 2 | RESOLVED | 明确允许 P2a 读取普通历史帧追踪依赖边，单 Grant 帧保证从 P2b 起生效。[S1 勘误](~/gitclone/Deve-Notebook/docs/work/2-s1.md:642) |
| 3 | RESOLVED | 参考端提供每个 DAG 的独立接纳顺序，store 逐项比较 `(seq, OpId)`、首留帧、`OpRecord.seq` 和 pending 行移除。[差分断言](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:106) |
| 4 | RESOLVED | P2e 在 P4b、P2d 之前提供签名条目的 settlement 事务、savepoint、回执与状态查询。P2d 可经真实请求事务测存储路径。[批次 2 顺序](~/gitclone/Deve-Notebook/docs/work/2.md:124) |
| 5 | RESOLVED | probe 区分查无记录与存储错误。首留签名、pending 完整帧、waiters、held ops、重开的树与 hold 均有归属。[probe](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:22) · [后端职责](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:70) |
| 6 | RESOLVED | 加入 `revoked_in_ledger_past`，公开枚举另行保留。D55 和计划都把 past lookup、fixpoint 调度、holds 与事务效果留在各后端。[P2a 谓词](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:27) · [计划原则](~/gitclone/Deve-Notebook/docs/work/2.md:60) |
| 7 | RESOLVED | 投递时比较类型化 `Response`，重开后重新查询，重投时比较两个新响应。原审查列出的字段与枚举去重均已覆盖。[比较步骤](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:97) |
| 8 | PARTLY | 已区分逐项比较、成员和数量比较、参考端专属用例。模拟 decoder 与“限额提高后仍放不下”两个旧用例的映射仍不成立。[套件与映射](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:124) |
| 9 | RESOLVED | 派生表从参考查询推导期望值，清空重建后再次比较。`[P,X,P]` 断言三个响应、一个提交及 `X,P` 的次序。[批处理与重建](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:148) |
| 10 | RESOLVED | 记录写入归调用方 settlement 事务，独立写入口限 `testkit`。P2e 明列真实测试库重开、跨页字节和清除旧 claim 页。两种分页同时跨界的 X5 是命令夹具，可验证存储层，命令 settlement 的端到端验收仍属 P5。[写入口](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:82) · [P2e 验收](~/gitclone/Deve-Notebook/docs/work/2.md:130) |
| 11 | PARTLY | `k1` 已归 P5，非空 aliases、receipts、`received` 已归 P2b。S1 要求的固定 Frontier 历史分页等价，仍缺少读侧就绪后的重建验收。[P2b 分工](~/gitclone/Deve-Notebook/docs/work/2.md:133) · [P5 的 `k1`](~/gitclone/Deve-Notebook/docs/work/2.md:503) |
| 12 | PARTLY | `create` 与 `open` 输入、并发创建、限额和无时钟用例已补齐。空目录上 `StoreMissing` 后“什么都没有创建”的断言与持久发布锁冲突。[打开验收](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:168) |
| 13 | PARTLY | 已加入 `--include-ignored`、独立 `--lib` 检查和能返回失败的依赖检查。若 `store` 自身启用 `testkit`，或 redb 出现在构建依赖中，这些命令仍可全绿。[门禁命令](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:194) |
| 14 | RESOLVED | 已核实证据提交 `40d966ade` 是受审 HEAD 的祖先，指定向量、勘误及探针目录从该提交到 HEAD 无差异。完整 Rust 编码器复现和 P6 平台验证仍待执行。[交接证据](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:229) |

### 第二编码器

我用独立的内存编码器，从夹具的键、ID、digest、Frontier 和 `received` 出发，按 S1、S2 和勘误组装记录。期望 hex 只用于最后比较。三组都只有 section 2 的第 0 页。`requests` 键均为 48 字节，分页键均为 57 字节。

| 记录 | `requests` 值 | detail | 分页值 | SHA-256 输入 | 独立算出的指纹 |
|---|---:|---:|---:|---:|---|
| 3 | 113 B | 436 B | 437 B | 530 B | `e60340fa04097347ca443429252c9df06408f64d24b140ff1f24342f76a75978` |
| 4 | 113 B | 131 B | 132 B | 225 B | `d64b47a728b2f33853c8f7047dfae3ee18d443bbe4e25318003f2be1ed668913` |
| X8 | 118 B | 388 B | 389 B | 487 B | `bf774890287ea9fb343b8a8884fdcfafa01ee2e32f5bbda6d22932899794b154` |

**逐字节差异为 0，三条记录中需要猜测的存储字段为 0。** 比较包括完整 `requests` 键值、分页键值、原始 detail、所有声明长度及完整指纹。记录 3 的 `X,Y` 是同一侵入区间中的两个 run。记录 4 按原始 Grant ID 排序，零租期编码为 `None`。X8 的 splice 自身范围是 `[0,1)`，失败范围是 `[0,2)`，`surviving_C` 只有 `a₁`，候选起点是 `[0,1]`。三条拒绝记录的磁盘 header 均省略 `op_count`，线上回执的零值不进入哈希。[记录 3](~/gitclone/Deve-Notebook/docs/research/2026-12-05-s1-record-vectors/vectors.json:233) · [记录 4](~/gitclone/Deve-Notebook/docs/research/2026-12-05-s1-record-vectors/vectors.json:334) · [X8](~/gitclone/Deve-Notebook/docs/research/2026-12-05-s1-record-vectors/vectors.json:938) · [指纹定义](~/gitclone/Deve-Notebook/docs/work/2-s1.md:643)

### 其余增量发现

1. **SHOULD_FIX** — **`delivery` 的差分比较会放过跨 DAG 错序和重复项** — 同批首次接纳 `A1,B1,A2`，错误后端写成 `A1,A2,B1`，每 DAG 的 `seq` 和整批集合都正确。额外写一次 `B1` 也不改变集合。反过来，合法的超预算行只有指纹和提交号，无法满足无条件的集合断言。 — 订阅可以在回归测试全绿时收到不同的顺序。 — 在参考端的接纳状态转换处记录每批全局序列，完整行比较有序列表，超预算行比较指纹和淘汰边界。为手算的前缀指纹固定初值及批边界编码，S2 目前只列出了它要覆盖的内容。[P2a 比较规则](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:114) · [S2 提交顺序与缩略行](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1003) · [参考端接纳位置](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:509)

2. **SHOULD_FIX** — **按年龄淘汰缺少重开后可用的提交时间** — 同一旧 op 可以在 `t₁` 或 `t₂` 的限额提升中才被接纳。两条历史的 op `received` 相同，S1 列出的 `delivery` 字段也可以完全相同。 — 重开后按接纳提交的年龄淘汰，无法区分这两条历史。 — 明确年龄基准，在派生数据中保存可选的提交时间或到期时间，并用同一旧 op、两个 raise 时刻验证重开。[新增淘汰验收](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:149) · [`delivery` 字段](~/gitclone/Deve-Notebook/docs/work/2-s1.md:276)

3. **SHOULD_FIX** — **原用例的两种 reopen 映射会测到别的行为** — 同一启用 `testkit` 的二进制里，普通 `[1,2]` 必须报 `NoDecoder(2)`，显式 `upgrade_simulated(&[2])` 却要成功。仅传「新支持版本」无法区分两者。另一个用例在限额 3 时调用 `raise_limits()` 并重新进入 hold，而 S1 规定等限额重开不做判断。 — 模拟 decoder 可能进入普通路径，跳过重新判断的后端也能通过 hold 断言。 — 为测试打开提供显式模拟 decoder，并将 hold 用例改成一次确实提高但仍不足、再提高才接纳的限额序列。[P2a 映射](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:133) · [decoder 用例](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_scenarios.rs:109) · [hold 用例](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_holds.rs:477)

4. **SHOULD_FIX** — **P2b 的“完整重建”早于它要验证的查询** — 若 rebuild 漏掉 `history_order`，P2b 可以通过已有查询的比较，P5 在从未重建过的库上也可以通过 `k1`。S1 要求固定 Frontier 的历史页在重建前后相同。当前 `Ledger::text` 同样是仅限 `testkit` 的全分支诊断，在 `k1` 上可得到 `zabM`。 — 两个工项分别通过仍不能证明重建后的 `MAIN` 为 `abM`、历史页完整。 — 保留 P2b 对当期表的验收，在 P5/P6 读侧就绪后，对同一库执行重建前后的 `k1` 和固定 Frontier 分页比较。P2a 的公开 API 清单也应把全分支 `text` 标为 `testkit`。[S1 重建等价](~/gitclone/Deve-Notebook/docs/work/2-s1.md:254) · [延后实现的表](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:62) · [现有 `text`](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:716)

5. **SHOULD_FIX** — **记录 3 和 X8 的夹具不可能按标签所述生成** — B5 固定 `DocId = 创建 Move 的 OpId`。记录 3 的 `d0=dae2a571…`、`m0=cac5b6eb…`，X8 的 `d2=2d33ce4c…`、`m2=18c90a7f…`，JSON 却分别把 `m0`、`m2` 标成对应文档的创建 Move。现有 ledger 直接按 `OpId(d.0)` 查创建事件。 — 两条均可作 codec 向量，无法按其叙事重放为真实账本历史。 — 让每对 ID 相等并重算向量，或保留字节，将 `m0/m2` 明确为后续树 head，补上 ID 与文档相等的创建 Move。[记录 3 的 ID](~/gitclone/Deve-Notebook/docs/research/2026-12-05-s1-record-vectors/vectors.json:27) · [X8 的 ID](~/gitclone/Deve-Notebook/docs/research/2026-12-05-s1-record-vectors/vectors.json:73) · [B5 G3](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:51) · [实际查找](~/gitclone/Deve-Notebook/crates/deve-ledger/src/views.rs:124)

6. **SHOULD_FIX** — **F2 没有点明 `AmbiguousSlide` 的 `missing` 取哪个范围，D3 也没有正例** — 把 X8 的 `C` 改成只留下 `a₁`。左端规范 splice `[0,1)` 没有缺失目标，整个失败范围 `[0,2)` 却缺 `a₂`。F2 分别写了 run 和 gap，S1 又将 slide 单列。原 X8 在两种读法下都得到空列表。此外，README 明说全部夹具都没有可合并的 run 对。 — 两个编码器可以通过现有向量，在遇到已删除的 slide 候选时产生不同指纹，始终跳过 run 合并也能通过。 — 指明 slide 用字段 3 还是字段 4 取 `missing`，补一条只有非左端候选缺失的向量，以及一条必须合并连续偏移的向量。[S1 范围分类](~/gitclone/Deve-Notebook/docs/work/2-s1.md:215) · [F2 与 D4](~/gitclone/Deve-Notebook/docs/work/2-s1.md:650) · [D3 覆盖说明](~/gitclone/Deve-Notebook/docs/research/2026-12-05-s1-record-vectors/README.md:163)

7. **SHOULD_FIX** — **打开探针与 redb 5.0.0 的错误分类和解锁行为不一致** — OFD 调用返回 `ENOSYS`、而 `flock` 可用时，redb 能进入回退，探针返回 `Other`。redb 会重试 `EINTR`，探针不会。探针回退取得锁后还忽略 `unlock()` 的错误并返回 `Free`。S1 正文把其他探针错误也映射成 `LocksUnsupported`，勘误表却说该码只表示两种锁均不支持。 — 可用文件系统会被误拒，解锁失败会被误报为成功。 — 用同一 `FileBackend` 的整文件 `try_lock_range`、`unlock_range` 做检查并传播错误，统一正文与勘误的映射。README 对 Linux 两类锁互不影响的表述也应限定文件系统，Linux 文档明确列有 NFS、SMB 的例外。[探针实现](~/gitclone/Deve-Notebook/docs/research/2026-12-05-p2a-redb-open-probe/src/main.rs:29) · [S1 正文](~/gitclone/Deve-Notebook/docs/work/2-s1.md:33) · [S1 勘误](~/gitclone/Deve-Notebook/docs/work/2-s1.md:640) · [redb 5.0.0 错误与重试源码](https://github.com/cberner/redb/blob/0d53424a7e0a38b2665e4d41f40bb6372da953ad/src/tree_store/page_store/file_backend/range_lock.rs#L363-L410) · [redb 整文件回退源码](https://github.com/cberner/redb/blob/0d53424a7e0a38b2665e4d41f40bb6372da953ad/src/tree_store/page_store/file_backend/optimized.rs#L92-L110) · [Linux `flock(2)`](https://man7.org/linux/man-pages/man2/flock.2.html)

8. **SHOULD_FIX** — **`StoreMissing` 的文件系统断言过强** — 在已有空目录第一次普通打开时，S1 要求先取得发布锁，P4 §A.2 要求创建并永久保留 `.ledger.redb.lock`。 — 正确实现返回 `StoreMissing` 后，目录中仍有锁文件。照字面清空目录还可能把等待者和后来者分到不同的锁 inode。 — 断言没有创建 `ledger.redb`、临时库或 `meta`，允许持久锁文件存在。[P2a 断言](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:170) · [S1 打开顺序](~/gitclone/Deve-Notebook/docs/work/2-s1.md:29) · [P4 锁文件生命周期](~/gitclone/Deve-Notebook/docs/work/2-p4.md:50)

9. **SHOULD_FIX** — **S2 的 journal 验收仍把相同内容的重判当作新的文件身份** — 恢复到请求之前，随后在另一时刻得到完全相同的拒绝内容。D5 排除 `received`，因此指纹、`.rej` 文件名与复用条件全部相同。P7 却要求新判断另得一份记录，`.done` 的崩溃窗口也有同样表述。 — 同一操作会同时被要求复用旧文件和生成新文件。 — 将 P7 明确分成两例，同内容复用，不同内容先持久化新文件再出队。[D5](~/gitclone/Deve-Notebook/docs/work/2-s2.md:224) · [文件命名与复用](~/gitclone/Deve-Notebook/docs/work/2-s2.md:349) · [P7 验收](~/gitclone/Deve-Notebook/docs/work/2-s2.md:517)

10. **SHOULD_FIX** — **S2 §1.6 的 `failing.op` 清单漏了命令构造出的 op** — X7 中 host 构造 `[Delete,Insert]`，第二个 op 被 hold。F3 明确要求保存 `(1, Insert 的 OpId)`，S2 §1.6 只明确要求为通过 stage 1 的签名条目保存 `OpId`。 — 只按 S2 编写回执转换会漏掉已回滚 trial 的唯一 op 标识。 — 在 S2 §1.6 直接引用 F3，分清签名前拒绝与已构造 op 的 B5 失败。[S1 F3](~/gitclone/Deve-Notebook/docs/work/2-s1.md:644) · [S2 字段清单](~/gitclone/Deve-Notebook/docs/work/2-s2.md:248) · [X7](~/gitclone/Deve-Notebook/docs/research/2026-12-05-s1-record-vectors/README.md:122)

11. **SHOULD_FIX** — **Cargo 门禁没有检查它声称的有效 feature 集合** — 若将 `testkit` 加入 `store` 的 feature 列表，`--no-default-features --features store` 仍会启用它。若默认构建通过 `[build-dependencies]` 引入 redb，`cargo tree -e normal` 看不到它。 — 两种回归都能通过现有门禁。 — 保留 `--lib` 编译，额外断言产品构建根 crate 的有效 `cfg` 中没有 `testkit`，默认依赖检查使用 `-e normal,build`。[P2a 门禁](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:207) · [当前 manifest](~/gitclone/Deve-Notebook/crates/deve-ledger/Cargo.toml:18) · [Cargo feature 规则](https://doc.rust-lang.org/cargo/reference/features.html#the-features-section) · [Cargo 依赖边规则](https://doc.rust-lang.org/cargo/commands/cargo-tree.html#feature-unification)

12. **NICE_TO_HAVE** — **P2a 把两项 stage 11 规则也归为 D55 明定的共享项** — D55 和计划列举 stage 7–10、codec、签名检查与 §B.4 谓词。P2a 额外列出 `NotADirectory` 前置检查和 kernel 错误映射。现有 `apply_tree` 的前置检查还要保持未知 child 优先于错误 parent 的语义。 — 两个实现者可能对这段检查的归属作不同判断。 — 单列这两项为 P2a 的纯函数提取选择，明确 past 查询仍由后端提供，并保留原错误优先级。[D55](~/gitclone/Deve-Notebook/docs/research/2026-11-18-decision-log.md:44) · [P2a 共享清单](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:20) · [现有判断](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:216)

### Outside the delta

**SHOULD_FIX** — **S1 对三个 limits 分量的混合升降没有判定规则，此处在 r1 已存在** — 例如 `(10,10,10) → (11,9,10)` 同时提高 events、降低 chars，无法直接落入整组“更高、相等、更低”中的唯一一项。 — 普通重开、raise 或 `LimitsLowered` 的选择可能因实现而异。 — 明确任一分量下降即拒绝，仅在所有分量不降且至少一个升高时运行 raise。此项不计入 r2 裁决。[limits 布局](~/gitclone/Deve-Notebook/docs/work/2-s1.md:120) · [升降规则](~/gitclone/Deve-Notebook/docs/work/2-s1.md:344)

审查前后均为 `main@40860ac33a5d7d9688720ae5c2a5b9093f94812b`，两次 `git status --short` 均为空，指定增量的 `git diff --check` 通过。全程只读，未读取 `gen_record_vectors.py`，未运行其他代理或 AI CLI。独立编码覆盖指定三条记录。其余向量、未来 Rust store、真实 Linux/双锁均不支持的文件系统，以及崩溃恢复，本次均未运行。