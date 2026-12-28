> 历史记录。现行范围与状态见 [README.md](../README.md)。

> Record. Review of D67 (`160778b7d..e4618465d`: `00660fc46` deve-crdt, `1faa9dd21` deve-ledger, `e4618465d` deve-core; Codex-authored) by a fresh Opus subagent with the codex-reviewer charter. PASS, no blocker; it compared old and new code and found no changed answer. SHOULD_FIX 1, 2 and the NICE_TO_HAVE on `Views::tree`'s type were fixed by Codex in `b315104e9`; SHOULD_FIX 3 and 4 by Claude (bindings, the P5-5 cost note). The remaining costs (a full scan per list page, late export pages) are recorded for P5-7. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

**结论：PASS，无 BLOCKER。** 我把新旧代码逐段对照过（160778b7d 与 e4618465d），没发现任何答案发生变化。问题都在测试强度和文档上，下面列出 4 个 SHOULD_FIX 和 4 个 NICE_TO_HAVE。我没有 build，也没有跑任何测试。

## 逐项核对（检查项 1–3）

**答案等价（检查项 1）**
- **`tree.list`**
  - 键是 `(&str, NodeId)`，`&str` 的 `Ord` 按字节比较，和旧代码 `(&String, &NodeId)` 的顺序相同。NodeId 唯一，所以同名时按 ID 定序，键不会重复。
  - 游标条件 `key <= pos` 正好是旧条件 `> pos` 的补集。
  - `more` 的含义与旧的 `len > limit` 完全一致：堆满之后每来一个匹配键都会置 `more = true`，不管它有没有换入堆。
  - `kind()` 只对最终这一页、按排序后的顺序调用，和旧代码相同，所以页中途出 StoreCorrupt 时报的是同一个错误。
  - limit=1：堆里只有一个元素，就是到目前为止的最小键。limit=`NonZeroUsize::MAX`：`BinaryHeap::new()` 不预分配，也不会触发 `expect`。
  - 游标里的版本是固定的，所以游标所指节点后来被移动不影响结果。
- **tree export**：`iter()` 按 ID 升序，所以 `skip_while` 等价于旧的 `retain`。`by_ref().take(limit)` 之后再用一次 `next()` 探测 `more`，等价于 `len > limit`。`kind()` 的调用顺序也与旧代码相同。
- **`tree.resolve`**：循环和旧代码逐字相同。候选按 ID 升序，先报 PathNotADirectory，再报 PathNotFound，再报 AmbiguousPath。`version.clone()` 只在报 AmbiguousPath 时发生。

**堆逻辑（检查项 2）**
- 有界最大堆的选择是正确的。`PeekMut` 只有在被 DerefMut 写过之后，drop 时才会 sift。
- 每页分配：堆最多 min(L, 匹配数) 个 `(&str, NodeId)`，每个 48 B，名字不复制。然后 `into_sorted_vec` 原地排序，最后为结果页构造一次 owned 的 `Node`。

**借用与缓存（检查项 3）**
- 闭包签名是 `FnOnce(&TreeView) -> Result<T, ReadError>`，`T` 是外层泛型，所以返回值不可能借用 view。diff 里没有 `unsafe`。
- `Views::read`（`crates/deve-core/src/cache.rs:230`）有三处调用 extract：无 doc 的提前返回、budget 0 的临时 load、以及 remove → extract → insert/trim。闭包返回 `Err` 只是一个普通值，三处的缓存行为都和返回 `Ok` 时相同。`kind()` 失败时 entry 正处于摘下状态，但之后仍会被放回。
- 共享 stop：闭包里的 StoreCorrupt 变成 `ReadError::Store`，`with_cut`（`read.rs:270`）把它转成 `Err` 交给 `at_cut`，再由 `stop.rs:23` 的 `read_result` 置 stop，和旧路径相同。PathNotFound、PathNotADirectory、AmbiguousPath 都以 `Ok(Err)` 回来，不会置 stop。
- 闭包里唯一的 `expect` 只在堆元素数 ≥ limit ≥ 1 时执行，不会 panic。

## Findings

**SHOULD_FIX**

1. **`crates/deve-core/tests/views/pages.rs:72`：堆逻辑只在一个固定的 ID 排列上测过。**
   - fixture 只有 4 个 ROOT 子节点，ID 是 hash，所以顺序只有一种。堆有三个分支（push、replace、超限但不更小），哪些被走到取决于这一个排列。
   - 可能存活的 mutant：只在 replace 分支里置 `more = true`。如果当前排列恰好让每个 `more = true` 的页都至少发生一次替换，它就杀不掉。我没有改代码，所以没法确认它是否存活。
   - 修复：把选择逻辑抽成纯函数，用 proptest 与 "filter + sort + truncate" 做 differential，limit 覆盖 1、2、3、n、MAX。或者在 `commits.rs` 的 `assert_condition_v`（约 566 行，已经在随机投递下比对 oracle tree）里，对每个 parent 加分页 `tree_list`，并加 limit 2/3 的分页 export。
2. **fixture 里没有目录（pages.rs:7–43）。**
   - 现有测试没有一次成功跨两个以上组件的 resolve，`tree_list` 也从没用过非 ROOT 的 parent。
   - mutant `(parent, node_kind) = (id, kind)` 改成只更新 `node_kind`，在现有测试下会存活：`["Z","child"]` 照样报 PathNotADirectory，`["notes.md","missing"]` 在第 0 个组件就报歧义。
   - 这个缺口在本次改动之前就存在，但这次把这个循环挪进了闭包，应该一起补上。修复：加一个 Dir 节点、一个两级 resolve，以及一次对子目录的 list。
3. **`docs/acceptance/flows.toml:930`：新测试没有绑进验收矩阵。** tree.list 那一行只绑了 limit=ONE 的测试，limit=1 时堆只有一个元素，矩阵从不覆盖 L≥2 的堆路径。修复：把 `pages::views_tree_list_pages_match_sorted_children` 也加到这一行。
4. **`docs/work/2-p5.md:588` 已经过时。** 那里仍写着每个 `tree.list`、export、`resolve` 页都会 clone 整棵树，而这个范围内的三个 commit 都没有改文档，不符合 AGENTS.md "文档与行为同一 commit"的要求。如果像 P5-5 那样另有一个 docs commit 计划，可以降级处理。

**NICE_TO_HAVE**

5. **`cache.rs:311–323`：缓存模块现在依赖读错误类型。** `cache.rs` 为此新 import 了 `read::ReadError`。更简单、耦合更低的形状是像 `Views::document` 那样 `tree<T>(…, impl FnOnce(&TreeView) -> T) -> Result<T>`，调用处写 `)??` 展开两层。
6. **两个 D67 测试近乎同义反复。**
   - `crates/deve-crdt/tests/tree_moveop.rs:1430`：`nodes()` 本身就是 `self.tree.clone()`（moveop.rs:943），所以随机 replay 什么也没多验证。它只能拦住 `rev()`、`skip` 这类明显错误，但满足了 D67 和 owner item 10 的形式要求，而且每个前缀都要 clone 一次树，512 个 case 有一定开销。
   - `crates/deve-ledger/tests/command/reader.rs:331`：只覆盖了 1 个和 2 个节点的树。
7. **`MoveTree::node` 和 `TreeView::node` 在 deve-core 里没有生产调用方。** D67 要求加这个接口，所以只算记录在案，不算缺陷。
8. **剩余成本**（都不是回退，旧代码每页还要多 clone 整棵树）：
   - list 每页仍要扫描整棵树，O(N log L)。
   - export 第 k 页要先跳过 k·L 个条目，完整导出是 O(N²/L)。
   - 只用 D67 这两个接口没有便宜的修法。export 需要一个 range 接口，list 需要按 parent 的子节点索引，两者都超出 D67，需要 owner 决定，可以作为 P5-7 的测量项。

## 没有覆盖的部分

- 没有 build，也没有运行任何测试。
- 没有重跑作者那 8 个 mutation 对照，SHOULD_FIX 1 和 2 里说的 mutant 是否存活也没有实测。
- 没有检查 D67 点名要求的 wasm build，也没有检查 clippy 和 fmt。
- 没有审查 `version::header` 和 `kind()` 在 StoreCorrupt 时的内部行为，只确认了它们的调用顺序和传播路径与旧代码一致。
