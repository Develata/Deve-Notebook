> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Record. Narrow re-review of P5-6 branch A's fixes, `4fd02efc7..c7c09e29b`, by `codex-reviewer` (`gpt-6.3-astra`, max, read-only, on an archive of the commit). PASS, no blocker. F1 to F4 were fixed by Claude in the next commit and not reviewed again; F5 is older than the branch and left. The review is in Chinese, as the reviewer wrote it. Local paths are shortened.

# 审查发现

**PASS / no blocker。** 在 `c7c09e29b` 的已实现产品命令路径上，没有发现违反 D69 或 S2 授权规则的签名行为。上一轮 B1 的直接矛盾已消除，但验收措辞仍有两处需要收窄。

## SHOULD_FIX

### F1 — 未初始化仓库的验收行遗漏历史 claim

**位置**　`docs/acceptance/flows.toml:2249–2265`，`docs/work/2-p5.md:214`，`crates/deve-ledger/tests/command/bootstrap.rs:89–129`。

**反例**　P5 明确保留旧版本留下的 `waiting` claim。

1. 未初始化仓库已经存在 `[g1, t0]` 的历史 claim，等待 `c0`。
2. 重发这个非 bootstrap-eligible entry，得到 `NotInitialized`。
3. 重开仓库，其请求状态仍是 `Waiting`，并非验收行承诺的 `Unknown`。

这是规范明确允许且已有测试覆盖的状态。`store/settlement.rs:318–339` 和 `store/requests.rs:590–599` 也证实了该行为。

**影响**　`app_uninitialized_store_refuses` 绑定的三个应用测试都可以通过，但目前的 outcome 对历史请求作出了错误承诺。

此外，这三个测试对被拒绝 entry 的覆盖均为单帧输入。将 bootstrap 判定由 `all` 错改成 `any`，这些应用测试无法单独识别。混合 entry 已由 `crates/deve-core/tests/commands/bootstrap.rs:32–50` 覆盖，但该测试属于另一条验收行。

**最小修复**　将第一句限定为 `a new signed entry under a previously unused request key`。在应用层补一个 `[genesis, non-genesis]` 的拒绝及重开状态断言。

### F2 — 生命周期行仍未明确授权集合的范围

**位置**　`docs/acceptance/flows.toml:2063`，`docs/work/2-s2.md:814–832`，`crates/deve-core/src/command/auth.rs:30–92`。

**反例**　独立复算当前差分生成器得到 seed 53、step 6 的以下状态。该命令由旧会话绑定的 P 在 MAIN 上执行 `dir.create`，时钟为 0。

| P 的授权 | 覆盖 MAIN | 有 TREE 能力 | 已撤销 |
|---|---|---|---|
| `b96ea618…` | 是 | 是 | 是 |
| `b8c5a9c8…` | 否 | 是 | 否 |
| `bf4f61e9…` | 是 | 是 | 是 |

三个授权的期限均为 50 秒。P 确实还有一个未撤销授权，但当前命令必须返回 `SigningRefused:Revoked`，详情仅列出两个覆盖 MAIN 的授权。

这一结果来自生成器及 oracle 的内存复算，未执行 Rust 测试。

**影响**　新 outcome 中的 `whose other checks pass` 可以解释为隐含了候选授权范围，但 `one of its grants` 和 `naming its grants` 仍容易被读成该作者的全部授权。实际产品和 oracle 均正确地使用了更小的集合。

同样，末句的 `CommandNeedsHostSession` 只能适用于通过记录查询的新命令。另一密钥使用已占用的请求 ID、不同摘要时，仍然先得到 `RequestConflict`。

**最小修复**　明确写成“覆盖该分支及能力、满足租约条件的授权”，拒绝详情使用 S2 定义的 `near-candidates`。将另一密钥的错误明确限定在 row 5。

这属于范围精确性问题。上一轮 B1 中绑定测试直接断言另一种错误码的矛盾已经解决。

## NICE_TO_HAVE

### F3 — 差分记录仍轻微夸大每个场景对初始会话的使用

**位置**　`docs/work/2-p5.md:736`，`crates/deve-core/tests/oracle_commands/main.rs:568–578,590–593,639–654`。

两次独立打开已经成立，但记录接着说每个场景都在这两个会话中执行命令。

复算发现，seed 1 和 28 都在 step 0 替换了授权后打开的初始会话，授权前的初始会话也在收到任何命令之前被替换。

**影响**　对覆盖范围的描述略强于生成器保证。生命周期的整体覆盖没有因此失效。

**最小修复**　改成每个场景初始化两个会话槽位，之后随机选用或重新打开。不要承诺每个初始会话都执行过命令。

### F4 — 脚本的旧记录和注释仍承诺检测任意位置的截断

**位置**　`docs/work/2-p5.md:706`，`scripts/check-product-features.sh:25–33,82–107`。

我使用内存中的 Cargo 替身，在本机两套 Bash 下均复现了以下结果。

| 输入 | 退出码 |
|---|---:|
| 正向根行缺失 `END` | 6 |
| 倒置根行缺失 `END` | 6 |
| 根行完整，正向第二行截断为 `deve-core v`，倒置树正常 | 0 |
| 倒置根行完整且不含 `testkit`，后续行截断 | 0 |
| 倒置根行自身包含 `testkit`，后续全部截断 | 4 |

因此旧记录的 `A tree cut anywhere therefore fails` 和脚本注释中的同类表述均不成立。

**影响**　读者可能误以为脚本验证了整棵依赖树的完整性。当前产品选择的根特性检查仍然有效。

**最小修复**　将旧记录和注释限定为检测根行截断，并保留从倒置根行读取启用特性的保证。无需改变 D69 的产品检查设计。

### F5 — bootstrap 规则中的源码引用已经失效

**位置**　`docs/work/2-p5.md:203–204`。

其中引用 `apps/deve/src/identity_store.rs:178–191` 的 `genesis`，但当前文件只有 164 行。实际判定位于 `crates/deve-ledger/src/store/settlement.rs:325–356`。

**影响**　从新增验收行追溯规范时会定位到不存在的实现。

**最小修复**　更新该引用及相邻已经漂移的 admission 行号。这是此前遗留的问题，本次修复没有引入它。

---

# 1. 上一轮发现的关闭情况

| ID | 结论 | 当前证据 |
|---|---|---|
| B1 | **原阻塞已关闭** | `flows.toml:2063` 已限定初始化状态、host-key、新创建命令，并单列另一密钥的结果。剩余精度问题见 F2。 |
| S1 | **关闭** | `oracle_commands/main.rs:118–122,366–376,454–462,514–519,661`。保存输入 key，打开时比较 key 和 author，oracle、状态查询及 fresh author 使用独立保存值。 |
| S2 | **主要问题关闭** | `oracle_commands/main.rs:568,578` 确实独立调用两次 `open`，分别在授权前后。记录已改成跨种子覆盖。剩余措辞见 F3。 |
| S3 | **关闭** | `flows.toml:2269` 已收窄到另一设备及另一请求 ID，与 `bootstrap.rs:127–170` 一致。 |
| S4 | **规定调用形式已关闭** | `2-p5.md:399` 正确区分两种模式及首参数 `-p`。旧表述见 F4。 |
| N1 | **关闭** | `commands/main.rs:224–236` 完整传递 `[u8; 16]`，没有截断。 |
| N2 | **原建议已落实** | `flows.toml:2250,2286–2292` 已修正 bootstrap、新会话及引用。`initialization.rs:981–984` 新增 rejected 前提断言。另见 F1。 |
| S5 mutant | **静态辨别能力已补足** | `oracle_commands/main.rs:567,639–640` 和 `deve-ledger/tests/common/fixtures.rs:301–323`。D2 的唯一作者 P 足以区分错误实现。 |

旧数组重复表达式只调用一次普通函数的判断符合 [Rust Reference](https://doc.rust-lang.org/reference/expressions/array-expr.html)。当前代码已经去掉该表达式。

## 四条验收行逐项核对

全部 **14 个绑定测试**均存在，四处规范引用和一处负对照引用均可唯一定位。

### `engine_session_author_lifetime`

`docs/acceptance/flows.toml:2062–2087`，共九个测试。

| 测试 | 实际断言 |
|---|---|
| `another_key_has_no_author` | D2 的 key 保留、author 为 None、`CommandNeedsHostSession`、零签名、重开后无记录。`session.rs:260–277` |
| `author_replaced` | P 被撤销后旧会话得到记录拒绝，E 不能使用旧会话，新会话绑定 E。`:177–191` |
| `no_author_until_reconnect` | 两种初始状态下，旧会话在授权后仍无作者，新会话可以提交。`:196–225` |
| `only_grant_revoked` | 撤销详情、零签名、拒绝持久化、重新授权后原拒绝仍可重发。`:107–129` |
| `resend_after_only_grant_revoked` | 新旧会话均返回原回执，改变摘要得到冲突，重启后仍保留且无额外签名。`:231–255` |
| `second_grant_names_another_author` | 旧绑定保持，新会话多作者时无绑定，恢复唯一作者后旧无作者会话仍不升级。`:134–152` |
| `second_grant_names_the_same_author` | 新授权改变实际选中的 grant，重开 Store 后检查两条 op。`:156–172` |
| `session_is_a_plain_sendable_value` | `Send + Sync + Copy + 'static`、跨线程传递以及实际提交。`:93–102` |
| `create_against_oracle` | 比较完整决策、签名正文、独立记录查询、参考 Ledger admission，以及生命周期覆盖。`oracle_commands/main.rs:355–451,681–761` |

辅助断言也有效。`session.rs:40–89` 检查签名次数、拒绝详情及记录，`commands/main.rs:268–292` 执行独立查询。

**结论**　生命周期承诺有实质覆盖，授权集合及查询优先级的措辞建议按 F2 修正。

### `app_uninitialized_store_refuses`

`flows.toml:2249–2265`，共三个测试。

- `bootstrap.rs:8–32` 检查 `NotInitialized`、重开后 `Unknown`、随后 `init` 成功并读到 admitted grant。
- `bootstrap.rs:35–125` 检查未初始化命令、第一次授权、新打开会话、提交，以及重开后用设备公钥验证持久化签名。
- `cuts.rs:210–291` 检查 parked 状态、被拒绝 entry、重开后的状态和作者唯一性。

**结论**　新请求场景成立。历史 claim 和应用层混合 entry 的覆盖限制见 F1。

### `app_rejected_first_genesis`

`flows.toml:2268–2282`，绑定 `bootstrap.rs:128–171`。

实际测试使用设备 2、请求 1 产生 `Malformed{grantee}` 的记录拒绝，重开后确认仓库仍未初始化。随后设备 5、请求 2 提交成功，再次重开检查 admission 和原拒绝回执。设备 2、请求 3 得到 `InitLedgerNotEmpty`，重开查询为 `Unknown`。

`identity_tests/mod.rs:51–58,137–145,160–170` 确认这些参数确实分别决定设备密钥和完整请求 ID。

**结论**　修订后的各项承诺均有对应断言。

### `init_terminal_refusal_kept`

`flows.toml:2285–2299`，绑定 `initialization.rs:962–1018`。

两个分支分别验证原摘要的 rejected receipt 和不同摘要造成的 `RequestConflict`，并检查：

- 零次提交、零次展示、零次重新签名。
- `init.request` 字节完全不变。
- 拒绝分支中另一配置、另一设备可以创建第一份授权，原配置记录仍不变。

`2-p4b.md:159` 明确覆盖 rejected 和 conflict，引用正确。

需要区分测试前提。拒绝状态通过底层 `settle_signed_entry` 注入，测试证明了重试处理。正常 `init` 能否自行构造这种拒绝，仍按 `2-p5.md:210` 的说明处理。

**结论**　各项重试承诺成立。

应用库的 nextest binary ID 使用 `deve` 正确，尽管库名为 `deve_app`。参见 [nextest 的 RustBinaryId 定义](https://nexte.st/rustdoc/nextest_metadata/struct.RustBinaryId)。

---

# 2. 回归及独立复核

本次修复涉及九个文件，其中产品 Rust 代码只有两处注释变化。未发现新增运行时行为回归。

我按照当前源码，在内存中独立重建了 SplitMix64、授权及撤销生成、操作编码、树状态和命令决策。复算结果如下。

| 覆盖项目 | 当前 64 个种子 |
|---|---:|
| 生成步骤 | 1,536 |
| 实际创建命令 | 1,195 |
| Peer move | 341 |
| 命令阶段新增授权 | 123 |
| 命令阶段撤销 | 124 |
| 主机会话重新打开 | 182 |
| D1 / D2 命令 | 62 / 55 |
| 新会话不会绑定该作者，但旧会话提交 | 8 |
| 新会话不会绑定该作者，但旧会话得到 Revoked | 14 |
| 新会话会绑定该作者，但旧会话得到 AuthorNotBound | 72 |

两个创建方法各自都可达到源码列出的全部 13 种结果。

S5 第一次运行漏检的证据确实存在于 `_review_bundle/evidence-first-mutation-run-controls-session-1.txt:23–26`。当前代码在 seed 0、step 3 就会打开 D2 会话。若使用脚本中的 S5 mutation，错误结果为 `Some(P)`，独立期望为 `None`，会在 `oracle_commands/main.rs:457` 直接发生断言差异。

新增 S9 同样能够在打开时识别错误 key。九个 mutation 替换锚点在当前源码中均恰好出现一次。

以上是静态及独立模型复算结果，不能代替候选提交的实际 mutation 执行结果。

## S4 脚本勘误

通过原脚本文本和内存 Cargo 替身复核：

| 情形 | 实际退出码 |
|---|---:|
| 无参数，三种选择正常 | 0 |
| 无参数，缺检查目标 | 3 |
| `-p deve`，缺检查目标 | 0 |
| `-p deve --no-default-features`，错误正向根 | 6 |
| `--no-default-features -p deve`，错误正向根 | 0 |
| Cargo 失败 / 空输出 | 2 / 6 |
| 根特性列表 / 单独特性行包含 `testkit` | 4 / 4 |

`flows.toml` 的七个相关调用均固定 `CRATE=deve-core`。

另有一个非规定调用边界。`scripts/check-product-features.sh:83–87` 将 `$2` 直接用于正则，非首参数 `-p` 时则使用小写包名正则。因此不能承诺支持任意合法 Cargo package spec，例如使用 `-p deve@0.0.0` 和正常包名根行时，替身实验返回 6。当前矩阵没有这种调用。

Cargo 官方确认 `{f}` 表示启用的特性，单独指定 `features` 会包含其他依赖类型，也明确指出依赖树不保证完全等同于实际构建图。参见 [Cargo tree](https://doc.rust-lang.org/cargo/commands/cargo-tree.html) 和 [Cargo Manifest](https://doc.rust-lang.org/cargo/reference/manifest.html)。

---

# 3. 产品命令的授权正确性

**对当前实现的 `doc.create` 和 `dir.create`，在同一 Engine、正常 Store 索引和遵守接口约定的 signer 前提下，未发现违反 §1.2、§1.3、§1.5、§2.6 的签名路径。**

## 实际调用链

| 阶段 | 源码及保证 |
|---|---|
| 打开会话 | `deve-core/src/engine.rs:139–147`，读取作者并构造 Session。 |
| 作者推导 | `deve-ledger/src/store/identity.rs:212–254,296–307`，在同一读快照内扫描授权，跳过已撤销授权，检查 admitted 状态，按 ActorId 判断唯一性。 |
| 密钥限制 | `identity.rs:64–69`，仅 host key 可以获得作者。 |
| 命令字段检查 | `engine.rs:158–169`，`command/mod.rs:87–121,143–168`。 |
| 请求身份 | `engine.rs:170–190`，creating key 来自 Session，作者来自请求。`deve-model/src/request/command.rs:170–188` 同一作者进入摘要编码。 |
| 仓库及重复请求检查 | `store/command.rs:130–134,147–182`，`store/settlement.rs:294–323`，依次执行仓库检查、记录查询和 4c。 |
| 会话检查 | `command/mod.rs:176–182`，先比较 signer key，再比较 `session.author == Some(request.author)`。 |
| 当前授权 | `store/command_cut.rs:291–326,364–377`，从写事务读取已接纳授权，核对 grantee，并读取其撤销。 |
| 选择授权 | `command/auth.rs:30–92`，筛作者、分支、能力、撤销及租约，取 L 极大候选中的最小 ID。 |
| 构造操作 | `command/tree.rs:125–155`，写入 session key、已核对作者及选中的 grant。 |
| 实际签名 | `command/mod.rs:227–263`，`store/command.rs:429–435,461–508`，预检依赖和正文，重新编码核对 OpId，再调用 signer。 |
| 产品密钥 | `apps/deve/src/device.rs:142–167`，使用同一设备密钥并添加操作签名域标签。 |

授权选择和签名处于同一写事务内。锁定版本 `redb 5.0.0` 的源码明确规定读事务捕获已提交快照，并且同一时间只有一个写事务。参见 [redb v5.0.0 官方源码](https://raw.githubusercontent.com/cberner/redb/v5.0.0/src/db.rs)。

`maximal_l` 使用双方依赖边的覆盖关系，见 `command_cut.rs:255–257,392–421`。返回值为有序 `Frontier`，因此 `.iter().next()` 取得最小 OpId，见 `deve-model/src/frontier.rs:13,32–35` 和 [Rust BTreeSet](https://doc.rust-lang.org/std/collections/struct.BTreeSet.html)。

## 六个具体边界

### a. 主机密钥

**满足。** 打开时对所有已接纳、未撤销授权的作者取唯一值。多个授权重复命名 P 仍绑定 P，出现 P 和 E 则不绑定任何作者。

授权的能力、分支和租约不参与打开时的作者推导。它们在每次命令的写事务中重新判断，符合 S2。

### b. 另一密钥

**满足。** `identity.rs:67–69` 强制返回 `None`。通过记录查询及初始化检查的新命令，在 `command/mod.rs:176–178` 得到 `CommandNeedsHostSession`，不会进入签名计划。

`open_session` 本身不验证密钥持有证明，也不拒绝 root key。`2-p5.md:748–751` 明确将这些职责留给 P6。

### c. 未初始化仓库

**满足。** `store/command.rs:170–181` 在调用准备闭包之前执行 4c。无记录的新命令得到 `NotInitialized`。

即使之后成功提交第一份授权，原会话仍持有 `None`，必须重新打开才能绑定作者。`commands/session.rs:196–225` 覆盖这一转换。

### d. Parked revocation

**满足。** `store/engine.rs:205–206,409–412,461–462,581–585` 表明只有 admitted 操作进入授权及撤销索引。

`commands/signing.rs:241–257` 还检查了重开后撤销仍为 parked、命令仍可签名、实际操作使用原授权。失败 trial 中的撤销由 `commands/settle.rs:96–115` 覆盖。

### e. 过期租约

**满足 S2 定义的单次采样语义。**

`engine.rs:170–189` 固定一次时间，`command/auth.rs:45–55` 使用

\[
\operatorname{valid}(g,t)=
(g.\mathrm{lease\_term}=0)
\lor
\left(\left\lfloor t_{\mathrm{ms}}/1000\right\rfloor
<g.\mathrm{lease\_term}\right).
\]

等于截止秒已经过期。没有可用时钟时，永久授权仍可使用。仅因缺时钟而无法选出授权时返回未记录的 `ClockUnavailable`。

`commands/signing.rs:121–161,195–219,260–321` 覆盖截止边界、时钟缺失和拒绝优先级。

该保证以命令采样时刻为准。代码没有在硬件实际生成签名的瞬间再次读取时钟。

### f. 在另一 Engine 使用 Session

**不保证来源隔离，仍保证接收方的当前授权检查。**

`command/mod.rs:26–36` 已明确限定 Session 只对打开它的 Engine 有意义。该值没有 Engine ID、RepoId 或实例标识。

具体反例：

- Engine A 的设备密钥为 K，其唯一作者为 P，打开会话 S。
- Engine B 同样使用 K，但当前授权同时命名 P 和 E。因此 B 自己打开的新会话没有作者。
- 将 S 传入 B，提交针对 B 的正确仓库、作者为 P 的新命令。
- 如果 B 当前确实存在覆盖该命令、未撤销且租约有效的 P 授权，该命令可以签名。

因此 B 无法保证该作者曾由 B 自己在会话打开时唯一推导出来。它仍然保证密钥匹配、请求作者等于传入会话绑定作者，并且 B 自己的当前授权允许签名。

这是已记录的调用前提。P6 必须维护连接与所属 Engine 的对应关系。

## 产品入口隔离

`Engine::settle_command` 及其专用 imports 分别受 `engine.rs:198–210,10–11` 的 `cfg(feature = "testkit")` 控制。`Session` 字段为 `pub(crate)`，外部 host crate 无法通过安全 Rust 直接指定字段。

这些结论符合 [Rust 条件编译规则](https://doc.rust-lang.org/reference/conditional-compilation.html) 和 [可见性规则](https://doc.rust-lang.org/reference/visibility-and-privacy.html)。

底层 `Store::settle_command` 仍是公开接口，`Engine` 持有的 Store 是私有字段。D69 要求的 Engine 产品入口隔离已经实现。

---

# 最终裁决

**PASS / no blocker**

建议修复 F1、F2，再清理 F3–F5。没有发现需要修改当前产品授权算法的证据。

**核实边界**

- 已只读核对修复补丁的 9 个文件和整支补丁的 17 个文件，并在内存中反向应用补丁验证 Git blob ID 前缀。
- 已核对全部 14 个测试、规范引用、九个 mutation 锚点，独立复算差分生成器，并使用 Cargo 替身执行脚本行为检查。
- 未执行 Cargo 构建、Clippy、Rust 测试、真实 mutation 或完整 acceptance。另处正在运行的两项验证不参与本次判定。
- 未验证归档对应 Git 历史的真实性、损坏索引下的行为、恶意 signer、P6 协议及尚未实现的命令。

本结论是对指定快照的独立代码与契约审查，不构成完整验收通过或合并批准。
