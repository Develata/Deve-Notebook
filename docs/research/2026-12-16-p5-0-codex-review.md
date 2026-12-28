# P5-0: codex-reviewer's review

> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Verbatim (`gpt-6.3-astra`, max, read-only, 2026-12-16) of P5-0 at `99a9b733e` (the vectors under `docs/research/2026-12-15-p5-vectors/` and the errata in S1, S2, P4b and ADR 0024). Verdict: BLOCK, 5 blockers (store_S cannot bind author P; owner item 6's vectors missing; errata for owner items 3 (b), 3 (g) and 4 (b) incomplete), 6 should-fixes. Every vector's bytes and digest were reproduced by the reviewer's own encoder.

# 1. 审查结论

**BLOCK — 5 项 BLOCKER，6 项 SHOULD_FIX，2 项 NICE_TO_HAVE，2 项 NEEDS_VERIFICATION。**

独立编码结果全部吻合，15 条新增命令、2 个 alias fingerprint、9 条继承向量均无字节或摘要偏差。但候选存在影响验收结论的语义错误。

最严重的是 `store_S` 无法按 S2 的会话绑定规则产生其声称的作者 `P`，导致 **13 条命令的预期结果无法在所声明的真实会话中成立**。此外，签署稿明确要求的 owner item 6 向量整组缺失，部分勘误遗漏了决定行为的条件。

审查基线为 `99a9b733e645da79eb0a30fe4566af678bb1b7df`，父提交为 `a111b2884b3938cbfb0fc6d413da8f2ce7903bf9`。签署稿与 D56 所引用的 `306968508` 相比仅第 3 行签署状态变化。

下文以 `V/` 代指 `docs/research/2026-12-15-p5-vectors/`，以 P5、S2、S1、B5 分别代指 `docs/work/2-p5.md`、`2-s2.md`、`2-s1.md`、`1b-b5.md`。

# 2. 审查发现

## BLOCKER

### B1 · `store_S` 的作者绑定违反 S2，影响 13 条向量

**BLOCKER — `V/gen_vectors.py:329–330,388–410,435–460`，`V/vectors.json:332`**

独立解码 B5 的实际 Grant body 得到：

| Grant | 受授设备 | 作者集合 | MAIN | 提案分支 | 能力位 |
|---|---|---|---|---|---|
| `g1` | D1 | E、P | 是 | 任意 | `0x001f` |
| `g4` | D2 | P | 是 | 无 | `0x0005` |
| `g7` | D4 | U1 | 是 | 无 | `0x0001` |

`store_S` 只有 `g1, g4, c0, t0, m1`，所以 D1 的未撤销授权作者集合恰为 `{E,P}`。

S2:65–70、89–90、499 明确规定，存在多个作者时会话没有绑定作者，且以 `g1` 为例。实际代码 `crates/deve-ledger/src/store/identity.rs:204–244` 也在发现第二个不同作者时返回 `author: None`。

**反例与影响。** 在该 store 上建立 D1 的新会话，使用全新的请求 ID 提交 T1。请求通过参数检查，store 已初始化，最终在 S2:164 的 row 5 得到 `AuthorNotBound`，不记录、不签名。其他 12 条引用 `store_S` 的命令同样如此，甚至不会到达 `AliasChanged`、`InvalidRevert` 等业务判断。

直接注入一个已经绑定 P 的模拟会话可以测试后续规则，但该前提不能由目前列出的历史产生。

**最小修复。** 明确区分真实会话向量与绕过绑定的命令构造单元向量。若要保留当前字节及 AN3 的身份，可以补充真实的会话建立历史，例如先用仅授权 P 的临时 Grant 建立 D1 会话，再通过允许的 delivery 引入 `g1`，撤销临时 Grant，并保持原会话。另保留原 `store_S` 的 `AuthorNotBound` 负例。

---

### B2 · owner item 6 要求的独立向量整组缺失

**BLOCKER — `V/README.md:72`，`V/gen_vectors.py:321–335,548–581`，P5:161、342、403、465、547**

README 明确声称 owner item 6 不在这里增加向量。实际目录也只有命令向量、负例、继承摘要和 alias fingerprints。

签署稿要求 P5-0 生成独立的向量集合，至少包括：

- `C₀ = abde` 与 `C₁ = abXde` 的成功回执对；
- S1 X2 的镜像；
- Undo 恢复旧字符产生的 `aX`；
- 两个 splice 共享一个 slot；
- 两个失败 hunk 共享锚点，入侵字符仅归属第一个 hunk。

我保持原 S1 X2 的其他输入及 op 列表不变，从完整字符顺序计算 overlaps，再按 S1:164–205、670 编码并计算回执指纹。

| 情况 | overlaps | detail_bytes | 独立指纹前缀 |
|---|---|---:|---|
| `C₀` | `[2,3)` | 21 | `a6c25913ec3b1118` |
| `C₁`，X 在隐藏的 c 左侧 | `[2,2), [2,3)` | 34 | `2930633821454dfe` |
| 镜像，X 在隐藏的 c 右侧 | `[2,3), [3,3)` | 34 | `433d01350e28c5f4` |

后两种可见正文都是 `abXde`，指纹却不同。这正是仅检查可见顺序会漏掉的错误。

**最小修复。** 在 `V/` 内生成独立集合，从完整顺序推导范围及回执字节，纳入 `--check`。保持原 S1 的 19 条存储向量及 X2 完全不变。

---

### B3 · Owner item 3(b) 的 parked 判定丢失关键量词

**BLOCKER — S2:1491，对照 P5:181、187、249、421**

新增勘误仅说明 parked op 可以由被拒绝或 copy-refused 的 built op 解释，遗漏了以下必要条件：

1. 至少存在一个未 admitted 的依赖。
2. **每一个**未 admitted 的依赖都必须得到解释。
3. 对于被拒绝或 copy-refused 的依赖，其 `OpId` 不能有任何 occurrence 已 admitted。
4. 每个 occurrence 独立保留 outcome tag。
5. 无关的失败不能解释 parked 状态。

**反例。** A 的一次提交被 copy-refused，另一次同 `OpId` 的提交已经 admitted。依赖 A 的 P 仍然 parked。按签署稿，这是必须恢复、停止 handle、不得记录的内部缺陷。当前缩写允许实现者将 A 的失败 occurrence 当成解释依据。

另一个反例是 P 依赖 A、B，其中 A 被拒绝，B 的缺失没有解释。存在一个失败依赖仍然不够。

**最小修复。** 将 P5:187 的完整判定条件及 per-occurrence 规则写入勘误，明确 copy refusal 与 rejection 的优先级，以及解释失败时的处理。

---

### B4 · Anchor 构造勘误遗漏 payload 与容量约束

**BLOCKER — S2:1491，对照 P5:426、S2:1127、B5:180,346–352**

勘误保留了空 `parents` 和 `auth_deps = max_L({grant} ∪ base)`，却漏掉签署稿中的两个内容：

- payload 的 Frontier 必须保持输入原样；
- 此构造通常只能容纳约 16,380 个并发 head。

**反例。** 以 AC1 为例，`base = ∅`、`auth_deps = {g1}`。错误实现若把 `{g1}` 同时写入 payload，仍可能通过 B5 的 Anchor 有效性检查，却改变了锚点的含义。

容量也可独立计算。使用 AC1 的名称和空消息，固定 body 开销为 190 字节。若有 `n` 个并发 head，均已覆盖 grant，且各自需要出现在 payload 和 `auth_deps` 中，则 body 为：

\[
190+64n.
\]

`n = 16,381` 时为 1,048,574 字节，`n = 16,382` 时为 1,048,638 字节，已经超过 G9。S2:1127 的约 32,000 是一般性的上界，不能作为这种命令构造的容量承诺。

**最小修复。** 补回 payload 原样保留及约 16,380 个并发 head 的说明，并增加非空 base 的构造测试。

---

### B5 · Bootstrap 勘误没有修订与新规则冲突的既有测试约定

**BLOCKER — S2:1492、182–183、509、513，对照 P5:204–209、430**

新增 row 4c 本身的顺序基本正确，但遗漏了签署稿明确要求的适用范围调整：

> S2 §1.11 的 `[g1, g1 …]` 案例仅在 store 层运行，产品路径改用带依赖的 Grant。

**反例。** 一个已经 admitted `g1` 的 store，以新的请求 ID 提交 `[g1,g1]`。

- 原 S2:513 预期两个 `duplicate`。
- 产品路径的新 row 4c 必须返回 `InitLedgerNotEmpty`，不进入 trial。

同样，`[g1, g1 with a bad signature]` 在已初始化产品路径上不会抵达第二帧的 copy-refusal 判断。

**最小修复。** 在同一条勘误中明确覆盖 S2:182–183、509、513。保留底层向量，在产品测试中换用带依赖的 Grant，例如满足依赖条件的 `g7`。

## SHOULD_FIX

### S1 · 两个 built-op 检查没有真正从命令推导完整的 Op

**SHOULD_FIX — `V/gen_vectors.py:365–381,412–425,435–443`**

原始 C6 和 AC1 的构造结果正确，但验证机制的独立性不足。

我对脚本的内存副本做了定向变异，未写入任何文件。

| 变异 | 内部构造断言 | 对已提交 JSON 的 `--check` |
|---|---|---|
| C6 的命令及 typed base 改为 `{tX}` | 通过 | 检出 JSON 差异 |
| AC1 的命令及 typed name 改为 `other` | 通过 | 检出 JSON 差异 |
| AC1 的命令及 typed base 改为 `{t0}` | 通过 | 检出 JSON 差异 |
| 删除 witness 之间的覆盖计算 | 通过 | 通过 |
| 删除 parents 对 witness 的覆盖计算 | 通过 | 通过 |
| 直接改变硬编码的 C6 Delete 位置 | 失败 | 未抵达 |

C6 确实调用了 `minimal_auth_deps`，但 `c0` 同时被 `t0` 和 `g7` 的过去覆盖，两类遗漏都能单独逃过检查。其余字段基本由另一份常量拼装。

AC1 更直接地写死了 `[]`、`[g1]` 和空 payload Frontier，完全没有执行一般的 `max_L` 构造。

例如，将 AC1 的 base 改为 `{t0}`，正确的依赖应为 `{t0}`，独立构造得到 254 字节的 body，OpId 前缀 `969f0929e377f383`，不再是 AN3。

**最小修复。** 使用同一份 typed 输入产生请求与待构造的 Op，建立独立的 DAG 闭包计算，最终才和 B5 的 body、完整 OpId 比较。增加分别只能由 parent、另一 witness 覆盖的案例，以及非空 Anchor。

### S2 · 负例四组齐全，但字段边界没有覆盖完整

**SHOULD_FIX — `V/gen_vectors.py:523–546,569–571`，P5:105–124**

已有 X1–X9 的拒绝原因都正确。仍缺少以下明确边界。

| 字段 | 已有 | 缺失 |
|---|---|---|
| 树名称 | `/`、`..`、256 字节 | 空串、`.`、U+0000 |
| Anchor 名称 | 空串 | 256 字节 |
| Anchor 消息 | 16,385 字节 | 建议增加多字节越界 |
| `doc.edit` 正文 | 合法 emoji | 非法 UTF-8、孤立代理项，以及合法 U+0000 正例 |
| Splice 顺序 | 起点倒序 | 起点递增但区间重叠 |
| Alias 名称 | `main` | 其他 `InvalidName` 的依据尚需澄清 |

尤其应加入 `"é" × 128` 这样的 256 字节、128 标量案例，才能区分错误的字符数检查。

`X9` 当前只检查起点倒序。错误实现仅比较 `pos_i ≤ pos_{i+1}` 也会拒绝它，却会错误接受 `[(0,2,""),(1,0,"Y")]`。

非法 UTF-8 可取 `ED A0 80`，JSON 层另测 `"\uD800"`。UTF-8 对代理区的禁止见 [RFC 3629 §3–4](https://www.rfc-editor.org/rfc/rfc3629.html#section-3)，JSON 的代理项问题见 [RFC 8259 §8.2](https://www.rfc-editor.org/rfc/rfc8259.html#section-8.2)。

**最小修复。** 补充这些分支，并分别注明由严格二进制解码、P5-6 参数校验或 P6 JSON 解码负责。

### S3 · 参数负例目前只记录预期，没有验证预期原因

**SHOULD_FIX — `V/gen_vectors.py:365–368,468–476,523–528,569–571`**

`refused()` 只确认结构可以解码，随后直接写入调用方提供的错误字符串。`bad()` 则将实际捕获的解码错误直接当作预期原因。

我把 X5 输入从 256 字节改为合法的 255 字节，保留原拒绝文字，内部检查仍通过。把 N1 的异常原因改成 `length overflow`，内部检查也通过。现有 JSON 比较能够发现变化，但重新生成后就会固化错误。

此外，`put()` 丢弃了解码后的所有参数，只比较方法名。令 Anchor decoder 将名称解成空串，完整 `--check` 仍然通过。

**最小修复。** 将预期与实际解码结果分开，逐项比较 typed 参数及首个拒绝原因。若字段校验明确留给 P5-6，应将 README 中的证据范围写清楚。

### S4 · Owner item 12(c) 的版本与分页承诺不完整

**SHOULD_FIX — S2:1497–1499，对照 P5:263–275、441**

新增行正确保留了 `anchor.list` 的 admitted-only 检查、branch filter 和 branch-only mismatch。但还应直接写明：

- branch read 的 `tip` 是其 scope 的 heads；
- `identity.grants(tip)` 使用 reading (c) 的治理 heads；
- `A_tip` 是所有 Repository-target op 在 ledger order 下的极大元；
- 每一页携带第一页确定的版本；
- 空 Anchor 产生空视图及空列表；
- `view.inclusion` 的全部文档及树 heads 还要经过 `heads_L` 约简。

反例为 `F={t0}`。树 head 是 `c0`，文档 head 是 `t0`，但 `t0` 已经覆盖 `c0`，返回版本应为 `{t0}`，不能直接返回 `{c0,t0}`。

1497 行已经正确说明约简和 `unknown` 的变化。1499 行的概括应与之保持一致，避免读者把一般的内容复用承诺应用到随 admission 变化的答案。

**最小修复。** 引入 P5-5 三行表对应的完整限定，并注明 `view.inclusion` 的复用例外。

### S5 · 部分勘误的阶段归属和测试指引不准确

**SHOULD_FIX — `docs/work/2-p4b.md:8`，S2:1486–1496、1499**

- P4b 注记将 `apps/deve` 的 `empty()`、`settle` 和 `cuts.rs` 修改归给 P5-4。P5:65–67、408 明确规定 P5-4 先在 ledger 内加入规则，应用层切换属于 P5-6。
- S2:1490 将所有负例也概括为由 typed Rust encoder 逐字节复现，但 N1–N6 本来就不能由合法 typed emitter 生成。P5:109–112、137 已经划分了 decoder 与 emitter 的职责。
- S2:1491、1495、1499 等行只笼统指向后续阶段，未满足 P5:132 要求的逐项向量或具名测试对应关系。
- S2:1496 还可补充 `W` 的两个计量单位，以及常量冻结前 `whole` 的实际拒绝码 `InvalidParams`、row 1、不记录，见 P5:301、320。

**最小修复。** 修正阶段归属，分别说明可编码向量的复现、非法字节的拒绝及业务拒绝的测试责任，补上明确的测试场景名称。

### S6 · Python 优化模式可以关闭大部分验收断言

**SHOULD_FIX — `V/gen_vectors.py:301,361,423–425,443,463,500,506,561–568`**

内部一致性检查依赖 Python `assert`。使用与 `-O` 等效的优化模式运行内存变异，将 C6 的硬编码 Delete 位置改错，完整 `--check` 仍然返回 0，因为错误的 built body 不属于输出 JSON。

Python 官方文档确认优化模式会移除断言，环境变量 `PYTHONOPTIMIZE` 也能启用该行为。[Python 3.13 assert 语义](https://docs.python.org/3.13/reference/simple_stmts.html#the-assert-statement)、[解释器选项](https://docs.python.org/3.13/using/cmdline.html#envvar-PYTHONOPTIMIZE)。

**最小修复。** 脚本入口检查 `__debug__`，关闭断言时直接失败，或者将验收条件改为显式异常。

## NICE_TO_HAVE

### N1 · 两处向量说明与实际输入不符

**NICE_TO_HAVE — `V/gen_vectors.py:20,394`，`V/vectors.json:201`**

- 文档字符串将 AC1 写成了 A1。
- T2 声称仅方法和名称不同，实际 intent 也由 2001 变为 2002。

**最小修复。** 修改名称和说明。若还希望单独验证方法对摘要的影响，可让两个创建案例的其他输入完全相同。

### N2 · §8 新增行会脱离 Markdown 表格

**NICE_TO_HAVE — S2:1499–1501**

第 1500 行空行结束了表格，第 1501 行会被当作普通段落。该行为由 [GitHub Flavored Markdown 表格规范](https://github.github.com/gfm/#tables-extension-) 明确定义。

**最小修复。** 删除表格中间的空行。

## NEEDS_VERIFICATION

### V1 · `DerivedMissing` 是否进入 §8 的启动错误清单

**NEEDS_VERIFICATION — S2:1345、1501，P5:128、143、433**

按 P5-0:128 列出的命令及读取错误检查，新增的 `NotInitialized`、`UnknownAnchor`、`AnchorBranchMismatch` 和 `InvalidParams` 三种 detail reason 均已覆盖。`InitLedgerNotEmpty` 已有旧条目，签名错误也已有对应代码。

但整个 P5 新增的 `StoreError::DerivedMissing` 尚未出现在 §8 的启动错误清单。

**影响与最小修复。** 确认它是否属于 host 启动时对外报告的稳定错误。如果属于，则补入启动清单。如果仅为内部错误，则注明映射责任和阶段。现有签署稿没有明确要求把它加入 P5-0 的命令错误枚举。

### V2 · Alias 的 `InvalidName` 缺少可执行的判定依据

**NEEDS_VERIFICATION — P5:122，S2:1204–1217**

P5 的字段表为 alias 名称指定了 `AliasReserved` 之外的 `InvalidName`，但引用的 S2 §6.3 只明确禁止 `main`，没有给出别名的长度、空串、斜杠或 NUL 等限制。

**影响与最小修复。** 目前无法依据签署文本判定 `""`、`"a/b"` 或 256 字节 alias 是否应拒绝。应补充准确的既有规则引用，或交由所有者明确边界。没有依据直接套用树名称的 G9。

# 3. 独立编码及逐向量结果

## 3.1 编码方法

在读取候选生成器实现前，我以独立 Python 脚本完成编码，未导入或复用候选的任何函数。

- 从 B5 的实际 body 重新计算全部 18 个 OpId，并核对 R1。
- 按方法参数顺序编码，大端整数、UTF-8 字节长度、原始字节严格递增集合。
- 请求摘要使用 `SHA-256(TAG_REQUEST_DIGEST ‖ request)`。
- Alias fingerprint 使用排序后的裸行拼接，不添加额外 domain tag、行数或外层长度。
- 独立校验 B5 的 18 个已发布签名及 S2 的 E1–E4，结果分别为全部有效、E1–E3 有效、E4 无效，符合预期。

外部算法依据为 [NIST FIPS 180-4](https://csrc.nist.gov/files/pubs/fips/180-4/final/docs/fips180-4.pdf) 和 [RFC 8032 §5.1.7](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.7)。实际验签采用 B5 §A.5 指定的额外严格条件。

## 3.2 新增命令及 fingerprints

下表只缩写展示摘要前 16 位。实际比较覆盖全部请求字节、完整 32 字节摘要和长度。

| 向量 | 方法 | 字节数 | 独立摘要前缀 | 比较 |
|---|---|---:|---|---|
| T1 | `doc.create` | 193 | `8773b5836f650456` | 一致 |
| T2 | `dir.create` | 192 | `bd2614decc4522ef` | 一致 |
| T3 | `tree.rename` | 198 | `203ac7f1f0bc84e8` | 一致 |
| T4 | `tree.move` | 214 | `6d4743430a7b7580` | 一致 |
| T5 | `tree.delete` | 184 | `ebadfae0a417986c` | 一致 |
| T6 | `tree.move` | 214 | `315e479cde2ded44` | 一致 |
| T7 | `tree.restore` | 217 | `5a0b4e3e98ff1a8c` | 一致 |
| C6 | `doc.edit` | 199 | `3ea2133caeb39c81` | 一致 |
| C7 | `doc.edit` | 203 | `e8778a668e9666e1` | 一致 |
| AC1 | `anchor.create` | 135 | `05dbfcbb7ce54eb8` | 一致 |
| UN1 | `undo.intent` | 200 | `0722b7348edb507a` | 一致 |
| RD1 | `redo.ops` | 153 | `867fd8eda782b546` | 一致 |
| AL1 | `branch.alias.put` | 131 | `420214f84b47d033` | 一致 |
| AL2 | `branch.alias.put` | 147 | `9361682f13807b08` | 一致 |
| AL3 | `branch.alias.remove` | 133 | `fbed1f14409bc667` | 一致 |
| F1 | 仅 `main` | 24 | `7e54a354aa23c9d8` | 一致 |
| F2 | `Zeta,draft,main` | 73 | `4f5c4da0ef50f3b4` | 一致 |

F2 使用名称自身的原始 UTF-8 顺序，正确包含隐式 `main` 行。

**继承向量**也全部通过独立比较。

| 向量 | 字节数 | 独立摘要前缀 | 比较 |
|---|---:|---|---|
| C1 | 216 | `e3851867cfd3ab3d` | 一致 |
| C2 | 216 | `2a207b35366cbd59` | 一致 |
| C3 | 216 | `28ba0a1bbaa16464` | 一致 |
| C4 | 217 | `da971d1945788d03` | 一致 |
| C5 | 194 | `2320d6977e0b6fae` | 一致 |
| E1 | 387 | `a9599ab2231a1df7` | 一致 |
| E2 | 716 | `959065f4104b4baa` | 一致 |
| E3 | 716 | `67362ba1b876453f` | 一致 |
| E4 | 387 | `020a6036fb7a7f0c` | 一致 |

另核实单 head 的 `doc.edit`、`whole` 输入固定开销为 **187 字节**，符合 P5:317、353。

## 3.3 两个 built-op 的独立推导

### C6 → e1

从实际 B5 body 解出的依赖链为：

```text
g7 → tX → t0 → c0 → g1
```

- `B={t0}`，文本为 `ab`，创建节点 `c0` 在其闭包内。
- `C` 的文本为 `Xab`，目标 `b` 的原字符身份仍然可见。
- D4 的唯一作者为 U1，`g7` 覆盖 MAIN、TEXT，无租期。
- 文档的精确 replay parents 为 `{t0}`。
- witnesses 为 `{g7,c0}`，其中 `c0` 已被覆盖，故 `auth_deps={g7}`。

独立构造得到 277 字节 body，与 B5 的 `e1` 完全相同。

```text
95f490dbeac3e4df362c0880d5918ea9bcafd4ec745f80e2392dcf1e2ccd74ba
```

结果文本为 `Xa`。**向量正确，生成器的验证独立性不足。**

### AC1 → AN3

在已经绑定 P 的假设下：

\[
parents=\varnothing,\qquad
auth\_deps=\max_L(\{g1\}\cup\varnothing)=\{g1\}.
\]

payload Frontier 为空，名称为 `empty`，消息为空。

独立构造得到 222 字节 body，与 B5 的 AN3 完全相同。

```text
099e63150d76da30ac83f0b0321609ab8c2a3b9f789681fc1e52c5ec4786f679
```

**Op 字节正确，真实会话前提不成立，脚本的构造检查也未验证一般规则。**

## 3.4 每条命令的预期结果

下表分开列出实际会话绑定结果与假定已经绑定作者后的业务判断。每条命令独立执行，alias 表初始不含 `draft`，请求 ID 为新值。

| 向量 | 按所列 store 建立真实会话 | 假定作者已经绑定后的业务结论 |
|---|---|---|
| T1 | `AuthorNotBound` | 创建 `new.md`，正确 |
| T2 | `AuthorNotBound` | 创建目录 `notes`，正确 |
| T3 | `AuthorNotBound` | 重命名 c0，保留 ROOT，正确 |
| T4 | `AuthorNotBound` | `NotADirectoryTarget:dst`，正确 |
| T5 | `AuthorNotBound` | m1 移至 TRASH，正确 |
| T6 | `AuthorNotBound` | 与 T5 相同效果、不同请求，正确 |
| T7 | `AuthorNotBound` | `NotTrashedInBase`，正确 |
| C6 | committed | e1，正确 |
| C7 | committed | `a🙂`，正确 |
| AC1 | `AuthorNotBound` | AN3，正确 |
| UN1 | `AuthorNotBound` | `Undo(P,t0)`，正确 |
| RD1 | `AuthorNotBound` | `InvalidRevert`，正确 |
| AL1 | `AuthorNotBound` | 零 op 提交，正确 |
| AL2 | `AuthorNotBound` | `AliasChanged`，正确 |
| AL3 | `AuthorNotBound` | `AliasChanged`，正确 |

几个容易误判的细节：

- **Containment。** `{m1}` 的闭包含 `c0`，所以 T3、T4 不应得到 `NodeNotInBase`。
- **文档基线。** `{t0}` 的闭包含 `c0`，可以是历史读取返回的文档基线。当前树已经有 `m1` 不会自动使该旧基线非法。
- **C7。** D2 使用 `g4`，其 TEXT 能力足够，替换使用单字符的干净左间隙。🙂 为一个 Unicode 标量，UTF-8 为 `f09f9982`。
- **控制命令。** UN1 的目标在基线内，`g1` 具备 `UNDO_OWN`。RD1 的空目标在业务判断中先于授权拒绝。
- **Alias。** CAS 在分支授权之前，但仍在 row 5 的会话检查之后。AL2、AL3 的预期要求每条向量从同一初始状态单独执行。

## 3.5 负例逐项结果

19 条负例的原始字节均已独立重建，存在摘要字段的也已逐一核对。

| 向量 | 独立判断 | 结果 |
|---|---|---|
| N1 | option tag `02` | 正确 |
| N2 | AL1 尾部多一个零字节 | 正确 |
| N3 | 名称声明长度超过剩余字节 | 正确 |
| N4 | base 中 `c0 > t0`，违反严格递增 | 正确 |
| N5 | targets 重复 `t0` | 正确 |
| N6 | `method_version=2`，目录拒绝，原始摘要不同 | 正确 |
| D1 | 仅 author 改为 E | 正确 |
| D2 | 仅 intent 改为 2013 | 正确 |
| D3 | `None` 改为 `Some(MAIN)` | 正确 |
| D4 | 保留 `e + U+0301` | 正确 |
| X1 | node 与 name 均非法，先报 `ReservedNode` | 正确 |
| X2 | TRASH 作为 node | 正确 |
| X3 | 名称含 `/` | 正确 |
| X4 | 名称为 `..` | 正确 |
| X5 | 树名称 256 字节 | 正确 |
| X6 | Anchor 名称为空 | 正确 |
| X7 | 消息 16,385 字节 | 正确 |
| X8 | 保留别名 `main` | 正确 |
| X9 | splice 起点由 1 降至 0 | 正确 |

D4 的实际字节保留了组合字符。若错误地执行 NFC，摘要前缀将变为 `a7831ffe5535c7b1`，与候选值不同。其 Unicode 依据见 [Unicode UAX #15](https://www.unicode.org/reports/tr15/)。

四组均有代表案例。第四组由 RD1 承担，但受 B1 的会话问题影响，当前真实产品路径无法得到预期的 recorded rejection。

## 3.6 勘误逐项核对摘要

| 签署项 | 核对结果 |
|---|---|
| 2 | 十二种方法参数布局正确。负例的阶段描述需收紧 |
| 3(a)–(c) | 一般 trial 顺序及 signer failure 正确，parked 判定不完整，见 B3 |
| 3(d)–(f) | 引用的拒绝顺序、授权及跨 DAG 能力规则正确 |
| 3(g) | 缺 payload 与容量说明，见 B4 |
| 3(h)–(i) | 空 redo、零操作及 Undo 候选规则正确 |
| 4(b) | row 4c 的条件与顺序正确，既有测试适用范围有冲突，见 B5 |
| 5(a)–(d) | e1/e1b、NV1、per-branch replicas、CLI 的 `--merge` 限制均正确 |
| 8 | 算法替换、版本规则和常量延期正确 |
| 12(a) | 集合关系及 ADR 0024 措辞正确 |
| 12(b) | 两个 fingerprint 正确 |
| 12(c) | 核心读取分类正确，版本与分页限定需补齐 |

指定的四处替换也逐行核实过：

- **S2:173、1251** 的状态判定例外正确。
- **S2:1482** 的旧 emptiness 条件正确替换为 `dag_log` 是否存在行。
- **S2:629** 的 `similar` 替换及版本变更门槛正确。

S2:1501 的字段拒绝使用 `-32602`，与 [JSON-RPC 2.0 错误定义](https://www.jsonrpc.org/specification#error_object) 一致。

# 4. 范围、隐私及未覆盖部分

**已验证：**

- 七个候选文件均与 HEAD 逐字节一致。
- 提交仅包含 `docs/` 下七个文件，合计新增 1,220 行、删除 1 行。
- `git diff --check` 通过。
- 候选脚本以 `python3 -B .../gen_vectors.py --check` 运行，成功逐字节复现 JSON。
- 未发现 home path、用户名、邮箱、个人联系方式或私钥材料。向量中的标识和公钥可追溯至 B5 的固定测试数据。

**未覆盖：**

- 工作区内未找到独立的 `01-candidate.diff` 和 `00-spec-2-p5.md` 附件，实际审查使用 Git 提交差异及仓库中的 D56 签署稿。
- 未运行 Cargo、Rust 测试或实际产品会话，未访问 `target/`。
- 未验证后续 P5-1 至 P5-7 的实现、性能或生产环境行为。
- 未修改任何文件。变异实验全部在内存中完成。

**最终裁决仍为 BLOCK。** 独立编码结果足以确认现有字节的正确性，但不足以批准当前整组向量和勘误。优先修复 B1、B2，并补齐 B3–B5 的签署语义，再进行针对性复审。
