# Deve-Notebook Phase 2 — P5 引擎独立设计研究

> 历史记录。现行范围与状态见 [work/2-p5.md](../work/2-p5.md)。

> Codex's report, verbatim (`gpt-6.3-astra`, max, read-only, 2026-12-15, from `.handoff/2026-12-15-p5-study.md`, kept locally). It holds no home path, so nothing was replaced. Its log shows it never opened Claude's positions file; the comparison is in [2026-12-15-p5-study.md](2026-12-15-p5-study.md).

**结论：建议把 P5 拆成八个可独立评审、合并的工作项。** `deve-core` 负责命令语义、签名编排、分支物化和产品读接口，`deve-ledger[store]` 继续独占事务、B5 判断、索引、恢复和提交顺序。两者通过事务内的受限只读接口连接。

在开始实现前，我认为有四个问题必须由 spec 明确解决。

| 优先级 | 问题 | 建议 |
|---|---|---|
| P0 | 仅凭 `visible()` 和 `VisibleChange` 无法可靠生成 S1 要求的全部冲突区间 | 为 CRDT 增加受限的字符相对顺序查询能力 |
| P0 | 可信回放没有增量报告接口，直接使用现有 reporting 入口会破坏 A3 | 增加 `apply_admitted_reporting`，单独评审 |
| P0 | 已存在的 schema v1 数据库缺少三个 P5 派生表 | 保持 schema v1，通过显式派生表重建升级 |
| P0 | P2d 已测出单个大型拒绝回执写入可达到约 706 MB，尚未计入冲突计算 | 在 P5 接入大型命令前改造回执写入方式，测完整进程峰值 |

另外，P4b 的 genesis 规则已经改变若干 S2 测试在产品入口上的预期结果，NV1 原定的测量时间也已经错过。这些应在 P5 spec 中正式纠正。

## 研究范围与证据

已核对 `main` 的 `HEAD` 为 `5f96e8e4a7bc3aa435af86714b653b7638cab33f`，研究前后工作区均干净。全程只读仓库，没有修改文件、执行构建、运行 Cargo 测试或提交。

我额外做了两项内存计算。第一项独立编码请求，复现了现有 C1、C5，并逐字节复现 B5 `e1` 的 body 和 `OpId`。第二项穷举小字符串，验证下文建议的单个 diff hunk 滑动算法。它们属于设计验证，没有验证尚未存在的 P5 实现。

以下使用这些路径缩写，行号均对应上述提交。

| 缩写 | 路径 |
|---|---|
| Plan | `docs/work/2.md` |
| S1、S2 | `docs/work/2-s1.md`、`docs/work/2-s2.md` |
| P2a、P2e、P2b、P2c、P2d、P4b | `docs/work/2-p2a.md` 等对应工作项 |
| B5、B6 | `docs/work/1b-b5.md`、`docs/work/1b-b6.md` |
| M | `crates/deve-model/src/` |
| L | `crates/deve-ledger/src/` |
| S | `crates/deve-ledger/src/store/` |
| K | `crates/deve-crdt/src/` |
| A | `apps/deve/src/` |
| T | `crates/deve-ledger/tests/` |

S1、S2 的 Errata after D52 优先于正文。下文明确区分已接受规则、实现现状和我的建议。

---

## Q1. 命令结算的接口与事务边界

### 推荐设计

**保留一个由 Store 驱动的结算流程，在完成记录查询后调用 `deve-core` 提供的命令准备函数。**

```text
apps/deve
  ├── 已验证的会话身份
  ├── DeviceKey / KeyStore
  └── 主机时钟
          │
          ▼
deve-core::Engine
  ├── 命令检查与构造
  ├── DeviceSigner
  ├── 分支视图缓存
  └── Store::settle_command
          │
          ▼
deve-ledger[store]
  ├── Immediate transaction + savepoint
  ├── request lookup
  ├── CommandCut → 调用命令准备函数
  ├── B5 trial + fixpoint
  ├── restore / record / delivery
  └── commit
```

这一边界符合 Plan Q3、Q4、Q8，也保留 P2e 和 P2d 已经验证过的事务与恢复机制。

### 1. 新增的 Store 入口

建议在现有 `settle_signed_entry` 旁提供一个形状如下的接口。以下是接口草图，生命周期和具体错误类型留给实现设计。

```rust
pub fn settle_command<F>(
    &mut self,
    key: RequestKey,
    repo: RepoId,
    digest: [u8; 32],
    prepare: F,
) -> Result<CommandSettlement>
where
    F: for<'cut> FnOnce(CommandCut<'cut>)
        -> Result<PreparedCommand>;
```

`CommandCut<'cut>` 是 Store 提供的受限只读借用，绑定当前写事务的 `WriteRows`。它提供命令需要的查询，禁止持有跨事务的 redb 引用，禁止任意表写入。

`PreparedCommand` 至少表达三类结果。

- **无记录返回。** 会话检查失败、时钟不可用、签名设备服务失败等。
- **签名前拒绝。** 稳定错误码和 S1 的 typed detail。
- **准备完成。** 已签名的帧或可确定性读取的私有帧序列、成功时的 detail，以及可选的别名变更。

Store 内部抽出两种请求共用的事务驱动代码，保留两套不同的最终判断规则。命令不能获得 `waiting`，也不能进入 `rejected_seen` 的处理分支。

`deve-core` 自身可以拆借 `store`、`signer` 和 `views` 三个独立字段。闭包借用后两个字段，不需要重新借用整个 `Engine`，也无需 `Arc<Mutex<Store>>`。

现有实现依据为 `S/settlement.rs:42–147,158–238`、`S/mod.rs:448–478`，以及 P2e「The request transaction」第 56 行起。

### 2. 逐步执行顺序

| 步骤 | 负责方 | 行为 |
|---|---|---|
| 1–3 | P6 协议适配器和 M 的规范编码器 | 参数、限制、creating key、digest 检查 |
| 3a | Store | 核对 pinned `RepoId`，失败时不开写事务 |
| 4 | Store | 开 `Immediate` 写事务，先取 savepoint，再打开任何表并查询记录 |
| 4a | Store | 同 digest 的终态直接返回原回执，abort，不调用命令准备函数 |
| 4b | Store | 终态或 claim 的 digest 不同，返回 `RequestConflict` |
| 5 | Core | 校验 host key 和连接建立时绑定的 author |
| 8 的签名前部分 | Core，通过 `CommandCut` | 包含关系、文档状态、冲突、树、控制操作、授权、G9 等完整检查 |
| 签名 | Core 调用主机注入的 signer | 所有检查通过后，按照固定构造顺序签名 |
| 6、8 | Store | 逐帧执行 B5，每帧后运行完整 fixpoint，最后判断整个请求 |
| 终态 | Store | 成功写入 admission、记录、索引和 delivery。拒绝则先恢复，再写拒绝记录 |
| 10 | Store 和 P6 | 恢复或提交失败时停止服务，通过重开和原请求重发确定结果 |

依据为 S2:152–197，S1:312–349，Plan:721–726。Plan 最后一次修订已经明确每个请求 op 后运行完整 fixpoint，早期选择性唤醒方案不应继续使用。

### 3. 如何保证签名时和判断时的 `C` 相同

这里需要精确定义 `C`。

`C` 是当前请求开始试验之前，唯一 writer 所拥有的已提交状态。请求准备、授权选择和签名均在这一个状态上执行。

- 在 `prepare` 返回前，Store 不执行任何该请求的 B5 delivery。
- writer 不让出给其他命令、外部 delivery 或 limit raise。
- 所有读取都来自这一事务的同一份行，不能在命令构造中调用另一个独立的 `Store::heads()`。
- 视图缓存只有在其版本与本次 `CommandCut` 相符时才可使用。
- B5 trial 从这个 `C` 开始，之后可以看到该请求此前的帧及其唤醒效果。这是 B5 的必要行为。

最后一点尤其重要。不能要求每一帧都在完全不变的 `C` 上判断，否则第二帧无法依赖第一帧。需要保持不变的是**签名前的决定状态与整个 trial 的初始状态**。

P2d 已经提供了同一事务内的 admission、唤醒和临时副本管理，见 `S/engine.rs:143–192,350–445`。P5 应复用它。

### 4. 签名接口

建议 `deve-core` 拥有一个最小的设备签名 trait。

```rust
pub trait DeviceSigner {
    fn public_key(&self) -> SignerKey;

    fn sign_op_body(
        &self,
        body: &[u8],
    ) -> Result<[u8; 64], DeviceSignError>;
}
```

`apps/deve` 用本地 wrapper 实现该 trait，内部调用：

```rust
key_store.sign(Domain::OpSig, body)
```

`A/device.rs:23–47,142–154` 已经在 `KeyStore` 内添加签名域标签，Core 必须传入未加标签的 body，避免重复添加 `TAG_OP_SIG`。

Core 构造 body 后，使用 Ledger 已公开的编码、静态检查、绑定检查和哈希函数。`L/lib.rs:48–78` 提供这些基础入口，`L/encode.rs:29–50` 的编码本身不等于完整合法性检查。

根据 B5:124–139，`OpId` 仅依赖 body。因此可以先生成所有 body 和 ID，完成后续 chunks、控制操作预演及 G9 检查，然后才第一次调用 signer。

根密钥、PKCS#8、`age` 以及解锁代码继续留在 `apps/deve`。`A/lib.rs:13–36` 已经区分设备键和 `owner` 功能。P4b:39–48,124 的 seam 正是插入 Core 的位置。

### 5. 一个构造好的 op 最终没有 admitted 时

建议冻结以下规则。

| 情况 | 请求结果 | 记录 |
|---|---|---|
| 签名前语义拒绝 | `rejected` | 对应 code 和 detail，`failing = None` |
| B5 copy refusal、静态拒绝或已记录拒绝 | `rejected` | B5 内层名称，`failing = Some(index, op_id)` |
| B5 hold | `rejected` | `CapacityExceeded` 或 `DependsOnHeld`，带 failing |
| 所有帧最终 admitted | `committed` | 每个 occurrence 的 `new` 或 `duplicate` |
| 已经达成 | `committed` | 零 ops，detail `0x0001` |
| 别名 CAS 成功 | `committed` | 零 ops，detail `0x0000`，同事务更新 aliases |
| 时钟不可用且确实需要时钟 | `ClockUnavailable` | 无记录 |
| 事务、存储完整性故障 | 步骤 10 | 停止服务，重开确定结果 |

拒绝记录的 `op_count = 0`。`failing.index` 为零基的构造顺序，区别于输入的 `splice_index`。失败帧的 `OpId` 即使因静态拒绝而没有进入 `ops`，仍然可以由已构造的 body 得到。

依据为 S1:671–673,679，S2:248–265,1474，`S/codec.rs:193–218,250–263`。

**尚未规定的两处优先级，我建议这样解决。**

1. 多帧试验同时出现拒绝和 hold 时，沿用 P2e 的类别优先级，先取构造顺序中第一个真正的 B5 拒绝或 copy refusal，其次取第一个 hold。不要根据后继帧最后读到的状态覆盖前面的具体原因。该选择会决定永久错误记录。
2. 正确构造的命令，其外部依赖均已 admitted，内部依赖均来自先前构造的帧。若所有失败状态最终只有 parked，又找不到任何已拒绝或 held 的前置帧，这是命令构造器或 Store 一致性故障。建议按内部故障停止本次结算并停止该 writer，禁止为此发明 `waiting` claim 或随意写入 `UnknownBase`。

S2:196 明确规定命令永不等待。`S/codec.rs:208–211` 也已经拒绝 command waiting claim。

### 6. 回滚和发布

沿用 `S/settlement.rs:176–238` 的顺序。

- 丢弃 trial、临时副本和所有 table guard。
- `restore_savepoint` 成功后重新打开表。
- 必要时重新加载树，撤回新增的内存 hold。
- 写入命令拒绝记录及分页。
- 成功 commit 后才允许发布回执、更新产品视图和通知订阅者。

命令拒绝不写 `rejected_seen`。S2:261–265 将它限定为 rejected signed entry。

真实的签名服务拒绝和密钥不可用也需要单独处理。`A/device.rs:41–47` 已有两种失败，S2:1337 给出了 `SignRefused` 和 `DeviceKeyUnavailable`。建议把它们处理为可重试的主机环境错误，零记录、零 admission，允许原 ID 重试。不能把设备故障永久记成 `SigningRefused:NoGrant`。

### 7. Signed entry 的产品入口也要收口

现有 `A/identity_store.rs:157–190` 在应用层先查询记录、检查 genesis，再调用 Store。P4b 的单进程独占打开使它成立。

P5 应提供统一的产品 signed-entry 入口，在 Store 的步骤 4 后执行 genesis 限制，再进入 trial。P6 的 `entry.submit`、`init` 和 journal 恢复必须全部经过这个入口。

原先的底层 `settle_signed_entry` 可保留用于现有 Ledger 差分和内部测试，但产品代码不能存在绕过 genesis 检查的路径。

依据为 P4b:124,420–429，S2:1482。

### 放弃的替代方案与风险

- **Core 先查状态、签名，再调用原 `settle_signed_entry`。** 这会产生两处记录查询以及两套结算语义，无法自然表达签名前拒绝、alias 和 command detail。
- **让 Core 直接操作 redb transaction。** 会泄露事务生命周期及 schema，破坏 Q3 的职责划分。
- **让 Ledger 依赖 Core 或设备密钥。** 会形成反向依赖，并将会话和命令语义压入 B5。
- **整批缓存所有展开帧。** 16 MiB 请求可包含大量短 splice，展开后的 op 数量及内存远超请求大小。建议先形成可重复生成的紧凑计划，完成全量预检，再按构造顺序生成签名帧。必要时分段私有暂存，绝不拆分持久事务。

最长的 diff 或旧基线回放可能长时间占用 writer。第一版应优先证明一致性，单独测量该占用。若以后把准备工作移到 writer 外，必须对全部决定输入进行版本复核。

**Needs the owner: yes —** 新 crate 和 Store 产品接口需要确认，多失败选择、签名设备故障以及异常 parked 的处理将影响结算合同。推荐方案保持现有 op 格式、签名域和依赖方向。

---

## Q2. 永久请求字节、向量和错误码

### 推荐设计

沿用 `M/request.rs:29–46,63–109` 的 `RequestV1` 和流式 `emit`，增加显式 `Command` form。所有方法用同一个 typed catalog 分派规范编码。

### 1. 公共编码

依据 S2:114–150、1135–1157 和 B5:64–72，建议第一次实现时明确冻结所有这些方法的 `method_version = 1`。

```text
u16(1)
‖ repo[32]
‖ u8(0x01)
‖ str(method)
‖ u16(1)
‖ author[32]
‖ args
```

```text
digest = SHA-256(
    b"deve-notebook.request-digest\0" ‖ request
)
```

下表采用以下定义。

- `I32` 为 32 字节原始 ID，`I16` 为 16 字节原始 ID。
- `str(s)` 为 `u32_be(UTF8 字节长度) ‖ UTF8(s)`。
- `set32(F)` 为 `u32_be(count) ‖ ID₁ … IDₙ`，按原始字节严格递增。
- `opt16(None)` 为 `00`，`opt16(Some(x))` 为 `01 ‖ x[16]`。
- `B = branch[16] ‖ set32(base) ‖ intent[16]`。

这里的 `B` 是 S2 §6 的参数缩写。

### 2. 各方法的 args

我在内存中按下表独立编码了每个方法。最后两列给出样例的完整请求长度和 SHA-256 十六进制前 12 位，便于 spec 作者交叉检查。

| 方法 | args 的精确顺序 | 样例字节数 | digest 前缀 |
|---|---|---:|---|
| `doc.create` | `parent[32] ‖ B ‖ str(name)` | 189 | `9876fb9c87c1` |
| `dir.create` | `parent[32] ‖ B ‖ str(name)` | 189 | `494e7ce0b6fb` |
| `tree.rename` | `node[32] ‖ B ‖ str(name)` | 190 | `868bfa92bb36` |
| `tree.move` | `node[32] ‖ B ‖ dst[32]` | 214 | `6fceb395bd19` |
| `tree.delete` | `node[32] ‖ B` | 184 | `fde7aebb00b4` |
| `tree.restore` | `node[32] ‖ B ‖ dst[32]` | 217 | `2ea659bf8f44` |
| `anchor.create` | `B ‖ str(name) ‖ str(message)` | 165 | `729e7df5c8ec` |
| `undo.intent` | `B ‖ target_author[32] ‖ target_intent[16]` | 200 | `6a69397641fb` |
| `redo.ops` | `B ‖ set32(targets)` | 217 | `4e77aacd1002` |
| `branch.alias.put`，创建 | `str(name) ‖ 00 ‖ to[16] ‖ intent[16]` | 128 | `8e7a91fa076f` |
| `branch.alias.put`，改指向 | `str(name) ‖ 01 ‖ expected[16] ‖ to[16] ‖ intent[16]` | 144 | `5caab64497ab` |
| `branch.alias.remove` | `str(name) ‖ expected[16] ‖ intent[16]` | 130 | `42922fed87fd` |

这些样例统一使用 B5 的 `R1`、author `P`、intent 1000，分支为 `0x42 × 16`，base 为 `{t0}`，node 为 `c0`，parent 和 dst 为 ROOT，name 为 `é`，message 为 `m`，undo 的目标为 `(A,7)`，redo 的目标为按字节排序的 `{uP,uA}`，alias 的 expected 和 to 分别为 `0x42 × 16`、`0x43 × 16`。

**这些是编码样例，其中若干故意没有符合执行语义的 base。** 输入 ID 取自 `docs/research/2026-11-24-b5-vectors/vectors.json`，ID 表示和 fixture 规则见 B5:438–449，`M/id.rs:118–132`。

几个容易引入永久差异的地方：

- create 的 `kind` 已由方法名区分，args 不额外写 kind。
- `tree.delete` 不额外写 `TRASH`。
- `tree.move(n, TRASH)` 与 `tree.delete(n)` 即使产生相同业务效果，也保留不同规范请求。
- alias 的 `remove.expected` 是必填 ID，没有 option 标签。alias 的两个方法都没有 `B`。
- base 和 redo targets 必须在进入 `Frontier` 构造器之前检查严格顺序与重复。`M/frontier.rs:12–50` 的集合语义可能消除原始输入中的错误。
- 路径、别名解析的原始拼写、creating key、request ID、选中的 grant、主机时间、签名都不进入 command digest。

### 3. `doc.edit` 和新的合法向量

现有编码保持 S2:477–481 的定义。

```text
doc[32] ‖ B ‖ merge:u8 ‖ input

input = 01 ‖ u32(count)
           ‖ Σ(pos:u32 ‖ len:u32 ‖ str(text))
      | 02 ‖ str(whole)
```

现有 C1–C4 的第二个 splice 超出 `t0` 的长度，S2:473 已经说明它们只测编码。C5 是合法 whole 输入。

**建议新增 C6，直接连接请求编码与已冻结的 B5 `e1`。**

| 字段 | 值 |
|---|---|
| repo | R1 |
| method | `doc.edit` v1 |
| host key / author | D4 / U1 |
| doc | `c0` |
| branch | MAIN |
| base | `{t0}` |
| intent | `IntentId::from_u64(10)`，即 fixture `e1` |
| merge | false |
| splices | `[(1,1,"")]` |
| 初始 admitted 历史 | `g1,c0,t0,tX,g7` |
| 预期 | 删除原始 `b`，最终 `Xa` |

我得到的规范请求长度为 **199 字节**，digest 为：

```text
3ea2133caeb39c811d0f9e80d47422d7dc1f68276c541678a78fa5fcacc7f8aa
```

预期 body 长度为 **277 字节**，其 `OpId` 为：

```text
95f490dbeac3e4df362c0880d5918ea9bcafd4ec745f80e2392dcf1e2ccd74ba
```

我独立构造的 body 和 ID 与仓库中 `e1` 的已发布向量完全一致。该例还能检验 `{t0}` 的 replay past、`g7` 引入的 `tX`、创建见证省略和旧基线删除。

同时建议增加一个合法的 emoji replace，D2/P 使用 `g4`，base `{t0}`，intent 1000，`[(1,1,"🙂")]`。我计算的请求长度为 203 字节，digest 为：

```text
e8778a668e9666e1e265719eff534bbf2f26af6cb1be83f44a8ae9e37d10925d
```

这两个向量均仅完成了本次内存编码计算，尚待正式独立向量和真实 Rust 引擎验证。

### 4. 如何保证向量独立

建议采用 P2a、P4b 的既有方法。

1. 在生产编码器开发前，由独立作者依据 S2 和 B5 原始字段编写第二套编码程序。
2. 输入使用已发布的 B5 fixture 数据或直接指定的原始字节。不得把 Rust encoder 的输出当预期输入。
3. 冻结每条向量的 typed 输入、请求十六进制、长度、完整 digest、预期拒绝类别。合法执行向量再增加 body、OpId、签名和回执。
4. Rust 原生、wasm、后续 P6 multipart decoder、P7 journal 各自读取同一组冻结向量。
5. 用独立生成程序的 `--check` 检查归档向量。修改方法版本必须保留旧向量及旧版本读取能力。

仓库已有可遵循的结构：

- `docs/research/2026-12-02-s2-vectors/gen_vectors.py`
- `docs/research/2026-12-05-s1-record-vectors/README.md:110–164`
- P4b:46–55,302
- S2:1484

负例应覆盖 option 标签、空集合、重复 ID、乱序、Unicode 组合字符、NUL、长度溢出、额外尾字节、method version、作者和 intent 变化。尤其要验证 `None` 与 `Some(MAIN)`。

### 5. P5 首次持久化时冻结的错误码

S1:671–680、S2:1249–1270,1347–1355 决定了以下全集。

| detail tag | P5 必须固定的字符串 |
|---|---|
| `0x0010` | `BaseConflict:RunBroken`、`BaseConflict:GapBroken`、`BaseConflict:AmbiguousSlide`、`BaseConflict:MovedToTrash` |
| `0x0011` | `BaseNotRepresentable` |
| `0x0012` | `NodeChanged:name`、`NodeChanged:parent` |
| `0x0012` | `NodeNotPlaced:node`、`NodeNotPlaced:parent`、`NodeNotPlaced:dst` |
| `0x0012` | `NotADirectoryTarget:parent`、`NotADirectoryTarget:dst` |
| `0x0012` | `NotTrashedInBase`、`DescendantsChanged`、`NameExists`、`WouldCreateCycle`、`NodeNotInBase`、`TargetTrashed`、`TargetUnplaced` |
| `0x0013` | `SigningRefused:Revoked`、`SigningRefused:LeaseExpired`、`SigningRefused:NoGrant` |
| `0x0013` | `AliasNotAuthorized:Revoked`、`AliasNotAuthorized:LeaseExpired`、`AliasNotAuthorized:NoGrant` |
| `0x0000` | `UnknownBase`、`AliasChanged` |
| `0x0000` | 已冻结的 B5 名称，包括 `EmptyUndo`、`InvalidRevert`、`OutOfRange` 和构造后失败的全部 B5 内层名称 |

补充三点。

**第一，** B5 名称按照 ADR 0025 §5 保持既有表示，例如 `Malformed{undo-target}`、`Unauthorized:Revoked`、`CapacityExceeded`。不能统一改造成另一种命名风格。参见 `L/reject.rs:138–153`。

**第二，** `DependsOnRejectedRequest` 已出现在 P2e 实现中，见 `S/settlement.rs:329–334`。一旦存在实际非测试写入，D52 所谓“到 P5 首次记录之前可以改名”对这个码已经失效。它也不适用于命令自身的 trial。

**第三，** `AuthorNotBound`、`CommandNeedsHostSession`、`ClockUnavailable`、`RequestConflict`、`AliasReserved`、`SplicesOutOfOrder`、`InitLedgerNotEmpty` 等没有命令终态记录。P4b:298 列出的本地错误经 S2:1479 确认为非持久化错误。它们需要在产品协议首次发布前稳定下来，P5 的持久化本身没有冻结它们。

建议用 M 中的有类型枚举统一映射错误名、子码、记录资格和详情标签。当前 `S/codec.rs:250–263` 只排除部分非法字符串，没有保证 code 与 detail 的组合符合 S2。

### 放弃的替代方案与风险

拒绝直接哈希 JSON、Rust enum ordinal、自动序列化布局或平台宽度整数。它们都会让重放、跨语言客户端和 future delivery proof 依赖实现细节。

同样不建议在协议实现阶段才补全其他方法的向量。命令一旦进入实际 store，digest 已经成为恢复主数据。

**Needs the owner: yes —** 这里首次固定其余 11 个方法的规范请求字节、方法版本、永久 digest 和命令终态错误码。现有 signed-entry 编码、B5、receipt layout 和已有域标签保持不变。

---

## Q3. 派生表和已有 schema v1 数据库

### 现状

**三个表目前全部缺失。**

`S/disk.rs:35–49` 的 derived 表清单只有：

```text
docs, waiting, grants_by_grantee, revocations_by_grant,
control_levels, heads, counters, delivery, claim_ops,
reach_L_*, reach_R_*
```

P2b:361 明确把 `heights`、`history_order`、`intents` 交给 P5。

### 1. 按 S1 加入三个表

| 表 | Key | Value |
|---|---|---|
| `heights` | `OpId[32]` | `01 ‖ h:u64_be` |
| `history_order` | `dag[33] ‖ h:u64_be ‖ OpId[32]` | 空 |
| `intents` | `author[32] ‖ intent[16] ‖ dag[33] ‖ OpId[32]` | 空 |

`dag` 按 S1:126 固定为 repository、tree 或 document 的 33 字节表示。值版本遵循 S1:676，unit-valued 索引不写版本字节。

对每一个 admitted op，定义：

\[
h(o)=
\begin{cases}
0,&P(o)\cup A(o)=\varnothing,\\
1+\max\limits_{d\in P(o)\cup A(o)}h(d),&\text{其他情况}.
\end{cases}
\]

其中 \(P\) 是 `parents`，\(A\) 是 `auth_deps`。

需要覆盖治理操作和控制操作。`intents` 收录所有 admitted op，undo builder 再根据目标 DAG 和 primary kind 过滤。

原始键值成本为每个 admission 至少：

\[
(32+9)+(33+8+32)+(32+16+33+32)=227\text{ B}.
\]

尚未包括 redb 页结构、碎片、元数据和写放大。按 P2d 官方工作负载的 1,108,076 个 admission 计算，约增加 **251.5 MB 原始逻辑数据**。这主要是磁盘和缓存压力，D44 原来的 reachability 指标不能直接覆盖它。

依据为 S1:282–307、P2d:535–540。

### 2. Online 和 rebuild 共用 admission 投影

推荐扩展 `S/engine.rs:517–547` 的 `project_admission`。

它已经由两条路径调用：

- 实时 admission，`S/engine.rs:350–387`；
- 从 primary 重建，`S/rebuild.rs:153–225`。

把 height 计算、三个表的插入放入同一个投影函数。依赖的 height 必须已存在，缺失应当是 `StoreCorrupt`。计数加一使用 checked arithmetic，遵循 S1:132–134 的 `CounterOverflow` 停止规则。

注意实时 admission 可能在当前 op 的 `ops` 记录写入前进行投影，见 `S/engine.rs:182–192`。因此当前 op 的 header、author、intent 和 ID 必须使用调用参数，不应重新去 `ops` 查询。

wake、limit raise、正常 admission 和 rebuild 都必须经过同一投影。

### 3. 已有 v1 Store 的处理

这是一个真实兼容性问题。

`S/lifecycle.rs:110–133,221–250` 检查 schema 为 1，然后通过 `ReadRows::read` 打开所有预期表。`S/disk.rs:64–98` 对不存在的表返回错误。

单纯增加三个表定义，会使升级前的合法 v1 数据库无法正常打开。反过来，让第一次写入自动创建三个空表，更危险，因为旧历史会静默缺失。

**建议采用显式派生表重建升级，并维持 `meta.schema = 1`。**

1. 新建数据库一次创建所有表。
2. 普通 open 检查三个表存在，并检查它们各自的行数与 `dag_log` 一致。
3. 缺少表或行数不一致时拒绝普通 open，提示使用带 pin 的派生表恢复操作。
4. 复用 `Store::recover_derived`，只要求 primary 存在，通过一个 `Immediate` 事务重建全部 derived 表。
5. 重建后重新打开，重新加载树，清空两类缓存，重置 delivery generation。
6. P6 提供正式恢复命令，P5 先完成库接口验收和兼容性文档。

依据为 S1:44–47,86,267–280，P2b:125–155，`S/mod.rs:345`、`S/lifecycle.rs:253–277`、`S/rebuild.rs:58–101`。

行数检查还用于防止用户升级后又用旧二进制写入。旧代码可能完全忽略新增表，新程序重新打开时必须能发现这类缺行。行数一致只能提供有限的结构检查，不能证明表内所有值正确。

### 4. 重建相等性的验收

应沿用 P2b 的同一个 store、两种损坏方式和不同因果重建顺序，再增加产品查询。

| 投影 | 必须比较的内容 |
|---|---|
| primary | 每张表逐键逐值相等，包括 `received`、aliases、claims、receipt pages |
| 历史 | 每个固定 Frontier、每个过滤条件、每种页大小的完整序列和页内续读位置 |
| 文本 | `(CharId, scalar, author)`、精确 heads、control 和 undone |
| 树 | node、kind、placement、parent、name，包括未放置节点的语义 |
| Undo/redo | 相同基线下构造出的目标集、顺序、V3 level 和预览结果 |
| 分支 | MAIN、proposal、`k1`、`e1`、跨分支创建见证 |
| 锚点 | 空锚点、重名、可见性、固定版本解析 |
| live delivery | 新 generation、空 delivery、旧 live cursor 无效 |
| 请求 | 相同回执、状态、fingerprint 和分页 |

历史页应额外测试：

- 页大小 1、2、3、大页以及单个巨型 op 横跨多个页；
- 两个相同高度的并发兄弟逆序 admission；
- 有 `auth_deps` 的跨 DAG 高度；
- history 查询期间追加新 op；
- 第一页后重建，再用保存的相同 Frontier 继续读取；
- restore 到缺少 F 中某个 ID 的旧备份。

其中 `k1` 必须断言 MAIN 在 `{m}` 上是 `abM`，并断言 stale delete 的目标 ID。只比较最终字符串不足以证明重建正确。

参考 `T/persistent/mod.rs:221–486`、`T/settlement/model.rs:179–250` 和 Plan:507–508。

### 放弃的替代方案与风险

- **升级到 schema v2。** 三表均可由 primary 重建，目前没有必要引入永久主数据迁移。如果需要严格禁止旧二进制再次打开，则 schema v2 是可考虑的另一个选择。
- **缺表时自动创建。** 缺失的历史会被当成不存在。
- **普通 open 遇到任意损坏都自动重建。** 容易掩盖真实损坏，而且会无提示改变 live generation。
- **比较重建前后全部底层字节。** reachability chain、节点 ID 和 generation 允许不同，S1:277–280 要求比较查询语义。

**Needs the owner: yes —** 三张派生表的逻辑布局已由 S1 接受，但实际落盘及旧 v1 数据库的升级政策需要确认。推荐方案不改变 primary 字节、schema 数字、op、wire 或 hash。

---

## Q4. 分支视图副本和旧基线副本

### 1. 两种副本必须分开管理

P2d 的 judging replica 包含一个 DAG 上所有分支的 admitted 操作。它适合 B5 的判断，并且已有缓存不变量 H。

S1:424–436 规定服务视图的副本只能持有对应分支的视图。即使目前某个文档只有 MAIN，也不建议建立判断副本和产品副本别名共享的优化。

| 副本 | 所有者 | 内容 | 生命周期 |
|---|---|---|---|
| Judging text | Store | 文档所有分支的 admitted ops | 现有 `hot` LRU |
| Judging tree | Store | 所有分支 | 常驻 |
| Current view text | Core | 某分支、某文档的可见 admitted ops | 独立的按字节 LRU |
| Current view tree | Core | 某分支的树视图 | MAIN 常驻，其他分支按需 |
| Stale-base replica | Core 的命令准备过程 | `view(closure(B), branch)` | 默认仅活到命令准备结束 |
| Control preview | Core 的命令准备过程 | `C` 加请求自身的控制 op | 临时独占，完成即释放 |

Core 可以拥有由 `deve-ledger` 提供的 opaque `TextView`、`TreeView` wrapper。这样 Core 管理缓存、rope 和业务语义，Ledger 封装历史解码、kernel event 转换和 `ReplayPast`，保持 Plan Q3 的依赖图。

直接增加 `deve-core → deve-crdt` 虽然仍是向下依赖，但超出 Plan 列出的直接接口。若采用，必须明确写入 dependency contract 并取得批准。

### 2. 加载算法

对 branch \(b\)、固定 Frontier \(F\) 和目标 DAG \(d\)，定义：

\[
V(F,b,d)=
\{o\in \operatorname{closure}_L(F):
\operatorname{target}(o)=d,\ \operatorname{vis}(o,b)\}.
\]

其中 `closure_L` 包含显式 heads 本身，并沿两种依赖边闭包。

具体步骤：

1. 检查所有显式 head 均已 admitted 且对该 branch 可见。
2. 求 L 闭包成员关系。可以利用 reach_L 对源 DAG 行逐项查询，不必把整个跨仓库闭包复制进内存。
3. 按 `dag_log` 的 `seq` 扫描对应 DAG。
4. 先确定 L membership，再确定 branch visibility。
5. 用 parse-only `stored_admitted` 解码被选中的行。
6. 按 `seq` 顺序喂给新的 kernel replica，向 kernel 提供严格的 R membership。
7. 根据被选中的操作重新计算该 DAG 的精确 R heads。

`S/engine.rs:688–794` 已有全 DAG 加载框架，`S/replay.rs:12–90` 已有精确的 R 查询适配器。

实现时有一个容易漏掉的细节。现有 `check_docs_sequence` 将 replica 的 events 总数与 `docs.next_seq` 比较。过滤分支后，这两个数字一般不同。必须分别维护物理 `seq` 扫描计数和实际送入视图的事件计数，不能让过滤后的副本复用原来的相等断言。

### 3. P2c 的 trusted replay 可以直接使用

这一点已有充分依据。

P2c:45 明确允许任何普通 `apply` 接受的、按因果顺序排列的 parent-closed subset，并直接列出 branch view 和 stale base。

B5:334–344 的视图定理提供两个条件。

1. 一个可见文本或树操作的 own-DAG parents 仍在这一视图中。
2. 每个可见文本操作对应的 creating Move 也在整个分支视图中。

所以经过完整 L 闭包、branch 筛选和目标 DAG 筛选后，普通 `apply_admitted` 的前提成立。R 查询可以从全局 R index 获得，因为该操作的 replay past 已全部保留在所选视图中。

这一结论不允许提前过滤 `auth_deps` 中的其他分支操作。

- `k1` 的测试要求 `{m}` 的 MAIN 视图为 `abM`。
- `e1` 的 `auth_deps` 通过 `g7` 引入 `tX`，所以 `{e1}` 的文本为 `Xa`，下一次文本操作的 parents 为 `{e1,tX}`。

见 S2:620–622,890–894，`T/ledger_scenarios.rs:200–243`。

### 4. 当前视图如何保持最新

建议 Core 的 view cache 使用 `(代次, branch, target)` 为主键，同时保存实际的版本证明，例如对应 DAG 的精确 R heads 和已消费的 delivery 位置。

每次成功提交后：

- Store 返回该 commit 的首次 admission 顺序。
- Core 按顺序筛选每个已缓存视图可见的事件。
- MAIN 操作更新 MAIN 及相应 proposal 视图。
- proposal 操作只更新该 proposal 的视图。
- 对每次应用产生的变化更新 rope、字符身份索引和 heads。
- 若发现 delivery 缺口、截断、generation 变化、缓存资源不足，丢弃受影响的缓存，下次精确冷加载。

应允许缓存暂时缺失。任何查询在使用缓存前都必须核对版本。缓存无法证明与要求的 cut 相同，就不能拿来回答。

旧基线 `B` 默认用独立副本。只有证明该目标的精确视图与热副本相同时，才借用热副本。两个输入 Frontier 字面不同，也可能得到相同的目标 DAG R heads。

### 5. 增量报告需要新的 kernel 入口

当前公开接口为：

- `K/text/egwalker.rs:534–556` 的 `apply_checked` 和 `apply_admitted`；
- `K/text/egwalker.rs:759–820` 的 `apply_reporting` 和 `apply_reporting_checked`；
- `K/text/mod.rs:21–78` 的 `VisibleChar`、`VisibleChange` 和 `visible()`。

**目前不存在同时满足可信回放和增量报告的入口。**

对已提交事件反复调用 `apply_reporting_checked` 会重新执行旧操作的判断。调用普通 `apply_reporting` 还可能进行历史遍历。这与 S1:442–455 及 P2d:186–190 的 A3 要求冲突。

建议单独增加：

```rust
EgWalkerText::apply_admitted_reporting(
    &mut self,
    event: &TextEvent,
    past: &mut impl ReplayPast,
    changes: &mut Vec<VisibleChange>,
) -> Result<(), LogCorrupt>
```

它复用 `Entry::Admitted` 的 materialization 和现有 reporting 日志转换，保留 reporting 的结构检查和无部分输出承诺。

验收应包括逐事件与普通 `apply_reporting` 比较、控制操作后继续追加、冷加载后继续报告、错误 membership、损坏日志，以及 debug 和 release 两种配置下的历史验证计数。

真实的大事件还需要分段输出能力，或一个只遍历可见 spans 的接口。该项可以与 Q6 的字符顺序查询一并设计。

### 6. 失败 trial 与缓存

最简单可靠的规则是 Core 的已提交视图不接触 Store 的 trial 输出。

- 签名前检查中的 T₁ 和控制效果预览使用临时副本。
- trial 的判断副本由 P2d 现有机制负责。
- 回滚时丢弃所有临时预览，保留原来有效的 committed view。
- 每个 commit 的 admission 信息只能在 commit 成功返回后发布。
- 视图更新若发现真实结构损坏，按 C30 停止后续服务，通过重开恢复。

P2d:177–184 的 Invariant H 只约束 Store 自己的 judging cache。建议给产品视图写一个可测试的对应条件：

> 一个可供读取的缓存项，必须与在其声明的 branch 和 Frontier 上重新执行可信冷回放所得到的可观察状态相等。缺项和驱逐不改变任何命令、读或事件的结果。

这是建议新增的缓存正确性条件，应由 owner 确认其是否作为正式 invariant 记录。

### 7. 768 MB 预算

P2d 的结果提供了重要限制。

| P2d 已报告项目 | 结果 |
|---|---:|
| 官方 spike 2 的 `replica_budget` | 184 MiB，仅该次运行配置 |
| 当前代码默认 `replica_budget` | 0 |
| redb cache | 64 MiB |
| 官方 `VmHWM` | 462,663,680 B |
| 最后冷回放检查前的峰值 | 401,883,136 B |
| cgroup `memory.peak` | 达到 768,000,000 B 限制，无 OOM |
| judging cold load p95 | 1.03 s |
| 大型 BaseConflict 写入 | 117 MB detail，约 706 MB `VmHWM` |
| 大型 TreePositions 写入 | 176 MB detail，约 630 MB `VmHWM` |

依据为 P2d:535–548,559–566，`S/mod.rs:266–285`。

P2d 当前 charge 为：

\[
108E+5C+40P+4644,
\]

分别计入 events、所有插入的标量数量和 parent links，见 `S/engine.rs:646–664`。

**P2d 留下的第 3、4 项尚未关闭。**

- 校准的 22 个比例来自 14 个终态，热文档只在 setup 后测量。打字增长后的容量没有覆盖，最窄余量仅约 0.63%。
- 校准结果缺少 source identity。虽然当时 kernel 和 `engine::Text` 没有进一步变化，今后无法仅凭产物核实适用版本。

P2d-3f 解决的是第 1、2 项，见 P2d:569–577。不能将它视为生产缓存预算已经确定。

**建议 P5 使用联合预算。** 预算至少覆盖：

\[
M_{\text{redb}}+
M_{\text{judge}}+
M_{\text{views}}+
M_{\text{trees}}+
M_{\text{active}}+
M_{\text{diff/detail}}+
M_{\text{host}}.
\]

- 保留 Store 自己的 LRU，同 Core 的 view LRU 共用一个总配置预算，各自保留可测量的子限额。
- 首轮试验总缓存预算可以从 P2d 的 184 MiB 起步，比较不同划分，禁止直接给两个缓存各 184 MiB。
- 临时副本、T₁、旧基线、输出和 diff 工作区必须独立计账。遇到高峰先驱逐可重新加载的缓存。
- 除 MAIN 树外，其他分支的树需要按需加载。无限常驻每个 proposal 的完整树没有可接受的内存上界。
- 热文本以 `ropey` 存储正文，另保留压缩的身份和作者 runs。避免每次键入复制完整 `Vec<VisibleChar>`。

`K/text/egwalker/doc.rs:7–9` 明确给出每个 `VisibleChar` 为 72 字节。1,000 万个字符仅一次完整 `visible()` 就约 720 MB。B6.7:365–373 已经说明整份可见文本复制会破坏键入延迟。

### 8. 大详情的内存问题必须在 P5 解决

`S/codec.rs:221–245` 先生成完整 detail 的 `Vec<u8>`，再复制为带版本字节的分页，随后计算 fingerprint。生成冲突数据的集合和排序工作区还会与这些分配重叠。

建议实现保持字节完全一致的两遍编码：

1. 根据冻结的 B、C 和命令计划计算规范顺序、计数和字节长度。
2. 直接向固定大小的 page sink 输出规范字节，边输出边更新 receipt hash，按页写入同一事务。

拒绝时，生成 detail 所依赖的决定信息必须在恢复前固定，在成功恢复后写入。不得依赖已经回滚的 trial 状态。

S1:241–260 证明长度适合 `u64`，这一证明不能推出进程可持有全部 detail。即使完成流式写入，单棵无限增长的树、超大单文档、副本工作空间仍有可能超出目标。现有文档尚缺明确的运行时资源不足合同。

### 放弃的替代方案与风险

- 共用 judging replica 会泄漏其他分支的操作。
- 每次操作重新执行全量 `visible()` 已经有 B6 的反面证据。
- 对每个订阅持有永久副本会让客户端数量决定服务器下限。
- 无条件克隆树会重新引入 P2d 专门避免的 trial 内存峰值。

**Needs the owner: yes —** 建议增加 CRDT 的公开可信 reporting 接口、字符遍历能力、产品缓存正确性条件与预算政策。`ropey` 已在工作区中使用，但接入 Core 仍应记录依赖和实测成本。无需修改 B5 格式。

---

## Q5. 产品读接口和事件

### 1. P5 需要交付哪些读

建议按 S2 的 typed catalog 完成交付，协议封装留给 P6。

| 产品读 | P5 提供的语义 |
|---|---|
| `repo.status` | 仓库身份、状态、可读版本。实例路径由主机提供 |
| `tree.list` | 固定 branch 和 cut，按 `(name 原始 UTF-8, NodeId)` 分页 |
| `tree.resolve` | 从 ROOT 或 TRASH 按原始组件解析，返回 ID、kind、同一 cut 的 base |
| `view.get` | 文档、树、显式文档集合和仓库 scope 的固定版本快照 |
| `view.checkout` | 文档原始 UTF-8，树按 node ID 排列的导出记录 |
| `history.list` | 固定 Frontier 的文档历史，支持 author 和 intent 过滤 |
| `anchor.list` | 按 branch、版本和可选名称查找锚点并返回 ID、名称、消息、Frontier |
| `identity.grants` | 授权与撤销读、治理 heads，支持 tip 和历史 cut |
| `branch.alias.list/resolve` | 本机映射及其内容一致性 |
| `request.status/detail` | 终态或 claim 的查询，以及受 fingerprint 保护的页 |
| `request.missing` 的数据来源 | 一次 waiting 判断的已排序 missing 集合 |
| `view.inclusion` | 每个 op 的包含状态和独立的分支可见性 |

依据为 S2:1104–1177、1204–1242，Plan Q12、Q13。

### 2. 固定 Frontier 的读取

推荐提取一个独立的、支持短读取的 `EngineReader`。

第一步将 `At` 解析为精确版本。

- `tip` 在第一次读取时固定。
- `frontier(F)` 验证每个显式 head 后使用。
- `frontier_ref(R)` 由 P6 解析为原始集合，再走相同路径。
- `anchor(id)` 校验 admitted Anchor，使用其 payload 声明的版本和 branch 规则。
- `identity.grants` 没有 branch，显式 heads 只要求 admitted。

每一页都基于同一不可变版本，在一次短事务中读取所需的索引和 frame。跨页只保存版本、查询和下一位置。慢客户端等待期间不持有 redb 事务。

需要扫描大型冷副本时，可以按固定版本分批读取 `dag_log`，记住物理上界和下一 `seq`，每批重新获取只读事务。新 admission 只能进入新版本，通过固定 F 的 membership 排除。

S1:431–436 给出该方法成立的理由。rules v1 不删除已保留的 frame。

现有 `S/reads.rs:24–44,107–114` 中，共享 `ReadView` 的外部入口只有 `testkit`。普通 `Store::heads` 等方法分别打开事务，不能直接用于需要同一 cut 的复合查询。

### 3. 历史和路径

历史的顺序固定为 `(height_L, OpId)`，过滤顺序固定为：

```text
closure_L(F)
→ branch view
→ Doc(doc)
→ kind ∈ {Insert, Delete, Undo, Revert}
→ author / intent filter
→ (height, OpId)
```

实现可以先扫描 `history_order` 的 DAG 前缀，再逐行执行上述成员谓词，结果必须和定义等价。

每行至少提供 S2:1172–1177 的完整字段，包含 `parents`、`auth_deps`、payload、原始 signer 和可缺失的 `received_ms_local`。控制操作当前没有可见效果也会进入历史。不得合并被其他 intent 穿插的操作。

路径解析必须在一个 cut 内完成。遇到多候选在当前级立即返回 `AmbiguousPath`，包含全部按 ID 排序的候选。move 的 source 和 destination 共用同一 cut。

S2:1221–1242 已明确将 `%HH`、命令行转义、安全显示交给边缘。Core 应接受经过验证的原始 name components。ID 查找失败不回退到路径。

### 4. 将 P2d 的三个测量接口产品化

#### 提交观察

P2d:196 和 `S/metrics.rs:42–94,190–220` 的 observation 只适合测量 MAIN 上的特定工作负载，它还会扫描整个 `pending_frames`。

建议产品接口仅在 Store 成功提交后提供一次有类型的提交信息，至少包括：

- generation、commit number、prefix fingerprint；
- 该 commit 首次 admitted 的 OpId 顺序；
- 重建 view change 所需的触达 DAG 和 branch 信息；
- 超出可保存边界时的明确不可续读结果。

Core 根据目标分支的副本生成产品变化。避免维护一份“从全部分支 judging replica 导出的产品变化”。

`S/commits.rs:41–116` 已经收集首次 admission 列表和提交前的 heads，优先复用。

#### 并发只读 handle

将 `S/metrics.rs:336–486` 的生命周期设计提取为正式 `store` 能力。

- reader 保存 `Weak<Database>`。
- 每个短读取在同一 gate 内检查 closed 和停止状态，升级引用并计入 in-flight。
- 读取结束释放事务和引用。
- `Store::close` 先禁止新读取，再等待已有读取完成。
- reader 与 writer 共用停止状态，reader 不接触 judging hot cache。

该结构已经解决了独立 reader 意外延长数据库锁生命周期的问题。生产版本应去掉 metrics 专用功能并保留关闭竞争测试。

#### 单次 delivery slice

把 `S/metrics.rs:244–334` 中的一次切片交付提升为正式入口。复用 `S/engine.rs:95–112` 的前缀选择。

- 每次至少处理第一帧。
- 默认遵循 S1:329–332 的 256 帧、4 MiB 和 4 ms 尺度。
- 允许调度器配置更窄的切片，例如 spike 2 的 64 KiB。
- 返回已消费数、结果和提交信息，调用者获得重新调度机会。
- 命令和 signed-entry 请求永远不切片为多个事务。

现有 `Store::deliver_queued` 会在一次调用内部继续处理，不能独自满足主机公平调度需求。

### 5. 产品事件的语义

每个有首次 admission 的事务产生一个 commit boundary。

- 顺序严格使用该事务的 admission 顺序，包括 fixpoint 唤醒和 limit raise。
- `receipt.ops` 的顺序只属于请求中的 occurrence，不能用它重建事件。
- 文本事件保留 sequential position、原始 ID、字符和作者。undo 恢复原始身份。
- 树事件至少能精确恢复 placement、parent、name、kind 的最终变化。
- 无可见变化的 admission 仍然推进相应 Frontier。
- 纯重复、重发旧回执、拒绝、waiting、alias、already achieved 不产生新的 admission 事件。
- 任何试验失败都不能留下事件。
- generation 或缓存边界使事件不能重建时，给出显式 reset 条件。

依据为 S1:89–92，S2:1012–1042,1085–1092。

### 6. 如何从 retained delivery 重建历史 live cut

这是我建议 P5 明确写入 spec 的算法。

设客户端最后应用了 commit \(n\)，当前读取事务看到的 high-water mark 为 \(N\)。对于每一个需要的原始 `(dag, branch)` heads 组：

1. 在 \(n+1,\ldots,N\) 中寻找第一次触达该组的 commit。
2. 找到时，使用该 delivery row 保存的 **before heads**。
3. 没找到时，使用当前读取事务同一 cut 上的 `heads` 表。
4. 对 proposal 合并其自身组和 MAIN 组，并使用 R index 去掉被覆盖的 MAIN heads。
5. 根据 scope 重新计算最终 `heads_L`。

理由是某组在第一次被后续 commit 修改之前，仍然保持 \(n\) 时的状态。S1:689–690 已经要求首次触达记录完整的原始组，空组也要写。

检查条件包括：

- generation 相符；
- \(n\leq N\)；
- \(n\geq evicted\_through\)；
- prefix fingerprint 相符；
- 所有必需的后续行完整可用。

若 \(n=evicted\_through\)，可以使用 `fp_evicted` 验证边界。位于 abbreviated row 之前的 cursor 必须 reset。

这种设计不需要增加永久 commit log，也不尝试从不同 DAG 的 `seq` 推断全局提交顺序。

### 7. P5 和 P6 的分页与版本分工

| 事项 | P5 | P6 |
|---|---|---|
| 固定版本 | 精确 heads、成员检查、版本解析 | 连接权限、版本引用管理 |
| `stream.open` | 提供同一读事务中的 `(heads,n,generation,fp)` 原语 | 完整 session 操作及 snapshot handover |
| 历史分页 | 排序、过滤、下一元素及字段内偏移 | 不透明 token、完整性、scope 绑定和实际 JSON 字节限制 |
| 快照 | 可分段读取的正文、ID runs、作者、树和 heads | begin/part/end、ID、总预算、credit 和 ack |
| live resume | retained delivery 查询、重建 cut、变化和失效原因 | token 验证、cursor 存续、断线恢复 |
| receipt | 已有≤1024 个 inline ops、≤64 KiB inline detail 和固定页 | JSON 形式、256 KiB inline 验证、`request.detail` |
| waiting | 本次判断的去重排序 missing 数据 | `judgment` token、内存缓存、到期和 `request.missing` |
| `frontier_ref` | 消费已解析的精确集合 | 按连接权限注册、内存预算、过期和重启失效 |

P5 的逻辑分页位置必须支持单个字段内的偏移，不能只保存最后一个 OpId。P6 才知道 JSON 转义后是否超过 2 MiB，因此由 P6 决定最终切割位置。

`frontier_ref` 永远不能替代 command digest 内的显式 base。注册 524,287 heads 的界限属于 P6，见 S2:1110–1133。

现有 receipt 查询可以直接复用 `S/requests.rs:75–135,207–260`，不应为查询重新计算整个 fingerprint。

### 8. 尚需补充的产品读定义

- `identity.grants` 的 `grantee?` 缺省应支持列出全部 grants。当前 `S/identity.rs:20–29` 的 `Grants::None` 只计算治理 heads。
- `anchor.list` 的 tip 和固定版本需要独立定义治理操作的枚举范围。B5:321 规定治理 op 没有 branch view，普通 `heads` 表也没有 repository 行。建议按固定 repository cut 内的 admitted Anchor 枚举，再按 anchor 自己的 branch 及 name 过滤。
- `view.inclusion` 在任意非提交前缀 Frontier 上的 `committed_after` 语义没有完全固定。建议按 admitted 且在 cut 外来定义，并独立返回 branch visibility；若坚持严格时间先后，只应允许该分类用于有 live cut 证明的版本。参见 `docs/adr/0024-remote-client-mode.md:74–78`。
- alias fingerprint 需要确定字节边界。建议按名字原始字节排序，哈希一串 `str(name) ‖ 01 ‖ BranchId`，其中 `01` 为现有 value 版本。明确 `main` 为合成行还是存储行。裸可变长 key 与 value 直接拼接缺少可证明的唯一分隔。

### 放弃的替代方案与风险

不建议维护长期 redb snapshot、不建议用 receipt 当 live cursor，也不建议每个 subscriber 自己持有完整副本。前两者分别违反短事务要求和 admission 顺序，后者会使慢客户端占用不可驱逐资源。

**Needs the owner: yes —** 产品读和事件类型属于公开合同，alias fingerprint、anchor cut、任意 Frontier 上的 inclusion 语义以及 cursor 的 hash 输入仍需确认。已接受的 receipt 和 delivery fingerprint 定义保持原样。

---

## Q6. S2 留给实现的命令语义

### 6.1 Whole-content diff

**建议固定 `similar = "=2.7.0"`，采用 Myers，对 Unicode scalar 序列进行确定性 diff。**

本仓库当前 `Cargo.toml` 已使用 `ropey`，没有 `similar`。仓库内可验证的已有使用证据为：

- `legacy/v0:crates/core/Cargo.toml:23–24`
- `legacy/v0:Cargo.lock:5388–5390`
- `legacy/v0:crates/core/src/source_control/diff_projection/algorithm.rs:87–102`

旧实现使用 `capture_diff_slices_deadline(Algorithm::Myers, …, Some(deadline))`。P5 可以参考其调用方式，不能照搬超时策略。

推荐冻结：

1. 输入为 B 的可见 Unicode scalar 序列和用户提供的原始 whole 内容。
2. 不进行换行、BOM、Unicode 或大小写归一化。
3. 固定 Myers 实现、crate 版本和 feature 组合。
4. 不设置基于运行时间的 diff deadline。
5. 将相邻非 Equal 的变化归并为一个替换 hunk。
6. 再独立执行 S2 的滑动规范化。
7. 对规范化结果重新应用，必须精确得到 draft。
8. 将 hunk 列表顺序固定为 B 坐标从左至右的顺序。

`similar` 输出的特定最短编辑脚本只是规范化的输入。不能把某个版本库的 tie-break 当成 S2 所要求的最左滑动已经得到保证。

#### 滑动算法

设一个原始 hunk 将旧序列 \(X[p,p+d)\) 替换为新序列 \(Y[q,q+i)\)。

保持删除长度 \(d\) 和插入长度 \(i\) 不变，在相邻原始 hunk 之间的 Equal 区域内搜索。

- 向左滑动一格需要存在左侧未修改字符，并满足
  \[
  X[p+d-1]=Y[q+i-1].
  \]
  然后令 \(p,q\) 各减一。
- 向右滑动一格需要存在右侧未修改字符，并满足
  \[
  X[p]=Y[q].
  \]
  然后令 \(p,q\) 各加一。

每次使用新坐标的 draft 子序列作为插入内容。重复序列下，插入字符串可能需要随滑动旋转，不能只移动位置。

限制在邻接 hunk 之间，禁止跨过其他改动。取兼容的最左放置，最后验证所有 hunk 仍有序且重放精确。

我在内存中穷举了长度 0–6 的二元字符串，将这种单 hunk 滑动结果与直接枚举所有合法放置比较：

| 项目 | 数量 |
|---|---:|
| 合法初始放置 | 56,064 |
| 有多个合法位置 | 22,460 |
| 最左放置需要改变插入子串 | 9,750 |
| 滑动结果与直接枚举不同 | 0 |

这验证了单 hunk 的局部算法。多 hunk 规范化及 `similar` 实际选出的边界仍需独立测试。

对候选开始位置集合 \(S\)，S1:680 规定：

\[
\text{slide range}
=[\min S,\max S+d).
\]

S1:684 还规定冲突时 surviving 和 missing 都覆盖整个 slide range。净 ID 改变触及范围、边界 gap 或相邻 anchors 时，即使带 `--merge` 仍然拒绝。

必须包含 S2:689–692 的两条向量：

- `x\ny\nz\n → x\nz\n` 删除 `[1,3)`，保留原索引 3 的 LF。
- `a₁a₂ → a`，C 为 `a₁Xa₂`，报告候选 `{0,1}`。

#### 复杂度和风险

Myers 对长度 \(N,M\)、编辑距离 \(D\) 的典型工作量为 \(O((N+M)D)\)，最坏情形可达到二次规模。将 16 MiB 的 ASCII 输入转换为 `Vec<char>`，单份字符数组就约为 64 MiB。旧基线文档的大小还可以大于请求。

建议先做完整输入上共同前后缀的裁剪，滑动阶段仍允许回到原始边界。记录长重复串、完全不同内容、超长公共前缀和跨行 Unicode 的耗时与实际分配。

若需要加入工作量上限，必须由 owner 决定确定性的分解规则或资源失败合同。不能根据机器的运行速度改用不同 diff 或静默退化为全篇删除重插。

### 6.2 当前 kernel 无法直接表达的规则

**这是本次研究最重要的语义发现。**

S1:219–225 要求每个在旧目标 run 内的新字符 gap 单独产生一个 overlap。

使用其原例：

```text
B = a b c d e

请求删除 [1,4)，即 b c d
```

考虑两个独立的并发历史。

```text
历史 A
  在 b 和 c 之间插入 X
  删除 c
  C = a b X d e

历史 B
  在 c 和 d 之间插入 X
  删除 c
  C = a b X d e
```

历史 A 的内部 gap 是 `[2,2)`，历史 B 的内部 gap 是 `[3,3)`，两者同时具有缺失 run `[2,3)`。

如果先物化删除 `c`，再应用相应的并发 Insert，两个历史在可见层上都表现为：

```text
Delete(pos=2, len=1)
Insert(pos=2, chars=[X])
```

`X` 的 OpId 可以不同，但 opaque hash 本身不提供它与已经隐藏的 `c` 的相对位置。

`K/text/mod.rs:21–78` 的 `visible()` 只返回当前可见字符。`VisibleChange::Delete` 也只包含位置和长度。它们足以检验 surviving run、相邻 gap 和普通替换条件，却无法单独恢复这里需要的隐藏字符顺序。

Kernel 内部确实有相应信息：

- `K/text/reference.rs:13–42,65–71,105–108` 说明包括 tombstone 的稳定 FugueMax 顺序。
- `K/text/reference.rs:234–235,716–738` 保存完整顺序，新增操作保持既有字符相对次序。
- `K/text/egwalker.rs:127–139` 说明恢复被隐藏字符时需要内部 record sequence 才知道的位置。

#### 推荐解决办法

定义一个 **B 到 C 的字符顺序投影**，使用已有 FugueMax 顺序。

由于命令 containment 成立时，B 中的插入事件都存在于 C 的历史中，对于 C 可见、B 不可见的每个字符 \(x\)，令

\[
g_B(x)=
\#\{y\in\operatorname{visible}(B):y\prec_C x\},
\]

其中 \(\prec_C\) 是 C 的完整字符顺序，包含当前隐藏的插入字符。

这样可以确定某个新字符对应哪个旧 gap，也适用于 undo 重新显示早先隐藏的字符。

建议由 `deve-crdt` 提供按需的只读顺序遍历或局部顺序查询，由 Core 完成 S1 冲突分类。API 不需要暴露 Eg-walker 的内部 record 或索引布局。实现必须证明在不同 causal delivery 顺序、critical prefix、控制 op 和隐藏字符下都与 ReferenceText 的完整顺序一致。

这项需求可能需要在 Eg-walker 内部重建部分历史状态。其成本尚未验证，不能假定存在一个常数时间 accessor。

**替代方案**是 owner 明确规定所有不可区分的旧 gap 折叠到最近 surviving anchors 的最左 gap。该规则实现简单，却会改变某些 S1 overlap 和 BaseConflict 的永久记录，且不再满足上述两个历史的原始区分。

不建议在 Core 重写第二套 FugueMax 算法作为生产实现。

### 6.3 冲突 detail 的生成

建议把判定规则、区间分解和编码分成三个明确步骤。

1. 在 B 坐标上确定所有 failed splices 及其 canonical placement。
2. 在 B、C 的身份序列和必要的隐藏顺序信息上计算 ranges、anchors、surviving、intruding、missing。
3. 用 S1 的现有 codec 编码。

必须遵循 S1:219–239,677–684 的修订规则：

- 每个最大缺失目标 run 一个 `RunBroken`。
- 每个内部插入 gap 一个 `RunBroken`。
- 纯插入或单字符替换所用外侧 gap 的破坏为 `GapBroken`。
- 单字符替换两侧均脏时，只报告左侧 gap。
- 按 `(splice_index,lo,hi,reason)` 排序并去重。
- `BaseConflict` 的 sub-code 取排序后首个 hunk 的 reason。
- surviving 每个失败 splice 一次。
- intruding 字符在整个 detail 中只归给第一个包含它的 hunk。
- missing 可在不同 hunk 中重复出现。
- run 合并要求相同 op、连续 offset、相邻列出，missing 还必须满足相同 anchors。

`S/codec/detail.rs:219–295,355–366,410–533` 已经处理大量规范编码规则。P5 的职责是正确计算输入。

特别应保留 `docs/research/2026-12-05-s1-record-vectors/README.md:141` 的 X9，详情精确长度为 **699 字节**。

### 6.4 Builder 需要的 Store 查询

建议由 `CommandCut` 提供下列能力。它们可以基于内部共享的泛型 rows 查询实现，禁止 Core 构造假的 `Op` 来欺骗现有 stage probes。

| 能力 | 用途 | 可复用实现 |
|---|---|---|
| admitted header | 判断 base、kind、creator、branch | `S/disk.rs` 的 `OpRecord` |
| `covers_L(head,id)`，含等号 | closure membership、见证支配 | `S/reach/disk.rs:510–513` |
| `covers_R(head,id)`，含等号 | 精确 parents、Undo、Revert | 同上及 `S/replay.rs:62–90` |
| `maximal_L(set)` | base 压缩和授权候选选择 | 现有 L reachability 结构 |
| branch heads | 当前文档和树 | `S/reads.rs:192–228` |
| admitted causal replay | B、C、T₁ | `S/engine.rs:688–794` |
| `primary_intent_members` | 限制在 B 的 undo 覆盖 | Q3 新 `intents` |
| control header 和 level | redo 的 V3 | `S/reads.rs:74–77`、`L/authz.rs:26–50` |
| grants by grantee | 主机授权选择 | `grants_by_grantee` |
| admitted revocations | 签名拒绝与 diagnostics | `revocations_by_grant` |
| alias lookup | CAS 与权限检查 | S1 `aliases` |
| 当前 cut 的 receipt 状态 | 已由事务驱动器处理 | `S/requests.rs:197–243` |

`S/reads.rs:334–342` 的 `is_visible` 只回答 branch visibility，调用者仍须检查 admitted。

`S/identity.rs:144–198,267–296` 的 `identity_cut` 可以服务身份管理读，但不适合作为每次命令的授权检查。它可能扫描所有治理操作并沿历史 walk，还会执行 `decode_kept`。

签名候选查询应按 grantee 前缀读取相关 admitted Grant，通过可信解析读取字段，并用 revocation 前缀检查当前状态。授权检查所需的候选帧读取要单独计量。

这里存在一个 A3 口径问题。P2d 的“每个 judged op 至多读取一个 grant dependency frame”适用于 B5 判断。P5 的候选选择可能读取多个 grant。建议保留原判断器计数，增加 builder candidate reads、membership、预览和 materialization 计数，完整公开两者，禁止把授权扫描隐藏在 A3 指标之外。

### 6.5 授权和时钟

依据 S2:65–71,98–106,810–843，建议算法如下。

1. 连接建立时，根据当前未撤销 grants 的作者并集绑定 author，只有唯一作者才能绑定。
2. 命令到来后，先命中或排除步骤 4 的记录。
3. 校验会话为 host key，author 与绑定一致。
4. 求需要的 capability，按 grantee、author、branch、capability 产生 near-candidates。
5. 读取一次时钟，判断撤销和 lease。
6. 在合格候选中去掉处于另一个合格候选 L past 的 grant。
7. 对剩余候选取原始 `OpId` 最小者。

不要先取最大或最小 OpId 再检查时钟，否则可能错过另一份仍有效的授权。

`lease_term == 0` 始终不需要时钟。其他情况下：

\[
\operatorname{valid}(g)
\iff
\left\lfloor\frac{now_{\mathrm{ms}}}{1000}\right\rfloor
< g.\operatorname{lease\_term}.
\]

若有合格的零期限 grant，无时钟仍可签。不存在合格 grant，但有一个只因缺时钟被排除的候选，则返回 `ClockUnavailable`。

否则按 `Revoked → LeaseExpired → NoGrant` 决定拒绝原因。tag `0x0013` 包含全部 near-candidates、期限和 admitted revocations，按 S1 规定排序。

当前 `S/mod.rs:289–290` 的 `Clock` 以可重复调用的函数提供毫秒，`S/engine.rs:179`、`S/settlement.rs:246`、`S/commits.rs:108` 分别调用它。建议对命令采样一次，随后注入返回同一个 `Option<u64>` 的固定时钟。这样 lease 判断、该命令的新 op receive time 和请求记录不会跨越时钟边界。保留早已 pending 的 op 原有 receive time。

B5 的 peer 判断仍只依据 causal revocation。不能引入复制端的实时时钟比较。

### 6.6 `parents`、`auth_deps` 和 G9

对每个正在构造的 op，先固定其确切 `parents` 集合 \(H\)，再计算授权与结构所需的候选见证集合 \(W\)。

建议用：

\[
A=\operatorname{max}_L
\left(
W\setminus\bigcup_{h\in H}\operatorname{closure}_L(h)
\right).
\]

此处 closure 包含 head 自身。见证间也要移除被另一见证支配的元素。

- 文本操作的见证包括选中的 grant 和创建文档的 Move。
- 树的已有 child 和 destination 必须通过 R parents 进入 replay past。
- Revert targets 必须通过 R parents 进入 replay past。
- 不携带无关治理 heads。
- 对尚未写入 Store 的同请求前置 op，使用临时构造计划维护其依赖覆盖关系。

`e1b` 是有价值的反例。B5:467–468 表明 `e1b` 的冗余 `c0` 仍合法，因此 **B5 oracle 无法发现命令 builder 忘记最小化**。P5 应生成 `e1` 的精确 body。

G9 必须对实际规范编码长度执行。拒绝 detail 写入 target DAG、精确 parent count、所需长度和限制值。对无法放下首个标量的 Insert，`required_bytes` 建议定义为 envelope 加该标量的真实 UTF-8 长度。

不能用一个预估“32,000 heads”代替边界计算。

### 6.7 固定的操作构造顺序

| 命令 | 推荐构造 |
|---|---|
| `doc.create`、`dir.create` | 单个 `Move(New)`，parents 取 C 当前树 heads |
| `tree.rename/move/delete/restore` | 单个 `Move(Existing)`，parents 取 C 当前树 heads |
| `doc.edit` | splice 列表逆序，单个 replace 先 Delete 后 Insert |
| `undo.intent` | Tree 在前，其余按原始 DocId 升序 |
| `redo.ops` | Tree 在前，其余按原始 DocId 升序，每个 DAG 一个 Revert |
| `anchor.create` | 单个 Repository Anchor |
| alias | 零 ops，直接在请求事务中修改本机表 |

#### 文本

严格执行 S2:624–723 和 S1:671–680。

- 坐标在 B 中解释，先统一检查 `pos + len` 的溢出和范围。
- 删除目标必须在 C 中连续、有序、身份一致。
- 插入要求两侧旧邻居仍相邻，包括首尾哨兵。
- 长度至少为 2 的 replace 使用 `p+1` 的内部 gap。
- 单字符 replace 左侧优先，其次右侧。
- `--merge` 在两侧均脏时使用原左 gap。
- `--merge` 下已经被其他操作删除的旧字符仍要发出真实 Delete。
- 同点 insertion 保留输入顺序，不能重新排序。

对多个 chunk：

\[
\text{body bytes}
=213+32(|parents|+|auth\_deps|)+|\mathrm{UTF8}(Z)|.
\]

每次选最大可容纳的非空标量前缀。

```text
Delete(p,d)   parents H
Insert₀(k)    parents H
Insert₁       parents {Insert₀}
Insert₂       parents {Insert₁}

下一 splice 的 heads = {Delete, Insert₂}
```

后续 chunk 的位置为原 gap 加此前已插入的标量数。后续 chunk 不带该 replace 的 Delete。`LbcR → LXYR` 是必测向量。

#### 树

遵循 S2:775–808 的字段级检查顺序。

- 在 B 中解析所有节点身份。
- 在 C 中检查 live、kind 和将被更改的字段。
- rename 保留 C 的 parent，move 保留 C 的 name。
- delete 和 `move(n,TRASH)` 优先判断是否已经处于垃圾箱。
- 目录 delete 检查 gained descendants，比较 B、C 中的后代身份集合。
- restore 必须先满足 B 中已在 TRASH。
- 每行规定的检查完成后，再执行 cycle 和 exact duplicate name 检查。

`K/tree/mod.rs:22–40` 中 `nodes()` 给出当前有效 placement，节点曾经存在但因 undo 被取消放置，需要通过 creating Move 的 admitted header 和 B membership 区分。

树命令的 `already achieved` 建议仍检查授权，即使命令最终不需要签名。否则无权限会话能够取得与正常命令相同的成功记录。该项目前没有单独规定。

#### Undo 和 redo

`undo.intent` 对 `(target_author,target_intent)` 扫描索引，只选 B 中可见的 primary 操作，按照目标 DAG 分组。不能把 C 中后来加入的同 intent 操作包含进来。

`redo.ops` 只接受 B 中存在的 `Undo`。尽管 B5 允许 Revert of Revert，S2:756 将这种形式留给 signed entry。

对每个目标 DAG：

1. 从 B 恢复实际 R heads。
2. 计算目标集和 V3 level。
3. 构造控制 op 的精确 body 和 ID。
4. 在私有预览上执行该请求自身的控制效果。
5. 根据 C 的树 \(T_0\) 和仅加入该请求树控制 op 的 \(T_1\)，检查每个文档的：
   \[
   live(T_0,d)\lor live(T_1,d).
   \]
6. 计算 `visible_changed`，文本比较完整的身份、字符、作者序列，树比较实际 placement、parent、name。
7. 若预览的 ID 已在 C admitted，按实际重复效果处理。
8. 完成全部检查后才签名。

失败时按照原始 DocId 的首个 dead document 返回理由。不得把请求唤醒的 pending 操作加入 `visible_changed` 比较。

V3 的已有规则见 `L/authz.rs:26–66`。对于一个 Revert，目标控制操作的作者不同则需要 UndoAny，相同则至少保留目标的授权级别。

S2:765 写明跨目标拆分不能降低能力。建议在整项 redo 上先求最高要求，并选择能够覆盖该要求的 grant，避免不同 DAG 拆分后意外降低命令权限。该规则是否要求所有 DAG 共用同一份 grant，需在 spec 中明确，因为它影响签名字节。

#### Anchor

B5:346–352 和 `L/views.rs:129–151` 已经冻结 D36 错误优先级：

```text
NotInPast → NotAntichain → NotVisible
```

S2 只声明 Anchor 作用于 Repository DAG，没有明确 builder 的 parents 和见证选择。

我建议：

```text
payload.frontier = 请求原始 base
parents = ∅
auth_deps = maximal_L({selected_grant} ∪ base)
```

理由是 Anchor 的版本事实要求来自其 ledger past，B5 没有要求通过 repository parents 带入所有治理 heads。空 `parents` 避免无关的治理并发扩大 body。需要保留 payload 原集合，不能替用户将非 antichain 输入自动压缩成另一版本。

这里有一项重要容量后果。若各个 base head 互不覆盖，且 grant 也不能覆盖它们，Frontier 在 payload 和 dependencies 中各出现一次。有效上限将接近 **16,380 heads**，尽管单独的 Frontier 字段可放约 32,000 个。具体上限还由 name、message 和见证覆盖决定。

命令显式 base 的 admission 和 visibility 检查应先于 Anchor 构造。原始 signed-entry Anchor 则必须维持 D36 的完整优先级。两条路径需要不同的负例。

#### Alias

按照 S2:1204–1217，建议流程为：

1. `main` 在参数阶段返回 `AliasReserved`。
2. 在 `CommandCut` 读取当前映射。
3. CAS 不符则 `AliasChanged`。
4. 创建检查 `to`，改指向依次检查当前 branch 和 `to`，删除只检查当前 branch。
5. 使用与签名相同的候选、撤销和 lease 规则，免除 capability 要求。
6. 变更和零 op 成功记录在同一个事务中提交。

别名无 op、无 event、无新 commit number。其签名前授权失败使用 `AliasNotAuthorized`，不能误用 `SigningRefused`。

### 6.8 建议补齐的拒绝优先级

S2 对单项检查很精确，跨类别同时失败时仍有空白。建议在不改变步骤 1–5 的前提下，命令内部采用以下优先级：

1. 明确的 base containment。
2. B 中要求存在的节点和目标。
3. 需要在 B 中检查的范围或控制目标合法性。
4. C 中目标状态、树字段或文本冲突。
5. 所需授权、候选和 lease。
6. 实际 op 全量 G9 和必要的控制预览。
7. 签名、B5 trial。

控制预览需要已选定的 grant 才能得到精确 body，未授权时应在执行依赖该 ID 的预览前返回。对于多种错误同时发生的组合，需要冻结测试，例如冲突加撤销、未知 base 加过期 grant、alias CAS 不符加无权限。

### 放弃的替代方案与风险

- 字符串内容相同不能证明 CharId 相同。
- 用 C 的文本位置重新解释 B 的 splice 会导致旧基线数据丢失。
- 使用全局当前树做 undo coverage 会错误包含其他请求的操作。
- 使用 wall-clock 判断 B5 授权会造成不同 peer 的合法性分歧。
- 时间驱动的 diff fallback 会使相同输入产生不同签名 body。

**Needs the owner: yes —** `similar` 精确版本和 feature、whole diff 的确定性规则、隐藏字符的 gap 归属、kernel 查询接口、Anchor 构造、命令授权及错误优先级都会影响新增的依赖、签名字节或持久记录。推荐方案保持 Op v1 语法和 B5 判断规则不变。

---

## Q7. 独立 oracle 和负控

### 推荐设计

**至少需要三个相互独立的验证层。**

| Oracle | 验证对象 | 独立性要求 |
|---|---|---|
| 已有 `Ledger` | B5 admission、拒绝、hold、wake、最终状态 | 继续使用独立的 walks、调度和副本生命周期 |
| 新的命令语义参考模型 | S2 签名前的决定、目标、body、构造顺序和授权 | 不调用 Core builder、Store reachability 或 Core view cache |
| 独立字节向量 | 请求、详情、回执、fingerprint | 不调用生产 codec 生成 expected bytes |

Plan:53–81 和 D55 已经划定 Ledger 可共享的纯判断范围。`L/ledger.rs:350–385,419–439,573–657` 和 `T/settlement/model.rs:52–179,286–316` 是现有实现基础。

现有 settlement oracle 可以验证试验及持久化结果，但其部分记录比较复用生产 codec。必须另外保留字节向量。

### 1. 签名前 oracle 如何实现

建议由**与引擎实现者不同的人或不同模型家族**，根据接受后的 P5 spec 编写小规模、以直接定义为主的参考实现。在实现者写复杂的 builder 之前，先冻结关键手工向量和 expected semantic results。

如果继续采用 Plan:145 的分工，由 Codex 实现引擎，则命令 oracle 应由另一模型家族独立实现，再进行交叉评审。oracle 作者不能只阅读 Core 实现后补一套测试。

具体方法：

- 小型 DAG 使用显式集合和 DFS/BFS 求 L、R 闭包。
- 逐操作扫描 grant 和 revocation，穷举候选间的支配关系。
- 文本使用 `ReferenceText` 或小规模直接实现的稳定字符顺序和身份集合。
- 树使用独立的因果排序、Move 重放和 undo 效果参考实现。
- 对小型字符串穷举符合 draft 的编辑位置和 sliding 区间。
- 对各个命令比较完整决定，包括是否允许签名、所需 grant、parents、auth_deps、目标 IDs、预期 body 和 detail。
- 将 oracle 产生的操作与 Core 产生的操作分别交给 `Ledger`，比较 admission 和最终状态。

不能只比较最后一个 `visible()`。例如 `e1` 和 `e1b`、两种删除相同字符内容的操作，均可能得到同样文本但具有不同历史。

### 2. 必须有的负控

| 故意引入的错误 | 应捕获它的测试 |
|---|---|
| 授权检查先于记录查询 | 先提交、再撤销、再重发，仍须得到原回执 |
| 使用签名者作为 creating key | 两个命名空间使用相同 request ID |
| 非法请求先签了第一帧 | 后一个 splice 超界、G9 或多 DAG live 检查失败，签名计数必须为零 |
| 只检查当前 base heads，忽略完整 L closure | `e1`、跨 grant 的 creating Move |
| 忽略 branch filter | `{m}` 产生错误的 `zabM` |
| 使用 L heads 作为文本 parents | `e1` 下一次操作缺少 `tX` |
| 保留冗余 `auth_deps` | builder 错误生成 `e1b` |
| 只比较字符值 | 删掉原 `b` 后重新键入新的 `b` |
| 所有 replace 总用左 gap | 单字符左脏右净案例 |
| 后续 chunk 同时带 Delete parent | `LbcR` 得到错误的 `LXRY` |
| splice 正序处理或按起点重排 | `aXd`、`aXYb` 两组向量 |
| 只校验最后输出字符串 | LF 删除向量要求保留正确的 LF ID |
| 将隐藏字符两侧的 gap 合并 | `abcde` 中 `X` 分别在 `c` 两侧的历史 |
| 将 missing 在所有 hunk 间全局去重 | X9 无法得到 699 字节 |
| 选择最小 grant 后才排除被支配者 | 两份存在因果关系的有效 grant |
| 计算 lease 时使用 `≤` | `T−1` 与 `T` |
| 把 parked revocation 当作有效撤销 | 未 admitted revocation 的命令 |
| 使用 C 计算 undo coverage | B 中 `p`，C 增加同 intent 的 `q` |
| 只检查 T₀ 或只检查 T₁ | 创建并编辑及编辑后删除的双向 undo/redo |
| 把唤醒 op 纳入 `visible_changed` | 控制 op 本身无可见效果但唤醒产生变化 |
| 未恢复失败试验的 revocation | 下一条合法命令必须仍然能签 |
| `history_order` 只使用 parents 高度 | 跨 DAG `auth_deps` 依赖的历史 |
| 热视图漏掉 wake 或提前发布事件 | 同一存活引擎的下一读、写、订阅 |
| 将可信回放切换到普通 `apply` | A3 的 walk、stage 和历史 validity 计数 |

每项负控要记录具体失败测试、引入的变化、恢复后的通过结果。单纯说明“有测试覆盖”不足以证明测试具有区分能力。

### 3. 规模和验收

S2:659,674,879–894 给出的原始测试义务应完整继承。

- replace 模型的 5,992 个案例、943 个接受案例及两种同 gap 排序。
- chunked insert 的 1,434 组比较。
- 降低的 G9 测试限制，以及至少一个真实超过 1 MiB 的 Insert。
- 全部树错误码及 E12。
- 多 DAG 的控制操作及相反方向 round trip。
- 旧基线、重发、lease、授权见证最小化、next base。
- history、热冷切换、开关缓存和重建。

如果原模型生成器不足以精确复现这些计数，必须记录新生成器的样本定义和差异，不能仅靠照抄数字宣称覆盖。

现有可移植的测试组织方式为 `T/hot/main.rs:34–70`、`T/hot/lifecycle.rs:63–212`、`T/hot/a3.rs:12–56,107–147,202–258` 和 `T/cold_replay/history.rs:134–235`。

**Needs the owner: no —** 独立 oracle、固定种子、差分、负控和跨模型评审均符合已接受的 Principles。如果测试需要扩展正式 CRDT API 或新增依赖，应分别走 Q4、Q6 的批准。

---

## Q8. P5 的拆分、并行和验收

### 推荐拆分

建议采用以下八个工作项，每个独立 spec、独立评审和独立合并。涉及永久合同的部分必须在首次实际写入前完成签字。

| 工作项 | 内容和主要文件 | 前置 | 独立验收 |
|---|---|---|---|
| **P5-0** | 命令语义补遗、错误优先级、独立向量与 oracle；`docs/work/`、`docs/research/` | owner 授权 batch 3 | 12 个 durable H 方法、合法和非法向量、独立重算、争议点签字 |
| **P5-1** | typed catalog、command encoder、稳定错误名；`deve-model` | 0 | 完整字节向量、C1–C6、E1–E4 不变、wasm、长度与非规范输入 |
| **P5-2** | 三张派生表、重建、存量 v1 兼容和查询基础；Ledger Store | 0 | online/rebuild 对照、旧库、缺表、错误表、kill、行数和索引成本 |
| **P5-3** | 可信增量报告、必要的字符顺序查询；`deve-crdt` | 0 | 与普通 replay/reporting 和 ReferenceText 的差分，损坏输入、继续追加、零 re-validation |
| **P5-4** | Store 事务驱动器、CommandCut、回执流式写入、正式 reader、提交观察和 slice | 1、2、3 | 现有 P2e/P2d 全量回归、合成 command trial、rollback、设备失败、旧页字节和 reader 生命周期 |
| **P5-5** | `deve-core` 骨架、分支物化、rope、固定版本读、history、事件恢复 | 4 | `k1`、`e1`、视图定理、D36、重建前后读相等、交错读写与事件恢复 |
| **P5-6** | 命令 builder、签名和应用层接入 | 5 | S2 §1.11、§2.9 的全部引擎义务，独立 oracle、负控、真实设备签名 |
| **P5-7** | 综合验收、NV1、缓存校准、资源和 A1–A3 证据；bench、测试、文档 | 6 | 精确候选提交、实际工作负载、崩溃及内存报告、跨模型最终复核 |

### 并行关系

```text
                   P5-0
                 /   |   \
             P5-1  P5-2  P5-3
                 \   |   /
                   P5-4
                     |
                   P5-5
                     |
                   P5-6
                     |
                   P5-7
```

P5-1、2、3 可以并行，前提是文件所有权完全分离。

P5-4 内部建议再分两次合并，先事务与读取接口，再回执编码和大详情内存改造。两者都会接触 `store/` 核心文件，避免并行改动同一个 `mod.rs`、`engine.rs` 或 `settlement.rs`。

P5-6 还适合按下面的顺序分开评审。

| 子项 | 独占模块 | 内容 |
|---|---|---|
| 6a | `core/src/command/authorization/`、签名适配 | Session、grant、clock、witness、G9、公共计划 |
| 6b | `core/src/command/text/` | positional、whole、slide、chunk 和冲突详情 |
| 6c | `core/src/command/tree/`、`anchor/`、`alias/` | 树操作、锚点和别名 |
| 6d | `core/src/command/control/` | Undo、redo、T₁ 和 visible_changed |
| 6e | `apps/deve/`、Core 总分派和综合测试 | 真实 KeyStore、P4b seam、genesis、全面集成 |

6a 先合并。6b、6c、6d 可以在冻结的内部接口上并行，6e 串行负责共同分派文件。

`Cargo.toml`、`Cargo.lock`、workspace members、共同模块声明和共享测试注册文件只由当次集成者修改。否则所谓并行仍会在合并时发生实质耦合。

### 每项共用门槛

仓库现有门槛均保留：

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

按触及范围补充：

```bash
cargo build --locked -p deve-model --target wasm32-unknown-unknown
cargo test --locked -p deve-ledger --features store,testkit
cargo test --locked -p deve-ledger --features store-metrics,testkit \
  --release --test hot --test integrity -- --include-ignored
cargo test --locked -p deve-crdt --release -- --include-ignored
```

新 crate 落地后增加 `deve-core` 自身的 debug、release、完整大规模测试，`deve` 在默认和 `--no-default-features` 下的依赖树与构建验证。

具体执行应继承 P2d 已有的 crash、cold、hot、integrity 和 feature-gate 命令，保留 `--list` 结果，防止 feature 或过滤器导致零测试误判。

### P5-7 必须单独交付的性能证据

建议按同一个已合并 source SHA、配置和固定负载产出以下报告。

- 10³、10⁴、10⁵ histories 的 warm、cold、stale append。
- A3 原有 counters，新增 builder 和 view 各自计数。
- 按键延迟的终点同时包含 `Immediate` 返回和 hot viewer 更新完成。
- NV1 在 spike 2 并发负载下的 stale p50、p95、p99、最大值，分开记录 `B` 回放、diff、授权、签名、trial 和 commit。
- hot 文档持续增长、控制操作密集、分支数量增长后的缓存 charge 校准。
- 大型 `BaseConflict`、`TreePositions`、authorization candidates 从计算到最终落盘的峰值。
- 失败 Move、多 op 失败并唤醒其他 op 时的树重建时间。
- 新增派生表的磁盘体积、写入页、重建时间和 allocator/RSS 成本。
- 768,000,000 B 容器下是否 OOM、swap、cgroup peak 和 page cache。

16 ms 和 600 MB 继续按 Plan:73–75 作为报告基准。不得在 P5 擅自升格为新的 phase gate。

### 放弃的替代方案与风险

不建议一个大 PR 完成整个 P5。它会把签名前语义、事务恢复、CRDT 公共 API、永久字节和性能退化混在同一次评审中。

也不建议先实现完整写接口，再补读和独立 oracle。旧基线的正确性、undo coverage 和授权 witnesses 都依赖精确的读模型，事后补测试容易重复实现者的假设。

**Needs the owner: yes —** `docs/research/2026-11-18-decision-log.md:61` 的 D53 只授权 batch 2，明确要求 batch 3 等待 owner。P5 的拆分、`deve-core` 新 crate、依赖成本和 CRDT 接口均应一起确认。

---

## Q9. 逐项接管检查与现有文档中的缺口

### 1. Plan 的 P5 清单

| 来源 | P5 实际责任 | 推荐归属 |
|---|---|---|
| Plan:482–486 | intent、parents、auth_deps、G9、command settlement | P5-4、6 |
| 488–489 | 热副本、rope、按需冷加载 | P5-3、5 |
| 490–492 | 两条视图定理、D36 | P5-5 |
| 493 | tree、anchors、undo、redo、events | P5-5、6 |
| 495–499 | 重发、冲突、rename、旧基线的 A1 | P5-6、7 |
| 500 | revocation 后禁止签名，原回执仍可读取 | P5-6 |
| 501–505 | 同一存活引擎中的失败隔离、wake 和 revocation | P5-4、6、7 |
| 506 | 含 Move 的失败后树重建成本 | P5-7 |
| 507–508 | `k1` 和固定 Frontier 的重建相等性 | P5-5 |
| 509 | A2 身份安全 | P5-6 |
| 510 | 引擎路径 A3 | P5-7 |
| 511 | history、undo 的跨模型评审 | 每个相关部分 |
| 626、630、652 | 当前授权、view theorem、trial isolation | 上述对应部分 |
| 700、711–713 | 计数、提交失败后的事件完整性、slide | P5-5、6、7，并由 P6 完成真实连接验证 |
| 721–726 | 唤醒、savepoint、session、stop | 沿用最后修订版本 |

真正的 CLI 草稿文件由 P7 负责。P5 必须提供足以恢复草稿的请求语义与稳定回执，不应在 Core 中创建 journal、写用户文件或依赖 CLI 的交互流程。

### 2. S2 §1.11 的 P5 清单

S2:502–517 的清单需要按后续工作项重新分配。

| 义务 | 已有基础 | P5 仍需完成 |
|---|---|---|
| §1.5 每行及重试 | P2e 的 signed-entry 行 | 真实 command 行、统一产品入口。协议错误由 P6 |
| 授权撤销后重发 | P2e 覆盖 E，P4b 覆盖身份 | H 的原回执优先和零签名 |
| terminal 和 waiting 后 `RequestConflict` | P2e:193–196 | 跨 form、不同目标、意图和作者 |
| `DependsOnRejectedRequest` 静态拒绝及消失 | P2e:200–203 | 集成回归 |
| hold 与 rejected_seen 优先级 | P2e:204 | E 路径回归，H 禁用该逻辑 |
| parked delivery 后 rejected entry | P2e:205 | 集成回归 |
| `g1` 加无效签名 | P2e:206 | 根据 genesis 新规则调整产品 fixture |
| 签名前拒绝和原回执 | 无完整 H 路径 | P5 新增 |
| `ClockUnavailable` 不记录 | E 仅验证缺时钟 | H 新增及重试 |
| 因果相关的两个 grant | P4b 仅有身份读 | P5 选择及最小化 |
| 每 occurrence 的 flags | P2e:207 | 命令 duplicate 和符合 genesis 的产品样例 |
| D51 的 P、Q、X | P2e:208 | 集成回归 |
| 零期限、非零期限和缺时钟 | P2e:209–212 | H 部分新增 |
| inline、45,000 copies、64 KiB 详情、恢复 fingerprint | P2e、P2d 已有基础 | 真实 command detail、产品入口。JSON 为 P6 |
| 1,024 以上 missing 分页及过期 | P2e 返回集合 | P6 的 judgment cache、token 和到期 |

特别是 `every row`，应解释为每个层次覆盖自己有能力执行的行。P5 没有 JSON-RPC、会话 proof 或 multipart 运行时，无法替 P6 验证协议错误。

### 3. S2 §2.9 的 P5 清单

| 义务 | 推荐归属 |
|---|---|
| §2.2–§2.5 全部向量及 replace 模型 | P5-6b、6c、6d |
| 每种树错误码 | P5-6c |
| create-and-write 的 undo/redo | P5-6d |
| edit-and-trash 的 undo/redo | P5-6d |
| unrelated ancestor 仍然不 live | P5-6d |
| E12，B unplaced、C trashed | P5-6d |
| lowered chunk bound 和真实超过 1 MiB | P5-6b |
| NV1 stale latency | P5-7，时间安排需要改正 |
| `{m}` 的 MAIN 视图及删除 `a` | P5-5、6b |
| 原始 receipt 不变、next base `e1` | P5-5、6 |
| lease 边界、重开、晚送达 peer | P5-6a、P5-7 |
| auth_deps 见证省略、树引用 | P5-6a、6c |
| 实际 parents 比 base heads 更多的 G9 | P5-6a、6b |

依据为 S2:879–894。

### 4. 各工作项的 “Not in …” 交接

| 来源 | 已完成或另有负责人 | 尚归 P5 |
|---|---|---|
| P2a:212–218 | P2e 结算、P2b 重建与索引、P2d crash 和测量、P6 cursor service | 分支视图、`k1`、读相等性 |
| P2e:304–313 | P4b 的 E 编码，P2b 的重建查询，P2d 的 kill、clone、测量，P6 的协议与 waiting cache | 命令结算、别名和 command 编码 |
| P2b:353–362 | P2c trusted replay，P2d hot、kill、D44、anchor I/O，P6 stream.open 和恢复 CLI | 三张表、视图、读相等性 |
| P2c:296–305 | P2d 处理 checked judgment、hot、I3、walk、integrity，P6 完成 host stop | 分支与 stale replica 使用可信入口 |
| P2d:328–334 | P6 host-ready、Linux、锁、恢复 CLI、raise resume、2 秒报告、真实 host tail | view、stale、完整 detail 峰值、history、reader、observation、slice |
| P4b:420–429 | P6 session、设备绑定、digest、单主机所有权，P7 journal、CLI、card、cut files，Phase 5 远程身份 | command 编码、签名、`AuthorNotBound`、撤销后拒签 |

P2c 的残余问题也要按 P2d 最后实现记录更新。

- 缺失或 non-admitted replay candidate 已通过 strict `replay_member` 改为 `StoreCorrupt`，见 `S/reach/disk.rs:420–437`。
- checked kernel 已处理发现的结构错误，P2d:494–507。
- 仍然无法检测一份内部自洽但语义错误的 membership index，P2d:333,494。
- P2d:455,463–464 仍有部分错误分支只得到不可达性论述，尚未被测试证明。
- M7 的完整逐表写入历史和 M8 部分计数解释仍未完全验证，P2d:551–552,566。

这些限制应保留在项目风险记录。P5 使用相同读取和 trusted replay 机制时不能声称消除了它们。

### 5. 未明确归属或应调整时间的事项

**第一，descriptor-relative store open。** P4b:427 明确指出此事项没有归属。建议在 P6 单主机所有权与 store 打开流程之前，单列一个小项落实 `store/lifecycle.rs` 与 `init` 的 checked directory descriptor 交接。它不应隐含塞入命令 builder。

**第二，NV1。** S2:889 要求在 spike 2 re-run 之前测量 stale latency，而 P2d:535 已于 2026-12-14 完成正式运行。建议由 owner 明确修改成 P5 产品引擎版本的 D40 对照测量，保留原始 P2d 结果作为基线，不能追认旧测量已覆盖 stale。

**第三，real CLI 的时间。** Plan:146–147 将 P6 排在 P7 前，Plan:530,534 却要求使用真正的 CLI 和 journal 完成恢复。推荐 P6 先验证协议客户端与真实主机的 crash barrier，P7 补真实 journal 客户端，两个证据齐全后才关闭相应 gate。另一选择是把 journal 最小可执行客户端提前到 P6。

**第四，恢复 CLI。** P2b:137,362 和 P2d:331 均指向 P6。P5 的三表升级会提前产生实际需求，因此 P5 至少应交付从旧 v1 fixture 到完整读取的库级演练和文档，P6 不得遗漏可执行恢复命令。

**第五，正式资源预算。** P2d 的校准没有直接指定后续工作项去解决第 3、4 项。建议 P5-7 负责增长校准与 source identity，P6 再加入连接及并发读取资源，确定最终产品默认值。

### 放弃的替代方案与风险

不建议将所有 P2 剩余事项统一标记为 P5。令 P5 同时承担主机、CLI、IPC、恢复工具和长期运行资源策略，会使独立引擎验收失去明确边界。

也不能因为 P2 已经完成底层测试，就删除所列产品入口的集成验证。P4b 的 genesis 规则正说明底层语义正确仍然可能与新的产品入口规则存在差异。

**Needs the owner: yes —** 需要重新确认跨批次测试责任、NV1 时间、旧库升级入口、未分配的 descriptor-relative open 工作项，以及以下合同缺口的最终处理。

---

# 接受文档中的矛盾与缺口汇总

以下按我建议的解决优先级排列。

| 编号 | 优先级 | 矛盾或缺口 | 建议决议 |
|---|---|---|---|
| G01 | P0 | S1:219–225 要求区分已隐藏字符两侧的旧 gap，当前 `visible()` 和 `VisibleChange` 没有足够的顺序信息 | 定义包含隐藏字符的 FugueMax 相对顺序投影，批准最小 kernel 接口 |
| G02 | P0 | B6.7 要求增量 viewer，P2c 的 trusted replay 没有 reporting，现有 reporting 会重新判断历史操作 | 增加独立评审的 `apply_admitted_reporting` |
| G03 | P0 | S1 的三个派生表尚未存在，schema v1 已允许非测试使用，普通 open 目前要求全部表存在 | 保持 v1，明确恢复升级和旧二进制回写后的检查 |
| G04 | P0 | P2d M1 在没有完整冲突计算的情况下已接近 768 MB | 在真实大型命令接入前完成流式记录，并测总峰值 |
| G05 | P0 | S2:509,513 的 `g1` 已存在时再次提交，和 S2:1482 的 genesis 空库规则冲突。B5:458–459 证明 `g1`、`g2` 都是零依赖 Grant | 底层 fixture 保留，产品入口使用有依赖的 Grant 或普通 op 验证 duplicate 和 copy refusal |
| G06 | P0 | 一个含 genesis 的合法多帧 entry 在空库第一次判断为 waiting 后，自己的 claim 使其不再满足空库条件。拒绝记录也可能阻塞后续首次授权 | owner 明确 genesis 所允许的请求形状和恢复规则。建议限定正式 bootstrap 请求，并单独规定混合 entry 的处理 |
| G07 | P1 | Plan 的按帧完整 fixpoint 与早期选择性 wake 描述并存 | 保留 Plan:726 和 P2e 的最终规则，删除陈旧描述 |
| G08 | P1 | S2 未规定多个 command trial 失败类别同时出现时的错误优先级，也没有 parked-only 的命令结果 | 固定 rejection、hold 的选择顺序，异常 parked 按内部故障处理 |
| G09 | P1 | `SignError` 有既有本地错误名，但 S2 没有定义命令签名中途失败的结算结果 | 作为无记录、可重试的设备服务错误 |
| G10 | P1 | `similar` 缺少精确版本、算法、hunk 边界、滑动旋转和资源退化规则 | 固定 2.7.0 Myers scalar diff，增加独立向量和确定性资源政策 |
| G11 | P1 | S2 没有明确 Anchor 的 parents、见证最小化和实际 G9 容量 | 固定 Repository Anchor 的构造规则，按实际 body 测量 |
| G12 | P1 | S2:893 说 `e1b` 已省略创建见证，B5:467–468 的 `e1b` 实际明确携带 `c0` | 改为 `e1` 省略，`e1b` 为合法冗余反例 |
| G13 | P1 | `--merge` 被限定为本地 person 使用，但 B5:385 将 grant 的 actor kind 定义为展示信息，现有 session 没有独立的请求者类别 | 明确 Phase 2 的执行限制由哪个入口实施，避免暗中将展示字段升级为授权依据 |
| G14 | P1 | 跨 DAG redo 的最高 V3 能力与是否统一选 grant、already achieved 是否检查授权、多个签名前错误的优先级没有完全确定 | 在 P5 spec 固定行为并提供重叠错误向量 |
| G15 | P1 | 空 splice 列表、`(p,0,"")`、whole 与 B 完全相同、空 redo、保留节点和不合类型的目标缺少完整的命令层错误归属 | 明确参数拒绝、记录拒绝和零 op 成功的边界 |
| G16 | P1 | `anchor.list` 的治理 cut、`anchor(id)` 对含治理 heads 的历史 anchor、branch 不匹配及不存在的 anchor 错误码没有完整定义 | 单独定义 Anchor 读语义，保留 B5 对合法治理 frontier 的兼容 |
| G17 | P1 | `view.inclusion` 的 `committed_after` 对任意非主机提交前缀的 Frontier 含义不明确 | 明确表示 cut 外已 admitted，或限定必须有 live cut |
| G18 | P1 | alias fingerprint 只有“按键顺序哈希行”的文字描述，缺少可变长 key 的边界、合成 `main` 和名称限制 | 固定无歧义 hash 输入并增加向量 |
| G19 | P1 | S2 的 next base 可能超过客户端注册上限，原回执又不保存结果 Frontier | 明确主机如何从原始 base 和 receipt 精确重建并签发可用的版本引用 |
| G20 | P1 | S1:425 将 per-branch replica 归给 P2，P2d:330 已明确移交 P5。S1 的常驻树要求也没有解释多分支内存 | 更新归属，明确 MAIN 常驻、proposal 的按需策略和联合预算 |
| G21 | P1 | P2d 的 builder 外新增 grant candidate 读取与 A3 原来每个 judged op 一帧 grant 的计数口径未对齐 | 保留判断器原门槛，独立记录 builder 额外成本 |
| G22 | P1 | S2:889 的 NV1 测量原定先于已经完成的 P2d 正式运行 | 重新指定 P5-7 的产品引擎 D40 对照运行 |
| G23 | P1 | P2d 第 3、4 项校准问题，以及大详情、无限增长树的生产资源政策没有正式负责人 | P5 校准，P6 联合主机验收，owner 决定资源不足合同 |
| G24 | P1 | P4b:427 的 descriptor-relative Store 打开没有负责人 | 在 P6 单主机接入前单列工作项 |
| G25 | P1 | P6 要求真实 CLI journal 的恢复证据，但 P7 才实现 CLI | 分开协议与 journal 验证，最后合并关闭 gate |
| G26 | P2 | S2 §1.11 仍将大量已由 P2e 完成或 P6 才能完成的功能列为 P5，D52 对错误码冻结时点的描述也未跟进 | 更新交接矩阵，按实际首次持久化的时点管理代码兼容 |
| G27 | P2 | Plan 的 P5 “missed events” 与 stop 测试移交 P6 的描述容易重复或遗漏 | P5 验证持久边界与事件可恢复性，P6 验证真正进程和订阅恢复 |
| G28 | P2 | P2c 的历史限制中已有部分被 P2d 关闭，另有 I2、M7、M8 和自洽错误 membership 仍未完全验证 | 更新风险记录，保留明确的未验证范围，不将其计入 P5 已通过证据 |
