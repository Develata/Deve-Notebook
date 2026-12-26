# Phase 6a: `deve-client`, one client's connection to a host

- **Status:** contract for review. No code yet. [Open points](#open-points) O1 to O5 need an answer first.
- **Phase:** 6a. Decided by D141; the reason for the crate is in `6a.md`. This is the shared client crate of [ADR 0024](../adr/0024-remote-client-mode.md), decision 2. Its first module is `E5` of [`6a-editor.md`](6a-editor.md).
- **Not repeated here:** what an answer of the host means for an edit, how an edit finds its own commit, names, resets and the marks after a crash are in [`6a-editor.md`, "Deve's adapter"](6a-editor.md#deves-adapter). The retry rules are [S2](2-s2.md) §1.7, the recovery order is [P6](2-p6.md#failures-part-8), the messages are the [wire document](2-p6-wire.md). This file says who does it, in which state, and at what cost. It covers host-signed mode only (D126 (9)): the client holds no key.

## What it owns

**An open document** is one document in one window, with one `Editor`; the panes of a split share it. The same document in two windows is open twice. "Per document" below means this.

| Thing | Owner |
|---|---|
| The document, its history, the record of every request | the host |
| The `Editor`, its clock, the queue, drafts and the caret; the rule that a preview sends no edit | the shell |
| `Revision` numbers and what they stand for (heads, fingerprint, cursor) | this crate, per document |
| `RequestId` per `EditId`, `IntentId` per `StepId`, the `OpId` of each answered undo | this crate, per document, drawn from the system's random source |
| The bytes and digest of a request, the key they were made for, every resend | this crate, in memory, until S2 calls the request settled |
| Subscriptions, cursors, credit | the subscription and its last cursor: this crate. Numbering, staging and credit: `deve-protocol::client`, as today |
| The backup file and the rejected records | this crate, in a private directory that the application names and keeps out of system backups |
| Reaching a host, starting one, proving who the peer is | the application, through a **connector** |

**Not here:** windows, the outbox and signing, finding or starting a host, socket paths, the file tree, looking a document up by its path (it is opened by `DocId` and `BranchId`), history and review surfaces.

**The connector** is one async function of the application. It gets the repository and the store, and gives a `deve-protocol` client after its `hello`, or a code with `Later` or `Final`. That client refuses any other repository or store by itself. On the desktop it can wrap `launch`, which needs the `hello` itself to know that the host lives. On other platforms it is another transport or a host in the same process. Only the connector may start a host, and never after HTTP 503.

## How it runs

- **One future owns the socket.** The application runs it on any tokio runtime with a clock. `deve-protocol`'s client has one call outstanding, and dropping a call drops the connection. So nothing ever cancels a call, `Abandon` included. Only the wait for a push is given up, through `event_or`.
- **The calls of several documents take turns,** one call each. While one waits, no push is offered to any of them.
- **One thread owns the disk.** A backup never waits for the connection. A `Submit` waits until every backup before it, or a newer one, is on the disk (duty 6). Of several that wait, only the newest is written. If a write fails, the editor is told `Paused`, and it is tried again.
- **The shell never blocks.** It hands over the editor's requests and takes `HostEvent`s from a queue, one queue per document.
- **A shell that does not take its events** loses the stream, not the events: past the queue's limit the crate closes that subscription, and resumes from the last queued cursor when there is room.

## States of a connection

| State | What the editor is told | Next |
|---|---|---|
| **Connecting:** the connector works | `Paused`, at once on a loss | connected: Settling. `Later`: Waiting. `Final`: Ended |
| **Waiting:** 100 ms, doubled up to 10 s | `Paused` with the last code | the time is over, or the shell says "try now": Connecting |
| **Settling:** the open requests, then the stream, per document | `Paused` | each document goes to Up on its own |
| **Up** | `ReadWrite`, or `ReadOnly` if the session has no author | a loss: Connecting |
| **Ended** | `Closed` with the code. What was typed is in drafts and in the backup. | only opening again |

- **Ended** is for what a new attempt repeats: another repository or store, an incompatible version, and the second `StoreCorrupt` since the client began. After the first one it connects once more (P6). Damage does not heal, so nothing in between resets the count.
- **`Later`** is everything else, HTTP 503 and a host that stops with `StoreIo` included. The pause begins at 100 ms again only after 10 s of Up, so a host that dies at each start is not started ten times a second.
- **An author who appears later** is seen only by a new connection, since a session keeps its author (D69). "Try now" makes one, once nothing is in flight.
- **When the last document is closed** and no request is open, the connection closes, so that the host's idle exit can count.

## A request after a loss, a restart or a lost answer

These are one case for the client: it holds bytes without a receipt and does not know how far they came. After the `hello` it compares the host's key, and then asks `request.status` for each request it has sent, before it resumes a stream.

| What had happened | `request.status` | What the client does |
|---|---|---|
| It never arrived | `unknown` | sends the same bytes |
| It waits in the host's queue | `unknown` | sends the same bytes. The host settles the first, and answers the second from its record. |
| The host died before it was written | `unknown` | sends the same bytes |
| The host has only a claim of it | `waiting` | sends the same bytes |
| It committed, and the answer was lost | the receipt | takes it as the answer |
| It was refused, and the answer was lost | the receipt | writes the rejected record, then says `Refused` |
| Its ID has another digest: a defect | `RequestConflict` | `Paused` with the code, and never sends it again |
| The ledger was restored to before it | `unknown` | sends the same bytes; the limit of "exactly once" in `6a-editor.md` holds |
| The host has another key now | not asked: the client cannot act for the old key | says `Unknown` and drops the bytes. It never asks under the new key, whose `unknown` would mean nothing. |

- **An error without a record** (`6a-editor.md`, the table of answers): `Paused` with the code, and the same bytes again with the pauses of Waiting, unless they would fail again.
- **A document has one edit in flight,** but it can have more open requests, since giving an edit up does not settle it. They are sent in order. Past their limit in bytes the next one waits under `Paused`.
- **A slow answer** is no loss (O2). After 10 s without one the editor is told `Paused`, and the client goes on waiting on the same connection. The protocol client allows it: its read deadline begins with the first byte of a message (`transport/tracker.rs`).
- **Leaving the application** waits for the disk, not for an answer.

## Streams

- One subscription per document, resumed from the last cursor whose whole snapshot or commit was put into the shell's queue.
- `CursorInvalid` or a `stream.reset`: a new `stream.open`. The old text stays until the new snapshot is complete. The time for a snapshot (30 s, the editor's start value) runs over all attempts and stops only under `Paused`.
- `ResourceExhausted` is `Paused` with the code, and tried again with pauses. `SnapshotTooLarge` for a new snapshot too is `Closed` for this document alone: the next one would be as large.
- A version of more than 64 heads is paged with `frontier.heads` before it is installed. A `frontier_ref` is never kept over a connection.

## Files

**One directory, one process.** The crate holds a lock file in it, and a second process gets a code. The standard library has no file lock on Android; there the application is one process.

**The backup file,** one per document: version, repository, store, branch, document, the host's key, the IDs of the files it took over, then every `Kept` in order with its mark, `RequestId` and digest, and a SHA-256 over all of it. It is replaced as a whole: temporary file, fsync, rename, fsync of the directory. An empty backup removes the file.

- **At opening** a window takes over every file of its document that no living window has. Its own file is on the disk with all of that before it removes them, and one that is named in it as taken over is ignored. So a crash between offers nothing twice.
- **The marks** follow the table in `6a-editor.md`, with one addition: **if the store or the host's key is not the one in the file, every entry with a `RequestId` is marked.** Under another key the host answers `unknown` also for what it committed.
- **A damaged file, or one of a newer version,** stays where it is and is reported. No text is ever dropped in silence.
- **Without a host,** or when the document cannot be opened, the shell can still list the texts of the files, all marked.

**Rejected records** (O3): one file per refused request, on the disk before `Refused` goes out, also with backups off (S2 §1.7). It holds the request's bytes and digest, the key, and the receipt with its whole detail, whose pages are written as they come. It stays until the user disposes of it: the crate lists the records and deletes one when the shell says so.

## Limits on memory

Worst cases derived from today's `HostLimits`, not measured (D68).

| What | At most |
|---|---|
| Per connection: codec buffers, grown by the largest message so far | 9 MiB in, 4.1 MiB out |
| Per connection: one message while it is decoded | 9 MiB, freed after it |
| Per connection: one snapshot, and per stream one commit, while it is put together | 32 MiB each (`snapshot_bytes`), beside the old text |
| Per connection: pushes held behind a version of more than 64 heads | 8 MiB, the sum of the windows |
| Per document: open requests | 16 MiB together, the largest single request S2 allows |
| Per document: events the shell has not taken | 8 MiB, plus the one that passed it |
| Per document: versions | 32 bytes per head, for the last event taken and each in the queue |
| Per document: steps and answered undos | 24 and 32 bytes each, for the session |
| Per document: backups | the one being written and the newest one waiting; their size is in `6a-editor.md`, "What a crash can lose" |

On the host a connection reserves 25,798,397 bytes, whatever it does, and there are 12 ([P6 part 9](2-p6-9.md)).

## Dependencies

| Crate | Why | Cost |
|---|---|---|
| `deve-editor` without `layout`, `deve-protocol` | D141 | — |
| `deve-model` | the IDs and messages in `deve-protocol`'s own interface, which does not re-export them | none: in both already |
| `tokio` (`sync`, `time`) | the clock and the queues | none: `deve-protocol` has both features |
| `getrandom`, `sha2`, `thiserror` | IDs, the checksum of a file, errors; all in the workspace | no memory kept |

Never `deve-core`, `deve-ledger`, `deve-crdt`, `deve-render` or `redb`. `deve-protocol` and `deve-editor` without `layout` pass `cargo check` for `aarch64-apple-ios` and `aarch64-linux-android` (2026-12-26).

## What the CLI already has

| Code in `apps/deve/src` | What happens to it |
|---|---|
| none: calls, staging, credit and binding are in `deve-protocol::client` | shared already, used as it is |
| `launch/`, `endpoint/` | stay. They start processes and need `deve-ledger`'s `Descriptor`. A desktop connector can wrap them; where they live then is 6b's question. |
| `session/link.rs` (`Link`) | stays. It carries one command, bound to a journal entry, a device key and at most three reconnects. This crate carries a session without end and no key. The order of recovery is the same, and P6 is the contract of both. |
| `journal/`, `drafts.rs` | stay. A journal entry is on the disk before it is sent, and an editor's request never is (D131). |
| heads paging (`session.rs`), "does the host end with this code?" (`ends` in `link.rs`) | needed by both (O5) |
| the translation in `tests/ipc_flows/editor.rs` | a fixture. Once the rows below run through this crate it goes, and its checks stay. |

## Planned rows

Phase `6a`, due `6a-client`, state `planned`, mode `automated`. The four `editor_adapter_*` rows of [`6a-editor.md`](6a-editor.md#planned-rows) must run through this crate and not through a fixture.

| Row | Surface, lane | Outcome |
|---|---|---|
| `client_host_restart` | `ipc`, `pr` | The host is killed while an edit is in flight, once before and once after its commit, and started again. The client reconnects by itself, the edit is in the document once, and the screen ends with the text of view.get. |
| `client_damaged_store` | `ipc`, `pr` | A host that ends with StoreCorrupt is reached once more. After the same code again no further attempt follows, the document is closed with that code, and everything typed is in drafts. |
| `client_connection_limit` | `ipc`, `pr` | While all connections of the host are taken, the client starts no second host and keeps the typed text. When one is free it goes on by itself. |
| `client_slow_answer` | `ipc`, `pr` | While the host answers late, the client opens no second connection, and the edit ends with the late answer. |
| `client_changed_key` | `ipc`, `pr` | The host comes back with another key. An edit without an answer, and every text of an earlier session with a request, is offered as possibly in the document, and none is sent again. |
| `client_dependency_boundary` | `external`, `pr` | The normal dependency tree of deve-client, on all targets, names no deve-core, deve-ledger, deve-crdt, deve-render or redb. |
| `client_portable_builds` | `external`, `macos` | deve-client builds for aarch64-apple-ios and aarch64-linux-android. |

The tests are new files in `apps/deve/tests` against the real host, with the relay and the fault seams of `tests/common`. They need a development dependency in `apps/deve/Cargo.toml`. What becomes of a request and what a file means are pure functions with tests of their own in the crate.

## Open points

| | Question | Recommendation |
|---|---|---|
| **O1** | One connection per repository and process, or one per open document? | **One, shared.** A connection has room for four streams (8 MiB of windows, 2 MiB at least each), so four open documents, or three beside the file tree of 6b; a fifth is refused with a code. Both numbers are provisional limits of P6. Tabs that are not on screen can give their stream up later (6b). The price: while one document's call waits, the others see no change, since `deve-protocol`'s client has one call at a time. The host would take eight. One per document has no such wait, but reserves 25.8 MB each on the host and takes them from its 12. |
| **O2** | `6a-editor.md` says that a call without an answer in time drops the connection. A dropped connection keeps its place on the host until its calls are done, so a client that reconnects during one slow write can fill all 12. Change it? | **Yes: keep waiting,** with `Paused` after 10 s. A local host that dies closes the socket. A silent peer exists only over a network: the WebSocket item adds its own test for that. |
| **O3** | Who writes the rejected record of S2? `rejected/` and its format belong to the CLI's journal, on Unix only. | **This crate, in its own directory.** `deve request list` does not show it. Not taken: the format moved into a shared crate, which couples two stores for the sake of a list. |
| **O4** | D141 names two dependencies. The table above has five more. | **Read D141 as "of Deve's crates that hold behaviour"** and accept the table. |
| **O5** | Heads paging and `ends` are needed here and in the CLI. They belong in `deve-protocol::client`, which is not mine, and the CLI's files are P7's. | **Move them there,** as a commit of its own that the CLI takes over when P7 is done. Until then this crate has its own copy, named as such. |
| **O6** | No push tells that a document went to the trash or a grant was revoked. | **Leave it in 6a:** the next edit is refused, and its text becomes a draft. 6b opens the tree's stream anyway. Not blocking. |

## Docs this item updates

- `docs/acceptance/flows.toml`: the rows, once `6a.md` is there. The four `editor_adapter_*` rows become due with `6a-client`, since `6a-editor` cannot close them.
- `6a-editor.md`, whose accepted text this contract would change in four places: a silent host (O2); no `request.status` under an old key; every entry with a request marked after a change of store or key; and `SnapshotTooLarge`, which closes the document at the second time and not when the time for a snapshot is over.
- S2 §1.8, one sentence: the rejected record of an editor's request is kept by its client (O3).
- This file: each part's record.
