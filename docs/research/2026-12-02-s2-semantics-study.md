# S2's open semantics: a study with Codex (2026-12-02)

- **Why.** The accepted plan leaves eight semantic questions to S2 ([2.md](../work/2.md): Q9, and S2's "stale-base rule" and "signing authorization"). The owner asked that uncertain points be studied with Codex and discussed before they reach him.
- **Method:**
  1. Claude wrote its positions first (§1). Codex never saw them before its report.
  2. Codex (`gpt-6.2-astra`, reasoning effort max, read-only, web search) answered the eight questions (§2, round 1). The prompt is `.handoff/2026-12-02-s2-open-semantics-study.md`, kept locally.
  3. Claude conceded where Codex's rules were better, and put three points back (R1–R3). Codex answered once (§3, round 2).
- **Outcome:**
  - seven of the eight questions are settled between the two ("The agreed rules", below);
  - one, the meaning of `lease_term`, goes to the owner (Q-S2-2, below);
  - nothing has been written into S1 or S2 yet: that waits for the owner to look.
- **Evidence classes:**
  - **Verified by Codex:** a small in-memory model check of the replace rule (5,992 cases, 943 accepted, each checked under both same-gap orders). Also a rerun of `s5_1_on_its_cut`.
  - **Not verified:** the external sources, and every rule against a Rust implementation. P5 and P7 test them.
- **Paths:** home-directory paths are redacted to `~`.

## The agreed rules, and what remains

| Question | Agreed rule | Whose |
|---|---|---|
| **S2-a. Replace** | **The run** must still be visible, consecutive and in order (Q9). **The new text goes into a clean old gap inside the run:** `p+1` for a run of two or more characters; for one character, its left gap, then its right; otherwise `BaseConflict`. Insertions just outside the run survive and stay on their side. It is encoded as a `Delete` and an `Insert` of one intent on the base's parents. Splices are processed right to left, each on the heads the previous one produced. | Codex's; Claude's "left gap" rule refused safe cases |
| **S2-b. Trashed document** | **Every ordinary edit** to a document now under `TRASH`, or under a trashed ancestor, is refused and the draft kept. The codes: `MovedToTrash` (a `BaseConflict` reason) when the base showed it live; `TargetTrashed` ("restore first") when the base already showed it trashed; `TargetUnplaced` when undo left it unplaced. **A restore and a redo within the window** fall back to the normal Q9 check. Signed entries still follow B5. | Codex's; Claude withdrew "allow if the base shows it trashed" |
| **S2-c. Stale undo and redo** | **The control op's `parents`** are the base's heads of the target DAG, the document's or the tree's, so its coverage is what the user saw; Q9's range checks do not apply. **Redo** names the `Undo` `OpId`s it cancels, which the base must contain. Targets are never taken from the current history (`EmptyUndo`, `InvalidRevert`). **A changed visible effect** is reported, not refused. A valid control op with no visible effect is still recorded. | Both, with Codex's correction "target DAG" |
| **S2-d. `--merge`** | **It skips only the Q9 overlap of text splices.** Positions stay in the base. Document state (S2-b), base containment, signing authorization, lease and G9 are all still checked. **A delete of IDs already deleted concurrently** still emits a real `Delete`. **A single-character replace with both gaps dirty** uses the old left gap. An ambiguous whole-content slide is `BaseConflict(AmbiguousSlide)` even with `--merge`. **Not offered** on tree commands, undo, redo or signed entries. | Codex's; Claude's let it override S2-b and tree checks |
| **S2-e. What outcomes return** | **`BaseConflict`** carries the base and the decision cut, and two coordinate sets per failed hunk: in the base, `[lo, hi)` (an insert is `[p, p)`); in the current view, the surviving target segments, the intruding segments, and the anchors. It also gives `missing_ids` with the nearest surviving neighbours, and the candidate starts of an ambiguous slide (`aa → a` gives `{0, 1}`). Character IDs are run-length encoded, and pages are fixed per receipt. **A committed receipt** stores the ordered `OpId`s, the `new`/`duplicate` flags, and an optional self-describing typed `detail`, for effects such as "already achieved", IDs not derivable from the ops, or `--merge` overlaps. It stores no result Frontier: `heads(B ∪ ops)` is always a valid next base, read back from the host, never recomputed by the client (vector `e1`: the text is `Xa`). | Codex's detail, Claude's storage rule, confirmed in R1 |
| **S2-f. `auth_deps`** | **Only the minimal causal dependencies the op needs:** the selected grant, the creating move, and other required witnesses, minus those already in the past of other dependencies. No governance heads. They would cost size, parking and index work, and still prove nothing about what the host received: a dishonest signer can omit a head. The honest host's refusal to sign is tested in P5. | Codex's; Claude conceded its verifiability argument |
| **S2-h. Tree commands** | **IDs** are resolved in the base. **Only the field the command changes** is compared in the current tree, and the `Move` is built on the current tree heads, keeping the other field as it is now. So a stale rename keeps a concurrent move, and a stale move keeps a concurrent rename. **An outcome already achieved** succeeds with zero ops. **Deleting a directory that gained descendants** since the base is refused. **Also:** `WouldCreateCycle`; `NameExists` for a new exact duplicate in the directory, excluding the node itself. Duplicates still arise, serially too, through undo, so resolution keeps `AmbiguousPath`. **No `--merge`.** | Codex's, with its serial counterexample to Claude's "duplicates only from concurrency" |
| **The base** (R2) | **One Frontier per request,** `heads_L(D ∪ T)`, from the document's and the tree's heads in one read snapshot; a tree command uses `T` only. **Explicit heads** must be admitted and visible on the branch, checked before any filtering. **G9** is checked on the op actually signed, whose exact `parents` the host recomputes from the restored view (`{e1, tX}`, not `{e1}`). | Agreed in R2 |

**For the owner.**

- **Q-S2-2. The meaning of a non-zero `lease_term`.** B5 fixes a `u64` in seconds, with 0 meaning none, which no validator compares with a clock. The documents do not say what the seconds count from. Frozen fixture `g3` uses 3600, which reads like a duration but is only tested for causal past.
  - **Recommendation from both:** an absolute expiry in Unix UTC seconds. The honest host signs only if `term == 0 || now < term`, so equality means expired.
    - The owner CLI may accept "1 hour" and converts it at issue, showing the deadline.
    - The host skips an expired grant when choosing one. With only expired grants left, it refuses with a signing refusal that names the grant and its expiry, and keeps the draft.
    - A multi-op command that crosses the expiry while it is being signed is discarded whole.
    - Making expiry a replicated fact still takes a root-signed `Revocation{LeaseExpired}`.
  - **Rejected alternatives:** counting from first receipt gives a late replica a new term; counting from issue needs a signed `issued_at`, a format change.

**Adopted by the owner (D46),** and written into S2 §2, S2 §1.3 and §1.6, and S1 §3. Q-S2-2 is decided as recommended. The points that were written in:

1. **S2's stale-base section,** with the rules above.
2. **S1 §3's `RequestRecord`:** an optional typed `detail` on committed records too.
3. **S2 §1.6,** to match.
4. **Reads** return the snapshot's one base Frontier (R2).
5. **A shared S1/S2 acceptance test:** commit, edit again, then resend the original. The receipt must come back unchanged.

## §1 Claude's positions, written before Codex's report

Scope: the S2 questions the accepted plan leaves open (docs/work/2.md: Q9, S2 "The stale-base rule", "Signing authorization").

**S2-a. Replace vs insert.** A replace is a delete of a run `[a..b]` plus an insert. The host builds the insert at `a`'s base position, so the new text sits between `a`'s left neighbour `L` and `a`. Q9's delete rule lets insertions just outside the run survive, while its insert rule makes two insertions into one gap conflict. They disagree on a concurrent `X` between `L` and `a`.

- **Rule:** the run passes the delete rule, and the gap `(L, a)` passes the insert rule.
- **Consequence:** a concurrent insertion between `b` and its right neighbour `R` survives, and follows the new text.

**S2-b. A stale edit to a document moved to `TRASH` meanwhile.** It is refused, with a new terminal code (`DocumentTrashed`), and the draft is kept.

- **Why:** writing into the trash is invisible to the user. A restore then brings back edits nobody saw land.
- **Scope:** only when the document is under `TRASH` in the current view but not in the base. An edit whose base already shows it trashed is a deliberate act, and is allowed.
- **`--merge` overrides it.**

**S2-c. Stale undo and redo.** Q9's overlap rule does not apply. Undo and `Revert` act by ID, and move no characters.

- The host builds the control op with `parents` = the base's document heads, so its effect is exactly what the user saw: the replay past bounds coverage.
- At stage 11, `EmptyUndo` refuses as usual.
- **Not refused:** a concurrent change that makes the undo's visible effect at the current version differ from the base. The receipt reports it.

**S2-d. `--merge`.** It skips only the precondition of Q9 (and S2-b). Everything else is unchanged:

- `parents` = the base heads, with positions read in the base;
- the base must be representable (G9);
- the signing check applies;
- the CRDT merge decides the result.

Deleting an ID that was deleted concurrently is harmless, and an insert beside a neighbour deleted concurrently is placed by its origins. The receipt still lists the overlaps, for information.

**S2-e. What `BaseConflict` returns:**

- the current document heads;
- per conflicting splice: its index, its base range in scalar positions, its range in the current view where it can be determined, and its kind (run broken, gap broken, or slide ambiguous).

Positions are Unicode scalars, as in F1.

**S2-f. `auth_deps` and the governance heads.** Yes, they are carried. An op's `auth_deps` include the repository-DAG heads the host checked, minus those already in the past of its other dependencies (one index probe each). Usually only the first op after a governance change pays the 32 bytes.

- **What it buys:** B5 then judges the op in the state the host checked, so the honest host's refusal to sign under a known revocation becomes verifiable. A replica that lacks those heads parks the op until they arrive.
- **What it costs:** cross-DAG edges to governance, which P1's own-DAG policy already handles.

**S2-g. `lease_term`.** The format says only "`u64` seconds; 0 means none", and the ledger has no wall-clock time. So the advisory reading must not depend on an issuance time in the ledger.

- **Lean:** absolute Unix seconds of expiry. It is shown on the approval screen.
- **The host** refuses to sign under a grant whose lease has passed by its own clock, with a terminal code, and proposes that the owner revoke the grant with reason `LeaseExpired`.
- **This is an interpretation of a frozen field,** so it needs the owner.

**S2-h. Tree commands on a stale base** (create, rename, move, delete to `TRASH`), with IDs resolved (A2):

- **The precondition:** the node's `(parent, name)` in the current view equals the base's, for rename, move and delete. The destination parent must still be placed, outside `TRASH`, and a directory.
- **Names:** create and rename refuse a visible sibling with the same name in the current view (`NameExists`), although B5 allows duplicates. Duplicates then arise only from concurrency, and are reported as `AmbiguousPath` on resolution.
- **`--merge`** skips the precondition, but not `NameExists`.

## §2 Codex, round 1 (verbatim)

**建议 S2 把三个版本分清。** 用户声明的基线决定编辑指向哪些字符、撤销覆盖哪些操作。host 在同一个写事务看到的当前状态决定能否签名。回执则固定当时的裁决版本，让重发和恢复都能得到同一个答案。八项建议均可用 Op v1 表达，其中 `lease_term` 的非零值需要所有者明确裁定。

我按 `main@b4e4380` 核对了现行文档，按 `legacy/v0@85e6554` 核对了旧实现。以下“建议”均为独立设计意见。文中的 `B` 是请求基线，`C` 是裁决时的当前版本。给定仓库 Frontier 和 `BranchId`，先沿 `parents ∪ auth_deps` 取闭包，再过滤分支，最后取目标文档或树沿自身 `parents` 的 heads。文本下标从零开始，区间左闭右开，单位是 Unicode 标量。整个命令先检查，任一处失败就不提交其中的任何 op。[docs/work/2.md:99](~/gitclone/Deve-Notebook/docs/work/2.md:99) · [docs/work/1b-b5.md:312](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:312) · [ADR 0025:109](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:109)

## S2-a　替换占用哪个插入间隙

**建议把新文本放在待删区间内一个仍然干净的旧间隙。** 这样，替换两个及以上字符时，紧贴左右外边界的并发插入都能保住，而且能保证它们留在正确的一侧。

设替换为 `B[p:q] → Z`，其中 `p<q` 且 `Z` 非空。“干净间隙”指它在 `B` 的两个相邻 `CharId` 在 `C` 仍可见且相邻，首尾用哨兵。先要求全部待删 ID 在 `C` 仍按原序连续可见。随后这样选插入位置：

| 待删区间 | 默认规则 |
|---|---|
| 至少两个字符 | 固定选前两个目标字符之间的间隙 `p+1`。区间连续已保证这个间隙干净。 |
| 一个字符 | 先试该字符左侧的旧间隙，再试右侧。两个都失去邻居或被占用时，返回 `BaseConflict`。 |
| 纯删除或纯插入 | 分别使用 Q9 的连续 ID 规则和双邻居规则。纯删除无需寻找插入间隙。 |

**落到 v1 的方式**是同一 intent 下的 `Delete(p,q-p)` 和 `Insert(k,Z)`。两个 op 可以有相同的旧文本 parents，因此删除只命中旧 ID，插入也可以选在原区间内部。一个请求有多个分离 splice 时，从右向左处理，下一处接在上一处生成的 heads 上。这样不必让全文件的每个 hunk 都成为一个永久并发头。host 原子提交整个请求，peer 仍按已有逐 op 规则接收。[docs/work/1b-b5.md:171](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:171) · [docs/work/1b-undo.md:104](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:104) · [docs/work/1a-semantics.md:23](~/gitclone/Deve-Notebook/docs/work/1a-semantics.md:23)

| `B` 与请求 | `C` | 默认结果 |
|---|---|---|
| `LbcR`，`bc → Z` | `LXbcYR` | `LXZYR`。`X` 留在左侧，`Y` 留在右侧。 |
| 同上 | `LbXcR` | `BaseConflict`，报告 `b` 与 `c` 之间的旧间隙。 |
| 同上 | `LcR`，或 `b` 被删后重新键入 | `BaseConflict`。若撤销删除恢复了原 `b` 的 ID，且区间再次连续，则通过。 |
| `LbR`，`b → Z` | `LXbR` ／ `LbYR` | 分别得到 `LXZR` ／ `LZYR`。 |
| 同上 | `LXbYR` | `BaseConflict`。若请求只是删除 `b`，则通过，得到 `LXYR`。 |

始终在左端插入更简单，但会拒绝第一行本来安全的修改。直接放行两侧都被占用的单字符替换，又会让新字符与一侧并发文字的次序取决于 FugueMax 的同隙排序。上面的单字符例外正是 Q9 需要写明的地方。Yjs 的相对位置也显式区分关联左邻还是右邻。[FugueMax 原论文](https://arxiv.org/abs/2305.00583) · [Yjs 相对位置](https://docs.yjs.dev/api/relative-positions)

**验证范围。** 我在内存中枚举了长度 1–4 的直线基线、所有旧字符删除组合、各旧间隙有无一个并发插入，以及所有非空替换区间。5,992 个案例中，规则接受 943 个。每个接受案例按两种同隙优先序检查，结果都等于在 `C` 中仅替换原 ID 段。这是对边界规则的小模型检查，尚非 Rust 双实现或任意 DAG 历史的验收。

## S2-b　文档已进入 `TRASH`

**建议当前已在回收站的文档一律拒绝普通 `doc.edit`，保留草稿。** 从目标 `DocId` 沿当前分支的树向上走，到达 `TRASH` 就算已删除，包括祖先目录被移入回收站。区分两种回执有实际用途：

| 基线与当前状态 | 建议结果 |
|---|---|
| `B` 中在 `ROOT` 下，`C` 中在 `TRASH` 下 | `BaseConflict`，结构化原因 `MovedToTrash`，附文档 ID、进入回收站的节点 ID 和当前树 Frontier。 |
| `B`、`C` 均显示已在 `TRASH` | `TargetTrashed`，提示恢复该 ID 后再编辑。此处没有文本重叠范围。 |
| 中途移入 `TRASH`，裁决前同一 ID 已恢复 | 按 `C` 对原文档执行正常 Q9 检查。 |
| 创建操作在历史中，但节点或祖先因 undo 而未放置 | 单独报告 `TargetUnplaced`。路径上后来出现的新文档不接收这份草稿。 |

例如，`ROOT/P/d` 的文本头一直是 `{t}`，另一人只把 `P` 移入 `TRASH`。旧编辑应拒绝，即使文本头逐位相同。若请求只携带 `{t}`，host 可以判定**现在**在回收站，却未必知道用户读文时看到哪棵树。建议文档读取返回同一快照的文本和树基线。对于缺少树基线的请求，只报告可证实的当前状态。[docs/work/1a-semantics.md:77](~/gitclone/Deve-Notebook/docs/work/1a-semantics.md:77) · [docs/work/1b-undo.md:168](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:168)

“提交并警告”能保存正文，但用户得到成功回执后，在正常目录中看不到成果。拒绝并给出完整草稿和恢复对象更容易处理。该限制只属于 host 命令。B5 对文档存在性的要求是创建 Move 在因果过去中且分支可见，已签名条目仍按这个规则判定。Notion 也允许查看回收站中的页面，编辑前须恢复。[docs/work/1b-b5.md:323](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:323) · [Notion 删除与恢复说明](https://www.notion.com/help/duplicate-delete-and-restore-content)

## S2-c　过期基线上的 undo 和 redo

**建议沿用 `B` 的目标 DAG heads 作为控制 op 的 `parents`。Q9 的字符区间和间隙检查不适用。** `Undo` 指定 `(target_author,target_intent)`，覆盖该 DAG 在 `B` 的 replay past 中符合条件的 primary ops。用户命令 `redo` 明确列出要取消的 `Undo` OpId。它们必须在同一 DAG 且已被 `B` 看见。原始 B5 `Revert` 仍可按冻结规则指向其他控制 op。[docs/work/1b-undo.md:43](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:43) · [docs/work/1b-undo.md:183](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:183)

| 历史 | 预期 |
|---|---|
| `B` 中 intent `K` 插入 `p`。用户准备撤销。到 `C`，同一作者又以 `K` 插入 `q`。 | 接受，结果为 `q`。若把控制 op 接到当前 heads，`q` 也会被撤销，扩大了用户确认过的范围。 |
| `U1` 和 `U2` 都撤销插入 `x` 的 intent。redo 的基线只看见 `U1`，明确指定 `[U1]`。 | 接受并记录 `Revert([U1])`。`U2` 继续生效，`x` 仍隐藏。回执可报告可见文本无变化。 |
| `B` 没有 `K` 的任何 primary op，而 `C` 才出现第一个。或者 redo 点名仅在 `C` 可见的 `U2`。 | 分别拒绝 `EmptyUndo`、`InvalidRevert`。禁止从当前历史补选目标。 |

已被别人撤销、被另一删除遮蔽、同一 intent 后来有新增 op，都只影响效果报告。合法但可见效果为零的控制 op 仍要入账，它可能改变后续 redo 的结果。跨文档 intent 按 `B` 涉及的 DAG 各生成一个控制 op，本地请求整体结算。基线不被包含、目标文档处于 S2-b 的状态、当前授权不足或精确 parents 超限时仍拒绝。`Revert` 的权限按所有目标中最高的 V3 `edge` 计算，不能靠拆批降低。v1 的冻结期限为空。[docs/work/1b-undo.md:88](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:88) · [docs/work/1b-undo.md:192](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:192) · [ADR 0025:159](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:159)

重放逆向位置编辑会碰到他人文字，按当前 intent 自动 redo 则不能表达“只取消 `U1`”。Yjs 的选择性 UndoManager 可按来源限定操作，是有价值的交互先例。这里的历史契约更具体，恢复字符时还要恢复原 `CharId` 和作者。[docs/work/1b-undo.md:117](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:117) · [Yjs UndoManager](https://docs.yjs.dev/api/undo-manager)

## S2-d　`--merge` 的精确定义

**建议 `--merge` 只放行已经确定目标的文本 splice 与 `C` 发生的 Q9 重叠。** 它是 Phase 2 本地人员显式选择的 `doc.edit` 选项。原始位置始终在 `B` 解释。基线包含关系、文档状态、原始坐标合法性、权限和租约、G9 大小、全请求原子性均照常检查。[docs/work/2.md:99](~/gitclone/Deve-Notebook/docs/work/2.md:99) · [docs/work/2.md:345](~/gitclone/Deve-Notebook/docs/work/2.md:345)

| 情形 | `--merge` 的预期结果 |
|---|---|
| `B=abc`，要删 `b`，另一删除已使 `C=ac` | 仍对旧 `b` 产生真实 `Delete`。当前显示 `ac`。以后只撤销另一人的删除，`b` 仍隐藏。把这次请求优化成零 op 会产生错误的后续历史。 |
| `B=abc`，要删全部，`C=abXc` | 提交，结果 `X`。原删除只命中 `a,b,c` 三个旧 ID。 |
| `B=ab`，要在 `a│b` 插入 `X` | `a` 已删则得到 `Xb`，`b` 已删则得到 `aX`，两者都删则只剩 `X`。若另一人也在同一旧间隙插入，按冻结的 FugueMax 次序保留双方。 |
| S2-a 的替换遇到重叠 | 使用同一旧基线。多字符替换仍用第一个内部间隙。单字符两个间隙都不干净时，固定用旧左间隙，同行插入按 FugueMax 排序。 |
| 树命令、undo、redo 或已签名条目 | 命令目录不接受此选项。尤其不能借它重定向旧路径、强制恢复节点或重签条目。 |

**整文输入先做 `B → 草稿` 的 diff。** 固定 `similar` 的算法和细化规则，保留原始字节，不对 `C → 草稿` 做覆盖式 diff。对有多个等价落点的 hunk，求出可滑动的起点范围。若从 `B` 到 `C` 的净 ID 变化触及候选区间、其边界间隙或紧邻锚点，带 `--merge` 也返回 `BaseConflict(AmbiguousSlide)`。其余取能组成同一份草稿的最左落点。用户可改用明确的旧基线位置消除歧义。[docs/work/2.md:99](~/gitclone/Deve-Notebook/docs/work/2.md:99) · [docs/work/2.md:325](~/gitclone/Deve-Notebook/docs/work/2.md:325)

两个区分性向量如下：

- `B=a₁a₂`，整文草稿 `a`，`C=a₁Xa₂`。删 `a₁` 得 `Xa`，删 `a₂` 得 `aX`。两个模式都应保住草稿并报告候选起点 `{0,1}`。明确请求 `Delete(0,1)` 后，目标就是 `a₁`。
- `B=x\ny\nz\n`，草稿 `x\nz\n`，无并发改动。按标量，删 `[1,3)` 的 `\ny` 或 `[2,4)` 的 `y\n` 都得到该草稿。最左规则选 `[1,3)`，保留原下标 3 的换行 ID。只断言输出字符串会漏测这条规则。

Automerge 保留并发文本插删并确定同隙次序。Google Docs API 分别提供要求最新版本的 `requiredRevisionId` 和由服务器协调并发修改的 `targetRevisionId`。CodeMirror 的 OT 协作实现会显式映射过期更新。三者都说明协调方式需要成为接口契约。Deve 已有精确文本 parents，可直接在旧版本构造 ops。外部编辑器另受 ADR 0022 约束，以最近成功投影的 `F_B` 为基线，歧义进入候选分支。[Automerge 冲突语义](https://automerge.org/docs/reference/documents/conflicts/) · [Google Docs WriteControl](https://developers.google.com/workspace/docs/api/reference/rest/v1/documents/batchUpdate#WriteControl) · [CodeMirror 协作源码](https://github.com/codemirror/collab/blob/main/src/collab.ts#L143) · [ADR 0022:54](~/gitclone/Deve-Notebook/docs/adr/0022-projection-dialect-and-byte-fidelity.md:54) · [ADR 0025:114](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:114)

## S2-e　回执与可恢复的 `BaseConflict`

**建议 `BaseConflict` 返回原基线和裁决切口，以及按 hunk 配对的两套坐标。** 两个 Frontier 都必须能读回。对文档命令，`current_frontier` 固定裁决时该分支的文档和树。一个精确定义是取当时文档 heads 与树 heads 的并集，再仅去掉在另一项完整账本闭包中已覆盖的项。另列 `text_heads`、`tree_heads`，以便构造下一次请求。这样，即使只发生了目录移动，回执仍能重现拒绝原因。路径和主机本地分支别名只作显示，恢复使用 `RepoId`、`BranchId` 和目标 ID。[docs/work/2.md:102](~/gitclone/Deve-Notebook/docs/work/2.md:102) · [docs/work/2.md:309](~/gitclone/Deve-Notebook/docs/work/2.md:309) · [docs/work/2-s2.md:187](~/gitclone/Deve-Notebook/docs/work/2-s2.md:187)

每个失败 hunk 至少返回 `splice_index`、类型化原因、原请求在 `B` 的 `[lo,hi)`，以及具体失效的 ID 段或间隙。插入点是 `[p,p)`。在 `C` 中分别列出仍存活的目标段、插入其间的异物段和左右锚点。旧 ID 已消失时列入 `missing_ids`，用最近仍可见的两侧旧 ID 或哨兵定位，只把两者之间的范围标为上下文。滑动歧义另列候选起点范围。树状态冲突返回节点 ID 和两版位置。大结果按固定回执分页，字符 ID 可按 `(op,offset,len)` 压缩。[docs/work/2.md:97](~/gitclone/Deve-Notebook/docs/work/2.md:97) · [docs/work/2-s2.md:195](~/gitclone/Deve-Notebook/docs/work/2-s2.md:195)

例如 `B=a🙂bc`，要删 `[1,3)` 的 `🙂b`，`C=Qa🙂Xbc`。回执给出旧间隙 `[2,2)`、当前异物 `X` 的 `[3,4)`、两个目标在当前的 `[2,3)` 和 `[4,5)`。人可以看出冲突只在 `X`，程序也能表达“删原来两个字符，保留 `X`”。若只给当前 `[2,5)`，程序重试就可能把 `X` 一起删掉。

| 结果 | 返回与重发 |
|---|---|
| `committed` | 返回请求顺序的 `OpId` 和 `new/duplicate`。建议 host 命令另存裁决及结果 Frontier，并记录承诺返回的效果，如 `visible_changed=false`。重发原样返回，后来发生的编辑或吊销不改写旧回执。 |
| `rejected` | 返回稳定码和类型化 detail。有失败 op 时给请求内索引，已签名且可识别时给 `OpId`。`BaseNotRepresentable` 给出目标 DAG、精确 parents 数、所需字节与上限。基线不属于当前视图单独编码。整批零 op 入账，拒绝记录持久化。 |
| `waiting` | 仅用于已签名条目，提交调用列出请求外缺失的依赖。只记 `(key,ID) → digest` 的 claim。状态查询只能答 `waiting`，重发原字节重新裁决。host 构造的命令不会等待未知基线。 |
| 调用错误、`RequestConflict`、`unknown` | 协议、身份绑定或摘要错误返回各自稳定码。同一 `(key,ID)` 配不同摘要得到 `RequestConflict`，保留原记录。`unknown` 表示该库实例无记录。丢回复或恢复到旧备份时，可用原 ID、原键、原字节重发。 |

回执关联 `(RepoId, creating key, request ID, digest)`。CLI 在清理终态 journal 前，须能拿回**整份**原输入。整文文件仍匹配时保留并打印路径，文件已变或输入来自 stdin 时，从 journal 中的原始请求保全副本。位置编辑恢复文件包括所有 splice、原文片段或插入文本、单位、基线和目标 ID。两类均打印路径。用户可按回执 Frontier 只读 `checkout` 对照，修改后的请求使用新 ID。只保留冲突 hunk 或一个临时行号都无法恢复原动作。[docs/work/2-s2.md:137](~/gitclone/Deve-Notebook/docs/work/2-s2.md:137) · [docs/work/2-s2.md:214](~/gitclone/Deve-Notebook/docs/work/2-s2.md:214) · [docs/work/2.md:511](~/gitclone/Deve-Notebook/docs/work/2.md:511) · [ADR 0024:218](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:218)

`git merge-file --diff3` 和 GNU `diff3` 可供人同时比较共同祖先与两个修改版本。旧实现也保留了 `base/local/remote` 和冲突片段，另有同隙插入回归样例。S2 可以沿用三方展示，同时用 Frontier 和 `CharId` 提供机器重做需要的信息。Obsidian Sync 提供自动合并 Markdown 或单独保留冲突文件两种方式，也是草稿恢复的产品先例。[Git merge-file](https://git-scm.com/docs/git-merge-file) · [GNU diff3](https://www.gnu.org/software/diffutils/manual/html_node/diff3-Merging.html) · [legacy/v0 · merge/engine.rs:38](https://github.com/Develata/Deve-Notebook/blob/85e6554f1768a1274637a281adcd715be6e6f01a/crates/core/src/ledger/merge/engine.rs#L38) · [legacy/v0 · merge/tests.rs:58](https://github.com/Develata/Deve-Notebook/blob/85e6554f1768a1274637a281adcd715be6e6f01a/crates/core/src/ledger/merge/tests.rs#L58) · [Obsidian Sync 冲突处理](https://obsidian.md/help/sync/troubleshoot)

## S2-f　`auth_deps` 与治理 heads

**建议 host 检查全部已接纳的相关治理事实，签入满足本 op 所需的最小因果依赖。** 不要求每次按键携带仓库治理 heads。具体分两步：

1. 单写者在当前状态按签名键、作者、分支、能力、租约和已接纳的吊销筛选 grant。按 §1.3 在合格候选中选因果上没有更晚候选者的一项，并以最小 `OpId` 打破并列。查当前吊销用 `revocations_by_grant`。先前失败试算里的吊销不算，已记录终态的重发先返回原回执。
2. 从选中 grant、文档创建 Move 及该类 op 必要的其他见证开始。已由 `parents` 或另一必要见证的 `ledger_past` 覆盖者省去，其余排序写入 `auth_deps`。树节点创建、redo 目标等明确要求在 `replay_past` 的引用仍须由自身 DAG 的 parents 满足。[docs/work/2-s2.md:83](~/gitclone/Deve-Notebook/docs/work/2-s2.md:83) · [docs/work/2-s1.md:153](~/gitclone/Deve-Notebook/docs/work/2-s1.md:153) · [docs/work/1b-b5.md:369](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:369)

**可验证性的边界。** peer 能验证签名者承诺的因果过去。它不能从这个签名证明 host 当时已经收到了哪些其他头，也不能从一个缺席的签名证明 host 曾拒签。即便携带“全部 heads”，不诚实的签名者仍可漏报一个。对实际拒签，终态回执可列出所选或候选 grant 和已接纳的吊销 OpId。P5 则应在同一存活 host 上验证吊销提交后的签名次数为零。[docs/work/2.md:345](~/gitclone/Deve-Notebook/docs/work/2.md:345) · [docs/work/2.md:449](~/gitclone/Deve-Notebook/docs/work/2.md:449) · [ADR 0024:156](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:156)

两个向量足以区分这些方案：

- B5 的 `e1` 用 `{t0}` 作 parents，用 `{g7}` 作 `auth_deps`。`g7` 可达更新的文本 `tX`，删除位置仍在 `{t0}` 解释。`e1b` 额外直列已经可达的创建 Move，也有效，host 可以省掉这 32 字节。[docs/work/1b-b5.md:463](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:463)
- `r` 已吊销唯一合格 grant `g`。host 收到旧基线命令，无论有无 `--merge` 都拒签。一个已签名且与 `r` 并发的 op 可由 B5 接纳。若其过去包含 `r`，则得到 `Unauthorized{Revoked}`。若吊销的是别的 grant，仍可使用独立合格的 `g`。[docs/work/1b-b5.md:373](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:373)

携带全部 Repository DAG heads 还会包括 Anchor，并可能间接牵入无关文档。仅携带所有 `Grant/Revocation` 的极大元能缩小范围，但仍会让缺少无关治理 op 的 peer 发生 `MissingDependency`。每增加一个直接 ID 花 32 字节。S1 的 `L` 沿两组依赖，`R` 只沿 parents，`auth_deps` 不提供链延伸。某 grant 的吊销涉及 `r` 条链、op 有 `d` 个直接依赖时，验证要做 `O(d·r)` 次探测。全头方案增加了体积、等待和索引工作，却仍无法证明接收集合完整。[docs/work/2-s1.md:227](~/gitclone/Deve-Notebook/docs/work/2-s1.md:227) · [docs/work/1b-b5.md:224](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:224) · [ADR 0025:170](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:170)

## S2-g　`lease_term` 的时间含义

**建议所有者将非零值定为绝对到期时刻，单位为 Unix UTC 秒。现有文档不足以推出这个解释。** B5 只固定 `u64`、秒、零表示无期限，以及验证者不读时钟。最有辨识度的反证是冻结夹具 `g3` 填了 `3600`，很像“一小时”，但夹具验证的是 `r3` 是否在写入的因果过去，从未给出起算时刻。S1 的本地接收时间另有专门字段，单位还是毫秒。[docs/work/1b-b5.md:365](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:365) · [docs/work/1b-b5.md:460](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:460) · [docs/work/1b-b5.md:471](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:471) · [docs/work/2-s1.md:113](~/gitclone/Deve-Notebook/docs/work/2-s1.md:113)

建议签名谓词为 `term == 0 || now_unix_seconds < term`。等号即到期，无宽限期。所有者 CLI 可以接受“1 小时”作为输入，在签发 grant 时把它换算为绝对秒并显示截止时间。host 在签名前排除已到期 grant，仍有其他合格 grant 时按 S2-f 选择。只剩到期 grant 时，返回本地签名拒绝 `SigningLeaseExpired{grant,expires_at}` 并保住草稿。多 op 命令若在签名途中跨过期限，丢弃私有试算，整批零提交。非零租约遇到不可用的时钟时，报告时钟错误。

例如 `term=1_800_000_000`，仅有该 grant 时，前一秒可签，恰到该秒即拒签，新 host 恢复后使用同一个截止值。`term=0` 无须比较时钟。已有签名仍走 B5。所有者要使到期成为可复制的账本事实，应由持根钥的 CLI 提交点名该 grant 的 `Revocation{LeaseExpired}`。普通 host 不持根钥。单机时钟回拨的误差在根签吊销前仍属于签名端的信任边界。[docs/work/2.md:95](~/gitclone/Deve-Notebook/docs/work/2.md:95) · [docs/work/1b-compaction.md:81](~/gitclone/Deve-Notebook/docs/work/1b-compaction.md:81) · [ADR 0024:146](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:146)

相对“首次收到”起算会让晚到副本得到一段新租期。相对“根签发”起算需要可信的起算时间，而 v1 没有签入 `issued_at`。Kubernetes 的时长有对应的 `renewTime`，etcd 的 TTL 有集群跟踪 keepalive。这里可借鉴 RFC 7519 `exp` 的绝对时间表达。若历史签发者已经给非零值赋予 TTL 含义，应由所有者处理那些 grant 的续签，不能把 `3600` 静默改读为新的 TTL 或自动重写原件。增加签名时间字段、让 peer 按墙钟拒绝 op 都越过格式冻结。[Kubernetes Lease](https://kubernetes.io/docs/reference/kubernetes-api/coordination/lease-v1/) · [etcd Lease API](https://etcd.io/docs/v3.5/learning/api/#lease-api) · [RFC 7519 §4.1.4](https://datatracker.ietf.org/doc/html/rfc7519#section-4.1.4) · [ADR 0025:116](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:116)

## S2-h　过期基线上的树命令

**建议在 `B` 解析 ID，在 `C` 比较命令真正要改的字段，通过后以当前分支的树 heads 构造 `Move`。** 这里使用当前树 parents 有明确理由。v1 的 Move 每次同时写入 `(new_parent,name)`。旧 rename 若照抄旧 parent，会把别人刚移动的节点搬回去。旧 move 若照抄旧 name，会抹掉别人刚做的重命名。对当前树做字段检查再生成完整 Move，可以避免这两种覆盖。[docs/work/1b-b5.md:175](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:175) · [docs/work/2.md:333](~/gitclone/Deve-Notebook/docs/work/2.md:333)

| 命令 | 建议前置条件和结果 |
|---|---|
| `create(parent,name,kind)` | 在 `B` 解析目录 ID。在 `C` 仍须为 `ROOT` 或从 `ROOT` 可达的目录。目录搬家或改名可通过，创建仍落在该 ID 下。目标名被另一节点占用则拒绝，并给出占用者 ID。创建身份来自 `Move(New)` 的 OpId，重发从 receipt 取回原 ID。 |
| `rename(n,new_name)` | `n` 当前应可达。若 `C.name == new_name`，返回目标已达成，零 op。否则要求 `C.name == B.name`，以 `C.parent` 和新名字发 Move。并发搬家可通过，并发改成第三个名字则冲突。 |
| `move(n,dst)` | `dst` 按 ID 当前仍是可达目录。若已在 `dst`，返回目标已达成。否则要求 `C.parent == B.parent`，保留 `C.name`。并发改名可通过，并发搬到第三处则冲突。若接口让调用者同时指定新名，两项都要检查。 |
| `delete(n)` | 发 `Move(Existing(n),TRASH,C.name)`。对仍存活的源检查 `(parent,name)` 均与 `B` 相同。对目录，我建议额外拒绝 `Desc_C(n) \ Desc_B(n)` 非空的删除，避免连带隐藏基线后才移进来的节点。原有子文档的正文变化不构成树冲突。目标已经在回收站则零 op 成功，回收站里同名对象不妨碍删除。 |
| 恢复 | 普通旧 move 不能把刚进回收站的节点拉出来。用户从已显示该节点在回收站的基线，按 ID 把它移到存活目录，就是显式恢复。移向 `TRASH` 的普通 move 使用 delete 的前置条件。 |

**名称与环。** 路径在解析时有多个匹配就返回 `AmbiguousPath` 和排序后的全部候选 ID。解析成功后，同名新节点不会改变原请求的目标。建议本地 create、rename、move 拒绝新制造的同目录精确同名，排除节点自身。已存在的重名照常列出，按 ID 可以操作。大小写折叠和文件系统消歧留给投影。目标为自己或自己的当前后代时，host 返回 `WouldCreateCycle`。来自不同 peer 的合法 Move 仍由内核排序，跳过成环操作并保留其历史。[docs/work/1a-semantics.md:68](~/gitclone/Deve-Notebook/docs/work/1a-semantics.md:68) · [docs/work/1a-semantics.md:77](~/gitclone/Deve-Notebook/docs/work/1a-semantics.md:77) · [docs/architecture.md:95](~/gitclone/Deve-Notebook/docs/architecture.md:95) · [复制树 Move 原论文](https://martin.kleppmann.com/papers/move-op.pdf)

三个验收向量：

- `B` 有 `A/n(x)`。他人将 `n` 移到 `D`，旧请求 `rename(n,y)` 得 `D/n(y)`。反过来，他人先将 `x` 改为 `z`，旧请求 `move(n,D)` 得 `D/n(z)`。若 `D` 被移入回收站则拒绝，若 `D` 仅搬到另一存活目录则通过。
- `/old` 原为目录 `id1`，后来 `id1` 进回收站，新目录 `id2` 占用 `/old`。先前解析好的 `delete(id1)` 返回已删除，`id2` 及其子树完全不动。旧实现虽然在锁内复查，却在 `NodeTarget` 中丢掉了查出的 `node_id`，目录比较只剩 `kind` 与可空 `doc_id`。这正是 A2 应用真实替换目录测试的原因。[legacy/v0 · docs/node_target.rs:26](https://github.com/Develata/Deve-Notebook/blob/85e6554f1768a1274637a281adcd715be6e6f01a/apps/cli/src/server/handlers/docs/node_target.rs#L26) · [legacy/v0 · docs/delete.rs:77](https://github.com/Develata/Deve-Notebook/blob/85e6554f1768a1274637a281adcd715be6e6f01a/apps/cli/src/server/handlers/docs/delete.rs#L77) · [docs/work/2.md:502](~/gitclone/Deve-Notebook/docs/work/2.md:502)
- `B` 中 `A`、`D` 为兄弟。裁决前 `D` 已移到 `A` 下，旧 `move(A,D)` 拒绝。若两个 peer 从共同基线各自签出相反方向的 Move，则两条都可入历史，各副本按相同顺序得到无环树。[docs/work/1b-undo.md:243](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:243)

要求整棵树头完全相等会让别处改名阻塞本次命令。只按路径重查会误伤替换目标。旧版批处理曾在事务内要求整个 ledger head 不变，适合作为粗粒度对照。Syncthing 和 Dropbox 对各自文件系统命名冲突分别采用报告或消歧副本。Deve 的账本保留双方 ID，命令层和投影层可以各自处理歧义，无须给 B5 增加兄弟唯一性或环拒绝规则。[legacy/v0 · prepared_change_batch.rs:181](https://github.com/Develata/Deve-Notebook/blob/85e6554f1768a1274637a281adcd715be6e6f01a/crates/core/src/ledger/manager/prepared_change_batch.rs#L181) · [Syncthing 冲突规则](https://docs.syncthing.net/users/syncing.html#conflicting-changes) · [Dropbox 文件夹和文件名冲突](https://help.dropbox.com/organize/case-conflict)

## 建议调整已接受计划的三处文字

1. **Q9 明写替换的边界例外。** 纯删除允许两侧插入都存活。单字符替换若两侧旧间隙都失效，默认应拒绝。A1 的“提交在新基线上”也宜写清为“合入当前视图”，以免实现把旧数字位置直接用到当前文本。[docs/work/2.md:27](~/gitclone/Deve-Notebook/docs/work/2.md:27) · [docs/work/2.md:99](~/gitclone/Deve-Notebook/docs/work/2.md:99)
2. **把裁决切口和原样重发列为 S1/S2 的共同验收。** 文档读取要能指明所见树版本。若承诺在成功回执中返回结果 Frontier 或效果警告，须在同一事务保存相应数据。S1 草案目前给 `committed` 只存 op 列表和去重标志。用“提交之后再改一次，再重发原请求”可以直接测出差异。[docs/work/2-s1.md:127](~/gitclone/Deve-Notebook/docs/work/2-s1.md:127) · [docs/work/2-s2.md:191](~/gitclone/Deve-Notebook/docs/work/2-s2.md:191)
3. **把非零 `lease_term` 的单位原点和到期等号交所有者明决。** 若采用绝对 Unix 秒，同步更新签发界面和 §1.3 的 grant 候选筛选，并分别测试“诚实 host 已停签”和“peer 仍按因果过去验签”。现有 `3600` 夹具只能证明后者。[docs/work/2.md:345](~/gitclone/Deve-Notebook/docs/work/2.md:345) · [docs/work/2-s2.md:88](~/gitclone/Deve-Notebook/docs/work/2-s2.md:88) · [docs/work/1b-b5.md:471](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:471)

## §3 Round 2: Claude's reply and Codex's answer

Claude conceded S2-a, S2-b, S2-d, S2-f and S2-h to round 1, noted that S2-c and S2-g already agreed, and put three points back:

- **R1.** Must a committed receipt store a result Frontier, or is `heads(B ∪ ops)` always a valid next base, given `auth_deps` witnesses `B` may lack? Claude proposed only an optional typed `detail` on committed records.
- **R2.** Is one minimal Frontier of the document's and the tree's heads enough as a command's base, given G9 and the containment check?
- **R3.** Anything else in Claude's positions that is wrong.

Codex's answer, verbatim:

### R1　成功回执只需增加可选的 `detail`

**`heads(B ∪ ops)` 可以作为下一条命令的合法基线。** 这里的 `heads` 按完整账本因果关系取极大元。设 `L` 是沿 `parents ∪ auth_deps`、包含起点的闭包，则 `L(heads(B ∪ ops)) = L(B) ∪ L(ops)`。提交时，原基线和回执中的每个 op 都已接纳，其全部依赖也已接纳。因此，在保有这次提交的同一仓库、同一分支上，即使授权见证晚于 `B`，这个 Frontier 仍能读回。客户端无需预先持有见证。[docs/work/1b-b5.md:224](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:224) · [docs/work/1b-b5.md:319](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:319)

冻结向量说明了下一次位置编辑该用哪份正文。`B={t0}` 显示 `ab`。`tX` 在开头插入 `X`，授权 `g7` 依赖 `tX`。`e1` 以 `{t0}` 为 `parents`、以 `{g7}` 为 `auth_deps`，删除旧 `b`。续写 Frontier 是 `{e1}`，读到的正文是 **`Xa`**。若客户端按自己推算的 `a` 继续发 `Delete(0,1)`，就会删掉 `X`。因此，只持有 ID 的客户端可以把 `B ∪ ops` 交给 host 归约，读回该版本后再定位。本轮用已有测试二进制复跑了 `s5_1_on_its_cut`，通过。[docs/work/1b-b5.md:465](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:465) · [crates/deve-ledger/tests/ledger_scenarios.rs:205](~/gitclone/Deve-Notebook/crates/deve-ledger/tests/ledger_scenarios.rs:205)

**我赞成成功回执省去裁决切口和结果 Frontier。** 这个选择的边界在零 op 时最清楚。别人已把 `x` 改名为 `y`，旧请求返回“已达成”，公式仍给出显示 `x` 的原基线 `B`。若接口承诺返回提交瞬间的实际视图，就须同事务保存那个切口。按本轮提案，同事务保存有序 `OpId`、`new/duplicate` 和承诺返回的 `detail` 即可，包括效果、无法从 ops 推出的 ID，以及成功 `--merge` 若要报告的重叠。后者可用 `B` 坐标或稳定 ID 表示。`detail` 应自带可识别的类型，因为 `request.status` 只有请求 ID 和摘要，也要能原样返回结果。[docs/work/2-s1.md:135](~/gitclone/Deve-Notebook/docs/work/2-s1.md:135) · [docs/work/2-s2.md:173](~/gitclone/Deve-Notebook/docs/work/2-s2.md:173) · [docs/work/2-s2.md:209](~/gitclone/Deve-Notebook/docs/work/2-s2.md:209)

### R2　请求携带一个联合 Frontier 就够

**同一读快照产生一个 `base`，足以支持 S2-b、S2-e 和 S2-h。** 取该分支视图中目标文档和整棵树各自沿 `parents` 的 heads，记为 `D`、`T`，令 `F = heads_L(D ∪ T)`。纯树命令只需 `T`。每个应读到的文档或树 op 都能从相应的头沿 `parents` 到达。归约删去的头仍能从保留的头沿账本依赖到达，而原快照已对这些依赖闭合。因此 `view(L(F), branch)` 精确还原这份正文和这棵树。S2-b 据此比较同一 ID 在 `B` 和当前树中的归属。S2-e 在 `BaseConflict.detail` 中另存裁决时同法取得的 `F_C`。S2-h 比较两版树的相关字段，通过后用当前树 heads 构造 `Move`。[docs/work/1b-b5.md:334](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:334) · [docs/work/2.md:311](~/gitclone/Deve-Notebook/docs/work/2.md:311) · [docs/work/2-s2.md:198](~/gitclone/Deve-Notebook/docs/work/2-s2.md:198)

- **包含性按历史检查。** 在请求绑定的仓库和分支上，显式给出的文档、树 head 都须已接纳且对该分支可见。旧 head 可以是当前 head 的祖先。未知 ID 或另一提案独有的显式 head 应拒绝，不能先滤掉再通过检查。对合法 head 则先取完整账本闭包，再做分支过滤，途经的治理见证可以没有分支视图。[docs/work/2-s2.md:170](~/gitclone/Deve-Notebook/docs/work/2-s2.md:170) · [docs/work/1b-b5.md:319](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:319) · [docs/work/1b-b5.md:506](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:506)
- **G9 按实际待签 op 检查。** host 从还原后的视图重新取目标 DAG 沿 `parents` 的 heads。上例的联合 Frontier 只有 `{e1}`，下一笔文本 op 的精确 `parents` 却是 `{e1,tX}`。直接从请求集合里筛文档 ID 会漏掉 `tX`。若精确 parents 连同 `auth_deps`、载荷和其余字段使 body 超过 1,048,576 字节，签名前返回 `BaseNotRepresentable` 并保留草稿。联合 Frontier 的元素数不能代替这个检查。[docs/adr/0025-op-v1.md:111](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:111) · [docs/adr/0025-op-v1.md:172](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:172)

### R3　立场稿还需修正三处

- **S2-c 的 `document heads` 用词过窄。** 应写“基线中目标 DAG 的 heads”。树的 `Undo` 和 `Revert` 使用基线的树 heads。[Claude 立场稿:18](~/gitclone/Deve-Notebook/.handoff/2026-12-02-s2-study-claude-positions.md:18) · [docs/work/1b-b5.md:292](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:292)
- **S2-e 的单个当前区间不足以表达部分冲突。** 目标已消失时应给出缺失 ID 或可定位的两侧锚点。整文 `aa → a` 遇到两字之间的并发插入时，应报告两个候选旧起点 `{0,1}`。单给 `slide ambiguous` 会丢掉 Q9 要求报告的滑动范围。[Claude 立场稿:34](~/gitclone/Deve-Notebook/.handoff/2026-12-02-s2-study-claude-positions.md:34) · [docs/work/2.md:99](~/gitclone/Deve-Notebook/docs/work/2.md:99)
- **S2-h 的“同名只来自并发”有串行反例。** 在同一目录依次把节点 `a` 改为 `b`，新建另一个 `a`，再撤销第一次改名。两个不同 ID 此时都叫 `a`，每一步都有明确的先后顺序。按路径解析仍应返回 `AmbiguousPath`。[Claude 立场稿:52](~/gitclone/Deve-Notebook/.handoff/2026-12-02-s2-study-claude-positions.md:52) · [docs/work/1b-undo.md:168](~/gitclone/Deve-Notebook/docs/work/1b-undo.md:168) · [docs/work/1a-semantics.md:81](~/gitclone/Deve-Notebook/docs/work/1a-semantics.md:81)
