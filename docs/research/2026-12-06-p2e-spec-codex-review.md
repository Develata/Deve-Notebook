# P2e spec: Codex reviews (2026-12-06)

- **Under review:** `docs/work/2-p2e.md` r1 at `0b946b702`.
- **Reviewer:** `codex-reviewer`, `gpt-6.2-astra`, reasoning effort max, read-only, with web search; exit 0, 951 s.
- **Verdict: BLOCK,** 3 blockers, 7 should-fix, 1 nice-to-have and 1 needs-verification.
- **What r2 changed:** every finding is answered in r2's "Changes in r2" table.
- **Paths:** home-directory paths are redacted.

## Review (verbatim)

BLOCK — BLOCKER 3 · SHOULD_FIX 7 · NICE_TO_HAVE 1 · NEEDS_VERIFICATION 1

审查基线为 `0b946b702`。阻断交付的三项分别涉及提交失败后的持久化状态、旧 claim 的清理顺序，以及验收能否证明账本和回执确实在同一事务提交。

1. **BLOCKER — `commit()` 报错时，整笔请求可能已经持久化。** 第 62 行把 `restore_savepoint` 和 `commit` 的错误都解释为“丢弃未提交事务”，第 64 行还要求出错后内存等于已提交状态。redb 5.0.0 的 `commit(self)` 消耗事务，部分错误返回时，新状态可能已经完整落盘。例如 `[g1]` 的 op、回执和 `delivery` 行可能全部存在，旧句柄无法判定。最小修订是分开两条规则：restore 失败时丢弃事务并停机；commit 失败时停机，不发回执或事件，由新句柄按磁盘恢复。另保留 S1 对提交前 `CounterOverflow` 的停机要求。用提交前、已持久化后两个故障点验证旧句柄都停止服务。 [docs/work/2-p2e.md:62](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:62) · [docs/work/2-s1.md:134](~/gitclone/Deve-Notebook/docs/work/2-s1.md:134) · [docs/work/2-s1.md:483](~/gitclone/Deve-Notebook/docs/work/2-s1.md:483) · [docs/work/2-s2.md:170](~/gitclone/Deve-Notebook/docs/work/2-s2.md:170) · [redb 5.0.0 提交契约](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.commit)

2. **BLOCKER — 共享写入函数先删掉了清理旧 claim 所需的页。** 第 106 行删除旧页，第 107 行才从旧 section 3 读取 `OpId`。设 `[P]` 初次因缺 `X` 而等待，`X` 到达后重判才发现 `P` 越界。按所列顺序，写入器可能报缺页，也可能留下 `(创建者, P, 请求 ID)`。后一种情况下，下一条依赖 `P` 的请求会错误地继续等待。最小修订是先从旧页移除该请求的精确索引键，再删除旧页、写新记录。生产写入器应复用当前表句柄，或在重新打开前释放旧句柄；现有 `Engine` 会一次打开全部表。 [docs/work/2-p2e.md:106](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:106) · [docs/work/2-s1.md:286](~/gitclone/Deve-Notebook/docs/work/2-s1.md:286) · [docs/work/2-s2.md:264](~/gitclone/Deve-Notebook/docs/work/2-s2.md:264) · [disk.rs:76](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/disk.rs:76) · [redb 重复开表检查](https://docs.rs/redb/5.0.0/src/redb/transactions.rs.html#666-668)

3. **BLOCKER — 正向提交拆成两笔事务也能通过 A–E 的全部指定观测。** 一个错误实现可以用事务 A 提交 op 和 `delivery`，再用事务 B 提交记录和全部页。正常返回后的逐表比较、重开、分页和提交号都相同，C 组的 restore 故障只走未提交试算。若在 A、B 之间失败，`status` 返回 `unknown`，重发却把首次应为 `new` 的 `g1` 记成 `duplicate`。我用 E1 的真实字节独立重算，两份回执指纹分别以 `22f6081b` 和 `d1867315` 开头。最小修复是在正向路径已写入账本、尚未写回执的位置注入普通错误，重开后断言 op、提交号、回执和页均未变化，并要求上述拆事务变异失败。这个检查不需要进程 kill。 [docs/work/2-p2e.md:152](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:152) · [docs/work/2-p2e.md:192](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:192) · [docs/work/2-s1.md:314](~/gitclone/Deve-Notebook/docs/work/2-s1.md:314) · [docs/work/2-s2.md:274](~/gitclone/Deve-Notebook/docs/work/2-s2.md:274)

4. **SHOULD_FIX — 第 82 行混用了磁盘字段和回执字段。** 冻结向量 5 的 `waiting` 表头在 `op_count` 后直接写 `received`，没有 `detail_tag`。向量 6 的 `rejected` 表头在状态后直接写 `code`，没有 `op_count`。按 r1 字面补字段会让 v1 解码错位，拒绝回执的指纹也会改变。现有 codec 已给出唯一答案。最小修订是明确只有终态签名条目使用 `detail_tag=0x0000`，拒绝回执对外报告 `op_count=0`，磁盘保持冻结布局。 [docs/work/2-p2e.md:82](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:82) · [docs/work/2-s1.md:175](~/gitclone/Deve-Notebook/docs/work/2-s1.md:175) · [docs/work/2-s2.md:1468](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1468) · [冻结向量 5、6](~/gitclone/Deve-Notebook/docs/research/2026-12-05-s1-record-vectors/README.md:116)

5. **SHOULD_FIX — 活句柄快照看不到所有树试算泄漏。** 令 `M` 把已有节点移到原父节点、沿用原名，再提交 `[M, P]`，其中 `P` 缺外部依赖。结果是 `waiting`。若实现按可见节点是否变化决定回滚，`M` 可留在树的事件表，`nodes/undone/control` 仍与参考一致。A 组随即重开，D 组只列了拒绝场景。同一句柄再次投递 `M` 才会暴露 `DuplicateEvent`。最小修复是用这条轨迹在重开前再投递一次，并按成功的 `apply` 跟踪需恢复的副本。第 64 行还应保留计划对小副本克隆总预算、大树失败后重建的约束。 [docs/work/2-p2e.md:64](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:64) · [docs/work/2-p2e.md:199](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:199) · [docs/work/2.md:258](~/gitclone/Deve-Notebook/docs/work/2.md:258) · [reads.rs:277](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/reads.rs:277) · [moveop.rs:221](~/gitclone/Deve-Notebook/crates/deve-crdt/src/tree/moveop.rs:221)

6. **SHOULD_FIX — 无时钟时仍须保留先前收到的 op 的时间。** 设 delivery 在 `t=100` 收到 `P` 并将它停放。无时钟时结算 `[P, X]`，`X` 唤醒 `P`。正确结果是 `P.received=100`，新收到的 `X`、请求记录和本次 `delivery.committed` 均无时间。第 182 行的断言会允许抹掉 `P` 的原始时间，P2a 的差分辅助函数又把 `OpRecord.received` 固定编码为缺省。最小修复是加入这条混合时钟轨迹，按首次存储时间比较 op，并单独用两个不同时间验证 `waiting` 重判会更新记录时间。 [docs/work/2-p2e.md:182](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:182) · [docs/work/2-s1.md:149](~/gitclone/Deve-Notebook/docs/work/2-s1.md:149) · [docs/work/2-s1.md:180](~/gitclone/Deve-Notebook/docs/work/2-s1.md:180) · [engine.rs:225](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/engine.rs:225) · [persistent/mod.rs:613](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/persistent/mod.rs:613)

7. **SHOULD_FIX — 超预算的 `delivery` 行不保存 op 列表。** 第 122 行无条件要求行内列出每个首次接纳的 op。将 `row_bytes` 设为 1、总预算设得足够大，提交 `[g1]` 就必须产生缩略行。它保留时间和按全部接纳顺序计算的指纹，推进驱逐边界，省略 `ops` 和 `heads`。最小修复是限定完整行的列表规则，并在 E 组用小预算检查缩略行、前缀指纹、驱逐边界和活句柄的保留字节数。45,000 份同一 `g1` 只产生一次首次接纳，不能代替这项检查。 [docs/work/2-p2e.md:122](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:122) · [docs/work/2-s1.md:689](~/gitclone/Deve-Notebook/docs/work/2-s1.md:689) · [docs/work/2-s1.md:690](~/gitclone/Deve-Notebook/docs/work/2-s1.md:690) · [commits.rs:109](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/commits.rs:109)

8. **SHOULD_FIX — 重建比较既会拒绝正确结果，也可能放过完全没重建的 `claim_ops`。** 第 152 行对所有非 `committed` 步骤要求账本表逐字节不变，但 A 组也有 delivery 和 rebuild，后者必须更换 generation、重置 `counters` 并清空 `delivery`。另一方面，若实现忘了把 `claim_ops` 加入现有 `DERIVED` 清单，原封保留正确索引也能通过重建前后比较。最小修复是按步骤种类断言，只对结算行 3a、4a、4b、7、9 检查账本不变；在重建用例中先删一条应有索引、添一条孤儿索引，保持 section 3 完好，再要求两处均被修复。 [docs/work/2-p2e.md:152](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:152) · [docs/work/2-p2e.md:195](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:195) · [docs/work/2-s1.md:269](~/gitclone/Deve-Notebook/docs/work/2-s1.md:269) · [docs/work/2-s1.md:688](~/gitclone/Deve-Notebook/docs/work/2-s1.md:688) · [rebuild.rs:14](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/rebuild.rs:14)

9. **SHOULD_FIX — 分页验收只比较答案，允许每次读一页都加载并重哈希整份回执。** 直接调用现有 `codec::decode` 就会这样做，返回字节仍全部正确。44 页逐页读取因此可扫描 44 遍整份记录，违反 S2 对指纹只在写入时计算一次的要求。C 组的大记录还必然是 `committed`，因为它带有超过 1,024 个 op，因而也测不到“拒绝记录的 section 2 永远返回无此页”。最小修复是规定查询读取表头、必要的内联页或指定页，通过读页计数验证；再用已有 `write_test_record` 写一份详情超过 64 KiB 的拒绝记录。无需提前实现命令结算。 [docs/work/2-p2e.md:46](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:46) · [docs/work/2-p2e.md:193](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:193) · [docs/work/2-s2.md:228](~/gitclone/Deve-Notebook/docs/work/2-s2.md:228) · [docs/work/2-s2.md:516](~/gitclone/Deve-Notebook/docs/work/2-s2.md:516) · [codec.rs:352](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/codec.rs:352)

10. **SHOULD_FIX — B 组漏了已提交签名条目在 grant 撤销后的重发。** 第 175 行覆盖的是一份旧拒绝。若实现只在返回旧的 `committed` 回执前错误地检查当前 grant，该用例仍通过。最小修复是先用设备 grant 提交有效条目并保存含 `new` 的回执，再由 root 撤销 grant，用原 ID 和 digest 重发，断言回执逐字段相同且提交号不变。整个轨迹只需签名条目，属于 P2e。类似地，第 176 行验证 `DependsOnRejectedRequest` 随依赖入库而消失时，应使用新请求 ID；原 ID 仍须回放旧拒绝。 [docs/work/2-p2e.md:175](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:175) · [docs/work/2.md:132](~/gitclone/Deve-Notebook/docs/work/2.md:132) · [docs/work/2-s2.md:162](~/gitclone/Deve-Notebook/docs/work/2-s2.md:162) · [docs/work/2-s2.md:504](~/gitclone/Deve-Notebook/docs/work/2-s2.md:504)

11. **NICE_TO_HAVE — E4 被误称为有效重签。** 我重算了 E1–E4 的四个请求摘要，也对 E1、E4 的原始帧独立验签。两个请求只在偏移 386 相差一位，E1 验签通过，E4 失败。它能证明签名字节进入摘要。若还要宣称覆盖了有效重签，仓库已有生成第二份有效签名的辅助函数，可在同一 ID 下断言冲突，在新 ID 下断言该帧被识别为有效重复。 [docs/work/2-p2e.md:174](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:174) · [docs/work/2-s2.md:458](~/gitclone/Deve-Notebook/docs/work/2-s2.md:458) · [harness/mod.rs:47](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/harness/mod.rs:47)

12. **NEEDS_VERIFICATION — P4b 首次生产写入所用的 digest 编码器尚无明确交付方。** P2e 接受调用方给出的 digest，r1 将生产编码器排到 P5/P6，但 P4b 在此之前就要把首个 root grant 作为签名条目结算。当前仓库里已有的同名 `request_digest` 使用 enrolment 域标签；若误用，后来的正确客户端重发会得到冲突。最小修复是在 P4b 交接中明确生产来源和 E1–E4 验收，例如由 P4b 先交付 `deve-model` 的签名条目编码子集，P6 继续负责入口校验。 [docs/work/2-p2e.md:25](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:25) · [docs/work/2.md:138](~/gitclone/Deve-Notebook/docs/work/2.md:138) · [docs/work/2-s2.md:150](~/gitclone/Deve-Notebook/docs/work/2-s2.md:150) · [docs/work/2-s2.md:1147](~/gitclone/Deve-Notebook/docs/work/2-s2.md:1147) · [enrol.rs:139](~/gitclone/Deve-Notebook/crates/deve-ledger/src/enrol.rs:139)

其余核对中，逐帧 `new/duplicate`、首个失败的位置与代码、回滚后写 `rejected_seen` 的条件，以及最终 fixpoint 上直接缺失依赖的范围和排序，均与 S2 相符。保存点先于查表、释放句柄后 restore 的顺序可行。把 `claim_ops` 加入 `Tab::ALL` 也能沿用现有建表和缺表拒绝路径。十条 Cargo 验收命令与 P2a 逐条比对，唯一差异是 store 测试增加 `--include-ignored`。 [docs/work/2-s2.md:177](~/gitclone/Deve-Notebook/docs/work/2-s2.md:177) · [docs/work/2-s2.md:233](~/gitclone/Deve-Notebook/docs/work/2-s2.md:233) · [disk.rs:60](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/disk.rs:60) · [docs/work/2-p2e.md:226](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:226) · [redb 5.0.0 保存点契约](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.ephemeral_savepoint)

**未覆盖**

- 本次为只读规格审查。未运行会写入 `target` 或测试数据库的 Cargo 门禁、故障注入及进程 kill，也未修改文件。
- 未实测峰值内存、吞吐、P2b 全库恢复、P5 命令结算或 P6 的 IPC 与分页缓存。
---

# P2e spec r2: Codex's narrow re-review (2026-12-06)

- **Under review:** `docs/work/2-p2e.md` r2 at `29160f17f`, the r1→r2 delta, with the r1 review above.
- **Reviewer:** `codex-reviewer`, `gpt-6.2-astra`, reasoning effort max, read-only, with web search; exit 0, 874 s.
- **Verdict: BLOCK,** 1 blocker and 4 should-fix. Of r1's findings, 1, 2, 4–8, 11 and 12 are resolved, and 3, 9 and 10 partly resolved.
- **What r3 changed:** every finding is answered in r3's "Changes in r3" table.

## Re-review (verbatim)

BLOCK — BLOCKER 1 · SHOULD_FIX 4 · NICE 0 · NEEDS_VERIFICATION 0

### 首轮 12 项复核（`0b946b702` → `29160f17f`）

| r1 | 结论 | 核对结果 |
|---|---|---|
| 1 | RESOLVED | 提交前错误含 `CounterOverflow`，丢弃事务并停用句柄。`commit` 报错后由新句柄读取磁盘，允许整笔已持久化或整笔缺席，符合锁定版本的契约。[docs/work/2-p2e.md:67](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:67) · [docs/work/2-p2e.md:68](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:68) · [redb 5.0.0 `commit`](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.commit) |
| 2 | RESOLVED | 写入器复用调用方的表句柄，先读旧 section 3 并删除该请求的 `claim_ops` 键，再删旧页、写新记录。与 redb 对同时打开同一张表的限制相符。[docs/work/2-p2e.md:115](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:115) · [docs/work/2-p2e.md:117](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:117) · [redb 开表检查](https://docs.rs/redb/5.0.0/src/redb/transactions.rs.html#666-668) |
| 3 | PARTLY | 正向路径已明确要求单事务，也增加了故障点。但故障可以先于错误实现的第一笔提交触发，拆事务变异仍属可选。[docs/work/2-p2e.md:64](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:64) · [docs/work/2-p2e.md:218](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:218) · [docs/work/2-p2e.md:253](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:253) |
| 4 | RESOLVED | 三种磁盘表头已分别规定。拒绝回执对外报告 `op_count=0`，拒绝记录不编码该字段，claim 不编码 detail 字段。冻结向量的只读 `--check` 通过。[docs/work/2-p2e.md:43](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:43) · [docs/work/2-p2e.md:90](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:90) |
| 5 | RESOLVED | 副本恢复以成功的 `apply` 为触发条件，保留小副本克隆总预算。`[M,P]` 等待后在同一句柄再次投递同父同名的 `M`，能暴露残留的树事件。[docs/work/2-p2e.md:72](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:72) · [docs/work/2-p2e.md:232](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:232) |
| 6 | RESOLVED | 模型逐 op 比较首次存储时间。具名用例验证无时钟唤醒后 `P.received` 仍为 100，也验证 claim 重判更新记录时间。[docs/work/2-p2e.md:164](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:164) · [docs/work/2-p2e.md:206](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:206) |
| 7 | RESOLVED | 缩略 `delivery` 行省略 `ops` 和 `heads`，指纹仍覆盖全部首次接纳的 op。小预算用例还检查提交时间、驱逐边界及活句柄的保留字节数。[docs/work/2-p2e.md:136](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:136) · [docs/work/2-p2e.md:242](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:242) |
| 8 | RESOLVED | 账本表逐字节不变的断言已限定到指定结算行。重建前删一条应有索引、添一条孤儿索引，能识别跳过 `claim_ops` 的实现。[docs/work/2-p2e.md:169](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:169) · [docs/work/2-p2e.md:227](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:227) |
| 9 | PARTLY | 已规定读页上限，且增加了超过 64 KiB 的拒绝详情。损坏一页能抓到整份 `codec::decode`，仍测不出扫描全部页键后只解码目标页的实现。[docs/work/2-p2e.md:50](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:50) · [docs/work/2-p2e.md:224](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:224) · [docs/work/2-p2e.md:225](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:225) |
| 10 | PARTLY | 已覆盖授权撤销后重发已提交条目，也明确原 ID 回放旧拒绝。新 ID 确实应重新判定，但新增断言遗漏了以其他代码再次拒绝的合法结果。[docs/work/2-p2e.md:197](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:197) · [docs/work/2-p2e.md:198](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:198) |
| 11 | RESOLVED | 独立重算的 E1–E4 摘要全部匹配。E1 与 E4 仅偏移 386 的一位不同，实际验签为 E1 通过、E4 失败。r2 用另一个有效签名检查同 ID 冲突、新 ID 得到 `Duplicate` 并保留原签名。[docs/work/2-p2e.md:193](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:193) · [docs/work/2-p2e.md:194](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:194) · [RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.7) |
| 12 | RESOLVED | P2e 和总计划均把生产编码器落实到 P4b，限定在 `deve-model`、首个 root grant 结算前交付，并以 E1–E4 验收。`enrol::request_digest` 的域标签也已明确区分。[docs/work/2-p2e.md:299](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:299) · [docs/work/2.md:139](~/gitclone/Deve-Notebook/docs/work/2.md:139) |

### r2 新增问题

1. **BLOCKER · 提交后故障的验收把已持久化的 `waiting` claim 当成终态。** C 组要求成功 `commit` 后报告错误时，重开重发一律走 4a。取缺少 `X` 的 `[P]`，让 claim 成功落盘后触发故障。重开先查状态应为 `waiting`，此时投递 `X` 再重发 `[P]`，必须重新试算并可首次提交。走 4a 就会跳过这次接纳。**最小修订**是按落盘记录的状态断言恢复结果：终态走 4a，claim 重判。提交前故障则比较事务前快照，已有 claim 及其页也应保留。[docs/work/2-p2e.md:65](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:65) · [docs/work/2-p2e.md:219](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:219) · [docs/work/2-s1.md:478](~/gitclone/Deve-Notebook/docs/work/2-s1.md:478) · [docs/work/2-s1.md:481](~/gitclone/Deve-Notebook/docs/work/2-s1.md:481) · [docs/work/2-s2.md:175](~/gitclone/Deve-Notebook/docs/work/2-s2.md:175)

2. **SHOULD_FIX · 新故障点仍可错过两笔事务之间的窗口。** 对首次接纳的 `[g1]`，错误实现可依次执行“试算结束的故障点 → 事务 A 提交账本 → 事务 B 写回执并提交”。在第一个故障点中止，重开当然什么也看不到。如果另一个 `before commit` 用例选了 `waiting`，全部指定观测仍可通过，而 A、B 之间失败会留下有 `g1`、无回执的数据库。**最小修订**是把拆事务变异列为 C 组必败项，在首次接纳 `[g1]` 时让实际写 `requests` 的操作失败，检查重开后的 op、提交号、`delivery`、记录和页都等于前态。[docs/work/2-p2e.md:218](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:218) · [docs/work/2-p2e.md:221](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:221) · [docs/work/2-p2e.md:244](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:244) · [docs/work/2-s1.md:314](~/gitclone/Deve-Notebook/docs/work/2-s1.md:314) · [docs/work/2-s2.md:274](~/gitclone/Deve-Notebook/docs/work/2-s2.md:274)

3. **SHOULD_FIX · 外部依赖获接纳后，新 ID 仍可能得到另一种拒绝。** 现有夹具就有反例。同一创建者先提交 `[t0, 坏帧]`，使原本有效的 `t0` 随试算回滚。随后提交 `[rvt]`，因缺 `t0` 得到 `DependsOnRejectedRequest`。单独投递并接纳 `t0` 后，用新 ID 重发 `[rvt]` 会得到 `InvalidRevocation`，因为 `rvt` 试图撤销文本操作 `t0`。另外，阶段 4 的 `x8` 属于另一仓库，在当前 pin 下反复投递也无法接纳。**最小修订**是将静态拒绝独立成例。对可接纳的依赖，断言新 ID 按 B5 重判、原 ID 回放旧拒绝。若预期新 ID 提交，就选其余检查均通过的 dependent。[docs/work/2-p2e.md:198](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:198) · [docs/work/2-s2.md:264](~/gitclone/Deve-Notebook/docs/work/2-s2.md:264) · [docs/work/1b-b5.md:479](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:479) · [docs/work/1b-b5.md:516](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:516)

4. **SHOULD_FIX · 损坏版本字节无法证明读页上限。** 一个读实现可以先用现有 `suffixes` 枚举请求的全部页键，再只读取并校验目标页。这样其他页照常返回，坏页也返回 `StoreCorrupt`，完全符合 C 组的可见结果。对 44 页逐页查询，却会枚举约 `44 × 44` 个页键。**最小修订**是在 `testkit` 记录对 `request_chunks` 的逻辑访问，断言有效分页查询只访问目标键，状态查询只访问应内联的页。保留坏页用例验证错误返回。[docs/work/2-p2e.md:50](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:50) · [docs/work/2-p2e.md:225](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:225) · [docs/work/2-s2.md:220](~/gitclone/Deve-Notebook/docs/work/2-s2.md:220) · [docs/work/2-s2.md:228](~/gitclone/Deve-Notebook/docs/work/2-s2.md:228) · [crates/deve-ledger/src/store/disk.rs:144](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/disk.rs:144)

5. **SHOULD_FIX · “之后每次调用都返回 `StoreStopped`”超出了现有 `Store` 接口。** 停机后调用 `repo()`，其签名直接返回 `RepoId`。传入 257 帧的 `deliver_batch` 会先返回 `BatchTooLarge`。`close()` 还承担释放锁的职责。照字面验收会迫使实现者改动已有公共 API。**最小修订**是限定哪些读写操作必须优先返回 `StoreStopped`，明确不可变身份访问器和 `close()` 的行为。若包含 `deliver_batch`，就在批量校验前检查停机状态。[docs/work/2-p2e.md:70](~/gitclone/Deve-Notebook/docs/work/2-p2e.md:70) · [docs/work/2-p2a.md:101](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:101) · [docs/work/2-p2a.md:104](~/gitclone/Deve-Notebook/docs/work/2-p2a.md:104) · [crates/deve-ledger/src/store/mod.rs:232](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/mod.rs:232) · [crates/deve-ledger/src/store/mod.rs:252](~/gitclone/Deve-Notebook/crates/deve-ledger/src/store/mod.rs:252)

### 未覆盖

- 未重审 r1 未改且不与本次差异交互的条款。
- P2e 尚待实现。未运行 Cargo 门禁、真实 redb I/O 故障、进程 kill 或性能测试。以上故障轨迹是对规格的反例推演，工作树保持干净。