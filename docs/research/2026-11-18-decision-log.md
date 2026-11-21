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
- D14 Target platforms: native Windows, macOS, Linux, Android (iOS not targeted — confirmed by owner; Android testing on the owner's physical device, no emulator); a server deployment reachable from the internet via browser; Docker Compose deployment. The owner is fine with building the native client ourselves over time; the UI spike informs the foundation choice, it is not a gate on going self-built.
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
- D26 ADR 0024 revised after a GPT-6.2 adversarial review (owner, 2026-11-21). The owner accepted Claude's two recommendations. (a) In v1 a remote-mode device trusts the server for reads: the server can never sign for the device or alter its signed ops, but it decides what text the device sees at a Frontier. Verifiable snapshots from owner-signed epoch manifests are later hardening. (b) Remote mode keeps a small outbox of signed, unacknowledged writes in the app's private storage, deleted on acknowledgement, so Android process death loses nothing that was signed; this is not a ledger. The other review fixes are in the revised ADR, which stays Proposed: membership, leases and rejoin for remote devices; root-key enrolment with a fingerprint check; A1-style resend gates; a no-local-backend gate; protocol versions and per-command authorization; Frontier-bound snapshots and subscriptions; switching that leaves other host clients alone. Still open: the Android Keystore fallback and minimum version, where the owner key lives when only remote devices exist, and the terminal panel in remote mode.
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
