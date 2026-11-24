# B5 implementation (L1–L3.5) — GPT-6.2 code review, L4 (2026-11-24)

- **Scope:** `git diff main..work/1b-b5-integration -- crates/` at `cbc031756`, against spec r9 (D35) and `docs/work/1b-b5-impl.md`.
- **Run:** `gpt-6.2-astra`, effort `xhigh`, read-only, exit 0, about 12 min.
- **Verdict:** not ready, on 1 blocker. The test-only decoder `decode_body_with_rules1_grammar` is public in the default build.
- **No consensus defect** was found for valid rules-1 deliveries: no wrong `OpId`, no wrongly accepted signature, no different admitted set within the limits.
- **Should-fix:**
  - an invalid root key is accepted by `Ledger::new`;
  - `text()` and `tree()` cover every branch;
  - P3 has no holds, so two mutations are caught only by directed tests;
  - a `Grant` chain costs Θ(n²) in past walks;
  - fixed `Dir` kinds in the `deve-crdt` generators;
  - the anchor fault order.
- **Needs verification:** the 1 MiB boundary through `Ledger::deliver`.
- **Confirmed by the reviewer:**
  - every field of `vectors.json`, recomputed independently (for example `g1`'s `OpId` `60ae6566…` and `t0`'s `0aac3d8f…`);
  - the 12 Taming vectors;
  - the frozen fixtures, unmodified;
  - P3's oracle, independent of the ledger's judgement code.
- **The reviewer's gates:** 325 tests passed and 2 ignored; the ignored `p3_heavy` passed in 330 s, and the release tree bound in 179 s.
- **Response:** see `docs/work/1b-b5-impl.md`, L4.

## Review, verbatim

**not ready。** 默认构建公开了能够按 v1 语法解码未来规则版本的测试接口，违反 L3 明示的 `testkit` 边界。`Ledger::deliver` 的版本分派是正确的。我没有发现它对规则 v1 的有效投递算错 `OpId`、接受错误签名，或在容量限制内得到不同准入集合的反例。

审查对象是 `work/1b-b5-integration@cbc0317562875bd734c39aed0e7a39f43c44af12`，对比本地 `main@d4a8c64453922a7d1b28cfff286dea59f8fd065a`。所给 patch 与 Git diff 逐字节一致，五份规范和向量副本也都与 HEAD 一致。没有修改源码、测试或规范，最终工作树干净。

### 审查发现

| 级别 | 位置与证据 | 反例、机制与影响 | 最小修复 |
|---|---|---|---|
| **BLOCKER** | [decode.rs:75](../../crates/deve-ledger/src/decode.rs:75)、[lib.rs:50](../../crates/deve-ledger/src/lib.rs:50)、[L3 边界](../../docs/work/1b-b5-impl.md:19) | `decode_body_with_rules1_grammar` 的定义和公开导出都没有 `cfg`。冻结的 `n2.body` 经它返回 `Ok`，并保留 `rules == 2`。我还检查了 Cargo 报告为 `features=[]` 的正常构建，其 `.rlib` 确实导出该符号。外部调用者可以在默认构建中把未来版本解释成 v1。正常的 `deliver(n2)` 仍返回 `UnsupportedRules`，所以影响能精确定位到公共 codec 边界。 | 对函数定义和 `pub use` 同时加 `#[cfg(feature = "testkit")]`。保留现有 `n2` 正例，再加一个默认构建的外部 API 编译检查。 |
| **SHOULD_FIX** | [ledger.rs:357](../../crates/deve-ledger/src/ledger.rs:357)、[SignerKey 定义](../../docs/work/1b-b5.md:89)、[现有 pin 测试](../../crates/deve-ledger/tests/ledger_scenarios.rs:42) | 取 `root_key = [0; 32]`，pin 取这把钥匙与 nonce 的正确哈希。按构造函数源码，`Ledger::new` 返回 `Ok`，尽管该根钥匙无法通过 §A.5 的小阶点检查。这样的仓库能打开，却永远无法接纳第一条合法根授权。现有测试覆盖了错误 pin，没有覆盖匹配 pin 的无效钥匙。 | 保持 pin 不匹配的错误优先级，随后调用已有的 `key_is_valid` 拒绝无效根钥匙。加一个匹配 pin 的小阶根钥匙用例。 |
| **SHOULD_FIX** | [ledger.rs:649](../../crates/deve-ledger/src/ledger.rs:649)、[oracle/run.rs:135](../../crates/deve-ledger/tests/oracle/run.rs:135)、[§B.3](../../docs/work/1b-b5.md:313) | `Ledger::text(doc)` 公开为文档的物化文本，内部使用该文档所有已接纳分支的内核状态。以 `g1,g2,c0,t0,k1` 为例，`k1` 只在 B 可见。按源码，`text(c0)` 得到 `zab`，而 MAIN 应读到 `ab`。`tree()` 存在同样的读接口边界。准入时的 `vis` 正确，但 P3 也按文档汇总全部分支，因而无法发现调用方把这一结果当作 MAIN。 | 如果这两个接口只供验证或诊断，把“包含所有分支”写入名称或限制其可见性。如果要作为用户读接口，则显式接收版本和分支，并在同一历史上分别断言 MAIN 与 B。 |
| **SHOULD_FIX** | [L3.5 完成条件](../../docs/work/1b-b5-impl.md:32)、[oracle/run.rs:161](../../crates/deve-ledger/tests/oracle/run.rs:161)、[ledger_holds.rs:268](../../crates/deve-ledger/tests/ledger_holds.rs:268) | P3 的预测快照固定 `held = ∅`。例如“提高限额后仍保留 hold”和“依赖变化时不重判 held 子项”在该生成器中都没有触发条件。定向的 L3 hold 测试实际通过，覆盖了相应历史；工作项自己也记载 P3 只捕获 24/26。现有证据支持限内 P3，不能单独兑现 L3.5 对全部适用变异的验收表述。 | 把这两个限外变异逐一绑定到定向测试，提供变异失败回执，并明确验收归属。若必须由独立 oracle 捕获，加一个固定到达顺序的缩容场景即可，无需对限外历史要求跨顺序相等。 |
| **SHOULD_FIX** | [views.rs:45](../../crates/deve-ledger/src/views.rs:45)、[state.rs:194](../../crates/deve-ledger/src/state.rs:194)、[authz.rs:89](../../crates/deve-ledger/src/authz.rs:89) | 一个合法的根签 `Grant` 链，每条仅以其前一条为 parent。第 `i` 条会完整遍历此前的 `i−1` 条并建立 `HashSet`，但该种操作的授权只比较根钥匙，结构检查也只需要直接 parent 的 target。单条成本随历史线性增长，整链累计为 **Θ(n²)**。这是从循环得出的成本，未作 RSS 实测。 | 像已有的 `replay_past` 一样按需构建 `ledger_past`，让没有间接过去查询的 `Grant` 路径完全跳过遍历。另可在记录进入终态时释放仅用于唤醒 pending 操作的反向索引项。[反向索引](../../crates/deve-ledger/src/state.rs:120) |
| **SHOULD_FIX** | [testkit/mod.rs:467](../../crates/deve-crdt/src/testkit/mod.rs:467)、[testkit/mod.rs:684](../../crates/deve-crdt/src/testkit/mod.rs:684)、[exhaustive.rs:1586](../../crates/deve-crdt/tests/exhaustive.rs:1586) | L1 要求从已有生成输入导出 `NodeKind`。生成器却固定产生 `Dir`，其中一个 `creates_node` 谓词也只识别 `New(Dir)`。给它同样合法的 `New(Doc)` 时，谓词返回假。这样可以保持历史计数全绿，却没有检验“更换 kind 不改变内核行为”。生产 `MoveTree` 上的两个匹配均为 `New(_)`，实际实现符合该规则。 | 创建判定改为 `New(_)`。用既有事件 ID 确定性地选择 `Dir/Doc`，保留原来的枚举规模、随机流和历史计数。 |
| **SHOULD_FIX** | [views.rs:172](../../crates/deve-ledger/src/views.rs:172)、[§B.3 anchor 条款](../../docs/work/1b-b5.md:345) | MAIN anchor 取 `auth_deps={k1}`、`frontier={t0,k1}`。两者都在过去，`t0` 是 `k1` 的祖先，`k1` 又对 MAIN 不可见。代码按列表顺序返回 `NotAntichain`。这种读法与 §A.7 的首错约定一致；但 §B.3 自身列的是三个有效性条件，没有像阶段 3、7、9 那样明确规定次序，先查可见性的实现会给 `NotVisible`。两者都拒绝，记录原因和重复投递响应会不同。 | 在 §B.3 明定 `NotInPast → NotAntichain → NotVisible`，并冻结上述双错误用例。无需改变当前判断算法。 |
| **NEEDS_VERIFICATION** | [vectors.rs:146](../../crates/deve-ledger/tests/vectors.rs:146)、[r9 边界向量](../../docs/work/1b-b5.md:681) | 正好 1 MiB 的用例验证了编码、哈希、签名和 `decode_frame`，没有把该帧送入 `Ledger::deliver`。因此，即使在阶段 4 以后引入一个错误的整帧上限，这个专为防止共识分裂而设的向量仍会通过。本次独立重算已确认字节边界；额外 Rust 运行探针因只读环境禁止 `rustdoc` 创建临时目录而未执行。 | 在现有测试中先投递 `g1,c0`，再断言精确边界得到 `New(Admitted)`，多一字节得到未记录的 `Malformed(Size)`。 |

### 已核实的共识路径

- **阶段 1–6。** 帧长度以 `u64` 比较，版本判断先于 v1 大小限制。阶段 3 依次检查大小、按字节顺序解码及尾字节、组合、依赖交集、payload 谓词。阶段 4 先比仓库，再查 root-as-grantee。已知 `OpId` 只有在签名字节等于 kept signature 时才走快捷路径，其他签名先验证。正文有效、签名错误的首次投递不会占住该 ID。[frame.rs:33](../../crates/deve-ledger/src/frame.rs:33) · [decode.rs:92](../../crates/deve-ledger/src/decode.rs:92) · [check.rs:28](../../crates/deve-ledger/src/check.rs:28) · [ledger.rs:389](../../crates/deve-ledger/src/ledger.rs:389)
- **解码与分配。** 固定宽度 ID 集合先在借用的原始切片上检查严格递增，再建集合。计数先检查 `remaining / width`，字符串先检查字段上限、剩余长度和 UTF‑8。`authors` 是变长列表，先按 37 字节最小宽度限制预分配，再逐项比较原始 actor 值；在发现后面的乱序项前，它可能已分配并保存合法前缀。这里没有接受第二种编码，也没有发现单个受限 body 可导致按未校验声明长度分配或越界 panic 的路径。跨投递累计保存已验签的 parked 记录仍能增长，停车池配额属于 §A.7 留给同步层的策略。[wire.rs:159](../../crates/deve-ledger/src/wire.rs:159) · [wire.rs:189](../../crates/deve-ledger/src/wire.rs:189) · [decode.rs:249](../../crates/deve-ledger/src/decode.rs:249)
- **阶段 7–12。** 依赖优先级为 recorded rejection、held、missing。工作队列同时重判 parked 和 held；状态改变后继续唤醒直接依赖者。对有限无环历史，终态不回退，单轮中每个文档最多新进入一次 hold，传播会终止。只有文本内核返回 `CapacityExceeded` 的分支才插入文档 hold。限额提高后的三级 `held → parked`、跨文档 `DependsOnHeld`、拒绝优先于 hold 均有实跑测试。树操作中，未知 child 加已知 Doc parent 会交回内核，保留 `UnknownNode` 优先于 `NotADirectory`。[ledger.rs:179](../../crates/deve-ledger/src/ledger.rs:179) · [ledger.rs:192](../../crates/deve-ledger/src/ledger.rs:192) · [ledger.rs:254](../../crates/deve-ledger/src/ledger.rs:254) · [ledger.rs:456](../../crates/deve-ledger/src/ledger.rs:456)
- **过去、授权和内核边界。** 文档存在性查 ledger past 中可见的 `New(Doc)`；`Revert` 目标查同 DAG 的 replay past。V3 对同作者目标继承已保留的 level，跨作者边要求 `UndoAny`，多目标取最高值。撤销索引最终按当前操作自己的 ledger past 过滤。默认依赖图没有 `deve-crdt/testkit`，容量 setter 受 feature 保护，实际容量判断仍调用内核 `has_room`。规则 1 的 adoption tag 和能力位均受拒。[views.rs:104](../../crates/deve-ledger/src/views.rs:104) · [authz.rs:25](../../crates/deve-ledger/src/authz.rs:25) · [authz.rs:128](../../crates/deve-ledger/src/authz.rs:128) · [store.rs:423](../../crates/deve-crdt/src/text/egwalker/store.rs:423)
- **Ed25519。** 实现使用 `from_bytes → to_edwards().compress()` 比较原始公钥字节，排除小阶点，再调用 `verify_strict`。锁定的 dalek 为 2.2.0，实际正常依赖特性中没有 `legacy_compatibility`，签名从 32 字节 seed 构造。我独立按 §A.5 重算了 12 个 Taming 用例，只有零基编号 3 通过。用例文件和许可证的 Git blob 也与上游固定提交一致。[crypto.rs:44](../../crates/deve-ledger/src/crypto.rs:44) · [dalek 2.2.0 验证源码](https://docs.rs/ed25519-dalek/2.2.0/src/ed25519_dalek/verifying.rs.html#357-379) · [上游用例](https://github.com/novifinancial/ed25519-speccheck/blob/65519336fda78a3d016e947df6d82848aca0c9da/cases.json) · [上游许可证](https://github.com/novifinancial/ed25519-speccheck/blob/65519336fda78a3d016e947df6d82848aca0c9da/LICENSE)

### 独立向量与测试证据

使用 `python3 -I -B`，从 §F 表格和 §A/§B 的字节布局重新构造输入，以 `hashlib` 和独立的 Edwards 整数运算生成密钥与签名。签名运算先通过 RFC 8032 的第一个测试向量。没有运行仓库或 bundle 中的生成脚本。重建结果与 `vectors.json` **全部字段相等**，包括 18 个操作各自的完整 body、长度、OpId、签名和 signer，以及六把公钥、两个 RepoId、G‑1 请求和边界向量。Rust 测试直接 `include_str!` 同一文件并逐项比较。[RFC 8032](https://www.rfc-editor.org/rfc/rfc8032.html#section-7.1) · [向量文件入口](../../crates/deve-ledger/tests/support/mod.rs:25) · [Rust 逐字节断言](../../crates/deve-ledger/tests/vectors.rs:62)

| 对象 | 字节数 | 独立重算的 OpId 或 digest |
|---|---:|---|
| `g1` | 276 | `60ae65669adf69cac73e2b59e3bc9230c5c2da64f6dc51b95e96ca231478f67e` |
| `c0` | 251 | `978ba57a1dd07380ceed222116e47541eb75b83bb1c74173c6cb9bab06cc429d` |
| `t0` | 247 | `0aac3d8f8b127b8b6f0cbb7f352c5aaa0e6d104a77efdf3ea7278f5b7a3eb9b4` |
| `g4` | 269 | `aa826e2d083ace13c620ff6cafbed8d524a0e3980d54c42068b57e21b0880f03` |
| G‑1 请求 | 141 | `8d736e5c2b8427d0c2ea88baeca5aaaf32cbeb3e4999b1071a9724824a38199d` |
| 1 MiB `t0` | 1,048,576 | `b7e5fee17dfd83aaeac8ae670a40498e0fb25abf0c68eb090e856e7ff33820ad` |

冻结 fixture 文件在 L0.5 与 HEAD 的 Git blob 均为 `0c8a3bfe7513a53a940b3a781a7b8086a3ed5744`。另从规范表独立比对了 75/75 行的 envelope 字段、依赖、预期结果和 `recorded`。P3 的裁决代码没有调用生产 `ledger/state/views/authz/reject` 的判断函数，有自己的依赖分类和递归求值。它与实现共享公共编码、哈希、签名原语及 `deve-crdt`，因此能独立检查账本状态机，对双方共享的 codec 或内核错误则需要向量和内核差分测试补足。[冻结数据](../../crates/deve-ledger/tests/common/fixtures.rs:3) · [P3 构造输入](../../crates/deve-ledger/tests/oracle/model.rs:120) · [P3 独立求值](../../crates/deve-ledger/tests/oracle/judge.rs:550)

### 实跑门禁

| 命令 | 本次结果 |
|---|---|
| `cargo fmt --all --check` | 退出 0，无输出 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | 退出 0，`Finished`，无警告 |
| `cargo test --locked -p deve-ledger` | 退出 0，各测试程序合计 **91 passed, 0 failed, 1 ignored** |
| `cargo test --locked --workspace` | 退出 0，各测试程序合计 **325 passed, 0 failed, 2 ignored** |
| `cargo build --locked -p deve-model --target wasm32-unknown-unknown` | 退出 0 |
| 单独运行默认忽略的 `p3_heavy` | `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 330.48s` |
| release 模式单独运行 `tree_undo_every_history_of_u11_bound` | `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 43 filtered out; finished in 179.31s` |

**合并裁决仍为 `not ready`。** 解除首项阻断只需收紧模拟解码器的 feature 边界，不涉及 wire format、现有 OpId 或签名向量变更。

**未覆盖**：没有修改源码注入变异，故未独立确认历史报告的 24/26 捕获数；P3 跑的是固定种子抽样顺序，没有穷举所有排列。没有测量 768 MB 限制下的峰值 RSS、实际填满 `u32::MAX`、或运行原生 32 位账本。Rust 升级测试覆盖了升级后的重新投递，真实双副本 head exchange、持久化恢复和客户端 `BaseNotRepresentable` 写入流程未在本次验收。
