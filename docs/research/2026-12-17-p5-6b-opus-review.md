> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Review of P5-6 step 2's whole-draft diff v1 (`1316a23db`: `crates/deve-core/src/diff.rs` and its tests; Codex-authored, `gpt-6.3-astra` high) by a fresh Opus subagent with the codex-reviewer charter. PASS, no blocker: it proves the builder equivalent to `diff_v1.py` on every input. Its SHOULD_FIX (panics in the single writer) and the approved NEEDS_VERIFICATION and NICE_TO_HAVE items were fixed by Codex in `a69e9b46f`, together with the orchestrating session's decision on item 11 (the self dev-dependency); the `sha2` dev-dependency's reason is in 2-p5.md's step 2 record. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

**结论：PASS。** 我没有找到 BLOCKER。`1316a23db` 的 diff 在每一种输入上都与 `diff_v1.py` 等价。依据是下面的证明，抽样结果只作佐证。有一项 SHOULD_FIX：产品代码里有多处 panic，必须在 step 3 把 diff 接进 `doc.edit` 之前改成错误。其余都是 NICE_TO_HAVE 或 NEEDS_VERIFICATION。

## 等价性

**移动规则（只读上一轮的 slice，省略 `k = −d` 与 `k ≠ d` 两个子句）：等价。**
- reference 的 `v` 跨轮保留。但同一奇偶性下，第 `d′` 轮访问的范围 `[max(−d′,−m), min(d′,n)]` 随 `d′` 单调扩大。所以第 `d` 轮读到的 `v[k±1]`，要么是第 `d−1` 轮写的值（含 "no point" 时写的 −1），要么从未被写过。只看上一轮的 slice 不丢信息。
- `−d−1` 与 `d+1` 两条对角线在第 `d` 轮之前从未被访问。因此在 `k = −d` 处 right 必然不可用，在 `k = d` 处 down 必然不可用，两个子句都是空条件。被 `−m`、`n` 截断的对角线同理：越界的对角线从未被访问，`point()` 返回 None。
- `diag − prev.lo` 恒为偶数。所以 `diff.rs:209` 的截断除法不会把 −1 映射成下标 0。负数时 `try_from` 失败返回 None，超出 slice 时 `get` 返回 None。
- 平局时走 right，因为 down 只在严格 `xr < xd` 时成立（`diff.rs:215`）。

**`no_point` 哨兵：无条件可靠，只是注释的理由不对。**
- `k > 0` 时真实 `x ≥ k ≥ 1`，不会等于 0。
- `k ≤ 0` 时 `x = y + k ≤ y ≤ m`。若 `x = u32::MAX`，必有 `k = 0`、`y = m`、`x = n`，这正是终点。搜索在终点立即返回，backtrack 只读前 D 轮，终点值从不被当作前驱读取。
- 所以它不依赖 16 MiB 的上界，`diff.rs:190-191` 的注释应改用这个论证。

**W 计数、DMax、WMax：与 reference 一致。**
- 每条被访问的对角线计一个单位，每个 snake 步计一个单位，都是先检查后加一。
- 正好需要 `W_max` 个单位的搜索能完成。
- `d_stop`/`k_stop` 与 reference 一致，包括在一轮的第一个单位之前就停下的情况，以及在 snake 中途停下的情况。
- DMax 在第 `D_max+1` 轮开头触发，此时 `k_stop` 为 None。

**backtrack 合并：正确。** 只有当本轮 snake 为空（`x == mv.x`）时，才把这次移动并入上一个已生成的 hunk。这正是 reference 说的 "maximal run of non-matching moves between two matches"。

**slide 与区间 `[max(0, |U|−l−lcsuffix), min(|U|−l, lcp)]` 逐项相等。** 记 `r = before`，`R = after`。
- `lcp − r` 只需比较 `base[pos..pos+R]` 与 `draft[ins.start..+R]`，且上限为 R。
- `lcsuffix − R` 只需比较 `base[left+l..pos+l]` 与 `draft[ins.end−r..ins.end]`，且上限为 r。
- 对 `del = 0`、`ins` 为空、窗口伸进被 trim 掉的前缀或后缀的情况都成立。

**slide 是线性的，四个 cursor 的推理如下。**
- 每次 zip 的两个窗口长度相等且都可取满，所以 zip 不会丢掉左侧元素。`take_while` 在不匹配时会多消费一对元素，这一对被 `inspect` 计入。
- 四个窗口的起点都单调：
  - prefix base：已消费 ≤ `pos+R` = 下一个 hunk 的 `pos`
  - prefix draft：已消费 ≤ `ins.start+R` ≤ `ins.end+R` = 下一个 hunk 的 `ins.start`
  - suffix base：本窗口止于 `pos+del` = 下一个 hunk 的 `left` ≤ 下一窗口起点 `left′+del′`
  - suffix draft：本窗口止于 `ins.end` ≤ 下一窗口起点 `ins.end+|t′|`
- 每个 cursor 至多走过 N 或 M 个元素，所以总代价 O(N+M)。

**trim、物化与内存表：符合规范。**
- trim 先 prefix 后 suffix，按 run 流式计算，B 从不被物化。
- 两段 middle 只在 pre-check 通过之后才物化。
- 值表的上界 `min((D_max+1)(D_max+2)/2, W_max)` 成立：每次 push 之前都有一次计费的 probe，每轮至多访问 `d+1` 条对角线。增长是几何式的，没有二次方的重新分配。

**佐证（不是证明）：**
- 我把 `diff.rs` 逐行移植成 Python，与 reference 对拍了 54,000 例，全部一致。样本包括长度到 300 的无关串、大 D、被截断的对角线，以及随机限额；移植里还断言了 cursor 的单调性。这验证的是我的移植，不是 Rust 二进制本身。
- `python3 -I trace_digests.py --check` 退出 0。
- 我用已有的 testkit 调试二进制（构建时间晚于 `diff.rs`）跑了 `diff_v1::trace_matches_reference_digests`，结果 ok。

## Findings

**SHOULD_FIX**

1. **`check_replay` 等处在 single writer 里 panic。**
   - 位置：`crates/deve-core/src/diff.rs:176, 424-432`。同类的还有 `:321` 的 `expect`、`:358` 的 `assert!`、`:360` 的 `nth(...).unwrap()`、`:309` 的 `unreachable!`。
   - 场景：最现实的触发点是 step 3 的产品 `BaseText` 实现出现 `len()` 与 `scalars_from()` 不一致，比如 len 把隐藏字符算进去，walk 却跳过它们。那么对某个固定的 (base, draft) 组合，每次请求都会在 `:360` 或 `:427`/`:432` panic。客户端一重试，writer 就再崩一次，形成 crash-loop。仓库里也没有 `catch_unwind`。
   - 仓库已有惯例：内部不变量被破坏时一律返回 `StoreError::StoreCorrupt(&'static str)`，见 `deve-ledger/src/store/engine.rs` 和 `deve-core/src/read.rs`。
   - 修法：
     - `diff_v1` 改为返回 `Result<DiffResult, DiffDefect>`（用 `thiserror`）。
     - replay 检查、cursor 越界和 backtrack 找不到前驱都改成 `Err`。
     - step 3 把它映射成不落盘的内部错误，不提交任何 frame，writer 继续运行。

**NEEDS_VERIFICATION**

2. **表增长时新旧 buffer 可能同时存在。**
   - 位置：`diff.rs:252-275`。
   - 场景：每次扩容是翻倍后再 `reserve_exact`。如果分配器扩容时复制（jemalloc 或 mimalloc 有可能，glibc/musl 对大块用 mremap 则不会），最后一次扩容时旧容量和新容量会同时占用内存。在 `D_max = 16,384` 时约为 268 + 537 MB，超出规范只按 `min(...)×4` 字节计的预算，而 768 MB 那条线本来就很紧。
   - 修法：改成每轮一个按 `width` 精确分配的 `Vec<u32>`，即 `rounds: Vec<(i64, Vec<u32>)>`。这样永不 realloc，还能删掉 offset 和 capacity 的代码，更简单。

**NICE_TO_HAVE**

3. `diff.rs:190-191`：`no_point` 的注释依赖 16 MiB 上界，应换成上面的"只可能是终点"论证。
4. `diff.rs:257, 309`：当 `d_max = u32::MAX` 且 D > u32::MAX 时，会打到 `unreachable!`。这需要 4G 量级的标量，不可达，但注释 "at most n + m" 与循环上界不一致。
5. `diff.rs:293`：WMax 返回前的 `values.push(x)` 是死代码。
6. `DiffResult.ranges` 的 `Option` 只为 mutant 存在（`diff.rs:70-71, 406`），产品路径恒为 `Some`。
7. `impl BaseText for [char]`（`diff.rs:104-112`）只有一个测试在用，可放到 `testkit` 下。另外，`BaseText for str` 并不只是测试的代价：产品路径上 draft 也走它（`len` 和两次 `scalars_from`），好在都是 O(M)。
8. `lib.rs:4-11`：被 `#[cfg(not(feature = "testkit"))]` 包住的条目上再写 `cfg_attr(not(feature = "testkit"), ...)` 是冗余的，直接写 `#[expect(dead_code, ...)]` 即可。
9. `diff_v1.rs:218-226` 的 `fallback_slide_range` 与 `snake_cap_w5` 断言内容相同，`fixed()` 已经包含 `Some((0, 0))`。为了各自的 matrix 行保留两个名字是可以的，但可以只保留 ranges 那一条断言。
10. `Cargo.toml` 给 deve-core 新增了 `sha2` dev-dependency。它已是 workspace 依赖，但工作项里没有写理由，AGENTS.md 要求写。
11. 在不带 testkit 的普通 `cargo test --workspace` 下，diff 测试二进制是空的：`target/debug/deps/diff-2f705fd10daeb4c8 --list` 显示 0 tests。它只经由 matrix 行带 `--features testkit` 运行。这沿袭了 views 的现有惯例。deve-crdt 和 deve-ledger 用自引用 dev-dep 打开 testkit，所以它们的测试在 workspace gate 下会跑。deve-core 是否跟进，由 owner 决定。

## 测试核对

- 我用 reference 重算了每个具名测试里的字面量，全部一致，所以它们是独立的期望值，不是从实现输出里抄来的：
  - W 值：7、9、16、42、2652、63252
  - `2n+11` 与对应的 fallback W
  - D_max=3 时的 stop W：8、11、12、20、1010
  - precheck 的 W：18 与 11
  - Unicode 例子的 range `(3,4)`
  - LF 例子的 `(1,2,"")`，range `(1,2)`
- 每个具名测试都断言了它对应的 matrix 行（`engine_diff_*` 与 `diff_v1_tests`）的 outcome。
- `trace_matches_reference_digests` 完整移植了 splitmix64：抽取顺序一致，`b` 为空时短路、不抽数，各 range 都先求值。canonical line 的 11 个字段、`\x1f`、结尾的 `\n`、`inf` 和 `-` 也都对得上。
- 具名测试比较了 `trace.raw`。正是这一点能杀死 "suffix trimmed before prefix" 这个 mutant：`aab → aaab` 的 raw 会从 2 变成 0，而 slide 之后的最终结果其实不变。
- 来自上下文 commit 的一点：digest 里的 random 集用的是 splitmix64，不是 reference 自带的 `random.Random(182)` 集，而规范原文说的是 "its exhaustive and random sets"。

## 未覆盖

- 所有 mutant 都只做了推理，没有执行。
- 没跑 build、clippy 和 fmt，也没验证 `expect(dead_code)` 与 `len_without_is_empty` 这两个 expectation 能否成立。
- Rust 测试只执行了 `trace_matches_reference_digests` 这一个。
- 产品的 `BaseText` 实现和 step 3 的接线都不在这个 commit 里，未审查。
- 上下文 commit（oracle、digest、matrix 绑定）只做了引用核对，没有逐行审查。

我只在 scratchpad 下写了临时文件：`<scratch>/port.py`（移植加对拍脚本）和 `<scratch>/ref.py`（重算具名字面量）。仓库和 `target/` 都没有改动。
