> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Review of Claude's work for P5-6 step 2 (`3d6788aaf` trace digests, `65256b68b` and `fb3f3d113` the independent oracle and its differential, `4f9fe1da9` the matrix bindings) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). BLOCKER: the random differential used splitmix64, not the reference's own random set. Fixed by Claude in `70b67a085` (the `reference_random` set, a CPython random port, draft ranges compared, two new rows); the builder's side by Codex in `a69e9b46f`. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

# 评审结论：BLOCKER

核对了实际工作树 `p5-6b-diff`，HEAD 为 `4f9fe1da94dc33544b8fbfb6ca55d2e8998131e9`，工作树干净。

**Rust oracle 的算法转写没有发现阻断性错误。阻断项是随机差分测试使用了错误的输入集合，导致一项已提升为 `required` 的验收承诺无法成立。**

共发现 1 个 BLOCKER、2 个 SHOULD_FIX、1 个 NICE_TO_HAVE、1 个 NEEDS_VERIFICATION。

## 1. BLOCKER — 随机差分没有覆盖参考脚本自己的随机集合

**位置**

- `docs/work/2-p5.md:342`
- `docs/research/2026-12-15-p5-diff/diff_v1.py:304–317,388`
- `docs/research/2026-12-15-p5-diff/trace_digests.py:105–123`
- `crates/deve-core/tests/oracle/diff_v1.rs:283–325`
- `docs/acceptance/flows.toml:3017–3034`，`engine_diff_trace`

**失败机制**

签署的规格明确要求：

> a trace-equality differential against the reference on its exhaustive and random sets

参考脚本使用 `random.Random(182)`、`random()`、`choice()` 和 `randrange()`。摘要脚本和两个 Rust 实现使用 SplitMix64。

Python 默认生成器是 Mersenne Twister。两种生成器即使种子相同，也会产生不同的输入序列。参见 [Python 官方 random 文档](https://docs.python.org/3/library/random.html) 和 [Vigna 的 SplitMix64 原始实现](https://prng.di.unimi.it/splitmix.c)。

我在仓库外的内存副本中实际枚举了两套输入。

| 检查项 | 结果 |
|---|---:|
| 两套随机集合各自的抽样次数 | 20,000 |
| 同一序号下输入完全相同 | 0 |
| 参考集合的不同输入对 | 19,872 |
| SplitMix64 集合的不同输入对 | 19,854 |
| 两套集合共有的不同输入对 | 80 |
| 参考随机抽样中未被现有四组覆盖的次数 | **19,535** |
| 即使允许统一重命名字母仍未覆盖的次数 | **19,434** |

具体反例为参考随机集合第 1,328 项：

```text
aadddc → add

reason = myers
D = 3
W = 12
raw    = [(1,1,""), (4,2,"")]
hunks  = [(0,1,""), (4,2,"")]
ranges = [(0,1), (4,4)]
```

现有四组没有这个输入，连统一重命名字母后的等价模式也没有。

按当前 canonical line 重新计算参考脚本自身 20,000 个随机输入的摘要，得到：

```text
cb3ec862a5f30c9457cf939ca90b72e7ae65ea2dda2dfc2c2bc9ffa78cb7839e
```

提交的随机摘要则以 `e9214954` 开头。

**影响** — `engine_diff_trace` 可以通过，而 builder 仍在规格明确要求的参考随机集合上出现差异。Python 自检通过也无法补足这项证据，因为它没有调用 builder。

**最小修复** — 从 `diff_v1.py` 提取原有随机输入迭代器，保持其抽样行为，生成固定输入 fixture 和对应参考摘要，Rust 测试消费同一 fixture。现有 SplitMix64 集合可以保留为额外覆盖。不要仅修改验收行措辞来绕开已签署的要求。

## 2. SHOULD_FIX — 验收矩阵没有验证摘要与当前参考实现的一致性

**位置**

- `trace_digests.py:133–154`
- `crates/deve-core/tests/diff/corpus.rs:145–157`
- `docs/acceptance/flows.toml:1819–1832,3017–3034,3159–3191`
- `tools/acceptance/src/inputs.rs:429–473`

**失败机制** — 当前存在三条独立的检查路径：

- Python 参考执行自己的断言。
- Rust builder 对比已提交的 JSON。
- `trace_digests.py --check` 验证参考与 JSON 的关系。

矩阵只绑定了前两条。

例如，假设参考实现将 `W_max = 0` 时的 `k_stop` 错误地改为 `None`。参考脚本自己的命名和无限额检查可以继续通过，Rust 也可以继续匹配旧 JSON。

对于 `a → b`、`D_max = 0`、`W_max = 0`，当前正确结果是 `w_max`、round 0、diagonal 0、`W = 0`。该变化会被摘要重算发现，却没有相应矩阵门禁。

**影响** — 参考脚本、摘要生成器和已提交 fixture 可以发生漂移，原有 Rust 验收结果甚至可能被复用。

**最小修复** — 增加独立的 `required`、`automated`、`pr` 命令行，执行：

```bash
python3 -I -B docs/research/2026-12-15-p5-diff/trace_digests.py --check
```

声明两个 Python 文件、JSON，以及修复第 1 项后引入的输入 fixture。仅把 Python 文件加入 Rust 行的 `inputs` 不足以验证摘要关系。

本次已独立复算，**当前提交的四组 JSON 与生成器输出逐字节一致**。此项针对门禁缺失。

## 3. SHOULD_FIX — `workspace_without_similar` 的字面扫描存在合法 TOML 漏报

**位置**

- `docs/acceptance/flows.toml:1835–1848`
- `docs/work/2-p5.md:379–382,399`
- `docs/acceptance/README.md:64–68`

**失败机制** — 行绑定的命令检索：

```bash
grep -q '^name = "similar"$' Cargo.lock
```

以下内容属于合法 TOML：

```toml
[[package]]
name="similar"
version = "3.3.0"
```

实际对该内存样本执行同一匹配规则，`grep` 返回 1，外层断言返回 0。

[TOML 规范](https://toml.io/en/v1.0.0#keyvalue-pair)允许这种空白形式。固定工具链对应的 [Cargo 锁文件比较实现，第 191–205 行](https://github.com/rust-lang/cargo/blob/rust-1.97.0/src/cargo/ops/lockfile.rs#L191-L205) 在禁止更新锁文件时允许按解析后的依赖图判断等价，因此不能依赖 `--locked` 自动排除这种格式。

**影响** — 字面命令满足原签署命令的执行要求，但无法完整保证工作区不存在 `similar`。

**最小修复** — 按 README 保留原字面命令行，另加一条解析 `Cargo.lock` 的语义验证行，直接断言所有 `package.name != "similar"`，解析失败必须失败。

当前 HEAD 的 `Cargo.lock` 已独立解析，209 个 package 中没有 `similar`。[Cargo resolver 官方文档](https://doc.rust-lang.org/cargo/reference/resolver.html#features)也支持用工作区锁文件检查所有成员的可选依赖。

## 4. NICE_TO_HAVE — 差分比较会丢失插入区间的原始坐标

**位置**

- `crates/deve-core/tests/diff/diff_v1_oracle.rs:23–27,37–47`
- `trace_digests.py:85–94`
- `crates/deve-core/src/diff.rs:37–60`

**失败机制** — `hunk()` 把 `ins: Range<u32>` 转成插入字符，再比较三元组。不同 draft 区间可能产生完全相同的字符。

实际找到 SplitMix64 随机集合第 2,369 项：

```text
abbbabb → abbbaabb

raw position = 5
正确 raw ins = 5..6
错误 raw ins = 4..5
两者内容均为 "a"
```

如果 builder 完成 slide 后错误地报告第二个 raw 区间，`same()` 仍可通过。

此外，Python canonical line 完全没有序列化 raw hunks。直接将返回的 `trace.raw` 替换为最终 hunks，四组摘要都不会变化。`aab → aaab` 就能展示这种信息损失。现有独立 oracle 和命名测试能捕获其中一部分。

**影响** — 规格定义的 `(pos, del, inserted scalars)` 语义比较成立，但 `same()` 的 “Compares every field” 超出了实际检查能力。

**最小修复** — 从 oracle 的有序 hunks 和累计长度变化独立推导预期 draft 区间，对 raw 和最终 hunks 都断言 `ins.start/end`。如果摘要也承担 raw 一致性证明，再为 canonical line 增加 raw 字段并重新生成摘要。

## 5. NEEDS_VERIFICATION — 尚无 P5-6 part record 可供反向核对

**位置**

- `docs/work/2-p5.md:399,474–635`
- `docs/acceptance/flows.toml:3159–3191`

当前 implementation record 截止 P5-5 和 D67，没有 P5-6 的测试清单。

我核对了源码和矩阵，现有 17 个测试键全部匹配，没有遗漏、重复或多余键。但目前不能独立证明矩阵所称的 “every named case from the part record”。

**最小修复** — 在 P5-6 实施记录中列出确切测试键、执行证据和负控结果，然后反向核对矩阵。此项不构成当前 step 2 算法实现的独立阻断。

---

## 其余问题的审查结论

### Oracle 正确性与独立性

| 检查项 | 结论 |
|---|---|
| Prefix-first trim、剩余 suffix | 一致 |
| Equal、one-sided、严格 `>` precheck | 一致 |
| 对角线范围、奇偶性、无点状态 | 一致 |
| 可用前驱判断、相等时 delete | 一致 |
| 每个 diagonal 和 snake step 前计费 | 一致 |
| Backtrack、连续非匹配移动分组 | 一致 |
| 三类 fallback 及停止坐标 | 一致 |
| 使用 raw 邻居枚举 slide 起点 | 一致 |
| 与 builder 的结构独立性 | 成立 |

特别检查了 oracle 的原地 `HashMap` 更新。当前轮写入的对角线与前一轮读取的对角线奇偶性不同，不会覆盖所需前驱。这与 [Myers 1986 原论文 §3、Figure 2](https://par.cse.nsysu.edu.tw/resource/lab_relative/Myer86.pdf) 的存储和严格比较规则一致。

Git 历史也支持独立性判断。`65256b68b` 在 builder 的 `1316a23db` 之前。后续 `fb3f3d113` 删除未使用的格式化函数并简化 hunk 转换，没有引入 builder 搜索代码。实际 `main.rs` wiring 已在 `1316a23db` 出现。

Oracle 使用 map、显式移动序列、独立分组和二次枚举。Builder 使用扁平表、倒序直接合并 hunk 和流式线性 slide。没有发现共享算法实现或复制 builder 特有结构的证据。仅凭 Git 历史无法证明作者当时从未阅读其他未提交材料。

### 随机阈值与跳过行为

对当前 SplitMix64 输入使用 Python 参考复算的结果：

| 分类 | 数量 |
|---|---:|
| Myers 完成 | 16,204 |
| Equal | 1,705 |
| One-sided | 2,091 |
| `D−1` 触发 `d_max` | 14,348 |
| `D−1` 触发 `precheck` | 1,856 |
| `D` 恰好完成 | 16,204 |
| `W−1` 触发 `w_max` | 16,204 |
| `W` 恰好完成 | 16,204 |

`diff_v1_oracle.rs:79–91` 的 `continue` 合理。被跳过的 3,796 项已经执行无限额比较，且按规格没有 Myers 搜索阈值。没有发现应执行阈值比较的 Myers 输入被跳过。

`same()` 比较了规格要求的 hunk 内容、slide 范围、raw 内容、reason、D、W、停止轮次和对角线。区间坐标的额外限制见第 4 项。

### 大坐标、极限值与 Unicode

- Oracle 的 `i64` 坐标足以容纳当前 `u32` 输入域及邻接对角线。`W` 在递增前判断上限，未发现 `u64::MAX` 回绕路径。
- Rust `char` 表示 Unicode scalar，符合规格。[Rust 官方类型文档](https://doc.rust-lang.org/std/primitive.char.html)
- 额外执行了 35 组 Python Unicode 和预算组合，包含组合字符、非 BMP、NUL、U+001F、U+10FFFF、零预算和接近整数上限的预算。枚举 slide、线性 slide 和 replay 均一致。
- `inf` 有一处需要明确的边界。Python 默认值实际为 `10⁹` 和 `10¹⁸`，Rust 使用整数最大值。四组固定集合中两者等效。对于理论输入 `a^(1,000,000,002) → b`，若 `W_max=0` 且距离使用各自默认值，Python 会 `precheck`，Rust oracle 会在 `(0,0)` 触发 `w_max`。这是静态推导，未分配该规模输入。显式传入相同限额可以消除差异。

### 摘要格式与矩阵绑定

四组摘要全部复算匹配，共 **396,126** 条 canonical line。限定在当前 ASCII 字母表内，分隔符无歧义，SplitMix64 的常数、模运算、取样次序和空列表短路行为足够明确。扩展至任意 Unicode 时需要加入转义或长度分帧。

矩阵方面：

- 除 `engine_diff_trace` 的随机集合问题外，已绑定的命名断言与行承诺一致。我把 37 组 Rust 测试预期逐项对回 Python 参考，全部一致。两个 `azb` 行实际验证有限个 `n`，不构成对所有 `n ≥ 1` 的证明。
- `diff_v1_tests` 的 14 个 builder 测试和 3 个 oracle 测试全部绑定。迁出 `external` 符合 README 第 247 行及其精确发现、执行规则。[nextest 的 binary ID 规范](https://www.nexte.st/docs/glossary/)也支持 `deve-core::diff`。
- 61 个 views 行和 12 个 diff 行，共 **73 个直接绑定 deve-core 的行**，全部声明了摘要文件。没有缺失或多余声明。这符合 `tools/acceptance/src/inputs.rs:330–355,384–403` 的整包扫描规则。
- `engine_diff_counterexample`、`engine_diff_slide_lf`、`engine_diff_fallback_run_broken` 和完整命令级 `engine_diff_oracle` 保持 `planned` 是合理的。当前纯 diff 测试尚不能证明并发命令决策和字符身份。

## 验证边界

已执行 Python 参考完整自检、摘要重算、随机集合交叉核对、预算分类和矩阵静态解析。Python 均以 `-I -B` 在仓库外的内存副本上运行。

按要求未运行 Cargo、nextest、矩阵 lint/check 或 Rust 负控，未构建任何内容，未触碰 `target/`，未修改仓库。Rust 实际执行、超大输入资源行为和正式验收回执仍未验证。

**建议先修复第 1 项，并将第 2 项一并纳入验收门禁，再接受 6b step 2。**
