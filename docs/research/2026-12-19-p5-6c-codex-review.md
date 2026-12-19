> Record. Review of Claude's work for P5-6 step 3 (`d291cb28b` the builder defect's error, `fd10ad8a6` the `doc.edit` oracle with its differential and models, `42510fc2a` the rows and the record) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). One blocker, in the oracle: under `--merge` it gave intruders to overlaps it then dropped. Fixed by Claude in `87dd099ec`, with S2 to S10 and N1; of S1, a refused edit's splices stay uncompared, as 2-p5.md's step 3 record says. V1: the restored hash differed because the oracle file was changed after that control; every control was run again on the committed code. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

# 审查结论：BLOCKER

**发现 1 个可以静态证明的 oracle 语义错误，以及多处足以让错误实现通过验收的覆盖缺口。建议暂不接受 P5-6 step 3 的 oracle 和验收结论。**

最重要的问题出现在 `--merge` 与多个冲突同时存在时。oracle 会生成错误的 `BaseConflict` detail 字节，而当前生产 builder 在这个反例上符合规范。

已核对分支 `p5-6c-doc-edit`、HEAD `42510fc2a12f7b37f9693315a275332b880f4a47`、三笔待审提交及两份 diff 的 SHA-256。以下结论来自 HEAD 静态阅读、独立枚举推导和已有控制实验日志。未运行 Cargo，未修改仓库或 bundle。

下文 Rust 路径省略 `crates/deve-core/` 前缀，`flows.toml` 指 `docs/acceptance/flows.toml`。

---

## 一、阻塞问题

### BLOCKER — B1　`--merge` 在过滤冲突之前消耗了 intruder

**位置与证据**

- [oracle/edit.rs:242–281](./crates/deve-core/tests/oracle/edit.rs#L242)
- [oracle/text_rule.rs:160–178](./crates/deve-core/tests/oracle/text_rule.rs#L160)
- [2-s1.md:232](./docs/work/2-s1.md#L232)、[U14:680](./docs/work/2-s1.md#L680)
- [2-p5.md:778](./docs/work/2-p5.md#L778)
- 对照生产实现 [compare.rs:291–309](./crates/deve-core/src/command/edit/compare.rs#L291)、[detail.rs:152–181](./crates/deve-core/src/command/edit/detail.rs#L152)

oracle 先生成所有 hunks，再过滤普通冲突。

```rust
let hunks = cut.hunks(&splices);
let failing = hunks
    .iter()
    .filter(|h| !e.merge || h.range.reason == Reason::AmbiguousSlide)
    .cloned()
    .collect();
```

但 `hunks()` 已经通过 `told.insert(*k)` 将每个新字符分配给首次包围它的 hunk。被过滤掉的 hunk 仍然消耗了这些字符。

**具体反例**

| 输入 | 值 |
|---|---|
| B | `a₁a₂b`，来自同一次 Insert |
| 草稿 | `baba` |
| C | `a₀a₁a₂b`，并发在位置 0 插入新字符 `a₀` |
| merge | `true` |
| 限制 | `D_max=64, W_max=10000` |

按照冻结的 Myers 规则，`D=3, W=12`，原始 hunks 为：

```text
(0, 0, "b")
(1, 1, "")
(3, 0, "a")
```

这里的 tie-break 也符合 [Myers 原论文 Figure 2](https://par.cse.nsysu.edu.tw/resource/lab_relative/Myer86.pdf#page=6) 的严格小于比较。

第二个 hunk 的删除位置可以滑到 0 或 1。于是：

| hunk | 冲突 | 包围 `a₀` |
|---|---|---|
| 0 | `GapBroken [0,0)` | 是 |
| 1 | `AmbiguousSlide [0,2)`，候选 `{0,1}` | 是 |
| 2 | 无 | 否 |

开启 `--merge` 后，只有第二个 hunk 应当出现在拒绝详情中。S1 §3 要求将 `a₀` 分配给它。

| 字段 | 正确结果 | oracle |
|---|---|---|
| code | `BaseConflict:AmbiguousSlide` | 相同 |
| `candidate_starts` | `[0,1]` | 相同 |
| `intruding_C` | `[0,1)`，含 `a₀` 的一个 Run | 空 |

缺失的 segment 恰好占 **56 字节**，包括两个位置、一个序列长度和一个 Run。detail 及其 fingerprint 都会错误。

我按照冻结规则独立枚举了 `slide_model` 的 1,488 组输入。将这些输入全部切换为 `merge=true` 后，发现两组具有上述失效结构：

- `aab → baba`，在 gap 0 并发插入 `a`
- `bba → abab`，在 gap 0 并发插入 `a`

现有 [models.rs:328–337](./crates/deve-core/tests/oracle_commands/models.rs#L328) 恰好枚举了这两组，但固定传入 `false`。

**影响** — 正确 builder 会在这些输入上被 oracle 判错。若 builder 也采用相同的错误归属顺序，差分则可能通过。

**最小修复** — 在建立 `told` 和分配 intruder **之前**确定实际输出的 ranges。`merge && 存在歧义滑动` 时只对 AmbiguousSlide ranges 构造 hunks。保留正常 merge 成功时的 Overlaps。增加上述两个固定回归，并让 `slide_model` 遍历两种 merge 模式。

---

## 二、差分验收的实质缺口

### SHOULD_FIX — S1　`engine_diff_oracle` 没有比较承诺的完整决策

**位置** — `flows.toml:1925–1942`，`docs/work/2-p5.md:341`，`tests/oracle/command.rs:39–46`，`tests/oracle/edit.rs:221–301`，`tests/oracle_commands/main.rs:415–479`。

签署文本要求比较最终 splices、目标 ID、grant、parents、auth_deps、bodies 和 detail。实际 `Decision` 只有：

```rust
Unrecorded(&'static str)
Refused(&'static str, Detail)
Plan(Vec<Op>, Detail)
```

成功路径的 body 比较能强力约束 grant、parents、auth_deps 和编码位置。但最终归一化的 splices、解析得到的目标 ID 没有作为独立结果返回。拒绝路径尤其明显。

例如，`B=aa`、草稿 `bab`、`C=aQa`，在 `D_max=2` 下发生整段 fallback，得到 `RunBroken`。如果 builder 在归一化后错误改变了待插入文本，却保留相同范围和冲突详情，当前差分无法发现。

**影响** — `engine_diff_oracle` 的完整 outcome 没有得到证明。独立 diff 单元测试也无法覆盖命令层归一化后的全部错误。

**最小修复** — 给测试接口增加归一化结果和目标字符 ID 的观察点，oracle 返回相同结构。在已经进入归一化阶段的成功及拒绝路径上逐项比较。

### SHOULD_FIX — S2　最终文本比较存在静默截断

**位置** — [oracle_commands/edit.rs:109–146](./crates/deve-core/tests/oracle_commands/edit.rs#L109)，`flows.toml:2207–2227`。

```rust
let got: Vec<(CharId, char)> = ids.zip(page.text.chars()).collect();
assert_eq!(got, want);
```

[Rust 标准库对 `Iterator::zip` 的定义](https://doc.rust-lang.org/std/iter/trait.Iterator.html#method.zip)保证任意一边结束时结果结束。

假设期望是 `[(aID,'a')]`，以下错误都能通过：

- runs 只有 `aID`，文本却是 `"a!"`。
- 文本只有 `"a"`，runs 却额外声明了一个字符。
- 期望为空，其中一侧为空，另一侧非空。

另外，`check_text` 只在 `Plan` 后立即执行，拒绝和未记录响应依赖后续操作或 seed 结束时的检查。`next_base` 比较了 Frontier，但没有在该 Frontier 上重新读取文本。

**影响** — 不一致的字符 ID 映射、文本尾部及短暂泄漏可能漏检。

**最小修复** — 分别断言完整标量序列与完整 ID 序列，再逐项配对。每次判断后检查相关文档，并对成功返回的 next base 做一次指定版本读取。

### SHOULD_FIX — S3　receipt 比较缺少独立期望值

**位置** — `tests/oracle_commands/main.rs:410–479,608–612`，`crates/deve-ledger/src/store/requests.rs:17–37,234–270`。

我核对了实际比较项目：

| 项目 | 结论 |
|---|---|
| refusal code、failing、签名次数 | 有比较 |
| detail tag、inline bytes | 有比较，使用共享 ledger codec |
| signed bodies 的内容、数量、顺序 | 有比较 |
| signature | 两组 frame 都送入参考 Ledger，检查 admission |
| admissions | 比较 ID、target、branch 和顺序 |
| receipt 的 `new` 标记 | 固定假设全部为 `true` |
| repo、key、digest、detail_bytes、fingerprint | 缺少独立期望值 |
| next_base | Plan 路径比较 Frontier |
| 最终文本 | 受 S2 所述截断影响 |

`request_status(...) == Receipt(r)` 可以证明两条读取路径一致，但两者共享 receipt 构造代码。例如，对某种冲突统一返回错误 fingerprint，仍可能通过。

**影响** — `engine_edit_differential` 声称的整个 receipt 相等超出了实际检查。共享 `encode`、`op_id`、`encode_detail` 也意味着这里的独立性主要在决策算法层。

**最小修复** — 从请求和 oracle 决策构造完整期望 receipt，按照 S2:228 独立核算 fingerprint，并比较所有 header 字段。保留已有的参考 Ledger 双重 admission 检查。

### NICE_TO_HAVE — N1　重复 op 和跨 intent 的 Undo 没有得到差分保护

**位置** — `tests/oracle_commands/main.rs:447–478`，`edit.rs:149–185,340`，S1:679。

生成器持续产生新 intent，且 peer Undo 仅从自己的操作中选择。检查器固定期待 `new=true` 和 `Response::New`。S1 的 U13 已明确允许命令产生 duplicate。

**影响** — 当前覆盖不足以支持所有合法历史上的普遍结论。这不构成现有生成域内的语义错误。

**最小修复** — 增加同一 intent、相同 base 和操作内容、不同 request ID 的再提交案例，以及一个 intent 包含多个 primary op 的 Undo 案例。

---

## 三、枚举与生成器

独立复算结果如下。

| 模型 | 复算结果 | 判断 |
|---|---:|---|
| replace | 5,992 个输入，943 个接受 | 正确 |
| chunk | 1,296 次命令差分，864 次非平凡跨分块比较 | 记录需要区分 |
| slide | 1,488 个输入 | 正确，仅非 merge |
| 随机命令 | 64 × 28 = 1,792 | 循环和覆盖断言存在 |
| 随机文本 | 24 × 30 = 720 | 循环存在 |
| item 6 ranges | 6 个向量 | 比较 ranges，未独立比较全部 hunk 字节 |

### SHOULD_FIX — S4　replace 的验收句子扩大了实际枚举范围

**位置** — [models.rs:168–212](./crates/deve-core/tests/oracle_commands/models.rs#L168)，`flows.toml:3152`。

按 base 长度分解：

| 长度 | 输入 | 接受 |
|---:|---:|---:|
| 1 | 8 | 3 |
| 2 | 96 | 24 |
| 3 | 768 | 144 |
| 4 | 5,120 | 772 |
| 合计 | **5,992** | **943** |

计数与研究记录一致。但只有接受的 943 组分别构造两种 ID 顺序。其余 5,049 组只在 MAIN 上执行一次，接受组则在新 proposal 上执行。

**影响** — `flows.toml` 中 “Across 5,992 replace cases under both same-gap orders” 容易被理解为每组均验证两种顺序。这个模型也无法独自排除只对 MAIN 上合法 replace 错误拒绝的实现。

**最小修复** — 按 step 3 记录的准确表述调整 outcome，并补少量同输入跨 MAIN/proposal 的一致性检查。

### SHOULD_FIX — S5　chunk 的 1,296 次比较包含 432 次自身比较

**位置** — [models.rs:220–254](./crates/deve-core/tests/oracle_commands/models.rs#L220)，`2-p5.md:788`。

枚举中有 216 种配置及操作范围，乘两种 ID 顺序、三种 body 上限，确实得到 1,296 次命令差分。

但跨分块一致性检查使用：

```rust
let want = whole.get_or_insert_with(|| got.clone());
assert_eq!(&got, want);
```

每组三次中的第一次建立单块基准，并与自身比较。因此实际是 432 个单块基准、864 次跨分块比较。`{1,2,4}` 的断言也只检查全局集合。

**影响** — 1,296 作为命令差分次数成立。作为独立跨分块等价性比较次数则过高。

**最小修复** — 分开计数，每组断言实际 chunk 数依次为 1、2、4。原研究的 1,434 次仍然缺少生成器，当前保留 `engine_chunk_model` 为 planned 是合理的。

### SHOULD_FIX — S6　`whole_vectors` 没有完整覆盖记录声称的阈值

**位置** — [models.rs:257–315](./crates/deve-core/tests/oracle_commands/models.rs#L257)，`2-p5.md:306,342,790`。

| 规范中的案例 | 命令模型实际覆盖 |
|---|---|
| `ab → ba`，`C=Xab` | 插入 `Q` 于中间，得到 `aQb` |
| `a → b⁵⁰⁰`，`W_max=10000` | 使用 `m=100`，完整 W 只有 2,652 |
| 中间长度 5 与 1，预检查 `D_max=6,4,3` | 生成 `6,5`，未跨越预检查阈值 |
| `a⁴⁰⁰⁰⁰⁰ → a⁴⁰⁰⁰⁰¹` | 使用 400 |
| 当前及 stale base 的两种 merge 模式 | 当前 base 固定 `false`，stale 才遍历两种 |

部分原始案例在 `tests/diff/diff_v1.rs:150–185` 和 `tests/commands/edit/text.rs:187–207` 中另有覆盖。它们不能直接证明该命令 oracle 行的全部承诺。

**最小修复** — 补入精确的 precheck、`m=500` 预算以及 `Xab` 命令案例。长输入明确标记为缩小版，并让原有大型 diff 测试承担规模验证。

---

## 四、验收行与记录的真实性

### SHOULD_FIX — S7　两个 hidden-order 行错误描述了 fingerprint 比较

**位置** — `flows.toml:3787,3806`，`tests/commands/edit/detail.rs:60–106`。

`compare_record` 分别完成两次验证：

1. 用真实 digest、真实 op IDs 和真实 detail 重算 live fingerprint。
2. 用 fixture 的合成 digest、合成 op IDs 和相同 detail 重算 fixture fingerprint。

真实 receipt 和 fixture 的 detail bytes 确实直接比较过。两者的 fingerprint 没有直接比较，输入 envelope 也不同。

**影响** — 两条 outcome 都声称 reopened receipt 与对应向量的 fingerprint 相同，超出了测试所证明的事实。

**最小修复** — 明确写出真实 receipt fingerprint 的重算、fixture fingerprint 的独立复现，以及两边 detail bytes 相等这三个条件。

### SHOULD_FIX — S8　decode、no-op 和 slide 三条验收绑定不够准确

| 位置 | 失效机制与影响 | 最小修复 |
|---|---|---|
| `flows.toml:2129` | `src/command/mod.rs:130–138` 只检查相邻 splice。单独的 `(1,u32::MAX,"")` 会进入 `OutOfRange`，已有 `state.rs:75–81` 证明。decode 测试的空闲 request key 也无法排除提前 lookup。 | 限定为非末项影响顺序的溢出，增加已占用 key 或 lookup 计数器。 |
| `flows.toml:3337` | `noop_splice` 只使用有序输入，无法证明 no-op 在删除前参加顺序检查。 | 同时绑定 `decode::splices_out_of_order`，它已有倒序 no-op。 |
| `flows.toml:2168` | S2:1249 规定取首个 hunk 的 reason。B1 的非 merge 版本虽然存在 ambiguous slide，返回的却是 `GapBroken`。 | 区分存在歧义 hunk 与首个失败原因，补混合冲突测试。 |

### SHOULD_FIX — S9　T3 的签署场景尚未在 surviving engine 上得到验证

**位置** — `2-p5.md:46,797`，`flows.toml:1687–1703`，`tests/commands/edit/trial.rs:29–31,193–204`。

实际 late rejection 通过最后一帧的错误签名触发。签署的场景是首个 op 创建父节点，后续 op 在该父节点上触发 `OutOfRange`。

后者在 `crates/deve-ledger/tests/command/transaction.rs:971–1003` 有 store 层测试，但没有同时观察 surviving engine 的 views 和 subscription。

**影响** — 通用 trial isolation 有实质证据，所引用的 T3 精确场景仍缺一层。step 3 已披露这一替代。

**最小修复** — 使用现有 `Engine::settle_command` testkit 入口注入同样的 plan，复用现有 next read、write 和 subscription 断言。

### SHOULD_FIX — S10　O10 控制实验没有证明它声称的错误能够被识别

**位置** — bundle `verification/p56c-controls.txt:27–32`，`2-p5.md:793`。

O9 和 O10 均在 `oracle_commands/main.rs:409` 得到：

```text
Store(StoreCorrupt("overlap reason"))
```

该错误仅由 ledger 对成功 `Overlaps`（`0x0004`）中非法 `AmbiguousSlide` 的检查产生，见 `store/codec/streamed.rs:150–160` 和 `codec/detail.rs:264–274`。

**影响** — 日志证明非法成功详情触发了编码器拒绝。它没有证明一个合法编码的 `0x0010` 拒绝详情多列普通 hunks 时，oracle 会通过字节差异捕获错误。B1 正好暴露这个薄弱位置。

**最小修复** — 保持拒绝代码及 `0x0010` 编码合法，只让普通 overlap 混入 slide refusal，确认失败发生在 detail 比较断言。

---

## 五、尚需执行证据

### NEEDS_VERIFICATION — V1　O18 恢复哈希与候选文件不一致

**位置** — `verification/p56c-controls.txt:55–57`，`2-p5.md:791–794`。

O18 修改 oracle 的逆序构建。对应代码在 `tests/oracle/edit.rs:341`。

| 来源 | SHA-256 前缀 |
|---|---|
| O18 恢复日志 | `4201dbf3c2319181` |
| `fd10ad8a6` | `beadb12b18779ad9` |
| HEAD | `beadb12b18779ad9` |
| bundle scope 文件 | `beadb12b18779ad9` |

可能在控制实验之后还有格式或内容修改。现有日志不足以判断原因，也不足以证明曾经恢复失败。

**影响** — 无法将这次 mutant 的恢复证据直接绑定到当前候选。

**最小修复** — 提供原始 mutant patch、修改前及恢复后的完整哈希，或在精确 HEAD 上重新做 O18，并在恢复后执行：

```bash
cargo test --locked -p deve-core --features testkit \
  --test oracle_commands edit::edit_against_oracle -- --exact --nocapture
```

### NEEDS_VERIFICATION — V2　LF negative control 与 HEAD 执行证据不足

**位置** — `2-p5.md:343,791–794`，`flows.toml:3748–3764,2230`。

LF 正向测试确实断言了 `Delete(1,2)` 和幸存 LF 的 ID。但本次提供的控制日志与 step 3 列表里，没有找到签署文本规定的 final-string-only mutant 的明确执行证据。可用删除 `[2,4)` 代替 `[1,3)` 构造相同最终字符串、不同 LF 身份的控制。

另外，作者报告的完整 `deve-core` 测试在 `fd10ad8a6`，最后新增的 `every_state_precedes_a_text_conflict` 在其后。acceptance lint 的 `execution_checked` 按 README:128 恒为 false。

**影响** — 57 个绑定测试的名称和数量能够静态核对，尚无本次可核验的 HEAD 全部执行回执。

**判定命令**，应由后续获准执行的验证会话运行：

```bash
cargo test --locked -p deve-core --test commands \
  edit::text::diff_slide_lf -- --exact

cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml \
  -- check --no-reuse --row commands_step3_tests

cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml \
  -- check --no-reuse --lane pr
```

LF 的第一条命令需要分别在指定 mutant 和恢复后的候选上执行。

---

## 六、未发现阻塞的部分

### FugueMax 与 Undo

在生成器实际使用的操作子集内，`tests/oracle/fugue.rs:45–172` 的实现符合所给语义：

- 按 `parents` 构造 R past。
- 在包含隐藏字符的完整顺序中决定插入位置及 right origin。
- 右兄弟按 right origin 逆序、ID 升序排列。
- Delete 在自己的版本上固定目标 ID。
- Undo 限于自身过去中匹配 author、intent 的 primary ops。

右兄弟规则与 [Weidner、Kleppmann 的 FugueMax Definition 6](https://arxiv.org/pdf/2305.00583#page=8) 一致。O17 初次随机测试幸存，但后加的固定测试确实捕获了它。

采用自写解释器、排除 `Revert` 的偏离已在 `2-p5.md:784` 披露。完整 Undo/Revert 历史不在本次已验证范围内。

### 决策优先级

会话、containment、范围、文档状态、文本冲突、授权、G9 的顺序与 owner item 3(d) 一致。新增 `every_state_precedes_a_text_conflict` 具有有效的 live 对照组，三个 dead-state 分支都面对同一个真实的竞争文本冲突。静态检查未发现伪覆盖。

### `BuilderDefect`

[engine.rs:180–204](./crates/deve-core/src/engine.rs#L180) 的处理在当前 `DiffDefect` 路径上成立。

`edit/mod.rs:283–290` 保存错误并进入 writer 的 unrecorded 分支，`deve-ledger/src/store/command.rs:189–193` 中止事务，成功后 engine 才返回 `BuilderDefect`。这也符合 [redb 5.0.0 的 abort 契约](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html#method.abort)。

事务中止本身失败时，`?` 会传播存储错误，writer 按 `store/mod.rs:565–568` 停止。缺失依赖及无法解释的 parking 也仍遵循各自的 fatal defect 契约。不能将本次结论扩大为所有内部错误均保持 writer 可用。

---

**最终建议**：首先修复 B1，加入两组混合冲突回归，并重新执行 O10。随后补齐完整决策与 receipt 的独立比较，校准验收行和阈值声明。当前 5,992/943 的正确计数、独立 FugueMax 实现和 `BuilderDefect` 处理均有保留价值，但不足以抵消已经证明的 detail 字节错误。
