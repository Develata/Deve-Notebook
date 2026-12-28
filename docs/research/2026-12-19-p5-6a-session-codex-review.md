> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Review of P5-6 branch A, the session (D69), `3db500568..4fd02efc7`, all written by Claude, by `codex-reviewer` (`gpt-6.3-astra`, max, read-only, on an archive of the commit). BLOCKED: one blocker, B1, an acceptance row whose outcome contradicted a test it binds (the code was right). B1, S1 to S4, N1 and N2 were fixed by Claude in the next commit; V1's evidence is in the work item's record. The review is in Chinese, as the reviewer wrote it.

# 审查发现

## BLOCKER

### B1 — 生命周期验收行与其绑定的测试直接矛盾

**位置**　`docs/acceptance/flows.toml:2062–2086`，`crates/deve-core/tests/commands/session.rs:257–277`

验收行 `engine_session_author_lifetime` 承诺，所有打开时没有作者的会话，对任何作者的命令都返回未记录的 `AuthorNotBound`。

但它绑定的 `another_key_has_no_author` 明确断言：

- D2 会话的 `author()` 为 `None`。
- 命令返回 `CommandNeedsHostSession`。

后者符合 S2 §1.3（`docs/work/2-s2.md:98–100`）。此外，未初始化仓库还有优先于会话检查的 `NotInitialized`，见 S2 第 1492 行。

同一行还把已绑定作者的结果概括为提交或 `SigningRefused:Revoked`，遗漏了租约、能力范围及普通命令前置条件引起的其他结果。

**影响**　即使全部绑定测试通过，这条 `required` 行仍然无法证明其声明。按照 `docs/acceptance/README.md:3–8,75–79` 的验收语义，我将其判定为正式验收阻塞项。

**最小修复**　在 outcome 中明确限定已初始化仓库、host-key 会话、通过其他前置检查的新请求，并将其他密钥的结果单独写明。保留现有测试和重发优先规则。

## SHOULD_FIX

### S1 — 差分测试没有独立保存预期的会话密钥

**位置**　`crates/deve-core/tests/oracle_commands/main.rs:115–120,364–371,449–453,505–509,652`

`Held` 独立保存了 oracle 推导的作者，但没有保存调用 `open` 时传入的预期密钥。

随后三处期望值直接取自被测对象的 `session.key()`：

- oracle 的 `session_key`；
- 独立查询回执时使用的 `creating_key`；
- 计算新会话作者时使用的密钥。

例如，仅让 D1 的 `key()` accessor 错误地返回 D2，二者在这里都是无作者的非主机会话，现有差分比较无法保证发现这个 accessor 回归。

**影响**　作者推导具有独立性，但会话值的整体比较没有达到相同标准。

**最小修复**　在 `Case::open` 保留输入密钥，直接断言 `session.key() == expected_key`。后续 oracle 和状态查询也使用保存的预期值。

### S2 — 实施记录夸大了差分历史的实际覆盖

**位置**　`docs/work/2-p5.md:736`，`crates/deve-core/tests/oracle_commands/main.rs:554–584`

记录声称每个场景在初始授权后打开两个会话。实际代码是：

```rust
sessions.extend([case.open(key("K")); 2]);
```

普通函数调用作为数组重复表达式的操作数只求值一次，其结果被复制。这里实际调用一次 `open`。[Rust Reference 的数组表达式规则](https://doc.rust-lang.org/reference/expressions/array-expr.html)

我还按源码的 SplitMix64 和分支消费顺序，在内存中独立复算了三个固定种子的生成过程。

| Seed | 命令阶段新增授权 | 撤销 | 重开主机会话 |
|---|---:|---:|---:|
| 12 | 0 | 2 | 7 |
| 32 | 1 | 0 | 5 |
| 49 | 3 | 1 | 0 |

这是生成顺序的复算，未执行 Rust 测试。

**影响**　记录把整组种子的覆盖描述成了每个场景都具备的覆盖。`Session` 当前具有值语义，复制本身没有显示出功能错误。

**最小修复**　将两个槽位分别初始化，或者如实写成一次打开、两个副本。把随机重开、授权和撤销描述为跨种子的整体覆盖。

### S3 — `app_rejected_first_genesis` 对另一份配置的承诺超出了绑定测试

**位置**　`docs/acceptance/flows.toml:2267–2282`，`apps/deve/src/identity_tests/bootstrap.rs:127–171`

唯一绑定的测试在同一个 Store 上执行：

```rust
let good = first(&r, 5, 2);
submit(&mut s, 5, 2, vec![good.clone()]);
```

它证明另一把设备密钥、另一请求 ID 的 genesis 可以提交，也检查了原拒绝回执的重发和后续 genesis 不留记录。

但它没有创建另一份配置，也没有通过另一份配置实际运行 `init`。

真正执行这一操作的测试位于 `apps/deve/src/identity_tests/initialization.rs:1000–1012`，只绑定到了另一条验收行。

**影响**　如果另一份配置的初始化流程发生回归，本行仍可能通过。

**最小修复**　将该 initialization 测试也绑定到本行，或者把 outcome 收窄到另一设备密钥和请求 ID 的 genesis。

### S4 — 脚本勘误对参数模式的描述仍不够准确

**位置**　`docs/work/2-p5.md:399`，`scripts/check-product-features.sh:82–95,110–118`

脚本只有在第一个参数恰好是 `-p` 时，才把期望的正向树根限定为指定包名。否则使用通用包名正则。

另外，缺少检查目标时，product 模式返回 3，带参数的 control 模式会记录正向树并成功返回。

我使用内存中的 Cargo 替身执行了原脚本，结果如下。

| 输入情形 | 实际退出码 |
|---|---:|
| Cargo 失败 | 2 |
| Cargo 无输出 | 6 |
| 倒置树根的 `END` 被截断 | 6 |
| 根特性列表包含 `testkit` | 4 |
| 单独的特性行包含 `testkit` | 4 |
| 无参数，缺少目标 crate | 3 |
| `-p deve`，缺少目标 crate | 0 |
| 错误树根，`-p deve --no-default-features` | 6 |
| 相同错误树根，`--no-default-features -p deve` | 0 |

**影响**　新增文字把脚本在规定调用方式下成立的行为写成了普遍保证。当前验收矩阵中的七个相关调用都设置了 `CRATE=deve-core`，规定的调用顺序也没有触发上述差异。

**最小修复**　在第 399 行明确限定 product 模式和以 `-p` 开头的规定调用形式。第 322 行关于完整根行及结束标记的改动可以保留。

## NICE_TO_HAVE

### N1 — 测试辅助函数丢弃了请求 ID 的后 15 字节

**位置**　`crates/deve-core/tests/commands/main.rs:216–234`

`run` 将完整 `RequestKey` 中的请求 ID 压缩为 `k.request_id[0]`，随后由 `run_in` 重建 `[n; 16]`。

当前调用者都采用重复字节的 ID，因此没有发现现有用例受影响。未来两个首字节相同的不同请求会被辅助函数错误地合并。

**最小修复**　让 `run_in` 接受完整 `[u8; 16]`，需要重复字节的测试在调用处构造它。

### N2 — 两条应用验收行可以进一步精确化

**位置**　`docs/acceptance/flows.toml:2250,2286–2292`

- `app_uninitialized_store_refuses` 应采用规范中的“非 bootstrap-eligible entry”。两个 genesis grant 组成的 entry 仍可提交，见 `apps/deve/src/identity_tests/entries.rs:54–61`。同时应写明命令成功发生在重新打开会话之后。
- `init_terminal_refusal_kept` 的测试确实覆盖 rejected 和 conflict，但引用的 P5 条款仅明确描述 rejected。`docs/work/2-p4b.md:159` 同时规定了这两种结果，更适合作为依据。

**最小修复**　修正上述措辞及引用。另可在 `initialization.rs:978–981` 显式断言注入结果为 rejected receipt，使测试自身固定前提。

## NEEDS_VERIFICATION

### V1 — 新记录中的执行结果没有独立证据

**位置**　`docs/work/2-p5.md:733,737–745`

以下内容只能确认文档作出了声明：

- 两条最终产品 Clippy 命令通过；
- 八组 mutation 被指定测试捕获；
- 变异恢复后的 SHA-256 一致；
- 两个测试目标恢复后通过。

本次提供的归档没有对应执行回执。我遵守只读要求，没有运行会产生构建输出的 Cargo、nextest 或验收命令，也没有修改源码执行 mutation。

**最小修复**　提供绑定到当前候选提交的原始运行结果、各 mutation 的失败测试及恢复校验值。缺少这些证据时，应保持未验证状态。

---

# 已核实的其余结论

## 1. Session 的值语义

`crates/deve-core/src/command/mod.rs:26–47` 和 `engine.rs:139–146` 显示：

- `Session` 仅包含 `SignerKey` 和 `Option<ActorId>`。
- 两种 ID 均为固定长度的 32 字节数组包装类型。
- 字段为 `pub(crate)`，外部 host crate 无法直接构造字段。
- 不持有 Engine 借用或堆分配。
- `session.rs:93–102` 包含 `Send + Sync + Copy + 'static` 的编译期约束和实际线程传递测试。

这些判断符合 Rust 的[可见性规则](https://doc.rust-lang.org/reference/visibility-and-privacy.html)及[自动 trait 推导规则](https://doc.rust-lang.org/reference/special-types-and-traits.html#auto-traits)。

## 2. 已实现命令的结算顺序

对 `doc.create` 和 `dir.create` 的正常执行路径，静态追踪结果如下。

| 顺序 | 实现位置 |
|---|---|
| 字段检查 | `deve-core/src/engine.rs:157–162` |
| 仓库检查 | `deve-ledger/src/store/command.rs:130–134` |
| 记录查询、原回执或冲突 | `store/command.rs:170–172` |
| 未初始化检查 4c | `store/command.rs:173–181` |
| 会话检查 | `deve-core/src/command/mod.rs:175–180` |
| 当前授权及命令状态 | `command/mod.rs:181–194`，`command/tree.rs:67–131` |
| 未记录结果回滚、终态结果写入 | `store/command.rs:189–244` |

时钟在进入 Store 前采样一次，租约判断使用该固定值。S2 的 4c 勘误已经纳入上述顺序。尚未实现的方法仍存在原有的 `NotImplemented` 分支，没有把它们计入完整结算覆盖。

## 3. 固定测试与差分测试

六个指定生命周期场景都有对应测试，第二作者使用 fixture `E` 表示。

| 场景 | `tests/commands/session.rs` |
|---|---|
| 唯一授权撤销及终态拒绝 | 107–129 |
| 第二授权命名另一作者 | 134–152 |
| 第二授权仍命名 P，检查实际选中授权 | 156–172 |
| P 被撤销，另一作者获得授权 | 177–191 |
| 首次授权前打开的会话 | 196–225 |
| 撤销后的原回执重发 | 231–255 |

Oracle 的作者集合由 `tests/oracle/command.rs:172–202` 独立扫描已接纳操作计算。三个新增 facet 均有实际计数和最终断言，见 `oracle_commands/main.rs:672–720`。

如果 oracle 改回每条命令重新推导作者，三个生命周期 facet 的成立条件将无法同时满足。其断言具有实际辨别力。密钥预期值的独立性仍需修复 S1。

## 4. Testkit、应用绑定与 P6 边界

- `Engine::settle_command` 及其三个专用 imports 已同时受 `cfg(feature = "testkit")` 控制，见 `engine.rs:10–11,195–210`。[Rust 条件编译规则](https://doc.rust-lang.org/reference/conditional-compilation.html#the-cfg-attribute)
- 脚本使用的 `{f}` 确实表示包启用的特性列表，`normal,build,features` 的选择符合预期。Cargo 官方也明确说明依赖树不能保证完全等同于实际编译图。[Cargo tree 官方文档](https://doc.rust-lang.org/cargo/commands/cargo-tree.html)
- 五个应用库测试均已绑定。`binary = "deve"` 正确，即使库目标名为 `deve_app`。[nextest 官方 Binary ID 定义](https://nexte.st/rustdoc/nextest_metadata/struct.RustBinaryId)
- `docs/work/2-p5.md:747–750` 将 host 自身密钥证明之后的作者读取时点明确留给 P6。归档中没有修改 S2，也没有发现新增的 `session.bind` 协议实现替 P6 作出这一选择。

# Verdict — BLOCKED

**阻塞原因是 B1 的正式验收承诺与其测试结果相互矛盾。** 建议同时修复 S1–S4，再进行针对性复审。

本次只读核对了全部 15 个变更文件，并在内存中验证补丁正反两个方向的 Git blob ID 前缀。四条新增验收行的 14 个测试名及引用锚点均能定位到对应源码和文档。

未覆盖的范围包括主动寻找授权绕过或会话滥用路径、多引擎间会话隔离的安全验证、真实 Cargo 构建、Rust 测试、mutation 重放、完整验收矩阵及提交历史真实性。因此，本报告不构成授权安全签字或合并批准。
