# P4b spec: reviews of r1 (2026-12-06 to 2026-12-07)

> Historical record. For current scope and status see [work/2-p4b.md](../work/2-p4b.md).

- **Under review:** `docs/work/2-p4b.md` r1 at `c9ee17d4d`.
- **Independent review:** `codex-reviewer`, `gpt-6.2-astra`, reasoning effort max, read-only, without `--search` (its output carries citation markers, so search may have been on; not verified); exit 0, 6,719 s, over a 32-file bundle. **Verdict: BLOCK,** 4 blockers, 11 should-fix, 1 needs-verification.
- **Same-model check:** a fresh Opus subagent, adversarial, on the parts Codex designed in the study (`init`'s files and steps, the identity reads, the entries). It is not an independent review (same family as the author). **Verdict: BLOCK,** 1 blocker, 11 should-fix or owner points, 4 nice-to-have.
- **Claude's check:** every finding was checked against the code and the governing docs before r2. Each holds; the evidence class is given (verified in code or contract, or inferred). Codex 16 is an owner decision, not a defect.
- **What r2 changed:** each finding is answered in r2's "Changes in r2" table. The re-review of r2 is at the end; r3 answers it in "Changes in r3".

## Claude's check of each finding

**Codex (independent):**

| # | Class | Holds? | Evidence |
|---|---|---|---|
| 1 | Blocker | Yes, verified | r1 step 6 freezes a new record whenever none exists, with no condition on the ledger; `.init.lock` is per configuration directory. Same as Opus B1, scenario 4. |
| 2 | Blocker | Yes, verified | `store/lifecycle.rs` `create` is create-or-open under its own lock (`try_exists`, then `initialize`); only `open` maps a missing directory to `StoreMissing`. r1 step 7 calls `create` on every branch. |
| 3 | Blocker | Yes, verified | Plan P4's table: a copied card needs "a new repository with a new root". r1's drill said only that the `RepoId` differs, which a new nonce on the old seed satisfies. B5 §B.4 refuses the old root's grant in the new repository as `RootOnly`. |
| 4 | Blocker | Yes, verified | S2 §1.4: `digest = SHA-256(TAG_REQUEST_DIGEST ‖ request)`; r1 never said the tag is hashed first. `vectors.json` S1: `message_len` 99, without the tag; r1 said "99 bytes with the tag", which is wrong. |
| 5 | Should-fix | Yes, verified | §A.2 fsyncs the parent when it adopts an existing target; r1's promotion unlinked `init.prepared` on seeing two names, before such an fsync. Removed with the promotion in r2. |
| 6 | Should-fix | Yes, verified | S1 §1: redb `ExclusiveWriter`, a second process gets `StoreLocked`. r1 left the handle's owner open (also Opus N2). |
| 7 | Should-fix | Yes, verified | S2 §1.2: a bind is optional, "at most once per connection, before any write call"; "a session bound to another key has no author". r1's test table said "one bind before any write", and its author read was stated for any key. |
| 8 | Should-fix | Yes, verified | S2 §6.2: a re-run "revokes the grants of `F` that still have no admitted revocation". r1 did not say how later batches are re-planned (also Opus S7a). |
| 9 | Should-fix | Yes, inferred | r1's read checks did not compare the request's own `repo` (also Opus N4) and did not require the whole first-grant shape. |
| 10 | Should-fix | Yes, verified | `check.rs` `check_caps` refuses zero and `UNDO_ANY` without `UNDO_OWN` only; unknown bits are a decode error, so a signer that checks only `check_static` can sign a body the decoder refuses. |
| 11 | Should-fix | Yes, inferred | r1 fixed `auth_deps = ∅` for grants only; its over-limit tests asserted "nothing settled", not "nothing sent"; its draft named only the device. |
| 12 | Should-fix | Yes, verified | Plan, the command list: "`init`: L for the root key and the paper card, then E for the first grant"; S2 §6's catalog: `init` "makes or checks the card". r1's `init` never presented a card. |
| 13 | Should-fix | Yes, verified | Plan P4's table, "The machine": "restore the ledger from an independent backup". r1's drill restored keys only. |
| 14 | Should-fix | Yes, verified | B5 §A.4: RFC 8032 signing is deterministic, so a re-signed grant has the same bytes (also Opus S8). |
| 15 | Should-fix | Yes, verified | A `set -o pipefail` line does not stop a command list at a failure; r1 listed no command or pass condition per measurement. |
| 16 | Needs verification | An owner decision | S2 §6.2 uses "governance heads" without a definition. Codex's two-op example separates the readings. r2 puts the choice to the owner, with that example as a vector. |

**Opus (same-model):**

| # | Class | Holds? | Evidence |
|---|---|---|---|
| B1 | Blocker | Yes, verified | As Codex 1, with three more scenarios: a deleted record, a revoked first grant then a lost record, a restored machine. |
| S1 | Should-fix | Yes, inferred | r1 checked the record at step 6, after step 5 published the pin and descriptor. |
| S2 | Should-fix | Yes, verified | `lifecycle::create` canonicalizes first; nothing creates the store directory; `Store` has no directory accessor. |
| S3 | Nice, one gap | Yes, inferred | The promotion is sound for kills, not needed; r2 takes its option (a), one name after the store. |
| S4 | Should-fix | Yes, inferred | `InitDeviceChanged` before the first commit had no way forward, and step 3 created a key before refusing. |
| S5 | Should-fix, owner | Yes, verified | B5 §B.1: an `Anchor` is Repository-target, signed by a device with `ANCHOR`; `ALL_V1` includes it. r2 offers root-signed-only heads to the owner. |
| S6 | Should-fix | Yes, verified | `probes.rs` walks decode each frame; r1 gave no algorithm. P2b's probes are keyed on a judged op. |
| S7 | Should-fix | Yes, verified | S2 §1.7 rule 2's four-value match; §6.2's batch record before each send. |
| S8 | Should-fix | Yes, verified | As Codex 14; "send before durable" was unobservable after a kill. |
| S9 | Should-fix | Yes, verified | `probes.rs` `in_ledger_past` walks the whole past per judged op. |
| S10 | Should-fix, owner | Yes, verified | S2 §6's catalog has no path that writes the pin for an existing repository; "the key and card restores are L". |
| S11 | Nice | Yes, verified | S1 §1 and S2 §8: `StoreMissing` sends the user to `init`. |
| N1–N4 | Nice | Yes | Folded into r2. |

## Codex review (verbatim, in Chinese)

BLOCK

r1 不能作为 P4b 的验收基线。最严重的反例不需要并发：同一根密钥、设备和账本，换一个配置目录重跑 `init`，按规范就能签出第二份“首授权”，甚至让已撤销的设备重新获得权限。以下是规范允许的失败路径，不是声称现有程序已经发生了这些故障。

1. **BLOCKER** | **第二个配置目录能重新授权。** 位置：`docs/work/2-p4b.md:97`（配置目录锁）、`:104`（无记录则生成首授权）、`:117`（不得重授权）。契约：`docs/work/2.md`「P4 — Identity」、`docs/work/2-p4.md` §A.5、`docs/work/2-s2.md` §1.5、§1.8。配置 A 完成 `init`，随后撤销其首授权 G1；配置 B 使用原根、原设备、原 pin 和同一账本，但没有 A 的初始化记录。B 的锁不与 A 冲突，它会生成新请求 ID 和 G2。P2e 按 `(creating_key, request_id)` 去重，挡不住 G2。**最小修复：**把首授权的唯一性绑定到账本实例，而非可更换的配置目录；已有账本但没有可验证的原始冻结请求时，在签名、发送前停止，走显式恢复。增加“双配置同时首次启动”和“撤销后丢失配置记录”两个反例。

2. **BLOCKER** | **最终阶段仍可把丢失的账本建成空账本。** 位置：`docs/work/2-p4b.md:106` 至步骤 `:108`。契约：`docs/work/2-s1.md` §1 及 `StoreMissing` 勘误、`docs/work/2-s2.md` §1.1。实际的 `crates/deve-ledger/src/store/lifecycle.rs:33` 是加锁后自行判断是否存在的 create-or-open，而 `crates/deve-ledger/src/store/lifecycle.rs:49` 才是只打开。最终记录已存在，预检后、实际调用前移走账本，前者即可建立空库，随后 `unknown` 又允许重放首授权。另一个不需要竞态的反例：拿 A 的 prepared 记录指向空目录 B，可能先在 B 建库，再报实例不匹配。**最小修复：**最终记录分支只能 `Store::open`；prepared 分支须在任何建库副作用前核对预期目录，只在正确实例的锁内决定是否创建。测试除错误码外还应断言没有新账本、没有发送。

3. **BLOCKER** | **“纸卡被复制”的演练可在攻击者仍掌握新仓库根权限时通过。** 位置：`docs/work/2-p4b.md:193`、`:194`（恢复程序及通过条件）。契约：`docs/work/2.md:471` 明定新建独立根、迁移可信内容、重新授权并分发新 pin；`docs/work/2-p4.md` §A.5 的 restore 保留原身份；`docs/work/1b-b5.md` §B.2 的 `RepoId` 同时承诺根公钥和 nonce。用泄露的 seed 加新 nonce 就能满足“`RepoId` 已变、旧历史留在旧仓库”，但持有旧卡的人仍能签出**针对新仓库**的有效授权。本次 roadmap diff 只加了工单链接，没有废止独立新根要求。**最小修复：**从“都走 restore”中排除此情形，要求全新根密钥和新 pin；用旧根为新 `RepoId` 签授权，验证新仓库拒绝，再验证可信内容迁移、设备重授权和新 pin 分发。

4. **BLOCKER** | **请求摘要和会话签名的标签边界不能唯一指导实现。** 位置：`docs/work/2-p4b.md:49`、`:53`、`:57`（字节与 signer），`:210`（测试）。契约：`docs/work/2-s2.md` §1.2、§1.4、§1.10 及 S2 vectors。按“将同一未加标签的切片送入 SHA”而未先写域标签，独立复算 E1–E4 是 **0/4**；算 `SHA256(TAG_REQUEST_DIGEST ‖ RequestV1)` 是 **4/4**。会话向量也能区分解释：裸 99 字节不验签，28 字节标签加 99 字节正文验签通过，双标签不通过。错误实现会与冻结向量不互通。**最小修复：**分别写出线上正文、摘要输入、签名输入；99 字节只指正文，由一层且仅一层加标签。将裸输入、双标签都列为负控，不改任何冻结字节。

5. **SHOULD_FIX** | **两个初始化记录同时可见，不足以证明最终记录已持久化。** 位置：`docs/work/2-p4b.md:87`、`:109`、`:128`（发布与重试）。契约：`docs/work/2-p4.md` §A.2 对采用已存在目标的父目录同步要求；`docs/work/2-s2.md` §1.8。发布最终名字后、同步目录前被杀，重试会看见两份相同记录；按该分支直接删 prepared，并不能证明此刻已有可承受断电的最终目录项。Linux 的文件 `fsync` 本身不保证父目录项持久化。citeturn911195view0 **最小修复：**重读验证最终记录后先同步配置目录，成功才移除回退记录，再同步删除；首次同步失败必须零发送。增加该断点和同步失败的测试。

6. **SHOULD_FIX** | **本地建库与 P6 的唯一持锁者没有交接协议。** 位置：`docs/work/2-p4b.md:93`、`:107`、`:267`（store/IPC 分界）。契约：`docs/work/2-s1.md` §1（store 锁的生命周期）、`docs/work/2-s2.md` §6 catalog（host 只接触公开描述和 pin，接收 `entry.submit`）。若 host 已运行，`init` 在连 IPC 前先开库就会撞锁；若 `init` 持有句柄再启动 host，则反过来撞锁。仅把 `settle/status` 抽象出来不能解决所有权。**最小修复：**明确唯一 opener 和交接时点；已有 host 时让 host 完成公开状态的打开/创建，本地模式复用同一 `Store`。把“host 已运行”和“初始化中途重启 host”分别列入 P6 验收，不把根密钥交给 host。

7. **SHOULD_FIX** | **会话绑定和 creating key 的验收不足以排除错误实现。** 位置：`docs/work/2-p4b.md:32`、`:35`、`:162`。契约：`docs/work/2-s2.md` §1.2、§1.3、§1.5。把“写前最多一次可选 bind”写成“写前一次 bind”，会拒绝合法的默认会话；把 host 的 author 推断推广到第二设备 K2，则 K2 即使只有一项授权也可能被错误绑定作者。根签条目的 creating key 仍是**提交会话的 key**，不是根签名者或授权对象。**最小修复：**明确 host 与非 host 两条规则；测试无 bind 的默认路径，以及 K2 只有一个候选时仍为 `author=None`、请求记录归 K2。

8. **SHOULD_FIX** | **撤销批次重跑可能再次签撤销已经撤销的 grant。** 位置：`docs/work/2-p4b.md:170`、`:174`、`:227`（批次、恢复、测试）。契约：`docs/work/2-s2.md` §6.2，尤其 `:1196` 的 re-run 规则。A 已提交对 G1 的撤销，B 随后撤销同在冻结 cut 内的 G2；A 重跑若照原列表签完，就会多签 G2，尾链测试仍可能通过。**最小修复：**先查询并处理已发送请求，不改其冻结字节；仅对**尚未签名**的剩余批次，跳过 cut 内已撤销的 grant，不吸收 cut 后新 grant。用 G1/G2/G3 交错测试核对实际签名次数和 G3 的前驱。

9. **SHOULD_FIX** | **初始化记录可通过所列校验，却不是该实例的合法首请求。** 位置：`docs/work/2-p4b.md:85`、`:115`、`:141`（读回校验与首授权）。契约：`docs/work/2-s2.md` §1.1、§1.4、§1.8，`docs/work/1b-b5.md` §B.2。将原本为 R1 签好的 grant 装入声明 R2 的 `RequestV1`，重算公开摘要及校验和，不会破坏 grant 签名。只核对记录外层与 grant 的 repo 会漏掉它。本地 P2e 接口又是拆参调用，见 `crates/deve-ledger/src/store/settlement.rs:42`，因而本地适配器与未来 host 可能给出不同结果。同理，普通合法 grant 不等于只有一个 `person` 的首授权。**最小修复：**读回时将记录、请求、签名条目三处 repo 与独立 pin 比对，并校验完整首授权形状；用重算校验和的错 repo 和双作者记录做负控，断言零签名、零发送。

10. **SHOULD_FIX** | **“类型化根签名器”不等于“只签合法能力位”。** 位置：`docs/work/2-p4b.md:58`、`:168`。契约：`docs/work/1b-b5.md` §A.7、§B.4。`crates/deve-model/src/op.rs:157` 的 `Caps` 可表达原始 `u16`；`crates/deve-ledger/src/check.rs:123` 的相关检查拒绝零值、检查 UNDO 依赖，但不据此排除保留位。正常位与保留位混合的 `Caps(0x0021)` 因而是必要反例。缺完整 codec，不能据此断言现有程序一定签得出来。**最小修复：**指定在哪个签名前边界验证实际正文的位掩码；负控断言保留位输入连根 signer 都没有调用，而不只是最终入库失败。

11. **SHOULD_FIX** | **撤销正文与超限拒绝的可观察结果不完整。** 位置：`docs/work/2-p4b.md:169`、`:172`、`:173`。契约：`docs/work/2-s2.md` §6.2、`docs/work/1b-b5.md` §A.3、§A.7。grant 生成规则写明空 `auth_deps`，revoke 未同样限定；多一条依赖就改变 OpId、G9 计数和声明的长度。超限测试只查“零结算”，发送后被拒也能通过；草稿只记设备还无法表达按 grant 指定的目标。**最小修复：**只对 **P4b 生成的** revoke 固定空 `auth_deps`，不改变 B5 接收规则；草稿保留设备或 grant 两种目标。在 16 MiB 边界检查草稿内容和发送次数，超限必须零发送。

12. **SHOULD_FIX** | **独立纸卡演练可以通过，而真实 `init` 从未向新用户交付纸卡。** 位置：`docs/work/2-p4b.md:21`、`:115`、`:187`、`:268`。契约：`docs/work/2-s2.md` §6 catalog、`docs/work/2.md:374` 的 P4 初始化顺序。分别验收 `init` 与 card drill，没有验证“同一次新身份初始化中，制卡/核卡阶段先于首请求提交”；把排版与提示交给 P7 也没有指定谁负责这条连接。**最小修复：**把该阶段接入 P4b 流程并指定重试语义；用同一次端到端初始化核对顺序。只有独立重新录入成功才能报告 `Verified`，不能靠重新展示原数据通过。

13. **SHOULD_FIX** | **整机丢失演练没有证明笔记历史可恢复。** 位置：`docs/work/2-p4b.md:194`（恢复程序验收）。契约：`docs/work/2.md:468` 要求独立账本备份。空目录里恢复根和设备权限，能让密钥及授权断言全部通过，却找不回一条旧笔记。**最小修复：**丢失前记录一条已提交笔记及其 op/receipt；在全新目录从独立备份恢复，先验证原 receipt 和笔记内容，再做设备重授权、撤销。无账本备份时明确结论为“身份可恢复，历史未恢复”。

14. **SHOULD_FIX** | **同一回执、账本只有一条 grant，不能证明没有重签。** 位置：`docs/work/2-p4b.md:110`、`:214`、`:233`。契约：`docs/work/2-s2.md` §1.8 的冻结重放规则。错误实现可重新调用 signer，再提交完全相同的字节；标准 EdDSA 对相同密钥和消息是确定性的，结算去重又会掩盖重复发送。citeturn445899search1 **最小修复：**冻结后直接观测 signer 和 sender：`committed` 路径两者均为零；`unknown` 路径签名零次、发送一次，并逐字节等于原请求，而不只比较回执。

15. **SHOULD_FIX** | **给出的验收命令可能掩盖前序失败，也没有产出全部声称的测量证据。** 位置：`docs/work/2-p4b.md:199`、`:201`、`:235`、`:246`、`:251`。契约：`docs/work/2.md`「P4 — Identity」的构建与测量要求。实测 `bash -c 'set -o pipefail; false; true'` 退出码是 `0`：`pipefail` 不会让普通命令序列在首次失败处终止。`--include-ignored` 也不证明测试未因环境缺失在运行时跳过；命令块本身没有给出 wasm 依赖树、链接消费者前后对照及 RSS 实测回执。citeturn445899search0turn445899search2 **最小修复：**用独立必过的 CI 步骤或显式失败即停的脚本；每项测量列出执行命令、产物和通过条件，工具缺失或跳过单列为未验证。

16. **NEEDS_VERIFICATION** | **`governance heads` 是待裁决的语义选择，不应先把另一解释标成错误实现。** 位置：`docs/work/2-p4b.md:158`、`:160`、`:233`、`:277`。契约：`docs/work/2-s2.md` §6.2 使用该术语但没有定义；`docs/work/1b-b5.md` §A.3、§B.1 区分 `parents` 与含授权依赖的 `ledger_past`。反例：同仓库合法条目 a、b，`b.parents=∅`、`b.auth_deps={a}`，以 `{b}` 为 cut。按所有依赖边取极大元得 `{b}`；按仓库 `parents` 取 heads 得 `{a,b}`。选择会改变撤销签名和 G9 边界。**最小修复：**由契约所有者在 S2 补一句规范性定义，并把此两条目例子做成向量，再冻结 P4b 的对应负控；目前证据不足以判定 r1 选错。

**Not covered**

已核对 `MANIFEST.sha256` 所列 **32/32** 个文件，并独立复算请求摘要、会话验签和 Bash 退出码。包内没有完整 Cargo workspace、`Cargo.lock`、完整 codec、Git 对象库或 P4b 实现；未运行 Rust 构建、断电/多进程故障注入、真实纸卡演练或性能测量，不能确认提交来源、平台持久化行为或任何实测指标。设计研究仅作背景，没有用它替代冻结契约、勘误或验收回执。
## Opus same-model check (verbatim)

### P4b spec r1 — adversarial design review (Opus, independent)

- **Under review:** `docs/work/2-p4b.md` r1 at `c9ee17d4d`: "`init`'s local files", "`init`" (steps, never re-grants, kill table), "Identity reads", "Grant and revoke entries".
- **Read:**
  - **the spec** in full;
  - **`2.md`:** Principles, Q4, Q5 (truncated in reading), P4 and its errata table;
  - **`2-p4.md`:** §A.2–§A.5;
  - **`2-s2.md`:** §1.1–§1.5, §1.7, §1.8, §1.11, §4.3, §5.6, §6, §6.2, §8 (the `init` and host-start codes) and its errata. §1.6 was not read;
  - **`2-s1.md`:** §1, §4, §7 and its errata. §3 only by grep, for `dag_log`'s key `(dag, seq)`;
  - **`1b-b5.md`:** §A.3–§A.7, §B.1–§B.4;
  - **`2-p2b.md`:** its header and the probes table, by grep;
  - **both design-study files;**
  - **code:** `root_file.rs::open_or_create_for_init`; `key_file.rs::Directory::{lock,publish}`; `store/lifecycle.rs::{create,open,open_locked,initialize}`; `store/settlement.rs::settle_signed_entry`; `store/requests.rs::request_status`; `store/probes.rs` in full; `store/reads.rs` (`read_view`, and a public read opening its own transaction per call).
- **Evidence classes:** each finding says what was read in code or contract (verified) and what is inferred. Nothing was executed.

### Verdict: BLOCK

One blocker (B1), small to fix: with no first-request record and an existing ledger, `init` builds and settles a second first grant. Codex's design study stated the rule that prevents this, and the spec dropped it. The other findings are should-fix or smaller.

---

### Findings

### B1. Blocker — no record and an existing ledger: `init` issues a second first grant

- **Spec:** "`init`" step 6 ("If none exists, the request is built and frozen"), step 7 ("Otherwise `Store::create` … opens the one that exists"), step 9 (`unknown` → "the bytes are sent"); "`init` never re-grants".
- **Contract:**
  - plan P4: "concurrent `init`s of one repository produce exactly one", and each step "reuses what exists";
  - S2 §1.2: an author is bound only when exactly one is found; several bind none;
  - the study, `2026-12-06-p4b-study-codex.md:66`: an existing store that lacks a verifiable first action must not get a new genesis grant. The record precedes the store precisely so that a legitimate crash cannot produce that state. Steps 6–7 do not carry the rule over.
- **Verified:** step 6's "none exists" branch has no condition on `ledger.redb`. `lifecycle::create` opens an existing store through `open_locked` and checks only `meta.repo == pin`. Step 9 sends on `Unknown`. A new record has a new random request ID, so its status is always `Unknown`.
- **Failure scenarios** (each ends with an existing, initialized ledger and no record):
  1. **The same machine, record lost.** `init.request` was deleted, or the configuration directory was restored from a backup taken before `init`. The pin and descriptor survive or are re-adopted from the root file. The re-run draws a new person `ActorId`, builds a new first grant to the **same** device key and settles it. The host key now has two unrevoked grants with different authors, so S2 §1.2 binds no author and every command gets `AuthorNotBound`. The owner's history now has two "owner" actors.
  2. **The first grant was revoked, then the record was lost.** The re-run settles a new grant to the revoked key: a grant re-issued after its revocation, with a new `OpId`, so the old revocation does not cover it.
  3. **Machine-loss recovery.** Plan P4's table and the spec's "machine" drill. On a new machine the owner restores the root file (§A.5 `restore`, with a typed `RepoId`) and the ledger backup. No path in the spec or §A other than `init` writes `repo.pin` (inferred from the documents read), so the owner runs `init`. With no pin and no descriptor it adopts the root, builds a new first grant with a new person `ActorId`, and settles it into the restored ledger. The plan's procedure, "grant a new one" under the existing owner actor, is bypassed, and the owner identity splits.
  4. **Two configuration directories naming one store** (a P7 bug or user error). `.init.lock` is per configuration directory, so nothing serializes them. Both adopt the one root file through §A.2's lock, so they share one identity, but each draws its own record. The second settles a second first grant into the first one's store.
- **Minimal fix** (fix (c), the path for a restored machine, is a new path, not a minimal fix, so it moved to S10):
  - (a) **Before freezing a new record:** if `ledger.redb` exists, open it with the pin and require it to hold no op in any state and no request record or claim. Otherwise refuse with a new code, such as `InitLedgerNotEmpty`, before publishing anything. That leaves no dead record.
  - (b) **Anchor the guarantee in the store, not only in files:** at step 9, send on `unknown` only if the store holds no admitted, parked or held op and no request record. This also covers a stale configuration copied in later, and a second configuration directory that already holds a record.
  - **What (a) and (b) need:** `store/reads.rs` has no emptiness read today. Its public reads each open their own transaction (verified), and `ops()` lists every op. P4b's `store/identity.rs` must add one bounded read: the first row of `ops`, `requests` and `pending_frames`.
  - (c) **Tests and controls:**
    - delete `init.request` with the ledger kept, then `init`: refused, nothing published, one grant;
    - two configuration directories naming one store: one grant;
    - the machine drill against a restored ledger: the old person `ActorId` keeps authoring;
    - a negative control: remove check (a) or (b), and the test above fails.
- **Residual, to state in the spec and the recovery document:** the configuration directory and the ledger lost together, with the root file still in place, looks exactly like the kill row "after the root file is published, before `repo.pin`". `init` then makes a fresh, empty ledger and a new first grant under the same `RepoId`. No file rule can tell the two apart. The document must say to restore the ledger, and the pin through S10's path, before running `init`.

### S1. Should-fix — a record with no pin: `init` writes the configuration before checking the record against it

- **Spec:** steps 2, 4, 5 and 6. The record's checks ("the `repo` against the pin", "signed by the descriptor's root key") run at step 6, after step 5 has published the pin and descriptor.
- **Contract:** §A.5, "Only when both are truly absent is there none". A persisted identity must constrain adoption. The record is in the same trusted directory and names a `RepoId`.
- **Scenario:**
  - `repo.pin` and `repo.descriptor` are deleted, `init.request` is kept, and the root location holds another repository's valid file (a copied backup, say).
  - Step 4 adopts it (no expected identity), and step 5 publishes a pin and descriptor for the wrong repository.
  - Step 6 then fails `InitRecordCorrupt`, which names the wrong file.
  - The configuration is now poisoned. Files are "never replaced", so manual deletion is the only way out, and `Store::open` with this pin gives `PinMismatch`.
- **Minimal fix:** at step 2, read the record structurally (version, lengths, checksum: none of these needs the pin). If it exists, pass its `repo` to §A.5 as the expected identity when the pin is absent, or refuse with `RepoConfigCorrupt` when a record exists without the pin. Keep the signature and grant checks at step 6. Add the test: record present, pin and descriptor deleted, another repository's root at the location: refused, nothing published.

### S2. Should-fix — the store directory and the record's `instance`

- **Spec:** the first request record's field `instance` ("the store directory's `realpath`"), frozen at step 6 before `Store::create`; step 7's `InitInstanceMismatch`.
- **Contract:** S1 §1; S2 §1.1 (an instance is `realpath(3)` bytes).
- **Verified in code:** `lifecycle::create` calls `directory.canonicalize()?` first. A missing directory is a plain I/O `NotFound`, not `StoreMissing`, and nothing in `store/` creates it. `Store` exposes no directory accessor, so `init` must compute the `realpath` itself.
- **Scenario:** a first `init` with a new store path cannot compute `instance` at step 6, because `realpath` of a missing directory fails. Who creates the directory, with what mode, and with what fsync of its parent is unspecified.
- **The order of the check, a second failure** (inferred from steps 6–7 and `lifecycle::create`):
  - with `init.prepared` only, the caller names another store directory `B` than the record's `instance` `A`;
  - step 7 runs `Store::create(B)`, which creates a new store at `B`, and only then refuses with `InitInstanceMismatch`;
  - an initialized, empty, stray store for this `RepoId` is left at `B`.

  With `init.request`, the `StoreMissing` check refuses first, but only by accident of order.
- **Minimal fix:**
  - step 1b: create the store directory if missing (mode 0700, fsync its parent, as S2 §1.8 asks for new directories), then compute `realpath` once;
  - **compare it with the record's `instance` before `Store::create`,** and use the same value for the record;
  - add a kill row "after creating the store directory";
  - alternatively, take S3's option (a), which computes `instance` from the opened store.

### S3. Nice-to-have, with one missing piece — the promotion is sound but not necessary

- **Spec:** "Why two names for one record"; step 8.
- **Soundness (inferred from the steps):**
  - with legal kills, `ledger.redb` exists only if a record exists, and `init.request` exists only if the store was opened;
  - nothing is sent before `init.request` is durable;
  - so "`init.prepared` only, no ledger" can only mean nothing was ever sent, and creating the ledger again loses nothing.

  That holds. But it protects only against crashes, never against lost files (B1). B1's store emptiness check is needed in any case.
- **Simpler options with the same guarantees:**
  - **(a) One name, written after the store.** Steps: pin, descriptor, `Store::create`, then the record, published once as `init.request` with `instance` taken from the opened store, then the send.
    - record present, no ledger: `StoreMissing`;
    - no record, no ledger: create;
    - no record, ledger present: B1's emptiness rule decides (empty means a crash between the store and the record);
    - record present, ledger present: settle.

    This removes the unlink, the "both present and different" corruption class, and S2's ordering problem.
  - **(b) Keep the record before the store under one name,** and publish an empty marker, such as `init.bound`, once the store has opened. No unlink is needed.
- **Missing kill rows if the promotion stays:** inside step 8, after the link of `init.request` and before its fsync; after that fsync and before the unlink of `init.prepared`; after the unlink and before its fsync. The rules handle each, but the kill table, and so the tests, list none of them.
- **Escape hatch:** with `init.request` durable and the ledger lost before the first send, `init` answers `StoreMissing` for ever, and no backup exists, because the ledger held only `meta`. Document the manual way out in the recovery document.

### S4. Should-fix — `InitDeviceChanged` before the first grant settled has no way forward

- **Spec:** step 6, "Otherwise `InitDeviceChanged` … the owner grants the new one with `grant` instead".
- **Scenario:**
  - The device key is lost after `init.prepared` or `init.request` was published, but before the grant committed.
  - Step 3 creates a new key, and step 6 refuses. Records are never replaced, so every later `init` refuses again.
  - The person `ActorId` exists only in the unsent record, so a `grant` to the new key cannot reuse the owner's actor unless the owner digs it out of the record.
  - Settling the frozen grant anyway would grant a lost, possibly stolen, key, so that is no remedy.
- **Minimal fix:**
  - the `InitDeviceChanged` answer carries the record's person `ActorId`, grant `OpId` and settlement status;
  - the recovery document gives the way forward: `grant` the new key with that author;
  - state that a re-run of `init` then stays refused, so P7 must never require `init` to succeed before other commands.
- **Also:** step 3 creates the new device key before the refusal. Say so, or check the record first.

### S5. Should-fix (an owner question) — a revoked device can widen governance heads and block its own default revocation

- **Spec:** "Governance heads of `F`"; "Revoking a device", the chain and G9; Q-P4b-2.
- **Contract:**
  - S2 §6.2 requires only that "every grant of `F` is in each revocation's past";
  - B5 §B.1: an `Anchor` is Repository-target and signed by a granted device with `ANCHOR`, and the default first grant has `ALL_V1`, `ANCHOR` included;
  - B5 §A.3: `parents` need not be an antichain.
- **The definition is correct** (inferred, with proof):
  - **every Repository op of `C(F)` is at or below some maximal one,** since `C(F)` is finite, so every grant of `C(F)` is in the first revocation's past, and by the chain in every later one's;
  - **the maximal set is a subset of the Repository DAG's own heads in `C(F)`:** if `r ∈ C(F)` named a maximal `m` in its `parents`, then `m ∈ ledger_past(r)`, against maximality;
  - **B5's checks pass:** `WrongParentDag` (every parent is Repository-target), stage 7 (every parent is admitted), stage 8, and `InvalidRevocation` (the grant is in `ledger_past`).

  So it is never wider than the DAG-heads alternative. The rationale's "add 32 bytes to every revocation's first body" holds only when such an op exists.

  **"All of `F`" cannot serve** in either reading:
  - **as `parents`:** `F` holds text and tree ops, which fail `WrongParentDag`;
  - **as `auth_deps` with `parents = ∅`:** B5 allows it, but it costs 32 bytes per head of `F`. A cut's document and tree heads usually outnumber its governance heads, so G9 would bind sooner, and it would tie every revocation to content ops for no gain.
- **Scenario:**
  - A stolen device key, the very case for revocation, signs 32,763 concurrent `Anchor`s, each Repository-target, with distinct names, on the current governance heads.
  - At `tip`, each is maximal, so the first revocation's body exceeds G9 and the default `revoke device` is refused with `BaseNotRepresentable`.
  - The same flood widens the default `parents` of every later grant.
  - The owner can escape only by naming an earlier `F` explicitly. The spec does not say so, and P7's default is `tip`.
- **Minimal fix:**
  - **Define governance heads over root-signed ops only:** the `Grant` and `Revocation` ops of `C(F)` that are maximal under ledger order among those kinds.
  - **Proof that this still covers every grant:** take a grant `g` in `C(F)`, and among the root-signed ops at or above `g` take a maximal one, `m`. Then `m` is maximal among all root-signed ops of `C(F)`: any root-signed op above `m` would also be above `g`.
  - **Only the root can widen this set.** It changes signed bytes, so put it in Q-P4b-2 beside the current definition.
  - **Whatever the choice,** state the explicit-`F` escape and test it: an anchor flood after the device's grants, then revoke at a cut before the flood, admitted.

### S6. Should-fix — no algorithm or cost stated for `C(F)` and maximality

- **Spec:** "How `C(F)` is answered".
- **Contract:** the server target of 768 MB (AGENTS.md); S1 §7's queries; Codex study Q5, which asks to record the reads and peak for wide cuts.
- **Verified:** P2a's exact walks (`probes.rs::walk`) decode every stored frame on the path, with a `HashSet` visited set.
- **Inferred:**
  - checking maximality pairwise, "no other Repository op has it in its `ledger_past`", costs `O(|R|²)` past checks;
  - with 32,763 Repository ops (D's G9 test) that is about 10⁹ checks, each an exact walk before P2b;
  - after P2b, no table lists the Repository ops of `C(F)`: `heads` has no Repository row, so they come from `dag_log`'s Repository prefix (S1 §3), and the spec gives no probe count.
- **Minimal fix:** pin the algorithms.
  - **Before P2b,** linear: walk `C(F)` once. Then run one traversal from the dependencies of every Repository op of `C(F)` with a shared visited set. The maximal ops are the Repository ops of `C(F)` that this traversal does not reach. The cost is `O(|C(F)| + edges)` frame decodes, and the memory is one 32-byte ID per op of `C(F)`.
  - **After P2b:**
    - merge `full(f)` over `f ∈ F`, which gives the per-chain prefix of `C(F)`;
    - list the Repository ops (or only the root-signed ones, under S5) from `dag_log`, `grants_by_grantee` and `revocations_by_grant`, and keep those within the prefix of their chain;
    - take the top op per chain, then run pairwise probes among those `k` candidates.

    The cost is `O(Σ|T(f)| + |R| + k²)` probes.
  - Record the measured reads and peak for the G9 test's cut.
  - **Not verified:** P2b's probe interface (`2-p2b.md`, "The probes") is keyed on a judged op's dependencies, and is asserted to be that op (`debug_assert_eq!(*op, self.id)` in the P2a context). A cut `F` is a dependency set with no op, so the post-P2b path needs its own entry point that reads `reach_L_op` and the nodes directly. That is legal under "no new table, no `reach_*` row", but the spec should say so.

### S7. Should-fix — gaps in the batch algorithm

- **Spec:** "Batches, explicit".
- **Contract:**
  - S2 §6.2: "It revokes the grants of `F` that still have no admitted revocation"; "advances only on a matching terminal receipt"; before each batch is sent, the CLI publishes its batch record;
  - S2 §1.7 rule 2: the match is on four values;
  - Codex study Q6: later unsigned batches may leave out grants already revoked.
- **What holds:** one cut, a chain on this action's own recorded end tail, and advancing only on `committed` are all stated correctly.
- **Gaps:**
  - **(a) Which grants a later batch takes.** Is the set fixed at `F`, or recomputed at each batch's turn? Is "no admitted revocation" read in `C(F)` or at `tip`? Two implementations can sign different bytes. If it is read in `C(F)`, grants another entry revoked in the meantime are revoked again: harmless, but it departs from S2.
  - **(b) Resume order.** Batches already sent must be settled in batch order, by their own IDs, before the next is signed. After a restore between batches, batch `k−1` is `unknown` and `k` depends on its tail, so the order matters. Say so.
  - **(c) The API's shape.** P7 must publish `.cut`, `.cut-<k>` and the journal entry durably before each send. A library call that signs and sends in one step leaves P7 two options: a second path, or a request sent before it is durably frozen. Fix the shape: `prepare(k) → typed record`, the caller persists it, then `send(record)`. A test seam asserts that the record was handed to the caller before the send.
  - **(d) "Matching".** It means `repo`, creating key, request ID and digest (§1.7 rule 2), not only the ID and digest.

### S8. Should-fix — negative controls that cannot fail, and controls that are missing

- **Spec:** "Negative controls"; tests B and D.
- **Verified:** B5 §A.4, "RFC 8032 signing is deterministic (§5.1.6)". **Inferred:** ed25519-dalek 2.2's `sign` follows it. Its source was not read here.
- **Inferred:**
  - **"Re-sign the first grant on a retry"** gives the same signature bytes, so the same frame and digest. No test can fail, and the control is vacuous. Replace it with "rebuild the request on retry" (a new intent, request ID or person `ActorId`), or re-sign with a test signer that randomizes its nonce. The rule "never re-signed" matters only for a non-deterministic signer.
  - **"Send before `init.request` is durable"** cannot be seen by the kill tests as specified. A test that inspects the state after the kill could see it. After a kill, a mutant that sends early leaves the state that legal code would have reached with the store and only `init.prepared`, and the retry promotes and returns the same receipt. Catch it with a recording test seam that, at the first `settle`, asserts `init.request` exists and its directory fsync checkpoint has passed.
  - **Kill tests** should also assert that the record's bytes and the grant's `OpId` are unchanged across retries, not only that there is "one grant".
- **Missing controls:**
  - a deleted record with the ledger kept (B1);
  - the pin taken from the store's `meta` instead of `repo.pin`;
  - an unreadable `repo.pin` passed as `None`;
  - advancing a batch on a `committed` whose digest or request ID differs;
  - **governance heads replaced by `{G}`** (only the revoked grant): B5 admits it, so it needs the property test below to catch it;
  - S7(a)'s choice.
- **A property to assert in tests C and D:** for every revocation built, every grant of `C(F)` is in its `ledger_past`, checked by the reference walk.

### S9. Should-fix — test D's large cases are infeasible before P2b

- **Verified (`probes.rs`):** `in_ledger_past` and `revoked_in_ledger_past` both call `past(false)`, an exact walk over every op of the judged op's ledger past, decoding each kept frame, cached per judged op only. A revocation's stage 9 `InvalidRevocation` check asks `in_ledger_past(revocation, grant)`, so it walks the whole past.
- **Inferred:**
  - settling a chain of `n` revocations costs `Σ |past|`, which is `O(n²)` frame decodes;
  - the real-bound case needs **chained** grants: 60,350 concurrent ones would make the first revocation's `parents` exceed G9 before `RevocationTooLarge` is reached. So the 60,350 grants must be settled as a chain, and each grant's stage 9 reads only direct parents, which is cheap;
  - one atomic entry near the real 16 MiB bound (about 60,000 revocations) is about 10⁹–10¹⁰ decodes;
  - the spec gives no injectable entry bound, so the batch tests ("batches chained at one cut", "a rejected batch stops the run") would need more than 60,350 grants and their settlement before P2b.
- **Minimal fix:**
  - a test-only injectable request bound for atomic and batch tests;
  - one test at the real bound, the `RevocationTooLarge` refusal, which settles nothing;
  - the G9 test built from 32,763 concurrent root-signed grants, which are cheap to admit, plus S6's linear maximality;
  - record the run times.

### S10. Should-fix (an owner question) — no path writes `repo.pin` for an existing repository

- **Spec:** "`init`'s local files"; "The recovery procedures", the "machine" drill.
- **Contract:** plan P4's table, "The machine" row: restore the root, check the `RepoId`, restore the ledger; grant a new device. S1 §1: the pin is an input of every open.
- **Inferred:** on a restored machine nothing but `init` writes `repo.pin` and `repo.descriptor`. B1's fix makes `init` refuse there, so the machine case needs a path of its own.
- **Proposal:** `init` with a typed, trusted `RepoId`, or a separate `repo adopt`:
  - it publishes the pin and descriptor from that `RepoId`, checked against the restored root file (§A.5 with a pin);
  - with a non-empty ledger, it stops after the local files with "grant this device with `grant`";
  - the recovery document routes the machine case through it.

  It is a new persisted path, so it goes to the owner.

### S11. Nice-to-have — one `StoreMissing` with two opposite remedies

- **Spec:** "Codes", which reuses `StoreMissing` for `init`'s own refusal.
- **Contract:** S1 §1 and S2 §8 list `StoreMissing` as a host-start code. Its remedy there is "only `init` creates a store", so run `init`. In `init` it means "restore the ledger's backup".
- **Scenario:** a P7 CLI that maps `StoreMissing` from the host to "run `deve init`" loops. `init` answers `StoreMissing` again, now meaning "restore".
- **Fix:** a distinct code for `init`'s case, such as `LedgerLost`.

### N1. Nice-to-have — overlap with P7's journal

- **Spec:** "`init`'s local files"; Q-P4b-4.
- **Contract:** S2 §1.8, "A recovered first grant is that step done", and P7's test "an `init` killed after its first grant was journaled continues on re-run".
- **The problem:** `init.request` is a second durable copy of a request the journal will hold, and it outlives the journal entry. Q-P4b-4 rejects exactly such a second publication path for cut files.
- **Fix:** state that P7's journal entry for `init` uses the record's `(key, ID, digest)` and bytes, that `init.request` stays as the permanent marker, and how a completion note of `init` is told apart from one of `grant` (Codex study, "contradictions", item 2).

### N2. Nice-to-have — the seam and the store handle in P6

- **Spec:** steps 7 and 9.
- **The problem:** `init` opens the store itself at step 7, while P6 points the seam at a host. redb's exclusive writer then gives `StoreLocked` to one of them.
- **Fix:** say now that the seam will also carry creating the store, opening it and B1's emptiness read, or that `init` closes its handle before the host starts.

### N3. Nice-to-have — `.init.lock` deleted while held

- **The problem:** a process holds a `flock` on the old inode, the user deletes `.init.lock`, and a second process creates a new inode and locks it. Two `init`s then run at once.
- **Fix:** none needed beyond §A.2's own premise, "never deleted". State the premise, and note that §A.2's locks and S1's lock still give one root identity and one store.

### N4. Nice-to-have — the record's checks

- **The gap:** the checks should also require that the canonical request's own `repo` equals the record's `repo` and the pin. Otherwise a record can pass every check and then get `RepositoryMismatch` at step 9.
- **A label:** give G9 on a **grant** a named code, such as `BaseNotRepresentable` with tag `0x0011`, as revocations have.

---

### Answers to the questions asked

- **Kill table, row by row.** Every listed row is handled (inferred from the steps and the verified code paths). Rows missing:
  - creating the store directory, and the instance check's order (S2);
  - the four points inside the promotion (S3);
  - "after `init.request`, ledger lost before the first send" (S3's escape hatch).

  No kill alone gives two identities, two first grants, a re-signed grant or an early send. Lost files and a second configuration directory do give two first grants and a re-grant after revocation (B1).
- **The two-name promotion.** Sound for crashes. Not necessary: option (a) or (b) of S3 gives the same guarantees more simply. Neither it nor any alternative is safe against lost files without B1's store-anchored check.
- **Governance heads.**
  - **Correct** for S2 §6.2 and B5. It is never wider than the Repository DAG's own heads (S5, with proof), and "all of `F`" is invalid as `parents`.
  - **Computable exactly before P2b** in linear time (S6), not in the quadratic way the definition reads.
  - **The open risk** is width controlled by a device through anchors (S5).
- **The batch algorithm** keeps one cut, chains on this action's own tail and advances only on `committed`. Still unspecified: the grant set of later batches, the resume order, the four-value match, and an API shape that lets P7 freeze each batch before sending it (S7).
- **Trust inputs.**
  - **Pin, descriptor and `meta`:** correct, but attributed to the wrong step.
    - **Verified in `lifecycle.rs`:** `Store::create` on an existing store never looks at the descriptor passed in. It checks only that `meta`'s descriptor hashes to `meta.repo`, and that `meta.repo` equals the pin.
    - **Where the guarantee comes from:** step 5 (and §A.5) ensures that the descriptor passed in hashes to the pin. So the two descriptors are equal, short of a SHA-256 collision.
    - **Step 7's text** "its schema, descriptor and pin checks are S1's" should credit step 5 for the descriptor.
  - **The record's checks:** adequate apart from S1 (they run after the configuration is published) and N4.
  - **`InitInstanceMismatch`:** follows S2 §1.1, but needs S2's store-directory rule.
  - **`InitDeviceChanged`:** needs a way forward (S4).
- **Tests and controls.**
  - **Can fail:** "re-grant after revocation", "create the store over a lost ledger", "governance heads from the DAG's own heads", "chain on the ledger's latest revocation".
  - **Vacuous or unobservable as written:** "re-sign on retry", "send before durable" (S8).
  - **Missing:** B1's deleted-record case, the property "every grant of `C(F)` is in each revocation's past", and an injectable entry bound (S9).


## Re-review of r2

- **Under review:** `docs/work/2-p4b.md` r2 at `cc571dfef`, narrow: the closure of r1's findings, and new blockers in r2's changes. The courier removed r2's "Changes in r2" table and the author's check from the bundle, as self-assessment.
- **Reviewer:** `codex-reviewer`, `gpt-6.2-sol`, reasoning effort xhigh, read-only, with `--search`; exit 0, 523 s. **Verdict: BLOCK,** 3 blockers, 7 should-fix, 1 nice, 1 needs-verification (the implementation's evidence, which only the implementation can give). Of r1's 32 findings, 17 closed, 15 partial, none open.
- **Claude's check:** every new finding holds.

| # | Class | Holds? | Evidence |
|---|---|---|---|
| B1 | Blocker | Yes, inferred | S2 §1.8's journal recovery and `request resend` settle through the ordinary signed-entry entry; P2e's settlement deduplicates by request key only. r2's conditional operation covered `init`'s own send. |
| B2 | Blocker | Yes, verified | `lifecycle.rs` `open` calls `canonicalize` again; `Store` keeps no directory to compare. Fixed by a second `realpath` after the open, rather than downgraded. |
| B3 | Blocker | Yes, verified | S2 §6.2: `.cut-<k>` holds the request ID, digest and tails, not the frames; r2's resume rules named "already sent" and "not yet signed" only. |
| S1 | Should-fix | Yes, verified | r2's step 3 walked all dependencies for every reading, which gives `{b}` for (b) on V1. |
| S2 | Should-fix | Yes, verified | `key_file.rs` `open_or_create_private` creates the directory; r2 fsynced the configuration directory, not its parent. |
| S3 | Should-fix | Yes, inferred | r2's step 3 refused before step 7's full check, reporting unverified identifiers. |
| S4 | Should-fix | Yes, inferred | No r2 test reached "record, `unknown`, non-empty store". |
| S5 | Should-fix | Yes, verified | Plan Q5: "`init` offers a restore drill that can be skipped." |
| S6 | Should-fix | Yes, verified | `deve-model` has no dependency today; `--locked` needs `Cargo.lock`'s new edge. |
| S7 | Should-fix | Yes, inferred | A commit whose receipt was lost leaves the same files as no send. |
| N1 | Nice | Yes, verified | S2 §4.3: `write.finish` decodes the canonical request. |

**Process.** This is the second round with blockers. By the convergence rule, the owner is offered one last round that verifies r3's fixes only, or sign-off on r3 as it is.

### Re-review (verbatim, in Chinese)

BLOCK

#### r1 逐项关闭情况

复审基线为 `cc571dfef`，对照 `c9ee17d4d`。下表行号均指提交中的 `docs/work/2-p4b.md`。`CLOSED` 表示规范层面的修复成立。代码行为和测试执行情况以实际证据为准。

| ID | CLOSED / PARTIAL / OPEN | round-2 line | 证据 |
|---|---|---|---|
| Codex 1 | PARTIAL | 124–126、142–154、300–304 | 本地路径在同一独占句柄内检查空库，原来的双配置、丢记录、撤销后重跑反例被挡住。新增的 P7 通用日志重发仍可绕过门槛，见 B1。 |
| Codex 2 | CLOSED | 137–139、305–307 | 有记录时只调用 `Store::open`，错目录在打开前拒绝。`lifecycle.rs:49–58,94–101` 的打开路径不会创建 `ledger.redb`。路径重新解析是另一条失败路径，见 B2。 |
| Codex 3 | CLOSED | 262、267、269 | 要求独立新根和新 pin。B5 §B.2、§B.4 及 `authz.rs:88–100` 表明，即便旧根为新 `RepoId` 正确签名，授权阶段也会以 `RootOnly` 拒绝。可信内容迁移和 pin 分发留给人工演练。 |
| Codex 4 | CLOSED | 53–55、61、65、293 | 按 S2 §1.2、§1.4 从冻结的 L0 帧独立重编码 E1–E4，字节和带标签摘要均 **4/4** 匹配，裸摘要 **0/4**。S1 正文 99 字节，标签 28 字节。实测单标签通过，裸正文、双标签及 `TAG_OP_SIG` 均拒绝。 |
| Codex 5 | CLOSED | 83、102、146、167、295 | 双名提升已删除。`unknown` 首发前重新同步配置目录。`key_file.rs:238–249,261–269` 确认 §A.2 在采用现有目标和发布新目标时都同步目录。新建配置目录的父目录是另一层，见 S2。 |
| Codex 6 | PARTIAL | 124、408 | 本地唯一 opener 与 P6 host 所有权已经划清，也列出了 host 已运行和中途重启的验收。P6 的原子操作只覆盖发送，当前描述不足以维持冻结时的空库条件，见 B1。 |
| Codex 7 | CLOSED | 32–35、190、221、247–248 | 符合 S2 §1.2–§1.3。默认 host 会话可不 bind，证明绑定其他 key 后没有 author，根签条目仍使用提交会话的 key。`settlement.rs:40–49` 也把请求命名空间与帧分开接收。 |
| Codex 8 | CLOSED | 238–239、323 | 已发送批次先按原记录处理。G1 完成、另一操作撤销 G2 后，未签名批次从 `F` 内按最新状态跳过 G2，G3 接本动作的尾。新增的已准备、未发送窗口见 B3。 |
| Codex 9 | CLOSED | 99–100、141、180–189、310 | 正常发送路径明确对照记录、请求、grant 三处 `repo` 和 pin，并校验首授权形状。`settlement.rs:42–55` 证实本地入口拆参，因此这里的检查有实质作用。新增的提前返回路径见 S3。 |
| Codex 10 | CLOSED | 66–72、326 | `op.rs:157` 能表达保留位，`check.rs:120–128` 不拒绝 `0x0021`，而 `decode.rs:279–296` 明确拒绝未知位。r2 把生产解码放在签名前，并要求签名次数为零。 |
| Codex 11 | CLOSED | 227–232、321–322 | 生成的撤销固定空 `auth_deps`，G9 草稿可表达设备或 grant，超限断言零发送。按 B5 §A.3、§A.6 和 S2 §4.3、§6.2 复算，32,762/32,763 个头分别为 1,048,558/1,048,590 字节，60,349/60,350 条夹具撤销的完整请求分别为 16,777,061/16,777,339 字节。 |
| Codex 12 | PARTIAL | 144–146、253–256、295、312 | 本地 `init` 已接入 presenter，先于发送，失败时零发送，独立重录才给 `Verified`。P7 的“只展示或要求演练”仍与计划 Q5 的可跳过演练不完全一致，见 S5。 |
| Codex 13 | PARTIAL | 263–264 | 已要求独立备份恢复后比对旧 op 和回执，并明确无备份时历史未恢复。用一条非内容 op 仍可通过，因此只证明该 op 和回执可恢复，未证明笔记内容可恢复。 |
| Codex 14 | CLOSED | 143–146、295–298、333–334 | 已提交重跑为零签名、零发送。`unknown` 重跑为零签名、一发送、逐字节相等。计数能识别仅比较确定性签名和去重回执看不出的重复调用。 [RFC 8032 §5.1.6](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.6) |
| Codex 15 | PARTIAL | 273–285、348–390 | 两条提交原文管道用替身实测均能通过干净输入、拒绝命中项，并传播上游退出码 7。独立步骤及失败即停的规定关闭了前序失败掩盖问题。若把命令拼成普通脚本只看总退出码，实测 `false` 后接 `true` 仍返回 0。Wasm 门槛和锁文件范围见 S6。 [GNU Bash 手册 §3.2.3–3.2.4](https://www.gnu.org/software/bash/manual/bash.pdf#page=16) |
| Codex 16 | PARTIAL | 200–219、340、418、458 | V1 可区分 `parents` 与 `ledger_past`，负控以业主选定的定义为前提。勘误尚未写入，且阅读 (b) 的算法存在分歧，见 S1。 |
| Opus B1 | PARTIAL | 124–126、142–154、300–304 | 本地复现路径已封闭。`engine.rs:123–133` 把保留的 op 写进 `ops`，`requests.rs:237–278` 把终态及 `waiting` claim 写进 `requests`。P7 仍有 B1 所述绕行。 |
| Opus S1 | CLOSED | 99、131、152、308 | 有记录无 pin 时，在调用可能采用根身份的 §A.5 入口之前拒绝。Adopt 使用业主独立取得的可信 `RepoId`，与 `root_file.rs:162–169,186–228` 一致。 |
| Opus S2 | PARTIAL | 138–139、164、305–307 | 新目录的 0700、父目录同步、静态 A/B 不匹配均有规则。`Store::open` 和 `Store::create` 仍会重新解析路径，见 B2。 |
| Opus S3 | PARTIAL | 105–114、165–170、174 | 一名发布消除了提升和双记录冲突。恢复建议把“仅含 `meta`”误写成“不可能有备份”，也缺少确认首发从未发生的依据，见 S7。 |
| Opus S4 | PARTIAL | 65、133、152、309 | 丢 key 时不生成替代 key，错误可携带恢复所需标识。当前提前返回可在验签前提供这些字段，换 key 后的步骤也需接上 adopt，见 S3。 |
| Opus S5 | PARTIAL | 204–213、325、418 | V2 的单 grant、并发 Anchor 例子成立，较早 cut 的出口已写入。阅读 (c) 的“只有根能扩大”需要限定固定 `tip` 和新增已准入条目的条件，见 S1。 |
| Opus S6 | PARTIAL | 214–219、283 | 共享 visited 集避免逐对调用 `probes.rs:60–85,110–122` 的整段遍历。旧 cut 扫全局索引的成本和阅读 (b) 的边集仍需写明，见 S1。 |
| Opus S7 | PARTIAL | 233–241、323 | 已有 prepare/send、四元组匹配、批次顺序和 `tip` 内重规划。已持久化却未发送的批次、以及两份持久化记录之间的中断仍无恢复规则，见 B3。 |
| Opus S8 | PARTIAL | 295–310、316、332–343 | 记录 seam、签名与发送计数、`{G}` 性质和多数负控已补。当前用例没有一个同时满足“有冻结记录、状态 `unknown`、库非空”，删掉第二道空库检查仍可能全绿，见 S4。 |
| Opus S9 | CLOSED | 232、283、321–325 | 真实上限用纯 builder，小上限走真实 store。宽头使用无依赖的 root grants，避开 `probes.rs:60–85,110–112` 所示的逐条长链遍历。性能仍待实测。 |
| Opus S10 | CLOSED | 120、152、264、313、422 | Adopt 建立可信 pin/descriptor，并只开已有库。给 `open_or_create_for_init` 提供预期 pin 会禁用生成分支。`Store::open` 不创建库，adopt 步骤无签名和提交。 |
| Opus S11 | CLOSED | 138、152、289、305–306 | `LedgerLost` 用于 init，`StoreMissing` 保留 S1 §1 和 S2 §8 的 host 启动含义。 |
| Opus N1 | PARTIAL | 103、409 | P7 日志复用首请求的 ID 和字节，`init.request` 保留为标记。仅把完成备注区分交给 method/target，仍不足以保证恢复调用走同一安全入口，见 B1。 |
| Opus N2 | CLOSED | 124、408 | 本地持一个独占句柄，有 host 时由 host 开库并执行带条件的结算。具体持久化重放路径另见 B1。 |
| Opus N3 | CLOSED | 84、130 | 已声明 `.init.lock` 永不删除。共同 root 路径、共同 store 文件分别受各自锁保护，符合 §A.2、S1 §1。 |
| Opus N4 | CLOSED | 69、99–100、310、321 | 请求内部 `repo` 纳入验证，grant 超 G9 使用 `BaseNotRepresentable` 和 `0x0011` 的字段，两个原缺口均有验收用例。 |

**逐个 kill 边界的静态核对。** `:160–163` 由 §A.2 的进程锁、文件发布及 §A.5 的根身份采用规则支撑。`:164–166` 依靠父目录同步、`lifecycle.rs:29–46,200–231` 的临时库发布，以及空库上允许首次冻结。`:167–168` 在记录链接后重用原字节，成功发送前补目录同步并等待 presenter。`:169–170` 由 `settlement.rs:104–166` 的请求记录与 op 同事务提交支撑，提交前查无记录，提交后读取已存回执。这些结论适用于路径稳定、单一 `Store` 句柄的本地流程。redb 的锁保护打开的数据库文件。 [redb 5.0.0 的 Exclusive writer 设计](https://github.com/cberner/redb/blob/v5.0.0/docs/design.md#exclusive-writer)

#### 新发现

#### BLOCKER

- **BLOCKER B1 | P7 日志重发能提交第二份首授权** — **位置** `docs/work/2-p4b.md:103,114,124,146,408–409,458`。**契约** `docs/work/2.md` P4「并发 init 只产生一个结果」，`docs/work/2-s2.md` §1.5、§1.7–§1.8、§6 catalog。**反例与影响** 在 r2 规划的单 host 模式中，配置 A 已持久化自己的首请求及日志项，持有日志项锁，暂停在发送前。配置 B 的恢复扫描跳过 A 的在途日志项，随后在空库上提交自己的首授权。A 被杀后，`request resend` 或下一次写入的通用恢复会通过普通 signed-entry 入口重发 A 的请求。两个请求 ID 不同。P2e 的普通结算只按请求键查重，B5 也允许多个无父项的合法 grant，因此 A 的旧请求仍可提交，造成第二个 owner actor 或重新授权。当前 S2 勘误清单没有改变这条重发路由。**最小修复** 把 `init` 的首请求路由规则写进 S2 勘误，覆盖首次发送、通用恢复、显式重发和 multipart。host 在同一个写者操作中先返回匹配的终态，再对 `unknown` 检查空库后结算。另需明确 P6 的冻结承诺。若并发写入期间也要求冻结时为空，应定义排他窗口。若只保证结算时为空，应修正 `:114` 的承诺。用上述 A/B 交错做验收。

- **BLOCKER B2 | 校验过的 `instance` 可以与实际打开的实例不同** — **位置** `docs/work/2-p4b.md:138–142,306–307`，`crates/deve-ledger/src/store/lifecycle.rs:30,55–58,94–101,125–134`。**契约** `docs/work/2-s1.md` §1，`docs/work/2-s2.md` §1.1、§1.7 规则 3、§1.8。**反例与影响** 冻结记录属于 A。预检确认 `realpath = A` 后，目录迁移把 A 换成了指向 B 的符号链接。B 是同 `RepoId` 下一个仅含 `meta` 的已有备份。即使把预检得到的绝对路径传进去，`Store::open` 还会重新解析它并打开 B。pin、`unknown` 和空库检查都能通过，最终把 A 的请求发送给 B。仅测试“移走后路径不存在”覆盖不到这一分支。**最小修复** 让 seam 在同一次打开中校验预期路径，把结算绑定到已检查的目录和数据库句柄。为打开期间目录替换定义拒绝条件，增加 A 被替换为指向已有 B 的断点测试，断言零发送。 [Linux `realpath(3)`](https://man7.org/linux/man-pages/man3/realpath.3.html)

- **BLOCKER B3 | `prepare` 持久化后、首次 `send` 前没有确定的续跑规则** — **位置** `docs/work/2-p4b.md:233–240,323,409`。**契约** `docs/work/2-s2.md` §1.7 规则 2–3、§1.8 崩溃表、§6.2 的批次记录和续跑。**反例与影响** 第 `k` 批已签名，`.cut-<k>` 和日志项已持久化，进程在 send 前被杀。该批既不属于 `:238` 的“已经发送”，也不属于 `:239` 的“尚未签名”。如果只写完 `.cut-<k>` 就被杀，S2 定义的该文件还不含帧。实现可以因此卡住、重新签名，或尝试用未提交的尾准备下一批。`prepare` 的记录也没明确从哪里取得重跑时必须匹配的原 creating key 和 instance。**最小修复** 规定以哪份持久化记录为权威，以及只剩其中一份时如何恢复。已有完整冻结记录的批次按原 instance、key、ID、摘要和帧处理，无论首次 send 是否发生。只有匹配的 `committed` 才允许准备后继。增加两个断点，分别位于两份记录发布之间和两份均完成、发送尚未开始时。

#### SHOULD_FIX

- **SHOULD_FIX S1 | 治理头定义、算法和适用条件需要对齐** — **位置** `docs/work/2-p4b.md:199–219,418`。**契约** `docs/work/2-s2.md` §6.2，`docs/work/1b-b5.md` §A.3、§B.1、§B.3–§B.4。**反例与影响** V1 中 `b` 仅通过 `auth_deps` 依赖 `a`。按 `:217` 对所有候选遍历全部依赖，阅读 (b) 也会得到 `{b}`，与规定的 `{a,b}` 不符，导致签名字节不同。覆盖证明漏写了 `m = g` 的情况，`g` 此时通过成为新撤销的直接 parent 进入其 past。阅读 (c) 的宽度结论应限于固定 `tip` 上仅新增已准入 Anchor 的比较。对于显式 cut，一个设备 Anchor 可以把两个已经存在的并发根 grant 带入 `C(F)`，使头集合从一个变成两个。V2 在 `g` 为唯一初始头、每个 Anchor 直接以 `g` 为 parent 并使用该 grant 时成立。**最小修复** 将候选闭包与极大性遍历分开。`C(F)` 始终走两类边，(b) 的极大性只走 `parents`，(a)/(c) 走两类边。补全证明和 V2 的最小输入。对旧 cut 从已遍历的 `C(F)` 提取候选，或单列全局索引扫描成本。Q-P4b-2 仍由业主选择。

- **SHOULD_FIX S2 | 配置目录自身的目录项没有明确持久化** — **位置** `docs/work/2-p4b.md:102,130,146,164,409`，`apps/deve/src/key_file.rs:105–130`。**契约** `docs/work/2-p4.md` §A.2，`docs/work/2-s2.md` §1.8「directories are durable before first use」。**反例与影响** 新配置目录和 store 位于不同父目录。`open_or_create_private` 创建配置目录，首发前只同步配置目录本身。断电后 store 的首授权可能留存，而配置目录的父目录项丢失，连同 pin 和冻结记录一起失去。重跑转为 `InitLedgerNotEmpty`，无法按原记录续跑。**最小修复** 增加与 store 目录相同的规则，在发布或依赖配置文件前同步新建配置目录的父目录，重跑发现该目录也履行这一步。同步失败时零发送。 [Linux `fsync(2)` 的目录项规则](https://man7.org/linux/man-pages/man2/fsync.2.html#DESCRIPTION)

- **SHOULD_FIX S3 | 换 key 的恢复提示先于记录的可信校验** — **位置** `docs/work/2-p4b.md:99–100,131–141,152,309–310`。**契约** `docs/work/2-p4.md` §A.5，`docs/work/1b-b5.md` §A.7、§B.2，`docs/work/2-s2.md` §1.1。**反例与影响** 一份 checksum 和摘要正确、但 grant 签名或 author 形状无效的记录，碰上丢失的 `device.key`。步骤 3 可先报 `InitDeviceChanged`，给出尚未验真的 `ActorId`，并指导业主授权给它。步骤 7 所承诺的 `InitRecordCorrupt` 被遮蔽。**最小修复** 在返回可用于恢复的 actor/op 标识前，先用可信 pin 和已验证的 descriptor 做完整校验。查状态时复用实例检查。恢复文档明确先用 adopt 打开或创建本机设备 key，再执行显式 `grant`。

- **SHOULD_FIX S4 | 空库门槛的验收漏掉真正检验第二次检查的分支** — **位置** `docs/work/2-p4b.md:110–112,134–146,300–310,335`。**契约** `docs/work/2.md` P4 初始化，`docs/work/2-s2.md` §1.5、§1.8。**反例与影响** 本地 A 在发布记录后被杀，B 在仍空的同一库完成初始化。A 重跑时有记录且状态为 `unknown`，账本已非空。现有流程应拒绝，现列测试却主要覆盖无记录的非空库，删去步骤 10 的门槛仍可能通过。另按步骤 3–5，空配置 B 可先发布设备 key 或 pin/descriptor，然后才报 `InitLedgerNotEmpty`。`:142` 的“nothing published”过宽，非空也可能仅有 rejected 记录或 waiting claim，不能断定首授权存在。**最小修复** 加 A/B 断点测试，断言 A 零签名、零发送、保留原记录。把零发布限定为 `init.request`，明确先前允许完成的本地文件，以及非空但还没有 admitted grant 的结果。

- **SHOULD_FIX S5 | Presenter 的 P7 契约允许遗漏或强制演练** — **位置** `docs/work/2-p4b.md:144,253–256,312,409`。**契约** `docs/work/2.md` Q5、P4「The paper card」，`docs/work/2-s2.md` §6 catalog。**反例与影响** P7 只展示卡，或者要求重录成功才可继续，两者都能符合 r2 的描述，却无法同时满足 Q5 的“提供演练”和“可跳过”。P4b 的回调顺序测试无法发现这类产品差异。**最小修复** 保留 P4b 顺序，固定 P7 在第一次发送前提供可跳过的演练，且只有独立重录成功才显示 `Verified`。覆盖跳过、重录成功和 presenter 拒绝三条路径。

- **SHOULD_FIX S6 | Wasm 门槛缺少可通过的明确基线** — **位置** `docs/work/2-p4b.md:41–43,279–283,375,394–400`，`crates/deve-model/Cargo.toml:1–12`，`Cargo.lock:469–471,1601–1609`。**契约** `docs/work/2.md` P4 构建与测量、S2 §1.4，以及 r2 自己的 `--locked` 门槛。**反例与影响** 当前 `deve-model` 无依赖。加入锁中已有的 `sha2` 仍会给该包新增锁文件依赖边，原锁文件无法通过 `--locked`。若把“no other new crate”按 wasm 依赖树理解，`sha2` 还必然带入 `cfg-if`、`digest` 等。**最小修复** 把最小 `Cargo.lock` 变更纳入边界。明确只增加一个直接依赖，允许该版本已锁定的传递闭包，并保存前后树。测量回执给出可复跑的消费者构建和 RSS 命令。 [Cargo 的 `--locked` 语义](https://doc.rust-lang.org/stable/cargo/commands/cargo-tree.html#manifest-options)；[RustCrypto `sha2` 0.10.9 清单](https://github.com/RustCrypto/hashes/blob/sha2-v0.10.9/sha2/Cargo.toml)

- **SHOULD_FIX S7 | 删除 `init.request` 的恢复条件无法从剩余状态判定** — **位置** `docs/work/2-p4b.md:111,169–174,260`。**契约** `docs/work/2.md` P4 的初始化重跑与独立账本备份，`docs/work/2-s2.md` §1.7–§1.8。**反例与影响** 首请求提交后、回执送达前机器中断，随后 ledger 丢失。剩余文件与“发送前 ledger 丢失”相同。确认没有备份并不能区分这两个状态。照文档删除记录再跑，会在同一 `RepoId` 下新建首授权。另外，账本只含 `meta` 时也可以备份。**最小修复** 优先恢复可用备份，包括空库备份。仅在有独立证据证明原请求从未发送时，把移除该记录列为恢复选项。其余情形明确报告历史状态未知。

#### NICE_TO_HAVE

- **NICE_TO_HAVE N1 | 字节表的传输说明应区分单消息与 multipart** — **位置** `docs/work/2-p4b.md:32,53–55,65`。**契约** `docs/work/2-s2.md` §1.2、§1.4、§4.3。**反例与影响** 大条目在 multipart 上传中传的是规范请求字节，照 `:53` 的绝对措辞只发裸帧，`write.finish` 重解码会失败。`:32` 的签名措辞也容易被照抄成给 `KeyStore` 传已加标签的输入。**最小修复** 分别写明单消息携带 frames、multipart 携带无标签的 canonical request。调用 `KeyStore` 时传裸 99 字节，由它加标签一次。冻结字节无需调整。

#### NEEDS_VERIFICATION

- **NEEDS_VERIFICATION V1 | 实现验收尚无回执** — **位置** `docs/work/2-p4b.md:273–285,295–344,348–390,460`。**契约** `docs/work/2.md` P4，`docs/work/2-p4.md` §A.6，`docs/work/2-s2.md` §1.11。**失败场景与影响** 即使向量和 shell 管道通过，真实实现仍可能漏掉目录同步或在多进程重试中重签，设计评审无法据此证明耐崩溃性。**最小验收证据** 提交绑定的 gates、真实进程故障注入和负控回执，以及实际 wasm 依赖树、大小和 RSS 记录。

#### 未覆盖

未修改文件。执行了公开冻结向量的独立重编码、摘要和验签，以及提交原文管道的 shell 替身测试。未执行 Cargo 构建或完整测试、真实 redb 多进程和文件系统断电实验、P6/P7 端到端恢复、真实纸卡演练、笔记内容恢复或性能测量。未替业主选择治理头定义。

## Last re-review, of r3 (verify fixes only)

- **Under review:** `docs/work/2-p4b.md` r3 with the owner's sign-off, at `98c110936`, against r2 at `cc571dfef`: the closure of the r2 re-review's findings, and new blockers in r3's changes only. The courier stripped the "Changes" tables and the author's check.
- **Reviewer:** `codex-reviewer`, `gpt-6.2-sol`, xhigh, read-only, with `--search`; exit 0, 405 s. **Verdict: BLOCK,** 3 blockers, 3 should-fix, 1 nice, 1 needs-verification (the implementation's evidence). Of the r2 re-review's 11 findings, 6 closed, 5 partial, none open. Reading (c) of governance heads: definition, algorithm and proof consistent.
- **Claude's check:**

| # | Class | Holds? | Evidence and answer |
|---|---|---|---|
| B1 | Blocker | Yes, verified | The host sees frames, never the CLI's method or target. Answered by the genesis rule (r4, Q-P4b-7). |
| B2 | Blocker | Holds, **downgraded** | The interleaving needs a process of the same OS user flipping a link twice inside one `init`; S2 §1.2 (Q6) trusts every such process, which can read the device key anyway. Recorded as a residual; the test's "nothing written" corrected, since an open may rewrite redb's header (S1 §1, erratum after D52). The owner can overrule. |
| B3 | Blocker | Yes, verified | S2 §6.2's `.cut-<k>` holds no grant list; a re-plan from `tip` can differ. Answered by status first and the grant list in the record. |
| S (presenter) | Should-fix | Yes, inferred | Answered in "Not in P4b", P7. |
| S (`ActorId`) | Should-fix | Yes, inferred | Answered in step 3. |
| S ((c), V2) | Should-fix | Yes, verified | `store/engine.rs` wakes parked ops on arrival (B5 §A.7). Answered. |
| N | Nice | Yes | Answered. |

**Process.** Third round with blockers, after the last verify-only round the convergence rule offers. No further spec round is proposed: r4 goes to the owner (Q-P4b-7, and B2's downgrade), then to the implementation, whose Opus review checks the code against r4.

### Last re-review (verbatim, in Chinese)

BLOCK

#### r2 逐项关闭情况

审查基线为 `98c110936`，对照 `cc571dfef`。表中行号均指 `98c110936:docs/work/2-p4b.md`。`CLOSED` 表示规范层面的修复成立。

| ID | CLOSED / PARTIAL / OPEN | round-3 line | 证据 |
|---|---|---|---|
| B1 | PARTIAL | 114、124–128、420、490 | 本地空库门槛和双配置交错已写清。P6/P7 声明了统一入口，但 S2 §1.4、§4.3、§6 的现有输入无法让 host 识别未结算的首请求。§490 的勘误清单也漏列了这次路由变更。 |
| B2 | PARTIAL | 140、312、344 | 打开后复查可捕获持续存在的路径替换。`store/lifecycle.rs:55–58,94–101` 仍按路径打开数据库，前后两次 `realpath` 相等无法证明句柄属于所校验的实例。 |
| B3 | PARTIAL | 238–244、331 | 完整冻结批次可以原样续跑，后继也须等匹配的 `committed`。S2 §1.8、§6.2 允许合法状态只剩 `.cut-<k>`，该文件缺少确定重建所需的批次输入。 |
| S1 | PARTIAL | 203–223、324、350–352、429–432 | 闭包、极大性边集、覆盖证明和旧 cut 候选来源已对齐。B5 §A.7 的唤醒规则仍给“只有根能扩大”一个反例，测试也应明确断言 V2 在默认 `tip` 下撤销成功。 |
| S2 | CLOSED | 132、162、314 | 每次运行都同步配置目录的父目录，失败时零发送，并补齐 kill 边界。`apps/deve/src/key_file.rs:105–130` 确认创建私有目录和同步目录自身是不同操作，符合 `2-p4.md` §A.2 和 S2 §1.8 的持久化要求。 [Linux `fsync(2)`](https://man7.org/linux/man-pages/man2/fsync.2.html#DESCRIPTION) |
| S3 | PARTIAL | 135、143、154、317 | 延迟到完整验签后才报告标识，关闭了损坏记录冒充恢复依据的路径。`root_file.rs:162–169,186–228` 支撑 adopt 的可信 pin 校验。恢复指引仍可能把已验签、从未准入的 `ActorId` 当作账本中现有的 owner。 |
| S4 | CLOSED | 144、148、313、345 | A 有冻结记录、状态 `unknown`、账本非空的测试直接覆盖第二道门槛。零发布已限定为 `init.request`，非空可仅来自 `requests` 中的拒绝回执或 claim。`store/disk.rs:30–35`、`store/settlement.rs:133–161` 支撑这一状态。 |
| S5 | CLOSED | 146、261、320 | P7 必须提供可跳过的演练，P4b 覆盖 `Shown`、`Verified` 和拒绝，符合 `2.md` Q5。`paper_card.rs:70–95` 校验卡片自身，演练再比对独立可信的 pin 和 descriptor。新增通用重放路径的展示顺序另见下文。 |
| S6 | CLOSED | 284–287、406–407 | 允许锁文件增加一条直接依赖边，并保存 wasm 前后依赖树。`Cargo.lock:469–471,1601–1609` 确认旧模型包没有依赖，目标版本已锁定。实际构建和测量待验收。 [Cargo `--locked`](https://doc.rust-lang.org/stable/cargo/commands/cargo-tree.html#manifest-options) · [RustCrypto `sha2` 0.10.9 清单](https://github.com/RustCrypto/hashes/blob/sha2-v0.10.9/sha2/Cargo.toml) |
| S7 | CLOSED | 175–177 | 恢复建议承认仅含 `meta` 的备份可以存在，并把删除记录限定为有独立证据证明从未发送。提交后丢回执和发送前丢库不再被当成可由剩余文件区分的状态，符合 S2 §1.7–§1.8。 |
| N1 | CLOSED | 53–55、61、298 | 单消息带帧，multipart 带规范请求字节，`KeyStore` 接收裸消息并加一次标签。与 S2 §1.2、§1.4、§4.3 及 `device.rs:28–34,121–126` 一致。从提交中的 L0 帧独立重编码，E1–E4 字节及摘要均 **4/4** 匹配。S1 的 99 字节正文只在加一次标签后验签通过，裸正文、双标签和 `TAG_OP_SIG` 均拒绝。 |

#### 发现

- **BLOCKER | B1 的 r3 修复缺少 host 可验证的首请求分类** — `docs/work/2-p4b.md:126,420,490`。**契约** `docs/work/2.md` P4，`docs/work/2-s2.md` §1.4–§1.5、§1.7–§1.8、§4.3、§6。A 的首请求落盘但未发送，B 先提交。A 的日志 `method` 和 `target` 只存在于 CLI 文件中。若 A 的原四元组和帧进入普通 `entry.submit` 或 `write.finish`，host 收到的输入与合法的空 cut `grant` 无法区分。`store/settlement.rs:42–58,81–101` 对新请求键会进入普通结算，B5 §B.1–§B.4 允许该无父项的根授权，于是第二份首授权仍可提交。仅测试正确路由的 CLI 会漏掉这条路径。**最小修复** 在 S2 勘误中定义重启后仍可验证、绑定原四元组的首请求分类，规定普通入口缺少该分类时如何拒绝已登记的首请求。保留 `RequestConflict` 和匹配终态查找的优先级，在同一个 writer 操作中对 `unknown` 检查空库。用 A 的原请求分别验证普通提交和 multipart 均不能绕过门槛。冻结请求和 Op v1 字节可以保持原样。

- **BLOCKER | B2 的两次路径采样仍可放行错误句柄** — `docs/work/2-p4b.md:140,312`，`crates/deve-ledger/src/store/lifecycle.rs:55–58,94–101,166–168`。**契约** `docs/work/2-s1.md` §1，`docs/work/2-s2.md` §1.1、§1.7 规则 3、§1.8。S2 允许通过符号链接访问实例。预检时链接 `L` 指向 A，`Store::open(L)` 解析时指向同 `RepoId` 的空库 B，打开后复查前再将链接指回 A。两个库目录都没有被重命名，符合 r3 写下的前提。复查看到 A，句柄仍指向 B，`unknown` 和空库检查遂可放行错误实例。此外，S1 §1 的 D52 勘误明确允许打开时改写 redb 头，当前代码在提高限额时也会写库，事后拒绝无法兑现 §312 的零写入。**最小修复** 将预期实例校验放进打开流程，用已校验的目录描述符相对打开锁和库文件，再将同一文件描述符交给 redb。在可写打开或修复前拒绝实例不符。补测链接恢复原指向的交错。 [Linux `realpath(3)`](https://man7.org/linux/man-pages/man3/realpath.3.html#DESCRIPTION) · [Linux `openat()` 的目录描述符语义](https://man7.org/linux/man-pages/man2/open.2.html#NOTES) · [redb 5.0.0 锁与恢复设计](https://github.com/cberner/redb/blob/v5.0.0/docs/design.md#exclusive-writer)

- **BLOCKER | B3 的无帧分支误判发送历史，也缺少原批次输入** — `docs/work/2-p4b.md:238–244,331`。**契约** `docs/work/2-s2.md` §1.7 规则 2–3、§1.8 的 dequeue、§6.2 的批次续跑。第一种合法状态是批次已提交，`.req` 已按 dequeue 移除，进程在清理 `.cut-<k>` 前被杀。此时缺少帧，§243 却推定从未发送。第二种是在 `.cut-<k>` 发布后、`.req` 发布前被杀，随后另一条按 grant 的撤销改变了 `tip` 上的可撤销集合。S2 的 sidecar 只存 ID、摘要和首尾，按新 `tip` 重做可能跳过原批次已选的 grant 或选入后继 grant，遂将合法恢复判为 `JournalCorrupt`，让设备停在部分撤销状态。**最小修复** 先按原四元组查状态，用匹配的终态判定进度。仍需结算时，从第一份权威批次记录恢复原规范字节，即使 `.req` 尚未发布或已经出队。将 `tip` 重规划限于未冻结批次。补齐两个断点，并覆盖冻结后外部撤销同一 grant 的交错。Ed25519 的确定性以相同密钥和消息为前提。 [RFC 8032 §5.1.6、§8.2](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1.6)

- **SHOULD_FIX | 拒绝或尚未展示纸卡的请求可能进入通用恢复** — `docs/work/2-p4b.md:126,146,261,420–421`。**契约** `docs/work/2.md` Q5、P4 的纸卡要求，`docs/work/2-s2.md` §1.8。若 P7 先发布可重放的 `.req`，再等待 presenter，进程被杀或 presenter 拒绝后，下一个写命令可接手孤儿条目。空库门槛会允许它提交，业主却尚未完成展示确认。**最小修复** 明确只有 `Shown` 或 `Verified` 后才发布可自动重放的 journal 项。在展示前 和拒绝后触发通用恢复，均断言零发送。

- **SHOULD_FIX | 换 key 指引可能把未准入的 actor 当成现有 owner** — `docs/work/2-p4b.md:103,135,145,313,317`。**契约** `docs/work/2.md` P4 的机器恢复，`docs/work/2-s2.md` §1.2、§1.5。A 的记录完整、验签成功，B 在同一库先提交自己的 owner。随后设备 key 丢失，按 §135 的指引 adopt 后用 A 的 `ActorId` 授权，会让新设备绑定到另一个 actor，割裂原 owner 的历史归属。签名只能确认冻结请求的内容。**最小修复** 仅在原请求有匹配的 `committed` 时将其 actor 作为现有 owner 推荐。`unknown` 时从恢复后的账本确认 actor，歧义交给业主决定。把 §103 的永久标记描述为冻结尝试，成功以匹配回执为准。

- **SHOULD_FIX | 治理头的稳定性表述漏掉准入变化，V2 缺默认撤销断言** — `docs/work/2-p4b.md:209,214–215,324,333,432`。**契约** `docs/work/1b-b5.md` §A.7、§B.3–§B.4，`docs/work/2-s2.md` §6.2。两个并发根 grant `r1`、`r2` 都依赖由 `g` 授权的设备 Anchor `d`。先交付 `r1`、`r2`，两者暂存，`tip` 的 (c) 头为 `{g}`。补交 `d` 后，`store/engine.rs:123–136,231–272` 会唤醒两个根 grant，头变成 `{r1,r2}`。设备没有签出根操作，但它提交的操作可使已有根签名进入准入集合。另，§333 的较早 `F` 用例在三种读法下都能通过，不能替代 V2 在默认 `tip` 下的撤销验收。**最小修复** 将稳定性限定为**已准入根操作集合不变**，并在 V2 断言默认 `tip` 的精确头 `{g}`、生成的 `parents` 与结算成功。保留较早 `F` 用例。

- **NICE_TO_HAVE | V1 支持具体的宽度比较** — `docs/work/2-p4b.md:213,429–432`。**契约** `docs/work/2-s2.md` §6.2 要求覆盖 cut 中每个 grant。若两条并发根撤销都以同一 grant `g` 为 parent，(c) 会保留两个头，任取其一已能证明 `g` 在下一条撤销的过去中。把 “never wider than needed” 改为 V1 实际证明的结论，即通过 `auth_deps` 已被另一根操作覆盖的根操作会被去掉。

- **NEEDS_VERIFICATION | 实现验收仍无回执** — `docs/work/2-p4b.md:276–288,300–355,357–401,492`。**契约** `docs/work/2.md` P4，`docs/work/2-s2.md` §1.11。静态检查和向量复算无法观察实际的目录同步、库打开副作用或断点恢复。最小验收证据是绑定实现提交的 gates、真实进程断点和负控回执，以及 wasm 依赖树、大小和 RSS 记录。

#### 治理头 (c) 一致性

**选定定义、算法和覆盖证明一致。** §203、§209、§429 明确选定 (c)。`C(F)` 始终沿 `parents ∪ auth_deps` 取闭包，(c) 只在其中的已准入 `Grant`、`Revocation` 间取 ledger order 的极大元。`store/engine.rs:333–350` 确认 `tip` 的两个候选索引在准入时投影，`store/probes.rs:60–85` 确认 ledger past 使用两类边。证明已覆盖 grant 本身就是极大元的情况。后继撤销通过 parent 链继承覆盖。

**V1 和 V2 合起来可区分三种读法。** 独立图计算得到 V1 的 (a)/(c) 为 `{b}`，(b) 为 `{a,b}`。V2 的头数分别为 32,763、32,763、1。按 S2 §6.2 的夹具形状，首撤销体分别为 1,048,590、1,048,590、206 字节。§215 的显式 cut 说明成立，设备 Anchor 可以把已存在的并发根操作带入该 cut。生产测试的负控可直接把 (c) 的极大性误改成只走 `parents`，用 V1 捕获。未发现把 (a) 或 (b) 列为选定读法的段落。需要修正的是上述 `tip` 稳定性措辞和 V2 默认撤销验收。

#### 未覆盖

未修改文件。未重开 r1 或未受 r3 影响的条款，也未评价业主选择 (c) 的取舍。未运行 Cargo gates、真实 redb 多进程故障注入、断电实验、P6/P7 端到端恢复、真实密钥或纸卡演练、wasm 构建及资源测量。路径和批次反例来自提交代码与规范的逐步推演，治理头结果来自独立图计算。
