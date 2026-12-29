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
| **Process** | Signals, panic hook and its log, device key, the lock and the socket of the device, admission of connections, parked peers, the budget, the I/O thread, later the TLS listener | Documents, rights |
| **Instance** (one open repository) | Its store, engine thread, queue, connections, folder, log, authority | Other instances |

### 1. A connection names its repository, then belongs to it

- **There is one local socket for the device.** `hello` carries the repository and the path of its store, and from `init` also the public descriptor with which a store may be created. Peers name the repository in `DialProof`, as 5-5a has it. Both ways in have the same shape: *admit, learn the name, attach*. After it nothing on that connection can reach another instance.
- The process attaches the connection to the instance if it is open, and opens it otherwise. Several who ask for the same one wait for one opening, and the opening goes on if they leave. If there is no store, those who brought no descriptor are told so, and the first who brought one creates it. A second descriptor is compared with the store, as with any that is there.
- **The key of an instance is the real path of its store.** The RepoId that a client names is compared with the store's own when it is attached (`PinMismatch`). redb's lock decides as today. **A peer knows no path.** Its RepoId is looked up in the device's list of repositories whose connection is switched on (D170). At most one store of a RepoId may be on. Of two restored copies the second is refused, and the person who switches it on is told both paths.
- **`hello` is answered when the instance is open, or with the code of why it is not,** the codes that the start pipe carries today. Two clocks: the short one of an attempt covers connecting and the upgrade, which show that the host lives. After that only the client's own deadline counts, and it reports *opening* when it runs out.
- **Waiting takes no place from others.** A connection takes one of the twelve places when it is attached. Before that it holds a small waiting place, and one instance may fill only a part of those. A local message before attachment has a 64 KiB limit, checked on each frame header so even an incomplete greeting cannot reserve a full application message. A call following a valid greeting keeps the usual limit. If all twelve are taken when its turn comes, it is told that the device is busy.
- *Not taken:* a control socket beside one socket per store. It keeps `hello` as it is, and costs a second protocol, a second parser and a loop of asking both. Nothing has been released and both ends are ours, so `hello` may change. *Lost, and accepted by the owner (D173):* a client with another device directory no longer joins the host of a store ([P7](../work/2-p7.md) allowed it). It is told that another device directory has the store. A write whose answer it lost stays in its journal and is asked for when its own process can open the store.

### 2. One process, by one lock

- The process locks the open directory of the device key (`flock` on the directory, no file of its own) before it publishes the socket, and holds the lock until it ends. The name of the socket comes from that directory's device and inode number. No child inherits the lock.
- Two clients that find no socket may both start a process. One gets the lock. The other ends with a code of its own, which is no failure: its client asks again until its deadline. So a client that comes while a process ends waits for the end and starts the next one.
- **No data depends on this lock.** It keeps a device to one process and one allowance. If somebody replaces the directory under a running process, there can be two for a while, and redb's lock still gives each store to one of them.
- A file system without such locks is refused, as for stores. If the lock is taken and no socket answers in this runtime directory, the message says so and names both directories.

### 3. When an instance opens and closes

- **Whoever needs an instance holds a lease on it.** The lease is part of the value: a job cannot be queued without one, and a thread that works for the instance keeps one until it is done. So it covers what no list would: the opening itself, a request to the folder whose client has left, a review buffer, a comparison, an exchange of grants, a visit of the sync in the queue. Connections, sessions of peers that are not parked, and attached folders hold one as long as they last. No lease means nothing is owed, and only then an instance may close. Giving out a lease and deciding to close happen on the same thread, one after the other. This one count replaces today's registrations and flags.
- It closes a minute after the last lease went back (provisional): long enough that a person or an agent who gives one command after another finds it open. The process ends after ten minutes without an instance and without a connection, a parked one included, if a client started it. A server's does not.
- **A peer at the tip is parked.** When both directions of a session have confirmed everything, without a gap, and nothing has moved for a while, this end puts the session away alone. The other end is not asked and does not notice. The connection stays and is still served: it answers pings and keeps the clock of silence. Of the session stays all that is small and that the next step needs: the position up to which the other end has confirmed (generation, number and fingerprint), the binding of the connection, the roles and counters of the two lanes, the rules that the peer supports, and when its right ends. Reader, buffers, scratch space, place and lease go.
  - **It is woken by comparing, not by an event.** The whole position, not the number alone, is compared with the tip of the instance, and with it the end of the peer's right, since a withdrawal that still waits for its past moves no position. This happens after the peer was put among the parked and before its lease is given back, after every commit and every change of the rights, after every opening, and before every closing. A difference is remembered until it is served, because the wake carries a lease: an instance with such a peer does not close. Closing therefore needs a last look by the process, and the table of instances asks for it. A peer without a right is not woken, its connection ends. If they differ, or if a message comes from the peer, the session takes a lease and a place again, has the right judged anew, checks its position as after any wait (`5-sync.md` §1) and goes on from there. If the check fails, the connection ends and the two compare afresh, as today.
  - So it does not matter how a store changed while nobody looked: by a late write, a raised limit, a recovery or a restore. A parked peer cannot stay behind without the difference being seen. An instance that ends by an error, also while it closes, ends its parked connections too, so that they compare afresh. A lease belongs to one opening: a peer that was woken by one that has failed since does not go on with the next.
  - If a wake takes longer than the clocks of the other end allow, because a store must be checked first, the connection ends. The opening goes on, and the next contact finds it done.
  - The number of parked connections is bounded by the budget: 128 for each 512 MB, so 32 to 1024 (provisional). The oldest one goes first and is told *busy*. A session with a gap is not parked. It ends by its own clock and comes back later, as today.
  - So a server with many repositories and silent devices holds connections and no stores, and D153's six places are for sessions at work. A newcomer that finds all six taken asks the longest idle one to park, which used to end it. A woken peer waits for a place in a line that no newcomer passes.
- **At most K instances are open.** At the limit one without leases closes at once. If there is none, one whose only leases are peers at the tip parks them and closes, the longest idle first. Else the newcomer waits in line for a bounded time, and is then told that the device is busy. A place that comes free goes to the line first. Local clients and folders are never put out.
- **Opening, repairing and closing run on the instance's own thread,** never on the I/O thread.
- **A successor never opens before its predecessor has ended completely,** its folder's thread included. If a file system hangs there, this repository stays closed and says why. Its place among the K is free as soon as its store and its caches are gone.
- *Not taken:* agreeing with the peer to be quiet, which needs a message and a proof that no change falls between, and comparing afresh at each wake, which reads the heads of the whole repository. Closing a store of 1.14 GB took 32 ms and opening it 95 ms (D119).

### 4. Memory

**The rule: all open repositories together keep no more in their caches than one host does today.** Each allowance belongs to what bounds it.

| Allowance | Bounded by | Belongs to |
|---|---|---|
| Places, assemblies, decoding, version IDs, waiting judgments, proofs, the work space of sync | Connections and requests, whatever repository they are in | The process, one count for all. Each entry names its instance, and another instance does not find it |
| Views, judging replicas | Documents in use | The process as one count, held by the instances |
| redb's cache | Set when a store opens | The instance, the K-th part |
| The tree of an open repository | Its nodes | The instance, on top |

- **Views and replicas: take before growing, give back after shrinking.** The count is one number for the process, and a cache may grow only by what it has taken from it. So the sum of what is held is at most the allowance at every moment, whatever the order of threads. An instance that finds nothing left first gives up its own oldest entries. If it holds less than its even part, the process sends those above theirs a job to shrink. Until something comes back it works without keeping, which is slow and right.
- **K = the allowance over 256 MB, to the nearest whole number, at least 1:** 2 on the smallest machine, 4 with 1 GB, 1 with 128 MB, and 16 from 4 GB on, where the allowance stops growing. The part of redb's cache is then about 32 MiB each, 16 with 128 MB, and redb fills it only as pages are read.
- What a second open repository costs is its tree and what its threads need. An open repository without work keeps its views and replicas until another one needs the room, so that the first edit after a pause is as fast as any. All of it goes back when the repository closes.
- These are counts of what the caches hold, given back when the last owner has let go. Working memory of a job is not in them. What the allocator returns to the system is read in 5-7.

### 5. A failure has the scope of its owner

- **An error of a store or a commit ends its instance,** in the order that P6 has for the host: first cause kept, no receipt, no event, connections closed with the code. The others go on. The next `hello` opens it again.
- **A panic ends the process.** A thread that unwinds may close a store that is half written. The jobs of a comparison, which are thrown away anyway, keep their own catch. Such a job holds no lock of the process and hands its result over by a channel, so that its panic poisons nothing. Panics go to the log of the process, with the name of the instance whose thread it was.
- **A repository that brings the process down again and again must not take the others with it.** One small file in the device directory holds a number for each instance that has a reason for one, and the names of those that are opening now.
  - A panic adds one to the instance it belongs to, also long after the opening. The hook knows it from the thread, and on the I/O thread from the task that runs. A panic that belongs to nobody is charged to nobody.
  - A process that ends without a panic, killed for lack of memory for instance, leaves the names of those that were opening. The next start adds one to each of them, since nobody can say which one it was.
  - After an hour open the number is zero again. From three on the repository is opened only for a person who asks for it by name again, and everybody else is told why.
  - The file is replaced as a whole. It guards comfort, not data, so it needs no fsync, and one that cannot be read is thrown away.
- **Nothing is opened at a start that nobody asked for.**

### 6. What one repository can notice of another

- A client or a peer of one repository learns nothing of another: no content, no name, no error. Timing and capacity are shared, and that is accepted.
- What a stranger and a former member can learn of the repository they name stays as [Who may sync](../work/5-sync-authority.md) has it.
- Free space on a disk is counted once for the process, for each file system. Refusing a connection never holds up the next one.
- **For the listener of 5-5b:** only repositories whose connection is on are opened for peers, after the proof of the key. A key that shows no grant signed by the root of that repository, not even one that has ended, opens nothing: it is judged if the repository is open, and else told to come later. This check needs the RepoId and no store. Attempts that fail wait longer each time, for each key.

## Costs

- The first edit after a quiet time waits until the repository is open on the other device: about 0.1 s for a store of 1 GB, more when the store must be checked first.
- On the smallest machine two repositories can be at work at the same moment. A third one waits until one of them has nothing to do.
- `hello`, the launcher, the identity commands and the desktop's connector change, and with them their tests.
- A crash disconnects all repositories until the process runs again. What was confirmed is kept.
- With two repositories at work on the smallest machine each one has about half the cache.

## Order

Phase 2 was accepted with a process for each repository (D175). Part 5-5h, after 5-5a and before 5-5b, brings this design ([`5.md`](../work/5.md)), and with it the signed texts that spoke of one host per repository.

A window stays a client of the process. On iOS the same library runs inside the app ([ADR 0027](0027-embedding-the-whole-notebook.md)).
