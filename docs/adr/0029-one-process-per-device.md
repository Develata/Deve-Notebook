# 0029. One process on a device serves all its repositories

- Status: the decision is accepted (D171, 2026-12-29, the owner's). The design is a draft by Claude, to be compared with Codex's study. The owner lets both change the code and the signed texts boldly for it, with a review by antigravity (D172). Only a danger to data, a hole in the security or a change of the op format goes back to the owner.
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

## Draft of the design

**Three things, each with one owner.**

| Thing | Owns | Does not know |
|---|---|---|
| **Process** | Signals, log, panic hook, device key, the allowance of memory, the lock and the one local socket of the device, the listener of 5-5b | Any document or right |
| **Repository** | Its queue of jobs, its connections, rights and session states, small and always in memory while somebody uses it | Other repositories |
| **Engine** | The open store, the caches, one thread while it is loaded | Connections |

1. **A connection names its repository first, then belongs to it.** Local clients say it in `hello` (repository and store; `init` adds the descriptor), peers say it in `DialProof`, as 5-5a already has it. After that no message can reach another repository. So there is one socket per device, no control protocol and no list of repositories to keep right. `hello` is answered when the repository is open or has refused, with the codes that the start pipe carries today. The pipe then speaks of the process alone.
2. **One process per device by a lock** in the directory of the device key, taken before the socket is published. The socket's name comes from that directory. Two clients that start at once give one winner, and the other one connects to it. redb's lock stays the authority on who has a store.
3. **Engines are loaded like pages.** At most K engines are loaded at a time. A job for a repository that is not loaded loads it. If K are loaded, the one that has been idle longest is closed first. If all are at work the job waits in its queue, first come first served, and a busy engine gives way between two jobs. An engine that has been idle for a while is closed too. Nothing is refused for this reason, and an idle repository holds its queue and its sessions alone.
   An engine may be closed only when nothing is owed: no answer, no upload in parts, no frozen cut of a comparison, no publish of a folder that has begun.
4. **Memory is a sum that holds at every moment.** Of the allowance A a fixed part goes to connections, shared by all. The rest, B, is for caches. With k engines loaded each one's evictable caches may hold B/k, and a change of k is told to each as a job. redb's cache is fixed when a store opens, so it gets the same part for each of the K. K grows with A, and is at least 1.
5. **A failure has the scope of its owner.** An error of a store ends its repository: its connections close with the code, and the next `hello` opens it again. A panic ends the process, since a thread that unwinds may close a store that is half written (P6). The process notes in the device directory which repository it is opening and removes the note when that one is ready. A note that is still there at the next start names the repository that is not opened by itself, but only when a person asks for it.

**To check first:** what it costs to close and open a large store (D119's checksums included), which state of `host/engine.rs` can outlive an engine (sessions are three small fields; versions, waiting judgments and stream positions are to be looked at), and whether point 3 is worth its code in the first step. Without it a repository's engine lives as long as its connections do, which is today's rule for a whole host. Points 1, 2 and 5 do not depend on it.

A window stays a client of the process. On iOS the same library runs inside the app ([ADR 0027](0027-embedding-the-whole-notebook.md)), with one process anyway.

## Order

- Phase 2 is accepted as it was built, with one host per repository.
- The change is a part of its own on `claude/next`, after 5-5a and before 5-5b, whose listener belongs to the process ([`5.md`](../work/5.md)).

## Signed texts that it touches

S1 §1 (one process owns one store), S2 §1.1 (the endpoint), P6 ("Starting a host", "Failures", the limits and the idle exit), architecture §5, D169. They are rewritten in the same change as the code, so that each says what holds now. What held before is in the history.
