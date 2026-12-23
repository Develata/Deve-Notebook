# 0027. Another application can embed the whole notebook

- Status: Proposed (2026-12-20). The direction is the owner's; the text is not signed. "Proposed on top" is Claude's, changed after an independent study by Codex ([joint record](../research/2026-12-20-embedding/joint-record.md)). Nothing in it has been tested. "The embedded runtime" was added on 2026-12-24: its direction is the owner's, its design is Claude's, and that study did not see it. It is reviewed before it is signed.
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
8. **One source, at one commit** (2026-12-24). An application builds Deve from Deve's own source, pinned to a full Git SHA (ADR 0026), and keeps no copy of it. A fix goes into Deve.
9. **The engine can run inside the application's process** (2026-12-24), with no host process. When it fails, the engine stops and the application goes on. It follows the application when the system suspends it. Deve gets no new crate for this (2026-12-24): what an application needs around the engine is the application's own work.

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
- **F. The host's runtime is a library,** so that it can run inside an application where no host process may exist. P6 keeps the process's concerns in the executable: spawning, signals, the idle exit, the umask, exit codes. What is still missing is in "The embedded runtime". The memory of both together has not been measured.
- **G. Authors.** Today a host binds one author for its key. The person and the agent as two authors on one device need Phase 4's agent credentials.

## The embedded runtime (proposed 2026-12-24)

**What exists.** `host::run` is a library call. The engine and the store live on one thread. A store error already ends the host as an error of that call, not as an exit of the process: only the `deve` binary installs the hook that aborts on a panic. The protocol runs over any byte stream (`deve_protocol::server::serve`). A caller can hand it a listener that is already bound (`Env.listener`) and stop it through a channel (`Stop::Channel`); `apps/deve/tests/host.rs` runs it inside the test's process that way. On 2026-12-24 `cargo check` accepted the library for `aarch64-apple-ios`; it was not linked or run there. **What is missing:** connections come from a Unix socket only, the device key comes from a file only, and a panic inside an application has no defined outcome.

1. **No crate of its own** (owner, 2026-12-24). The runtime stays in the library of `apps/deve`, and an application links that library. The application starts the runtime on a thread of its own, binds the socket, stops the runtime and starts it again. That part is the application's. A change that the runtime itself needs, such as 2 or 3, can only be made in Deve's source (decision 8), and is made there when one of Deve's own clients needs it.
2. **The same protocol, over a stream in memory.** The application is a client of the runtime in its own process, with the same checks, limits, receipts and error codes as every other client. There is no second interface to the engine. What the encoding costs in memory is measured before anything faster is considered.
3. **A failure stops the engine, not the application.**

   | What fails | What happens |
   |---|---|
   | The store: an I/O error, damage, a full disk | As today: the first cause is kept, calls are refused, and the runtime ends with an error. The application may start it again |
   | A panic on the engine's thread | The thread unwinds, and the store is dropped on that thread while it unwinds. redb 5.0.0 then writes no closing commit and no clean header (`close_database`, `!panicking()`), so the file is as after a kill, and the next open repairs it. Nothing of that instance is used again |
   | A panic in a task that serves a connection | The runtime stops as for a store error |
   | Out of memory, a stack overflow, a second panic while unwinding, a kill by the system, or `panic = "abort"` in the application's profile | The process ends. No library can prevent it. The store is as after a kill |

   - A panic is never caught in order to go on: the state in memory may be half changed.
   - The `deve` process still aborts on a panic.
   - The second row rests on what redb does, not on what it promises. The proof is a test: P6 part 8's crash points once more, with a panic in place of the kill, and the same outcome after the next open. A new version of redb runs it again.
4. **Suspending is a clean stop, and resuming is a start.** There is no third state. Before the system suspends the application, the runtime takes no new call, settles what is queued, closes the store and so gives up its lock. On resuming it opens the store, and clients go on as they do after any restart of a host: `request.status` for each write without an answer, and each stream from its last cursor. If the time runs out first, the outcome is that of a kill.
   - **Why the store is closed:** Apple says that the system ends an app that "held on to a file lock or SQLite database lock during suspension" ([`0xdead10cc`](https://developer.apple.com/documentation/xcode/sigkill)), and redb holds its lock for as long as the store is open. The text does not say whether that covers a file in the app's own container; developers' reports mostly name shared ones. That is the first question for a real device. If the lock may stay, settling the queue is enough, and resuming is cheaper.
   - **A locked device:** by default a file stays readable once the device has been unlocked since it started ([Apple](https://developer.apple.com/documentation/uikit/encrypting-your-app-s-files)). An application that chooses "complete" protection uses the same stop before its files become unreachable.
   - How long it takes to open the store again has not been measured.
5. **The command line is not built into an application.** The owner agreed (2026-12-24). It is a module that only `main.rs` calls. In a trial, one Cargo feature around it was enough to build the library without it and without `clap`. The feature is added when an application first needs it, together with the gates that build without it. Which interface an agent uses depends on where it runs:

   | Agent | Interface | Needs |
   |---|---|---|
   | Inside the application | The command catalog as tools, over the connection in memory (2). The application submits the writes (A) | No command line |
   | Another program on the same computer, such as Claude Code or Codex | The `deve` binary, as command line or MCP server, built apart from the same commit | The application opens the local socket. This agent is a second writer, so it has a key of its own and writes proposals (B, G): after Phase 4 |
   | For an application on an iPad | A server's MCP endpoint | Phase 5. iOS apps [cannot start child processes](https://developer.apple.com/forums/thread/747499) |

   A store has one opener. An application that finds a host running connects to it, as Deve's own desktop client does.
6. **The journal is shared, not written twice.** A asks the application for a journal of signed requests. The library of `apps/deve` has one since P7 part 2, and it knows nothing of the command line.
7. **What a pinned commit does not pin.** Cargo takes the versions of dependencies from the application's lock file, and build profiles from the application's manifest. So the application starts from Deve's locked versions and sets its own profiles, Deve requires redb's exact version, and Deve's documentation says all three.

**Deve needs this itself.** The roadmap has the desktop client embed the host (Phase 6). Android's full mode probably needs it too; that a separate process works there has not been checked. So the work serves Deve's own clients, and D59's rule that no outside application sets the order stays.

**For the owner:**

- **O1, answered 2026-12-24: no.** No crate `deve-host` (1).
- **O2, answered 2026-12-24: yes.** The command line stays out of an application (5).
- **O3, open.** When 2 and 3 are built. Without O1 there is no split to do early, so Phase 3 need not wait. D111 sets the latest moment: Deve's own iOS client needs them (Phase 8).
- **O4, answered 2026-12-24 (D111).** Deve's own client on iOS and iPadOS runs the whole engine in its process from the first version. Pinning the source (decision 8) is how the same engine reaches an application on an iPad; there is no project of its own for that. It does not change what iPadOS allows: suspension, a kill, a locked device, memory and the time to open again are tried on a real iPad, with the input probe, before an engine there is relied on.

## Where it collides with earlier decisions

- **iPad (D58).** iPadOS was to get remote mode first. D111 replaces that: the whole engine runs there from the first version. An application on an iPad can embed the whole notebook once the trial of O4 has passed.
- **Self-drawn clients (ADR 0020).** A formula editor built as a web component is, in a native client, only a model for a panel that Deve draws itself.
- **Extensible syntax (ADR 0022 §7).** The owner also expects plugins to extend Markdown's syntax. E leaves out custom containers, nested callouts and new inline marks. Whether that is enough is the owner's call in Phase 6a.

## Consequences

- Nothing changes in Phase 2, beyond F's separation, which P6 already has. When the rest of the embedded runtime comes is O3.
- What must be decided, and when:
  - Phase 3: a repository with no projection, and how one is turned on later.
  - Phase 4: A, B and G. Its tests hold back a write from an earlier writer, also across a crash of either side.
  - Phase 6a: the toolbar's commands, a read-only state, E's interface, and **annotations that move with the text.** Character IDs are needed for them and are not enough: two ends with their affinity, and rules for deletion, undo and reattachment. Deve has none of this today; its anchors name versions.
  - Phase 8, or earlier with the iPad input probe: suspension, locks, file protection, memory and key storage on iPadOS.
- When it is accepted, `docs/architecture.md` §1 and §5 and ADR 0026 are amended.
- Before an outside product relies on the ledger, it shows what ADR 0026 asked for: one publish point on the device; idempotence; a frozen version that can be read back; correct permissions; restore from backup.

Not decided: the names of other crates, the ABI and bindings, how an extension registers, and the form of a reference to something outside.

## References

- [0020](0020-self-drawn-native-clients.md), [0021](0021-live-render-editor-mode.md), [0022](0022-projection-dialect-and-byte-fidelity.md), [0025](0025-op-v1.md), [0026](0026-embeddable-editor-and-renderer.md)
- docs/research/2026-11-18-decision-log.md (D43, D57, D58, D59, D60; L3)
