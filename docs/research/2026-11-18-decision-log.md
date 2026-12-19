# Deve-Notebook re-architecture — decision log

Status legend: **Decided** (owner confirmed in discussion) · **Leaning** (proposed, not yet confirmed) · **Open**.

## Decided (2026-11-18)

- D1 Treat the re-architecture as its own large project, driven mainly by agent self-iteration. No release exists, so arbitrary breaking refactors and outright deletion of unwanted code are allowed.
- D2 An append-only, attributed operation log ("ledger") stays the sole authority. Reason: full history must be preserved.
- D3 Multiple humans and multiple agents edit the same documents concurrently. Sync-layer merge is automatic and deterministic; conflict handling moves to the review layer (agent proposals on branches, human review, stale-base → agent rebases/redoes).
- D4 Must-have product capabilities: per-change attribution (human / which agent / external editor / plugin), per-actor undo, agent edits on a branch → human review → merge.
- D5 Topology: peer-symmetric P2P protocol. Deployment is server-first (server = always-on peer with relay/backup/web hosting), but serverless LAN-only P2P must also work; NAT traversal is delegated to existing tools (Tailscale, frp, …).
- D6 Named commit anchors stay first-class and are the compaction boundaries. Fine-grained ops between old anchors may be compacted to their net change (composition in the edit groupoid), only on causally stable regions; surviving text keeps per-character attribution. A recovery path for long-offline peers is required.
- D7 Native desktop and mobile apps, without WebView: a self-drawn lightweight shell in the style of StickyMD (winit / softbuffer / tiny-skia / cosmic-text / comrak / ratex). Browser access to a server deployment is still needed.
- D8 Math rendering: KaTeX → RaTeX.
- D9 AI chat leaves core and becomes a plugin (user-configured API; chat and agent capabilities).
- D10 Own internal sync/version-control protocol. Git bridge = import / export / mirror into the Git ecosystem, never authority.
- D11 Agent access: native MCP server and a CLI, both open to agents, plus a skill document for agents.
- D12 CRDT foundation: open to a custom design; broad survey running (brief: `2026-11-18-crdt-research-brief.md`).
- D14 (**iOS part replaced by D58, 2026-12-17: iOS and iPadOS are targeted.**) Target platforms: native Windows, macOS, Linux, Android (iOS not targeted — confirmed by owner; Android testing on the owner's physical device, no emulator); a server deployment reachable from the internet via browser; Docker Compose deployment. The owner is fine with building the native client ourselves over time; the UI spike informs the foundation choice, it is not a gate on going self-built.
- D15 CRDT core accepted as L7, with every recommendation in the report's §6: (6.1) hot-layer compaction + signed raw ops in a cold archive (server by default); physical deletion only as a per-repo "forget" policy; (6.2) offline rejoin both ways — exact rejoin from the archive, else a snapshot-rebuilt proposal for review; (6.3) compaction epochs sealed by the owner key (server executes; owner device on LAN-only; owner absent → editing continues, irreversible reclaim pauses); (6.4) FugueMax; (6.5) in-house engine, Loro only as oracle/fallback under the report's conditions; (6.6) external saves auto-merge with overlap flagged for review, falling back to a review branch when the diff is ambiguous; (6.7) undo of a delete restores the original element (un-delete), concurrent deletes need every delete undone.
- D16 Native UI: self-drawn stack (StickyMD lineage: winit + softbuffer + tiny-skia + cosmic-text + comrak + ratex). Dioxus Native is not adopted. Aim for an all-Rust Android path (no Java source of our own) — feasibility under investigation. Build incrementally, piece by piece.
- D17 Documents under `docs/` are updated progressively as the work proceeds (owner, 2026-11-19): each roadmap phase rewrites or retires the legacy chapters it replaces, rather than freezing or discarding `docs/` wholesale. Which doc layers survive long-term is still open.
- D18 Legacy code: early delete (owner, 2026-11-19). The legacy implementation is preserved on branch `legacy/v0`; `main` drops it in Phase 0 after the owner approves the concrete deletion list. Supersedes L4.
- D19 Lightweight governance (L6) approved together with the Phase 0 deletion list (owner, 2026-11-19): short root AGENTS.md / CLAUDE.md pointing at docs/architecture.md and docs/roadmap.md, executable gates per work item, owner approval for new concepts/invariants, op-format changes and crate dependency direction. The plan_ref / registry / baseline machinery is retired with the legacy code.
- D20 WYSIWYG live rendering is the editor's first-priority and default mode (owner, 2026-11-19; this was already the legacy product's first priority, its "Hybrid Decoration"): Markdown is rendered in place while editing, with the raw syntax of the element under the caret revealed; source / split / preview remain as secondary modes. Markdown source stays the only edited text (no rich-text model). Recorded as ADR 0021.
- D21 Math is first priority (owner, 2026-11-19). Rendering recognizes `$…$`, `$$…$$`, `` $`…`$ `` / ```` ```math ````, and also `\(…\)` / `\[…\]`, which AI-generated content uses heavily (accepting that a CommonMark-escaped `\(` then reads as math). Generated text uses only the `$` forms. A one-click command, ported from StickyMD's `$` action, converts `\(…\)` / `\[…\]` to `$…$` / `$$…$$` so files converge on the standard form. Details: `2026-11-19-stickymd-sharing.md`, `2026-11-19-competitor-survey.md` §1.5.
- D22 No shared repository with StickyMD (owner, 2026-11-19; resolves O6). Owner's criterion: only modules whose design is fully identical on both sides may be shared; a module-by-module review found none (`2026-11-19-stickymd-sharing.md`). Deve-Notebook is tailored to its notebook form and ports StickyMD logic deliberately, with provenance and tests (math engine and the delimiter conversion first).
- D23 Product rules of ADR 0022 r3 (owner, 2026-11-19). The ADR itself stays Proposed. The owner confirmed:
  - Remote resources are never fetched automatically. A remote image shows its alt text and URL until an explicit load action.
  - `mailto` links activate on an explicit gesture.
  - A mid-line `\[x\]` converts in place to `$$x$$`, as an exception to the rule that generated `$$` stands on its own line.
  - Whitespace at `$` math boundaries means Unicode `White_Space`, including U+00A0 and U+3000. The adapter corrects comrak's ASCII-only test.
  - With duplicate footnote definitions the first wins, and later ones are shown as literal source.
  - Network-path references (`//host/…`) and relative paths that resolve outside the repository are shown but not activatable.
  - Non-UTF-8 recovery: bytes at the file's path resume automatically once the file is valid UTF-8 again; bytes in the backup path resume only through explicit recovery.
- D24 ADR 0022 accepted at r5 (owner, 2026-11-19), after four GPT-6.2 reviews. The owner also decided how a lone `=` line inside display math is read: CommonMark block structure comes first, so `$$`, `1`, `=`, `2`, `$$` is an H1 and a paragraph, as in comrak. The conversion command's equals-line join repairs such sources; the adapter does not change block structure.
- D25 Remote client mode for native desktop and Android (owner, 2026-11-19; ADR requested 2026-11-20). Besides the full mode, a native app can skip the local host and connect to `deve serve` with a URL and account credentials, behaving like the normal app. ADR 0024 (Proposed) records the design. Its details are Claude's recommendation awaiting confirmation: one client protocol over IPC and WS, device-key signing on the device, read-only while disconnected with in-memory resend, and no on-disk ledger. Revised by D26 (2026-11-21): the in-memory resend became an on-disk outbox.
- D26 ADR 0024 revised after a GPT-6.2 adversarial review (owner, 2026-11-21). The owner accepted Claude's two recommendations. (a) In v1 a remote-mode device trusts the server for reads: the server can never sign for the device or alter its signed ops, but it decides what text the device sees at a Frontier. Verifiable snapshots from owner-signed epoch manifests are later hardening. (b) Remote mode keeps a small outbox of signed, unacknowledged writes in the app's private storage, deleted on acknowledgement, so Android process death loses nothing that reached the outbox (signing and the outbox write form one step); this is not a ledger. A consequence recorded in r3 (2026-11-21, after a second review): with no local ledger, the device also trusts the server's acknowledgements, since it deletes its copy once a write is acknowledged. The other review fixes are in the revised ADR (r2, then r3 after the second review), which stays Proposed: membership, leases and rejoin for remote devices; root-key enrolment with a fingerprint check; A1-style resend gates; a no-local-backend gate; protocol versions and per-command authorization; Frontier-bound snapshots and subscriptions; switching that leaves other host clients alone. Still open: the Android Keystore fallback and minimum version, where the owner key lives when only remote devices exist, and the terminal panel in remote mode.
- D27 Parallel implementation of decided parts (owner, 2026-11-21). While the owner, Claude and Codex settle open details, Claude designs the skeleton for parts that are already decided and dispatches subagents to implement them in parallel. The first batch is Phase 1a (ADR 0017 Accepted), tracked in `docs/work/1a.md` and specified in `docs/work/1a-semantics.md`: writers own disjoint files on their own branches, and a `deve-crdt` change lands only after Claude reruns the gates and a cross-model review passes (AGENTS.md).
- D28 Keep FugueMax; Loro is an oracle only (owner, 2026-11-22). Phase 1a W5 found that Loro 1.18.0 orders concurrent inserts like plain Fugue, not FugueMax. It differed from FugueMax on 69 of 4,500 generated histories and on the Fig. 7 fixture with swapped IDs, and never from plain Fugue. The deciding rule is in `loro-internal` `crdt_rope.rs`: an origin counts as the right parent only when it shares the new character's left origin. The owner kept FugueMax, the unique maximally non-interleaving order ([F] Theorem 10, with a Lean certificate), over regaining Loro as a fallback. ADR 0017 is amended: the fallback materializer is withdrawn, and Loro serves as an oracle only where FugueMax and plain Fugue agree.
- D29 Phase 1b plan accepted (owner, 2026-11-22). The owner accepted `docs/work/1b.md` and every default of F1–F15. This is acceptance for implementation, not the format freeze, which stays B7. F11 and F12 remain open to the ADR 0024 r3 review and the undo and compaction specs. Those specs need cross-model review and owner sign-off before implementation.
- D30 Phase 1b owner checkpoint (owner, 2026-11-22). The owner accepted every default of the checkpoint in `docs/work/1b.md`, after both specs were rejected twice by cross-model review and ADR 0024 r3 came back BLOCK. (1) Undo horizon freezes: no control op, direct or through a `Revert` chain, changes the undo state of a primary op below the horizon, so an undo older than the horizon cannot be redone. (2) A version below the latest seal can be named only by referencing its original anchor. (3) Redo is a `Revert` of specific undo ops; this replaces B3's earlier wording "undo of undo". (4) F12 adds `Undo`, `Revert`, `AdoptionReceipt` and `ArchiveReceipt`, and folds membership and lease into grants and revocations. F7: a creating move encodes `child = New`, and the node ID is derived after hashing. (5) D26 is narrowed: remote mode loses nothing that reached the outbox; an edit signed but not yet persisted may be lost. (6) ADR 0024 is revised to r4 now. This item had no stated default; Claude read the acceptance as "revise now", since F15 requires it before the freeze.
- D31 Epochs move to rules version 2 (owner, 2026-11-22; option B of `docs/work/1b.md`). Four cross-model rounds on the compaction protocol kept finding new classes of blocker, and a separate assessment found that v1 ops need no epoch fields for later compaction if every signed original is kept. Op v1 therefore freezes without the epoch protocol: `Barrier`, `EpochManifest` and `ArchiveReceipt` are reserved kinds and invalid under rules v1; rules v1 keeps every signed original and does no hot-layer reclaim; the undo horizon is empty. A version-monotonic rule is added: no dependency of an op (own-DAG parent or `auth_deps`) may carry a higher rules version than the op, and a replica that meets an unknown version stops admitting and materializing what depends on it. Rules v2 introduces the epoch protocol, designed with a model-checked protocol model first; spike 3 becomes its gate and must pass before the first release (Phase 5b). Accepted costs: ADR 0017's freeze gate and the roadmap's Phase 1b gate are amended; under v1 an op signed with a stolen key concurrently with its revocation is never bounded (a stated v1 product limit, removed by v2 before release); disk grows without reclaim until v2.
- D69 Three changes after P5-6 step 1 (owner, 2026-12-19; "Approve all three"). (1) The session's author is bound when the session opens and stays for its lifetime, as S2 §1.2 already says; step 1 derived it again at each command's cut. `Engine` gains an opaque session that holds the key and the optional author, and `Engine::command` takes it. S2's text does not change. Grant selection still runs at the cut, so no command is signed under a revoked or expired grant. A session opened before the first grant has no author until the client reconnects. `session.bind` back to the host's own key keeping the author read at open is P5's recommendation; P6's spec settles it. (2) `Engine::settle_command` is compiled only under `testkit`: it skips the command's session, author and grant checks, and no product code calls it. (3) Errata to `docs/work/2-p5.md`: the paragraph on `scripts/check-product-features.sh` under "Acceptance commands" and one clause in 6b's layer 3 describe the landed script (JSON evidence, whole root lines) instead of the research text. (1) and (2) are one commit with a cross-model review, and land before step 3 (`doc.edit`), because every later command takes the same session argument.
- D68 No performance measurement before the editor exists (owner, 2026-12-17; "停，记 D68"; amends D59, D65 and D66). The owner: design the architecture and choose suitable algorithms first; measuring this early is slow and too local. (1) The desktop probe stops at step 2's rehearsal. The M2 latency campaign in the `deve-probe` VM is not run: it would measure another program (StickyMD), and VM latency does not stand for the host. The clone, the scripts and the rehearsal receipts are kept, and the results say "rehearsal only, no M2 data" (`experiments/ui-spike/results/RESULTS.md`). (2) The input probes (desktop, browser, Android, iPad) no longer run in parallel now. They run in Phase 6a's interface design, before the composition interface is frozen, and record what each platform's input method sends (ranged replacements, UTF-16 against UTF-8 offsets, composition over a selection, remote edits during composition) as design input, not as performance metrics. The feasibility checks in the Android and iPad probes (an all-native dex, winit on iPadOS) move with them. (3) The live-render spike ends with stage B; its real-machine M2 runs are dropped. (4) Latency is verified once, at 6a's acceptance, on Deve's own editor, by the existing gates (typing and scrolling p99 ≤ 16.7 ms on the 100,000-character document, in live-render, source and paged views). The main line, the acceptance matrix and P5 are unaffected.
- D67 Borrowed tree reads in `deve-crdt` (owner, 2026-12-17; "加"). `MoveTree` gains two read-only borrowed accessors, `node(id)` and `iter()`, that change no existing answer; `deve-ledger`'s `TreeView` passes them through, and `deve-core`'s `tree.list`, tree export and `tree.resolve` pages stop cloning the whole tree (about 100 MB transient per page at 10⁶ nodes, estimated). New `deve-crdt` public surface, as owner item 10 set: under `deve-crdt`'s gates (a property test against `nodes()` on random replays, the wasm build, a fresh cross-model review). Lands after P5-5 merges and before P5-7's `charge` run; the per-commit tree diff keeps its two clones and is measured there.
- D66 Live-render spike, stage B (owner, 2026-12-17; `2026-12-17-live-render-spike/joint-record.md`). Stage B builds, under `experiments/` and outside the main workspace: full comrak parsing per edit with projection and layout only for changed and visible blocks, a document height index, and the paged view's minimal real page breaking with composition across a page break and incremental reflow (no PDF export). Interaction defaults, revisable after trial use: clicking a rendered formula, or Backspace reaching one, first reveals its source and edits there (no whole-formula delete, no TeX position read back from the image); when parsing or a formula is not ready within a frame, the current source shows briefly, the delay to the complete rendering is reported separately, and a stale result never covers newer text. Stage B's results are research evidence only, not a 6a, shell or whole-Deve pass (D59).
- D65 Desktop input probe, step 2 (owner, 2026-12-17; step 1's report is `2026-12-17-desktop-probe/step1-stickymd-evidence.md`). Step 1 found StickyMD's evidence covers real Pinyin on Windows (automated) and on macOS (manual, not on the current build), and macOS event-to-present p99 on 100 KiB and 1 MiB Source documents; it found nothing for Linux, for exactly 100,000 characters typed mid-document, for scrolling, or for candidate-window tracking while scrolling.
  - **Linux:** Wayland is required (Debian 13 GNOME; IBus Pinyin and Fcitx5; XWayland too). Native X11 is only surveyed; whether it is a supported platform for 6b's gates is decided at 6b.
  - **Remote edits during composition** (outside, inside, or removing the composition target) are not a platform question: they move to the 6a composition-interface design, which starts with a Codex study and also uses the browser, Android and iPad probes.
  - **First key after idle:** reported separately, not a hard gate. M2's hard gate stays sustained typing and scrolling, p99 event-to-`present` ≤ 16.7 ms on the 100k document (`experiments/ui-spike/SPEC.md`). StickyMD's macOS VM (Source mode, typing at the end) measured sustained p99 of 9.5–10.8 ms on 100 KiB and 11.3–21.0 ms on 1 MiB across the two run orders, and 24.9–27.1 ms for the first key after 3 s idle.
  - **Order:** the Mac items run first, on this Mac: 100k-character latency, macOS `replacementRange` and the real calls, Unicode boundaries, and real Pinyin composition. Linux and Windows wait until the owner opens graphical sessions on those machines.
- D64 The acceptance matrix takes six things from StickyMD, and the desktop input probe starts from StickyMD's evidence (owner, 2026-12-17; `2026-12-17-acceptance-matrix/stickymd-lessons.md`; the owner signed "A–F 和 sha2 都签" and "先汇总再补缺"). The owner: "我们需要重视自动验收矩阵（可以参考我的 stickymd里面的工作，这对于软件工程来说是一个功能上极好的兜底）".
  - **Added to D61:**
    - **A, the acceptance ladder.** Each row has a `mode` (`automated`, `agent`, `review`, `manual`). A row uses the first level whose check can reject a prepared bad sample; a row at `review` or `manual` says why it cannot move up; changing a row's mode needs the owner. An `agent` row is judged by two independent agents on one run's evidence, and a disagreement goes to the owner.
    - **B, status words** derived from runs only: `RAN PASS`, `REUSED PASS`, `NOT TESTED`, `BLOCKED`, `SKIPPED` (with a reason, never a pass). A manual row passes only on the owner's explicit receipt.
    - **C, input fingerprints with last-success records.** A row's inputs come from `cargo metadata` (the test's package and its workspace dependencies), `Cargo.lock`, `rust-toolchain.toml`, features and profile, the row and the xtask, plus declared repository files the test reads. Matching fingerprints report `REUSED PASS` with the origin SHA; only successes are recorded, in `<git common dir>/deve/acceptance-ledger/`. The phase exit reuses nothing (D63).
    - **D, failure scope:** environment, identity and corrupt evidence fail the whole run; an ordinary row failure affects that row only.
    - **E, evidence binding:** source SHA, toolchain, OS, and a binary's SHA-256 where an artifact matters.
    - **F, shard union:** sharded runs must cover the expected set exactly.
    - The xtask adds `sha2` as a dev dependency for fingerprints; the product already uses it.
  - **Deferred to Phase 6b:** G, driving the real app (input injection, objective IME checks, archived screenshots, serial use of the desktop).
  - **Desktop input probe:** the roadmap's "its IME and latency are untested" (2026-11-19) is out of date; StickyMD has automated real Microsoft Pinyin and WeType on Windows and tested system Pinyin and WeChat input on macOS. The probe first maps the roadmap's questions to StickyMD's existing evidence, read-only, and then fills only the gaps.
- D63 Working rules for implementation (owner, 2026-12-17: "我同意你的建议。以后都用 6.3-astra。" and, on test cadence, "那以后这种少跑吧，真验收的时候再跑，开发阶段有点太浪费时间").
  - **Spec reviews close after round 2.** The blockers still open after the second cross-model round go to the owner in one batch, and the owner decides each; a third round runs only if the owner asks. P5's spec took five rounds, each finding finer points at the same cost.
  - **Short specs.** A part's spec lists its acceptance-matrix rows (D61) and its changes to signed text; it does not restate S1 or S2.
  - **Parallel work starts now** (D59): the desktop input probe and the live-render spike, each in its own worktree; the iPad and Android probes when the owner's devices are available.
  - **Codex model:** every Codex run uses `gpt-6.3-astra`.
  - **Test cadence.** While developing: fmt, clippy and the changed crates' tests. At a part's acceptance: the workspace gates and the part's signed commands; heavy or `#[ignore]` suites only for crates whose inputs changed (source, dependency versions, toolchain, features), in release unless a spec says debug; a deterministic suite on byte-identical inputs cites its earlier passing run. At the phase exit: every heavy suite once, in release, on one SHA.
- D62 The real CLI's journal resend closes in P7 (owner, 2026-12-17; joint record `2026-12-17-acceptance-matrix/joint-record.md`, the P6/P7 item; the owner chose "关闭推到 P7"). P6's acceptance names the real CLI recovering the original receipt from its journal (`docs/work/2.md`, P6, crash points), while the CLI and the journal are P7's (`2-p5.md`, "Not in P5"; G25). P6 closes the transport-level resend with a raw IPC client; the real CLI's journal resend is its own acceptance row, due in P7, and shows as not passing until then. Codex had recommended pulling a minimal CLI slice into P6; the owner kept P6 small.
- D61 The automated acceptance matrix (owner, 2026-12-17; joint record `2026-12-17-acceptance-matrix/joint-record.md`; the owner signed all three items, "三项都签", and chose "Rust xtask" for the tool).
  - `docs/acceptance/flows.toml` is the single source of the binding between flows and their verification. A row is one observable promise at one surface; passing comes only from execution evidence; planned, conditional and unverified rows keep their true state. The matrix is engineering governance, not an architecture concept.
  - The check is a Rust xtask with `cargo-nextest` (pinned, prebuilt) for compiled discovery and per-test results; a run passes only if the expected test set actually ran and passed. It is its own Cargo workspace under `tools/`, so the product dependency graph and the root lockfile do not change; its dev-only dependencies (`toml`, `serde_json`, `quick-xml`) are justified there. The existing fmt, clippy and workspace-test gates stay; a fast matrix check is added, with its cost measured. `AGENTS.md`, the roadmap and the docs track are updated as the record's Q5 proposes.
  - Codex implements it in parts, each with negative controls, and each accepted by Claude's rerun and a fresh Opus review.
- D60 A multi-row, multi-column paged view (owner, 2026-12-17; joint record `2026-12-17-embeddable-libraries/joint-record.md`, item 5; "五项都签"). Paging is an editable derived view, orthogonal to the live, source, split and preview modes: fixed paper, column count, page jump, pan, zoom and export. Column count, zoom and pan change only the arrangement, never the page breaks. Page numbers are never written into Markdown or the signed history. ADR 0021 is amended; `deve-render` owns breaking and page geometry; 6a checks break correctness and the 100k p99 budget, and each shell checks its operations. Default paper, columns and zoom steps are set after trial use.
- D59 Phase order after Phase 2 (owner, 2026-12-17; joint record item 3). The main line stays 2 → 3 → 4 → 5 → 5b. The input probes (desktop, browser, Android, iPad) and the live-render spike run in parallel from now. After P8, a 6a library subset runs in parallel with Phases 3 and 4 and reports only "library passed"; 6a's full gates wait for Phase 3's real published files, remote mode for Phase 5, epoch-related gates for 5b. 6a evidence is reported at three levels: library, platform shell, the whole of Deve. The first-release gates (D31, 5b) are unchanged.
- D58 iOS and iPadOS are targeted; replaces D14's "iOS not targeted" (owner, 2026-12-17; joint record item 2). The iPad input probe starts now and finishes before 6a freezes the composition interface. Phase 8 delivers an iOS/iPadOS client alongside Android, remote mode first (iOS allows no resident host process and no locally downloaded native plugins); a full local peer on iOS is a separate project with its own acceptance. ADR 0016, ADR 0020, ADR 0024's platform scope, `docs/architecture.md` and the roadmap are amended.
- D57 Deve-Notebook is independent; its editor and renderer are embeddable (owner, 2026-12-17; joint record `2026-12-17-embeddable-libraries/joint-record.md`, items 1 and 4; "五项都签"). The owner: "deve-notebook 这边是完全独立的一个项目".
  - Deve's first consumer is its own notebook. An outside consumer decides when it is implemented whether to use Deve; the dependency runs one way, from it to Deve, and Deve schedules nothing for its stages.
  - `deve-editor` and `deve-render` can be linked directly by an outside host. The host supplies document reads and writes, permissions, acknowledgements, history and platform services; Deve's own UI uses the same editing interface and reaches the host through `deve-protocol`. An outside rendering host's dependency tree contains no `deve-core`, `deve-ledger` or `redb`. This changes the dependency statement of `docs/architecture.md` §5 and is recorded in ADR 0026. New crates and bindings are approved per work item.
  - Not decided: whether an outside document's authority is Deve's ledger (the record shows two commit points cannot form one atomic publish); new fenced syntax for components (a Deve dialect decision under ADR 0022 §7 if ever needed). D22 is unchanged.
- D56 Batch 3 authorized and P5's spec signed (owner, 2026-12-16; "Sign all twelve"). The owner signed all twelve owner items of `docs/work/2-p5.md` at r5.1 (`306968508`) as written. P5, the engine (`deve-core`), runs in its eight parts in the spec's order, with P5-1 to P5-3 in parallel. P6 follows P5 (`docs/work/2.md`, "Work items").
  - **Decided earlier and signed here:**
    - item 4 (b): a store that is not initialized accepts only genesis entries (2026-12-15);
    - item 6: S1 is kept as signed (2026-12-15);
    - item 8 (a): diff v1 is an in-house Myers with a work budget (2026-12-15);
    - the B4 design: `init.request` stays untouched, and recovery publishes a separate record (2026-12-16);
    - the move of that recovery to P7 (2026-12-16, "挪到 P7，P5 签字"). Until P7 this is a documented gap, acceptable because nothing ships before P7/P8.
  - **Deferred:** diff v1's `D_max` and `W_max` come from P5-7's `diff` scenario, in a second S2 erratum. Until then, no non-test code can diff. Whether the 768 MB target is met is also measured in P5-7.
  - **Evidence:**
    - cross-model reviews r1 to r5, with the records under `docs/research/2026-12-15-p5-spec-*`;
    - the r5 review covered B1 and B4 only, by the owner's choice;
    - same-model checks only, for the changes made after the r4 review: B2, B3 (`2026-12-15-p5-diff/check-product-features-faults.md`), the seven should-fixes and r5.1's changes.
- D55 D54 narrowed: shared pure rules, independent scheduling (owner, 2026-12-05). Claude had put D54 to the owner without citing the accepted plan's principle (D43; `2.md`, Principles): "The two implementations share only the pure, stateless rules … Past lookup, the scheduling of pending ops and transaction effects stay separate, so the oracle stays meaningful." Codex's review of the P2a spec found the conflict.
  - **Shared:** the stage 7–10 decisions, as pure functions over an `OpId`-keyed probe interface (`stage7`, `views`, `authz`), along with the codec, the signature checks and §B.4's predicates. Each backend answers the probes its own way: the reference by its walks, the store by stored data (P2a) and then by the index (P2b).
  - **Separate in each backend:**
    - past lookup;
    - the fixpoint's scheduling, which in both is one dynamic list in `OpId` order (C3);
    - holds and raises;
    - transaction effects;
    - the kernel replicas' lifecycle.

    The reference therefore stays an oracle for scheduling and persistence.
  - **The refactor of the shared rules** still lands first and alone, with the existing suite unchanged.
- D54 The persistent store shares the reference's B5 implementation (owner, 2026-12-05). **Narrowed by D55.** `1b-b6.md` already names "an eviction seam in `deve-ledger`" as Phase 2's ledger design.
  - **Stages 7–12 are one implementation:** `judge`, `views` and `authz`, over a state seam keyed by `OpId` and shaped as membership probes. The in-memory `Ledger` and the redb store are two backends of it.
  - **The refactor lands first and alone,** with the existing `deve-ledger` suite unchanged and passing.
  - **What the differential tests then check:** the backend, meaning persistence, the fixpoint, holds and the index. They do not re-check the stage logic, which the reference's own suite covers.
  - **P2b's index** answers the same probes.
  - **Rejected:** a second B5 implementation in the store, as B6's prototype had. It kept the oracle independent, but left two implementations to keep in step.
- D53 Batch 2 authorized (owner, 2026-12-04): P2, the persistent ledger, and the rest of P4, identity (`docs/work/2.md`, "Work items"). Each item gets a work-item spec before code, and the plan's cross-model reviews before it lands. Batch 3 waits for the owner (D16).
- D52 S1 and S2 signed off at r5 (owner, 2026-12-03; `docs/work/2-s1.md`, `docs/work/2-s2.md` at `7337063ff`). This closes batch 1's joint cross-model review (record `2026-12-03-s1-s2-joint-review.md`).
  - **The review history:**

    | Round | Codex | Opus |
    |---|---|---|
    | r1 joint review | BLOCK, 13 blockers (5 confirmed on verification) | BLOCK, 1 |
    | r2 re-review | BLOCK, 12 | PASS |
    | r3 re-review | BLOCK, 7 | not run again |
    | r4 fix verification (owner: fixes and delta only) | BLOCK, 5, all in r4's own text | not run again |

    Each fix pass's blockers came from text the previous pass added. The owner signed off at r5 without a further round.
  - **r5 had same-model checks only.** Its fixes rest on P2, P6 and P7's tests, which the specs' §12 and §1.11 list.
  - **Open at sign-off:**
    - **C3:** `Ledger::settle` wakes in `OpId` order. **Closed 2026-12-04** (`2026-12-04-c3-codex-review.md`): three tests, a cross-model review, and S1 errata.
    - **C30:** a trusted cold replay of admitted logs. P2 proves zero re-validation, through a `deve-crdt` entry with property tests and a cross-model review.
    - **Byte vectors** for the record, detail and page layouts. They freeze before any store that is not a test store, so before P4's `init` in batch 2.
    - **The new code strings.** They can be renamed until P5 first records them.
    - **P7:** fsync the parent of a newly created state root. `apps/deve`'s unlock path does not do this yet.
  - **Batch 2** waits for the owner's authorization (D16).
- D51 Two journal and settlement points from the re-review of S1 and S2 r2 (owner, 2026-12-03; record `2026-12-03-s1-s2-joint-review.md`, section 4):
  - **Q-S2-4: ADR 0024 decision 6 stays as accepted.** A `waiting` claim also records the `OpId`s of its ops, removed when the claim turns terminal. An op counts as "seen only in an earlier rejected entry" when it is in the key's `rejected_seen`, is not stored in the ledger, and is in no live `waiting` claim of that key.
    - **Why.** A wrong `waiting` can be abandoned. A wrong terminal `rejected` cannot.
    - **The cost:** a bounded field in a primary record.
  - **Q-S2-3: `abandon` removes only some entries:**
    - an entry whose status is `waiting`, which ADR 0024 allows;
    - an entry that can never be sent: `JournalKeyUnavailable`, `JournalInstanceMismatch` or `JournalCorrupt`.

    An `unknown` entry is resent instead, since a resend settles once. A terminal status leaves through the ordinary dequeue, and a `rejected` record is made durable first.
  - **Added (owner, 2026-12-03, after the re-review of r3):** `abandon` also removes an entry answering `RequestConflict`, which can never settle. Its material is kept as a record first.
- D50 Study 3's seven rules adopted (owner, 2026-12-03; Q-S3-1 of `2026-12-03-s1-s2-study3.md`). They settle the joint review's open points, and are written into S1 and S2 r2:
  - **Multi-DAG undo and redo:** a document control op passes §2.3 when its document is live before or after the request's own tree control op.
  - **Revocations before signing:** only admitted ones, in Phase 2; the plan's wording follows. Phase 5 decides the policy for a root-signed revocation that arrives before its dependencies.
  - **Inserts over 1 MiB:** split into a chain of `Insert`s on UTF-8 scalar boundaries, in one request.
  - **Wide Frontiers:** host-issued `frontier_ref`s, and a bounded registration by multipart.
  - **Revoking a device:** atomic by default, refused when it exceeds one entry; an explicit batch mode can complete it in parts.
  - **Cold loads:** zero re-validation stays the requirement, through a trusted replay of admitted logs.
  - **The record's detail and receipts:** a typed byte layout, `--merge` overlaps in `B`'s coordinates, `visible_changed` per DAG, and chunked, paged storage.

  **Two product limits** come with them:
  - a client-registered Frontier holds at most 524,287 heads;
  - an explicit batch revocation may leave a device partly revoked between batches.

  This amends D46 (S2-a, S2-c, S2-e, and §2.3's scope), D48 (`At`, `stream.resume`, §6.2, paging), and the plan's wording on revocations and on revoking a device.
- D49 P4 §A signed off at r8 and merged (owner, 2026-12-03; `docs/work/2-p4.md`). The key material lands on `main`: `apps/deve` at `262cee270`, merged as `5ce0ea80e`.
  - **The review state at sign-off.**
    - Codex re-reviewed the spec through r7. r7 came back BLOCK, because a FUSE view of an ext4 `casefold` directory passed r7's checks.
    - r8 answers it by construction: a restore never removes a directory entry it did not create.
    - The fresh Opus reviewer passed r8's code with no findings, and all seven of its mutations were caught.
    - The owner closed the loop there, without a Codex re-review of r8's spec change.
  - **Accepted with it:** the root payload layout v1, with its vector. A later layout takes a new version number.
  - **Open:**
    - a real ext4 `casefold` restore test, on a CI kernel with `CONFIG_UNICODE`;
    - a test of another owner's file, which needs a second UID;
    - the workspace gates on Linux;
    - the joint peak of a host and an unlock (P6);
    - the stable code strings (S2's code list).
  - **A rule for P7:** a restore calls `restore`, never `open` followed by `seal`.
- D48 S2's remaining open points adopted (owner, 2026-12-03). The owner accepted the joint record of the second study with Codex (`2026-12-03-s2-study2.md`). Its rules are written into S2 §4.2–§7 and S1 §4, §5 and §10:
  - the live order by a host-local commit number, with a bounded, derived delivery cache and fingerprinted cursors;
  - history pages by `(height, OpId)`;
  - snapshot handover at one read cut, and credit per consumed message;
  - multipart writes of the canonical bytes;
  - strict JSON rules;
  - the catalog, with `doc.edit`'s input tag;
  - `--path` verbatim, and `--path-encoded`;
  - device revocation at a governance cut.

  No addition to primary data.
- D47 The root-key unlock lock is per OS user, with a stated limit (owner, 2026-12-03; Q-P4-1 of `docs/work/2-p4.md`).
  - **The rule.** Unlocks are serialized per OS user, by `unlock.lock` in the user's private Deve state root.
  - **The stated limit:** a machine where several OS users derive Deve root keys is outside the 768 MB target.
  - **Why not one lock for the whole machine.** Every user would have to be able to open the lock file, so another user could hold it for ever or plant it first: a denial of service across the per-user trust boundary of Q6.
  - **Why the limit is enough.** The 768 MB target is the server, whose build has no root-key code (Q5). Unlocks happen only on an owner's machine.
- D46 S2's open semantics adopted, and `lease_term` read as an absolute expiry (owner, 2026-12-02). The owner accepted the joint record of the study with Codex (`2026-12-02-s2-semantics-study.md`), and its rules are written into S2 §2, S2 §1 and S1 §3.
  - **The adopted rules:**
    - a replace inserts into a clean gap inside its run;
    - an ordinary edit to a trashed document is refused;
    - a stale undo or redo acts on the base's heads of its DAG;
    - `--merge` skips only the text overlap;
    - a conflict receipt gives two coordinate sets;
    - `auth_deps` are minimal;
    - tree commands have field-level preconditions;
    - a request carries one base Frontier;
    - a committed record gains an optional typed `detail`.
  - **Q-S2-2, `lease_term`.** A non-zero `lease_term` is an absolute expiry, in Unix UTC seconds. This is an interpretation of a frozen field, so it changes no byte and no validity rule: validators still never read a clock (B5 §B.4).
    - **The honest host** signs under a grant only if `term == 0 || now < term`, so equality means expired.
    - **The owner CLI** may accept a duration, and converts it to the deadline when it issues the grant, showing that deadline.
    - **Making expiry a replicated fact** still takes a root-signed `Revocation{LeaseExpired}`.
    - **Rejected alternatives:** counting from first receipt gives a late replica a new term; counting from issue would need a signed issue time, a format change.
- D45 The owner questions of S2 §1 and S1 r1 are decided at their defaults (owner, 2026-12-02). This answers those questions only. It is not the sign-off of S1 or S2, which still waits for batch 1's joint cross-model review.
  - **Q-S2-1.** Signed entries need no session grant. The device-grant requirement belongs to commands, and B5 stage 10 judges each op of an entry. A revoked device's entry therefore gets the recorded `Revoked` receipt that P4 tests (`2-s2.md` §1.3).
  - **Q-S1-1.** Two additions to primary data (`2-s1.md` §3):
    - the per-DAG admission order `seq`, as the key of `dag_log`;
    - `meta.limits`, the replica limits under which the holds were recorded.
  - **Q-S1-2.** redb's `quick_repair` stays off.
    - Measured on this Mac: a commit takes 4.0 ms p50, against 9.0 ms with it on. A reopen after a kill took 11.5 s on a 2.28 GB store, against 8 ms with it on.
    - P6 records the reopen time. It is revisited if stores grow past a few GB or crashes prove common.
  - **Q-S1-3.** Logical bytes stay the binding unit of the index criterion. P2 records stored bytes and pages per op, and reports to the owner if stored bytes exceed four times the logical ones.
  - **Q-S1-4.** The cost of a repository-wide anchor is accepted for Phase 2: about 1.5 × 10⁸ node reads and 0.24 s in memory. P2 records it from disk. The host reports an anchor check over 2 s, and does not refuse it.
- D44 S1's index bound applies to the whole stream (owner, 2026-12-02). The criterion "at most 4 rows and 256 bytes of index per op on average" (`docs/work/2.md`, S1) is an average over the whole admitted stream. It is not applied to each document.
  - **Evidence (P1):**
    - The shared representation costs at most 124 logical bytes per op on the spike 2 stream and on every adversarial input.
    - The concurrent documents C2 and C1 cost 375 and 274 bytes per op when measured alone. They hold 28% of the ops.
  - **Consequence:** they do not fail S1's index by themselves. The maximum per op and the per-document cost are still recorded.
  - **Record:** `2026-12-02-p1-reachability.md`.
- D43 Phase 2 plan accepted (owner, 2026-12-02). `docs/work/2.md` is accepted at r4, with every Q1–Q13 default.
  - **History:** r2 answered the r1 cross-model review (BLOCK). r3 and r4 adopted two design studies with Codex that the owner asked for. In the second, Claude measured the Q5 and Q7 candidates locally.
  - **Decided by the defaults:**
    - **Q1:** L1 in a narrowed form. One typed command catalog in `deve-model`, with hand-written adapters checked by an exhaustive dispatch, shared wire examples and an A4 parity test. Generation is decided in Phase 4.
    - **Q2:** roadmap decision 2. Specs go in `docs/work/2-*.md`, and `docs/design/core.md` is written at exit.
    - **Q3:** the crates. `deve-ledger[store]`, `deve-core` and `deve-protocol`, plus `apps/deve` with an `owner` feature.
    - **Q4:** ADR 0024 decision 6 settlement for local commands and signed entries, keyed by the session's device key.
    - **Q5:** the root key in an age scrypt file (`logN` 17) under the `owner` build, an optional BIP-39 paper card, and the device key as PKCS#8 behind a sign-only `KeyStore`.
    - **Q6:** a Unix socket with same-UID trust. Windows comes in Phase 6b.
    - **Q7:** WebSocket over the Unix socket, with `deve.v1` and a JSON-RPC 2.0 profile.
    - **Q8:** the runtime and dependencies.
    - **Q9:** refusing on overlap, judged by character-ID preconditions, with an explicit local `--merge`.
    - **Q10:** one host per repository.
    - **Q11:** the B6 carry-overs.
    - **Q12:** host-local branch aliases.
    - **Q13:** checkout as a read-only export.
  - **Before batch 1 (P0, P1, S1, S2):** a design review of r4. A fresh Opus reviewer takes the parts that came from Codex; `codex-reviewer` takes Claude's. Batch 1 starts once neither finds a blocker.
  - **Records:** `2026-12-02-phase2-plan-codex-review.md`, `2026-12-02-phase2-design-research.md`, `2026-12-02-phase2-q5-q7-study.md`.
- D42 Op v1 frozen (owner, 2026-12-01). ADR 0025 is accepted at r3, and rules version 1 is frozen. Rules version 1 is the B5 spec `docs/work/1b-b5.md` r9 (D35) with erratum D36, and the ADR's wording erratum E1. It is pinned by the independent byte vectors (L0's 18 ops, B7's 12), the 76 fixture rows and P3. The gates are met:
  - spike 1 passed in Phase 1a;
  - spike 2's official run passed (keystroke p95 8.14 ms, `VmHWM` 412,643,328 bytes);
  - spike 3 moved to rules v2 (D31);
  - the format-affecting spike 5 cases each have a fixture or test;
  - architecture §4 is settled.
  The stated v1 product limits are accepted with it: the stolen-key window until rules v2, no root rotation, `BaseNotRepresentable` above 1 MiB, co-signing without a session, and no reclaim. From now on the format changes only through a new rules version, with owner approval. The review record: `docs/research/2026-12-01-adr0025-codex-review.md`. Phase 1b is complete.
- D41 Incremental materialization for spike 2 (owner, 2026-11-30). The Linux diagnostic run, in the D40 container at the plan's full parameters, passed memory (`VmHWM` 437,665,792 bytes) and failed keystroke p95 at 23.87 ms. The long documents' full `visible()` alone took 21.6 ms at p95, while the format's own costs were small at p50: signature verification 0.14 ms, kernel apply 0.16 ms, the fsynced commit 1.56 ms. The owner chose kernel work over a threshold change, which is B2's T1b remedy. `deve-crdt` gains `EgWalkerText::apply_reporting`, which reports the visible document's edits. The keystroke interval now ends when the fsynced commit is done and the op's reported changes have been applied to the document's viewer text, replacing D39's full `visible()`. The rest of D39's gates is unchanged. The change needs differential property tests and a cross-model review (`docs/work/1b-b6.md`, B6.7).
- D40 Spike 2 host (owner and Claude, 2026-11-30). D39's host, `hostdare-e`, has 703 MB of RAM in total (about 382 MB available) and 1 vCPU, so a 768 MB cgroup can never be its binding limit. A pass there would be valid but a failure inconclusive. The owner proposed a Debian container in Docker instead, and turned Low Power Mode off. Claude set the details, with no preference expressed by the owner on CPU. The official run is a Debian 13 container in Docker Desktop on the owner's Mac, with `--memory=768000000 --memory-swap=768000000 --cpuset-cpus=0,1` (2 whole cores, modelling a 768 MB / 2 vCPU server; a `--cpus` quota would throttle the threads and invent tail latency) and the database on an ext4 volume. `hostdare-e` gets a second, non-gating run as a harsher small-VPS record.
- D39 B6 plan decisions (owner, 2026-11-29; `docs/work/1b-b6.md` r1). Every default is accepted. The spike 2 gates are fixed before any number: keystroke p95 ≤ 16 ms from the scheduled time (open loop) to an fsynced (`Durability::Immediate`) commit and the document's `visible()`, with group commit; the measured process's `VmHWM` ≤ 600,000,000 bytes under a cgroup with `MemoryMax=768000000`, no swap and no `oom_kill`. The prototype uses redb 5.0.0, and architecture §5's lock sentence is re-verified for it. Validation is scope (a): a store-backed path in `deve-proto-bench` with an incremental authority index, differential-tested against `deve_ledger::Ledger`, which a probe showed is O(|past|) per op and about 1.5 KB per op in memory. The F14 host is `hostdare-e`, the owner's test machine.
- D38 ADR 0024 accepted (owner, 2026-11-25). `docs/adr/0024-remote-client-mode.md` r8 is accepted under D37's exit bar, for remote mode under rules v1. The r5 cross-model review found three blockers; r6, r7 and r8 fixed them and the findings of two narrow checks, and the r8 check passed with no blocker; its two should-fix items were applied (`29cbb3906`). Accepted with it: per-op reconciliation with B5 visibility; delivery proofs signed when the entry is written and stored with it; one issuance record per repository, which fixes each device key's settling origin; the receipts table built on B5 outcomes; revoking a device revokes all its grants; the v1 stolen-key window is unbounded until rules v2; `forgotten` is never returned under v1. Rules v2 parts stay in `docs/work/epochs-v2.md`, adoption in `docs/work/adoption.md`. Wire bytes, UI and platform detail remain for the Phase 5–8 work items, with gates in `docs/work/remote-mode-gates.md`. This settles F15's ADR 0024 input to the B7 freeze.
- D37 ADR 0024 r5 scope and exit bar (owner, 2026-11-24). r5 re-scopes remote mode to rules v1: barriers, seals and rejoin go to rules v2 (D31), and adoption receipts to the adoption rules version (D33). It completes the rules v1 part and goes for acceptance, not only the minimum B7 needs. A review finding blocks only if it breaks one of these guarantees: the device signs its own ops with the right author; the content of the enrolment grant and what its approval checked; what revocation does; nothing that reached the outbox is lost; one effect per request. Wire bytes, UI and platform detail belong to the Phase 5–8 work items.
- D36 Erratum to the B5 spec (owner, 2026-11-24). §B.3 listed an anchor's three validity conditions without a precedence, and the L4 code review pointed out that two readings would record different reasons for the same rejection. The conditions are checked in their listed order, `NotInPast`, then `NotAntichain`, then `NotVisible`, and the first failure is reported. This follows §A.7's first-failure convention and the implementation. Fixture `AN6` is a MAIN anchor with frontier `{t0, k1}` that fails both of the latter conditions, and it is `NotAntichain`.
- D35 B5 spec signed off (owner, 2026-11-24). `docs/work/1b-b5.md` r9 is the gate for the B5 implementation. It was reviewed under D34's exit bar: the scoped r8 review passed Part B, with all 75 fixtures rebuilt and confirmed, and the delta review passed Part A after r9's fix of the 1 MiB body bound. Its D33 and D34 decisions, including the four stated product limits, are signed off with it. The implementation publishes the G-1 enrolment vectors from an independent script before any Rust grant encoder exists, and P3 in `deve-ledger` is the binding arrival-order test.
- D34 B5 owner questions decided (owner, 2026-11-24; `docs/work/1b-b5.md` r7). Every default is accepted. G1: the `RepoId` is self-certifying (SHA-256 of the root key and a nonce). G2: `ActorId` is an opaque identifier that grants bind to signer keys. G3: a document is a tree node of kind `Doc`, and its `DocId` is the `OpId` of its creating move. G4: a branch is a 16-byte `BranchId`, `MAIN` is all zero, and a grant's scope is a `MAIN` flag plus a proposal selector. G5: every op references its grant explicitly. G7: grants carry display data. The stated product limits are accepted too. G6: no root-key rotation or loss recovery in v1. G9: an edit is refused above about 32,000 concurrent heads (`BaseNotRepresentable`, draft kept). G2: server co-signing cannot identify a session unless each session has its own key. G10: static rejections are unrecorded and their dependents park; an anchor's heads must be visible on its branch, which amends B4. The exit bar for B5 is no blocker on consensus-critical content, meaning anything that changes `OpId`s or the admitted set. Accordingly the throwaway model's runs move to a research record, with P3 as the binding test; the derivation of the enrolment `server` string moves to ADR 0024 r5; and the sync and display rules become Phase 5 handoff notes. One review scoped this way follows.
- D33 Adoption receipts leave Op v1 (owner, 2026-11-24). Two adoption designs in the B5 spec (`docs/work/1b-b5.md`) failed cross-model review, each with new classes of blocker. r1's approver-generated ops leave the agent's text under the approver's name after the agent is undone. r2's reuse with decline edits breaks on delete-dependent edits, on full merge after a pure reuse, on a sync prefix between a decline and its receipt, and on concurrent receipts. No roadmap gate before Phase 4 needs proposal content on the main line. `AdoptionReceipt` (tag `0x13`) is therefore reserved and invalid under rules v1, like the epoch kinds (D31). Adoption gets its own work item (`docs/work/adoption.md`), model first, and arrives with a later rules version before Phase 4's spike 4. Amends D30's F12 addition and the 1b freeze inputs: the two receipt examples move to that work item, and ADR 0024 r4's blocker 7 moves with them.
- D32 Undo spec signed off (owner, 2026-11-22). `docs/work/1b-undo.md` r5 is the gate for the B3 implementation, after five cross-model rounds; the r4 review passed the rules v1 single-DAG kernel with no blocker. Its defaults are accepted with it:
  - Q2: undoing another actor's intent, or reverting another actor's control op, needs `undo-any`;
  - Q3: one `Undo` per DAG an intent touched;
  - Q4: the §11 invariants go into the Op v1 ADR.
  One later simplification was made while building the skeleton, and is flagged to the owner: the v1 kernel takes no horizon input. With D31's empty horizon, one effective bit per control op is exact; rules v2 adds the input as a kernel extension.
- D13 No real user data exists in the old system. The new core replaces the old one directly: no migration layer, no recovery-baseline phase, and no fixes to old-code data-safety bugs — those become acceptance invariants of the new core (A1–A6).

## Leaning (proposed by Claude, awaiting confirmation)

- L1 One typed command catalog in core; protocol clients, MCP server and CLI are thin generated adapters over it (no drift between surfaces). The skill doc is partly generated from the same schema.
- L2 Agents are authenticated actors (ed25519 identity, capability-scoped token). Agent writes default to a proposal branch; edits are anchor/context-based against a declared base version, core rebases when non-overlapping and otherwise returns fresh content for the agent to redo.
- L3 Out-of-process plugins are protocol peers/agents (AI chat plugin included; same path as external Claude Code / Codex). In-process scripting only for small hooks/transforms.
- L4 Build a new core beside the old one (strangler), starting from a separate `protocol` crate; delete old subsystems once replaced.
- L5 Editor model / view-model as platform-free Rust crates; native apps self-draw, the web client renders the same view-model (form open, see O2).
- L7 (accepted by D15) CRDT foundation (report `docs/research/2026-11-crdt/report.md`, Claude 5-way survey + GPT-6.2 independent survey agree): no CRDT library as authority. Own signed, hash-chained ledger; on it implement Eg-walker-style event-graph replay, FugueMax same-position ordering (Lean 4 certificate in fplaunchpad/sal, semantic audit still open there), and Kleppmann 2021 move-op for the tree. Loro only as a test oracle / fallback materializer fed from the ledger. In-house: ledger + sync protocol, branches/review/partial accept, persistent per-actor undo, P2P compaction + offline rejoin, external-file ingestion. The report's §6.1–6.7 recommendations were all accepted (D15).
- L8 (accepted by D24) Projection dialect contract (ADR 0022, r5 after four GPT-6.2 reviews; its product rules confirmed as D23). After each successful publish, files equal the ledger text at that Frontier byte for byte, with no machine state and no normalization. Documents are UTF-8 `.md` files, and non-UTF-8 files have a defined failure path. Dialect v1 is CommonMark 0.31.2 plus named GFM extensions. Generation uses only `$` / `$$` math. Recognition adds the math-code forms, `\(…\)` / `\[…\]` (D21), `<br>` and closed HTML comments. Everything else is kept verbatim as literal text. Review views show hidden content. App edits are minimal target-state intents.
- L6 Replace the docs-first governance machinery with a short architecture doc + ADRs, executable end-to-end acceptance (including human+agent concurrent editing), and size/concept ratchets.

## Audit inputs (GPT-6.2 audit `2026-11-18-gpt62-architecture-audit.md`, written before D3–D12 were known)

Carry into the new core as acceptance invariants (regardless of old-code fixes):
- A1 A resent request lands exactly once; a stale edit (old base version) keeps the user's draft; rename keeps document identity; unknown on-disk content is always recoverable; an acknowledged edit survives projection failure; a backup restores into an empty directory.
- A2 Destructive tree commands carry the resolved `NodeId` into the transaction (old code re-resolves by path — static finding, not reproduced).
- A3 Append path must not re-validate the whole document history per op (old code is O(n²) over a document's ops); projection to Markdown runs as a durable background job, not under the repo write lock.
- A4 Typed errors across boundaries (old server maps English error substrings to protocol errors).
- A5 Peer catch-up must page/resume (old FullPeer snapshot fallback caps at 16,384 facts / 16 MiB from fact 1).
- A6 Measure real P50/P99 latency and peak RSS under 768 MB before tuning (old LowSpec cache preset is not wired to Redb).

Reconciliation with owner decisions: the audit recommends freezing native, mesh, Git bridge, remote import, Rhai, AI. Under D5/D7/D9/D10 the goals stay, but the *current implementations* of those subsystems are replaced by new designs, so freezing/deleting the old code is still consistent.

## Open

- O1 CRDT foundation and build-vs-adopt split (awaiting survey + GPT-6.2 independent survey).
- O2 Web client form: DOM renderer of a shared view-model vs self-drawn UI compiled to wasm+canvas.
- O2b Native UI stack (owner suggested Dioxus native, 2026-11-18): Dioxus Native / Blitz (Stylo + Taffy + Parley + Vello, AccessKit; README says beta, Dioxus Native on 0.8.0-alpha; Windows/macOS/Linux/Android listed, iOS and IME unconfirmed) vs the StickyMD self-drawn stack. Dioxus would let one RSX component tree render to browser DOM and natively, with the WebView renderer as a fallback. Settle by a spike: CJK IME in the editor on 4 platforms, 100k-char document edit/scroll latency, idle/working memory, binary size, a11y, RaTeX embedding.
- O3 Mobile text input (CJK IME, soft keyboard, selection) with a self-drawn UI — needs a spike before committing.
- O4 Plugin runtime for in-process hooks (Rhai vs WASM vs none).
- O5 Markdown parser: comrak (StickyMD) vs pulldown-cmark (current web).
- ~~O6 Shared crates between StickyMD and Deve-Notebook (render / text / math stack).~~ Resolved by D22: not shared.
- O8 Browser user signing: WebCrypto device key registered by the owner vs server-delegated signing recorded as "via session" (architecture §7).
- O7 Which existing subsystems to delete outright vs salvage (awaiting GPT-6.2 architecture audit).
