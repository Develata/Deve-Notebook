# Review of the claims

> 历史记录。现行范围与状态见 [README.md](../../README.md)。

A fresh Opus subagent, the same model family as the author (D92), reviewed the first draft. Its report follows, verbatim except the last line, which named scratch files. Finding 2 was not in its scope.

In a second, narrow round it corrected its own B1: each head is signed twice, in `frontier` and in `auth_deps`, so an anchor over 10,000 documents takes about 640 KB, and the limit is about 16,000 heads. The figures of 320 KB and 32,000 below are wrong.

## 审查结论：BLOCK（3 个 blocker，都只需改文字）

审计的方向站得住，但有两处事实不成立，另有一条建议与已签的 S2 冲突。我与作者同属一个模型家族，按 D92 应如此记录。

## BLOCKER

**B1. "Checked and found sound" 第 3 条不成立**（"An anchor covers earlier heads, so later anchors stay small"）
- **代码**：`crates/deve-core/src/command/anchor.rs:19-32` 把整个 base 原样写进 anchor 的 `frontier`。
- **已签规则**：
  - 普通 Op 不带 governance heads（`2-s2.md:840`）。
  - anchor 不能作 base（`2-s2.md:854`）。
  - 新 grant 的 `parents` 只取 root 签名的 Op（`2-p4b.md:212, 239`）。
- **机制**：产品自己构造的 Op 从不引用 anchor，所以每个全库 anchor 都要重列各文档的 head，约 32 字节一个。1 万篇文档约 320 KB。
- **误判来源**（推断）：P1 的 I1 输入在每个 anchor 后人为加了一个 grant，并让各文档的下一个 Op 引用它（`2026-12-02-p1-reachability.md:158, 316`）。
- **影响**：
  - 约 32,000 个 head 的上限同样限制 anchor（`2-s2.md:1127`）。文档数超过约 3.2 万时，全库 anchor 无法创建。
  - Finding 1 把这一项标为 "Rare"，低估了它。anchor 是回收边界（D6），Phase 5b 会直接碰到。
- **修复**：删除该句；把 "anchor 宽度随文档数增长" 列入 finding 1 的表，在 epoch 版本之前决定。

**B2. Finding 5 的建议与已签 S2 冲突，且没有说明**
- 审计先说 S2 允许绑定另一把 key，再建议 MCP 和 skill "always bind the agent's own key"。
- S2 规定这种 session 没有 author，只能提交 signed entries（`2-s2.md:90`）；命令会得到 `CommandNeedsHostSession`（`:99`，代码 `command/mod.rs:226`）。照做的话，agent 一条命令也发不出去。
- 已有方向被漏掉：
  - "Phase 4's agents bind an author by credential"（`2-s2.md:70`）
  - 本机 stdio MCP 用 host 下发的凭据（architecture §7）
  - 同机双作者要等 Phase 4 的凭据（ADR 0027 G）
- "only the `ADOPT` bit is new" 也不成立。Op v1 只用 Ed25519，而 Secure Enclave 没有 Ed25519（architecture §9，ADR 0024:96），Apple 平台上最多用它包裹软件 key。
- **修复**：改为 "Phase 4 须在 host 下发凭据与 agent 自签之间选择，后者要修订 S2 §1.2–1.3"，并注明硬件 key 的限制。

**B3. Finding 7 的 "No text found covers several repositories on one machine" 不成立**
- 它引用的 Q10 那一行就写着备选："one host per user, serving several repositories"（`2.md:100`）。
- `2026-12-02-phase2-design-research.md:43` 写明 engine 不用进程全局量，"so `deve serve` can host several repositories later"；`:102` 比较了共享缓存与隔离。
- S1 还把故障隔离列为单仓库 host 的性质（`2-s1.md:21`）。
- **影响**：第三个选项（一个进程、共享预算）是 D43 未采用的备选，却被当作新想法提出。
- **修复**：引用这些文字，并注明该选项要重开 Q10。"768 MB 只覆盖一个 host" 属实（`2-p6.md:446`）。

## SHOULD_FIX

**S1. Finding 1 的登记表不完整，且自相矛盾**
- 已有集中清单：`1b-b5.md` 的 "Not in Op v1" 和 ADR 0025 §4。表中漏了 delegated grants、per-document grant scope，以及 G4 的 review state（只写了 branch names）。把此表当 "single register" 会丢掉这些项。
- 文件一行写 "nowhere"，但 finding 3 自己引用了 ADR 0022。`2026-12-17-embeddable-libraries/joint-record.md:77` 也登记了附件身份规则，触发条件是 6a 设计时或 Deve 自己需要时。
- Verdict 说最早的需求在 Phase 4，表里却有 Phase 3 的项。提案只给出 "Phase 4 的版本、epoch 版本、never" 三档，满足不了 Phase 3。
- 采纳版本若先发布，会占用版本号 2，而 D31 和 `epochs-v2.md` 都把 epoch 称为 v2。须写明重新编号。

**S2. Finding 3 没说清代价**
- blob 不能从账本重建，触及不变量 1；新增一等概念要走 ADR（D19）。
- node kind 在节点生命期内固定（G3），所以 "kind 带内容哈希" 没有说明图片更新怎样表达。
- "只管 Markdown" 的选项须交代 ADR 0022 的门：仓库内相对路径图片检查后要能加载（`:181, :279-284`）。
- "浏览器里看不到" 只在图片不在服务器数据卷上时成立。

**S3. Finding 6 的分组规则没有写明，而且会丢历史**
- 我用仓库内的 trace 精确复现了 54,816 和 56,983，前提是：
  - 只把 backspace 算作相邻，不算 forward delete；
  - 组内先打后删的字符直接抵消。
- 因此有 2,726 个字符永不入账，92 个 "request" 为空。这涉及 D2 的完整历史，所有者应当知道。
- 把 forward delete 也算相邻，得到 29,142 和 31,247，即约 8.3 倍。"4.6 倍" 对规则很敏感。
- 按所给数字，0.31–0.63 GB 的算术正确。但前两行是导入数据，应当不含逐键的 request 记录（推断），所以 0.3 GB 不宜当作逐键输入的下限。
- 断线时未关闭的分组没有对应规则：ADR 0024 决策 6 只允许进行中的 composition 提交。

**S4. Finding 4 的 "needs no format change" 只对 Op 成立**
- `received` 的定义是本地接收时间，位于 S1 已签的 `OpRecord`（`2-s1.md:149`）。携带来源时间要改存储记录和 sync 协议。
- 还要规定多个 peer 给出不同时间时取哪个。
- "没有文字说明这一后果" 我未能反驳。

**S5. Finding 10 误读 D59**
- D59 只允许 6a 的库子集并行，且只报告 "library passed"。窗口属于 6b。
- 提前做 source-mode 窗口需要修订 D59，并说明与 D20（live rendering 优先）的关系。

**S6. "D93 removes its longest stall" 说早了**
- `crates/` 里还没有 `diff_since`，D93 目前只是决定。
- `2026-12-22-stale-base/counts.md:29` 指出，长文档的每次加载都有同样的重放，不只是 stale base。

## NEEDS_VERIFICATION

- 1,185、1,898、2,431 bytes/op 在仓库里找不到出处，审计也没附工件。请附原始输出、commit 和命令。

## NICE_TO_HAVE

- **Finding 8**：D86 (4) 已说共享副本会修订 D79，应写出。
- **Finding 9**："baseline of the same shape" 不准确。投影记录存的是内容哈希，不是正文（architecture §6）。
- **Finding 11**：`core.md` 已由 D43 Q2 排在 P8，不是新建议。

## 遗漏的同等重要事项

1. **anchor 宽度**，见 B1。
2. **审阅数据没有归宿**：提案的审阅状态（architecture §3）、外部编辑的审阅标记（§6，Phase 3 就要用）、随正文移动的批注（ADR 0027:52）。需决定入账本还是只存本机。
3. **授权粒度**：只有 root 能签发 grant，且没有按文档的范围。Phase 4 每发一个 agent 凭据都可能要解锁 root key（推断）。

## 核对属实

- `NodeKind` 只有两种，解码器拒绝其他值（`decode.rs:237-241`）。
- G6 的引文，以及 roadmap 和 `epochs-v2.md` 都没有列 root-key rotation。
- Finding 11 的全部计数。
- crate 依赖方向；panic 即 abort。
- architecture 和 roadmap 都没有提读屏，也没有阶段负责链接改写。

严重度与期限大体合适，例外是 finding 1 中需要 Phase 3 交付的项。

## 未覆盖

- Finding 2 的候选方案。
- CRDT 与 settlement 证明。
- 任何构建、测试或性能测量。
- Finding 8 中两份副本等价的证明。

# Second round

Verbatim.

## 窄复审结论：BLOCK（1 个 blocker，源头是我上轮的数字）

**BLOCKER：anchor 段的数字错了一半。这是我上轮 B1 的错误，审计照抄了。**
- 每个 head 被签两次：一次在 `frontier`，一次在 `auth_deps`（`command/anchor.rs:19-32`；B5 要求 frontier 在 anchor 的因果过去里）。所以每个 head 是 64 字节，不是 32。
- 我按编码算出 body 约为 185 + 64N 字节，并用已发布向量 AC1–AC3（222、286、353 字节）核对过。
- 1 万篇文档约 **640 KB**；上限约 **1.6 万**个 head，不是 3.2 万。这离 spike 2 的 1 万篇规模已经不远。
- `2-s2.md:1127` 的 "about 32,000 heads" 同样偏大，应列为 S2 勘误。
- **修复**：改这三个数字，并在 `review-claims.md` 的 B1 旁加更正。S2 §2.7 的引用正确，拒绝规则本身在 §2.1。

## 上轮各项

- **B1**：机制已修，数字见上。
- **B2、B3**：已修。引擎的产品代码里没有进程全局量；O10 引用正确。
- **S2–S6**：已修。
- **S1**：基本修好，剩下一处见下。

## SHOULD_FIX

- **表里丢了 verifiable snapshots。** 初稿有这一行。ADR 0024 决策 5 把它推给以后的规则版本，但它不在 ADR 0025 §4 和 "Not in Op v1" 两份清单里。提案正是要补全清单，漏掉它就会丢失。应补一行，"In those lists" 填 no。

## NICE_TO_HAVE

- "Files that are not documents" 写 Phase 3，但 finding 3 说 Phase 3 只需一条不改格式的规则，跟踪文件才需要新格式。两处应一致。
- "The high end is likelier" 作为推断可以成立，但理由不完整。请求相关的行只占差额 1,247 字节中的约 384 字节，其余主要是碎片（604）和并发索引。更稳妥的说法是 "above the low end"。

## 核对属实

- "In those lists" 列的其余各行。
- **7.9 倍**：我用仓库内的 trace 运行脚本，得到 32,763 个 op。插入与删除从不合并，所以每个输入的字符都有记录。
- `store-size.md` 各列之和与总计相符，只有舍入差。
- D59/D20 一句。
- `architecture.md` §11 新增的五行：只列未决问题，不与已签决定冲突。

## 未核对

- 三个 store 的原始数据，文件自己也注明没有记录确切 commit。
- Finding 2 的内容。

仓库未改动。
