> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. `codex-reviewer` (gpt-6.3-astra, max, read-only) on Claude's test `views_anchor_tip_v2_width` (`161dd14d9`) and its binding to `engine_anchor_tip_concurrent`, requested after the P5-5 merge. PASS, no blocker; the construction (32,763 mutually concurrent maximal anchors, `g1` excluded) and the binding hold. Its SHOULD_FIX 1-3 and the NICE_TO_HAVE are fixed forward in the commit that adds this record: paging is forced (every page 1 to 1,000 rows, a progress bound, 33 pages), the returned version is reused page by page, `g2` and an anchor on branch B join the version but not the MAIN listing, and each row's payload is checked. Claude's controls on that commit, each caught in release: no page limit, a reused Frontier re-read as tip, the branch filter ignored. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

**PASS / no blocker。** 在 `main@160778b7d` 上，测试构造成立，32,763 个初始锚点确实互不支配，矩阵绑定也正确。不过，有 **3 项 SHOULD_FIX**。其中最值得修的是分页可能被完全绕过，以及 Frontier 复用只验证了第一页。

本次审查以仓库为准。已核对 `161dd14d9` 的实际 diff、相关源码和规格，未修改文件。

## 一、审查发现

### SHOULD_FIX 1 — 测试可以在完全没有分页时通过

**位置与证据** — `crates/deve-core/tests/views/reads.rs:671–693`，`crates/deve-core/src/read.rs:897–914`，`docs/acceptance/flows.toml:642–657`。

**失效机制** — 将 `repository_page` 中的分页上限判断删除，使一次调用直接返回全部匹配结果。

- 第一页返回 32,763 项，`next = None`。
- `late` 仍然正常提交。
- 第 680 行的循环执行零次。
- 总长度、集合相等以及复用首页的断言全部通过。

还存在另一种漏检。让最后一个非空页错误地返回一个额外游标，随后返回空页，现有断言仍可通过。

**影响** — `engine_anchor_tip_concurrent` 明确承诺 `across pages`，但绑定测试没有强制实际发生分页。忽略游标而反复返回第一页的实现则可能持续循环，直到超时或耗尽资源。

**最小修复** — 断言 `first.next.is_some()`，对每页检查 `1 <= items.len() <= page.get()`，并在循环内检查累计数量和进度。无需把恰好 33 页写成额外的公共契约。

### SHOULD_FIX 2 — Frontier 复用可以返回错误版本和错误后续页

**位置与证据** — `reads.rs:690–693`，`version.rs:102–114`，`docs/work/2-p5.md:269–274,279`。

**失效机制** — 将 `repository_version` 的显式 Frontier 分支错误地改为重新读取当前 tip：

```rust
At::Frontier(_) => Ok(repository_heads(cut, None, governance_only)?),
```

我按照仓库内的编码格式、B5 向量以及 SHA-256 定义，在内存中独立复算了这些 ID。`late` 的实际 ID 是：

```text
d7fb7a5ccec1ff5d3a163d1d192dd339efb92fd3e7f9de22d5672811b20cfd48
```

所有锚点的 ledger height 都是 1。按照当前 `(height, OpId)` 顺序，加入 `late` 后，它排在第 **27,619** 位，即每页 1,000 项时的第 28 页第 619 项。

因此上述修改会使复用结果的版本多一个 `late`，但第一页的 1,000 项完全相同。第 693 行仍然通过。复用调用错误地返回 `next = None` 也不会被发现。

**影响** — 无法证明宽 Frontier 的重用具有相同版本、分页内容和终止位置。规格中的复用承诺具有实际意义，但该承诺另有小规模测试及独立矩阵行覆盖，因此不判为 blocker。

**最小修复** — 使用 `first.version.clone()` 发起复用，逐页比较两次读取的 `Page`，直到双方同时结束。可以同步推进两条游标，避免保存几十份宽 Frontier。

### SHOULD_FIX 3 — 最大 Repository op 和匹配过滤的判别样本不足

**位置与证据** — `reads.rs:663–672`，`version.rs:240–261`，`read.rs:623–631`，`docs/work/2-p5.md:269–271`。

**失效机制** — 当前样本满足一个特殊等式：

\[
A_{\mathrm{tip}}
=\{\text{所有 Anchor 的 ID}\}
=\{\text{所有匹配 MAIN 的 Anchor 的 ID}\}.
\]

以下错误实现都能通过该测试：

1. 计算 `A_tip` 时只收集 `AdmittedKind::Anchor`。
2. 计算 `A_tip` 时提前按请求分支过滤。
3. 列表完全忽略 `op.branch == branch`。
4. 列表只读取 Frontier 的直接成员，跳过其因果闭包。

**影响** — 第一项、第二项直接削弱 “every maximal repository op” 的保证。第三项违反匹配过滤规则。第四项会遗漏被支配的锚点，已有旧测试覆盖该情况。

**最小修复** — 保留现有 32,763 个 MAIN 锚点，额外提交两个干扰项：

- `g2`，独立的 Repository-target Grant，见 `crates/deve-ledger/tests/common/fixtures.rs:248–269`。
- 一个由 `g1` 授权的 B 分支锚点。

版本应包含这两项，MAIN 的列表仍应恰好包含原来的 32,763 项。分别构造 `expected_version` 和 `expected_listed` 即可。

### NICE_TO_HAVE — ID 正确仍可能掩盖 payload 错误

**位置与证据** — `reads.rs:678–689`，`read.rs:227–231,624–629`，`docs/work/2-s2.md:1153`。

**失效机制** — 保留正确 ID，返回错误的 `anchor.name`、`message` 或 `frontier`。例如统一清空名称。原读取与复用读取采用同一错误实现，现有断言仍能通过。

**影响** — ID 枚举仍然正确，但用户收到的锚点内容错误。该问题超出了本行最狭义的数量和成员覆盖要求。

**最小修复** — 根据原始 `Signed` 建立 ID 到期望 payload 的映射，逐行核对 `AnchorRow`。

### NEEDS_VERIFICATION — 当前本机缺少可复核的 heavy 执行报告

**位置与证据** — `docs/work/2-p5.md:549–559`，`docs/acceptance/README.md:235–251`，`tools/acceptance/src/ledger.rs:66–82`。

本机 `.git/deve/acceptance-ledger/engine_anchor_tip_concurrent/` 下有四份记录，其引用的 `report.xml` 均已不存在。最新记录 `a4b98864…` 的来源是 `0084518e0`，`dirty=true`。

**失效机制** — 验收工具要求所引用的报告实际存在。缺失报告的记录不能构成有效的缓存命中。

**影响** — 无法独立复核文档所述的 3.3 秒 release 通过记录。这不证明历史运行失败，也不影响绑定本身的正确性。

**最小修复** — 下次允许 release 负载时，对该行执行 `check --no-reuse --row engine_anchor_tip_concurrent`，保留新报告。本次遵守只读及负载限制，未执行。

## 二、构造是否成立

**成立。** 逐项核查结果如下。

| 检查项 | 实际结果与证据 |
|---|---|
| 数量 | `reads.rs:660–669` 使用 `0..32_763`，分为 31 批 1,024 项和最后一批 1,019 项。 |
| 来源 | `views/main.rs:193–210` 克隆 `AN3`。其原始定义在 `deve-ledger/tests/common/fixtures.rs:1156–1174`，目标为 Repository，签名者 D1，作者 P，授权为 `g1`。 |
| 分支 | 全部显式赋值 `MAIN`。 |
| parents | 全部为空。 |
| auth_deps | 全部为 `{g1}`。清空依赖的特殊分支要求 `parents` 包含 `AN3`，此处不会触发。 |
| payload | 空 Frontier，名称分别为 `anchor-100000` 至 `anchor-132762`。 |
| intent | `IntentId::from_u64` 将完整的 64 位整数写入末八字节，见 `deve-model/src/id.rs:125–137`。本区间无截断、重复或溢出。 |
| admission | `views/main.rs:72–99` 同时断言全部消费以及每项 `Response::New(State::Admitted)`。 |

`g1` 授予 D1 在 MAIN 上以 P 身份执行 Anchor 的权限。可核对 `fixtures.rs:220–245`、`deve-ledger/src/authz.rs:55–59,105–140`。真实存储路径经过 `store/engine.rs:170–217,239–247,364–365`，重复 ID 会返回 `Duplicate`，无法满足 `admit` 的断言。

### ID 碰撞

`deve-ledger/src/encode.rs:29–49,120–124` 将 intent 和名称均写入正文。`deve-ledger/src/hash.rs:39–44` 定义：

\[
\operatorname{OpId}(b)=\operatorname{SHA256}(\mathrm{TAG\_OP\_ID}\Vert b).
\]

不同正文不能从数学上推出哈希绝无碰撞。不过，对本次有限样本，我已独立复算并验证：

- 初始 32,763 个 ID 有 **32,763 个不同值**。
- 加上 `g1` 和 `late` 后有 **32,765 个不同值**。
- 复算前已用 B5 的 `AN3` 正文和 ID 校验编码。

因此这个具体样本不存在 ID 碰撞。

### Ledger order 与 `g1`

`deve-ledger/src/state.rs:319–334` 明确定义 `ledger_past` 沿 `parents ∪ auth_deps` 取传递闭包。实际磁盘索引在 `store/reach/disk.rs:240–267` 中也区分 L 和 R，只有 L 包含 `auth_deps`。

令初始锚点为 \(a_i\)。则

\[
\operatorname{past}_L(a_i)=\{g1\},\qquad
\operatorname{past}_L(g1)=\varnothing.
\]

故任意 \(i\ne j\)，\(a_i,a_j\) 在 L 下不可比较，而 \(g1<_L a_i\)。所有初始锚点均为极大元，`g1` 被排除。分批提交和到达顺序不会增加因果边。

引擎实际通过 `version.rs:240–261` 收集 Repository history，再经 `store/reader.rs:243–247` 和 `store/command_cut.rs:392–421` 求 L 极大元。

**一个有利的区别** — `docs/work/2-p4b.md:223` 的原始 V2 使用 `parents={g}`，其读法 (a)、(b) 恰好得到相同结果。本测试采用 V2 的宽度，将授权边放入 `auth_deps`，反而能够区分这两种读法。测试名称和注释准确。

## 三、分页断言与变异判别力

`Frontier` 是 `BTreeSet<OpId>` 的封装，见 `deve-model/src/frontier.rs:12–13,48–51`。其集合语义会消除重复并忽略输入顺序，与 [Rust 标准库 BTreeSet 定义](https://doc.rust-lang.org/std/collections/struct.BTreeSet.html) 一致。

令 \(E\) 为期望集合，\(L\) 为所有返回 ID 拼接而成的序列。第 673–674 行已经建立 \(|E|=32763\)，第 688–689 行共同建立

\[
|L|=32763,\qquad \operatorname{set}(L)=E.
\]

**这足以证明，在正常终止的此次遍历中，每个期望 ID 恰好出现一次。** 单独的长度检查或集合检查均不足。二者联合能够排除重复补偿遗漏，也能排除 `late` 替换某个正常锚点。

以下是实际源码变异的判别结果。我还用复算出的 ID 在内存中模拟了分页和断言，未改动 Rust 源码。

| 引擎变异 | 本测试结果 | 判别依据或影响 |
|---|---|---|
| `maximal_l` 改用 R 索引，只沿 parents | **捕获** | 多出 `g1`，版本长度 32,764，第 673 行失败。 |
| 错误使用治理头读法 (c) | **捕获** | 只剩 `g1`，第 673 行失败。 |
| 丢弃一个极大锚点并补入其他 ID | **捕获** | 数量可能相等，第 674 行集合不同。 |
| `page_version` 每页重新读取 `At::Tip` | **捕获** | `late` 成为新极大元，第 684 行失败。 |
| 保持旧版本标签，实际遍历最新 history 且跳过闭包过滤 | **捕获** | `late` 排在第 28 页，最终多一项，第 688 行失败。 |
| 漏一行、提前终止、游标跨过一行 | **捕获** | 第 688 行长度不足。 |
| 游标改成 inclusive，重复边界行 | **捕获** | 正常终止时第 688 行长度超出。 |
| 用重复行或 `late` 替换遗漏行 | **捕获** | 第 689 行集合不同。 |
| 游标每次重置到首页 | **可能不终止** | 第 680 行没有进度保护。 |
| 忽略 limit，一页返回全部 | **漏检** | 见 SHOULD_FIX 1，直接涉及本行分页承诺。 |
| 显式 Frontier 重新解析到 tip | **漏检** | 见 SHOULD_FIX 2，违反复用承诺。 |
| 只选 Anchor 作为版本候选、忽略 branch | **漏检** | 见 SHOULD_FIX 3，违反一般的版本或过滤规则。 |
| 只列 Frontier 直接成员 | **漏检** | 本样本所有锚点都是头。旧测试第 640–646 行能捕获。 |
| 忽略 name 过滤 | **漏检** | 所有调用传 `None`，影响带名称的查询。 |
| 调换续页内的行序 | **漏检** | 成员和数量仍正确。该行没有单独规定排序，不能据此判 blocker。 |

因此，`late` 是有效的负对照。当前测试确实检查了实际取得的每一个续页的版本，但没有证明一定取得了续页，也没有完整验证显式 Frontier 的重用。

## 四、矩阵绑定

**绑定正确，无需修改 `flows.toml`。**

| 项目 | 核查结论 |
|---|---|
| `heavy = true` | 正确。`reads.rs:657–659` 有 `#[test]` 和 `#[ignore]`。验收工具 `nextest.rs:34–36` 传入 `--release --run-ignored all`。 |
| binary | `deve-core::views` 正确。`crates/deve-core/Cargo.toml:25–27` 显式声明 `views` 集成测试目标。 |
| test | `reads::views_anchor_tip_v2_width` 正确。`views/main.rs:8` 引入 `mod reads`，debug 列表也实际发现该名称。 |
| features | `["deve-core/testkit"]` 正确。`views/main.rs:2` 对整个测试目标设置 feature gate，`Cargo.toml:17–18` 向下启用 ledger testkit。 |
| inputs | 正确。`vectors.json` 是编译期输入，详见下文。 |
| lane | `pr` 正确。README 第 33–47、168–176 行允许 heavy 自动化测试绑定到 PR lane。 |
| spec / quote | 标题和引用文字均在 `2-p5.md` 中唯一出现，且位于对应章节。 |
| 旧 test key | 仍然存在，并有三处绑定。 |

外部规则已对照 [nextest Binary ID 官方定义](https://nexte.st/docs/glossary/#binary-id)、[nextest ignored 测试执行选项](https://nexte.st/docs/running/)、[Rust 测试属性规范](https://doc.rust-lang.org/reference/attributes/testing.html) 以及 [Cargo features 文档](https://doc.rust-lang.org/cargo/reference/features.html)。

### `vectors.json` 是否真的被读取

这里需要区分两层：

- **运行时**，`World::build()` 使用 Rust 的 `FIXTURES` 表构造测试数据，见 `deve-ledger/tests/support/mod.rs:162–200`。本测试没有调用 `vectors()`。
- **编译时**，`views/main.rs:10–11` 引入上述 support 模块，其第 25–28 行使用 `include_str!` 嵌入 `vectors.json`。[Rust 官方 `include_str!` 文档](https://doc.rust-lang.org/std/macro.include_str.html) 确认这一行为。

验收工具还会沿 `#[path]` 扫描源文件中的外部输入，见 `tools/acceptance/src/inputs.rs:295–345`、`scan.rs:73–116`。移除这项声明会造成 `undeclared_input`。

### 旧测试是否仍然绑定

`reads::views_anchor_tip_ledger_maximality_and_fixed_pages` 仍定义于 `reads.rs:599–654`，并绑定：

| flows.toml 行号 | Flow |
|---|---|
| 358 | `engine_anchor_grant_fixed_pages` |
| 639 | `engine_anchor_tip_dominated` |
| 674 | `engine_anchor_tip_reuse` |

旧测试确实包含 `A2.parents = {AN3}`、页间追加、`rebuild_derived()` 和两页完整相等的检查。新测试替换了 concurrent 行的绑定，保留了这些原有覆盖。

### `engine_next_base_achieved` 延至 P5-6

移期有规格依据。`docs/work/2-p5.md:32` 的 C8 明确区分 P5-5 的读取实现和 P5-6 的测试。第 556、592 行也记录了这一安排。

`reads.rs:564` 已验证空 ops 的 `next_base` 函数行为，但真实 already-achieved 命令路径仍待 P5-6。该行保持 `planned` 且没有测试绑定，符合矩阵规则，没有将未执行项计为通过。

## 五、验证边界

- 已执行一次只读沙箱内的 debug `cargo test --list`，确认新旧两个名称均存在。
- 第二次带 `--ignored --list` 的独立枚举因 `.cargo-build-lock` 返回 `Operation not permitted`，没有提权重试。忽略属性通过源码确认。
- 已独立复算全部 ID 和 `late` 的排序位置，并模拟关键断言的判别结果。
- 未运行 release、heavy 测试、实际 Rust 变异测试或完整 acceptance check，未验证资源消耗及历史运行耗时。
- 审查结束时工作区仍然干净。

**建议优先补 SHOULD_FIX 1 和 2，再用混合 Repository 样本补齐 SHOULD_FIX 3。** 现有宽度构造和长度加集合的联合断言值得保留。
