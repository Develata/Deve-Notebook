# 0027. Another application can embed the whole notebook

- Status: Proposed (2026-12-20). The direction is the owner's; the text is not signed. "Proposed on top" is Claude's, changed after an independent study by Codex ([joint record](../research/2026-12-20-embedding/joint-record.md)). Nothing in it has been tested.
- Date: 2026-12-20
- Would amend: ADR 0026 (what an outside host may link, and its "Not authorized")

## Context

ADR 0026 lets an outside host link Deve's editor and renderer, and keeps the engine and the ledger out of it. The owner wants more (2026-12-20): an application can embed the whole notebook, so that its users also have the notebook's own features. The owner's aim for Deve: "我们的目标就是要把 deve notebook 做得足够轻，很多功能都是可选开启与关闭的".

The first candidate is MitosLoop's Whiteboard. What it needs on its side is its own design, in [MitosLoop/whiteboard#4](https://github.com/MitosLoop/whiteboard/issues/4) (private). This ADR holds only what Deve decides.

[Issue 2](https://github.com/Develata/Deve-Notebook/issues/2) and [pull request 3](https://github.com/Develata/Deve-Notebook/pull/3) record the direction too, on the legacy code. The pull request edits `docs/plan/`, builds on the writer gate and the Projection Locator, which the rebuild does not have, and takes the number 0016, which the rebuild's own ADR has. This ADR carries the direction over to the rebuild, in the pull request's place.

## Decision (the owner's direction)

1. **Two ways to embed.** The editor and renderer alone, as in ADR 0026, whose dependency rule stays; or the whole notebook, with its engine, ledger and history. With the second, the embedded ledger is the authority for that document's text, and there is no second copy of it.
2. **Deve stays an independent product.** Its first consumer is its own notebook. No concept of an embedding application enters Deve, dependencies run one way, and no outside stage sets Deve's schedule.
3. **No new mode and no rich-text model.** A person edits in the live mode (ADR 0021), with source as an option. While an agent writes, an application can show the preview mode, which cannot be edited.
4. **A toolbar and a formula panel are optional.** A toolbar button makes an ordinary Markdown edit for the current selection (ADR 0022 §6). The panel edits only its formula's source range.
5. **A reference to something outside is plain Markdown text,** such as an image with a reference beside it. Without its extension it reads as text, and nothing is lost.
6. **Who may write at the moment is the application's own state,** and stays out of Deve.
7. **A part that is turned off is really off:** no thread, connection, index or table of its own.

## Proposed on top (for the owner, with the phase each belongs to)

- **A. An application can change writers, from an agent to a person and back, without a change in Deve, on three conditions.**
  - It alone submits the agent's writes, also after a restart.
  - It keeps a small journal of its own, outside the notebook's store: each write's exact bytes with its request ID and key. It writes there before it sends.
  - At the change it submits nothing more and settles what it has sent. Only then does the next writer start. A write that has reached the engine's queue is settled even when its client is gone (`docs/work/2-p6.md`, "Limits"), so ending the agent's session is not enough. `unknown` from `request.status` means no record at that moment; the same bytes are sent again until there is a receipt. Until then the change waits.

  So a write sent before the change may still commit during it. If the owner wants it cancelled instead, Deve needs one new operation, "settle or cancel", in the writer's order. A late edit with an old base is no protection: it passes when it overlaps nothing.
- **B. Other writers are kept out by who may sign,** not by a lock. Every replica accepts a peer's valid op, and grants name branches, not documents. So documents that need this live in a repository of their own, where only the controlled device may write `MAIN`. A proposal branch does not isolate: it shows `MAIN`'s later changes, and rules v1 cannot adopt it.
- **C. A frozen version is an anchor,** made once everything sent is settled. A receipt does not name the version a reader saw, and a `frontier_ref` expires.
- **D. Receipts join independent steps only.** An edit commits in Deve, and the application may record it later. A step that must change both stores at once needs one decision in one place. ADR 0026's "Not authorized" stays for those.
- **E. An extension may add a language inside an existing boundary** whose source stays visible, such as a fence, a link or an image, with ordinary Markdown as the fallback and the rest of the document read as before. Taking it away loses nothing. A change to what is recognized, hidden or activated stays a dialect decision (ADR 0022 §7).
- **F. The host's runtime is designed as a library,** so that it can run inside an application where no host process may exist. P6 keeps the process's concerns in the executable: spawning, signals, the idle exit, the umask, exit codes. Two things are not solved: the host aborts its process on a panic, which would take the application with it, and the memory of both together has not been measured.
- **G. Authors.** Today a host binds one author for its key. The person and the agent as two authors on one device need Phase 4's agent credentials.

## Where it collides with earlier decisions

- **iPad (D58).** iPadOS gets remote mode first, and a full local peer is a project of its own with no date. Until that exists, an application on an iPad can embed the editor and renderer, or use a server. It cannot embed the whole notebook. Only the owner can move that.
- **Self-drawn clients (ADR 0020).** A formula editor built as a web component is, in a native client, only a model for a panel that Deve draws itself.
- **Extensible syntax (ADR 0022 §7).** The owner also expects plugins to extend Markdown's syntax. E leaves out custom containers, nested callouts and new inline marks. Whether that is enough is the owner's call in Phase 6a.

## Consequences

- Nothing changes in Phase 2, beyond F's separation, which P6 already has.
- What must be decided, and when:
  - Phase 3: a repository with no projection, and how one is turned on later.
  - Phase 4: A, B and G. Its tests hold back a write from an earlier writer, also across a crash of either side.
  - Phase 6a: the toolbar's commands, a read-only state, E's interface, and **annotations that move with the text.** Character IDs are needed for them and are not enough: two ends with their affinity, and rules for deletion, undo and reattachment. Deve has none of this today; its anchors name versions.
  - Phase 8: remote mode first, or a local peer on iPadOS as its own project: suspension, locks, file protection, memory and key storage.
- When it is accepted, `docs/architecture.md` §1 and §5 and ADR 0026 are amended.
- Before an outside product relies on the ledger, it shows what ADR 0026 asked for: one publish point on the device; idempotence; a frozen version that can be read back; correct permissions; restore from backup.

Not decided: crate names, the ABI and bindings, how an extension registers, and the form of a reference to something outside.

## References

- [0020](0020-self-drawn-native-clients.md), [0021](0021-live-render-editor-mode.md), [0022](0022-projection-dialect-and-byte-fidelity.md), [0025](0025-op-v1.md), [0026](0026-embeddable-editor-and-renderer.md)
- docs/research/2026-11-18-decision-log.md (D57, D58, D60; L3)
