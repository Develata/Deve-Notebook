> Record. Review of Claude's work for P5-6 step 1 (`cc6f5be86` and `a2dd74be6` the command oracle and its differential, `8f74aaf20` the row bindings and scripts, `d0377136f` the record) by `codex-reviewer` (`gpt-6.3-astra`, max, read-only). BLOCKED, three blockers: B1 (`product_features` inherited `CRATE`), B2 (the differential compared only codes and admitted IDs), B3 (the oracle's visibility ignored B5 §B.3). Fixed by Claude in the review-fix commit, with the should-fixes; the disposition of each item is in 2-p5.md's step 1 record. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

**审查结论：BLOCKED，3 个 BLOCKER。建议修复后进行针对性复审。**

已核对 `p5-6a-commands`，HEAD 为 `d0377136f`，基线为 `72ed4a690`。工作区干净，全程只读。以下发现针对 Claude 编写的 oracle、验收绑定、脚本和工作记录。`0ae39a57c` 仅用于核对这些产物实际验证了什么。

## 一、BLOCKER

### B1 — 产品 feature 检查可以检查错误的 crate 并通过

**BLOCKER** — [flows.toml:2056–2070](docs/acceptance/flows.toml#L2056)、[check-product-features.sh:26](scripts/check-product-features.sh#L26)、[environment.rs:4–58](tools/acceptance/src/environment.rs#L4)。

实际 Cargo 上复现了以下结果。

| 调用 | 退出码 |
|---|---:|
| `scripts/check-product-features.sh -p deve --features deve-core/testkit` | 4 |
| `CRATE=deve-model scripts/check-product-features.sh -p deve --features deve-core/testkit` | **0** |
| `CRATE=deve-model scripts/check-product-features.sh` | **0**，三个 selection 均检查了 `deve-model` |

五条故障控制都显式设置了 `CRATE=deve-core`，正向行没有。验收工具清除了 `CARGO`，却继承了 `CRATE`，同时 JSON 解析器只检查证据结构，不验证反向依赖树的目标。

因此，当产品 manifest 将来错误开启 `testkit` 时，带有上述环境变量的正向检查可以误过，五条负向控制仍然全部通过。

**指纹核对** — [inputs.rs:429–458,499–557](tools/acceptance/src/inputs.rs#L429) 确实覆盖全部 workspace member manifests、根 manifest、lockfile 和脚本。**修改 manifest 会使缓存失效。** 但这里的 `CRATE` 没有进入指纹，错误检查产生的成功结果还有被复用的风险。

**最小修复** — 正向行同样固定 `CRATE=deve-core`，保留研究脚本的 override 能力。增加继承 `CRATE=deve-model` 的负向控制，验证实际检查目标。

### B2 — Differential 缺少合同要求的完整决策和 reference Ledger 验证

**BLOCKER** — [2-p5.md:341](docs/work/2-p5.md#L341)、[oracle/command.rs:27–36](crates/deve-core/tests/oracle/command.rs#L27)、[oracle_commands/main.rs:274–324,429–442](crates/deve-core/tests/oracle_commands/main.rs#L274)。

实际比较对象如下。

| 决策 | Differential 实际比较 | 未比较 |
|---|---|---|
| Unrecorded | 错误码 | 是否留下 claim、record，是否签名 |
| Refused | 错误码 | detail、`failing`、签名行为 |
| Committed | `commit.admissions[].id` 与预期 OpId | 实际 frame、receipt、`new`、detail、独立 Ledger 判决 |

OpId 比较在共享编码器正确的前提下，对 `grant`、`parents`、`auth_deps` 和 body 有相当强的间接约束。但 `CommitInfo.admissions` 明确包含被唤醒的操作，见 [commits.rs:36–46](crates/deve-ledger/src/store/commits.rs#L36)，其语义与请求自己的操作列表不同。

有一个当前种子已经抵达的具体反例。独立重放得到 seed 0、step 23 的 `dir.create(ROOT,"a")` 有两个同名持有者。若该路径错误地只返回一个持有者，differential 仍通过。现有固定的 `name_exists_lists_holders` 测试使用的是 `DocCreate`。

此外，两份 frame 送入 reference `Ledger` 的步骤完全缺失。成功后 `World` 直接插入自己预测的操作。

**影响** — S2 §2.5、§2.6、§2.7 和 erratum §1.6 所要求的多项可观察结果可以发生回归而保持绿色。工作记录第 699 行对比较范围的表述过强。

**最小修复** — 在 oracle 中独立构造预期 detail 和 receipt 语义，捕获实际签名 body，比较实际请求操作及签名次数。在相同历史前缀上分别向两个独立 reference Ledger 投递两方 frame，比较判决。拒绝路径至少检查 `failing == None`、完整 detail 和独立的 request status。

### B3 — Oracle 的 branch visibility 判定错误，MAIN 内也有反例

**BLOCKER** — [oracle/command.rs:54–64,85–109,270–290](crates/deve-core/tests/oracle/command.rs#L54)，违反 [B5 §B.3](docs/work/1b-b5.md#L314) 和 [S2 §2.1](docs/work/2-s2.md#L614)。

当前判断为：

```rust
Some(op) if !governance(op) && op.branch == c.branch
```

其中 `governance()` 只识别 Grant 和 Revocation。

| 历史与请求 | S2 要求 | Oracle |
|---|---|---|
| `store_S + AN3`，MAIN，base `{AN3}`，ROOT 下创建新名称 | `UnknownBase` | `Plan` |
| `store_S`，proposal B，base `{m1}`，创建目录 | 可以签名 | `UnknownBase` |

第一例的 `AN3` 是 [B5:508](docs/work/1b-b5.md#L508) 已明确 admitted 的 MAIN Anchor。它属于 Repository，没有 branch view。这一反例完全落在当前 oracle 声明的 MAIN 范围内。

第二例甚至已经存在于 [tree_create.rs:6–22](crates/deve-core/tests/commands/tree_create.rs#L6)，但没有进入 differential。

此外，`created_in_b` 使用未过滤的 L closure，`tree_heads()` 和 `tree()` 也没有 branch 参数。

**影响** — 以后接入合法的 Anchor 或 proposal 历史时，oracle 会给出错误答案。当前生成器永远发现不了这一点。

**最小修复** — 独立实现 B5 的可见性谓词，排除所有 `Target::Repository`，允许 proposal 看见 MAIN。先验证显式 heads，再求完整 `closure_L`，最后过滤视图。对 B、C 和树的 R heads 一致应用。固定加入上述两个反例。

## 二、SHOULD_FIX

### S1 — 并发 Move 的回放顺序错误

**SHOULD_FIX** — [oracle/command.rs:103–142](crates/deve-core/tests/oracle/command.rs#L103)、[1a-semantics.md:63–69](docs/work/1a-semantics.md#L63)。

Oracle 每次取当前可执行操作中 OpId 最小的一个。冻结语义要求按 `(lamport, OpId)` 排序回放。

我用独立的 B5 字节编码计算了一个反例。在 `store_S` 上，用 `D1/P/g1` 对同一已有节点 `m1` 构造以下 Move。

| 操作 | Intent | Parents | 目的位置 | OpId 前缀 |
|---|---:|---|---|---|
| X | 4003 | `{m1}` | ROOT / interim | `9cdc1d98` |
| Y | 4004 | `{m1}` | ROOT / taken | `c56da66c` |
| Z | 4005 | `{X}` | TRASH / interim | `1a81ae48` |

Oracle 顺序为 X、Z、Y，最终 `taken` 被占用。规范顺序为 X、Y、Z，最终节点在 TRASH。随后以 `{Y,Z}` 为 base 创建 `ROOT/taken`，两方分别给出 `NameExists` 和成功。

当前生成器只生成串行树，因此现有种子不受影响。原论文也明确要求效果等同于时间戳升序回放，见 [Kleppmann 等，§3.4–3.5](https://martin.kleppmann.com/papers/move-op.pdf#page=6)。

**最小修复** — DFS 计算 Lamport 高度，按冻结的时间戳排序，加入这个三操作反例。

### S2 — “Every modelled outcome reached”只保证 12 个标签出现

**SHOULD_FIX** — [oracle_commands/main.rs:156–216,328–470](crates/deve-core/tests/oracle_commands/main.rs#L328)、[2-p5.md:699](docs/work/2-p5.md#L699)。

我独立实现了生成器重放和 B5 编码，得到：

| 指标 | 次数 |
|---|---:|
| 总步骤 | 1,536 |
| 实际命令 | 1,158 |
| Peer Move | 378 |
| 成功提交 | 87 |
| 需要携带 grant witness | 37 |
| 可以省略 grant witness | 50 |
| `ClockUnavailable` | 7 |
| `SigningRefused:Revoked` | 4 |

12 个标签确实都出现了，两个创建方法实际上也分别达到过这些标签。这项非空覆盖检查有价值。

但第 435–470 行合并两个方法计数，手写标签列表也无法发现新增但未列入的 outcome。四次 `Revoked` 全部来自 seed 54，且都是同一种零期限 near-candidate。

更重要的是，治理操作的 `auth_deps` 永远为空。将 grant dominance 错误地改成只沿 `parents` 判断，当前生成器和固定的 grant selection 测试都无法区分。

具体反例是复制 `gH`，将 intent 改为 3002，保留 `parents={g1}`，设置 `auth_deps={gH}`。独立计算的新 ID 前缀为 `92d42459`，旧 `gH` 为 `176cb959`。只看 parents 会选旧 grant，正确的 L dominance 必须选新 grant。

**最小修复** — 加入这类固定判别样例，对方法、决策类别、关键授权条件和 witness 条件分别计数。记录中将保证准确限定为当前 12 个结果标签均出现。

### S3 — 脚本仍会接受明显截断的 Cargo tree

**SHOULD_FIX** — [check-product-features.sh:74,86](scripts/check-product-features.sh#L74)、[2-p5.md:322,399](docs/work/2-p5.md#L322)。

使用内存中的假 Cargo，正向树返回有效的 `deve` 和 `deve-core` 根行，反向树只返回：

```text
deve-core v
```

研究原版和落地版都退出 **0**。第 86 行的 glob 允许版本为空，第 74 行也允许第一行之后才出现符合条件的版本文本。

**影响** — 截断的反向树可以隐藏 `testkit`，违反 malformed tree 应退出 6 的约定。这个问题继承自研究脚本，JSON 增量没有引入它。

**最小修复** — 单独验证首行的 crate 名和完整版本，在产品模式核对反向树确实包含选中的产品依赖关系。加入截断根行和错误根行控制，并同步修订研究依据。

### S4 — 八条 required 行的断言弱于 outcome

**SHOULD_FIX** — [flows.toml](docs/acceptance/flows.toml) 对应行，及以下绑定测试。

| 行 | 当前证据的缺口 | 最小修复 |
|---|---|---|
| `engine_signing_session` 1361、`engine_lease_deadline` 1380、`engine_clock_unavailable` 1418 | [signing.rs:39–79,117–155,189–211](crates/deve-core/tests/commands/signing.rs#L39) 验证错误及记录，但先签名再丢弃结果也能通过 | 使用计数 signer，拒绝路径断言零次签名 |
| `engine_resend` 1437、`engine_request_id_conflict` 1456 | [settle.rs:12–55](crates/deve-core/tests/commands/settle.rs#L12) 检查 receipt、tip 和操作总数。错误的名称或节点仍可保持总数为 6 | 重开后读取树，确认唯一的原始 ID、名称和位置，排除替代效果 |
| `engine_decode_reserved_node` 2276 | [decode.rs:4–36](crates/deve-core/tests/commands/decode.rs#L4) 用 panic clock 验证早于读时钟，未验证早于 request lookup | 预置同 ID 的冲突记录，验证字段错误仍优先 |
| `engine_field_priority` 2524 | [decode.rs:179–192](crates/deve-core/tests/commands/decode.rs#L179) 只观察 typed `FieldError`，没有观察 wire `-32602` | engine 行写明类型和 reason，将实际错误码映射保留给 P6 IPC 行 |
| `engine_whole_before_v1` 3448 | [decode.rs:195–216](crates/deve-core/tests/commands/decode.rs#L195) 仅测试空 `Whole`，没有观察 diff 调用次数 | 加非空输入以及 diff 零调用断言 |

其中 `-32602` 是 JSON-RPC 响应错误对象的数值字段，见 [JSON-RPC 2.0 §5.1](https://www.jsonrpc.org/specification#error_object)。交接文件第 28 行也明确将 wire 映射交给 P6。

### S5 — 两条已经到期的产品隔离检查仍是 planned

**SHOULD_FIX** — [flows.toml:1963–1996](docs/acceptance/flows.toml#L1963)、[2-p5.md:320–322,385,702](docs/work/2-p5.md#L320)。

- `apps_without_test_limits`
- `apps_no_test_limit_callers`

两条命令我都按矩阵原文执行了，均满足退出条件。它们已经具备执行环境，`apps/deve` 也已经接入 `deve-core`，工作记录却没有说明推迟原因。

默认矩阵只执行 required bindings，因而目前缺少三层隔离中的第二层持续检查。

**最小修复** — 两行升为 required，保持现有的 `reuse = false`。

### S6 — 创建命令已有的拒绝顺序证据没有充分绑定

**SHOULD_FIX** — [flows.toml:1701,2356–2398,2543](docs/acceptance/flows.toml#L2543)、[2-p5.md:702](docs/work/2-p5.md#L702)。

`engine_tree_node_not_in_base` 推迟到所有方法完成，理由不足。[tree_create::containment_before_state](crates/deve-core/tests/commands/tree_create.rs#L189) 已经验证了在 C 中存在、在 B 中缺失的节点返回 `NodeNotInBase`，检查了 detail，并复核重开后的树。

`engine_tree_refusal_order` 也有这部分现成证据，记录没有单独说明其推迟。`engine_priority_conflict` 已有 `NameExists` 胜过 `ClockUnavailable` 的实例。

另一方面，`engine_priority_authorization` 和 `engine_priority_g9` 对创建命令同样适用。[temp_graph.rs:58–85](crates/deve-core/tests/commands/temp_graph.rs#L58) 直接构造 32,768 个合成 parent ID，验证了 graph seam，尚未验证真实创建命令中的授权、G9 和签名顺序。

**最小修复** — 立即绑定现有的创建命令证据。对尚未实现的方法拆出后续行，保留完整优先级和真实宽 frontier 的待验证项。

### S7 — 应用层 bootstrap 切换没有独立的矩阵证据

**SHOULD_FIX** — [2-p5.md:31,224–230,700](docs/work/2-p5.md#L224)、[flows.toml:2158–2213](docs/acceptance/flows.toml#L2158)。

C7 明确包含 `apps/deve` identity store 的切换。当前三个 C7 绑定都只经过 `deve-core`。工作记录的负向控制 7 恰好证明，应用层可以绕开 bootstrap rule，同时核心层测试仍然通过。

记录对工具限制的判断正确。[nextest RustBinaryId](https://nexte.st/rustdoc/nextest_metadata/struct.RustBinaryId) 将 lib 测试标识为包名，当前 [matrix.rs:372–375](tools/acceptance/src/matrix.rs#L372) 要求 `package::target`。

**最小修复** — 增加应用层独立绑定。可以使用集成测试入口，或能验证实际执行测试名称和结果的 automated command。保留 workspace gate。

## 三、NEEDS_VERIFICATION

### V1 — Session lifetime 与交接文件存在实质语义冲突

**NEEDS_VERIFICATION** — [S2:66–68,98–106](docs/work/2-s2.md#L66)、交接文件第 30 行、[oracle/command.rs:156–170,262–269](crates/deve-core/tests/oracle/command.rs#L156)。

S2 要求在 session 打开时确定 author，并保持到 session 结束。交接文件明确要求在当前 cut 计算。Oracle 和 builder 都采用后者。

考虑 K 在只有 `gH` 时建立 session，绑定 P。随后同一 session 内撤销 `gH`，再发一个全新、无名称冲突的创建请求。

| 解释 | 判决 |
|---|---|
| S2 session lifetime | `SigningRefused:Revoked`，记录 |
| 当前 cut 重新绑定 | `AuthorNotBound`，不记录 |

现有 [receipt_after_revocation](crates/deve-core/tests/commands/signing.rs#L214) 在撤销后重新打开引擎，生成器也只在命令循环之前撤销 grant，均无法裁决这个差异。

**最小修复** — 明确 P5 当前调用是否等价于每次新开 session。若要覆盖持续 session，由 owner 统一 S2 与交接语义并加入同一 session 内的撤销及增授测试。不能从两份实现的一致性推导该选择正确。

### V2 — 任意字节输入的 JSON 保证不成立

**NEEDS_VERIFICATION** — [check-product-features.sh:32–55](scripts/check-product-features.sh#L32)、[验收 README:238–257](docs/acceptance/README.md#L238)。

有效 UTF-8 文本的转义检查通过。但注入非法字节 `0xff` 后，脚本可以退出 0 并输出非法 UTF-8 JSON。注入 `x\0y` 时，Bash command substitution 会把它变成 `xy`。

验收解析器能阻止前者，无法恢复后者。JSON 的控制字符和 UTF-8 要求见 [RFC 8259 §§7–8](https://www.rfc-editor.org/rfc/rfc8259.html#section-7)。

**最小修复** — 将脚本保证明确限定为不含 NUL 的合法 UTF-8 Cargo 文本。若 malformed 输入合同包括任意字节，则必须在 Bash 字符串捕获之前检查字节流。没有发现正常 Cargo 输出触发这一问题。

### V3 — 验收工具自身仍假设旧 lane

**NEEDS_VERIFICATION** — [tools/acceptance/tests/check/clauses.rs:391–403](tools/acceptance/tests/check/clauses.rs#L391)、[README:273–276](docs/acceptance/README.md#L273)。

工具测试读取真实矩阵，并断言 `diff_v1_tests`、`product_features` 的 lane 均为 `external`。当前两个断言的前提均已失效。前一个问题在基线上就存在，本步又改变了后一个。

**最小修复** — 在配套验收工具更新中，将旧合同场景改为自包含 fixture，并运行该独立工具的测试套件确认。这里没有将其计作本步新增的独立 blocker。

## 四、NICE_TO_HAVE

**NICE_TO_HAVE** — [2-p5.md:696–713](docs/work/2-p5.md#L696) 的记录精度。

- 第 696 行能证明新增 workspace 依赖，`Cargo.lock` 没有增加第三方包。[main.rs:3–5](apps/deve/src/main.rs#L3) 仍为占位入口。`cargo tree` 无法证明最终二进制实际保留了哪些代码，亦不能证明运行时内存增量严格为零。建议写成当前产品路径未构造 Engine。参见 [Cargo tree 官方说明](https://doc.rust-lang.org/cargo/commands/cargo-tree.html#feature-unification)。
- 第 700 行遗漏了 [initialization.rs:961–1014](apps/deve/src/identity_tests/initialization.rs#L961) 实质扩充的 `terminal_refusal_keeps_the_frozen_request_and_replacement_keys_are_refused`。它覆盖另一配置成功初始化及原 `init.request` 保留。
- 第 701 行说 `commands_step1_tests.control` 是下方整份列表。实际 [flows.toml:2013](docs/acceptance/flows.toml#L2013) 只引用 lease deadline mutant。`control` 是可选的单个引用，记录应按实际内容描述。
- 第 690 行的提交顺序可核实。Claude 何时首次阅读 builder，以及第 713 行两方恢复文件的 SHA-256 是否完全一致，不能仅由 Git 历史证明。建议附上原始运行记录的可追溯位置。

## 五、其余核对结果

### Oracle 在现有受限输入域内

对于 MAIN、串行 Move、已 admitted 的治理操作、小 body 和固定授权前缀：

- `closure_L` 同时遍历 `parents` 和 `auth_deps`，正确。
- 当前可见树的 R heads 计算在该范围内正确。
- 单一 author 判定符合交接文件的当前 cut 解释。
- grant 的资格过滤、排除撤销、排除被支配候选后取最小 ID，逻辑正确。
- 毫秒向下取秒、严格小于 deadline、零期限无需时钟、`ClockUnavailable` 优先级，以及 `Revoked → LeaseExpired → NoGrant` 均符合 S2。
- 创建 Move 只有 grant 一个额外 witness 时，`auth_deps` 最小化正确。
- 创建命令的 containment、placement、directory、duplicate name、authorization 顺序正确。

独立编码重算的 T1、T2 request digest 和 OpId 均与固定向量吻合。

### Wiring

`cc6f5be86`、`a2dd74be6` 的变更顺序和内容符合记录。`5987066fd` 删除两个测试入口的 gate 有 step 2 的 self dev-dependency 支撑。`73cb1772a` 保留了 `mod command`、command exports 和原有 `diff` 条件可见性。

Cargo 对 dev-dependency feature 的隔离规则支持该配置，见 [Cargo resolver 官方文档](https://doc.rust-lang.org/cargo/reference/resolver.html#feature-resolver-version-2)。

已使用源码、矩阵以及现有测试二进制的 `--list` 交叉核对：

| 绑定 | 结果 |
|---|---|
| `commands` | 37 个名称吻合 |
| `oracle_commands` | 1 个名称吻合 |
| `commands_step1_tests` | 38 个不同的精确键吻合 |
| `diff_v1_tests` | 19 个键吻合，包括新增的 `defect_on_inconsistent_base` |
| 单测试绑定 | 29 行、29 个不同的 `commands` 键 |

### 其余 21 个单测试绑定

逐项检查后，下列绑定对其当前 outcome 有足够的直接断言。表内省略共同前缀 `engine_`。

| 类别 | 行 |
|---|---|
| 授权与签名 | `grant_selection`、`leased_op_late_delivery`、`receipt_after_revocation` |
| Settlement | `refused_resend`、`trial_revocation_isolation`、`commit_failure_no_event` |
| 创建与拒绝 | `create_document`、`create_directory`、`tree_parent_unplaced`、`tree_parent_document`、`tree_name_exists` |
| Bootstrap | `not_initialized_command`、`not_initialized_entry`、`genesis_bootstrap` |
| Decode | `alias_reserved`、`decode_message_too_long`、`tree_name_nul`、`tree_name_slash`、`tree_name_length`、`tree_name_dot`、`anchor_name_length` |

### 脚本专项验证

`fake-cargo-empty-inverted.sh` 与研究文本一致。落地检查脚本的原有 verdict 分支保留。

| 检查 | 实测结果 |
|---|---|
| 默认三种产品 selection | 退出 0，单一 JSON 对象，三个配对条目 |
| 五个故障控制 | 依次为 `2, 4, 2, 6, 6` |
| Bash 3.2 与 5.3 的控制字符、引号、反斜杠和 Unicode 转义 | 合法非 NUL UTF-8 样例均能 JSON 往返 |
| 第二、第三次 selection 才失败 | stdout 为空 |
| 文件描述符上限 4–64，两组共 122 次 | 强制 testkit 无误过，非零退出均无 stdout |

文件描述符实验中，上限 4–5 退出 6，6–7 退出 2，从 8 开始正常产品检查退出 0、强制 testkit 退出 4。**没有发现 JSON 增量本身将已有判定失败转换成成功。** B1 和 S3 仍然成立。

### Planned 行的剩余判断

除 S5、S6 所述问题外，以下延期有充分的阶段依赖：

- `engine_command_encoding` 的完整方法覆盖。
- `engine_revocation_stops_signing` 的 `--merge` 组合。
- `engine_g9_exact_parents` 的 `e1/tX` 文本历史。
- `engine_signer_failure_rollback` 的第二帧和最后一帧。
- `engine_trial_isolation` 的 hold、wake 和后期失败组合。
- 涉及 `doc.edit`、其他树操作、alias、anchor、undo/redo 的完整行为及优先级。
- P5-7 的联合包 feature 控制。

## 验证边界

本次独立执行了只读源码与提交核对、测试名称核对、Cargo feature 实验、故障注入、文件描述符扫描及独立字节编码与种子重放。没有改动文件，没有重新编译 Rust、运行会创建临时数据库的测试或实施源码 mutant。用户提供的 1,016 项 workspace 结果和七次源码变异结果作为已有证据保留，未计入本次独立复现。

**复审优先级为 B1、B2、B3，其次是 S1–S7。** 目前已有测试对创建命令的基本行为提供了有用证据，但尚不足以签署独立 oracle 和产品隔离验收通过。
