# 0029. One process on a device serves all its repositories

- Status: the decision is accepted (D171, 2026-12-29, the owner's). The design below is a draft by Claude. It is studied by Codex before any code, and what it changes in signed texts goes to the owner.
- Date: 2026-12-29
- Replaces: "one host process per repository" (D43, Q10 in [`2.md`](../work/2.md)), and the door with one host process behind it for each repository (D169 (1) and (2), never built).

## Context

Phase 2 built one host process per repository. redb gives a store to one opener, so the process that opens it is its host. The command line and the desktop connect to it.

A peer has many repositories and shares some of them (D170). The owner sees a peer as one kernel with many repositories, the same on a server and on a person's computer: a repository that nobody uses should cost nothing, and only the network should run (D169 to D171). With a process for each, every open repository pays for a process, and a server needs one more process in front to share a port.

## Decision

1. **One host process per device** serves all repositories there. A device is one state root with one device key.
2. **A store is still opened by one process alone,** and each repository keeps its own store, engine and rights. Nothing in the op format, the ledger, merging or the messages between peers changes.
3. **A repository that nobody uses is closed.** It is opened when a client asks for it or a change arrives for it.
4. **One program.** A server, a desktop and a command line run the same `deve`. Parts that are not used do not run.

## What it costs

- A crash closes all repositories of the device until the process is started again. What was confirmed is kept, as after a kill today.
- An error in one store must stop that repository alone. Today it stops the host ([`2-p6.md`](../work/2-p6.md), "Failures").
- The start, the idle exit, the memory allowance and the log of Phase 2 are written for one store.

## Draft of the design, to be studied

- **Clients keep their protocol.** Each open repository has its own socket under the same name as today, published by the one process. `deve.v1` and `hello` do not change. Only starting does: whoever finds no socket for a repository asks the process of the device to open it, and starts the process if there is none.
- **`host::run` becomes one repository's part of the process,** with its own engine thread. Signals, the log, the panic hook, the pipe at the start and the exit when idle belong to the process.
- **One allowance of memory for the process,** divided among the repositories that are open.
- **A window stays a client.** It draws, and it opens no store. On iOS the same library runs inside the app ([ADR 0027](0027-embedding-the-whole-notebook.md)).

## Order

- Phase 2 is accepted as it was built, with one host per repository.
- The change is a part of its own on `claude/next`, after 5-5a and before 5-5b, whose listener belongs to the process ([`5.md`](../work/5.md)).

## Signed texts that it touches

S1 §1 (one process owns one store), S2 §1.1 (the endpoint), P6 ("Starting a host", "Failures", the limits and the idle exit), architecture §5, D169. The study lists every sentence. They are amended when the owner has agreed to the list.
