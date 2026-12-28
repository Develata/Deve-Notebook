> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. `codex-reviewer` (gpt-6.3-astra, max, read-only) on Claude's hunk in `ec7bf239a`: the page-1 probe of `Engine::request_detail`. PASS, no blocker. Its SHOULD_FIX (two read transactions for one page, against P5-5's "Each page reads one short transaction") was fixed by `Reader::request_detail_page` (`c0af1624f`), which replaced the probe; its test findings (lengths 0, 131,072 and 131,073; non-page answers) are covered by `command_request_detail_page_matches_masked_request_page` and `command_request_detail_page_checks_proof_before_masking`. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

**PASS / no blocker。** 按指定的 S2 §1.5，`ec7bf239a` 的 page-1 probe 在合法账本状态下是正确的。我没有找到越界返回、遗漏合法分页或混合不同回执内容的反例。

另有 **1 项 SHOULD_FIX**，涉及 P5-5 的单事务要求，以及两项测试层面的发现。

已核实分支、完整提交 SHA 和实际源码。工作区仅有原有的 `.gitignore` 修改，未修改任何文件。

## 一、审查发现

### SHOULD_FIX — 一次逻辑分页读取开启两个事务

**位置**

- `crates/deve-core/src/read.rs:767–783`
- `crates/deve-ledger/src/store/requests.rs:649–657`
- `crates/deve-ledger/src/store/reader.rs:145–165`
- `docs/work/2-p5.md:262`

P5-5 明确列出了 `request.status` / `detail`，并要求：

> Each page reads one short transaction.

**具体反例**

存储一条 `detail_bytes = 131072` 的终态回执，指纹为 `F`。

1. 调用 `request_detail(K, D, F, Detail, 0)`。
2. 第一个事务读取 page 0，返回 65,536 字节。
3. 第二个事务读取 page 1，再返回 65,536 字节。
4. core 丢弃第二页，向调用方返回第一页。

返回内容符合 S2，但一次逻辑分页确实使用了两个事务。redb 5.0.0 的 [`begin_read` 官方源码](https://github.com/cberner/redb/blob/v5.0.0/src/db.rs#L606-L614)明确说明每次调用捕获数据库快照。

**影响**

- 多一次事务、header 查询和最多 64 KiB 的额外 payload 复制。
- page 1 损坏会导致原本完好的 page 0 也无法读取。例如 page 1 缺失时，`requests.rs:293` 返回 `StoreCorrupt("missing request page")`，随后共享 stop 生效。

**最小修复**

如果严格保留 P5-5 的单事务要求，建议在 ledger 的现有 `request_page` 内部查询逻辑上增加一个供 core 使用的入口，在完成指纹校验后直接检查 `terminal.detail_bytes`，保留原始分页 API 的行为。

当前 `ReadCut` 没有暴露 request header 或 request page 查询能力，单靠现有 core 接口无法普遍实现这一点。

我将其列为 SHOULD_FIX，因为本次指定的 governing spec 是 S2 §1.5，其返回值契约没有被违反。

### NEEDS_VERIFICATION — 第二次读取的异常分支没有测试保护

**位置**：`crates/deve-core/tests/views/reads.rs:52–109`、`read.rs:779–783`。

**具体场景**

1. 回执 `R₀` 长度为 65,537，指纹为 `F₀`。
2. `page(0)` 返回 `R₀` 的第一页。
3. 假设第二次查询看到重新裁决的 `R₁`，其 digest 相同，指纹为 `F₁ ≠ F₀`。
4. `page(1)` 返回 `ReceiptChanged`。

当前代码正确地返回 `ReceiptChanged`。但如果将第 782 行错误地改成：

```rust
_ => Ok(PageAnswer::Page(bytes)),
```

现有边界测试仍无法发现该错误。

这个变异会违反 `docs/work/2-s2.md:229`：

> Old pages never join a new receipt.

**最小修复**：将探测结果的选择逻辑提取为私有函数，使用表驱动测试覆盖所有 `PageAnswer` 和错误传播。无需制造真实数据库并发恢复。

### NICE_TO_HAVE — 边界测试构造的拒绝详情不符合真实业务语义

**位置**：`crates/deve-core/tests/views/reads.rs:64–83`。

测试通过 `Prepared::Refused` 写入 `NodeChangedName`，却携带了 256 个节点的 `TreePositions`。

`docs/work/2-s1.md:211–216` 对该类型明确规定：

> `NodeChanged`, `NodeNotInBase` and `NotTrashedInBase`: the node.

这里应当只有一个节点。当前合成数据仍能有效验证字节分页，但不能作为真实 `NodeChangedName` 命令产生大型详情的证据。

**最小修复**：使用能合法容纳多个节点的 `DescendantsChanged`，构造一个目录及其新增后代，调节名称长度保持相同的字节边界。

## 二、所有长度是否正确？

**正确。**

令 \(B=65\,536\)，\(L=\texttt{detail_bytes}\)。

`codec.rs:424–435` 实际执行的分页规则为

\[
\operatorname{len}(p)=
\begin{cases}
\min(B,L-pB),&pB<L,\\
\text{None},&pB\ge L.
\end{cases}
\]

同时使用 `checked_mul` 和 `checked_sub` 防止极端页号溢出。

下表中的数字表示返回的 payload 字节数，`—` 表示 `NoSuchPage`。

| 详情长度 | Inline | page 0 | page 1 | page 2 | page 3 |
|---:|:---:|---:|---:|---:|---:|
| 0 | 是，空详情 | — | — | — | — |
| 1–65,535 | 是 | — | — | — | — |
| 65,536 | 是 | — | — | — | — |
| 65,537 | 否 | 65,536 | 1 | — | — |
| 131,072 | 否 | 65,536 | 65,536 | — | — |
| 131,073 | 否 | 65,536 | 65,536 | 1 | — |

关键是第一个完整页面只能证明 \(L\ge B\)，而 page 1 存在恰好等价于 \(L>B\)。

因此，对任意正整数 \(k\)，长度 \(kB\) 不会产生额外的空尾页。

相关依据为 `docs/work/2-s2.md:220–230`、`docs/work/2-s1.md:186–190` 和 `requests.rs:244–254`。

## 三、两个事务之间的各种回答是否正确？

**全部正确，前提是遵守 ledger 的存储完整性和指纹绑定契约。**

闭包 `read.rs:767–770` 固定了 `key`、`digest`、`fingerprint`、`section` 和 `reader`，只有页号变化。

假定第一次读取已得到完整的 page 0，记其内容为 `A`。

| 第二次读取时的状态 | page 1 回答 | core 最终回答 | 判断 |
|---|---|---|---|
| 同指纹，详情恰好 65,536 | `NoSuchPage` | `NoSuchPage` | 正确 |
| 同指纹，详情超过 65,536 | `Page(B₁)` | `Page(A)` | 正确 |
| 同 digest，另一终态指纹 | `ReceiptChanged` | `ReceiptChanged` | 正确 |
| 恢复到没有该记录的状态 | `Unknown` | `Unknown` | 正确 |
| 相同 key，另一 digest | `RequestConflict` | `RequestConflict` | 正确 |
| 相同 digest，记录为 claim | `Waiting` | `Waiting` | 正确 |
| 存储错误、损坏或停止 | `Err(e)` | `Err(e)` | 正确 |

`requests.rs:612–639` 的判断顺序非常重要：

```text
key → digest → terminal → fingerprint → page existence → payload
```

即使新回执已经缩短到仅有一页，旧指纹仍会优先得到 `ReceiptChanged`，不会被错误折叠为 `NoSuchPage`。

错误通过 `?` 直接传播，符合 [Rust Reference 对 `?` 的定义](https://doc.rust-lang.org/reference/expressions/operator-expr.html)。

### 恢复和重新裁决

- **内容相同**：`requests.rs:411–433` 将详情长度、header 和页面内容纳入指纹，`received` 在哈希完成后写入。因此仅改变接收时间不会改变指纹或各页内容。
- **内容不同**：旧指纹在 `requests.rs:622–624` 被拒绝，第一次读取的字节没有机会重新返回。
- **实体页面缺失**：若 header 表明页面存在，实际 chunk 却不存在，返回 `StoreCorrupt`，不会被误判为 inline。

还有一个值得区分的事实：**上述状态转换并非全部能通过当前生产 API 在一次调用内部发生。**

`engine.rs:27–50,108–153` 显示 Engine 持有唯一 writer，写入需要 `&mut self`，关闭需要消费 `self`。终态重复请求也直接复用原回执，见 `settlement.rs:294–322`。Rust 的[借用规则](https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html#the-rules-of-references)限制了这些操作与当前 `&self` 调用并发发生。

所以跨事务重新裁决是有价值的防御性推演，不能据此宣称当前 Engine 存在已经可复现的恢复竞态。

## 四、有没有更简单的 core-only 实现？

**有。可以先探测 page 1。**

保留现有 `page` 闭包，将其后的逻辑替换为：

```rust
match (section, number) {
    (Section::Detail, 0) => match page(1)? {
        PageAnswer::Page(_) => page(0),
        other => Ok(other),
    },
    (Section::Ops, 0) => match page(0)? {
        PageAnswer::Page(_) => Ok(PageAnswer::NoSuchPage),
        other => Ok(other),
    },
    _ => page(number),
}
```

理由很直接：在合法记录中，page 1 存在当且仅当详情需要分页。

这个版本：

- 消除了对 `DETAIL_PAGE_BYTES` 的依赖和长度分支。
- 对所有 inline 详情只查一次 header，无需加载详情 chunk。
- 保留 key、digest、fingerprint 的校验顺序。
- 大详情的 page 0 仍需要两次事务。

**需要注意错误语义差异。** 如果一个应当 inline 的 page 0 已损坏，反向探测会返回 `NoSuchPage`，原实现则可能报告 `StoreCorrupt`，因为它实际读取了该 chunk。

如果要求连原有损坏检测行为也完全保持，最小且安全的简化只有删除冗余的 `NoSuchPage` 分支：

```rust
(Section::Detail, 0, PageAnswer::Page(bytes)) => match page(1)? {
    PageAnswer::Page(_) => Ok(PageAnswer::Page(bytes)),
    other => Ok(other),
},
```

我更推荐这一版作为严格等价的局部修改。

## 五、现有测试覆盖情况

`views_request_detail_inline_boundary` 的三个边界值选择正确，分别构造了 65,535、65,537、65,536 字节，而且实测断言编码长度，避免了测试数据偏离目标。

结合相邻测试，覆盖情况如下。

| 场景 | 覆盖情况 |
|---|---|
| 阈值前、阈值、阈值后 | 已覆盖，`reads.rs:60–107` |
| 第一页和第二页内容不能互换 | 已覆盖 |
| Ops 第 0 页及错误指纹 | 已覆盖，`reads.rs:8–49` |
| 三页详情及分页期间无关提交 | 已覆盖，`reads.rs:112–176` |
| 详情长度 0，正确指纹 | core 缺失，ledger 已覆盖 |
| 131,072，正好两个完整页面 | 缺失 |
| 131,073，第三页仅一个字节 | 缺失 |
| 大详情恢复后同内容、不同内容 | core 缺失 |
| 探测期间四种非分页状态及错误 | 缺失 |
| page 1 损坏对 page 0 的影响 | 缺失 |

现有 `crates/deve-ledger/tests/settlement/storage.rs:445–496` 确实检查了恢复后的相同及不同指纹，但读取的是 ledger 的 `Section::Ops, 0`，没有经过本次 core probe。

**优先补测**：第二次读取的异常传播、零长度、完整双页和双页加一字节。

---

**验证边界**：完成了指定提交的静态源码审查、规范交叉核对和外部一手资料核查。另用独立内存模型枚举了长度 `0..=196609`、页号 `0..=4`，共 983,050 组组合，未发现返回长度或偏移差异。该模型没有执行实际 Rust 实现。遵守只读要求，未运行会创建构建产物或临时数据库的 Cargo 测试，也未进行真实故障注入或恢复实验。
