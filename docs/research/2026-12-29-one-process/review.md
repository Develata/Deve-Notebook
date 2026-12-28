# Review of the design of one process (ADR 0029)

Two rounds by Gemini (antigravity), 2026-12-29, on `d71479dcb` and `680245c67`. The findings of both are worked into the ADR. The first round had eight blockers, the second six, each with a smallest change of the text. No third round: the code is reviewed.

## Round 1

### Verdict: **BLOCK (do not build ADR 0029 as written)**

Eight blockers affect data safety, recovery guarantees, security/isolation, or feasibility at 512 MB. The design needs revisions across §§1–6 before 5-5h implementation.

---

### 1. The way in (§1) — **Design (b) is simpler and safer; (a) has two blockers**

**Comparison across failure cases**

- **Two clients start at once:** (a) coalesces on one socket after election; (b) races to elect the control socket (per `study.md` §2 pre-spawn lock + inherited fd), then polls the store socket after publication under redb's lock. (a) has one fewer socket lifecycle.
- **Stale socket:** (a) has one socket name under the directory lock; (b) has control plus N store sockets. Both rely on `endpoint/socket.rs:58-63` (`ECONNREFUSED` probe; safe against macOS full-queue false positives only while a lock prevents two hosts from sharing a name).
- **Different device directory:** (a) explicitly breaks rendezvous (client hits `StoreLocked` / refusal). (b) preserves joining by `(RepoId, store realpath)` (`crates/deve-local/src/endpoint/name.rs:24-28`).
- **One-minute open:** (a) collides with `crates/deve-local/src/launch/run.rs:64,455` (`attempt_timeout = 5 s` for connect+upgrade+`hello`), repeatedly disconnecting waiters and losing the non-blocking `hello` guarantee (`apps/deve/src/host/boot.rs:256`, `engine.rs:169`). (b) keeps `hello` instant and delegates waiting to the control protocol.
- **Refused opening:** (a) drops the spawning child's `stderr` tail and `PipeEvent` `StartDetail` path unless `deve.v1` error schemas change. (b) returns `StartFailure` cleanly on the control socket.
- **Old binary:** Both fail to share a device singleton with a pre-5-5h binary (which takes no device lock). Under (b), an old client still connects to a running new host's store socket with unchanged `hello`; under (a), it sees no socket, spawns itself, and gets `StoreLocked` (or a second process for another repo).

**Blockers**

- **B1 — Unstated loss of recovery & false claim about `session.bind`:** ADR §1 says "the proof of a second device key falls away." False. `docs/work/2-p7.md` keeps `run/` outside `--state-dir` specifically so two state roots reach one host, and `apps/deve/src/session/link.rs:211-263,514-540` recovers lost-reply writes via `session.bind` (handling `Heard::Stranded`, S2 §§1.2, 1.7–1.8, P6 recovery step 2). Even within *one* device directory, if `device.key` is replaced while the host stays alive, `hello.host_key` differs from the disk key. *Order:* (1) Host under root A opens store S and holds redb's lock. (2) Client under root B loses its reply or restarts to recover an entry signed under K_B. (3) Under (a), B cannot reach A's socket, cannot call `request.status` under K_B, and cannot resend.
- **B2 — `hello` contract & create-race breakage:** Putting store path, pin, and `init`'s public descriptor in `hello` violates `docs/work/2-s2.md` §§3, 4.2 (unknown fields refused), breaks `attempt_timeout = 5 s` on a 60 s open, and leaves unspecified what happens when two clients send conflicting `init` descriptors or disconnect mid-open. *Order:* (1) Store S needs a 60 s repair. (2) Client sends `hello` with `attempt_timeout = 5 s`. (3) Timeout drops the connection at 5 s repeatedly until deadline, never completing `hello`.

---

### 2. Exactly one process (§2) — **Blocker**

- **B3 — Directory `flock` split-brain & unreachable-device gap:** `flock` locks an inode, not a path, and is unverified for directory locking/inheritance portability.
  - *Two processes (order):* (1) P1 locks `~/.deve/device` (inode I1) and binds socket derived from I1. (2) Backup/restore atomically renames `device/` and places a new `device/` (inode I2) with the same key. (3) C2 opens I2, sees no socket for I2, spawns P2; P2 locks I2 and serves the same device key (and other stores) alongside P1.
  - *None serving while client waits (order):* (1) P1 hits idle exit (`serve.rs:116`), drops listener, and still holds directory `flock` while draining/closing. (2) C gets `ECONNREFUSED`, spawns P2. (3) P2 fails `flock`, exits "already held." (4) C retries the winner's socket and gets `ENOENT`/`ECONNREFUSED`. Same deadlock arises permanently if P1 waits past 5 s for a hung folder while holding `flock`, or if C2 passes a different `--runtime-dir` (no socket there, P2 loses `flock`, C2 waits on an empty directory).

---

### 3. Quiet peers (§3) — **Refuted (Blocker)**

**Claim refuted:** A quiet peer keeping its connection **can** leave commits unseen for ever.

- **B4 — Permanently missed commits & broken revocation/backoff semantics:**
  1. *Queued write during drain / unregistered bell:* `apps/deve/src/host/engine.rs:647` settles queued writes after `Job::Drain`. If the bell is detached before drain finishes, the commit succeeds and rings nothing. *Order:* (1) Peer goes quiet; session drops `tip` watch before drain completes. (2) Local write queued before drain commits. (3) Instance closes; commit is unseen for ever.
  2. *Post-commit view failure:* `engine.rs:514-516` skips `publish()` when `self.failure.is_some()`. A durable commit whose view update fails rings no bell; after reopen, no new commit occurs, so the peer stays quiet for ever.
  3. *Limit raise / rebuild / restore:* `crates/deve-ledger/src/store/lifecycle.rs:193-214` raises limits inside `Store::open()` (before `Worker` exists). `deve recover` or restoring a backup changes primary data without any live commit. No bell rings.
  4. *Reopened instance:* If bells attach per instance rather than in a process-level `RepoId` map adopted before the first commit (or rung on open), a local client reopening the store commits without notifying quiet peers.
  5. *Deferral (`progress.gap`):* Under `apps/deve/src/host/sync/session.rs:56,394-406` and `session/io.rs:368-378`, `gap` prevents idle and schedules backoff retries. Going quiet and forgetting `gap` leaves deferred ops unseen for ever if no new commit arrives.
  6. *Crossing/simultaneous rings:* "One bit: rung or not" without a round/epoch number fails if resetting the bit races with a commit between the final look and entering quiet.
  7. *Rights expiry & parked revocation:* Wall-clock expiry fires no commit, so expired peers hold quiet slots indefinitely. A parked root-signed revocation does not advance `tip` (`docs/work/5.md:107`), so it never rings the bell.

**Is nothing of the old session needed?** No: `gap`/backoff state, D170 switch-off teardown (`5.md:274`), quiet-connection cap, and the verified peer/channel binding (`5-sync-authority.md:18-24`) must survive or be explicitly renegotiated (which requires proof slots).

**Wake cost on a large repository:** If closed, D119 measured 31.7 ms close / 95.4 ms clean reopen / 3.58 s without checksums on 1.14 GB (11.5 s on 2.28 GB, `2-s1.md` §1). Each wake also triggers `Frozen::capture` (scanning all raw branch `heads` and the entire repository `history_order`, `5-sync.md:148-155,294`), auth grant/root checks, and ≥1 probe round. One commit wakes *every* quiet peer (thundering herd on 6 follower slots and K=2 instances).

---

### 4. Opening, closing and K (§3) — **Blocker**

- **B5 — Close during active attach & successor overlapping predecessor folder thread:**
  - *Close while owed (order):* (1) Unattached repo (`activity.folder == false`, `engine.rs:341-355`) receives `Folder::Attach`; worker moves it to `self.pending` (`engine.rs:400`). (2) Client disconnects (`Job::Closed`, `engine.rs:638-643`), retaining only `Job::Write` in `c.jobs`. (3) `retire()` (`engine.rs:671-678`) drops `activity.registrations` to 0 and signals `idle` while the folder worker is still attaching.
  - *Successor beside predecessor (order):* (1) Instance closes; `engine.rs:264-267` calls `engine.close()` *before* `link.finish()`. (2) `apps/deve/src/host/folder/link.rs:129` times out after 5 s and returns while `deve-folder` is still alive. (3) Successor opens the store beside the old live folder thread. (Removing the 5 s timeout lets one hung FS permanently strand 1 of K=2 slots.)
  - *Starvation/eviction:* At K=2, two local clients or attached folders permanently block a third repo with `Busy`. Two active (non-tip) sync peers can lock out a local person until transfers end.

---

### 5. Memory (§4) — **Blocker**

- **B6 — 512 MB arithmetic fails & halving fixed pools breaks P6/S2:**
  - *Budget math at A = 512,000,000 B (`5.md:223-244`, `2-p6-9.md:123-165`):* Decode + 12 connections (319,017,948 B) + 64 MiB assemblies (67,108,864 B) + K=2 fixed pools (64 MiB redb + 32 MiB versions + 178×104 B slots + 24 MiB missing = 125,847,632 B) = **511,974,444 B**, leaving **25,556 B** for both instances' `view` and `replica` caches—and **−24.5 MB** with sync buffers (24,510,464 B) or **−67.5 MB** with sync extras (43,024,782 B).
  - *Fixed K-th share breaks invariants:* Halving `missing` (24→12 MiB) cannot hold one legal 524,288-ID list (16 MiB, `size.rs:150` floor 17 MiB, `2-p6.md:77`), causing immediate `WaitingExpired` loops (`missing.rs:64`). Halving `versions` (32→16 MiB IDs, 178→89 slots) violates `2-p6.md:76` and `2-p6-9.md:173` (12×4 streams + 1 anchor page = 113 slots > 89). Both should be process-shared, not per-instance.
  - *"Sum never exceeds B" is false:* Even with perfect conservation of `view`+`replica`, B excludes resident `MAIN` trees (`O10`, ~21 MiB each for D40), unshrinking replica hash tables (3.2 MB after 32,768 docs, `2-p6-9.md:145`), per-instance 4 MiB `sync::MemoryShare` (`resources.rs:60`), and concurrent in-flight job scratch.

---

### 6. Failures (§5) — **Blocker**

- **B7 — Global statics/poisoning & broken crash-loop quarantine:**
  - *Shared static (`apps/deve/src/host/log.rs:31-32,130`):* `PANIC_LOG` accepts only the first instance's log forever. After instance A closes, B's panics are unlogged; while A is open, B's `comparison_job` panics write `panic file:line` into A's log.
  - *Panic catch + poisoned mutex:* `comparison_job` (`log.rs:39-44`) catches panics without aborting; any panic while holding a shared mutex accessed via `.lock().unwrap()` (`places.rs:64,108,121,146,174,185,206`, `session/io.rs:20,29`, `log.rs:144,165`) poisons it and aborts the whole process on the next healthy repo's call.
  - *Shared `Admission` & inline 503:* One repo filling the 12 slots/64 MiB payload blocks others; `serve.rs:58-62` runs 503 writes inline (up to 1 s per refused connect, stalling `accept()` for healthy repos). `scratch.rs:22` uses per-instance free-space mutexes, allowing concurrent stores on one FS to race past the 256 MB floor.
  - *Attempt counter:* (1) No `fsync` + parent `fsync` on create/increment/unlink: power loss under-counts (infinite crash loop) or resurrects an unlinked marker (false quarantine). (2) *False quarantine:* Repo B panicking during healthy repo A's open (twice) quarantines A. (3) Deleting the marker at `StoreOpened` misses deterministic panics in `Engine::new`/`open_session`. (4) Same-UID clients have no cryptographic "person" proof, so any local script can bypass quarantine.

*(Note: `Store::stop` in `crates/deve-ledger/src/store/stop.rs` and `Comparison::run`'s `failure_sender` in `comparison.rs:106-119` are correctly per-instance.)*

---

### 7. Isolation (§6) — **Blocker**

- **B8 — Contradiction with signed disclosure, DoS, and cross-copy path leak:**
  - ADR §6 claims "nothing of its content, its name or its errors," contradicting signed `docs/work/5-sync-authority.md:67-70` (stranger learns presence and listener key; former member learns revocations/grants) and ADR §1 (refusing a second restored copy returns *both* paths).
  - *Stranger with valid key:* Timing distinguishes missing/switched-off/quarantined/cold/hot repos. Opening a repo to check unknown-key grants consumes the single unknown-key open slot (blocking `deve join`), fills the 4 proof places (blocking known members), and thrashes K=2 instances.
  - *Former member:* Knows `RepoId`, can trigger repeated cold opens/evictions, and in step 3 (`5-sync-authority.md:33,72`) can borrow both receive places (4 MiB) for up to 30 s, stalling healthy repos' large transfers.
  - *Same-UID client:* Already holds disk trust (`Q6`), but can also leak/exhaust shared capacity, read another repo's panic `file:line` via `PANIC_LOG`, and learn another copy's path from the duplicate-`RepoId` error.

---

### Non-blocking findings (one line each)

- ADR §2 leaves unspecified how `main.rs:23,41` (`close_inherited` closing fds > 2) interacts with passing a pre-spawn lock fd.
- ADR §3 gives no eviction fairness/reservation for a waiting newcomer against fresh arrivals briefly grabbing a freed K slot.
- ADR §3 omits a cap and idle timeout on quiet peer connections (each retains ~213 KiB TLS state + fd).
- ADR §4's `view_budget = 0` start contradicts `2-p6-9.md` §1/#7 ("not 0") and lacks verification.
- ADR §4's shrink-and-return assumes allocator pages return to the OS, which is unverified (`study.md` §6).
- ADR §5 does not specify `serve.rs:149-152` (`getrandom` failure on `challenge` terminates the entire server).
- ADR §5's per-repo attempt counter must be explicitly keyed by `(RepoId, realpath)` and serialized per instance to avoid lost increments or cross-copy quarantine.
- `resources.rs:60` currently allocates a separate 4 MiB `MemoryShare` + writer reservation per prepared store instead of sharing across instances.
- ADR §6 lacks per-key rate limiting or backoff for unknown-key dial attempts.

---

### Verification scope

- **Proved (from code/spec arithmetic & counterexamples):** B1–B8 event orders, 512 MB budget deficit (511,974,444 B vs 512,000,000 B before sync), `missing`/`versions` invariant breaks at K=2, `PANIC_LOG` first-writer latch, `Link::finish` 5 s return before `deve-folder` exit, `Job::Closed` vs `self.pending` retire bug, `engine.rs:514` skipping `publish()` on failure.
- **Read only:** `adr/0029`, `study.md`, `decision-log.md` (D13–D42, D146–D172), `2-s1.md` §1–§7, `2-s2.md` §§1–8, `2-p6.md` (first 800 lines), `2-p7.md` (first 800 lines), `2-p6-9.md` (first 680 lines), `5-sync.md` (first 800 lines), `5-sync-authority.md`, `5.md`, and listed Rust sources under `apps/deve/src/{host,session,device.rs,main.rs}` and `crates/{deve-local/src,deve-protocol/src/server,deve-ledger/src/store/{lifecycle,stop}.rs}`.
- **Not checked (absent from bundle or truncated):** `crates/deve-ledger/src/store/{mod,guard,reader,commits,crash,damage}.rs`, `crates/deve-protocol/src/server/streams.rs`, `apps/deve/src/host/sync/resources/early.rs`, `apps/deve/src/cli/host.rs`, `apps/deve/src/session/mod.rs`, `apps/deve/src/device/agent.rs`, `docs/work/2-p6-9-results.md`, and runtime/OS behavior (no commands run).



## Round 2

## Adversarial Review (Round 2): ADR 0029 — One Process per Device

### Blockers

#### B1. Parked peer state and liveness cannot sustain an open connection (§3)
- **Why:** Dropping reader, buffers, place, and lease while saving only "the position..., the few counters of the two lanes, the peer's key and when its right ends" omits the peer's supported rules mask `V` (required by `Follow` and `5-sync.md` §§1, 7), the auth `binding`, `generation`, and lane roles/state. In `apps/deve/src/host/sync/session/io.rs:364-395`, peers send WebSocket pings every 10 s and abort with `Timeout` after 30 s without incoming bytes (`last_read`). Without a reader answering pings, the unnotified peer drops the connection. Also, `5-sync.md` §7 suspends reply deadlines only after `Queued`, not while waiting for a free place or for a closed/recovering store to reopen (a D119 full check can exceed 30 s).
- **Shortest order:** A parks unilaterally without telling B; 30 s elapse (or A reopens slowly > 30 s) → B sends `Abort::Timeout`. Or A wakes on a commit and lacks `V`/`binding`/`generation` to send `Follow`.
- **Smallest change:** State that parked entries retain `binding`, lane roles, `V`, and full `(generation, number, fingerprint)`; keep a shared poller answering pings and waking on incoming bytes; and either suspend peer silence/reply timers during wake/reopen or drop the claim that the peer "does not notice."

#### B2. Park/close/commit races and `u64` tip comparison can leave a parked peer behind (§3)
- **Why:** §3 does not require inserting the peer and comparing before releasing its lease, does not define whether "before every closing" aborts closing or ends the parked connection on mismatch, and does not keep a sticky wake flag while waiting for a free place. Present `engine.rs:153` watches `tip: u64` only, missing same-number restores and `recover` at `n = 0`. Moreover, `stop_for_failure()` (`engine.rs:524-530`) halts only `self.ring`, not detached parked peers (including after a view error in `engine.rs:501-519`).
- **Shortest order:** (a) Peer releases lease; commit occurs before parked-set insertion; instance closes → peer stays parked stale. (b) Backup restored at same `n` with different history → `u64` tip matches. (c) View update fails during drain → parked peer stays open.
- **Smallest change:** Add: "Insert into the parked set and compare full `(generation, number, fingerprint)` before releasing the lease; on mismatch keep a sticky wake flag and either cancel closing or end the parked connection before closing; on any instance error exit (drain/close included), end all its parked connections."

#### B3. Lease list omits active work owners in the present code (§3)
- **Why:** "No lease means nothing is owed" fails for these concrete owners omitted from §3's four-item list:
  1. Non-attach async folder requests in `self.pending` (`engine.rs:335, 554-565`: `Detach`, `Move`, `Scan`, `Resume`, `Restore`, `Export`, `Discard`, etc.). On `Job::Closed` (`engine.rs:585-591`), `c.jobs` is already empty, so `retire()` drops the client lease while `deve-folder` still runs.
  2. Detached `Review` export buffer (`folder/review.rs:34`, kept alive by `Job::FolderIdle` at `engine.rs:570-578`) and queued `Job::Projection` (`engine.rs:439-451`).
  3. Boot-time window before `refresh_binding()` (`engine.rs:190-192` uses `folder: AtomicBool::new(true)`).
  4. Off-thread `Comparison` jobs (`sync/comparison.rs:64-73`), queued `Job::Sync(Visit)` (`turns.rs:28-46`), and held `places::Ticket`s (`places.rs:48`).
  5. Authority step-3 root-grant batches running before a §7 session opens (`5-sync-authority.md`).
- **Shortest order:** Client sends `FolderScan` or `FolderMove`, then disconnects → `retire()` decrements the lease to 0 while `deve-folder` still executes and mutates state.
- **Smallest change:** Include in the lease list: opening until `refresh_binding` finishes, authority step-3 exchanges, any in-flight folder request, `Job::Projection`, attached folder or detached review buffer, running comparison job, queued sync `Visit`, and held page `Ticket`; serialize lease acquisition with the close decision.

#### B4. Sharing `Versions` and `Missing` without `RepoId`/instance scoping breaks isolation (§4, §6)
- **Why:** §4 pools version IDs and waiting judgments across the process. Today `frontier.heads` (`read.rs:288-299`) has no `RepoId` check, and `Missing::page` (`missing.rs:91-106`) keys only by `(creating_key, judgment)`. With one device key across repos (D171), a `frontier_ref` or `judgment` from repo B resolves on repo A's connection, leaking B's `OpId`s.
- **Shortest order:** Client holding a `frontier_ref` or `judgment` from B queries `frontier.heads` or `request.missing` on A's connection → receives B's `OpId`s.
- **Smallest change:** Key every process-shared `Versions` and `Missing` entry by instance (or `RepoId`) and return expired on mismatch.

#### B5. Suspects rule fails for panics after 1 min, I/O-thread panics, and concurrent non-panic crashes (§5)
- **Why:** An instance leaves the suspects file after 1 minute. If it later panics, "reduces the file to the one whose thread it was" either leaves it absent or resets it to 0→1 on restart, never reaching 2. An I/O-thread panic has no single instance thread. Concurrent OOM kills or non-panic crashes run no panic hook, incrementing every healthy repo opening or `< 1 min` old alongside the sick one.
- **Shortest order:** (a) Sick B opens, leaves file at 61 s, panics → missing or 0 → restart gives 0/1 → loops forever. (b) Healthy A and sick B open together and B triggers two OOM kills → both reach 2; A is shut out of automatic opens.
- **Smallest change:** On an instance-thread panic, insert or increment that instance even if absent; for I/O-thread panics, track a current-instance scope or document that they cannot be attributed; state that concurrent non-panic/OOM crashes increment all active suspects and malformed suspect files are discarded.

#### B6. Coalescing `init` (with descriptor) onto `open` (without descriptor) wrongly fails `init` (§1)
- **Why:** If an `open` without a descriptor begins on a missing store and `init` with a descriptor shares that opening, `init` receives `StoreMissing` instead of creating the store.
- **Shortest order:** C1 sends `hello` (no descriptor) for missing `(R, /p)`; C2 sends `hello` (with descriptor `D`) before C1 finishes → both fail `StoreMissing`.
- **Smallest change:** State that an opening without a descriptor is not shared with a request supplying one (or create is re-run on `StoreMissing`).

### Minor / One-Line Notes
- **Q1 (`recover`, limit raise, eviction):** Full `(generation, number, fingerprint)` comparison catches `recover` (new random generation, S1 §4 step 5), limit raises at open (S1 §6), and evicted rows (`n < evicted_through < tip`).
- **Q1 (`§3`):** Specify wake/close serialization when a queued `Job::Write` settles during drain.
- **Q3 (`§4`):** "At most the allowance at every moment" holds for the *charged counter* only when give-back follows last-owner drop and `shrink_to_fit`, excluding transient working memory and concurrent `MAIN` trees ("on top").
- **Q3 (`§4`):** No cache deadlock occurs because instances fall back to uncached work; however, shrinking an idle holder above its even part requires actively queuing a shrink job onto its engine thread (`engine.rs:495`).
- **Q3 (`§4`):** `1_000_000_000 / 256_000_000` is 3 (not 4), and `size.rs` scales redb cache (16 MiB at 128 MB, 125 MiB at 1 GB), not a fixed 32 MiB.
- **Q3 (`§4`):** `Versions` (32 MiB for two wide frontiers) and `Missing` (16 entries / 24 MiB) are sized by request width, not connections; one wide repo can evict others, and `resources.rs:63-67` reserves one serial writer buffer.
- **Q4 (`§5`):** Power cuts shift the count by 1 *per cut*, and unfsynced non-atomic writes can truncate the file.
- **Q5 (`§1`):** Keying openings by `(RepoId, realpath)` instead of `realpath` during `init` can cause transient `StoreLocked` instead of `PinMismatch` when two `RepoId`s race on one new path.
- **Q5 (`§1`):** Explicitly budget waiting places (pre-attach codecs) and return `Busy`/503 if all 12 places remain full after opening finishes.
- **Q5 (`§2`):** Confirm `O_CLOEXEC` on the locked `device_dir` fd and derive socket name from `(st_dev, st_ino)` so replacing `device_dir` avoids colliding with the old socket path (`2-p6.md`).
- **Q5 (`§2`/`§3`):** A client retrying while P1 exits holding `flock` waits until P1 finishes; a hung `deve-folder` thread causes `hello` to time out as *opening* instead of reporting the hung-folder code.

### Scope & Verification Note
- **Proved from text + code:** Refuted Q1 (missing state/liveness and park/close/u64 races); Q2 lease omissions across `engine.rs`, `folder/`, `sync/`; Q3 cross-repo `Versions`/`Missing` isolation gap and counter vs RSS/request-sizing distinction; Q4 post-1-min panic loop and concurrent OOM/non-panic false-positive lockout; Q5 `init`-onto-`open` coalescing bug.
- **Read only:** `docs/adr/0029-one-process-per-device.md`, `docs/research/2026-11-18-decision-log.md` (header + D146–D173), `docs/work/{5-sync,5-sync-authority,5,2-p6,2-p7,2-s1,2-s2}.md`, `apps/deve/src/host/{mod,boot,serve,answer,engine,folder,read,missing,versions,stream,settle,write,size,log,signals}.rs`, `folder/{link,worker,review,watcher}.rs`, `read/view.rs`, `sync/{resources,places,session,comparison,intake,turns,scratch}.rs`, `sync/session/io.rs`, `sync/scratch/lanes.rs`, `crates/deve-ledger/src/store/commits/delivery.rs`.
- **Not checked:** Files absent from the bundle (`crates/deve-local/src/endpoint.rs`, `apps/deve/src/launch.rs`, `crates/deve-ledger/src/store/{mod,reader,engine}.rs`, `crates/deve-core/src/{lib,engine,sync}.rs`), and runtime/OS behaviour (no shell commands run).


