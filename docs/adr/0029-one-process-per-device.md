# 0029. One process on a device serves all its repositories

- Status: the decision is accepted (D171, 2026-12-29, the owner's). The design is Claude's, written after a study of the code by Codex and changed by it. Codex and Claude may change code and signed texts for it, and antigravity reviews (D172). A danger to data, a hole in the security or a change of the op format goes back to the owner.
- Date: 2026-12-29
- Replaces: "one host process per repository" (D43, Q10 in [`2.md`](../work/2.md)) and D169 (1) and (2), which were never built.

## Decision

1. **One host process per device** serves all repositories there, on a server and on a person's computer alike. A device is one directory with one device key, for one user of the system.
2. **A store is still opened by one process alone,** and each repository keeps its own store, engine, rights and log. The op format, the ledger, merging and what peers prove to each other do not change.
3. **A repository that nobody uses is closed.** It is opened when somebody needs it.
4. **One program.** A server, a desktop and a command line run the same `deve`. What is not used does not run.

**Why not a process for each,** as Phase 2 built it: it kept a crash to one repository, and redb's lock decided who is host without more code. Now repositories stay connected, share one port, one key and one allowance of memory, and with a process for each all of that needs a further process in front. The owner finds it normal that a crash ends the whole program.

## Design

| Part | Owns | Does not know |
|---|---|---|
| **Process** | Signals, panic hook, device key, the lock and the socket of the device, admission of connections, quiet peers, the budget, the I/O thread, later the TLS listener | Documents, rights |
| **Instance** (one open repository) | Its store, engine thread, queue, connections, folder, log, authority | Other instances |

### 1. A connection names its repository, then belongs to it

- **There is one local socket for the device.** `hello` carries the repository and the path of its store, and from `init` also the public descriptor with which a store may be created. Peers name the repository in `DialProof`, as 5-5a has it. Both ways in have the same shape: *admit, learn the name, attach*. After it nothing on that connection can reach another instance.
- The process attaches the connection to the instance if it is open, and opens it otherwise. Several who ask for the same one wait for one opening. The key of an instance is the RepoId with the real path of its store, and redb's lock decides as today. **A peer knows no path.** Its RepoId is looked up in the device's list of repositories whose connection is switched on (D170). At most one store of a RepoId may be on. Of two restored copies the second is refused, with both paths.
- **`hello` is answered when the instance is open, or with the code of why it is not,** the codes that the start pipe carries today. The deadline of the handshake ends when `hello` has arrived. A client that waits knows that the host lives, since the connection is open. Its own deadline stays.
- **Waiting takes no place from others.** A connection takes one of the twelve places when it is attached. Before that it holds a small waiting place, and one instance may fill only a part of those. So a long repair of one repository leaves the entry to the others free.
- *Not taken:* a control socket beside one socket per store. It keeps `hello` as it is, and costs a second protocol, a second parser and a loop of asking both. Nothing has been released and both ends are ours, so `hello` may change. *Lost:* a client with another device directory no longer joins the host of a store ([P7](../work/2-p7.md) allowed it). It is told that another device directory has the store. With this the host's key is always the key of the client's own device directory, and the proof of a second device key falls away.

### 2. One process, by one lock

- The process locks the open directory of the device key (`flock` on the directory, no file of its own) before it publishes the socket, and holds the lock until it ends. The name of the socket comes from that directory's identity.
- Two clients that find no socket may both start a process. One gets the lock. The other ends with a code that says so, and its client connects to the winner. The start pipe reports the state of the process alone.
- A file system without such locks is refused, as for stores.

### 3. When an instance opens and closes

- **It lives while somebody works with it:** a local connection, a peer's session, an attached folder, or work whose answer is owed. Afterwards it closes after a short grace. The process ends after ten minutes without an instance and without a connection, if a client started it. A server's does not.
- **A quiet peer is a bell, not a session.** When both directions of a session are at the tip and nothing happens for a while, the two ends agree to let the session go and keep the connection. What stays is the connection, whose it is, and one bit: rung or not. No position, no reader, no credit, no buffer and no right. A commit of the instance rings its bells, and so does a message from the other end. Then a session starts anew on the same connection with the judgment of rights and the comparison of heads.
  This is right because a session is a function of the two ledgers alone. D142 keeps no memory of a peer, so nothing is lost by forgetting. A closed instance cannot commit, so it cannot miss a ring. A bell that rings between the last look and the agreement counts: each end looks once more after it has agreed.
  So a server with many repositories and silent devices holds connections and no stores, and D153's six places are for sessions at work.
- **At most K instances are open.** At the limit one without users closes at once. If there is none, one whose only users are peers at the tip makes them quiet and closes, longest idle first. Else the newcomer waits for a bounded time and is then told that the device is busy. Local clients and folders are never put out.
- **Opening, repairing and closing run on the instance's own thread,** never on the I/O thread.
- **A successor never opens before its predecessor has ended completely,** its folder's thread included. If a file system hangs there, that one place stays taken.
- *Not taken:* closing the engine below sessions that go on. A session holds positions, credit and a reader that belong to one opening of the store, and the bell gives the same saving with no state at all. Measured by D119 on a store of 1.14 GB: 32 ms to close, 95 ms to open again.

### 4. Memory is a sum that holds at every moment

- Of the allowance A (D158) one part is for connections, quiet ones included, assemblies and proofs, shared by all instances and admitted by the process. The rest, B, is for the instances.
- **The caches that can shrink** (views, judging replicas) are paid from a budget that is conserved. With k open instances each is due the k-th part. The process asks for a part back, the instance shrinks and then returns it, and only what has been returned is given out. A new instance starts with nothing in these two caches and grows. An empty cache is slow and right. So the sum never exceeds B, without a race and without waiting.
- **What is fixed when a store opens** (redb's cache, versions, waiting judgments) is the K-th part for each.
- K grows with A and is at least 1. At 512 MB it is 2 until it is measured.
- An instance that has done nothing for a while returns its part and empties the two caches.

### 5. A failure has the scope of its owner

- **An error of a store or a commit ends its instance,** in the order that P6 has for the host: first cause kept, no receipt, no event, connections closed with the code. The others go on. The next `hello` opens it again.
- **A panic ends the process.** A thread that unwinds may close a store that is half written. The jobs of a comparison, which are thrown away anyway, keep their own catch.
- **A repository that brings the process down at every start must not take the others with it.** Before a store is opened, a small private file in the device directory counts the attempt, and it goes when the instance is open or has refused with a code. After two attempts that left it behind, only a person's own request opens this repository, and everybody else is told why. Nothing is opened at a start that nobody asked for.

### 6. What one repository can notice of another

Nothing of its content, its name or its errors. Timing and capacity are shared, and that is accepted. A peer proves its key before anything is opened for it, only repositories whose connection is switched on (D170) are opened for peers, and one opening at a time is done for keys that hold no known grant. Peers are told apart by instance and key.

## Costs

- The messages between peers get one agreement to be quiet and one ring ([`5-sync.md`](../work/5-sync.md) §7). After a quiet time the first edit takes a comparison more to arrive.
- `hello`, the launcher, the identity commands and the desktop's connector change, and with them their tests.
- A crash disconnects all repositories until the process runs again. What was confirmed is kept.
- With two instances open on the smallest machine each one's caches are half as large.

## Order

Phase 2 is accepted as it was built. The change is part 5-5h on `claude/next`, after 5-5a and before 5-5b ([`5.md`](../work/5.md)). Quiet peers come last in it. Until then a peer's session keeps its instance open. The signed texts that speak of one host per repository are rewritten in the same commits as the code. The study lists them by file and section.

A window stays a client of the process. On iOS the same library runs inside the app ([ADR 0027](0027-embedding-the-whole-notebook.md)).
