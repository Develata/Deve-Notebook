> Record. Narrow re-review of `9812d775f` (the step 1 review fixes) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). PASS, no blocker: B1, B2, B3 and S1 closed. Its four SHOULD_FIX items, its NICE_TO_HAVE and its NEEDS_VERIFICATION were addressed by Claude in the re-review fix commit; the disposition of each is in 2-p5.md's step 1 record. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

# PASS / no blocker

三个原 BLOCKER 的核心问题均已修复。复审发现 **4 个 SHOULD_FIX、1 个 NICE_TO_HAVE、1 个 NEEDS_VERIFICATION**。其中 S3、S4 尚未完全关闭，B2 的重写还丢失了一项原有断言。

已核对分支 `p5-6a-commands`，HEAD 为 `9812d775ffbfc30b04b6d84890f390012b9d8fea`，父提交为 `d0377136f`。工作区干净，全程只读。

## 一、SHOULD_FIX

### 1. S3 — 截断的反向依赖树仍能隐藏 testkit

**SHOULD_FIX** — [check-product-features.sh:32,79–96](scripts/check-product-features.sh#L32)、[2-p5.md:322,399](docs/work/2-p5.md#L322)。

我使用真实 Cargo 输出，在内存中替换不同部分，独立复现了以下结果。Bash 3.2 和 5.3 的结果一致。

| 输入 | 退出码 |
|---|---:|
| 修复记录列出的五种错误根行 | 6，均符合预期 |
| `deve-core v0.0.0-` | **0** |
| `deve-core v0.0.0+` | **0** |
| `deve-core v0.0.0 (` | **0** |
| 正向根包替换为 `deve-model v0.0.0` | **0** |
| 强制 testkit，完整输出 | 4 |
| 强制 testkit，反向树仅保留完整根行 | **0** |
| 强制 testkit，反向树仅删除最后一行 | **0** |

最后一项尤其重要。真实 Cargo 输出中，`deve-core feature "testkit" (command-line)` 恰好位于最后一行。删除它后，根行、产品依赖关系及其他 feature 行仍然完整，脚本输出合法 JSON 并成功退出。

另外，版本正则的 `[-+][0-9A-Za-z.+-]*` 接受空后缀，违反 [Cargo manifest 版本规则](https://doc.rust-lang.org/cargo/reference/manifest.html#the-version-field) 和 [SemVer 2.0.0 第 9、10 条](https://semver.org/spec/v2.0.0.html)。

**影响** — 原有 malformed tree 应退出 6 的合同仍有反例。这里需要故障注入才能复现，未发现正常 Cargo 在当前仓库产生这种错误输出。

**最小修复** — 使用 Cargo 的 `--format '{p}|{f}|END'`，让反向树根行直接携带启用的 feature，并校验结束标记、目标包和完整版本。产品模式再核对正向根包为 `deve`。

我实际验证了三种产品 selection，正常根行均以 `||END` 结束，强制 testkit 后均以 `|testkit|END` 结束。`{f}` 的语义见 [Cargo tree 官方文档](https://doc.rust-lang.org/cargo/commands/cargo-tree.html#tree-formatting-options)。

### 2. B2 — Differential 重写丢失了原有 CommitInfo 断言

**SHOULD_FIX** — [oracle_commands/main.rs:394–419,485–494](crates/deve-core/tests/oracle_commands/main.rs#L394)、[2-p5.md:175,242](docs/work/2-p5.md#L175)。

旧版 `d0377136f` 第 294–300 行明确执行 `commit.expect("a new commit")`，并比较 admissions 的 ID。新版 `receipt()` 使用 `..` 丢弃整个 `commit`。

**具体反例** — 在 `Engine::command` 完成 `after_commit` 后，错误地将返回值中的 `commit` 清为 `None`，保留正确的 receipt 和签名。

此时：

- `request_status` 仍然返回相同 receipt。
- 签名次数、body 和两份 reference Ledger 判决全部正确。
- 新 differential 的所有断言均可通过。

例如固定用例 `proposal_sees_main`，我独立编码得到创建操作 ID 前缀 `909ba258cf7c`。即使返回值完全缺少这次 admission，当前测试仍然接受。

这违反 P5-4 的提交信息合同。`CommitInfo` 承载首次 admission 及其 target、branch，见 [commits.rs:23–46](crates/deve-ledger/src/store/commits.rs#L23)。

**最小修复** — 保留新的 receipt 比较，同时让 helper 返回 `commit`。当前生成历史没有 parked ops，成功创建应恰有一条 `{id, Target::Tree, branch}` admission，预签名拒绝应为 `None`。以后引入 wake 历史时再单独计算额外 admissions。

原 B2 要求的 detail、签名和 reference Ledger 比较已经成立。这是重写引入的覆盖回退。

### 3. S4 — 新增的 lookup 优先级测试未绑定到对应验收行

**SHOULD_FIX** — [flows.toml:2020,2281–2297](docs/acceptance/flows.toml#L2281)、[decode.rs:220–244](crates/deve-core/tests/commands/decode.rs#L220)。

新增 `field_error_precedes_request_lookup` 本身有效。它预置同一 request key 的终态记录，验证 `ReservedNode` 优先，并在重开后确认原记录保持不变。

但 `engine_decode_reserved_node` 仍然只绑定 `decode::reserved_node`。新增测试仅出现在 `commands_step1_tests` 汇总行。

**影响** — 单独执行 `engine_decode_reserved_node` 时，提前查询 request record 的错误仍可能获得该行的通过证据。完整汇总运行能发现这个错误。

**最小修复** — 将 `decode::field_error_precedes_request_lookup` 同时加入 `engine_decode_reserved_node.tests`。这符合 [验收矩阵的直接断言要求](docs/acceptance/README.md#L75)。

### 4. S4 — 非空 Whole 仍未证明 diff 零调用

**SHOULD_FIX** — [decode.rs:194–218](crates/deve-core/tests/commands/decode.rs#L194)、[flows.toml:3458–3474](docs/acceptance/flows.toml#L3458)。

新测试覆盖了空及非空 draft、两种 merge 值，并验证了字段错误、未读时钟和未留下记录。

仍有一个直接反例。在 `Whole` 字段检查中先运行一次 `diff_v1`，丢弃结果，再返回 `InvalidParams(None)`。当前测试可以继续通过。

**影响** — `engine_whole_before_v1` 所承诺的 `never runs a diff` 仍然只有源码结构支持，没有直接执行断言。当前实现确实没有调用 diff。

**最小修复** — 在 testkit 下为 diff 入口增加调用计数，四种 Whole 输入均断言调用增量为零。

## 二、NICE_TO_HAVE

### 5. S2 — 同一 grant 的多次撤销仍未进入 differential

**NICE_TO_HAVE** — [oracle_commands/main.rs:510–518](crates/deve-core/tests/oracle_commands/main.rs#L510)、[2-s2.md:818–831](docs/work/2-s2.md#L818)、[2-s1.md:209](docs/work/2-s1.md#L209)。

这是另一个直接回答“builder 违反规范而 differential 仍通过”的例子。

生成器对每个 grant 最多调用一次 `revoke`。若 builder 将每个 candidate 的 `revocations` 错误截断为首个 ID，现有 differential 及固定的 `refusal_order_and_scope` 都无法区分。

我独立构造了一个判别样例。

- 在 `store_S` 加入一个只授权 TEXT、仍绑定 K/P 的 grant。
- 对 `gH` 创建两条不同的并发撤销，intent 分别为 10002 和 10003，均以 `gH` 为 parent。
- 两个撤销 ID 的前缀分别为 `8405fef5`、`1dde1865`。
- 请求创建新目录。

正确结果为 `SigningRefused:Revoked`，其 `0x0013` detail 应按 ID 顺序包含两条撤销。独立编码计算得到正确 detail 为 114 字节，只保留一条时为 82 字节。

**最小修复** — 加入这个固定案例，或者让生成器偶尔对同一 grant 发出两次不同的撤销，并要求该 facet 命中。

这属于生成域的剩余边界。新版 oracle 本身能够正确表达这个结果。

## 三、NEEDS_VERIFICATION

### 6. 工作记录仍对链接和运行时内存作出过强断言

**NEEDS_VERIFICATION** — [2-p5.md:697](docs/work/2-p5.md#L697)、[apps/deve/src/main.rs:3–5](apps/deve/src/main.rs#L3)。

已确认：

- `apps/deve` 增加了 `deve-core` workspace dependency。
- 相对 `72ed4a690`，`Cargo.lock` 仅增加一条已有 workspace crate 的依赖关系。
- 当前产品入口没有构造 `Engine`。

但记录仍声称最终二进制链接了 `deve-core` 和 `ropey`，且运行时内存增量为零。现有材料不足以证明这两项。Cargo 官方也明确说明依赖树与实际构建之间没有严格等价保证。[Cargo tree — Feature Unification](https://doc.rust-lang.org/cargo/commands/cargo-tree.html#feature-unification)

**最小修复** — 将记录限定为已确认的三项事实，删除精确内存结论，或者补充同配置二进制及内存测量证据。

## 四、已关闭项的独立核对

### B1、B2、B3、S1

| 项目 | 复审结论 |
|---|---|
| B1 | 关闭。实际继承 `CRATE=deve-model` 执行矩阵命令，三种 selection 的反向根包均为 `deve-core`。 |
| B2 | 原 blocker 关闭。三类决策规定的签名、receipt、detail、status 与 reference Ledger 比较均已落实。另有上述 CommitInfo 回退。 |
| B3 | 关闭。Repository 目标被排除，proposal 可以看见 MAIN，显式 heads 先检查，随后求完整 L closure，再过滤树视图。 |
| S1 | 关闭。Lamport 高度仅沿 `parents` 计算，按 `(lamport, OpId)` 回放，循环移动被跳过。 |

[oracle/command.rs:58–168](crates/deve-core/tests/oracle/command.rs#L58) 与 [B5 §B.3](docs/work/1b-b5.md#L312)、[1a §3](docs/work/1a-semantics.md#L60) 一致。B5 的父节点可见性保证过滤后的树仍对自身 parents 闭合。

独立编码重算了新版并发 Move 固定案例。

| Move | Intent | OpId 前缀 |
|---|---:|---|
| X | 4000 | `154001ca62` |
| Y | 5000 | `569ab37f88` |
| Z | 6004 | `52cfbb4fc0` |

旧算法产生 X、Z、Y，新算法产生 X、Y、Z。后者最终将节点放入 TRASH，允许重新创建 `ROOT/taken`。符合 [Kleppmann 等，§3.4–3.5](https://martin.kleppmann.com/papers/move-op.pdf#page=6) 的时间戳升序语义。

### S2 — 独立重放生成器

使用独立的 B5 字节编码、SHA-256、SplitMix64 和集合模型重放全部 64 个种子。

| 指标 | 次数 |
|---|---:|
| 总步骤 | 1,536 |
| 创建命令 | 1,153 |
| Peer Move | 383 |
| 成功创建 | 103 |
| 需要 grant witness | 46 |
| 无需 grant witness | 57 |
| 多个同名持有者 | 10 |
| MAIN 拒绝仅 proposal 可见的 head | 10 |
| proposal 成功创建 | 23 |
| 仅沿 parents 计算 dominance 会改变选择 | 3 |

两个方法均达到全部 **13 个标签**。

固定的 `grant_dominated_through_auth_deps` 选中 intent 3000，新 grant 的 ID 前缀为 `d716015e`，大于旧 `gH` 的 `176cb959`。只沿 parents 选择会错误选中旧 grant。该控制具有实际判别能力。

### S4 — 签名计数确实观察到了引擎签名

**是，同一线程。** 实际调用链为：

```text
Engine::command
→ Store::settle_command
→ command_transaction
→ run_prepared
→ Trial::run
→ Plan::sign
→ Signer::sign_op_body
→ SIGNATURES.with(...)
```

[engine.rs:157–180](crates/deve-core/src/engine.rs#L157)、[store/command.rs:429–434,496–508](crates/deve-ledger/src/store/command.rs#L496)、[command/mod.rs:234–236](crates/deve-core/src/command/mod.rs#L234) 之间没有线程切换。`DeviceSigner + Send` 允许跨线程移动，并不会自动创建线程。

[signing.rs:55–81](crates/deve-core/tests/commands/signing.rs#L55) 还有成功签名后计数为 1 的正向断言。符合 Rust 的 [LocalKey 语义](https://doc.rust-lang.org/std/thread/struct.LocalKey.html)。

其余 S4 修复中，重开后的树读取、原节点身份和位置、冲突名称排除、typed field priority 均已落实。

### S5、S6、V2 和工作记录

| 核对项 | 结果 |
|---|---|
| S5 两条 apps 行 | 均为 required，`reuse = false`，原文命令均通过 |
| S6 `engine_tree_node_not_in_base` | 已绑定，检查 detail、重开后的 receipt 和完整树视图 |
| V2 | JSON 保证已明确限定，两个 Bash 版本的非 NUL 控制字符和 Unicode 往返通过，符合 [RFC 8259 §§7–8](https://www.rfc-editor.org/rfc/rfc8259.html#section-7) |
| 产品脚本五个控制 | 独立复现 `2, 4, 2, 6, 6` |
| 单测试绑定 | 30 行、30 个不同的 commands 键 |
| `commands_step1_tests` | 43 个精确键，与现有二进制 `--list` 吻合 |
| 工作记录测试清单 | commands 38、oracle_commands 5，名称吻合 |
| 三份源码 SHA-256 | 均与 `0ae39a57c` 完全一致，记录前缀正确 |
| 两份前次审查摘要 | 与提交的审查正文一致 |

## 五、验证边界

本次独立执行了只读源码核对、提交及 SHA-256 比较、现有二进制测试清单核对、真实 Cargo feature 实验、脚本故障注入、独立字节编码及全部种子模型重放。

没有修改文件、重新编译 Rust、运行会建立临时数据库的测试，或实际实施 Rust 源码 mutant。用户提供的 1,021 项 workspace 测试结果及源码变异记录作为已有证据保留。Git 可以证明当前恢复后的文件内容，无法独立证明每次历史变异的执行过程。

**最终判断：PASS / no blocker。** 建议优先补齐 S3 的截断控制与 B2 的 CommitInfo 断言，再完成两项 S4 验收证据修补。
