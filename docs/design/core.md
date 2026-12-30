# The ledger, the engine and the host

- **Status: the lasting text of Phase 2 (D43), which is accepted (D175).** It describes the code at `cb0ef033f`. A later phase that changes something here changes this text with it.
- **For:** someone who opens the code for the first time. It says what is there and why. The signed specs hold the exact rules, and each section links to them.
- **Not here:** the operation format ([ADR 0025](../adr/0025-op-v1.md)), the merge algorithms (`crates/deve-crdt`), what each command does ([the guide](../guide/cli.md)), and what later phases add.

Folders that come up all the time have short names here: `store/` is `crates/deve-ledger/src/store/`, `core/` is `crates/deve-core/src/`, and `host/`, `session/` and `journal/` are in `apps/deve/src/`.

## The picture

A repository is a set of signed operations. Each operation names the operations it follows. Everything a user sees, a document's text or the folder tree, is computed from that set ([ADR 0017](../adr/0017-signed-op-dag-ledger-with-published-crdts.md)).

```text
deve ──socket──► I/O thread ──jobs──► engine thread, one for each open store
(one command)    deve-protocol        Engine (deve-core): commands, views, reads
                                        │ owns
                                      Store (deve-ledger): judges, records, commits
                                        │
                                      ledger.redb, and ledger.sums while closed
```

- **The ledger** decides whether an operation is admitted, and is the only writer of the file.
- **The engine** turns a command into operations, and keeps the current texts and trees ready for reading.
- **The host** is the process around them, one for each device ([ADR 0029](../adr/0029-one-process-per-device.md)). It owns the socket and the shutdown, and opens a store when somebody needs it. An open store with its engine, queue, connections, folder and log is an **instance**. One knows nothing of another.
- **A command of `deve`** is a client. It asks the host, and keeps a journal of its writes until it has seen their results.

One process has a store open at a time, and one thread writes. So there is one order of commits, and a check made at the start of a write still holds at its end.

## What owns what

Each row has one owner. Others ask it, or hold a copy that carries the proof of its version.

| State | Its one authority | What others do |
|---|---|---|
| The file, every row in it, every transaction | `Store` (`store/mod.rs`) | Read through `Reader`, inside a closure; no row leaves it (`store/reader.rs`) |
| What the disk must give back | the guard (`store/guard.rs`) | redb reads and writes through it |
| Whether an operation is admitted, waits or is refused | the judging code (`store/engine.rs`), by the shared rules of `crates/deve-ledger/src/rules.rs` | The engine prepares operations. It never admits one |
| The judging replicas: the tree with all branches, and texts between writes | `Store`: its fields `tree` and `hot` (`store/mod.rs`; the cache is `store/hot.rs`) | Nobody else sees them. Views are loaded from the rows, not from here |
| Receipts and claims of requests | `store/requests.rs`, `store/settlement.rs`, `store/command.rs` | The host only translates them (`host/receipt.rs`) |
| Commit numbers and the delivery history | `store/commits.rs` | Hold a position and have it checked at each use |
| "The store has stopped" | one flag and the first disk failure (`store/stop.rs`) | The host keeps the first cause for its answers (`host/engine.rs`) |
| The views: texts and trees of one branch | `Views` (`core/cache.rs`) | Reads, commands and streams borrow them |
| The version a read answers for | `core/version.rs` | The host turns it into tokens and back (`host/read.rs`, `host/token.rs`) |
| A session's key and author | `Engine::open_session` (`core/engine.rs`) | The host keeps the session with its connection |
| The queue | the instance's engine thread (`host/engine.rs`) | Connections send owned jobs, each with a lease |
| Waiting lists, issued head sets | the process, one count for all (`host/missing.rs`, `host/versions.rs`) | An instance finds only its own |
| Which stores are open, who waits for one | `Table` (`host/table.rs`), a machine without I/O | The I/O thread asks it for the next order and carries it out (`host/serve.rs`) |
| Who still needs a store | the leases on it (`host/lease.rs`) | Hold one as long as the work lasts. Dropping it gives it back |
| The writes that a client has not seen answered | `journal/` | The host knows nothing of it |

Among the repository's crates, `deve-core` depends on `deve-ledger` and `deve-model` only, and nothing below it knows of it. [`architecture.md`](../architecture.md) §5 gives the whole crate graph.

## The store on disk

The file is `ledger.redb`. `store/disk.rs` names all tables. A closed store has a second file, `ledger.sums` ([below](#a-damaged-disk)).

- **Primary tables** cannot be computed from anything else: the repository's identity and limits, one row for each operation, the admitted frames in order for each document and for the tree, the frames not admitted, the receipts and their pages, the operations a refused entry contained, and the branch aliases.
- **Derived tables** answer questions fast: height and history order, intents, heads, who waits for whom, grants and revocations, the reachability indexes, the claims, and the delivery history.

**A write updates both in the same transaction,** so they agree after every commit. Nothing is deleted from the operations: there is no code that removes an admitted frame or a terminal receipt.

**Reachability** is the question "is operation x in the past of these heads?". Merging, reading an old version and checking a base all ask it. Two indexes answer it: L follows every dependency, R only the parents inside one document or tree (`store/reach/`). A question about many heads builds a map once and uses it for the whole read or command. If the map does not fit its budget, the same answer comes from single probes (D78).

**What rebuilds the derived tables:**

- `deve recover`, with no host running. It drops them, walks the operations in causal order and projects each one again, in one transaction (`recover` in `store/lifecycle.rs`, `rebuild` in `store/rebuild.rs`). It changes no primary row, and success does not prove that the primary rows are whole (D98).
- `Engine::rebuild_derived` does the same for an open store and then resets the views. No product code calls it.
- **A start never rebuilds.** If the tables of heights, history order or intents are missing or have the wrong length, it stops with `DerivedMissing`. If any other table is missing, it stops with `StoreCorrupt` (`store/disk.rs`).
- A rebuild begins a new delivery generation, so every stream takes a new snapshot afterwards.

**Opening** takes a lock and lets the guard check the file, then checks the schema, the pinned `RepoId`, the limits and the row counts, and loads the judging tree from the log. A store is created under a temporary name and linked into place, so a crash leaves no half store.

Specs: [S1](../work/2-s1.md) §1, §3, §4, §7, §10. Guide: [the host](../guide/host.md).

## A damaged disk

For a fault of the disk there are two answers, the right one or an error, never a wrong one (D119). This is about bytes: a row that our own code wrote wrong is not found by it.

- **The guard** (`store/guard.rs`) stands between redb and the file. For each block of 4 KiB it keeps a checksum of what this process last wrote there, or first read, and the length of the file. A block that comes back different, or another length, is `StoreCorrupt`. After such a failure, or a failed read or write, the guard carries out nothing more, and the store stops with that cause. So does a call from a thread that is unwinding from a panic.
- **A closed store** has its checksums in `ledger.sums` beside it (`store/guard/table.rs`). So has one that met a changed block, a changed length or a failed read (D138), and a mark in the file says which of the two it is.
- **Opening** with that file compares the length and the header, and after a fault every recorded block, then removes it before anything is written. Without it redb checks the whole ledger, and the guard checks the sizes in the header that no checksum of redb covers.
- **A whole `ledger.sums` that does not match** refuses the open and stays. So a store that reported damage does not start again by itself. [The guide](../guide/host.md#when-a-store-stays-closed) says what to do.
- **`deve check`** reads a private copy that has no name, and changes nothing (D135). **`deve recover`** rebuilds derived tables. It cannot repair a damaged page.
- **Not covered,** among others: an older copy of the whole directory, a last commit lost in a crash with damage, and a page that nobody reads.

Spec, with the proofs and all the limits: [damaged store](../work/2-damaged-store.md) (D119, D138, D147, D148).

## A write, from request to commit

The product has two ways to write. Both settle one request in one durable transaction.

| | Signed entry | Command |
|---|---|---|
| The client sends | finished, signed operations | an intention: edit, rename, undo |
| Who builds and signs | the client, before | the engine, at the moment of the write, with the device's key |
| Entry point | `Store::settle_entry_with_commit` | `Store::settle_command` |
| Can wait for missing operations | yes | no |

**The steps of a settlement** (`store/settlement.rs`, `store/command.rs`):

1. **Begin** the transaction and set a savepoint.
2. **Look up the request.** A finished one is answered from its receipt, and nothing else happens. See [Receipts and resends](#receipts-and-resends).
3. **Check that the repository has begun.** Before its first grant only an entry made of genesis grants by the root key is taken.
4. **For a command, prepare a plan.** The engine sees the admitted state inside this same transaction (`CommandCut`). It checks the base, selects a grant and works out the operations (`core/command/`). Nothing is signed yet.
5. **Try all operations,** in order, with the full judgment. An operation that arrives can admit others that waited for it, so each step runs until nothing changes.
6. **Decide.**
   - Everything is admitted: write the receipt beside the operations.
   - Something is refused: go back to the savepoint and write only the refusal.
   - An entry lacks a dependency: go back and write only a claim.
7. **Commit,** with redb's immediate durability.

So a request is admitted whole or not at all, and the receipt and its operations are durable together.

**One `doc.edit` plans at most 10,000 operations** (D137). Above that it is refused whole, before the first signature, with a receipt and the code `TooManyChanges`. An edit that sends the whole text is compared with the base within fixed limits (D136). Undo, redo and signed entries have no limit on the number of operations.

**The judgment of one operation** (`store/engine.rs`): framing, decoding, repository and root, signature, then the rules (dependencies, branch, grant, capability), then the merge algorithm of its document or tree. The result is one of:

- `Admitted`: it goes to the log and the derived tables.
- `Parked`: a dependency is missing.
- `Held`: the document is at its size limit on this host, or a dependency is held. A higher limit at a later start judges it again.
- `Rejected`: for good.

**Why the plan is made inside the transaction.** The base check, the grant and the text positions are all read from one state, and no other write can come between. A command never goes stale between "checked" and "written".

**Why the plan is generated twice.** The first pass computes the IDs without a signature. The second signs each body and tries it, and stops if a body differs. If the signer fails, the trial is undone and nothing is recorded, so the client can send the request again.

**The third way in, delivery,** judges a stream of single frames in slices, for synchronization (`deliver_product_slice`). It keeps operations that wait. The host does not call it yet; Phase 5 will.

Specs: [S1](../work/2-s1.md) §2, §5, §6; [S2](../work/2-s2.md) §1.5, §2; [P5](../work/2-p5.md), "P5-4", "P5-6".

## Receipts and resends

A client that loses its connection cannot know whether its write happened. So it names each request, and may send it again.

- **The name** is the key of the session that creates it and a request ID of 16 bytes. The record also holds the digest of the request.
- **Same name, same digest, finished:** the first receipt comes back, whether committed or refused. A request has one effect.
- **Same name, another digest:** `RequestConflict`.
- **A waiting entry** has a record, a claim, but none of its operations is stored. Sent again, it is judged afresh.
- **Not recorded at all:** field errors, a repository that has not begun, a session without the right key or author, a missing clock, a failed signer. The request ID is still free afterwards.
- **A refused entry marks its operations** for that key. A later entry of the same key that needs one of them is refused instead of waiting forever.

A receipt can be large, so it lives in pages. A page is asked for with the receipt's fingerprint, so pages of two receipts never mix (`store/requests.rs`). `request.status` reads the record without changing anything.

**With a committed command comes `next_base`,** the version a client writes on next: the command's own base plus its new operations (`Engine::next_base`, `core/read.rs`). Alias commands have none. It leaves out what others wrote meanwhile, since the client has not seen that. On a resend it is computed from the receipt again.

**The list of a waiting entry's missing dependencies** is not in the store. The host keeps it in memory (`host/missing.rs`). If it is gone, the client sends the entry again.

Specs: [S2](../work/2-s2.md) §1.4 to §1.7.

## The life of a commit

1. **During the write** `store/commits.rs` collects the operations admitted for the first time, those that waited included, and the heads as they were before.
2. **In the same transaction** it writes one delivery row: the commit's number, a fingerprint chained to the one before, the operations and the heads. A transaction that admits nothing, such as a refusal or an alias, gets no number and no row.
3. **After the commit** the store returns a `CommitInfo`: generation, number, fingerprint, operations. It exists only for a commit that succeeded.
4. **The engine brings its views up to date** (`Engine::after_commit`, `Views::update`), and keeps the step of each view that a stream follows. If that fails, the store stops, although the commit is durable.
5. **The event.** In the product this is a number, not a message. After each job the engine thread compares the last commit number with the one it published (`publish`, `host/engine.rs`). If it moved, it wakes the streams, and each reads what it lacks. It also reads the host key's session again, since only a commit changes grants.
6. **The answer** goes to the client after that. So whoever has the answer finds the new state.

`core/events.rs` also has events with the changes in them. Only tests can subscribe to those (`testkit`).

**A position** is generation, number and fingerprint. It proves which prefix of commits its holder has seen. The store compares it with the delivery rows and says why, if it cannot serve it: another generation, ahead of the store, evicted, or another history (`LiveCutInvalid`). The last one is what a client meets after a backup was restored and written on ([the guide](../guide/host.md)).

The delivery history is a cache with a limit. It decides how far behind a stream may be before it needs a snapshot. It is not the document's history, which is the log.

Specs: [S1](../work/2-s1.md) §4, §5; [S2](../work/2-s2.md) §5.1.

## Replicas and their proofs

A replica is a document or tree replayed into memory. There are two kinds, because they answer different questions.

| | Judging replica | View |
|---|---|---|
| Question | May this operation be admitted? | What does this branch show? |
| Holds | all branches | `main`, or one proposal with `main` |
| Owner | `Store` | `Views` in `deve-core` |
| Source | the log | the log; never the judging replica |
| Between uses | the tree always; texts within `replica_budget` | `main`'s tree always; the rest within `view_budget` |

A document in use is so held twice. A stream adds no third copy (D109). Making the two one is parked (D110).

**Judging replicas** may run ahead of the disk while a write is tried. So a text returns to the cache only after the commit. After an undone trial only the texts that took no operation return, and the tree is loaded again if it took one. After a storage error the store stops, so nobody uses them.

**A view is used only with a proof that it is right** (`core/cache.rs`):

- **Live:** it has consumed every commit up to the last one, and its heads equal the heads in the store at this read. Both are checked.
- **Fixed:** its key is the exact version it was built for. It never changes.
- **A stream's:** its key is the position the stream stands at.

**Keeping live views current:** each commit is applied to the views it touches. If a commit was missed, or the delivery history cannot prove the step, all views are dropped and loaded again when needed. A wrong view would be silent, and a reload costs only time.

**Where text comes from.** Commands never take an operation's identity from a text buffer. They read positions from the replica, which knows the operation behind each character. For an edit on an older base, the engine derives the old text from the current replica instead of replaying it (D93).

Every text replica is charged what the algorithm reports it holds (D106). A tree has a formula of its own ([P5](../work/2-p5.md), "The tree's own charge").

Specs: [S1](../work/2-s1.md) §8; [P5](../work/2-p5.md), "P5-5".

## Reads at one cut

- **One read, one snapshot.** `Reader::at_cut` opens a redb read transaction and hands the caller a `ReadCut`. The caller cannot keep it, so no slow client holds a snapshot open.
- **Every read answers for a version.** The client asks for the tip, a set of heads or an anchor (`At`, `core/version.rs`). The answer names the version it used. The heads in it must be admitted and visible on the branch.
- **All pages of a listing have the version of the first.** The page token carries it. A commit between two pages changes nothing in them.
- **A token is input, not trust.** The host decodes it to typed positions, and the engine checks that this listing could have given them (`host/token.rs`, `core/read.rs`).
- **A wide read,** the whole repository or a set of documents, has one version for all its parts (`core/wide.rs`).
- **Versions with many heads.** Up to 64 travel in the answer. A larger set gets a name, and the host keeps the set for a while (`host/versions.rs`).
- **Page size.** The host asks for a number of units and measures the encoded answer. If it is too large, it asks again for half (`host/read.rs`).

Reads run on the engine thread, between writes. `Reader` itself could be used from other threads, and closing the store waits for reads in flight (`store/reader.rs`).

Specs: [S2](../work/2-s2.md) §5.2, §5.3, §5.6, §6; [P6](../work/2-p6.md), "Versions, pages and tokens".

## Live streams

A stream follows one document or the tree on one branch. It begins with a snapshot and goes on with the changes of each commit.

- **It pulls.** When it has credit and something is new, the connection asks the engine thread for the next pushes. No queue grows for a slow client (`host/stream.rs`, `core/stream.rs`).
- **It is a position,** plus an offset inside the next commit. It keeps no replica: a page takes the step that the commit kept and reads the characters from the live view. Where either is gone it replays, and the pages are the same bytes.
- **A page marks its view,** and only for a marked view does a commit keep its step. A mark ends after 256 commits without a page, and there are at most 96, one for each stream that the limits let be open.
- **The cut.** `stream_open` reads the position and the version together. The snapshot is that version, and the changes begin after that position, so none is lost or doubled.
- **Resuming.** The client returns its last cursor. The host checks instance, branch, scope, position and version. If one does not match, the client takes a new snapshot.

Specs: [S2](../work/2-s2.md) §5.1, §5.3, §5.4; [P6](../work/2-p6.md), "Part 7, streams"; [P6, part 9](../work/2-p6-9.md).

## Errors and the shared stop

**A refusal is an answer; a storage error is an end.** A refused request says something about the request, and the store goes on. A storage error says that memory and disk may differ, and nobody should read or write on.

There are two layers. The ledger's flag protects every handle on the store. The host closes the instance, so that the next opening starts from the disk. The other instances go on.

| What fails | The ledger's flag | The host |
|---|---|---|
| A write, once its transaction has begun, the commit itself included | set, for every error | closes the instance; the answer carries the error's code and `outcome: unknown` |
| The update of the views after a durable commit | set, for every error | the same |
| A read that finds damage (`StoreCorrupt`) | set | closes the instance |
| A read with another storage error | set if the disk itself failed, otherwise not | closes the instance |
| A panic in the host process | — | the hook that `apps/deve/src/main.rs` installs logs the place, charges the instance whose thread or task it was, and aborts. After three charges only an explicit start opens that store (`host/suspects.rs`) |

- **The first cause is kept.** Every later call, `hello` included, gets `StoreStopped` with that cause. No queued write is tried.
- **Every connection of the instance learns it** before any answer that follows, and then closes. Nothing follows the close.
- **`outcome: unknown` is honest.** The host may not know whether the commit reached the disk. The client asks for the request's status at the next opening, or sends it again.
- **A crash at any point is safe by the same rule:** the transaction is there whole or not at all, and a resend settles it once.

Code: `store/stop.rs`, `finish_write` in `store/mod.rs`, `after_commit` in `core/engine.rs`, `stop_for_failure` in `host/engine.rs`, `host/log.rs`. Specs: [P6](../work/2-p6.md), "Failures"; [S1](../work/2-s1.md) §10.

## Budgets

The table gives the 512 MB baseline (D137, [sums](../work/2-p6-9.md)). At startup [the allowance](../guide/host.md#memory) scales redb, replicas, views, version and missing caches and connection count by allowance / 512,000,000, clamped to ¼ through 8 and rounded down to whole MiB or slots (`host/size.rs`, D158–159). The budgets are for the process: all open stores share them, and redb's cache is divided among as many stores as can be open, two at 512 MB. One anchor page needs 65 slots. One request can supply 16 MiB of IDs, so versions keep at least that much plus prepaid slots and missing lists get at least 17 MiB including metadata. Slots are allocated on demand. Admission charges one decode plus one reservation per connection. Wire limits, per-job work and disk history stay fixed.

| Budget | Default | Covers | At the limit |
|---|---|---|---|
| redb's cache (`store/lifecycle.rs`) | 64 MiB, half for each of two stores | pages of the file | redb evicts |
| `replica_budget` (`host/mod.rs`; used in `store/hot.rs`) | 96 MiB | judging texts between writes | the least recently used goes; the next write replays its document |
| `view_budget` (`host/mod.rs`; used in `core/cache.rs`) | 72 MiB | views of old versions too, and what streams keep | the least recently used goes; the next use replays it |
| Frontier maps (`store/reach/map.rs`) | 32 MiB for each read or command | the map of a set of heads | single probes, same answer |
| Delivery history, on disk (`store/mod.rs`) | 1 MiB a commit, 32 MiB in all | how far a stream may be behind | the oldest goes; a commit too large for a row clears the history |
| Issued head sets (`host/versions.rs`) | 178 sets, 32 MiB of IDs | versions named by reference | the least recently used goes; its name expires |
| Missing lists (`host/missing.rs`) | 16 lists, 24 MiB | waiting entries | the oldest goes; the client sends the entry again |
| Connections (`crates/deve-protocol/src/limits.rs`) | 12; each has up to 8 calls of 4 MiB in all and 8 streams with windows of 8 MiB in all | the buffers and queued calls of each connection, reserved before its first byte is read | refused with HTTP 503 |
| Decoding (same file) | 9 MiB once per host | the I/O thread's work on one message (D76) | never reached: one message at a time |
| Uploads in parts (same file) | 64 MiB in all | large requests until they are settled | the upload is refused |

**Not covered by any budget:** the two trees that stay in memory (the judging tree and `main`'s view), the documents that one write touches while it runs, a view while it is loaded, and a version or list while it is computed. Their size depends on the repository or the request, and the host learns it only while it works. For these there is a measured ceiling, not a refusal ([P6](../work/2-p6.md), "What memory is promised"). The target for the whole host is 512 MB (D104).

## One engine thread for each open store

An instance has one thread, `deve-engine` (`host/engine.rs`). It opens the store, repairs it, owns the `Engine` and closes it (`host/instance.rs`). The thread that starts the host does all network input and output and decides what is opened and closed (`host/serve.rs`). It never waits for an instance.

**What crosses:**

- **In:** a `Job`, which owns its data and a lease on the store. The network code borrows a message only while it decodes it, so no buffer of a connection waits in the queue.
- **Out:** one answer for each call, or a run of pushes; a watched number, the last commit; and a watched session for `hello`.
- **`hello` is answered on the I/O thread** from that session, because a large write can hold the engine thread for long.

**Order.** Each connection has its own queue and keeps its order. The thread takes one job at a time from each connection in turn, and sends a connection its next answer only when the last one has left. There are no priorities.

**Phase 5-4 on the sync branch.** A [connected attempt](sync.md#host-ownership-5-4) submits at most the next visit per lane. All attempts share one place. After draining arrivals the writer remembers which runnable connections precede that place. A connection that becomes blocked leaves this set. A newly runnable front can take its ordinary turn without erasing another front's place. The writer chooses a ready attempt cyclically, alternates its ready lanes and does one bounded read or one intake slice. After each visit it drains arrivals again before rebuilding the set. Thus one continuously ready front sees at most one visit, including a visit in progress. With q earlier jobs on that connection the bound is q+1. This counts visits only.

Peer intake uses the ordinary post-commit path and publishes the tip and session before returning the consumed prefix. A pending-only commit cannot advance the tip. A cancelled attempt loses its reply. An uncertain commit still closes the instance. The engine never waits on a socket or comparison worker.

**A queued write is settled,** even if its client is gone. Queued reads of a closed connection are dropped.

**Large requests** wait in the queue as bytes and are decoded just before they are settled (`host/settle.rs`). So only one is expanded at a time.

**Starting**. At executable entry, `host --spawned` keeps only standard input, output and error from its parent. Otherwise a command's pipe could stay open for the life of the host. This applies to every launcher, including the desktop. A manual `host` without that flag leaves inherited descriptors alone.

Then `host/boot.rs` checks the directories and the limits, locks the device directory, reads the key there and publishes the socket. The lock elects one host for a device. No data depends on it: redb's own lock says who has a store.

**Opening a store.** A connection names the repository and the path in its `hello`, and is attached when the store is open, or told the code of why it is not. Only `init` creates a store: it sends the public descriptor, the root's public key and a nonce, and the host checks it against the pinned `RepoId` first. A store without a lease closes after a minute, or at once if another one needs its place.

**What a host says outside the socket.** One that a command started writes to its standard output `ready` or `failed` with a code, and closes it (`launch/`). The logs lie beside the socket in the runtime directory, one of the process and one for each store: a few kinds of events, no text of a user, at most 256 KiB, emptied by the next start or opening (`host/log.rs`).

**Stopping:** close the listener, take no new jobs, settle the accepted writes, close the stores. The connections have 5 s to take their answers; the writes have no such limit. A host started by a command stops by itself after 10 minutes without an open store or a connection.

**Who opens a store in the product.** The host and the offline `deve recover` open the real database. The offline [`deve check`](../guide/host.md#checking-a-store-offline) locks the source for reading and opens a private copy.

Specs: [P6](../work/2-p6.md), "The pieces", "Order and fairness", "Limits".

## The command line, a client of the host

A command that reads or writes the repository asks a host, and starts one if none answers. It does not open the ledger itself. The exceptions are `deve recover` and `deve check`, which want the store closed.

- **`session/`** is one client of one host: start, `hello`, bind, calls, uploads, pages. It checks that the host serves the repository and the instance that the command means.
- **`journal/`** holds every write but `init`'s, one file each in the state root (`~/.deve`), from before it is first sent until its result has been printed. One function says what comes after what (`journal/step.rs`).
- **After a lost connection** the command asks `request.status` first and sends the same bytes again only if the host has no result. It reconnects at most three times, and then leaves the entry for a later command.
- **`init`** keeps its one request in a file of its own, `init.request`, since no other command can write before it.

The guide says how to use it ([command line](../guide/cli.md)); [P7](../work/2-p7.md) and [S2](../work/2-s2.md) §1.8 hold the rules.

## Open points

- **The phase exit:** what is still to run, and with which commands, is in [P8](../work/2-p8.md). Two numbers can change with it ([Budgets](#budgets)).
- **One replica for judging and viewing** (D109, step 2): [the draft](../work/2-one-replica.md) is parked (D110); nothing of it is built.
- **No bound on the work of loading** undos of one intent (D114 (3)). It is decided before a server takes operations of others (D137).
- **Keystroke to answer during large imports** misses its 16 ms target (D137 (3)). It is met or decided anew before Phase 5.
