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

## Delta reviews (2026-11-24)

| Round | Scope | Verdict | Fixed in |
|---|---|---|---|
| 1 | `cbc031756..b1658f846` (the L4 fixes) | Production path PASS. Not ready: `snapshot()` was still public in the default build, and there were three smaller items. | `82343b286` |
| 2 | `b1658f846..82343b286` | Production path PASS, all four items closed. Not ready: L0 did not reproduce against the current spec, and the three restored `OpId`s were not asserted. | `2e7a411dc` |
| 3 | `82343b286..2e7a411dc` | Byte-for-byte reproduction against D35 confirmed with `cmp`, the three `OpId`s confirmed, and no production change. Not ready, on two robustness flaws in the L0 script: a text-mode check that passes a CRLF-only difference, and a table parser that stopped at a malformed row. | `a51826a9e` |

The round-3 fixes are verified by Claude against the reviewer's own counterexamples, and were not reviewed again:

- against the D35 spec, `--check` exits 0;
- the same file with CRLF line endings exits 1;
- a malformed `AN6` row fails with its line number.

B5 merged to `main` at `29752e7a7`. The gates on `main` pass: 331 tests with 0 failures and 2 ignored, fmt, both clippy builds, and wasm.

### Delta review 1, verbatim

**合并裁决：not ready。** 原审查的模拟解码器 BLOCKER 已关闭，但默认构建仍可通过 `Ledger::snapshot()` 读取所有分支的文档和树，违反本次给定的 `testkit` 边界。D36 的错误优先级实现正确，但新增 AN6 时改变了三条冻结 fixture 的 `OpId`。八项原发现中，**5 项 CLOSED，3 项 PARTLY CLOSED**。

**生产共识路径：PASS / no blocker。** 在本次增量中，未发现相同签名字节得到不同 `OpId`、准入集合或拒绝优先级的反例。下述三个 fixture 的 `OpId` 变化可以追溯到测试输入字节变化。工作区门禁实跑 **329 passed、0 failed、2 ignored**，另行运行的 release 树穷举也通过。

审查基线为 `work/1b-b5-integration@b1658f84610b721027a7cb38c0610ef1d65738f4`，对比 `cbc031756`。所给 patch 与指定路径的 Git diff 的 SHA-256 相同。审查结束时 HEAD 未变，工作树干净。

### 原发现逐项裁决

| 原发现 | 状态 | 证据与提交 | 剩余缺口 |
|---|---|---|---|
| 1. 默认构建公开模拟解码器 | **CLOSED** | `55f5ea084` 同时保护了[函数定义](../../crates/deve-ledger/src/decode.rs:79)和[公开导出](../../crates/deve-ledger/src/lib.rs:51)。默认 `.rlib` 与 Cargo 指纹 `features=[]` 的产物逐字节相同。`nm -gU` 查到正常 `decode_body`，模拟函数零匹配。外部 crate 导入模拟函数得到 `E0432`，编译器明确指出 `testkit` 门控。 | 无。此结论来自普通 `cargo build` 的产物。集成测试会启用 dev-dependency 的 feature。[Cargo 官方说明](https://doc.rust-lang.org/cargo/reference/resolver.html#feature-resolver-version-2) |
| 2. 构造时接受无效根钥匙 | **CLOSED** | `7dc0d7707` 的[构造函数](../../crates/deve-ledger/src/ledger.rs:373)先核对 pin，再返回 `InvalidRootKey`，随后才检查支持版本。[公钥谓词](../../crates/deve-ledger/src/crypto.rs:44)要求解压成功、重新压缩的字节与输入相同、且非小阶，逐项对应 [§A.5 check 1](../../docs/work/1b-b5.md:153)。[八个小阶点的正确及错误 pin 测试](../../crates/deve-ledger/tests/ledger_scenarios.rs:47)实跑通过。 | 无。锁定版本的 `is_weak()` 调用 `is_small_order()`，保留了规范允许的非小阶混合阶点。[dalek 2.2.0 源码](https://docs.rs/ed25519-dalek/2.2.0/src/ed25519_dalek/verifying.rs.html#190-192) |
| 3. 整副本读接口 | **PARTLY CLOSED** | `ccbbe23cf` 已对 [`text_replica`、`text`、`tree`](../../crates/deve-ledger/src/ledger.rs:677)加门控。[同一历史的诊断测试](../../crates/deve-ledger/tests/ledger_scenarios.rs:404)确认整副本文本为 `zab`，而 `k1` 在 MAIN 不可见。 | 默认公开的 [`snapshot()`](../../crates/deve-ledger/src/ledger.rs:706)仍返回相同的整副本物化数据。文档已正确说明范围，feature 边界仍未闭合。 |
| 4. P3 没有 hold 覆盖 | **CLOSED** | `b1658f846` 的 [L4 记录](../../docs/work/1b-b5-impl.md:21)把 M12、M13b 归给定向测试，符合 [§A.7 对 P3 和限外测试的分工](../../docs/work/1b-b5.md:265)。M12 会撞上[提高限额后必须清除 hold 的断言](../../crates/deve-ledger/tests/ledger_holds.rs:240)。M13b 会使已经 held 的 `c` 错过随后到达的拒绝，[逐步状态断言](../../crates/deve-ledger/tests/ledger_holds.rs:185)能直接检出。另有[三级传播](../../crates/deve-ledger/tests/ledger_holds.rs:311)和[跨文档历史](../../crates/deve-ledger/tests/ledger_holds.rs:448)。 | 全部 6 个正常 hold 测试本次通过。M12 杀死 4 个、M13b 杀死 3 个有历史回执且与断言相符，本次没有在 HEAD 重新注入变异。P3 自身仍只覆盖限内历史。 |
| 5. Grant 链的二次过去遍历 | **CLOSED** | `381327009` 把同一个 `store.ledger_past(op)` 改为[首次需要时求值并缓存](../../crates/deve-ledger/src/views.rs:59)。Grant 只查直接父项和根签名。撤销仍在[当前操作自己的过去](../../crates/deve-ledger/src/authz.rs:129)中过滤，Revert 目标仍走 replay past，V3 的保留等级计算未变。[200 项正序与逆序 Grant 链](../../crates/deve-ledger/tests/ledger_scenarios.rs:425)实跑均为零次过去遍历，最终快照相同。 | 未发现丢失唤醒。[`wake`](../../crates/deve-ledger/src/state.rs:170)先取出仍 pending 的子项，再删除已终态依赖的索引键。缺失、parked、held 依赖仍可登记；提高限额会[单独重判全部 held 记录](../../crates/deve-ledger/src/ledger.rs:490)。 |
| 6. CRDT 生成器固定 `Dir` | **PARTLY CLOSED** | `65961267e` 的[随机生成器](../../crates/deve-crdt/src/testkit/mod.rs:696)确实使用事件 `id`，创建谓词已匹配 `New(_)`。唯一改动的 `src` 文件受 [`testkit` 模块门控](../../crates/deve-crdt/src/lib.rs:16)，其余改动在 `tests/`。此 delta 没有改变默认 CRDT 生产路径。 | [穷举生成器](../../crates/deve-crdt/tests/exhaustive.rs:1586)传入候选序号；[属性生成器](../../crates/deve-crdt/tests/tree_moveop.rs:1279)传入事件位置，fallback 仍固定 `Dir`。 |
| 7. Anchor 错误优先级与冻结 fixture | **PARTLY CLOSED** | `f79561381` 的 [D36](../../docs/research/2026-11-18-decision-log.md:44)、[账本](../../crates/deve-ledger/src/views.rs:189)和[独立 oracle](../../crates/deve-ledger/tests/oracle/judge.rs:345)一致，均为 `NotInPast → NotAntichain → NotVisible`。AN6 是[追加的新行](../../crates/deve-ledger/tests/common/fixtures.rs:1601)，双错误实际得到 `NotAntichain`。原 75 行的字段文本和预期结果均保留。 | [共享 intent 编号表](../../crates/deve-ledger/tests/common/fixtures.rs:210)修改了两个旧值，导致三条旧 fixture 的编码改变。 |
| 8. 精确 1 MiB 经 `deliver` | **CLOSED** | `2947d2cb9` 的[端到端测试](../../crates/deve-ledger/tests/ledger_scenarios.rs:368)先投递 `g1,c0`，再签发规范指定的 `t0` 变体。精确边界断言固定 `OpId`、`new:admitted` 和保留的完整 body；多一字节断言 `rejected:Malformed{size}`、无记录、快照相同。与 [§F 边界向量](../../docs/work/1b-b5.md:684)一致，测试实跑通过。 | 无。精确样本的帧长为 **1,048,644 字节**，因此在阶段 4 以后加上错误的 1 MiB 整帧上限，也会使准入断言失败。 |

### 增量发现与最小修复

**BLOCKER | 默认构建仍公开整副本快照（第 3 项未闭合）。** 投递 `g1,g2,c0,t0,k1` 后，默认调用者可从 `snapshot().docs[&c0].visible` 取得包含提案字符 `z` 的文本，也可读 `snapshot().tree.nodes`。普通 `.rlib` 的符号表有 `Ledger::snapshot`。外部类型探针还确认这两条访问路径可分别取得 `String` 和 `BTreeMap<NodeId, TreeEntry>`。该接口在基线已经存在，本次仅补了文档；按给定契约，整副本读接口必须限于 `testkit`。最小修复是门控 `snapshot()` 和仅供它使用的快照类型、导出，并把 `Ledger::snapshot` 纳入默认构建的外部负向编译探针。[快照物化](../../crates/deve-ledger/src/ledger.rs:722) · [公开导出](../../crates/deve-ledger/src/lib.rs:68)

**SHOULD_FIX | AN6 改变了三个冻结输入的身份。** `x` 从 73 变为 74，`fresh` 从 74 变为 75。我按 §A.3–A.4 独立组装相关 body，先用已发布的 `t0.body` 逐字节校准，再分别代入两个提交的编号。所得 `OpId` 前缀如下。`dURoot` 的变化来自它的 `auth_deps` 引用了 `uRoot`。现有断言仍通过，因为 oracle 和账本都收到了新构造的输入，而这三行的预期状态保持相同。最小修复是恢复 `x=73`、`fresh=74`，让 AN6 追加使用 75，在 §F 明示冻结后的追加规则，并固定这三条旧 ID。[编号变更](../../crates/deve-ledger/tests/common/fixtures.rs:210) · [依赖引用](../../crates/deve-ledger/tests/common/fixtures.rs:1524) · [fixture 的编码与哈希入口](../../crates/deve-ledger/tests/support/mod.rs:189)

| 旧 fixture | `cbc031756` | `b1658f846` |
|---|---|---|
| `uRoot` | `38e1d7917bb7` | `11aafd418b38` |
| `uE` | `e5665aa0be48` | `67583472d286` |
| `dURoot` | `72b6a2ef2ca7` | `b7be50b72f25` |

**SHOULD_FIX | 两个生成器的节点类型仍依赖枚举位置。** 以空历史、事件 `id=1` 为例，穷举生成器的两个 `New` 候选分别因 `out.len()` 为 0、1 得到 `Dir` 和 `Doc`。属性生成器首个事件即使 `id=1`，普通创建仍取位置 0 的 `Dir`，空视图上的 fallback 也固定取 `Dir`。这解释了为什么历史计数能完全通过，却不能证明所声称的按 ID 派生。最小修复是在两处都使用已有的 `derived_kind(id)`，并让 fallback 复用同一结果。无需增加枚举维度或随机抽样。[穷举候选](../../crates/deve-crdt/tests/exhaustive.rs:1561) · [属性生成器及 fallback](../../crates/deve-crdt/tests/tree_moveop.rs:1279)

**NICE_TO_HAVE | 遍历计数器使启用 `testkit` 的 `Ledger` 失去 `Sync`。** 同一 `T: Sync` 外部类型探针在默认产物上满足约束，启用 `testkit` 后得到 `error[E0277]: Cell<u64> cannot be shared between threads safely`。因此并发只读测试仅因开启诊断就无法编译。最小修复是把计数改为保留 `Sync` 的测试专用计数器，例如使用 relaxed 原子计数并在克隆时复制当前值。[计数器字段](../../crates/deve-ledger/src/state.rs:96) · [Cargo 对 feature 可叠加性的说明](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification)

### 本次门禁

以下命令均在被审 HEAD 实跑，退出码均为 `0`。测试总数按各测试程序的结果行相加；反引号内为输出原文。

| 命令 | 结果 |
|---|---|
| `cargo build --locked -p deve-ledger` | ``Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.29s`` |
| `cargo fmt --all --check` | 无输出 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | ``Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.95s`` |
| `cargo test --locked -p deve-ledger` | **95 passed，0 failed，1 ignored**。场景测试原文为 `test result: ok. 13 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.23s` |
| `cargo test --locked --workspace` | **329 passed，0 failed，2 ignored**。四个常规 P3 分片及 `oracle_reproduces_every_frozen_row` 均通过。 |
| `cargo build --locked -p deve-model --target wasm32-unknown-unknown` | ``Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.04s`` |
| `cargo test --release --locked -p deve-crdt --test exhaustive tree_undo_every_history_of_u11_bound -- --ignored --exact` | `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 43 filtered out; finished in 178.63s` |

**未覆盖。** 本次没有重新注入 M12/M13b，没有运行单独忽略的 `p3_heavy`，也没有重算全部 L0 签名向量、穷举无限历史或测量 768 MB 下的峰值 RSS。对解码边界、撤销、V3 和 hold/park 的结论限于本次 diff、相关调用路径及已运行的性质、差分和定向测试。没有修改源码、测试或契约。

### Delta review 2, verbatim

**合并裁决：not ready to merge to main。生产共识路径：PASS / no blocker。** 默认构建的快照泄漏已关闭，三条旧 fixture 的 `OpId` 已恢复，树生成器和 `Ledger: Send + Sync` 均已验证。剩余阻塞在验收证据：按仓库 README 从当前 HEAD 重新生成 L0 向量，生成器成功退出，却写出 `AN6 = 73`。当前规范和 Rust fixture 均要求 `AN6 = 75`。

审查基线为 `work/1b-b5-integration@82343b286614675483447dc6c8708450cb4a2ce4`。指定区间只有一个提交、八个文件。两份补丁和 stat 均与本地 Git 输出逐字节一致。审查结束时工作树干净。

### 上一轮四项裁决

| 发现 | 状态 | HEAD `82343b286` 的证据 | 剩余缺口 |
|---|---|---|---|
| A．默认构建公开 `snapshot()` | **CLOSED** | 方法、四个快照类型、重导出和专用内核导入都有 `cfg(feature = "testkit")`。默认 `.rlib` 与 `features=[]` 指纹产物的 SHA-256 相同。`nm -gU` 对 `snapshot` 和四个类型名均为零匹配，阳性对照 `deliver` 有一个匹配。外部 crate 在默认配置得到 `E0432` 和 `E0599`，同一源码对 testkit 产物通过类型检查。[专用导入](../../crates/deve-ledger/src/ledger.rs:65) · [方法](../../crates/deve-ledger/src/ledger.rs:714) · [类型定义](../../crates/deve-ledger/src/ledger.rs:754) · [公开导出](../../crates/deve-ledger/src/lib.rs:68) | 已检查 `Ledger` 的全部 `pub fn` 和 crate 根的全部公开项。`ops()` 仍按设计枚举各分支的操作 ID 与账本状态，`kept_body` 按 ID 读原件。未发现返回跨分支物化文本或树的默认公开方法。既有派生 `Debug` 仍可打印内部字段。[账本读接口](../../crates/deve-ledger/src/ledger.rs:595) · [Debug](../../crates/deve-ledger/src/ledger.rs:340) |
| B．AN6 改变三条冻结 `OpId` | **PARTLY CLOSED** | **数据修复已关闭。** 对 `cbc031756` 的 fixture diff 只有文档文字、`("AN6", 75)` 和末尾 AN6 行。按 §F 从原 75 行独立得到 72 个 Intent 列名称，再补 `x=73`、`fresh=74`，最后是 `AN6=75`。三条完整哈希均与冻结版本相等。[§F](../../docs/work/1b-b5.md:445) · [编号](../../crates/deve-ledger/tests/common/fixtures.rs:212) · [追加行](../../crates/deve-ledger/tests/common/fixtures.rs:1603) | Rust 测试没有直接比对这三条冻结哈希。L0 生成器与当前 §F 的分歧见下。 |
| C．两个生成器按枚举位置派生 kind | **CLOSED** | 穷举候选和 `TreeEvent.id` 使用同一 `id`。属性生成器从打乱的 ID 池取 `ids[events.len()]`，普通创建和 fallback 共用 `derived_kind(id)`。共享 testkit 同样按 ID 奇偶派生。例：首个事件 `id=1` 时，两个创建路径现在都得 `Doc`。[穷举候选](../../crates/deve-crdt/tests/exhaustive.rs:1561) · [属性生成器](../../crates/deve-crdt/tests/tree_moveop.rs:1279) · [testkit](../../crates/deve-crdt/src/testkit/mod.rs:466) | 改动只替换 kind 值。候选循环、随机抽样、固定种子、512 个属性用例和分片计数断言均未改。常规差分与完整 release U11 均通过。[属性配置](../../crates/deve-crdt/tests/tree_moveop.rs:1389) · [U11 精确计数断言](../../crates/deve-crdt/tests/exhaustive.rs:2020) |
| D．testkit 使 `Ledger` 失去 `Sync` | **CLOSED** | `WalkCount` 使用 relaxed `AtomicU64`，克隆时复制当前值。`past()` 只递增计数，遍历和裁决均不读取它。外部 `T: Send + Sync` 探针对默认、testkit 两个产物都通过。新增测试在普通 `cargo test` 和显式 `--features testkit` 下均实跑通过。[计数器](../../crates/deve-ledger/src/state.rs:99) · [遍历](../../crates/deve-ledger/src/state.rs:257) · [编译期测试](../../crates/deve-ledger/tests/ledger_scenarios.rs:565) | 仓内两次集成测试实际都启用了 testkit，因为 crate 的自 dev-dependency 请求了该 feature。纯默认构建的证据来自独立探针。relaxed 在这里足够，因为计数不负责同步其他状态。[Cargo 配置](../../crates/deve-ledger/Cargo.toml:34) · [Cargo 官方说明](https://doc.rust-lang.org/cargo/reference/resolver.html#features) · [Rust 原子顺序](https://doc.rust-lang.org/std/sync/atomic/enum.Ordering.html#variant.Relaxed) |

### 增量发现

**BLOCKER | 当前 HEAD 无法按文档逐字节复现冻结 L0 文件。** 我使用生成器指定的 `cryptography==44.0.0` 运行其 `main()`，将 JSON 输出截到内存。输入 D35 签署时的规范 `f9eb295cc`，返回 `0`，输出与签入文件逐字节相等。输入当前 HEAD，也返回 `0`，但 JSON 多出 `"AN6": 73`。生成器遍历了当前全部 76 行的 Intent 列，跳过了冻结后应先保留的两个 Undo 目标名。上一个提交已有生成文件漂移；**本提交新增的可观察冲突**是，重生成后的 `73` 会与 Rust `intent_numbering_matches` 读取的 `75` 直接相撞。签入的 18 个操作向量本身仍相等。最小修复是将历史 L0 复现命令或生成器输入固定到 D35 的规范版本，保留已发布的 `vectors.json`，并校验生成文件逐字节相等。[复现命令](../../docs/research/2026-11-24-b5-vectors/README.md:5) · [编号算法](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:165) · [输出字段](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:292) · [Rust 比较](../../crates/deve-ledger/tests/vectors.rs:46) · [L2 验收要求](../../docs/work/1b-b5-impl.md:30)

**SHOULD_FIX | 三条恢复的 `OpId` 缺少独立的 Rust 回归断言。** 具体反例就是上一提交的 `AN6=73, x=74, fresh=75`。该排列仍满足编号唯一、连续的测试。逐字节向量只覆盖 18 个操作，其中没有这三条；round-trip 的期望 ID 来自同一次 fixture 构造，且 `uRoot` 会因静态拒绝跳过比较。最小修复是在现有 fixture 测试中，对 `World::id` 加三条完整哈希断言，包含静态拒绝的 `uRoot`。[编号测试](../../crates/deve-ledger/tests/fixtures_shape.rs:53) · [向量覆盖范围](../../crates/deve-ledger/tests/vectors.rs:62) · [round-trip](../../crates/deve-ledger/tests/fixture_rows.rs:66) · [期望 ID 的来源](../../crates/deve-ledger/tests/support/mod.rs:195)

以下值由独立的 `python3 -I -B` 按 §A.3 构造 body，再用 `hashlib.sha256(b"deve-notebook.op-id\0" + body)` 计算。依赖 `g1`、`c0`、`t0` 也从字段重建，并与 L0 向量核对。[Envelope](../../docs/work/1b-b5.md:101) · [域标签](../../docs/work/1b-b5.md:124)

| Fixture | `cbc031756` 与 `82343b286` 相同的完整 `OpId` | `b1658f846` 前 12 位 |
|---|---|---|
| `uRoot` | `38e1d7917bb7c5d319ce50d9292633ccf37dfab31e105c5ef86d11c6eff79fa5` | `11aafd418b38` |
| `uE` | `e5665aa0be484f0d05a60c96dc4b004cf7b8cfc7ca340cca783e155a415eb4d2` | `67583472d286` |
| `dURoot` | `72b6a2ef2ca7cecc0d624efd3d51f1408d3f049ab1c88839902e63297a38e769` | `b7be50b72f25` |

**NEEDS_VERIFICATION | testkit 新增了 64 位原子操作的平台要求。** 固定工具链对 `powerpc-unknown-linux-gnu` 的 `rustc --print cfg` 只列出 8、16、32 和指针宽度原子操作；新计数器无条件引用 `AtomicU64`。本机未安装该目标标准库，项目也未把它列为本阶段门禁。若 testkit 需要支持此类目标，最小修复是仅在缺少 `target_has_atomic="64"` 时给诊断计数使用 `Mutex<u64>`。此项不影响本次宿主机结论。[计数器字段](../../crates/deve-ledger/src/state.rs:105) · [Rust 平台可用性](https://doc.rust-lang.org/stable/core/sync/atomic/type.AtomicU64.html)

### 门禁实跑

以下成功项均在指定 HEAD 观察到退出码 `0`。测试总数按各测试程序的结果行相加，反引号内为输出原文。

| 命令 | 本次结果 |
|---|---|
| `cargo build --locked -p deve-ledger` | ``Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.05s`` |
| `cargo fmt --all --check` | 无输出 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | ``Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.74s`` |
| `cargo test --locked -p deve-ledger` | **96 passed，0 failed，1 ignored**。场景测试为 `test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.31s` |
| `cargo test --locked --workspace` | **330 passed，0 failed，2 ignored**。常规穷举为 `test result: ok. 43 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 152.06s`。首次带输出过滤的调用因 `.cargo-build-lock` 写权限失败，随后直接运行原命令通过。 |
| `cargo test --locked -p deve-ledger --features testkit --test ledger_scenarios ledger_is_send_and_sync_with_testkit -- --exact` | `test ledger_is_send_and_sync_with_testkit ... ok` |
| `cargo test --release --locked -p deve-crdt --test exhaustive tree_undo_every_history_of_u11_bound -- --ignored --exact` | `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 43 filtered out; finished in 186.08s` |
| `cargo build --locked -p deve-model --target wasm32-unknown-unknown` | ``Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.15s`` |

**审查边界。** 完整 patch 未改变解码边界、错误优先级、hold/park 状态转换、撤销过滤或 V3 等级算法；未发现新增的、可由非可信字节触发的 panic 或无界分配。常规 P3 四个分片、冻结行 oracle 和六个 hold 测试均通过。本次未重跑 `p3_heavy`，未重新注入历史变异，也未重新审计整个 B5 实现。外部 crate 探针从仓库外通过 stdin 提交给固定版本 rustc；只读限制阻止写出临时元数据，正向探针使用 `-Zunpretty=mir` 完成类型检查并退出 `0`，未链接外部可执行文件。

### Delta review 3, verbatim

**合并判定：暂不建议合入 `main`。** 上轮的 `AN6` 编号问题已经修复，D35 的产物经独立 `cmp` 确认逐字节相等，三个历史 `OpId` 也都有实际执行的 Rust 回归断言。本次仍有一个 **BLOCKER**：新加的 `--check` 会把字节不同的文件报告为“逐字节相等”。这影响 L0/L2 的验收凭据。本提交没有改变账本生产行为，三项指定 Cargo 门禁均通过。

已核实分支为 `work/1b-b5-integration`，HEAD 为 `2e7a411dc879a340cf0fa0011255f7b8a89da3b6`，直接父提交为 `82343b286`。实际 Git 差异恰为指定四个文件。审查结束时 `git status --short` 无输出。

### 发现，按严重程度排序

**BLOCKER** — [gen_vectors.py:324](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:324) — 将已发布 JSON 的每个 LF 换成 CRLF，保留 D35 输入和全部 JSON 字段，在内存中运行原 `--check` 分支，仍退出 `0`，首行仍是 `vectors.json reproduced byte for byte`。文本模式读取时会归一化换行，导致字节验收假阳性。最小修复是把生成文本一次编码成 UTF-8 字节，检查分支用 `read_bytes()` 比较，生成分支用 `write_bytes()` 写同一份字节。回归用例应确认仅改变换行就退出 `1`。[README 的逐字节承诺](../../docs/research/2026-11-24-b5-vectors/README.md:13) · [L2 验收条件](../../docs/work/1b-b5-impl.md:30)

**SHOULD_FIX** — [gen_vectors.py:89](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:89) — 在当前规范最后一行仅去掉首列 `AN6` 外的反引号，保留其余八列。实测解析器把这条仍以 `|` 开头的行当成表尾，生成结果丢失 `AN6`，随后对历史 D35 文件运行 `--check` 竟退出 `0`。分隔行也被无条件跳过。最小修复是校验表头下的分隔行，在表内对每一条 `|` 开头但无法解析的行报出行号并失败，只在真正的表格边界结束。此问题来自既有解析器，本提交新增的检查路径会把截短结果报告为成功。[触发反例的规范行](../../docs/work/1b-b5.md:533)

### 1. L0 复现、编号与签名

只读环境下使用 `/dev/stdin` 传入 `git show` 的原始内容，没有创建 `/tmp/spec-d35.md`。`uv run` 因无法在 `~/.cache/uv` 创建锁临时文件而退出 `2`。按要求改用已有解释器 `<uv cached python>`，以 `-I -B -c 'import cryptography; print(cryptography.__version__)'` 实测输出 `44.0.0`。

令 `PY` 为上述解释器、`G` 为 README 中的 `gen_vectors.py` 路径，实际等价命令为：

```bash
git show f9eb295cc:docs/work/1b-b5.md | "$PY" -I -B "$G" --spec /dev/stdin --check
```

D35 退出 **`0`**，完整输出为：

```text
vectors.json reproduced byte for byte
agree    G-1 request length 141 141
agree    G-1 digest prefix 8d736e5c 8d736e5c
agree    g4 body length 269 269
agree    g4 OpId prefix aa826e2d aa826e2d
agree    1 MiB t0 body length 1048576 1048576
agree    1 MiB t0 OpId prefix b7e5fee1 b7e5fee1
18 ops encoded
```

我另将原生成分支的输出截到内存，把 UTF-8 字节交给 `cmp - docs/research/2026-11-24-b5-vectors/vectors.json`。共 **17,258 字节**，`cmp` 退出 **`0`**，stdout 和 stderr 均为空。由此可以独立确认本次签入文件确实逐字节相等。源码中 `--check` 分支只读目标文件，只有 `else` 分支以 `"w"` 打开它。[生成与检查分支](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:321)

当前规范命令 `"$PY" -I -B "$G" --spec docs/work/1b-b5.md --check` 退出 **`1`**，完整输出只有：

```text
vectors.json DIFFERS
```

逐字段比较确认，当前规范的 **18/18** 个操作与发布文件的 `body`、`body_len`、`op_id`、`signer`、`signature` 全部相同。当前完整生成结果仅在 `intents` 多出 `"AN6": 75`；删除这一项后，两个 JSON 对象整体相等。这解释了当前规范的退出码。[输出字段](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:311)

- **编号。** D35 解析出 75 行，HEAD 解析出 76 行。两者都算出 `x=73`、`fresh=74`，HEAD 再算出 `AN6=75`。代码先扫描冻结区的 Intent 列，再扫描其中的 Undo 目标，再处理追加区。编号逻辑中唯一相关字面量是规范明定的冻结行数 `FROZEN_ROWS = 75`。三个名字的编号均由扫描得到。[§F 原文](../../docs/work/1b-b5.md:445) · [冻结行数](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:27) · [编号实现](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:173)
- **表外行。** 在文末、已结束的表外追加同形行，解析结果不变。在 `AN6` 后、终止空行前紧接一条名为 `FAKE` 的有效行，普通生成退出 `0` 并给出 `FAKE=76`；该位置仍属于同一张 Markdown 表。实际可复现的边界缺陷是上面报告的畸形表内行导致提前终止。[表尾](../../docs/work/1b-b5.md:533)
- **签名。** 私钥由指定字节重复 32 次作为种子构造，操作签名输入为域标签加 body，G-1 签名也使用固定种子和固定消息。路径上没有随机选种或随机 nonce；这符合 RFC 8032 的 Ed25519 签名过程。[密钥构造](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:35) · [两处签名](../../docs/research/2026-11-24-b5-vectors/gen_vectors.py:270) · [RFC 8032 §5.1.6](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.6)

### 2. 三个冻结 `OpId`

**通过。** `git show cbc031756:crates/deve-ledger/tests/common/fixtures.rs` 确认旧映射为 `x=73`、`fresh=74`。该 fixture 文件自 `cbc031756` 至 HEAD 的差异仅有注释、追加 `AN6=75` 和追加 `AN6` 行。`cbc031756` 与 D35 的规范文件内容也相同。用历史规范重算所得完整哈希与新测试的三个常量逐一相等。[新断言](../../crates/deve-ledger/tests/fixture_rows.rs:113)

| 行 | 经历史规范重算并与 Rust 常量核对的 `OpId` |
|---|---|
| `uRoot` | `38e1d7917bb7c5d319ce50d9292633ccf37dfab31e105c5ef86d11c6eff79fa5` |
| `uE` | `e5665aa0be484f0d05a60c96dc4b004cf7b8cfc7ca340cca783e155a415eb4d2` |
| `dURoot` | `72b6a2ef2ca7cecc0d624efd3d51f1408d3f049ab1c88839902e63297a38e769` |

`World::build()` 遍历所有 fixture，`ensure()` 编码 body、计算 `op_id(&body)` 并存入表。`world.id(row)` 直接取这个结果，测试循环对三个固定行名都执行 `assert_eq!`。因此 `uRoot` 即使在阶段 3 被静态拒绝，其编码后的 ID 仍会进入比较。指定的包级测试实际打印 `test frozen_rows_keep_their_op_ids ... ok`。[构造与取值](../../crates/deve-ledger/tests/support/mod.rs:164) · [body 哈希](../../crates/deve-ledger/tests/support/mod.rs:195) · [uRoot 的规范结果](../../docs/work/1b-b5.md:522)

### 3. `testkit` 的 64 位原子限制

**现有 B5 构建目标可接受。** L4 工作项已记录该限制。字段、`WalkCount` 类型及实现、读取和递增入口均受 `#[cfg(feature = "testkit")]` 控制。默认库构建不含这个原子计数器；集成测试通过 dev-dependency 开启 `testkit`。`load` 和 `fetch_add` 都用 `Relaxed`，只累计遍历次数，不承担状态同步或裁决职责。[L4 限制](../../docs/work/1b-b5-impl.md:21) · [字段与实现](../../crates/deve-ledger/src/state.rs:94) · [递增入口](../../crates/deve-ledger/src/state.rs:257) · [Cargo feature](../../crates/deve-ledger/Cargo.toml:18)

用仓库固定的 `rustc 1.97.0` 逐个运行 `rustc --print cfg --target <目标>`，结果如下：

| 目标 | `target_has_atomic="64"` | 证据范围 |
|---|---|---|
| `x86_64-unknown-linux-gnu` | 有 | CI 的 `ubuntu-latest` 使用 x64 runner |
| `aarch64-apple-darwin` | 有 | 本次实际运行门禁的宿主 |
| `wasm32-unknown-unknown` | 有 | 工具链列出的目标，B5 的 wasm 门禁构建 `deve-model` |
| `powerpc-unknown-linux-gnu` | **无**，仅有 `8`、`16`、`32`、`ptr` | 当前 CI、工具链目标和 B5 门禁均未列入 |

因此，工作项的表述在**仓库当前配置的 B5 构建范围**内成立。32 位 PowerPC 开启 `testkit` 的限制是真实的。Rust Reference 将该 cfg 定义为相应宽度支持原子加载、存储及比较交换，标准库也明确列出 32 位 PowerPC 缺少 `AtomicU64`。[CI](../../.github/workflows/check.yml:12) · [固定工具链](../../rust-toolchain.toml:5) · [B5 wasm 命令](../../docs/work/1b-b5-impl.md:41) · [GitHub runner 规格](https://docs.github.com/en/actions/how-tos/write-workflows/choose-where-workflows-run/choose-the-runner-for-a-job) · [Rust 原子可移植性](https://doc.rust-lang.org/std/sync/atomic/#portability) · [Rust Reference](https://doc.rust-lang.org/reference/conditional-compilation.html#target_has_atomic)

### 4. 生产行为与共识结果

**通过。** `git diff --exit-code 82343b286..HEAD -- crates/deve-ledger/src crates/deve-crdt/src` 退出 `0`，无输出。四个变更文件是一个集成测试、研究目录 README、离线生成器和工作项记录。`vectors.json`、规范、生产编码器和准入实现均无差异。本提交修正了离线生成器对当前规范的编号；没有改变生产 `OpId`、签名、准入规则或裁决结果。D36 规定的 `NotInPast` → `NotAntichain` → `NotVisible` 顺序及 `AN6` 的 `NotAntichain` 结果均沿用父提交。[D36 决议](../../docs/research/2026-11-18-decision-log.md:44) · [工作项变更](../../docs/work/1b-b5-impl.md:21)

### 门禁与未覆盖范围

| 命令 | 退出码 | 本次结果 |
|---|---:|---|
| `cargo test --locked -p deve-ledger` | `0` | 97 passed，0 failed，1 ignored。新测试原文为 `test frozen_rows_keep_their_op_ids ... ok` |
| `cargo fmt --all --check` | `0` | 无输出 |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | `0` | ``Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.09s`` |

本次仅审查指定单提交。未重跑全工作区测试、被忽略的 `p3_heavy`、wasm 构建或 PowerPC 交叉编译。跨目标结论来自固定编译器的 cfg 实测。所有畸形规范和 CRLF 反例均在内存中构造，未修改仓库文件。
