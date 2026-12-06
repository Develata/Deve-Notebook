# P4b spec: reviews of r1 (2026-12-06 to 2026-12-07)

- **Under review:** `docs/work/2-p4b.md` r1 at `c9ee17d4d`.
- **Independent review:** `codex-reviewer`, `gpt-6.2-astra`, reasoning effort max, read-only, without `--search` (its output carries citation markers, so search may have been on; not verified); exit 0, 6,719 s, over a 32-file bundle. **Verdict: BLOCK,** 4 blockers, 11 should-fix, 1 needs-verification.
- **Same-model check:** a fresh Opus subagent, adversarial, on the parts Codex designed in the study (`init`'s files and steps, the identity reads, the entries). It is not an independent review (same family as the author). **Verdict: BLOCK,** 1 blocker, 11 should-fix or owner points, 4 nice-to-have.
- **Claude's check:** every finding was checked against the code and the governing docs before r2. Each holds; the evidence class is given (verified in code or contract, or inferred). Codex 16 is an owner decision, not a defect.
- **What r2 changed:** each finding is answered in r2's "Changes in r2" table.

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
