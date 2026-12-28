# Phase 6a: `deve-client`, one client's connection to a host

- **Status:** contract, third version, after two reviews by Codex ([what they changed](#reviews-of-2026-12-26)). The implementation record below includes the follow-up review fixes. The owner decided O1 to O4 of the [open points](#open-points) and three more changes of `6a-editor.md` (D143).
- **Phase:** 6a. Decided by D141 and D143; the reason for the crate is in `6a.md`. This is the shared client crate of [ADR 0024](../adr/0024-remote-client-mode.md), decision 2. Its first module is `E5` of [`6a-editor.md`](6a-editor.md).
- **Not repeated here:** what an answer of the host means for an edit, how an edit finds its own commit, names, resets and the marks after a crash are in [`6a-editor.md`, "Deve's adapter"](6a-editor.md#deves-adapter). The retry rules are [S2](2-s2.md) §1.7, the recovery order is [P6](2-p6.md#failures-part-8), the messages are the [wire document](2-p6-wire.md). This file says who does it, in which state, and at what cost. It covers host-signed mode only (D126 (9)): the client holds no key.

## What it owns

**An open document** is one document in one window, with one `Editor`; the panes of a split share it. The same document in two windows is open twice, and a document opened again is a new one: it has its own revisions, IDs and queue. A late answer for the old one settles its request and reaches no editor. "Per document" below means this.

| Thing | Owner |
|---|---|
| The document, its history, the record of every request | the host |
| The `Editor`, its clock, the queue, drafts and the caret; the rule that a preview sends no edit | the shell |
| `Revision` numbers and what they stand for (heads, fingerprint, cursor) | this crate, per document |
| `RequestId` per `EditId`, `IntentId` per `StepId` | this crate, per document, drawn from the system's random source |
| The `OpId` of each answered undo, which a redo names | this crate, per document, copied from the receipt |
| The [tree and its commands](#the-tree), including unseen ends | this crate, under [6b](6b.md#who-owns-what) |
| The bytes and digest of an editor request, the key they were made for, every resend | this crate, in memory, until S2 calls the request settled |
| Subscriptions, cursors, credit | the subscription and its last cursor: this crate. Numbering, staging and credit: `deve-protocol::client`, as today |
| The backup file and the rejected records | this crate, in a private directory that the application names and keeps out of system backups |
| Reaching a host, starting one, proving who the peer is | the application, through a **connector** |

**Not here:** windows, the outbox and signing, finding or starting a host, socket paths, looking a document up by its path (it is opened by `DocId` and `BranchId`), history and review surfaces.

**The connector** is one async function of the application. It gets the repository and the store, and gives a `deve-protocol` client after its `hello`, or a code with `Later` or `Final`. With either it says whether a host reported damage meanwhile, as `launch::start_after` does. That client refuses any other repository or store by itself. On the desktop it can wrap `launch`, which needs the `hello` itself to know that the host lives. On other platforms it is another transport or a host in the same process. Only the connector may start a host, and never after HTTP 503.

## How it runs

- **One future owns the socket.** The application runs it on any tokio runtime with a clock. `deve-protocol`'s client has one call outstanding, and dropping a call drops the connection. So nothing cancels a call, `Abandon` included, with two exceptions: "try now" on a call that is overdue (below), and the end of the application. Only the wait for a push is given up, through `event_or`.
- **An acknowledgement can hang inside `event_or`,** which sends those it owes first and does not look at its `stop` meanwhile. So the driver has to show since when one has been waiting. That is an addition to `deve-protocol::client` (O5).
- **Documents and the tree take turns,** one call each. While one waits, no push is offered to any of them.
- **Each document has a disk thread of its own for its backups,** and one more thread writes the rejected records of all. So a backup waits for one write of its own file at most, and the bound of S2 §1.7, one interval plus two local writes per window, holds with several windows. It never waits for the connection or for a record. Tree files have one further worker from the first tree opening until shutdown, including after the tree closes. At most six disk threads if four documents then open.
- **A `Submit` waits** until every backup before it, or a newer one, is on the disk (duty 6). Of several backups that wait, only the newest is written. If a write fails, the editor is told `Paused`, and it is tried again.
- **The shell never blocks.** It takes `HostEvent`s from a queue, one per document, and hands over the editor's requests before it takes the next event. So a `Submit` names the last event taken. The heads of that revision and of all in the queue are kept.
- **Of the connection's state only the newest is kept** in the queue, so a connection that comes and goes does not fill it.
- **A shell that does not take its events** loses the stream, not the events: past the queue's limit the crate closes that subscription, and resumes from the last queued cursor when there is room.

## States of a connection

| State | What the editor is told | Next |
|---|---|---|
| **Connecting:** the connector works | `Paused` | connected: Settling. `Later`: Waiting. `Final`, or the second report of damage: Ended |
| **Waiting:** 100 ms, doubled up to 10 s | `Paused` with the last code | the time is over, or the shell says "try now", but never within 10 s of a drop by "try now": Connecting |
| **Settling:** the open requests, then the stream, per document or tree | `Paused` | each document goes to Up on its own. A loss: Waiting |
| **Up** | `ReadWrite`, or `ReadOnly` if the session has no author | a loss after 10 s of Up: Connecting, and the pause begins at 100 ms again. An earlier loss: Waiting |
| **Ended** | `Closed` with the code. What was typed is in drafts and in the backup. | only opening again |

- **What a code does to the connection** is `ErrorCode::disposition` in `deve-model`. This crate has no second table.
- **`Final`:** another repository or store, an incompatible version, and a start that is refused with `StoreCorrupt`. **`Later`:** everything else, HTTP 503 and a host that stops with `StoreIo` included.
- **Damage is counted in reports, and the second one ends the client.** Nothing in between resets the count. The error, a `StoreStopped` with that cause and the Close of one connection are one report. What one call of the connector heard is one too. A call can meet several hosts: `launch` goes on until it connects, two hosts that it started end unexpectedly, or its time is over. So the bound is one call and not one host, as in the CLI (`session/link.rs`).
  - **After the first report there is one recovery.** If the connector then hears damage and does not connect, that is the second report, also with `Later`.
  - **If it connects,** what it heard on the way does not count, since that can be the same host on its way out. Damage on the new connection is the second report.
  - A call that neither connects nor hears damage, as with HTTP 503, has met no damaged host. It is `Later` like any other, and the count stays at one.
- **What the count is still for.** Under D138 a store whose block failed its checksum does not start again, so the next attempt is `Final` by itself. The count is for what a start does not see: damage above the blocks, such as a row that cannot be decoded, and a host that was killed before it could leave its checksums. Without it the client would start such a host for ever.
- **"Try now"** ends the current retry pause for connecting, subscriptions,
  status questions, sends, reads and records. It also wakes backup,
  tree inventory and end retries without a socket. Keep the phase and the evidence still
  needed, the snapshot deadline and the next backoff. It does not interrupt
  disk I/O or repeat an action that needs explicit user confirmation.
  - **If an answer is overdue** (O2), that of an acknowledgement included, it drops the connection and with it the call that waits.
  - **If only a new connection can help** (`AuthorNotBound`), it drops the connection too, but lets a call that is not overdue end first.
  - **After such a drop** the connector is called again after 10 s, and no further click shortens that. This limits the rate, no more: a host that hangs keeps every dropped connection, so its 12 places can still fill up.
- **An author who appears later** is seen only by a new connection, since a session keeps its author (D69). So `AuthorNotBound` is not tried again on the same one, and "try now" makes a new one, also with that edit in flight.
- **When the last stream is closed** and no request is open that a resend could settle, the connection closes, so that the host's idle exit can count.

## A request after a loss, a restart or a lost answer

These are one case for the client: it holds bytes without a receipt and does not know how far they came. After the `hello` it compares the host's key, and then asks `request.status` for each request it has sent, before it resumes a stream.

| What had happened | `request.status` | What the client does |
|---|---|---|
| It never arrived | `unknown` | sends the same bytes |
| It waits in the host's queue | `unknown` | sends the same bytes. If the first ends with a receipt, the second gets the same one. A result without a record, such as `ClockUnavailable`, leaves nothing, and the second is judged afresh. |
| The host died before it was written | `unknown` | sends the same bytes |
| It committed, and the answer was lost | the receipt | takes it as the answer |
| It was refused, and the answer was lost | the receipt | writes the rejected record, then says `Refused` |
| Its ID has another digest: a defect | `RequestConflict` | `Paused` with the code, and never sends it again |
| The ledger was restored to before it | `unknown` | sends the same bytes; the limit of "exactly once" in `6a-editor.md` holds |
| The host has another key now | not asked: the client cannot act for the old key | says `Unknown`, for an undo or redo too, and drops the bytes for good. A request that is open with `RequestConflict` gets its rejected record first (D51). It never asks under the new key, whose `unknown` would mean nothing. |

`waiting` is no row here: it is an answer about signed entries, and a command never waits (S2 §1.5).

- **The price of another key:** an undo or redo without an answer leaves no text behind. If the old host never did it, it is lost, and the user presses again.
- **A decoded contradiction** in a correlated receipt, its pages or the inclusion or history proof ends that edit with `Unknown(ClientProtocol)`. The editor keeps the marked draft. During recovery a contradictory status leaves the text marked. If a contradiction prevents settlement, keep the bytes charged under S2 until the key changes or the client exits, without replay or further status calls. The shared driver opts into `isolate_edit_errors`. Ordinary protocol sessions stay strict. Undecodable replies and wrong call IDs still end the connection.
- **An error without a record** (`6a-editor.md`, the table of answers): `Paused` with the code, and the same bytes again with the pauses of Waiting, unless they would fail again.
- **A document has one edit in flight,** but it can have more open requests, since giving an edit up does not settle it. They are sent in order, but one that was given up holds no later one back.
- **The size of a request is computed before it is queued.** One over S2's 16 MiB is not sent. It is `RequestTooLarge` here, as it would be from the host: `Paused` with the code until the user gives it up (`6a-editor.md`, the table of answers). A single character can meet this, since a base of 524,288 heads takes the 16 MiB by itself.
- **When the connection's allowance for bytes is full,** the next request waits under `Paused` with a code of this crate. It says that nothing more can be sent until an open request is settled or the application ends. Requests that were given up and cannot be settled count too, for example under `AuthorNotBound`, and closing their document does not free them. So the queue has no promise to move on. Requests that wait get room in the order in which they came.
- **A slow answer** is no loss (O2). After 10 s without one **every stream of the connection** is told `Paused`, not only its own, since no other call or push gets through. An acknowledgement and the opening of a stream count as calls. The client goes on waiting on the same connection until the user says "try now". The protocol client allows it: its read deadline begins with the first byte of a message (`transport/tracker.rs`).
- **Closing a document or the application** waits for the disk, never for the host.

## Streams

- One subscription per document or tree, resumed from the last cursor whose whole snapshot or commit was put into the shell's queue. Each asks for the smallest window, `window_min_bytes` (2 MiB), also when it is the only one. Two of 4 MiB would fill the connection's 8 MiB, and a third document could not open.
- `CursorInvalid` or a `stream.reset`: a new `stream.open`. The old text stays until the new snapshot is complete. The time for a snapshot (30 s, the editor's start value) runs over all attempts and stops only under `Paused`.
- **A second reset or expiry,** with no complete snapshot in between, is answered with the pauses of Waiting, and only the first one at once.
  - A document that is Up stays so meanwhile. The time for a snapshot runs on in these pauses, and ends the loop.
  - One that is Settling is `Paused`, so that time stands still. There the loop has no end of its own. The user can close the document.
- `ResourceExhausted:Versions` passes: `Paused` with the code, and tried again with the pauses of Waiting, without an end of its own. The user can close the document.
- Four documents fit, or three and one tree. A fifth stream is refused by this crate itself, with a code of its own (O1). So `ResourceExhausted:Subscriptions` from the host means that the numbering is used up, and the client makes a new connection. So does `AssemblyLimit` of the connection when the client has no upload open there: the upload numbers are used up.
- `FrontierRefExpired` while heads are paged: what is staged goes, and the last text stays. The subscription is closed first, and then a new one is opened, since the old one keeps its window until then.
- `SnapshotTooLarge` for a new snapshot too is `Closed` for this document alone: the next one would be as large.
- A version of more than 64 heads is paged with `frontier.heads` before it is installed. A `frontier_ref` is never kept over a connection.

## The tree

[D152, desktop contract](6b.md#commands-of-the-tree) extends the original 6a scope.
One `Client::tree(branch)` at a time uses the document connection. Its `Tree` belongs
to the shell. `try_next`, `poll_next` (latest waker) and `next` work from opening.
A `Snapshot` makes the tree available, a `Changed` installs one commit. `Access`
keeps only the latest state. `Closed` ends the stream. The shell can learn about
commands even while the first snapshot waits. `close` waits for local work already
handed over, never for the host. Dropping the handle neither cancels commands nor
confirms that any result was shown.

The handle indexes nodes by ID and children by parent and ID, trash included.
`ROOT` and `TRASH` are implicit. Names can repeat. The shell orders the children.
A move changes just that node and its old and new links. Take the whole event
before exposing any of it, even if a parent comes last. A reset or invalid cursor
leaves the old tree in place through the last part and heads of its replacement.
Resume from the last complete event queued. Only taking a version changes the
base used by `submit`, even on commits with no changes to this scope.

`submit` returns a fresh request ID immediately. Each action gets a fresh intent.
It captures the taken heads, author, key and arguments. Missing IDs, invalid wire
fields, a second action on one open target, no author, a pause, an oversized
request or a full queue are local errors. No file is made. A create has no
target until its receipt. No guessed ID or dependent action. The host decides
conflicts, rights, placement and cycles at the recorded base, per S2 §2.5.
A `Given` event means the file is durable. A local failure is reported separately
from a host refusal. `abandon` asks to stop waiting. Its event frees the row and
warns that the command may still take effect. An end carries the command and
either the node ID, the refusal code, an unknown outcome or D156's qualified
negative. Only `shown(id)` after presentation acknowledges an end.

### One file per tree command

The [locked directory](#files) holds `<repo hex>-<request ID hex>.tree`. One worker
per repository owns its files, in creation order across branches. After publication only summaries need wait in memory. `Files::commands(repo)` reads one file at a time without a host.
It gives the identity, branch, action with its arguments and state, and lists
unreadable paths. Check the name, fields, version, exact length, request digest
and checksum. Leave an unreadable or future file alone. The CLI uses other files.

| Field in order | Encoding, big endian |
|---|---|
| Version | u16, 1 |
| Sequence | u64, one above the last still present, from 1, never wrap |
| Repository, store | 32 bytes, then u64 length and the raw instance bytes |
| Creating key, request ID, digest | 32, 16 and 32 bytes |
| Request | u64 length, then exactly the canonical RequestV1 including repository, method, author, branch, base, intent and the action's IDs and name where applicable |
| State | u8. 0 open, 1 abandoned, 2 done plus node ID (32 bytes), 3 refused plus code (u64 length and UTF-8), 4 unknown, 5 not carried out as far as Deve knows, 6 shown unknown, 7 held plus code as in 3 |
| Checksum | SHA-256 of all preceding bytes |

### Transitions

Only a matching repository, instance and key permit a call for a command. The protocol checks
repository, key, request ID and digest on both direct and status receipts.
A create needs one op and its ID in the detail. The other four return the
target ID, even on “already achieved”. A receipt never edits the visible tree.

| State | Event | What follows |
|---|---|---|
| Publishing | File and directory synced | Open, report Given. Before that no call |
| Publishing | Disk error | No send. Distinguish an absent file from uncertain durability after rename |
| Open | First send on an uninterrupted connection | Send recorded bytes, one command at a time in order |
| Open | Restart or connection loss | Ask status first. Only on unknown may the identical request take a send turn beside the streams |
| Open | Cannot send for this author | Wait for a new session for that author only. Keep the order among the other authors. Status may still supply a receipt. Never substitute an author |
| Open | Passing error without a record | Stay open, retry with growing pauses as for edits |
| Open | Abandon | Stop new sends, publish abandoned, report it. A pending call may still answer |
| Abandoned | Next connection, same store and key | Ask status once. Loss leaves it abandoned for the next connection. Never send |
| Abandoned | Unknown from that question | End with “not carried out as far as Deve knows”. It may still be in the host queue (D156) |
| Open or abandoned | Other store or key | No question or send. End unknown, it may be in the tree |
| Open or abandoned | Matching commit | Publish done |
| Open or abandoned | Rejected or RequestConflict | Publish the full rejected record first, then refused with the code. No resend |
| Open | Contradictory evidence, waiting or DigestMismatch | Report the problem and hold. No inference of success or refusal |
| Held | Reopen | Preserve the code. No automatic send. Abandon or a different namespace works as for open |
| Abandoned | Contradiction or an interrupted detail | Keep the file. The next connection can still settle it |
| End | Opening or publication | Report it, possibly again after a crash. No more host calls for it |
| End | Shown | Remove and sync the directory, except for unknown. Rejected records still require explicit disposal |
| Unknown | Shown | Retain bytes as shown unknown under S2 §1.7(2). No repeat notice or resend even if the old key returns |

Until a new state is durable, do not announce it. A failure after rename
or unlink reports `ClientPublicationUncertain`. The visible file may have
changed. A refused first publication never runs in this process. Inspect the
files before repeating the action. Further submissions try the disk normally.
Retry a failed abandon or display acknowledgement explicitly. Only a durable
abandon survives a restart reliably. In this process a failed change blocks
resends even after reconnection. A known end retries locally with growing
pauses while the application runs, even after closing the tree. A close fence
reports outstanding changes and an unreported failed first publication.
If loading a known request encounters an I/O error, report Waiting with its
ID and ClientIo, release its byte allowance and retry with growing pauses.
An invalid or unsupported file stays in place. Report failure with the
known ID and the unreadable path. Do not retry a send from such bytes.
An interrupted status or missing page never counts as an unknown answer. Neither
does a status already in flight at abandonment. Finish a matching late receipt.
If an upload was cut short, discard the connection before another upload.
D51's conflict record retains the bytes. Only D156 permits retiring an
unanswered, abandoned request on the strength of an unknown status.

All other events leave the file alone. At a new connection include earlier
publications still in progress. Before opening or resuming the tree, check
the namespace and ask status for every open or abandoned command from
before this hello. A passing status error holds back the tree for its first
pause only. The question continues beside the streams with growing pauses.
It never authorizes a send. Ask the other questions even while one is waiting.
A first send, resend or local publication of a result does not hold back the
tree, including a fresh snapshot after a reset. Preserve the order of sends.
Keep pending commands observable so the user can give one up.
Edits and commands share the reservation, status, upload and rejected record
paths. One socket turn is still one call. A matched late refusal still gets
its record turns after the last stream closes. Waiting for an author releases
the current tree bytes and need not keep an idle connection alive. At shutdown
finish local publications and leave unresolved files for the next opening.
There is no shutdown timeout on document backup workers. In
`src/shell.rs`, `Document::close` waits for the last write and the worker,
and `Hub::drained` waits for all window permits. The tree follows the same
rule. In `src/connection.rs` the driver waits for `Commands::stop`, whose
join in `src/tree/worker.rs` has no timer. Blocked filesystem I/O can
therefore delay shutdown. The 10-second deadline in
`src/connection/exchange.rs` applies only to a rejected record.

### Crash points

| Last step reached | Recovery |
|---|---|
| Creating, writing or syncing the temporary file | Ignore temporary names. The old file, if any, still governs |
| Rename before directory sync | Either complete generation may remain. Sync the directory before relying on it |
| Given, before send or before commit | Ask status. Only an open command can go again |
| Host committed, answer lost | Status supplies the end and the created ID even if the node has moved |
| During record, or after record before end | Recover by status. Restart detail at page zero. The same record has the same name |
| Durable abandonment | Only the final status question remains |
| Durable end before showing or during removal | Tell the same end again if present. Only an acknowledged end can be absent |

At most 64 open (including held) or publishing commands per repository. Abandoned and ended
commands take no such place. Unseen results and abandoned files can accumulate.
Each new hello collects outstanding final questions once. A turn checks
only the first unasked or earliest delayed final question alongside the
open commands. A deferred or answered question leaves this queue.
Only the current send consumes the shared allowance. Snapshot, queue, retry and
stream limits apply as above.

## Files

**One directory, one process.** The crate holds a lock file in it, and a second process gets a code. The standard library has no file lock on Android; there the application is one process.

**The backup file,** one per document: version, repository, store, branch, document, the host's key, the IDs of the files it took over, then every `Kept` in order with its mark, `RequestId` and digest, and a SHA-256 over all of it. It is replaced as a whole: temporary file, fsync, rename, fsync of the directory. An empty backup removes the file.

- **At opening** a document takes over every intact file of its kind that no living one has. One registry in the process gives them out, one opening at a time. A file that another intact file names is ignored, but it is taken over too.
  1. The new file names the intact files taken over, including those ignored, and the ancestry named by their intact roots. It never adopts a list from a rejected ownership cycle. It is on the disk before anything goes.
  2. Only the covered intact files are unlinked, and the directory is fsynced.
  3. Only then may the new file drop the names, or go when it is empty.

  So a crash at any point, and one after it, offers nothing twice.
  On close release the window's own file and all unfinished predecessors
  under the same registry lock. An opening between the two releases could
  otherwise inherit settled words from a predecessor alone.
- **The marks** follow the table in `6a-editor.md`, with one addition: **if the store or the host's key is not the one in the file, every entry with a `RequestId` is marked.** Under another key the host answers `unknown` also for what it committed. The marks are set for each file found by itself, before the texts are put together. A text without a mark is surely not in the document only if the ledger was not restored since the text was first sent (`6a-editor.md`, "The marks after a crash").
- **A damaged file, or one of a newer version,** stays where it is. The document opens and the shell reports the paths from `Document::unreadable_backups` after start. A file with contradictory ownership is also left in place. An unreadable successor may have replaced an older file or submitted a draft. Mark every inherited text at that opening as possibly in the document, even without a request ID. Keep the marks in the takeover file. A file gone between listing and reading restarts the inventory from scratch. Four interrupted scans return `WouldBlock`.
  Whoever defines the next file version must say how its reader learns that an older program ran in between.
- **If a backup cannot be read** for an I/O reason other than disappearance, opening fails with `FileError::Unreadable(path)` before taking over any file. Retry after repair. Otherwise a temporarily hidden predecessor could outlive the only file that names it and offer an unmarked draft again.
- **Without a host,** or when the document cannot be opened, the shell can still list the texts of the files, all marked. `Files::saved` reports read errors by path and continues.

**The offline list (6b F9).** Call `Files::overview` away from the UI thread.
It needs neither a host nor a layout. An `Overview` has four lists, up to
10,000 rows in all. Check both `more` and `changing` before treating the
list as complete. Show the available rows and offer to refresh while the
directory is changing.

- Each `SavedDocument` gives the repository and address (branch and document
  IDs). Its `texts` gives one `TextSize` per text in `Files::saved` order,
  with UTF-8 bytes removed and inserted over all swaps and the modification
  time of that file. Every text is marked as possibly in the document.
  A text is `open` only if a living window holds its file, either as its
  own or by takeover. Leave that text to the window. The row is `open`
  when all its texts are. Another window at the same address can leave a
  text behind. Call `Files::saved(row.repo, row.address)` to read and copy
  the current texts. Both reads include held texts and claim nothing.
- Each `Refusal` gives repository, method, node if known, code and a `Record`
  to read or explicitly dispose of.
- Tree entries have the same states and order within each repository as
  `Files::commands`. No offline action is available. Look up document names
  by ID once connected. Show control characters in command names visibly.
- `unreadable` pairs each bad path with an I/O error kind. This includes
  foreign names, damaged contents, unsupported versions and read errors.
  The lock and private temporary names are not published files. No file
  is repaired, renamed or removed.

The scan decodes one file at a time. It keeps the names, ownership and
size summaries and the rows for this call. As in `saved`, an intact
successor suppresses the files it covers even when it has no text.
Recheck published names after reading. A takeover may have removed its
predecessors and then shed their IDs during the scan. A missing file
counts as a change even if its name is back by the next listing. Foreign
names are reported from the last listing and never cause a retry.
On a retry, reuse summaries only for the same file generation (length,
modification time and, on Unix, inode). After four interrupted passes
return the available rows with `changing` set. A later read may see a new
version even under an unchanged name.

**Rejected records** (O3): one file per refused request, on the disk before `Refused` goes out, also with backups off (S2 §1.7). It holds the request's bytes and digest, the key, and the receipt with its whole detail, whose pages are written as they come. It stays until the user disposes of it: the crate lists the records and deletes one when the shell says so.

**Reading a rejected record.** `Record::read` checks the existing
`DEVE-REJECT` v1 header, checksum, file name (key, ID and checksum), request
length, digest and command, and the entire refusal through the last byte.
`RejectedRequest` gives back the canonical bytes, identity, method, code
and the receipt with all detail pages joined locally. A RequestConflict has
no receipt. The node is the document for an edit, the parent for a create
and the target for a rename, move, delete or restore. Undo and redo name
intents or operations. Their files have no document ID to show offline.
A read never resends the command or authorizes disposal.

**Offline read budget.** Before allocating a whole file for a backup
summary or a refusal, check its open length against the S2 §4.3 aggregate
assembly budget (64 MiB). Report `FileTooLarge` by path and leave the file
in place. The overview borrows the request and detail from that one buffer.
Only `Record::read` makes owned copies. This local read limit can also
exclude a valid large file. S2 limits the request to 16 MiB and each detail
page to 64 KiB. It gives no matching bound for the sum. A backup can inherit
many drafts and their deletions ([6a editor](6a-editor.md#what-a-crash-can-lose)).
Neither publication nor document takeover nor `Files::saved` changes.

**A slow rejected record.** The socket waits for each write, including each detail page. After 10 seconds all started windows see `Paused(SlowAnswer)`. Their backups and close still work. “Try now” cannot interrupt a disk write. When it finishes the pause clears. Shutdown waits for the current local write until it finishes or reaches its original 10-second deadline. It leaves an overdue write immediately and never waits for another page from the host. A detached worker retains the directory lock until its I/O returns and may finish publication. An application exit can interrupt that work. No `Refused` is promised at shutdown.

**What 6a shows of durability.** The directory is created when first needed, and its parent is fsynced before a file in it is relied on. The steps of taking over and replacing are one function. A model test runs it with a kill at each step and with the loss of any subset of what was not fsynced. On Linux and macOS a process is also killed at each step. Windows (replacing, flushing a directory), Android (the lock) and iOS are open until their shells.

## Limits on memory

Worst cases derived from today's `HostLimits`, not measured (D68).

| What | At most |
|---|---|
| Per connection: codec buffers, grown by the largest message so far | 9 MiB in, 4.125 MiB out |
| Per connection: one message while it is decoded | no number yet. The host's 9 MiB are proved for its own input. A test here counts the largest push. |
| Per connection: one snapshot, and per stream one commit, while it is put together | 32 MiB each (`snapshot_bytes`), beside the old text or tree |
| Per connection: pushes held behind a version of more than 64 heads | 8 MiB, the sum of the windows |
| Per connection: admitted edits, including those of closed documents, and the current tree request | 16 MiB together. That is the largest request S2 allows, so one that is alone fits. Those that cannot be settled keep their part. |
| Per document: a `Submit` that waits for that | the edit as the editor gave it, 1 MiB of inserted text |
| Tree: installed nodes | one name and one ID entry and parent link per node, proportional to the current tree |
| Tree: commands | 64 submissions sharing a base per taken version until published (under 16 MiB of IDs per distinct pending base), one file at a time plus a summary per surviving file |
| Per stream: events the shell has not taken | 8 MiB, plus the one that passed it |
| Per stream: versions | 32 bytes per head, for the last event taken and each in the queue |
| Per connection: one fingerprint | a copy of the heads and 4 bytes: 16 MiB and 4 bytes for 524,288 heads. The host can name no version over 32 MiB of IDs. |
| Per document: steps and answered undos | 24 and 32 bytes each, for the session |
| Per document: backups | the one being written and the newest one waiting; their size is in `6a-editor.md`, "What a crash can lose" |

On the host a connection reserves 25,798,397 bytes, whatever it does, and there are 12 ([P6 part 9](2-p6-9.md)).

## Dependencies

| Crate | Why | Cost |
|---|---|---|
| `deve-editor` with `default-features = false`, `deve-protocol` | D141 | — |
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
| heads paging (`session.rs`), "does the host end with this code?" (`ends` in `link.rs`) | both move to `deve-protocol::client` (O5). The paging then allocates the IDs once, for exactly `count`, as the wire document asks. Before that it checks `count` against `snapshot_bytes`, since the number is the host's. |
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

**Plain tests** (D86), each with a control:

- the same first edit in two windows gives two edits, and a late answer for a closed document reaches no editor;
- a refusal with backups off leaves its record before `Refused`; a receipt that changes while its pages are read is asked for again;
- leaving before the backup's time has the text on the disk; closing under a call without an answer returns;
- an edit in several parts, also with a loss between two of them; a largest request alone; one over 16 MiB, which is not sent;
- an allowance that is full of requests nobody can settle gives its code, also after their documents are closed;
- an open `RequestConflict` has its record when the host comes back with another key;
- four documents open at once, and one of them opens its stream anew;
- "try now" twice in a row, during a call and during an acknowledgement without an answer: one drop, and 10 s to the next attempt;
- backups of four documents due at once, with one disk write held: the others are written;
- damage seen by the connector beside a success and beside a failure, each as the first and as the second report, and by a connection; a 503 after the first report;
- a host that ends right after each `hello`, and a stream that is reset or expires again and again, are tried with growing pauses; a queue that nobody empties keeps its bound.

## Open points

| | Question | Answer |
|---|---|---|
| **O1** | One connection per repository and process, or one per open document? | **Decided (D143): one, shared.** A connection has room for four streams (8 MiB of windows, 2 MiB at least each), so four open documents, or three beside the file tree of 6b; a fifth is refused with a code. Both numbers are provisional limits of P6. Tabs that are not on screen can give their stream up later (6b). The price: while one document's call waits, the others see no change, since `deve-protocol`'s client has one call at a time. The host would take eight. One call that hangs pauses all of them (O2). One per document has no such wait, but reserves 25.8 MB each on the host and takes them from its 12. |
| **O2** | `6a-editor.md` says that a call without an answer in time drops the connection. A dropped connection keeps its place on the host until its calls are done, so a client that reconnects during one slow write can fill all 12. Change it? | **Decided (D143): yes, keep waiting,** with `Paused` after 10 s, and let "try now" drop the connection, with 10 s before the next. A local host that dies closes the socket. One that hangs is not woken by a second connection, which only takes a place. Not taken: Codex's proposal of a deadline that drops the connection by itself. A silent network peer is for the WebSocket item. |
| **O3** | Who writes the rejected record of S2? `rejected/` and its format belong to the CLI's journal, on Unix only. | **Decided (D143): this crate, in its own directory.** `deve request list` does not show it. Not taken: the format moved into a shared crate, which couples two stores for the sake of a list. |
| **O4** | D141 names two dependencies. The table above has five more. | **Decided (D143):** the table is accepted. D141 is read as "of Deve's crates that hold behaviour". |
| **O5** | Heads paging and `ends` are needed here and in the CLI. | **Decided** by the ordering session: both move to `deve-protocol::client`, in a commit of its own before this crate's first code, over `ErrorCode::disposition`. The sign that an acknowledgement is waiting goes there too. |
| **O6** | No push tells that a document went to the trash or a grant was revoked. | **Leave it in 6a:** the next edit is refused, unless another grant allows it, and its text becomes a draft. 6b opens the tree's stream anyway. Not blocking. |

## Reviews of 2026-12-26

**The first** (`85ef3c1b4`) named eight blockers, three smaller points and one thing to verify. Taken in: taking over files (B2), the disk threads (B3), the condition of the marks (B4), counting damage (B7), the limits (B8), the three smaller points, and what is tested on which platform. B6 is taken in part, in O2. Two were not taken:

- **B1, two windows could make the same request.** A document is one window's, and its `RequestId` is random, so two first edits are two requests. The definition now says it for reopening too, and a test holds it.
- **B5, keep the bytes when the host has another key.** `6a-editor.md` gives such a request up, for the reason of D116 (S2 §1.8): what was sent under the old key ended with the host that had it. The text is in a marked draft by then. If the old key came back and the bytes were sent, a text that the user has put back would be there twice.

**The second** (`541ab8762`) closed B1 to B3 and named what was left of B4 to B8, two blockers beside them (windows, and a request in the host's queue) and two smaller points. All of it is taken in, with one exception:

- **B5, again: keep the bytes of the old key,** without sending them. D143 (5) decides against it. What the review showed about an open `RequestConflict` is taken in.

## Docs this item updates

- `docs/acceptance/flows.toml`: the rows, once `6a.md` is there. The four `editor_adapter_*` rows become due with `6a-client`, since `6a-editor` cannot close them.
- `6a-editor.md`, whose accepted text D143 changes in four places (`de524ae14`): a silent host (O2); no `request.status` under an old key; every entry with a request marked after a change of store or key; and `SnapshotTooLarge`, which closes the document at the second time and not when the time for a snapshot is over. The second review changes four more: since when the ledger must not have been restored, in the text and in the row `editor_adapter_killed_client`; the rejected record of an open `RequestConflict` when the key changes; and the pauses between resets, in "After a reset".
- S2 §1.8, one sentence (`de524ae14`): the rejected record of an editor's request is kept by its client (O3).
- This file: each part's record.

## Implementation record

### Dependencies and targets

On macOS at `92750b5af`, the normal tree for all targets had 95 lines
and 58 distinct package versions including the root. The seven direct
dependencies are the ones in [Dependencies](#dependencies). The lock file
adds the member and its use by the app tests. No version changed.

For `client_dependency_boundary`, use the same tree with one package
name at the start of each line. Keep the tree in the evidence.

```bash
set -o pipefail
cargo tree --locked -p deve-client -e normal --target all --prefix none |
awk '{ print } NR == 1 && $1 == "deve-client" { root = 1 } $1 ~ /^(deve-core|deve-ledger|deve-crdt|deve-render|redb)$/ { blocked = 1 } END { exit !root || blocked }'
```

The pipeline exited 0. On that output the filter returned 1 for each
forbidden name added separately and for a missing root. Upstream failure
also fails the pipeline.

For `client_portable_builds`, check the two targets independently of
features that the desktop selects.

```bash
cargo check --locked -p deve-client --target aarch64-apple-ios &&
cargo check --locked -p deve-client --target aarch64-linux-android
```

Both checks exited 0. Substituting a nonexistent target in either position
made the command exit 101. These are cross-checks of Rust code. Neither
check runs a phone shell, links an application or exercises its filesystem.

### A connection and its files

The code follows the contract above, from `b72ef1959` through
`23517aafb`. This is the record of the implementation. The opening
status and decisions above are the accepted baseline.

In `crates/deve-protocol/src`, `client/heads.rs` checks the advertised
count against the peer and local snapshot limits before reserving the
IDs once. It verifies the pages and fingerprint. `client.rs` and
`client/driver.rs` expose the stop decision over `disposition`, the
acknowledgement's start and failure, and the negotiated binding.
`apps/deve/src/session.rs` and `session/link.rs` use the shared checks
(O5). The later upload change in `parts.rs` and the driver gives up
the socket between calls of the same plan. One assembly keeps its
number through the last part. The CLI still drives this loop to completion.

Under `crates/deve-client/src` the files divide the work as follows.

| Files | What they hold |
|---|---|
| `lib.rs`, `shell.rs`, `shell/events.rs` | Address and errors, the application handles, one mailbox and one queue per opening. Only taking an event advances the shell's base. Charge even an empty event, keep the first to pass 8 MiB and suspend that subscription. |
| `identity.rs`, `submission.rs` | Complete versions, per-opening IDs and answered undo IDs. Compute the length from the empty base and the number of heads. Reserve up to 16 MiB across the connection in arrival order. Build the command once outside the mailbox lock. |
| `policy.rs` | The decision after loss or an answer, damage across connector calls and established connections, and growing delays. |
| `connection.rs`, `connection/socket.rs`, `connection/schedule.rs` | The driver, the wait on a call or a push, the clock and the turns of windows and outstanding requests. Each live window asks for the minimum credit. |
| `connection/write.rs`, `connection/opening.rs` | The request through settlement, and the lookup and durable takeover of older texts before the first snapshot. |
| `connection/stream.rs`, `connection/stream/install.rs` | Lost cursors, stops, resets, active snapshot time, staged versions, paging, installation and acknowledgement. |
| `delivery.rs`, `proof.rs` | Translate complete changes. Check the receipt's op pages, inclusion at the queued version, split insertions, scalar names and caret. |
| `backup.rs`, `backup/codec.rs`, `seal.rs` | Stored fields, version, per-file evidence and marks, and the checksum shared by both file kinds. |
| `files.rs`, `files/replace.rs`, `files/rejected.rs` | Directory lock, inventory and claims, one sequence of publication steps, offline reading, rejection pages and explicit disposal. |
| `disk.rs`, `disk/records.rs` | A backup worker per window, a durable sequence number for each submit to wait for, and one separate record worker. |

The shell passes `Files::open`'s handle to `client`, runs `Driver::run`
with its connector and calls `Client::open` per window. It gives
`Document::start`'s result to the editor and sends **all** the editor's
requests before taking another event. The shell also has the editor's
clock. After every call, `release_pointer` included, it asks `next_call`
and calls `tick` at that time. It shows the step that `tick` returns and
then sends the requests. A single-threaded shell can
poll `Document::poll_start` before the first snapshot. Like `start`,
it returns the snapshot or the same error. While pending, `waiting()`
reports the host with its code (including older request lookups), the
disk during claim or durable takeover, or the text during subscription.
Connection loss takes precedence during a retry. Only the latest start
waker is kept. A changed answer or completion wakes it. A concurrent
completion can make the answer `None` before the next poll.
After start, the shell can call `Document::poll_next` and still send after `Pending`. The latest
waker replaces the previous one. After a wake, drain events and poll
again to arm the next wake. `next` uses that same poll, and all three
calls consume one queue in `try_next` order. At close it hands over the current
backup and waits for the disk. Close takes over the notification. If it
fails or is cancelled before retirement, it wakes the last poller to
register again. Successful retirement needs no wake. With backups disabled, before start or
after retirement, pass an empty list. Other input then returns `Order`.
`Client::shutdown` ends socket work and announces `Closed(ClientShutdown)`.
From shutdown, `send` rejects every non-backup request with `Order`.
When the host ends first, a submit before the shell takes `Closed` can
still succeed locally so that abandon matches it. No new command leaves
that ended window. After taking `Closed`, submit returns `Order`.
A window still accepts backups until close or drop. Close each window
before awaiting the driver at shutdown, since it drains their workers.
A failed final write leaves the window available for retry. Without a host, `Files::saved` marks every text and
reports unreadable files. The shell lists and disposes of rejected
records separately.

### Readings that affect recovery

- Once the final text is durable, close waits for the worker to release
  the file but succeeds even if a later digest rewrite fails. The editor
  lists the in-flight edit before the unsent queue. Sent drafts behind
  it already carry their warning. Without a digest, a stored receipt
  normally gives `RequestConflict` and a pending send gives the first
  `unknown`. Both are marked. A conflict can also give the next unsent
  text a warning as the first unknown. The shell test forces a full
  disk on the rewrite and restores both cases from the surviving file.
  Before the fix these marks survived but close returned `StorageFull`
  after retirement.

- An edit waiting for its **first** reservation has sent nothing.
  Abandon or close can withdraw it. After admission even a closed
  window pays until settlement. The exception is a worker stopped
  below the submit's fence. That request could never have been sent,
  so collection releases its bytes and the lane. Close tests failure
  against its own fence, including when an older write is still in flight.
  A permanently held request can keep
  its space without keeping an idle socket. On a change of key an
  open conflict must reach disk even for a departed window.
- A first damage report counts even beside a connection. During
  recovery a successful connector can have observed the dying host
  again. A broken pipe by itself carries no damage report. A click
  during a call for a missing author waits for that call unless
  overdue. The ten seconds after a manual drop cannot be shortened.
- A receipt can mix old and new ops. Check all of them at the version
  to be offered. A split requires actual fragment lengths from
  `history.list` even if part has since been erased. Allow at most
  10,000 receipt ops and 2²⁰ history pages, with advancing tokens.
  Missing evidence cannot justify guessed names. After a gap keep
  queued changes, suppress their unusable answer and check again at
  the snapshot. A terminal event can cross a give-up in the other
  direction without admitting another edit.
- The wire order allows one snapshot at a time. An oversize reset
  (W5) gets one fresh snapshot. A second oversize failure closes that
  window. Retry delays while Up consume the active snapshot allowance.
  Settling and a lack of versions pause it.
- Disabling backups still requires a safe takeover of **existing** texts.
  This opening gets their actual marks. Before opening, mark the
  durable copy as uncertain. Otherwise putting the text back without
  a later backup can leave a false promise of absence on disk. An
  inherited text can thus be offered again with a warning even after
  disposal in that window. No new typing is backed up in this mode.
  Rejected records remain compulsory. An unmarked recovery continues
  to assume the ledger was never rolled back since first send.

### Review regressions

- On Unix, `both_publishers_sync_the_file_then_its_directory` observes
  successful syncs in `Window::save` and `Files::record`. Omitting
  the file or directory call in either publisher failed the test
  separately. This checks call order and descriptor types, not power loss.
- The shell controls also caught a wake after success, removal of the
  first-unknown warning, and accepting submit after shutdown or after
  taking the host's `Closed`.

- In `shell/tests.rs`, close on a missing directory fails without retirement. Repair and retry once. Both failure and cancellation gave zero wakes before the guard. Tests check the latest poller alone wakes, recovery restores write access and success is silent. In `client_peer/backup.rs`, type before the timer, shut down and accept the last backup. Reopen the directory with a new client on success and after repair. Persistent failure leaves the text in the editor. A dropped window below its fence releases both its lane and its byte charge.
- `files/tests.rs` injects failed file and directory syncs, repeated disappearances, a future format and an interrupted takeover beside an ownership cycle. The old paths survived after excluding rejected ancestry. Removing either sync or retiring before the close fence failed its control.
- Denying a read of either file after publication and before unlink now
  blocks takeover only. Before the fix the claim succeeded. The test
  checks the reported path, both files byte for byte, and a single
  offer on retry followed by none after clearing the draft.
- `client_peer/records.rs`, `delivery.rs` and the protocol client tests distinguish contradictory receipts, short detail pages and incorrect proof versions from undecodable socket input. `connection/write.rs` holds a real worker and injects the deadline signal before or after shutdown. Both windows pause on a slow write. A timely write now publishes before the wait ends. Previously shutdown left it immediately. This does not simulate a kernel hang or a power cut.
- The shell tests count wakes for all six event variants and replace the waker between polls. A burst can leave one notification in the waiter and one in the mailbox. Re-arming after only two polls caused an extra wake in the control.

### Execution and controls

The IPC tests below run in `deve::ipc_flows` through the real client.
The source directory is `apps/deve/tests/ipc_flows/client`. `window.rs`
drives the editor and the connector. Each test's last component is
the row ID.

| Row | Module | What the test observes |
|---|---|---|
| `client_host_restart` | `client` | Kills on both sides of commit, resumption and one effect in the host view and editor. |
| `client_damaged_store` | `client` | Two reports, terminal code, no third attempt and the drafts. |
| `client_connection_limit` | `client` | Twelve occupied places, 503, release and automatic recovery. |
| `client_slow_answer` | `client` | A late answer on the same connection. |
| `client_changed_key` | `client` | Uncertainty of open and recovered texts without replay under the other key. |
| `editor_adapter_concurrent_typing` | `client::editing` | Competing changes, undo and redo. |
| `editor_adapter_lost_answer` | `client::editing` | Cut command or lost reply, stable screen and one effect. |
| `editor_adapter_refused_keeps_text` | `client::editing` | Revocation and trash, visible text and durable rejection. |
| `editor_adapter_killed_client` | `client::crash` | A killed child with observed backup generations and a blocked host write, followed by recovery. |

The two external rows and their negative controls are under
[Dependencies and targets](#dependencies-and-targets). The six older
`editor::` names in `ipc_edit_round_trip` and `ipc_resend` remain.
`ipc_flows.rs` loads `adapter/mod.rs`, `formula.rs`, `queued.rs` and
`task.rs` in place of the translating fixture. The checkbox case waits
for the competing cursor and counts host bytes in `common/relay.rs`
from the write onward. Both kills see zero bytes and the resend sees
a reply.

- `client/plain.rs` covers identical first steps, an early close with
  a late answer, inherited text with backups disabled, and a real
  two-part upload of 350,000 escaped characters cut between parts.
- `apps/deve/tests/client_peer.rs` and `client_peer/peer.rs` drive
  the connection on a paused clock. `streams.rs` exercises four
  windows, paging, expiry, resets and active time. `upload.rs`
  exercises turns, exact fit, one byte over and a full allowance
  after close. `delivery.rs` stalls the shell and changes the
  evidence for answers. `backup.rs` and `records.rs` hold or fail
  writes, change receipts between pages and exercise abandonment
  and a change of key. The root tests include repeated clicks on
  overdue calls and internal ACKs, damage combinations and 503.
- The client library tests include four simultaneous backups with
  one writer held. `files/tests/model.rs` enumerated 3,059 outcomes
  with two kills and independent losses of unflushed namespace
  changes. `files/tests/process.rs` killed its own child at 32 cuts
  on macOS and tested contention for the lock. The model assumes
  atomic rename and successful sync barriers. Process death alone
  cannot establish power-loss durability.
- Protocol tests in `client.rs`, `streams_io.rs` and the heads module
  cover binding, turns, credit, internal ACKs and malformed pages.
  In the isolated `tests/client_decode.rs` a 2,097,152-byte push of
  72,311 minimal deletes requested 7,520,344 live heap bytes and
  peaked at 7,520,352 on this 64-bit Mac. One extra copy failed at
  15,040,688. This measures only that decode shape (D68).

During development, 271 deliberate changes produced test failures
including two assertions followed by a panic during cleanup. Examples
included growing the heads vector, sharing IDs, resending before status,
losing an ancestor or sync, publishing a partial record, bypassing a
backup, releasing the allowance on close, accepting wrong names, and
ignoring a late event. Two initial changes escaped. A wrong history
version and lost material for a closed window each failed after a
more specific assertion. A worker change that failed to compile was
replaced and excluded. The command controls above are separate.

The first side-by-side IPC run timed out in Connecting. It passed alone.
A traced run showed a write reaching the dying host before its Close.
The test now waits for two actual reports with the shell idle. Twelve
repetitions passed, then both sets passed together (27 passed, one
child entry ignored). All six bindings passed after retiring the
fixture. A separate backup-off trial lacked permits to reopen. With
the permits supplied it reproduced the false mark alone before the fix.

Linux was cross-linted only. Real Linux kills, Windows replacement
and flushes, Android locking, iOS storage, a production connector and
a phone or desktop UI remain unverified. No whole-process memory or
timing result follows from these tests.
