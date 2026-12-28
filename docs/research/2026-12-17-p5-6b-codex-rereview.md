> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Narrow re-review of `70b67a085` by `codex-reviewer` (`gpt-6.3-astra`, max, read-only, on an archive of the commit). PASS, no blocker; the blocker is closed. F1 (a stale `.pyc` could let `--check` pass), F2 (`--check` compared text, not bytes), F3 (the MT19937 notice), F4 (the parsed row's quote) and F5 (docstring notes) were fixed by Claude in `b7b5f6f21`; F1's negative control (a changed reference with its old bytecode cached and its timestamp kept) now fails `--check`. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

# PASS / no blocker

限于 `70b67a085` 和本次约定的审查范围。**原 BLOCKER 已解决，原第 2 项仍有两条可复现的误通过路径。** 未发现新的阻塞级问题。

六个变更文件的 Git blob 哈希前缀均与附带 diff 一致。以下结论来自实际快照、CPython 官方源码和只读复算。

## Findings

### SHOULD_FIX | F1 — 旧 Python 字节码可以使过期摘要通过验收

**位置** `docs/research/2026-12-15-p5-diff/trace_digests.py:64–66`，`docs/acceptance/flows.toml:1863–1864`，`.gitignore:18`

`spec.loader.exec_module(diff_v1)` 可以读取已有的 `.pyc`。`-B` 仅禁止写入字节码，默认缓存校验依赖源文件时间戳和大小。[CPython 导入实现](https://github.com/python/cpython/blob/v3.13.18/Lib/importlib/_bootstrap_external.py#L1024-L1080)及[官方命令行文档](https://docs.python.org/3.13/using/cmdline.html#cmdoption-B)均确认这一点。

我在内存中将参考生成器的 `"ab"` 改成 `"ba"`，保持文件大小和时间戳相同，模拟已有的旧字节码。

| 场景 | 输入摘要前缀 | `--check` |
|---|---|---:|
| 原始源码 | `cfaac6ce` | 0 |
| 修改后源码，存在旧缓存 | `cfaac6ce` | **0，误通过** |
| 修改后源码，无缓存 | `7dfcb4b0` | 1 |

**影响** 即使矩阵因源码变化重新执行命令，也可能把旧参考结果登记成新源码的成功证据。当前快照没有该缓存。

**最小修复** 保留现有模块对象，直接读取源码字节，通过 `compile` 和 `exec` 装入模块字典，避免读取参考脚本的字节码缓存。我在内存中验证了该方案能区分上述两份源码。

### SHOULD_FIX | F2 — 验收行承诺逐字节一致，实际比较会归一化换行

**位置** `docs/acceptance/flows.toml:1852`，`trace_digests.py:174–184`

`OUT.read_text()` 默认启用 universal newlines，会把 CRLF、CR 转换为 LF。[Python 官方文档](https://docs.python.org/3.13/library/functions.html#open)

内存负例实测如下。

| JSON 内容 | 字节数 | `--check` |
|---|---:|---:|
| 原始 LF | 707 | 0 |
| 全部改为 CRLF | 730 | **0** |
| 全部改为 CR | 707 | **0** |
| 修改一个摘要字符 | 707 | 1 |

**影响** 验收结果无法证明该行明确承诺的 `byte for byte`。仓库的 `.gitattributes` 指定 LF，降低了日常触发概率。

**最小修复** 统一生成 UTF-8 字节，检查使用 `read_bytes()`，生成使用 `write_bytes()`。该方案也已通过上述内存负例验证。

### NEEDS_VERIFICATION | F3 — MT19937 移植代码的许可证保留义务

**位置** `crates/deve-core/tests/oracle/pyrandom.rs:1–81`，根目录 `LICENSE:1–21`

文件明确注明从 CPython 源码移植，初始化过程与原实现高度对应。CPython 收录的 MT19937 实现有独立的版权声明、再分发条件和免责声明。快照中没有找到这些声明。[CPython 官方第三方许可说明](https://docs.python.org/3.13/license.html#mersenne-twister)

**影响** 如果该移植构成受相关许可约束的源码改编，当前署名可能不足。仅凭代码相似性无法确定其法律性质。

**最小修复** 核实移植来源及适用许可，按需保留上游声明和改编说明。

### NICE_TO_HAVE | F4 — parsed 行可以直接引用禁止依赖的条款

**位置** `docs/acceptance/flows.toml:1873–1874`，`docs/work/2-p5.md:379,399`

现有引用唯一且位于正确章节，但引用的是锁文件覆盖能力的论据。`README.md:115–123` 还要求审查条款能否直接支撑承诺。

**最小修复** 将 `quote` 换成第 379 行的 `` `similar` is in no build of the workspace ``。该短语在全文中也唯一。

### NICE_TO_HAVE | F5 — 补足独立移植与运行环境说明

**位置** `trace_digests.py:22–30`，`docs/acceptance/flows.toml:1880`，`docs/acceptance/README.md:149–152`

结合参考源码，现有说明足以独立移植。不过 `g()` 没有显式定义，且新增的 `"\n"` 在运行时 docstring 中会变成实际换行。新增 parsed 行还隐含 Python 3.11 以上的要求，因为 [tomllib 从 3.11 才进入标准库](https://docs.python.org/3.13/library/tomllib.html)。

**最小修复** 定义 `g()` 为下一个经过 tempering 的 MT19937 `u32`，转义 docstring 的换行，注明验证采用 CPython 3.13.18，记录验收所需的最低 Python 版本。

## 原四项复审结论

| 原发现 | 结论 | 证据 |
|---|---|---|
| 1. 随机集合不符 | **本次范围内关闭** | 参考集合顺序、输入摘要、双集合阈值测试及测试绑定均正确 |
| 2. 缺少摘要更新门禁 | **部分关闭** | 已有 required PR 行，但存在 F1、F2 |
| 3. grep 漏检合法 TOML | **关闭** | 保留原命令，新增解析检查，解析错误拒绝通过 |
| 4. 缺少 draft ranges 比较 | **关闭** | raw 和最终 hunks 均独立推导并比较起止坐标 |

### CPython 移植精确性

`pyrandom.rs:18–134` 与 CPython 3.13.18 的 [Modules/_randommodule.c](https://github.com/python/cpython/blob/v3.13.18/Modules/_randommodule.c) 和 [Lib/random.py](https://github.com/python/cpython/blob/v3.13.18/Lib/random.py#L226-L324) 在此次工作负载上逐项一致。

- `[182]` 单字播种、初始化常数、两轮混合和 32 位回绕正确。
- 原地 twist 的模索引与 CPython 分段循环等价，包括最后一个位置读取已更新的 `mt[0]`。
- `random()` 的 27+26 位构造及浮点运算精确。
- `_randbelow` 正确使用 `n.bit_length()` 和高位拒绝采样，包括 `n=1`、2 的幂以及空字符串时的短路行为。

我按 Rust 源码独立建立内存模型，逐次与本机 CPython 比对。

| 核验项 | 结果 |
|---|---:|
| MT19937 输出 | 4,562,312 次，一致 |
| `random()` | 129,671 次，一致 |
| `getrandbits()` | 4,302,970 次，一致 |
| 拒绝重抽 | 2,110,019 次，一致 |
| 有序输入对 | 20,000 对，一致 |
| 最终生成器状态 | 一致 |

输入 SHA-256 与 JSON 完全一致。

```text
cfaac6cebf369bda5b1dbf84ad317758cdde4ccca3a80cc1137e599f0be0768a
```

### Collector、区间和验收矩阵

- **Collector** — `trace_digests.py:129–138` 保留调用顺序。正常返回及注入异常后，`check_pair` 都恢复为原对象，异常正常传播。当前单线程脚本使用方式成立。
- **摘要** — 实际运行 `--check` 退出 0。独立重新序列化五组共 416,126 条记录，与快照 JSON 的 707 字节完全相同。原始 `diff_v1.py` 自检也全部通过。
- **Draft ranges** — `diff_v1_oracle.rs:40–85` 的累计净长度变化公式正确。五组数据上独立核对了 raw 与最终区间，包括空插入和重复字符滑动。例如 `aab → aaab` 的 raw 区间为 `2..3`，最终为 `0..1`。
- **矩阵** — 两个新增行的 heading、quote 唯一性、artifact 唯一性、字段、lane 和显式文件输入均通过静态核对。`diff_v1_tests` 的 18 个绑定与源码测试名称一致。F1 是额外的隐式缓存输入。
- **Parsed 检查** — 实际锁文件含 209 个 package，命令退出 0。无空格、单引号、Unicode 转义、多 package 下的 `similar` 均退出 1，语法错误、重复键、缺失 `package` 或 `name` 也退出 1。符合 [Cargo 对工作区锁文件解析范围的说明](https://doc.rust-lang.org/cargo/reference/resolver.html#features)。
- **Clippy 改动** — `oracle/diff_v1.rs:145–165` 的 `repeat_n` 在合法回溯路径上保持原语义，未发现可达的负长度转换。

## 未覆盖

按要求未构建或运行 Cargo、Rust 测试、Clippy、nextest 或验收工具。Rust 结论来自源码审查及独立模型复算，尚无实际 Rust 执行证据。快照没有 `.git`，无法核验 Git 索引、矩阵证据发布与复用行为。另一位开发者负责的 builder 摘要消费部分不在本次裁决范围。

全程未修改文件。
