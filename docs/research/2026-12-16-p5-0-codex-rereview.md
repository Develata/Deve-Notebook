# P5-0: codex-reviewer's narrow re-review of the fixes

> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Verbatim (`gpt-6.3-astra`, max, read-only, 2026-12-16) of the fixes to P5-0 at `86b438fc2` (diff from `99a9b733e`), limited to the previous review's findings. Verdict: PASS, no blocker; 4 should-fixes, 4 nice-to-haves, 1 needs-verification. Every vector, built op and owner item 6 receipt was reproduced by the reviewer's own encoder.

**PASS / no blocker — 0 BLOCKER，4 SHOULD_FIX，4 NICE_TO_HAVE，1 NEEDS_VERIFICATION。**

上一轮五个阻塞项的核心问题均已消除。独立重编码的 **18 条命令、26 条负例、9 条继承向量、12 个构造出的 Op、6 条 item 6 回执及两个 alias fingerprint** 均与候选字节一致。

仍有四个值得修复的问题。其中最重要的是 `build_undo` 遗漏分支可见性过滤，我已构造出可以实际触发的反例。它不影响本次发布的向量，因此不升级为 BLOCKER。

审查基线为 `main` 的 `86b438fc2bcc11bfe3b29e34471cea0a46b82522`，比较基线为 `99a9b733e`。D56 签署稿与 `306968508` 相比仅签署状态变化。

下文用 `V/` 代指 `docs/research/2026-12-15-p5-vectors/`，用 P5、S1、S2、B5 分别代指对应的工作规范。

## 1. 本轮发现

### SHOULD_FIX

#### R2-S1 · Undo 构造遗漏分支可见性过滤

**SHOULD_FIX — `V/gen_vectors.py:548–562`，对照 P5:334、S2:755–757、890。**

`build_undo` 从 `lg.closure(base)` 中按照作者、intent 和 payload kind 筛选目标，却没有检查目标是否在请求分支可见。

我在内存中重建了以下反例。

- 以 `store_S` 为基础，加入 B5 的 `g2`、`k1`、`r1`。`r1` 撤销 `g2`，因此 K 仍然仅绑定 P。
- 构造 S2:890 的 `MAIN` 操作 `m`，使用 `parents={t0}`、`auth_deps={k1}`，在末尾插入 `M`。
- 提交 `MAIN` 上的 `undo.intent(base={m}, A, a1)`。

实际结果如下。

| 检查 | 结果 |
|---|---|
| `closure_L({m})` | 包含 `k1` |
| `MAIN` 可见的 `(A,a1)` 目标 | 空 |
| 规范要求 | `EmptyUndo` |
| 当前生成器 | 成功构造 317 字节 Undo，`parents={m}`、`auth_deps={gH}` |

同一个输入改到分支 B，`k1` 才是有效目标。

**影响。** 新增的通用构造器可能把本应在签名前拒绝的请求构造成 Op，并给出错误的预期结果。目前 UN1、CX4、CX5 没有触发它。

**最小修复。** 在目标筛选中加入 `branch ∈ {MAIN, request.branch}`，并把上述 MAIN/B 对照加入构造检查。该过滤规则应与 `doc_heads` 共用。

#### R2-S2 · Anchor 容量说明增加了一个不成立的全称断言

**SHOULD_FIX — S2:1491，P5:426，P4b:239–241，B5:113–114、346–352。**

勘误已经正确补回 payload 原样保留及约 16,380 个 head 的说明，但又写道：

> Each concurrent head then appears in both the payload and `auth_deps`

这只在所选 grant 不覆盖这些 head 时成立。

**反例。** 构造具有 ANCHOR 能力的合法 root-signed grant `G`，其 `parents={g1}`、`auth_deps={t0,m1}`。P4b:241 明确指出 `auth_deps=∅` 是 P4b builder 的规则，接收其他合法 Grant 时仍按 B5 判断。

取 `base={t0,m1}`。两个 head 互不覆盖，但均被 `G` 覆盖。实际调用候选构造器得到：

- payload Frontier 为 `{t0,m1}`；
- `auth_deps={G}`；
- body 为 286 字节。

进一步独立编码 16,382 个并发 head，采用 AC2 的名称和空消息，结果如下。

| Grant 与 base 的关系 | Anchor body 字节数 | G9 |
|---|---:|---|
| Grant 与各 head 独立 | 1,048,670 | 超限 |
| Grant 覆盖全部 head | 524,446 | 未超限 |

第二种情形中，Grant 自身的 body 为 524,492 字节，也未超过 G9。

**影响。** 如果后续实现把 16,380 当作固定数量上限，就会错误拒绝可编码的 Anchor。当前 `build_anchor` 的 `max_L` 实现正确。

**最小修复。** 给容量说明补上 grant 不覆盖这些 head 的条件，并明确最终按实际 body 的 G9 检查。保留现有公式及向量。

#### R2-S3 · 版本复用承诺仍遗漏相同过滤条件

**SHOULD_FIX — S2:1499、1143、1152–1155，对照 P5:274。**

本轮已经补齐 `tip`、分页、`A_tip`、空 Anchor、`heads_L` 和 `view.inclusion` 的例外。但是复用承诺只限定了相同方法、scope、分支和追加式历史。

P5:274 还明确要求：

> and the same `grantee`, `name` or document

S2:1143 对 `Scope` 的定义并不包含这些过滤条件。

**反例。** 在新的 `store_S` 中，保持相同的 repository cut `{gH}`，分别读取：

- `identity.grants(frontier({gH}), K)`，返回 `gH`；
- `identity.grants(frontier({gH}), D1)`，返回 `g1`。

两次具有相同方法、scope 和版本，内容显然不同。`anchor.list` 改变名称过滤器也有同样的问题。

**影响。** 客户端若按现有勘误直接实现缓存复用，可能复用错误的查询结果。

**最小修复。** 在复用条件中补入 P5:274 的过滤条件限定，并明确其他影响结果的查询参数保持一致。

#### R2-S4 · 逐项具名测试的对应关系仍未完全补齐

**SHOULD_FIX — S2:1486、1491、1495、1499，对照 P5:132、279、325、419。**

`2-p4b.md:8` 的阶段归属已修正，item 8 的计量和拒绝语义也已修正。但 S2:1486 声称每行都给出了对应向量或测试，实际仍有遗漏。

| 位置 | 尚缺的对应关系 |
|---|---|
| S2:1491，3(h) | RD1 只覆盖空 redo，没有标明 no-op splice 和零操作编辑的测试 |
| S2:1495，5(d) | 明确了 P7 CLI 的责任，没有给出测试场景 |
| S2:1499，12(c) | 仍仅写 `Tests: P5-5's` |

例如，实现者即使完全遗漏空 Anchor 的跨页测试，也无法从最后一行的测试指引直接识别缺口。

**最小修复。** 引用现有 P5:279 的具体场景，如 `AN3` 空视图、`A2.parents={AN3}`、跨页追加与 rebuild，以及 P5:325 的 no-op splice 场景。无需增加新的规范设计。

### NICE_TO_HAVE

#### R2-N1 · Anchor 的多字节长度变异仍能通过

**NICE_TO_HAVE — `V/gen_vectors.py:324–328,1002–1024`。**

当前 validator 按 UTF-8 字节计量，实际实现正确。但以下两个独立变异均使完整 `--check` 返回 0。

| 变异 | 当前测试结果 |
|---|---|
| Anchor name 改用 `len(v)` | 通过 |
| Anchor message 改用 `len(v)` | 通过 |

X14 只保护树名称的字节计量。

**反例。** `"é" × 128` 是 256 字节，`"é" × 8193` 是 16,386 字节。两者均应拒绝，按标量数检查却会放行。

**最小修复。** 增加这两个 Anchor 负例。合法边界可分别采用 `"é" × 127 + "x"`、`"é" × 8192`。

#### R2-N2 · 对 decoder 的交叉检查仍有两个盲点

**NICE_TO_HAVE — `V/gen_vectors.py:710–724,980–985`。**

我验证了两个变异均能通过 `--check`。

- decoder 对 `whole` 输入永远返回空正文；
- 对名称为 `a/b` 的参数负例，decoder 返回错误的方法名，但保持 typed args 不变。

前者源于 C5 只参与继承字节比较，后者源于 `refused()` 丢弃了 decoder 返回的 header。

**影响。** 当前发布字节正确，但检查不能覆盖这两种 decoder 回归。

**最小修复。** 对 C1–C5 也执行 typed round-trip，并让 `refused()` 仿照 `put()` 比较 repo、method、author 和 args。

#### R2-N3 · AC2 的依赖名称数组与 wire 顺序不同

**NICE_TO_HAVE — `V/gen_vectors.py:571–575,727–736`，`V/vectors.json:67–74`。**

AC2 发布的名称数组为 `["gH","t0"]`。其实际 OpId 顺序为：

```text
t0  0aac3d8f…
gH  176cb959…
```

body 在偏移 172、204 处依次编码 `t0`、`gH`，完全符合 B5 §A.1。名称数组使用了字符串排序。

**影响。** 将来直接按 JSON 数组顺序恢复依赖的测试可能得到非规范编码。

**最小修复。** 名称数组也按对应原始 OpId 排序，或者明确注明该数组仅描述无序集合。无需改变任何 body 或 OpId。

#### R2-N4 · `store_S` 部分授权预期仍是手写结论

**NICE_TO_HAVE — `V/gen_vectors.py:619–644,747–755,766–782,845–850`。**

在内存生成模式下，我分别移除了 `gH` 的 TREE 能力、将 proposals 从 any 改成 none。两个变异都通过了内部检查。

第一种情况应导致成功的树命令无法签名，第二种情况应导致 AL1 无法获得分支 B 的授权。现有生成器仍会写出原来的成功描述。

已提交 JSON 的 `--check` 可以识别这类变更。

**最小修复。** 在 `store_S` 初始化后增加两项独立检查，确认 TREE 能力及对 B 的 alias 授权成立。无需为此实现完整的树命令 oracle。

### NEEDS_VERIFICATION

#### R2-V1 · Alias 的其他名称限制仍缺少规范依据

**NEEDS_VERIFICATION — P5:122，S2:1204–1217，`V/README.md:208`。**

S2 §6.3 只明确规定 `main` 的 `AliasReserved`。P5 为其他非法名称提供了 `InvalidName` 映射，却没有定义对应的非法名称谓词。

空串、斜杠、NUL、256 字节名称均无法从该条款独立推出拒绝结论。

**最小修复。** P5-0 可以维持当前处理。若 P5-6 要增加额外拒绝条件，应明确引用已有约束或取得规范决定，避免直接套用树名称的 G9。

## 2. 上轮 13 项逐项裁决

| 上轮 | 结论 | 本轮证据 |
|---|---|---|
| B1 | **RESOLVED** | `gH` 编码正确，K 的有效作者集合恰为 `{P}`，NB1 保留旧 D1 反例。 |
| B2 | **RESOLVED** | 独立复算六条 item 6 回执，完整记录、分块和指纹全部吻合。 |
| B3 | **RESOLVED** | S2:1491 补齐非空未满足依赖、全称条件、无 occurrence admitted、递归解释、逐 occurrence 结果及缺陷处理。 |
| B4 | **PARTIALLY** | payload、`max_L` 和约 16,380 的说明已补回。新增的无条件容量解释仍需限定，见 R2-S2。 |
| B5 | **RESOLVED** | S2:1492 明确覆盖 182–183、509、513，产品路径改用有依赖的 Grant。 |
| S1 | **RESOLVED** | C6、AC1、AC2 和 CX1–CX5 均从 typed input 构造，分别删除两类 witness 覆盖规则都会失败。新 Undo 分支问题另见 R2-S1。 |
| S2 | **PARTIALLY** | X10–X15、N7 和 C8 补齐主要缺口。多字节 Anchor 边界仍缺，见 R2-N1。 |
| S3 | **RESOLVED** | `bad()` 比较独立声明的原因，`refused()` 实际运行 validator，`put()` 逐字段比较 typed input。 |
| S4 | **PARTIALLY** | 上轮列出的读取和分页限制均已补齐，复用承诺还缺同一过滤条件。 |
| S5 | **PARTIALLY** | P4b、`W`、`whole` 和 encoder/decoder 职责正确，部分具名测试仍未落实。 |
| S6 | **RESOLVED** | 三种优化模式均拒跑，两个新增脚本的 AST 均无 `Assert` 节点。 |
| N1 | **RESOLVED** | docstring 已修正，T1 和 T2 共用 intent 2001，仅方法及名称不同。 |
| N2 | **RESOLVED** | S2:1488–1500 表格连续，每行保持两列。符合 [GFM 表格规范](https://github.github.com/gfm/#tables-extension-)。 |

**B4 仍为 PARTIALLY 的原因是本轮新增的解释性断言。** 上轮阻塞的 payload 语义已经解决，当前构造算法和既有向量均正确。

## 3. 五个开放问题的裁决

### 1. `aX` 使用 `--merge` 和 `0x0004`

**PASS。**

P5:159–161 要求覆盖 Undo 恢复旧字符的历史以及正确的 full-order 范围，没有指定必须拒绝该请求。S1:205、219–225 明确允许使用 `--merge` 成功回执记录这些范围。

独立推导得到：

- `X` 恢复可见，属于新字符；
- `b` 隐藏，产生 `[1,2)`；
- `X` 位于内部 gap 1，产生 `[1,1)`。

两个范围都是 `RunBroken`。`detail_bytes=34`。

另需保留 P5:159 的优化许可。同一 Insert 的 offset 已足以判断顺序时，实际实现可以省略查询调用。

### 2. 共享锚点案例应为两个还是三个 hunk

**PASS，当前完整顺序应为三个。**

S1:219–226 明确要求每个失败范围对应一个 hunk。P5:432 又明确决定保留 S1 已签规则。

原始反例 `docs/research/2026-12-15-p5-spec-r2-codex-rereview.md:92` 指定 `X` 位于 `b,c` 之间，与候选一致。

| Splice | 失败范围 | 原因 |
|---|---|---|
| 0 | `[1,1)` | `GapBroken`，邻居 b 已隐藏 |
| 1 | `[1,2)` | `RunBroken`，目标 b 已隐藏 |
| 1 | `[2,2)` | `RunBroken`，内部 gap 含 X |

三个 hunk 均以 `a,c` 为锚点，只有第一个包含 `X`。

P5:342 的 “two hunks sharing anchors” 对这个完整顺序而言计数不准确。我另外计算了一个对照。

| 完整顺序，括号表示隐藏 | 可见 C | hunk 数 | detail_bytes |
|---|---|---:|---:|
| `a(b)Xc` | `aXc` | 3 | 1,108 |
| `aX(b)c` | `aXc` | 2 | 875 |

因此不能仅凭可见字符串决定 hunk 数量。可以保留当前向量，并在测试说明中明确完整顺序。

### 3. 第三个 hunk 的 `missing` 是否应包含 b

**PASS，必须包含。**

S1:677 的 U11/D3/F2 勘误明确规定，gap range 的两个 B 邻居中已不可见的字符都要列入 `missing`。该规则按范围形状判断，没有排除 reason 为 `RunBroken` 的内部 gap。

第三个 hunk 是 `[2,2)`，两侧为 `b,c`，其中 b 已隐藏。

独立计算的两种编码结果如下。

| 处理 | detail_bytes | 指纹前缀 |
|---|---:|---|
| 三个 hunk 均列出 b | **1,108** | `3b4cacc85e1915b8` |
| 第三个 hunk 遗漏 b | 994 | `133da21e115e4a5e` |

正确长度可以直接分解为：

\[
256+17+2(12)+3(119)+3(114)+2(56)=1108.
\]

S1:244、250、683 也明确支持按 hunk 重复计入同一个 missing 字符。`intruding_C` 的首次归属规则不能应用于 `missing`。

### 4. README 的三个解释

| 项目 | 裁决 | 规范依据 |
|---|---|---|
| (a) 文档 heads 按 replay past 计算 | **PASS** | S2:608–613、620–621、894。实际计算 `{e1}` 的文档 heads 为 `{e1,tX}`，而 `max_L({e1,tX})={e1}`。 |
| (b) Replace 的 Insert 使用左 gap | **PASS，限 C7 的条件** | S2:639–644。单字符替换优先使用干净的左 gap。C7 的 B、C 文档状态相同，位置 1 正确。多字符替换和左 gap 被污染的情况适用其他规则。 |
| (c) I6-6 的 Frontiers 沿用 X1 模式 | **PASS** | S2:857，S1:206。取并发文本 heads `{x,d}`，两者均覆盖创建节点 m，因此 `C=text_heads_C={x,d}`、`tree_heads_C={m}`。 |

### 5. Alias 除 `main` 外不增加名称限制

**PASS，限 P5-0。**

S2:1214 唯一明确的名称保留规则是 `main`。S1:687 规定 alias key 的存储编码，也没有增加名称合法性限制。

候选明确记录未决边界的处理可以接受。额外拒绝谓词仍属于 R2-V1。

## 4. 独立重编码结果

独立编码器全部在内存运行，未导入候选生成器或 S1 的编码函数。输入使用规范规定的字段、公开测试种子和固定 fixture label。比较覆盖完整字节和完整 32 字节摘要。

SHA-256 的外部依据为 [NIST FIPS 180-4](https://csrc.nist.gov/pubs/fips/180-4/upd1/final)，Ed25519 的依据为 [RFC 8032 §5.1](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1)，验签额外遵循 B5 §A.5。

### 4.1 `gH`

从 B5 §F 的固定种子独立派生六个公钥及 R1，重新计算 18 个 B5 OpId，并复算原有签名，全部匹配。

`gH` 的独立编码结果为：

| 字段 | 结果 |
|---|---|
| 固定 envelope | 140 字节 |
| `parents={g1}` | 32 字节增量 |
| Grant payload | 96 字节 |
| **body** | **268 字节，与候选逐字节相同** |
| caps | `0x001f` |
| 作者 | P，唯一 |
| signer | R |
| grantee | K |

完整 OpId：

```text
176cb959c071d0b67fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a
```

`V/vectors.json:1131` 的 `signature` 实际为 `null`，符合 README 对签名责任的说明。我额外使用 B5 的公开测试根种子在内存中完成了该 body 的签名及验证，确认它可构成有效签名帧。

### 4.2 全部命令

以下展示独立计算的 SHA-256 前 16 位。完整请求和摘要均一致。

| 向量 | 请求字节数 | 独立摘要前缀 | 相对旧候选 |
|---|---:|---|---|
| T1 | 193 | `8773b5836f650456` | 不变 |
| T2 | 192 | `815c1e7dcd2b04c6` | **改变** |
| T3 | 198 | `203ac7f1f0bc84e8` | 不变 |
| T4 | 214 | `6d4743430a7b7580` | 不变 |
| T5 | 184 | `ebadfae0a417986c` | 不变 |
| T6 | 214 | `315e479cde2ded44` | 不变 |
| T7 | 217 | `5a0b4e3e98ff1a8c` | 不变 |
| C6 | 199 | `3ea2133caeb39c81` | 不变 |
| C7 | 203 | `e8778a668e9666e1` | 不变 |
| C8 | 200 | `a79d4b1d7d54d484` | 新增 |
| AC1 | 135 | `05dbfcbb7ce54eb8` | 不变 |
| AC2 | 167 | `cf9b46e8abae7f8f` | 新增 |
| UN1 | 200 | `0722b7348edb507a` | 不变 |
| RD1 | 153 | `867fd8eda782b546` | 不变 |
| AL1 | 131 | `420214f84b47d033` | 不变 |
| AL2 | 147 | `9361682f13807b08` | 不变 |
| AL3 | 133 | `fbed1f14409bc667` | 不变 |
| NB1 | 193 | `1ff7173e20fb48b9` | 新增 |

AC1 的请求摘要保持不变是正确的。P5:98 明确排除 creating key、chosen grant 和 signatures，这些变化影响 built op。

T2 的完整新摘要为：

```text
815c1e7dcd2b04c6e32c4f95d0d16bf478fc02475cd5d4d800f63719151552fe
```

### 4.3 构造出的 Op

| 向量 | body 字节数 | `parents` | `auth_deps` | 独立 OpId 前缀 |
|---|---:|---|---|---|
| AC1 | 222 | ∅ | gH | `970d0d11a93c36a0` |
| AC2 | 286 | ∅ | gH、t0 | `ccb88ccad38264bb` |
| C6 | 277 | t0 | g7 | `95f490dbeac3e4df` |
| C7 Delete | 277 | t0 | g4 | `4dce2de9a0ac0f60` |
| C7 Insert | 281 | t0 | g4 | `bd41b9bbf78969e0` |
| C8 | 278 | t0 | g4 | `7f26fe8c093f2a37` |
| UN1 | 317 | t0 | gH | `25482bfee64630f1` |
| CX1 | 222 | ∅ | g1 | `099e63150d76da30` |
| CX2 | 247 | ∅ | c0 | `0aac3d8f8b127b8b` |
| CX3 | 254 | ∅ | t0 | `969f0929e377f383` |
| CX4 | 285 | t0 | ∅ | `57d350a5f7424fa3` |
| CX5 | 285 | k1 | ∅ | `4dd6ba49c3bf8bfc` |

AC1、AC2 的完整 OpId 分别为：

```text
970d0d11a93c36a05844d81b986042ec026b0ba5392ed1c15fbcf7dfe97da3d0
ccb88ccad38264bb048470df23d2162d32682ebfc654b2b312620243beee2078
```

**12/12 完整 body、长度及 OpId 一致。** CX1、CX2、CX4、CX5 分别重建了 AN3、t0、uP、uA。

### 4.4 Owner item 6

独立计算 full-order 范围，再根据 S1:164–206、219–239、670、677、680 编码 `requests`、`request_chunks` 及 fingerprint。

| 案例 | 独立推导的范围 | 查询 slot 数 | detail_bytes | 独立指纹前缀 |
|---|---|---:|---:|---|
| I6-1，X2 | `[2,2)` `[2,3)` | 1 | 34 | `2930633821454dfe` |
| I6-2，C₀ | `[2,3)` | 0 | 21 | `a6c25913ec3b1118` |
| I6-3，镜像 | `[2,3)` `[3,3)` | 1 | 34 | `433d01350e28c5f4` |
| I6-4，aX | `[1,1)` `[1,2)` | 1，可省略 | 34 | `aad7f57b6cb60010` |
| I6-5，共享 slot | `0:[1,3)` `1:[3,5)` `1:[4,4)` | 1 | 47 | `14003274cfc5e174` |
| I6-6，共享锚点 | `0:[1,1)` `1:[1,2)` `1:[2,2)` | 1 | 1,108 | `3b4cacc85e1915b8` |

六条均完全一致，包括记录键、记录值、每个分块键值、detail 和 fingerprint 输入长度。

I6-1 另与 S1 已发布的 X2 直接逐字节比较，通过。S1 原有 19 条存储向量没有修改。

### 4.5 新增负例

| 向量 | 字节数 | 独立摘要前缀 | 独立判断 |
|---|---:|---|---|
| N7 | 202 | `1d84bd59e3a6ded0` | invalid UTF-8 |
| X10 | 187 | `d933d29e895103d9` | 空树名称 |
| X11 | 188 | `a8bb714495101796` | `.` |
| X12 | 191 | `1abaff7998094dfb` | 树名称包含 NUL |
| X13 | 386 | `524e0ebe82a10903` | Anchor 名称 256 字节 |
| X14 | 443 | `acce895143328456` | 树名称 256 字节、128 标量 |
| X15 | 212 | `3170ca9754bad0f3` | `SplicesOutOfOrder` |

N7 的摘要是本次独立计算的附加数据，候选只发布原始字节和 decoder 原因。

`ED A0 80` 确实非法。`ED` 开头的三字节 UTF-8 序列，其第二字节必须在 `80–9F`，见 [RFC 3629 §4](https://www.rfc-editor.org/rfc/rfc3629.html#section-4)。JSON 转义形式的孤立代理项应按 S2:950 在 P6 拒绝，这与二进制 UTF-8 检查是两个测试层次，参见 [RFC 8259 §8.2](https://www.rfc-editor.org/rfc/rfc8259.html#section-8.2)。

其余 19 条既有负例的原始请求字节均未变化。继承的 C1–C5、E1–E4 和 F1、F2 也全部独立复算通过。

## 5. `store_S` 逐向量语义

以下结论依据 S2 §1.2、§1.5、§2、§6.3 和 P5 的签署规则推导。每条向量单独从初始状态执行，使用新的请求 ID。

`store_S` 的 `gH` 是 K 唯一的已 admitted、未撤销 Grant，作者集合为 `{P}`，无租期，覆盖 MAIN、全部 proposal 和五种能力。因此 row 5 的会话检查成立。

| 向量 | 正确预期 | 裁决 |
|---|---|---|
| T1 | 创建 `new.md`，返回创建节点 ID | PASS |
| T2 | 创建目录 `notes` | PASS |
| T3 | 重命名 c0，保留 ROOT | PASS |
| T4 | `NotADirectoryTarget:dst`，记录 | PASS |
| T5 | m1 移至 TRASH，保留 `a.md` | PASS |
| T6 | 与 T5 同一操作效果，独立请求摘要 | PASS |
| T7 | `NotTrashedInBase`，记录 | PASS |
| AC1 | 空 Frontier Anchor，依赖 gH | PASS |
| AC2 | Frontier `{t0}`，依赖 `{gH,t0}` | PASS |
| UN1 | `Undo(P,t0)`，`visible_changed=true` | PASS |
| RD1 | `InvalidRevert`，row 8，记录 | PASS |
| AL1 | 新建 `draft → B`，零 op 提交 | PASS |
| AL2 | `AliasChanged`，记录 | PASS |
| AL3 | `AliasChanged`，记录 | PASS |

其中 T5/T6 的请求不同，但我独立推导的 Move body 相同，OpId 前缀均为 `6a8e07bcc71cb490`，符合 S2:789。

另外四条会话向量也成立。

| 向量 | 会话 | 结果 |
|---|---|---|
| NB1 | D1，作者集合 `{E,P}` | `AuthorNotBound`，row 5，不记录 |
| C6 | D4/U1/g7 | 提交 e1，文本 `Xa` |
| C7 | D2/P/g4 | 提交 Delete、Insert，文本 `a🙂` |
| C8 | D2/P/g4 | 提交 Insert，文本 `ab\u0000` |

本次所有已发布命令的预期结果均成立。

## 6. S6、变异检查与其他回归

### 优化模式

实际运行 Python 3.13.18：

| 命令模式 | 退出码 | 结果 |
|---|---:|---|
| `python3 -B …/gen_vectors.py --check` | 0 | 两份 JSON 逐字节复现 |
| `python3 -B -O …/gen_vectors.py --check` | 1 | 明确拒跑 |
| `python3 -B -OO …/gen_vectors.py --check` | 1 | 明确拒跑 |
| `PYTHONOPTIMIZE=1 python3 -B … --check` | 1 | 明确拒跑 |

AST 检查结果为 `gen_vectors.py` 和 `item6.py` 各有 **0 个 `Assert` 节点**。导入的 S1 原生成器仍有 85 个，因此入口的拒跑保护有实际意义。

额外在内存中同时关闭入口保护、启用 `-O`、改错 Delete 的位置，仍由显式 `CheckFailed` 检出。

Python 优化模式的行为可核对[官方解释器选项文档](https://docs.python.org/3.13/using/cmdline.html#cmdoption-O)。

### 负控制

README:180–199 列出的 20 类代码变异，我分别以检查模式及内存生成模式执行，共 40 次，全部被预期检查拦截。

关键结果包括：

- 删除 parent 覆盖计算，C7 构造变为 309 字节，失败。
- 删除 witness 间覆盖，CX2 构造变为 279 字节，失败。
- 将新字符统一定位到 slot 左侧，镜像失败。
- 对没有新字符的 slot 也调用查询，C₀ 失败。
- 每个 hunk 重复列出 X，I6-6 失败。
- 将 X5 改为合法的 255 字节，validator 失败。
- 改错 N1 的 decoder 原因，失败。
- 将 Undo target intent 写死为 t0，CX5 失败。
- 分别模拟两份 JSON 的内容改变，`--check` 均返回 1。

本轮额外发现的漏检变异已列在第 1 节。

### 其他文件

- **P4b:4–8** 的产品入口、应用层切换和永久记录归属正确。
- **ADR 0024:76–79** 的 `committed_after` 仍是集合关系，与修订后 S2:1497 一致。
- **S2:1496** 的 `W` 计量、每单位前检查、常量冻结前 `whole` 返回未记录的 `InvalidParams` 均符合 P5:301、320、323。
- 指定范围的 `git diff --check` 返回 0。

## 7. 未覆盖范围

- 未运行 Cargo、Rust 测试、真实产品会话或 redb settlement。
- 未验证 P5-1 至 P5-7 的实际实现及资源表现。
- item 6 验证覆盖给定完整字符顺序到回执字节的推导，未运行真实 FugueMax/EgWalker 重放或随机差分测试。
- 容量反例验证了独立编码字节数及相关有效性条件，未实际向 ledger 提交 16,382 个并发操作。
- 未重新审查上一轮范围之外的 P5 架构和其他历史问题。

全程只读。生成模式的变异实验使用内存输出，没有写入仓库或临时目录，没有访问任何 `target/`，也没有修改工作树。

**最终裁决为 PASS / no blocker。** 建议优先修复 Undo 分支过滤和两处过宽的契约说明。现有命令摘要及 item 6 的六条回执均可保留。
