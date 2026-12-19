> Record. Review of D70, the hidden-order query in runs (`ae123a5c1`, Claude's) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). PASS, no blocker. Claude fixed the four SHOULD_FIX and the first NICE_TO_HAVE in the commit that adds this file. The second NICE_TO_HAVE (the old list could exceed `isize::MAX` bytes on a 32-bit target and the new one does not) needs no change. The NEEDS_VERIFICATION is the acceptance run named in 2-p5.md's D70 record. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

# PASS / no blocker

对 `4301f1663..ae123a5c1` 的全部 11 个文件完成了只读审查。工作树、提交及所给补丁一致。

**没有发现改变字符顺序、可见性、gap、错误返回、冲突范围、receipt detail 或 fingerprint 的反例。** 新算法的区间推进可以证明与旧算法等价。

发现 **4 项 SHOULD_FIX、2 项 NICE_TO_HAVE、1 项 NEEDS_VERIFICATION**。最值得处理的是一个时间复杂度退化，以及验收行和实际测试覆盖之间的差距。

## 一、审查发现

### SHOULD_FIX 1 — 目标耗尽后，仍反复搜索整个 base

**位置与证据** — [compare.rs:57–67、188–209](crates/deve-core/src/command/edit/compare.rs#L57)，旧版第 194 行。

旧实现有短路判断 `gap < slot.hi`。新实现每次判断都先执行：

```rust
while let Some(t) = self.b.slice(gap, slot.hi).next()
```

`slice` 在判断区间是否为空之前执行两次 `partition_point`。Rust 1.97 的实现使用二分查找。[Rust 1.97 源码](https://github.com/rust-lang/rust/blob/1.97.0/library/core/src/slice/mod.rs#L4703-L4708)

**反例** — 令 `B = Pa`，其中 `P` 包含大量独立的单字符插入。随后依次追加 `m` 个独立插入 `u₁…uₘ`，删除 `au₁…uₘ`，再交付一个与原始根插入并发、排序在其后的 `X`。于是 `C = PX`。提交覆盖整个 B 的替换。

目标槽的完整顺序为：

```text
a(hidden), u₁(hidden), …, uₘ(hidden), X(visible)
```

消费 `a` 后，`gap == slot.hi`。

**影响** — 设 B 有 `b` 个 run。旧循环处理剩余隐藏记录只需 Θ(m)，新源码仍执行 Θ(m log b) 的查找。这里没有声称已经测得 release 的实际耗时。

**最小修复** — 在 `while let` 前增加 `gap < slot.hi && at < end`。进一步可将每个 slot 的 base 切片只定位一次，以游标处理剩余区间。

### SHOULD_FIX 2 — 验收行混合了两个独立承诺，百万字符的数量也不准确

**位置与证据** — [flows.toml:2235–2257](docs/acceptance/flows.toml#L2235)、[README.md:3–8、119–126](docs/acceptance/README.md#L3)、[slot_tests.rs:222–247](crates/deve-crdt/src/text/reference/slot_tests.rs#L222)。

`engine_hidden_order_runs` 同时承诺：

- `engine` 层 610 条命令与 oracle 一致。
- `library` 层百万字符槽恰好返回三个 run。

验收规范要求每行对应一个 surface 上的一个独立可观察承诺。当前行的 `quote` 仅支持库接口，负对照仅针对调用方。

另一个可以直接计算的错误是，测试初始插入 `n` 个字符，随后插入一个 `X`，查询排除两个端点，实际槽长度为：

\[
(n/2-1)+1+(n-1-n/2)=n-1.
\]

两个测试槽实际分别有 **7 和 999,999 个字符**。

**影响** — 矩阵即使通过 lint，也没有准确描述被验证的承诺和输入规模。

**最小修复** — 拆成 `engine` 和 `library` 两行，各自绑定相应条款及负对照。百万字符测试改用 `n = 1_000_001`，或将承诺改成初始插入一百万字符，并明确槽长度。

### SHOULD_FIX 3 — 610 条命令不等于 610 次部分隐藏 run 验证

**位置与证据** — [models.rs:214–265](crates/deve-core/tests/oracle_commands/models.rs#L214)、`flows.toml:2237`、`2-p5.md:827`。

我独立枚举了状态、插入位置和 merge 选择，并按照实际查询触发条件复算。

| 情形 | 命令数 |
|---|---:|
| 全部命令 | 610 |
| 实际满足隐藏顺序查询触发条件 | 444 |
| 查询中包含同时覆盖两类删除的隐藏 run | 228 |
| 同一隐藏 run 包含多个目标区间 | 36 |
| 目标区间延伸到当前隐藏 run 之外 | 54 |
| merge 提交包含内部 gap | 145 |

后三类覆盖有交集。以上是独立推导的数量，没有通过引擎计数器实测。

例如状态 `[2,0,0,0]`，`X` 插在 `d` 之后。存在删除和新插入，但二者不在同一个槽，根本不会调用隐藏顺序查询。

另有一个测试自身的漏洞。末尾只断言 `(states.len(), inner) == (61,145)`。将 `[false,true]` 缩成 `[true]`，这两个统计量仍然成立，全部非 merge 用例可以消失。

**影响** — 记录中的 610 条命令和 145 次内部 gap 提交计算正确，但测试无法保护完整的 610 条覆盖承诺，验收行对混合隐藏 run 的描述过强。

**最小修复** — 分别断言两种模式各执行 305 次，并至少固定混合隐藏、多区间和跨 run 三种覆盖。验收行改为“610 条命令，包含部分隐藏的 run”。

### SHOULD_FIX 4 — D70 的内存结论需要限定范围

**位置与证据** — [决策日志:45](docs/research/2026-11-18-decision-log.md#L45)、[2-p5.md:811、821–831](docs/work/2-p5.md#L811)、[原 Opus 评审:57–69](docs/research/2026-12-19-p5-6c-opus-review.md#L57)。

原评审的 118 bytes/character 和 946 MB 是**整条命令的峰值**。同一文档、不触发查询的对照为 33 MB。原记录没有单独测量查询的峰值。

此外，存在两个限制：

- `Vec::clear()` 保留已分配容量。连续查询的实际缓冲区内存跟随此前的容量高水位。[Rust 官方文档](https://doc.rust-lang.org/std/vec/struct.Vec.html#method.clear)
- [slots.rs:72–87](crates/deve-crdt/src/text/egwalker/slots.rs#L72) 在没有完整 walker 时仍然执行 `rebuild(0)`，成本依赖整个历史。

**反例** — 先用 `k` 次独立插入构成前缀，再让 `k` 个并发删除各自在同一父版本删除整个前缀。完整重建时，每个删除都要在 [walker.rs:1016–1076](crates/deve-crdt/src/text/egwalker/walker.rs#L1016) 中保存 `k` 个不同插入的 `KeyRange`。临时 walker 的 `pool` 保存 Θ(k²) 个区间，即使查询槽非常小。

**影响** — D70 确实消除了按字符展开返回值的机制。当前证据还不能证明整条命令的峰值问题已经解决，也不能推出查询总内存仅依赖槽内 run 数量。

**最小修复** — 将 D70 的结论限定为输出列表，将 946 MB 明确标作旧版整条命令的测量值。保留 P5-7 的峰值验证，并区分可压缩槽、高碎片槽和冷重建。

### NICE_TO_HAVE 1 — 公开接口应明确 run 边界不保证跨副本一致

**位置与证据** — [slots.rs:11–56](crates/deve-crdt/src/text/egwalker/slots.rs#L11)、[walker.rs:442–451](crates/deve-crdt/src/text/egwalker/walker.rs#L442)。

`mergeable` 同时比较 `prep` 和 `eff`。公开的 `visible` 仅反映 `eff`。

例如初始插入 `T = "ab"`，随后三个事件都以 T 为父版本，分别删除 a、删除 b、在 b 后插入 X。以 X 最后到达和删除 b 最后到达，最终字符顺序和可见性相同，但 prepare 状态允许产生不同的记录边界。

**影响** — 直接使用 `Vec<SlotRun>` 的结构相等判断副本收敛，可能产生误判。当前产品调用方没有这个问题。

**最小修复** — rustdoc 明确偏移和长度以 Unicode scalar 计，区间为半开区间，返回的 run 非空，跨副本比较应展开或合并连续记录。现有“一个 run 可以继续上一个”的说明可保留。

### NICE_TO_HAVE 2 — 完全相同的 panic 集合需要资源前提

**位置与证据** — `walker.rs:707–716`、`egwalker.rs:1185–1200`、`store.rs:493–502`。

显式的锚点及损坏副本检查没有改变。但如果将容量溢出也计入 panic，字面上的全称命题不成立。

例如在 32 位目标上，直接使用 CRDT 库插入 53,687,092 个 ASCII 字符。旧输出需要 2,147,483,680 字节，超过 `isize::MAX`，新输出只需一个 run。Rust 的 `Vec` 对单次分配存在这一上界。[Rust Vec 文档](https://doc.rust-lang.org/std/vec/) · [reserve 的 panic 条件](https://doc.rust-lang.org/std/vec/struct.Vec.html#method.reserve)

这是库接口的容量反例，未执行巨额分配，也没有假设一个产品 wire op 能携带该文本。

**影响** — 资源相关的失败边界发生变化，属于预期的优化效果。

**最小修复** — 将等价性表述限定为资源充足时的结果与契约规定的 panic。无需恢复旧容量限制。

### NEEDS_VERIFICATION — 当前提交的完整执行证据

**位置与证据** — 所给 `verification.md:3–10、23–61`。

七项负对照均有相应失败输出。我重新计算了两个恢复文件的 SHA-256，与记录一致。C1、C2 没有被百万字符测试捕获，但随机差分测试确实捕获了它们。

完整 acceptance 在证据文件中仍标为运行中，审查时也没有找到新行的成功记录。

**影响** — 无法将本次源码审查视为当前 SHA 的完整验收通过。

**最小修复** — 补齐该候选提交的 acceptance、相关 workspace gates、wasm 构建及正常版本的 oracle 执行记录。P5-7 的峰值测量仍按原计划进行。

## 二、七个问题的逐项结论

### 1. 查询展开与 panic

**通过，资源边界见 NICE_TO_HAVE 2。**

设 walker 记录对应插入内偏移 `q`，锚点裁剪后的记录区间为 `[s,e)`。旧实现输出：

\[
[(\mathrm{CharId}(op,q+i),visible)]_{i=s}^{e-1}.
\]

新实现输出 `(op,q+s,e-s,visible)`，展开后逐项相同。

记录遍历、左右端点处理、空区间跳过、`eff.visible()`、`out.clear()` 的执行位置均保持不变。`Store::has_room` 保证字符总编号严格小于 `u32::MAX`，因此健全记录的端点计算不会溢出。

不存在的锚点、非插入 op、越界 offset、隐藏锚点、相同或逆序锚点的显式检查均保留。

这与 [FugueMax 原论文 §5.3](https://arxiv.org/pdf/2305.00583#page=8) 的包含 tombstone 的完整顺序，以及 [Eg-walker 原论文 §3.5–3.6](https://arxiv.org/pdf/2409.14252#page=8) 的 critical version 区分一致。项目扩展的 Undo/Revert 行为另按本仓库实现检查。

### 2. `locate_gaps` 的等价性

**通过。**

关键循环不变量是 `gap` 始终指向尚未消费的第一个 B 目标。

对于隐藏 run 剩余区间 `[at,end)`：

- 下一个 B 目标属于其他 op，或偏移不在该区间内，旧循环扫描至末尾也无法推进。
- 若目标落在区间内，前面的非目标字符都可跳过。
- `min(t.len, end - t.offset)` 恰好是旧循环连续成功匹配的次数，且严格大于零。
- 更新 `at` 后重新获取首个剩余目标区间，可以处理同一 run 中的多个 B 区间、跨 run 目标以及同 op 的不连续区间。

可见 run 不推进 `gap`，重复记录同一 gap 的效果也与旧循环一致。

因此，最终 `gap != slot.hi` 的判断及 `StoreCorrupt("missing hidden targets")` 保持一致。前置的 `common character order` 检查没有改变。

我还用独立内存模型比较了 **8,888,889 组**长度不超过 7 的抽象输入，覆盖两种 op、不同 run 切分、偏移接近 `u32` 上限以及故意构造的缺失目标。

| 结果 | 数量 |
|---|---:|
| 成功消费所有目标 | 1,431,047 |
| 目标缺失 | 7,457,842 |
| 新旧 gap 或错误不一致 | **0** |

这是算法模型差分，不能替代真实 Rust 历史的全量执行。

### 3. 是否仍逐字符分配或迭代

**未发现查询或 `locate_gaps` 中残留的无条件逐字符展开。**

输出按 walker 记录分配。调用方按隐藏 run 与 B 区间的交集推进，`slice(...).next()` 不分配。

极端碎片化时，记录数或 B 区间数仍能等于字符数。测试中的 `chars()` 明确逐字符展开，用于对照参考模型，符合预期。

### 4. 最坏时间及空间

设 `E` 为历史事件数，`R` 为完整 walker 的记录数，`b` 为 B 的 run 数，`r` 为查询输出记录数，`H` 为隐藏输出记录数，`I` 为成功消费的目标区间数。

| 操作 | 时间 | 额外空间 |
|---|---|---|
| 已有完整 walker 的单次查询 | 通常 O(log R + r)，严格最坏 O(E + log R + r) | O(r) |
| 单个已触发的槽，含调用方 | O(E + log R + r + (1 + H + I) log(b + 2)) | 输出及新增 gap |
| 全部槽的输出缓冲 | 按各槽工作量求和 | O(最大槽记录数 + gap 总数) |
| 需要完整重建 | 另加一次历史重放 | 另加临时 walker |

严格最坏查询时间中的 `E` 来自 `IdIndex` 的线性探测。多槽共享一个 `FullOrder`，只重建一次。

完整重建沿用已有算法。按 `walker.rs:224–248` 的成本模型，固定节点容量，令 `h` 为重建期间实际树高，一个保守的重放时间上界为 `O(E⁴(h + log(E+2)))`，包含版本移动、控制传播以及目标区间的重复访问。这个界很宽，未证明紧致性。历史删除目标池本身可达到 Θ(E²) 空间，前述反例可以实现。

**确实存在退化输入。**

- 时间退化见 SHOULD_FIX 1。
- 按项目固定工具链及相同字段布局检查，旧元素 40 字节，新元素 44 字节。在每个字符各自构成一个 run、容量相同的情况下，输出元素占用增加 **10%**。两个目标的编译期布局检查结果一致，但 Rust 默认布局没有跨工具链的稳定 ABI 保证。[Rust 类型布局规范](https://doc.rust-lang.org/reference/type-layout.html#the-rust-representation)

### 5. 公开接口

**接口可用，文档建议补充上述边界。**

`SlotRun` 的导出链完整，`deve-crdt::text` 与 `deve-ledger::store` 均可访问。所有仓库内生产调用点已经迁移。没有新增依赖、所有权风险或序列化路径。

这是已授权的 Rust 源码接口变更，外部旧调用方仍需修改输出类型。

### 6. 测试及验收声明

参考模型测试覆盖随机因果交付前缀、后期 critical base、Undo/Revert、两种应用入口和两种查询入口。I6 的六个向量及五个指定槽仍检查展开结果。

百万字符测试有效约束最终输出的三个 run，但无法排除未来实现先逐字符构造临时列表再压缩。它也没有证明峰值。

引擎 oracle 确实比较实际命令结果、receipt、独立读取的 `request_status`、签名内容和 admission。fingerprint 独立重算，但 detail 编码仍复用产品 codec。覆盖局限见 SHOULD_FIX 2、3。

### 7. D70、erratum 和工作记录

| 声明 | 结论 |
|---|---|
| 每个相交 walker 记录返回一个非空 run | 成立 |
| 原有顺序及可见性保持 | 成立 |
| ranges、details、fingerprints 保持 | 由调用方等价性及下游未改动支持 |
| 已存储和 wire 格式不变 | 成立，未发现任何编码路径变更 |
| 生产调用方只有 `locate_gaps` | 成立 |
| 新增两个测试，无新依赖 | 成立 |
| 610 条命令、145 次内部 gap 提交 | 独立复算成立，正常引擎执行证据待补 |
| 七项负对照均捕获并恢复 | 所给日志及恢复哈希支持 |
| 输出元素 40 → 44 字节 | 当前工具链布局支持 |
| 原 946 MB 问题已经关闭 | 表述过强，见 SHOULD_FIX 4 |
| P5-7 增加数百万字符槽 | 两处签署文本均已更新，测量尚未进行 |
| D70 与 D71 的关系 | 一致，D71 没有替代本次授权 |

另外，`models.rs:3–4` 原有模块注释说每个提交使用独立 branch。新增模型复用 `[0xb7;16]`，通过独立文档隔离用例。没有发现污染，但注释已不完全准确。

## 三、验证边界

本次实际复跑了现有 debug 测试产物的五个 `order_in_slot` 测试，**5/5 通过**。未重新构建该产物，因此不将它认证为当前 SHA 的构建证据。

遵守只读要求，没有执行会写入工作区或创建测试数据库的命令，没有重新注入七项负对照，也没有测量 release 性能、实际峰值或跨平台运行结果。未独立核实对话中的 owner 签署原文。

**最终判断是 D70 的语义变更可以通过独立审查。建议在落地前修复上述四项 SHOULD_FIX，并补齐候选提交的执行证据。**
