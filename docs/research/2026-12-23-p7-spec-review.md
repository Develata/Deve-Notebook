# Review of the P7 spec

Two rounds by the Antigravity CLI (`gemini-helium-high`, read-only, D94) on [`docs/work/2-p7.md`](../work/2-p7.md), 2026-12-23. The reviewer had the draft, the signed contracts, r5's text of the recovery of a rejected first genesis and the code, and no verdict of the author. It could read files and nothing else: no build, no test, no `git`.

| Round | On | Scope | Result |
|---|---|---|---|
| 1 | `df3aed896` | The whole draft | 3 blockers, 6 should-fix, 9 nice-to-have, 3 to verify |
| 2 | `c260156d5` | Only the fixes of the three blockers | **Blocked:** B2 and B3 closed, B1 open; 3 new blockers, all in B1's fix, 6 should-fix, 1 nice-to-have |
| — | the commit after `6c853f157` | O6 and what follows from it | **Not reviewed** |

## What became of round 1

Each finding was checked against the files before it was taken.

| Finding | Checked | Change |
|---|---|---|
| **B1.** `init` can fail over its own request when another process settles it while the card is shown; the seam published an entry that is already there; recovery ran before `init`'s own checks | True. `init.rs` checks that the store is empty after the card and does not ask for the request's status again. The other two were gaps of the text. | Recovery runs in the wrapped opener, after P4b's checks. `settle` takes an entry that is there. `init` asks for the status once more after the card. |
| **B2.** `--recover-rejected` on an empty configuration would create a key, a root file and a pin before it answers `InitNoRecord` | True: the draft put the check after `init`'s own steps, which create them | Reading the chain is step 1, before anything that can create |
| **B3.** Printing before the unlink contradicts a single `--json` line when several entries are settled; the hand-over in `--recover-rejected` says nothing of output and notes | True | A `settled` line for each receipt, before its entry goes. The hand-over prints, publishes no note, and stops with exit 3 if it fails. |
| **S1.** The state root's check mixes P4's and P6's | True: P4's accepts any mode without group and other bits, and an ACL entry that lets nobody in | The text now states P4's check, which `device/` and `unlock.lock` use already. The stricter one stays with `run/`. |
| **S2.** `cli_state_root` is false for `run/` and `unlock.lock`, and part 1 creates nothing | True | The row is reworded and moved to part 4 |
| **S3.** A command without a target has no completion note; `--new-action` is not defined | True | `input` holds the argument that names the action, so S2's rule applies unchanged. The flag is defined with the commands. |
| **S4.** `view.get` for a draft under the journal lock; `grant`'s draft missing | True: `entries.rs` returns a draft for all three | Both stated |
| **S5.** Codes, exit codes and the part of `cli_local_refusals` | True, all five | `PeerMismatch`, `HostIo` and `EntryNotFound` added; `KeyFileIo` for `device/`; the form of an entry's ID; the exit codes of the `request` commands; the row's text names only what part 6 has |
| **S6.** Six wrong names, types and counts | True, all six | Corrected. A path is stored in one spelling, which is now part of O7. |
| **Nice to have 1 to 9** | True | Taken. For 4, the abandoned batch follows P4b's rule for a record without frames. For 5, one observation row. 6, no card before `InitLedgerNotEmpty`, went out again after round 2 (N2). |
| **To verify 1** | The commits exist; `main` is `6703390e1`; P6 parts 8 and 9 and D89 are not on it | None |
| **To verify 2** | True: the refusals are plain `io::Error`s today | Part 6 gives them a variant |
| **To verify 3** | What the reviewer did not cover | None |

After round 1 the orchestrating session, which read the draft too, asked for three changes: part 0 split so that the journal can start early (O1), the reason and size of `undo`'s default base (O3), and the owner's items in two groups. They are in the text of round 2, and round 2 did not review them.

## Round 2: blocked, then answered by removal

B2 and B3 are closed with remarks. **B1 stayed open,** with three new blockers in its fix. By the rule for this item, a second round with blockers ends the loop. The findings were checked, and a first repair was written down at `6c853f157` and not applied.

**The orchestrating session then named the cause:** `init`'s first request was stored twice, in `init.request` and again as a journal entry. It asked for the second copy to go. The spec now does that (O6): `init` does not use the journal, and the recovery of a rejected genesis has no hand-over. **Nobody has reviewed this change.** A third round needs the owner's word.

| Finding | Checked | Answer |
|---|---|---|
| **N1, blocker.** Recovery in `Opener::open` also runs for `init --adopt`, for the probe behind `InitDeviceChanged`, and before the second check of the store's path | True for the first two: `open_store` serves all of them (`init.rs`), and adopt neither signs nor sends (S2 errata, Q-P4b-6). The third is weaker than stated: an entry of another instance is `JournalInstanceMismatch` and is not sent. | Removed. `init` runs no recovery. For the other writes it is a step of the command, and opening a store resends nothing. |
| **N2, blocker.** "No second card for nothing" needs to know which entry is this configuration's, and the opener is not told | True: `Opener::open` takes a path and a pin | Removed with that rule. `init` behaves as P4b has it: the card is shown while the request is not committed. |
| **N3, blocker.** A damaged journal entry would be answered as `InitRecordCorrupt` | True: `finish_first` maps `SubmitError::JournalCorrupt` to it | Removed. `init` has no journal entry. |
| **N4.** What `Journaled::status` does with a held entry, a note and a closed output | True, a gap | Moot for `init`. For the batches: without the entry's lock it only answers, it publishes no note, and a failed print is exit 3. |
| **N5.** `--recover-rejected` can publish a missing `repo.descriptor` and then refuse | True | Its checks only read; a missing descriptor is derived in memory |
| **N6.** On a configuration that does not exist it creates the directory and `.init.lock` | True | No directory: `InitNoRecord` at once |
| **N7.** The last line repeats receipts that `settled` lines gave | True | `result.entries` holds IDs and states only |
| **N8.** The hand-over without a note is not in the errata list, and `init`'s own note is ambiguous after `request resend` | True | Removed. There is no hand-over, and `init` has no notes. |
| **N9.** The hand-over takes an entry without comparing it with the record | True, a gap | Removed. For the batches, a taken entry passes all of *take*'s checks and the digest is compared. |
| **N10.** Four wordings | True | Three taken: a receipt goes to standard output, a failed print is exit 3 for every `request` command, and a line holds the receipt's inline part. The fourth, `InitNoRecord` before the check of the configuration's place, is left: it changes nothing on disk. |

The changes of round 1 to B1 and to the hand-over half of B3 are gone with the second copy. What stays of B1 is the second status after the card, for a request that a killed `init` had already sent.

**Dropped as well:** `request abandon --unknown`. Its main reason was the entry of an `init` that had lost to another configuration, which no longer exists. The cases left need two rare things together, or a defect ("Not in P7"). D51 stays as it is.

Headings in the reports are one level lower than in the originals; nothing else is changed.

## Round 1, verbatim

**结论：BLOCK — 3 项 BLOCKER、6 项 SHOULD_FIX、9 项 NICE_TO_HAVE、3 项 NEEDS_VERIFICATION。**

本次为纯只读对抗审查（未修改任何文件）。重点发现是：`init` 复用 `Journaled<S>` 时存在真实失败路径、`init --recover-rejected` 的步骤顺序会在空目录中先创建密钥/配置再报 `InitNoRecord`，以及 `O5`（先输出再 unlink）与 `--json` 单行 outcome 及 `init --recover-rejected` 的 `dequeue` 交接之间存在契约冲突。

---

### BLOCKER

#### B1 — `Journaled<S>::settle` 与 `init.rs:524` 存在并发/重跑失败路径，与“init 不需要除链以外的改动”矛盾
- **位置与证据：**
  - `docs/work/2-p7.md:67,360,645`
  - `apps/deve/src/init.rs:473-480,505-531`
  - `apps/deve/src/entries/batch.rs:197-220,287-300`
  - `docs/work/2-s2.md` §1.8（Publish："publish it under its final name without replacing anything"）
- **失败机制：**
  1. **卡片等待期间被并发恢复提交（`init.rs:505-526`）：**
     1. 首次 `init` 在卡片返回后发布了 `Q₀.req`，在收到回执前进程被杀。
     2. 第二次 `init` 获取 `.init.lock`，在 line 473 调 `store.status()` 得到 `Unknown`，随后进入 `presenter(card)`（line 505；此时不持有 recovery lock 或 journal lock）。
     3. 并发进程（如 `deve request resend` 或 `deve doc create`）不持有 `.init.lock`，在 step 3 恢复 `Q₀.req` 并成功 **提交 `Q₀`**。
     4. 用户完成卡片提示，line 505 返回后执行 line 524：`if !store.empty()? { return Err(InitError::InitLedgerNotEmpty); }`。此时账本已由 `Q₀` 自己初始化，却错误返回 `InitLedgerNotEmpty` 而非 `Initialized::Created`。
  2. **已有 `.req` 时 `Journaled<S>::settle` 不能盲调 `publish`：**
     - 在 `init` 重跑或 `revoke device --batch` 续跑（`entries/batch.rs:206-220,295-300`）时，若 `Q₀.req` / `Qₖ.req` 已在 `journal/` 中（例如上次 publish 后、发送前被杀，或 `status` 返回 `Unknown`），`Journaled<S>::settle` 若按第 67 行语义先 `publish`，会因目标名已存在而失败。
  3. **`init` 的 step 3 抢跑在 `init.rs` 检查之前：**
     - 第 360 行要求重跑先按写入 step 3 结算自己的孤儿条目；但若 store 丢失（`StoreMissing` → 应为 `LedgerLost`）或 `init.request` 损坏（`InitRecordCorrupt`），通用 step 3 会先于 `init.rs:254,342` 触发，导致错误码不一致或在记录损坏时先发出了请求。
- **影响：** `cli_init_resume`、`cli_revoke_batch_resume` 与并发场景下会误报 `InitLedgerNotEmpty`、`AlreadyExists` 或错误的错误码；`2-p7.md:645` 的推断不成立。
- **最小修复：**
  - 明确 `Journaled<S>::settle` 在 `journal/` 已有匹配 `.req`（校验四元组与字节）时走 `take` + 重发，而非 `publish`。
  - 在 `init.rs:524` 卡片返回后若 `!store.empty()?`，先 re-check `store.status()`（或直接交由 writer row 4a 返回匹配回执，仅对非匹配/`Unknown` 报 `InitLedgerNotEmpty`），并从 `2-p7.md:645` 删除“needs no change beyond the chain”。
  - 规定 `init` 对自己孤儿条目的恢复发生在 `init.rs` 完成记录/实例检查与 `StoreMissing -> LedgerLost` 映射之后。

#### B2 — `init --recover-rejected` 步骤 1 在空目录中会先生成根密钥、设备密钥和配置文件，再报 `InitNoRecord`
- **位置与证据：**
  - `docs/work/2-p7.md:396`
  - `apps/deve/src/init.rs:342-376`
  - `docs/research/2026-12-15-p5-spec-r5-codex-rereview.md:235`（"恢复动作必须在普通 `init` 的无记录创建路径之前分流"）
- **失败机制：**
  1. 在空配置目录（无 `init.request`，无 `init.recovery.*`）执行 `deve init --recover-rejected --root /path/root`。
  2. 按 `2-p7.md:396`，步骤 1 依普通 `init` 的顺序执行：结构检查 → 设备密钥 → 根文件 → `repo.pin` 和 `repo.descriptor` → 每条记录的完整校验 → store，最后写“With no record at all: `InitNoRecord`”。
  3. 按 `init.rs:358-376`，当 `record.is_none()` 时，`DeviceKey::open_or_create`、`root_file::open_or_create_for_init`、`publish("repo.pin")` 与 `publish("repo.descriptor")` 都会直接**创建**文件，直到之后才可能返回 `InitNoRecord`。
  4. 此外，若 `init.request` 不存在但 `init.recovery.1` 存在，必须在 `InitNoRecord` 之前返回 `InitRecordCorrupt`。
- **影响：** 一次应只读报错的 `init --recover-rejected` 会在空目录创建全新的根密钥、设备密钥、`repo.pin` 与 `repo.descriptor`，违反 `r5` 审查要求及本地拒绝不改状态的承诺。
- **最小修复：** 在 `2-p7.md:396` 明确：读取链结构后立即分流——存在无 `init.request` 的 `init.recovery.*` 或任何非法名/断链返回 `InitRecordCorrupt`；完全无记录时立即返回 `InitNoRecord`，不得调用 `open_or_create`、不得生成根文件、不得写入 `repo.pin`/`repo.descriptor`。

#### B3 — `O5`（“先打印再 unlink”）与 `--json` 单行 outcome 契约、以及 `init --recover-rejected` 步骤 4/5 交接存在冲突
- **位置与证据：**
  - `docs/work/2-p7.md:160-163,176,231-239,371-372,399-401`
  - `docs/work/2-s2.md` §1.8（Completion note："outside recovery before a write, that is, in `request resend`, `request list --status` or `abandon`, publish a completion note"）
- **失败机制：**
  1. **多条目 `--json` 无法同时满足 `O5` 与单 outcome 行：**
     - `2-p7.md:160-163` 规定只有分页读取在最终 outcome 行之前打印 `{"page": ...}`，其余命令通常只有最后一行 outcome（`request resend`/`request list` 的 `result.entries` 在 lines 371-372，写前恢复的 `recovered` 在 line 176）。
     - 若对两条孤儿条目 `E1`、`E2` 逐条执行 `O5`（先打印并 flush 再 unlink），就会在最终 outcome 行前输出未定义的中间 JSON 行；若缓冲到末尾再打印，`E1` 在输出前就被 unlink，直接违反 `O5`（标准输出关闭时 `E1` 已从日志消失）。
  2. **`init --recover-rejected` 步骤 4 的 `dequeue` 未规定输出与 `.done` 便条语义：**
     - 步骤 4 调用“S2's one procedure”先于步骤 5 的 `repo.status`（`InitLedgerNotEmpty`），未说明：(i) 若 stdout 已关闭，`O5` 是否让 `init --recover-rejected` 以 exit 3 失败且不推进恢复链；(ii) 若按 S2 §1.8 在非写前恢复路径发布 `.done` 便条，因为所有 `init` 记录共享 `method = "init"` 且 `target = (0x04, device_key)`（`2-p7.md:278`），该 `Q₀.done` 会在随后执行 `deve init`（发送 `Q₁`）时被消费并打印旧拒绝回执；(iii) 在 `Q₀` 已拒绝且另一配置已初始化账本时，步骤 4 会在步骤 5 返回 `InitLedgerNotEmpty` 之前把 `Q₀.req` 出队（结果虽不危险，但步骤 4 的副作用与输出契约未说明）。
- **影响：** 实现者在 `request resend --all --json`、`request list --status --json`、`doc create --json` 多条目恢复与 `init --recover-rejected` 上会做出互不兼容的行为。
- **最小修复：**
  - 为 `O5` 明确：多条目结算在 `--json` 下于每条条目 unlink 前输出一条 `{"entry": ...}`（或 `{"recovered": ...}`）行并 flush，最后一行仍是 summary outcome。
  - 在 `init --recover-rejected` 步骤 4 明确：是否发布 `.done` 便条（建议不发，因为是 `init` 自身交接，或规定 `init` 便条按 `request_id` 而非仅 `(method, target)` 匹配）、stdout 关闭时的 exit 3 行为，以及是否把步骤 5 的 `repo.status` 与步骤 4 的关系写清楚（尤其 `Q₀` 已 `rejected` 且账本已初始化时）。

---

### SHOULD_FIX

#### S1 — 状态根目录权限检查把 P4 §A.3 与 P6 `endpoint::dir::validate` 混为一谈
- **位置与证据：** `docs/work/2-p7.md:88`；`apps/deve/src/key_file.rs:131-143`；`apps/deve/src/endpoint/dir.rs:135-145`；`apps/deve/src/acl.rs:205-250`；`docs/work/2-p6.md:107`。
- **失败机制：** `2-p7.md:88` 称“owned by the user, mode exactly 0700, no ACL entry, by P4 §A.3's checks”。实际上 `key_file::Directory::open_private`（P4 §A.3）只检查 `mode & 0o077 != 0` 与 `acl::allows_others`，会接受 `0500`/`0600`、deny/本人 ACL 项，以及 Linux 上不授权他人的 `system.posix_acl_default`。只有 P6 的 `endpoint::dir::validate` 才检查 `mode & 0o7777 != 0o700` 与 `acl::has_entries`。
- **影响：** 若按字面复用 `open_private`，`0700` 与“无 ACL 项”承诺失效（`cli_state_insecure` 漏检）；若改用 `has_entries` 检查默认 `~/.deve`，需与 `unlock.rs:25` 的行为对齐。
- **最小修复：** 在 `2-p7.md:88` 改正引用为 P6 的 `mode == 0o700` + `acl::has_entries`（与 `endpoint::dir::validate` 一致），并说明 `unlock.rs` 复用同一检查或保持 P4 §A.3 差异。

#### S2 — `cli_state_root` 的措辞与 `O2`/`D47` 及 Part 1 的实际能力矛盾
- **位置与证据：** `docs/work/2-p7.md:79-81,90,464,492`；`apps/deve/src/unlock.rs:25`。
- **失败机制：** 仅传 `--state-dir` 时，`run/` 仍在 `~/.deve/run/`（O2），`unlock.lock` 仍在 `~/.deve/unlock.lock`（D47）。因此 `cli_state_root` 写“the CLI's files are all under that root”不成立。并且 Part 1 只包含 `repo status`、`host`、`recover`，而第 90 行规定所有读取不在状态根下创建任何文件，因此 Part 1 无法通过自身命令验证在 `--state-dir` 下创建 0700 目录与 0600 文件。
- **影响：** `cli_state_root` 在 Part 1 无法关闭，或在未传 `--runtime-dir` / 涉及解锁时必然失败。
- **最小修复：** 明确豁免 `run/`（随 `--runtime-dir`）与 `unlock.lock`（D47 永不移动），并将需要创建目录/文件的断言移到 Part 4（或说明 Part 1 的测试如何触发状态根创建）。

#### S3 — `O6` 漏掉了无目标命令的 `.done` 便条消费规则，且 `--new-action` 未在命令章节定义
- **位置与证据：** `docs/work/2-p7.md:248,277,505`；`docs/work/2-s2.md` §1.8（Completion note）。
- **失败机制：** `anchor.create`、`undo.intent`、`redo.ops` 的 `target` 和 `input` 均为 `None`。S2 §1.8 规定 `.done` 便条仅由“相同 `method` 且相同 `target` 或 `input`”的重跑消费。`O6` 只把 re-run guard 放宽到“相同 `method`”，未说明 `.done` 便条是否也按相同 `method` 消费。若不消费，丢回包后被 `request list --status` 出队的 `anchor.create` 便条永不消失，用户重跑会静默创建第二个锚点；若消费，应明确写出。此外，`--new-action` 只出现在 `cli_journal_rerun_guard`（line 505），命令章节未定义该参数及适用命令。
- **影响：** 无目标命令的丢回包恢复语义存在空白，CLI 参数表不完整。
- **最小修复：** 在 `O6` 补齐无目标命令的 `.done` 消费规则，并在“The commands”定义 `--new-action`。

#### S4 — 位置草稿读取 `view.get` 的锁边界未明确，且 `grant` 的 G9 草稿被遗漏
- **位置与证据：** `docs/work/2-p7.md:236,308,312,316`；`apps/deve/src/entries.rs:34,124-126`。
- **失败机制：** `2-p7.md:308` 规定草稿通过“journal's publish under the journal lock”写入，而 `312` 规定位置草稿需调用 `view.get` 读取 `old` 文本。若在持 `journal/.lock` 期间发起网络调用，会导致跨进程锁等待网络甚至等待故障主机停止（同时当 `base.len() > 64` 时还需先 `frontier.begin` 注册）。另外 `entries.rs:124-126` 对 `grant` 同样返回 `EntryError::BaseNotRepresentable(Box<Draft>)`，而 `2-p7.md:316` 只写了 revocation。
- **影响：** 可能导致持 `journal/.lock` 阻塞 IPC，或遗漏 `grant` 被 G9 拒绝时的草稿落盘。
- **最小修复：** 明确 `view.get`（以及必要时的 `frontier.begin`）必须在获取 `journal/.lock` **之前**完成；并把 line 316 扩展到所有返回 `EntryError::BaseNotRepresentable(Box<Draft>)` 的 owner 操作（`grant`、`revoke grant`、`revoke device`）。

#### S5 — 错误码覆盖、退出码与矩阵归属存在多处缺口/重叠
- **位置与证据：** `docs/work/2-p7.md:202,300-301,435-455,524`；`apps/deve/src/cli.rs:208-221`；`docs/work/2-s2.md` §8。
- **具体问题：**
  1. `launch::StartError::Final(FinalError::{Peer, Version, Capability, Repository})` 与 `launch::StartError::Io` 在 `O13` 和 S2 §8 中均无稳定 code（`cli.rs:208-221` 目前输出 `"host rejected: ..."`）。
  2. `device/` 位于状态根下，设备密钥的普通 I/O 错误同时命中 S2 §8 的 `KeyFileIo` 和 `O13` 的 `StateIo`。
  3. `request resend ID` 与 `request abandon ID` 只写 `ID`，但条目实际由 `(creating_key, request_id)` 唯一标识；未定义语法（`<key>-<id>` 还是 `<id>`）及跨 key 同 `request_id` 的歧义处理。
  4. `request abandon` 处理终局 `rejected` 回执时的退出码（`0` 还是 `1`）以及 `request list` 存在 `corrupt` 条目时的退出码（`0` 还是 `1`）未定义。
  5. `cli_local_refusals` 归属 Part 6（`2-p7.md:524`），却宣称覆盖 `O13` 的所有族——包含直到 **Part 7** 才实现的 `InitNoRecord` 与 `InitNotRejected`。
- **最小修复：** 在 `O13` 补齐 `launch::StartError::Final`/`Io` 的映射并明确 `device/` 归 `KeyFileIo`；规定 `request resend/abandon` 的条目 ID 格式与歧义报错；补齐 `abandon`/`list` 退出码；将 `InitNoRecord`/`InitNotRejected` 从 Part 6 的 `cli_local_refusals` 拆到 Part 7（或把 `cli_local_refusals` 放到 Part 7）。

#### S6 — 多处源码事实与 S2 §1.11 对照表不准确
- **位置与证据：**
  1. `docs/work/2-p7.md:65` 称 `splices` 在 `deve-model::json`；实际位于 `crates/deve-model/src/wire/command.rs:85`（`deve-model::wire`）。
  2. `docs/work/2-p7.md:206` 称 `CommandV1::fields`；实际为 `crates/deve-model/src/request/bounds.rs:85` 的 `Command::fields`。
  3. `docs/work/2-p7.md:264` 将 `<hex>.cut-<k>` 的 `start` 编码为 `list<bytes[32]>`；实际 `apps/deve/src/entries/batch.rs:29` 为 `Option<OpId>`，应使用 `option<bytes[32]>` 以排除非法的多元素编码。
  4. `docs/work/2-p7.md:559` 写“Recovery before a write, six cases”；实际 `docs/work/2-s2.md` §1.11 只有 **5** 条。
  5. S2 §1.11 的独立测试项“a failed check under `abandon` removes the entry without releasing its lock in between”未单独列入 `2-p7.md:544-562` 的对照表；`cli_journal_completion_note` 在 Part 4，无法覆盖 S2 §1.11 要求的 "`init` in between"（`init` 在 Part 6）；`cli_journal_foreign_entry`（line 511）的 outcome 未包含 S2 §1.11 的 "`JournalKeyUnavailable` with same method and target asks/needs confirmation"。
  6. `docs/work/2-p7.md:274-276` 中 `input` 只写 "the path" / "the whole path as given"，未说明 `--path` 与 `--path-encoded` 以及 `--trash` 如何区分或归一化（若不记录 `--trash`，`--trash --path /a` 会与 `--path /a` 冲突；若存原始字符串，`--path '/a b'` 与 `--path-encoded '/a%20b'` 无法匹配）。
- **最小修复：** 修正上述模块名/函数名/编码类型与条目计数，补齐 S2 §1.11 对照表中的漏项与跨 part 分工，并明确 `input` 对 `--trash` 与 `--path-encoded` 的表示规则。

---

### NICE_TO_HAVE

1. `docs/work/2-p7.md:125`：`doc create` / `dir create` 使用 `--parent-id`（无路径可解析）时未说明 base 来源（应与树命令 `--id` 一样写明取 `tree.resolve` 空路径 at `tip`）。
2. `docs/work/2-p7.md:337`：`checkout` 在 `frontier_ref` 过期时只对 `≤ 64` 个 heads 重发；若用户通过 `--at heads:...` 传入 65–524,287 个 heads，按 S2 §5.6（及 `identity_ipc.rs:429`）可直接用 `frontier.begin` 重新注册。
3. `docs/work/2-p7.md:326-328,500`：固定 `checkout --repository` 中 `{"doc": ...}` 的字段名；`cli_checkout_tree` 实际输出 `1 + |nodes|` 行（含首行 `{"version": ...}`）。
4. `docs/work/2-p7.md:361-365`：规定 `.cut-<k>` 编号缺口为 `JournalCorrupt`；说明 `request abandon` 删除了 `Qₖ.req` 但 `.cut-<k>` 仍在时的续跑行为；为 `cli_revoke_batch_resume` 明确补上 `.cut` 锁冲突（`RequestInFlight`）测试。
5. `docs/work/2-p7.md:41,646`：Part 8 承诺测量 `owner` 导致的二进制体积增量及 16 MiB 编辑的 CLI 峰值内存（K19），但 "New rows" 中没有对应 observation 行。
6. `docs/work/2-p7.md:360` 与 `apps/deve/src/init.rs:505-526`：若 step 3 已从宿主收到 `InitLedgerNotEmpty`，建议 `init` 直接报该错，避免重复展示纸卡后再在 line 524 失败。
7. `docs/work/2-p7.md:453`：注明复用 `NotInitialized` 对应的是 `apps/deve/src/entries.rs:51` 的 `EntryError::NoGovernanceHead`；并注明 `PinMismatch` 同时用于 store 的 `meta` pin（S2 §8）与本地 `--repo` 对 `repo.pin`。
8. `docs/work/2-p7.md:396-401`：明确 `init --recover-rejected` 遇到 `request.status` 返回 `RequestConflict` 时报 `InitNotRejected`，以及步骤 2/4 发现文件名匹配但损坏的 `Qₙ.req` 时报 `JournalCorrupt` 且不推进链。
9. `docs/work/2-p7.md:426`：`.init.recovery.<n>.lock` 在 `main` 的 `umask(0o077)` 下不会变成 `0400`，但 `cli_state_root` 在 Part 1，并不覆盖 Part 7 的 `.init.recovery.<n>.lock`；应在 Part 7 的测试中显式带 `umask 0200` 验证。

---

### NEEDS_VERIFICATION

1. **Git 提交引用与未合并依赖：** 本环境禁止运行 `git`，因此未能核实 `2-p7.md` 引用的 `6703390e1`、`f1c9d44b8` 等提交哈希，以及 P6 part 8/9 与 D89 的当前分支状态。
2. **`KeyPathRefused` 与 `KeyFileIo` 的运行期区分：** `apps/deve/src/root_file.rs:427-429`、`apps/deve/src/device.rs:116-129`、`apps/deve/src/key_file.rs` 多处将路径拒绝包装为 `io::Error`（`InvalidInput` 或 `ELOOP`）。仅靠枚举变体的穷尽 `match` 无法保证 `KeyPathRefused` 与 `KeyFileIo` 不混淆，实现后须逐路径核实（final symlink、FIFO、非普通文件、保留名、普通 I/O）。
3. **未覆盖的审查范围：** 未构建或运行任何 Rust/acceptance 测试；未检查 `crates/deve-model/src/request/command.rs` 中全部 12 个命令的二进制编码细节、`apps/deve/src/host/` 内部实现、`docs/work/2-p7.md` 引用的外部文档（如 `gh`/`jj`/`clap`/Stripe/IETF/manpages）以及 `r5-2-p5.md` 中恢复章节以外的内容。

## Round 2, verbatim

**结论：BLOCK（B1 仍为 `open`，B2 和 B3 均为 `closed with a remark`）。**

原 B1 的三个失败路径（卡片等待竞态、已有 `.req` 不能盲调 `publish`、`StoreMissing` 映射）已基本补上，但修复引入的“在 wrapped `Opener` 中执行写前恢复（step 3）”及 `init.rs` seam 描述与真实代码存在多处直接冲突，会破坏 `init --adopt`、`InitDeviceChanged` 探针、`init.rs:321` 的二次路径校验、双配置并发时的 `InitLedgerNotEmpty` 以及 `JournalCorrupt` 错误码映射。

---

### 一、原三项 Blocker 裁定

#### B1 — **`open`**

**已关闭的部分：**
- **卡片等待竞态（`2-p7.md:371`，`apps/deve/src/init.rs:614-623`）：** `presenter(card)` 返回后若 `!store.empty()?`，再调一次 `request.status`，匹配 `committed` 视为成功、其余报 `InitLedgerNotEmpty`。已覆盖“卡片展示期间 `Q₀` 被并发提交”的主路径。
- **已有 `.req` 不再盲调 `publish`（`2-p7.md:370`）：** 改为先 `take`、校验 digest、按 status-first 处理，锁被占时报 `RequestInFlight`。
- **`StoreMissing -> LedgerLost` 与 `init.request` 损坏（`2-p7.md:369`，`apps/deve/src/init.rs:482`）：** `open_store` 在 `opener.open` 返回前就完成记录检查、设备检查、第一次 `realpath` 与 `StoreMissing -> LedgerLost`，失败不会进入 wrapped opener 的恢复逻辑。

**仍未关闭 / 新引入的阻塞问题（详见第二节 N1–N3）：**
1. `Opener::open` 被 `Mode::Create`、`Mode::Adopt`、`InitDeviceChanged` 探针和（若复用）`init --recover-rejected` 共用，无条件在 `opener.open` 内跑写前恢复会误触发非写路径的恢复与重发，且抢跑在 `init.rs:321` 的二次 `canonicalize` 校验之前。
2. `2-p7.md:372`（“if the recovery already got `InitLedgerNotEmpty` for this configuration's request”）无法由现有 `Opener::open(self, path, pin)` 实现；`init.rs:626` 把 `SubmitError::JournalCorrupt` 误映射为 `InitError::InitRecordCorrupt`；`2-p7.md:67,703` 的“只需链和卡片后第二次 status 两处改动”不成立。

---

#### B2 — **`closed with a remark`**

**证据：** `docs/work/2-p7.md:409-410`。
- 空配置目录执行 `init --recover-rejected` 时，步骤 1 在任何可能创建密钥、根文件、`repo.pin`、`repo.descriptor` 或打开/创建 store 的步骤之前先读链；完全无记录立即返回 `InitNoRecord`。
- `init.request` 缺失但存在 `init.recovery.*`（或断链、非法文件名、超限）时，步骤 1 在 `InitNoRecord` 之前返回 `InitRecordCorrupt`。

**保留备注（非阻塞）：** 见第二节 N5、N6（空配置下 `.init.lock` 的创建、`repo.descriptor` 缺失时步骤 2 的写入副作用、以及 wording 小疏漏）。

---

#### B3 — **`closed with a remark`**

**证据：** `docs/work/2-p7.md:164-170, 244-246, 413-414`。
- **多条目 `--json` 与 `O5`：** 已明确三类行 `{"page": …}`、`{"settled": …}`、`{"outcome": …}`，恢复、`resend --all`、`list --status` 逐条执行 5 步，在 step 4（completion note）与 step 5（unlink）之前打印并 flush `{"settled": …}`，`{"outcome": …}` 总在最后。
  - 在第 1 条（`E1`）前关闭 stdout：以 exit 3 退出，`E1` 与 `E2` 均留在 `journal/`，无 note、无 unlink。
  - 在 `E1` flush 后、`E2` 前关闭 stdout：`E1` 已输出并出队；`E2` 未输出、留在 `journal/`；以 exit 3 退出。
  - 在 `E2` flush 后、`{"outcome": …}` 前关闭 stdout：`E1`、`E2` 均已输出并出队，读端因缺少末尾 `{"outcome": …}` 得知输出被截断。
- **`init --recover-rejected` 步骤 5 交接：** 已明确不发布 `.done` note；任何失败（含 stdout 关闭）均以 exit 3 退出且不推进恢复链；步骤 6 的 `repo.status` 在步骤 5 之后运行并解释了已结算条目可先出队。

**保留备注（非阻塞）：** 见第二节 N7–N10（`result.entries` 与 `{"settled": …}` 的重复、part 0a errata 缺项、`request resend` 先于 `--recover-rejected` 遗留的 `.done` note、步骤 3 摘要校验等）。

---

### 二、新缺陷与遗留问题

#### N1 — `BLOCKER`：wrapped `Opener::open` 无条件执行写前恢复，破坏非写路径并绕过二次路径校验
- **位置与证据：**
  - `docs/work/2-p7.md:67, 369`
  - `apps/deve/src/init.rs:319-325, 453-484`
  - `apps/deve/src/identity_ipc.rs:153-157`
  - `docs/work/2-s2.md:1481`（Q-P4b-6：`Adopt` 既不签名也不提交）
- **失败机制：**
  1. **`init --adopt`（`init.rs:482,484`）：** `open_store` 调用 `opener.open`。若 wrapped `Opener` 在 store 打开后立即运行 step 3，一次只读挂接会扫描并重发 `journal/` 中该实例的孤儿条目，还可能因 `RecoveredPending` / `RequestInFlight` / `JournalCorrupt` 失败。
  2. **`InitDeviceChanged` 探针（`init.rs:461`）：** 检测到设备密钥变更后，`init.rs:461` 仅为了调 `store.grant_admitted(grant)` 而调用 `open_store`。若在这里运行 step 3，会尝试恢复 `journal/` 中新设备密钥或 host key 的条目（并对旧 `Q₀.req` 报 `JournalKeyUnavailable`），污染拒绝路径甚至改变错误码。
  3. **`init.rs:321` 的二次 `realpath` 校验被绕过：** `open_store` 先调用 `open_existing(opener, places.store, pin)`，返回后才在第 321 行复检 `fs::canonicalize(places.store) == instance`。而 `HostPlace::start`（`identity_ipc.rs:153-157`）内部会重新 `store.canonicalize()` 并把结果传给 `launch::Config`。若 store 目录在第一次校验与 `opener.open` 之间被替换为指向另一个同 `RepoId` store 的符号链接，wrapped `Opener` 会连上被替换的 store 并对其执行 step 3 恢复，然后第 321 行才返回 `InitInstanceMismatch`。
- **影响：** 违反 `init --adopt` 的只读契约、`InitDeviceChanged` 的拒绝契约，以及 `2-p4b.md` 对打开期路径替换的防护。
- **最小修复：** 不要把写前恢复塞进无差别的 `Opener::open`。仅在 `Mode::Create`（完成 `init.rs:321` 二次路径校验之后）、`grant`、`revoke`、`revoke device --batch` 的写入口显式运行 step 3；`Mode::Adopt`、`InitDeviceChanged` 探针与 `init --recover-rejected` 各自跳过通用 step 3。

#### N2 — `BLOCKER`：`2-p7.md:372`（“No second card for nothing”）无法在现有 `Opener` 契约上区分本配置请求，会误伤双配置场景
- **位置与证据：**
  - `docs/work/2-p7.md:67, 372, 703`
  - `apps/deve/src/identity_store.rs:80-86, 130-143, 147-159`
  - `apps/deve/src/init.rs:397, 530`
- **失败机制：**
  1. `Opener::open(self, path, pin)`（`identity_store.rs:158`）不接收本配置的活动 `RequestKey`（`init.rs:397` 才读出 `init.request`）。
  2. 在 `cli_init_two_configurations` 中，配置 A（`Q_A`）和配置 B（`Q_B`）指向同一 store，共享同一 `journal/` 和实例哈希。假设 `Q_A` 已提交，而 `Q_B.req` 仍作为孤儿留在 `journal/`。
  3. 配置 A 重跑 `init`，wrapped `Opener` 执行 step 3，重发 `Q_B.req` 得到 row 4c 的 `InitLedgerNotEmpty`（未记录）。
  4. 由于 `Opener` 不知道哪个条目属于配置 A，若对任意 `InitLedgerNotEmpty` 直接中止，配置 A 会误报 `InitLedgerNotEmpty` 而非返回 `Q_A` 的 `committed` 回执。
  5. 若要匹配“本配置的请求”，必须让 `init.rs` 把活动请求键传入恢复步骤或查询结果，这同时还需要扩展 `SeamError` / `SubmitError`（目前只有 `Store` / `Host`，以及 `SubmitError` 的 `InitLedgerNotEmpty` / `JournalCorrupt`，缺少 `RequestInFlight`、`JournalInstanceMismatch` 等），与 `2-p7.md:67, 703` 的“只需两处改动”矛盾。
- **影响：** 双配置并发下 `init` 可能误报失败；实现者必须自行改 seam 错误类型。
- **最小修复：** 从 `init.rs` 视角明确写出 `init` 需要的额外改动：在 `init` 完成 `init.rs:321` 校验后，以当前活动请求的 `RequestKey` 执行恢复；只有匹配该 `RequestKey` 的 `InitLedgerNotEmpty` 才短路并免去二次卡片；同时同步更新 `2-p7.md:67, 703` 和 `SeamError` / `SubmitError` 的映射表。

#### N3 — `BLOCKER`：`init.rs:626` 将 `SubmitError::JournalCorrupt` 映射为 `InitError::InitRecordCorrupt`
- **位置与证据：**
  - `docs/work/2-p7.md:370, 527, 675`
  - `apps/deve/src/init.rs:624-629`（第 626 行：`SubmitError::JournalCorrupt => InitError::InitRecordCorrupt`）
- **失败机制：**
  1. `init.request` 本身完好，但 `journal/` 中同 `(creating_key, request_id)` 的 `Q₀.req` 字节或校验和已损坏。
  2. 重跑 `init`，步骤 3（若执行）按 S2 §1.8 报告 `JournalCorrupt` 并跳过该条目；`store.status(Q₀)` 返回 `Unknown`。
  3. `init` 展示卡片后调用 `store.settle(entry, clock)`。
  4. 按 `2-p7.md:370`，`Journaled::settle` `take` 已有条目并校验失败，返回 `SubmitError::JournalCorrupt`。
  5. `init.rs:626` 把它映射成 **`InitError::InitRecordCorrupt`**，误报为配置目录里的 `init.request` 损坏。
- **影响：** 错误码与故障来源不符，运维/脚本会按“恢复记录损坏”而非“journal 条目损坏”排查；且在此之前还白展示了一次卡片。
- **最小修复：** 区分 `InitRecordCorrupt`（`init.request` / `init.recovery.*` 损坏）与 `JournalCorrupt`（`journal/` 中条目损坏），更新 `init.rs:626` 的映射（并在 `init.rs:614` 卡片前或 `Journaled::settle` 内避免对已知损坏条目静默继续到卡片展示后再报错误码）。

#### N4 — `SHOULD_FIX`：`Journaled::status`（`2-p7.md:67`）未定义 completion note、在途锁冲突与 stdout 关闭行为
- **位置与证据：** `docs/work/2-p7.md:67, 290, 371, 413`；`docs/work/2-s2.md:339, 350`；`apps/deve/src/init.rs:530, 621-623`；`apps/deve/src/entries/batch.rs:197`。
- **失败机制：**
  1. 卡片展示期间，另一进程（如 `request resend`）提交了 `Q₀` 并**正持有 `Q₀.req` 锁**准备出队。此时 `init` 返回卡片，见 `!store.empty()?`，调用 `store.status()` 得到 `Committed`。`Journaled::status` 若强行 `take` 去出队，会撞上锁并返回 `RequestInFlight`，导致本来已成功的 `init` 失败。
  2. 若 `Journaled::status` 在 `init` 或 `revoke device --batch` 中出队时按“非写前恢复”发布 `Q₀.done` note，而 `2-s2.md:350` 又说 `init` 留着 note，就会在 `journal/` 留下永久 `Q₀.done`。
  3. 若 stdout 已关闭，`Journaled::status` 触发 `O5` 出队失败是退出 3 并保留 `.req`，还是仅返回回执？规格未说明。
- **影响：** 实现者在 `init` 卡片竞态与 `batch::prepare` 恢复中会产生不一致行为。
- **最小修复：** 在 `2-p7.md:67` 明确：`Journaled::status` 仅在能以非阻塞方式取得条目锁时出队（否则直接返回回执，留给持锁方出队）；在 `init` / `--batch` 上下文中不发布 `.done` note；出队打印失败按 `O5` 返回 exit 3 并保留条目。此外，在 `2-p7.md:370` 补充 `settle` 复用已有 `.req` 时须通过 S2 §1.8 `take` 的完整校验（校验和、`repo`、`instance`、规范编码与 `digest`），不只是“checks the digest”。

#### N5 — `SHOULD_FIX`：`init --recover-rejected` 缺少 `repo.descriptor` 时，步骤 2 仍会产生写副作用
- **位置与证据：** `docs/work/2-p7.md:409-410`；`apps/deve/src/init.rs:433-439`；`apps/deve/src/key_file.rs:255`。
- **失败机制：**
  1. 配置目录已有 `init.request`、`repo.pin` 和匹配的根文件，但 `repo.descriptor` 缺失。
  2. 执行 `init --recover-rejected`。步骤 1 通过；步骤 2 按普通 `init` 顺序调用 `publish(&dir, c"repo.pin", ...)` 和 `publish(&dir, c"repo.descriptor", ...)`（`init.rs:433-439`）。
  3. 即使步骤 2–6 随后因 `InitDeviceChanged`、`LedgerLost`、`RequestInFlight`、`InitNotRejected` 或 `InitLedgerNotEmpty` 拒绝，磁盘上已经写入了 `repo.descriptor` 以及 `.repo.pin.lock` / `.repo.descriptor.lock`（`key_file.rs:255`）。
- **影响：** 虽不生成新根密钥或新 `RepoId`（故不构成 BLOCKER），但与拒绝路径“不改状态”的预期不完全一致。
- **最小修复：** 步骤 2 对 `init --recover-rejected` 仅做只读检查，缺失 `repo.descriptor` 时在内存中从已验证的根文件派生 descriptor 并用于检查，或仅在步骤 7 前不发布任何文件；同时在 `2-p7.md:409` 的清单中补上 `descriptor`。

#### N6 — `SHOULD_FIX`：空/不存在配置目录执行 `init --recover-rejected` 时，取 `.init.lock` 会创建目录和锁文件
- **位置与证据：** `docs/work/2-p7.md:88, 407, 409, 548`；`apps/deve/src/init.rs:375-379`。
- **失败机制：** `2-p7.md:407` 要求“under `.init.lock` from start to end”。按 `init.rs:375-379`，在全新的 `--state-dir` 上运行 `init --recover-rejected` 会先 `open_or_create_private(places.config)`、`sync_all` 父目录并创建 `.init.lock`，然后步骤 1 才返回 `InitNoRecord`。
- **影响：** 不会创建密钥、根文件或 pin（符合 `2-p7.md:409,548` 字面），但在全新 `--state-dir` 上留下了 `repos/<hex>/.init.lock`。
- **最小修复：** 若配置目录不存在，直接返回 `InitNoRecord`（无并发 `init` 持有不存在的目录锁；即使并发 `init` 正在创建目录，也无需恢复空配置）。或若坚持保留锁，在 `2-p7.md:409,548` 明确说明允许创建空目录与 `.init.lock`。

#### N7 — `SHOULD_FIX`：`request list --status` 与 `request resend` 的最终 `result.entries` 与 `{"settled": …}` 重复且威胁内存边界
- **位置与证据：** `docs/work/2-p7.md:169, 246, 389-390`。
- **失败机制：** 第 169、246 行在每个条目出队前输出 `{"settled": …}`（含完整 `receipt`、`detail`、`next_base`、`draft`）；而第 389–390 行的 `result.entries` 表仍要求在最后一行 `{"outcome": …}` 中给出每条的 `status`（`list`）或 `receipt`（`resend`）。若实现者真的在最后一行重复所有回执，在 `resend --all` / `list --status` 下会把多条大回执全部缓冲在内存中直到命令结束。
- **影响：** 规格内部不一致，且可能违背 CLI 的流式低内存目标（768 MB RAM）。
- **最小修复：** 修改 `2-p7.md:389-390`，说明已结算条目的回执只在先前的 `{"settled": …}` 行输出，最后一行 `result.entries` 仅记录其 ID 与最终状态（如 `"settled"` / `"waiting"` / `"kept"` / `"removed"`）。

#### N8 — `SHOULD_FIX`：part 0a errata 清单遗漏 `init --recover-rejected` 步骤 5 的 `.done` note 例外及 `2-s2.md:350` 冲突
- **位置与证据：** `docs/work/2-p7.md:290, 413, 540, 675`；`docs/work/2-s2.md:339, 350`。
- **失败机制：**
  1. `2-s2.md:339` 规定写前恢复之外（`request resend`、`list --status`、`abandon`）都发布 `.done` note；`2-p7.md:413` 为 `init --recover-rejected` 步骤 5 新增了“不发布 `.done` note”的例外，但 `2-p7.md:675` 的 part 0a errata 未列出这一条。
  2. `2-s2.md:350` 写“Every other command shows it and leaves it, `init` included”，而 `2-p7.md:290, 413, 540` 的措辞暗示 `init` 会消费 `method = "init"` 且 `target = (0x04, device_key)` 的 note。若用户在 `init --recover-rejected` **之前**先跑了 `request resend`（此时确实会发布 `Q₀.done`），随后 `--recover-rejected` 发布 `init.recovery.1`（`Q₁`），再运行普通 `init` 时，`Q₀.done` 要么被消费并打印旧拒绝回执（虽因 `init` 继续而不会阻断 `Q₁`），要么按 `2-s2.md:350` 永远留着。
- **影响：** 两个实现在 `request resend` 先于 `--recover-rejected` 的序列上会有不同行为。
- **最小修复：** 在 `2-p7.md:675` 的 S2 §1.8 errata 中显式加上“`init --recover-rejected` 步骤 5 不发布 `.done` note”，并统一 `2-s2.md:350` 与 `2-p7.md:413` 对 `init` 自身 `.done` note 的规则（建议 `init` 的 note 按 `request_id` 匹配，或明确 `init` 消费/忽略规则）。

#### N9 — `SHOULD_FIX`：`init --recover-rejected` 步骤 3 未显式要求校验 `.req` 与活动记录的 `digest`、`repo`、`instance` 一致
- **位置与证据：** `docs/work/2-p7.md:370, 411-413`。
- **失败机制：** 步骤 3 只写“If the journal has an entry for the active request, take it. Held by another process: `RequestInFlight`. Damaged: `JournalCorrupt`.”若 `journal/` 中存在同 `(creating_key, request_id)` 且本身校验和合法、但 `digest`（或 `repo` / `instance`）与活动记录不符的 `.req`，步骤 4 若按活动记录的 `digest` 问 `request.status` 得到 `rejected`，步骤 5 就会把该不匹配条目出队删除。
- **影响：** 损坏/错配的 journal 条目可能在未报错的情况下被静默移除（虽然正常构造难以触发，但与 `2-p7.md:370` 的 `settle` 不一致）。
- **最小修复：** 在 `2-p7.md:411` 补充：比对取出的条目与活动记录的 `repo`、`instance`、`digest`，不符即返回 `JournalCorrupt` 且不推进链。

#### N10 — `NICE_TO_HAVE`：非 `--json` 模式下 `O5` 输出流、`list --status` exit 3 与 `{"settled": …}` 内联边界的措辞不够严密
- **位置与证据：** `docs/work/2-p7.md:162, 169, 181, 197, 244, 530`。
- **细节：**
  - `2-p7.md:162` 规定面向人时“the answer on standard output, everything else on standard error”，`2-p7.md:181` 写“a receipt is a few lines of text, at the same moment”，未明写该回执走 stdout 还是 stderr（而 `cli_journal_result_unprinted` 在 `:530` 测关闭 stdout）。
  - `2-p7.md:197` 写“`list` exits 0, damaged entries included”，宜加注 `list --status` 在 `O5` 输出失败时例外为 exit 3。
  - `2-p7.md:169, 181` 写 `receipt` 是“the wire's”，宜明确超出内联上限（1,024 ops / 64 KiB detail）的后续页在 `dequeue` 第 1 步拉取用于 `.rej` 与校验，不拼进单行 `{"settled": …}`。
  - `2-p7.md:409-410` 将“读链”（步骤 1）放在了 `init.rs:380-384` 的“config 是否在 store 内（`RepoConfigCorrupt`）”之前；在空配置且 config 位于 store 内时会先报 `InitNoRecord`，影响很小。

---

### 三、未覆盖范围

- 严格限定于 B1、B2、B3 及此次改动引入的直接影响；未重审 `docs/work/2-p7.md` 其余章节。
- 未编译、未运行任何测试、未执行 `git`（按 brief 限制，只读取工作区和 brief 目录文件）。
- 未核验 `docs/work/2-p7.md` 引用但不在本次清单内的其它文件（如 `2-p6-wire.md`、`docs/guide/identity-recovery.md`、P6 part 8/9 未合并代码）。
- 未修改任何文件。
