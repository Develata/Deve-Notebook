**Yes, several library instances can run on separate caller threads with channel shutdown, but production needs a shared process supervisor and a changed launcher to preserve `deve.v1`, `hello`, the repository socket names and the existing client connection machinery.** (`apps/deve/src/host/mod.rs:138–147,265–314,388–400`, `host/boot.rs:249–258,374–393`)

# 47. One process per device

**Recommendation.** Keep the repository endpoints. Add one private device control socket. Load an engine on demand, retain it while its repository has live users, and discard the entire instance when idle. Defer unloading engines underneath live sessions.

**Evidence.** I read `claude/next` initially at `4e7d5d9c2` and finally at `52d6301f8`. Only ADR 0029 and the decision log changed between them. This report addresses the newer draft.

References below use `H` for `apps/deve/src/host`, `A` for `apps/deve/src`, `L` for `crates/deve-local/src`, `P` for `crates/deve-protocol/src`, `S` for `crates/deve-ledger/src/store`, `T` for `apps/deve/tests`, `W` for `docs/work`, and `D` for `docs/research/2026-11-18-decision-log.md`. Rust and work-item references omit `.rs` and `.md` respectively.

## 1. Where to cut

**Read.** `boot::run` owns the runtime, opens the store, moves the device key into the engine, builds admission, starts signals, publishes the socket, runs a `LocalSet` and synchronously joins the worker. The worker already owns the repository's queue, session watch, delivery generation, versions, missing judgments and shutdown cause (`H/boot:171–308,313–393`, `H/engine:159–220,281–297,338–365`).

**Proposed ownership.**

- **Process.** One current-thread Tokio runtime and `LocalSet`, one checked runtime directory, device directory and immutable signing key, shared budgets, instance map, control listener and eventually TLS listener. Give writers and proofs narrow signing handles. Keep agent lookup and authority judgments repository-specific (`A/device:113–121,201–225`, `H/boot:290–296`, `W/5:52–57`).
- **Executable entry.** Keep umask 0077, inherited-descriptor cleanup, panic hook and spawned stderr redirection once. Block TERM, INT and HUP before starting workers. One `sigwait` thread fans shutdown out. Read the memory setting once. The startup pipe describes device readiness (`A/main:3–75`, `A/cli/host:73–103`, `H/signals:19–94`, `H/size:99–118`).
- **Repository instance.** Keep the existing engine thread, listener, connections, watches, folder and transaction machinery together. Move blocking open, repair, close and worker completion off the common I/O thread using the existing worker with startup and completion notifications. A repair must leave other repositories serviceable.
- **Diagnostics.** Preserve bounded 0600 repository logs. `PANIC_LOG` currently accepts its first weak sink forever. Replace that association with scoped worker/job context and best-effort logging. Keep comparison-job isolation. Avoid a shared log containing every repository's activity (`H/log:19–67,109–136,214–225`). The other host statics found are test instrumentation (`H/engine:369–380`, `H/test_probe:28–30`, `H/sync/scratch:280`).
- **Temporary files.** Keep ledger publication and checksum temporaries under their store locks. Keep `<instance>.sync` private, sweep under exclusive store ownership and unlink scratch files immediately. Share the free-space reservation across stores on the same filesystem. Offline check retains its separate unlinked copy (`S/lifecycle:30–72,93–98`, `S/guard/table:18–19,129–149`, `H/sync/scratch:18–53,59–74,108–159,254–258`, `H/mod:371–385`).

## 2. Starting exactly once

**Proposed.** A device is the checked effective device directory under the state root and its immutable key, scoped to the UID. Explicit `--device-dir` selects that directory directly. Use directory identity for election, never a repository ID, executable version or runtime override (`W/2-p7:79–112`, `L/key_file:144–176,230–240`).

1. Check the store and pin, then probe its existing endpoint. A compatible, matching `hello` wins. Preserve final identity/version errors, HTTP 503 backoff and the single deadline.
2. On absence, refusal or early disconnect, contact a device socket with a domain-separated, nonhex-prefixed 32-character name. Apply P6 directory, inode, stale-name and mutual UID checks to it. Send one bounded, versioned private request containing the raw absolute path, pin and optional public creation descriptor. Return opening, ready or failure using existing startup representations. No listing, secrets or document operations.
3. If the device endpoint is absent, acquire a nonblocking exclusive lock **before spawning**, reprobe, then pass the locked open file description to the detached child through otherwise-unused stdin. Retain it through process shutdown. Losers poll without spawning. Test directory locking and inheritance on both platforms, failing closed where unsupported. This avoids a persistent election file (`L/launch/run:398–423`, `A/main:14–55`, `L/key_file:176`, Rust 1.97 `std/src/sys/fs/unix.rs:1543`).
4. The supervisor coalesces compatible opens by `(RepoId, raw realpath)`, validates creation authority separately and publishes each data socket only under its store lock. Waiters retry the data endpoint. Preserve the deadline, remembered `StoreLocked`, child reaping and bounded unexpected-exit policy (`L/launch/decision:18–85`, `H/boot:209–230,313–350`).

An existing host from another root may serve the same instance. Its `hello.host_key` is the default signer. Recovery still proves the original key and cannot silently substitute another. Another runtime directory, inaccessible occupant or incompatible control version gets an actionable refusal. A legacy host keeps its store until stopped. Mixed old executables cannot guarantee a device singleton for different stores (`W/2-s2:39–49,58–65,1626–1628`, `A/session/link:181–268,497–551`).

Manual `host` takes the same election lock. `serve` reports the occupant and remedy. Neither steals ownership (`W/5:335–337`).

**Rejected alternative.** ADR 0029:36 proposes one device socket and repository selection in `hello`. Today's request contains only version, client and capabilities. The server already has repository context before `hello`. Unknown fields are refused. The proposal changes both protocol implementations, handshake deadlines and cross-root discovery, and needs version negotiation (`W/2-s2:909–919,950,1165`, `W/2-p6-wire:30,1132–1148`, `P/server/session:188–209,234–244`). Its advantage is one fewer socket per open store. That saving does not justify the migration in 5-5h.

## 3. Lifetime and failures

**Proposed.** Track opening, serving and draining instances. Count pending opens, local connections, active peer attempts, outstanding jobs and answers, and attached folders. Close an unused instance after a short measured grace, immediately under pressure. Retain the spawned process's ten-minute idle exit across all instances. Foreground processes remain available with zero stores.

Close the listener before draining. Finish admitted writes even after disconnect, bound transport flushing, cancel peer work and await durable work. Remove the owned socket before releasing redb. Never open a successor while its predecessor can still operate (`H/serve:64–120,183–199`, `H/engine:127–138,258–284`, `W/5-sync:716–721`).

**Folder hazard.** The worker currently closes the engine, then waits up to five seconds for the folder thread. Process exit supplies the final boundary. A repository-only stop must retain its ownership fence until that thread actually ends. A blocked filesystem can therefore strand one slot. Keep the folder lock and run-number checks (`H/folder/link:121–130`, `H/engine:258–269`, `W/3-host:66–74`, `W/3-publish:116–123`).

**Against engine paging.** A core session is three fields, explicitly meaningful only to its original engine. Stream state includes unacknowledged positions and credit. Resume validates generation, prefix and version. Peer sessions hold a reader, queue and tip watch. Store close invalidates readers and waits for active callbacks (`crates/deve-core/src/command/mod.rs:42–53`, `P/server/streams:148–164`, `H/stream:169–205`, `H/sync/session:69–110`, `S/reader:45–86,106–110`).

A peer session cannot safely survive this close today. Retain it, or retire it explicitly and compare afresh. Retention costs memory even at the tip. Retirement costs latency, traffic and delayed discovery of changes. Preserving live sessions across unloading needs a new validity and wake-up design.

The existing D119 probe already gives a warning. One 1.14 GB ledger on macOS took 31.672 ms to close, 95.397 ms to reopen cleanly and 3,584.981 ms to open without checksums. These are single ledger observations (`W/2-damaged-store:256–290`).

**P6 failure disposition** (`W/2-p6:168–199`, `H/engine:564–604`).

- Malformed calls, session failures and limits retain their existing errors. Trial refusal returns its receipt. A signer failure after successful undo remains unrecorded. Slow readers lose their connection.
- Corrupt reads or stream pages stop A with `StoreCorrupt`. Other storage reads stop A with `StoreIo`.
- Settlement, restore and uncertain commit failures stop A with their original class and unknown outcome. No receipt or event. A post-commit view failure suppresses every publication for that commit. Failed session refresh preserves the settled answer and stops A.
- Keep A's first cause, reject its queued calls with `StoreStopped`, suppress later pushes, drain its connections independently and preserve already-issued Close reasons. B continues. Recover unanswered writes through status, original bytes and original key. Resume from installed cursors.
- A kill or fatal panic closes all repositories. Keep abort for writer and unclassified panics. The danger concerns the unwinding store. Other stores suffer collateral interruption. The guard already rejects unwinding I/O, but ADR 0027's complete containment proof remains outstanding. Disposable comparison jobs already catch panic, contradicting P6's literal “any thread” (`S/guard:235–247,403–416`, `H/log:38–59`, `docs/adr/0027-embedding-the-whole-notebook.md:60–70`).

Persist a private per-instance opening marker before risky automatic startup. Clear it after stable initialization or an explained refusal. An unexplained survivor blocks automatic retry, including desktop and peer retries, pending explicit human recovery. A process-local counter cannot survive abort. Concurrent openings need independent markers. A kill can falsely quarantine healthy openings. Never eagerly reopen everything.

## 4. Memory and isolation

**Read.** At 512 MB, local reservations total 319,017,948 bytes. The documented subtotal before trees and idle memory is 721,693,324 bytes, rising to an estimated 789,228,570 with sync extras. These are accounting sums, not measured peaks (`W/5:223–244`). Sync currently constructs another admission and follower pool per prepared store (`H/sync/resources:54–75,85–109`).

**Proposed.** Share local admission, 12 connections, 64 MiB assembly payload, one decode reserve, bounded control requests, four proof places, six follower places, two receive pages, comparison workers and disk quota. Charge sync assemblies explicitly without consuming the twelve local slots. Keep writer rotation, caches, authority, versions and missing judgments per instance. Account for simultaneous writer scratch, trees and checksum tables.

Start with fixed equal shares for **K admitted engines**, including openings and drains. Trial K=2 at 512 MB. For example, each could receive 32 MiB redb, 32 replica, 24 view, 32 version IDs and 24 missing, preserving the existing version and missing entry counts. This divides the existing 288 MiB retained pools. Single-store performance suffers. Validate floors and peaks before choosing defaults (`H/size:130–161,193–216`, `H/versions:378–392`, `S/lifecycle:375–385`).

ADR 0029:40's asynchronous B/k resize can temporarily exceed B until old engines acknowledge reductions. Fixed shares avoid that race. At capacity reclaim unused engines, then use bounded waiting and explicit capacity failure. Pinned folders or clients can exclude a newcomer indefinitely.

**Threads.** One I/O plus one 64 KiB signal waiter, R writers, F folder workers, W watcher threads and up to 2P lazy comparison workers. With R=F=W=2 and P=6, twenty threads, approximately 36 MiB of secondary default stacks plus 64 KiB and the main stack. Reservation differs from RSS. Release idle pools (`H/signals:61–69`, `H/engine:220–258`, `H/folder/link:74–94`, `H/folder/watcher:47–59`, `H/sync/comparison:30–35,49–85`, notify 9.0.1 `inotify.rs:441–443`, `fsevent.rs:938–940`, Rust 1.97 `std/src/sys/thread/unix.rs:26`, `thread/lifecycle.rs:37–39`).

**Isolation.** Same-UID processes already have broad trust. Check credentials before reading or reserving. Expose only requested-instance errors. Shared contention leaks activity through timing and capacity. Logs, sockets and the device key permit correlation. Health should expose counts only (`W/2:97`, `H/serve:135–155`, `W/5:299–300`).

For peers, verify channel-bound proof before cold opening, resolve only explicitly enabled pinned mappings, refuse ambiguous restored copies, and check live authority per repository. Namespace replacement by `(instance, peer key)`. Bound cold-open concurrency and backoff. An unknown but valid signing key can still impose work. Shared CPU, proof places, disk and grant borrowing can delay established sessions.

**Contradiction.** `W/5:279–280` understates disclosure and interference. Signed `W/5-sync-authority:65–77` explicitly permits learning repository presence and the listener key. Large grant exchanges can borrow both pages (`W/5-sync:770–777`).

## Signed text changes

The following is the proposed replacement inventory. Unchanged guarantees are identified where a nearby sentence could otherwise be misread.

| File and section | Existing sentence, shortened | New meaning |
|---|---|---|
| D:355–359, D43 Q6–Q10 | One host per repository | D171 supersedes Q10. Data IPC stays instance-bound. |
| D:64, D154(4) | One service and budget per repository | One service and allowance per device. Already superseded. |
| D:48–49, D169–170 | Door and separate hosts. Device-wide hosting open | Remove door and separate hosts. Preserve selective sharing, independent backups and on-demand opening. |
| D:47, D171 | Signed changes go to owner | D172:46 supersedes the blanket referral. Retain its reserved decisions and review requirement. |
| D:60,81,162, D158/D137/D76 | Host defaults and once-per-host decoding | Process admission and decode, explicitly partitioned engine budgets. Preserve workload gates. |
| D:65, D153 | Six devices, longest idle displaced | Define the allowance across the device's repository sessions and replacement within an instance. |
| `docs/architecture.md:108–110` §5 | One process now per repository. Probe or start. Offline tools when no host | Complete the transition already recorded. Discover device after instance probe. Offline exclusion applies to the target store. Specify busy response to `serve`. |
| `docs/architecture.md:171,174` §11 | Service volume and app hosting | Independent repository backup consistency within the device. Embedded app owns its device runtime. |
| `docs/roadmap.md:101–102,110,153,173` | Desktop joins, later described as embedding | Retain the accepted desktop client path. Correct the contradictory embedding statement. |
| W/2:21,97–99,101,671 Q6–Q10 | IPC host, one writer, repository process and ten-minute exit | Device supervisor, one writer per store, separate control address. Instance rendezvous unchanged. |
| W/2:138,283,286–288,723,734 C30 and commit | Restore/commit error stops host. Fresh host recovers | Stop and discard affected instance. Fresh exclusive open follows complete teardown. |
| W/2:522–527,539–542 P6 | Host lock, exit, race and receipt recovery | Device election and store exclusion separately. Fatal completion and recovery scoped to instance. |
| W/2-s1:19–21,37,42–44 §1 | One process owns one store. Second process rejected. 64 MiB cache | One exclusive opener per store, including rival opens within the process. Cache fixed at admission. |
| W/2-s1:51–54,597 §1/C7 | Pin passed at spawn | Trusted pin supplied at every activation. |
| W/2-s1:144,341,346,459,493,563,603,616 §§3,5,9–12/C20/C30 | Overflow, delivery, restore, corruption or commit stops host | Stop affected instance, retain transaction and corruption semantics. |
| W/2-p2c:19–23,291,302 and W/2-p2d:10,35,325,341 | C30 host report and exit | Instance termination supplies the host half of C30. |
| W/2-p5:10 and W/2-damaged-store:187 | Commit/restore failure or damaged page stops host | Same failure classes, affected instance only. |
| W/2-s2:39–49,58–65 §1.1–1.2 | Endpoint and identity bound to instance | **No data endpoint amendment required.** Add control scope separately. UID and `hello` checks unchanged. |
| W/2-s2:178,246,359,406 §1.5–1.8 | Host fails, shared judgments, spawn on reconnect, old key ended | State and recovery scoped to instance lifetime. Old writer must be completely retired before successor. |
| W/2-s2:920,989,998,1123–1126,1137 §§3–5 | Restart, total assemblies, shared refs | Device-wide assembly limit. Instance close expires its own volatile state. |
| W/2-s2:1357,1531 §8 | Spawning CLI reports host errors. Overflow or corruption stops host | Every activation requester gets the startup result. New control failures remain local. |
| W/2-p6:7,28,49,53,58–60 H6 and ownership | One runtime, one engine thread and FIFO | One shared runtime. Independent writer rotations, queues and settlement guarantees. |
| W/2-p6:64–81,85–99,458 Limits/O10 | One set of limits, one expanded request or list | Shared connection and assembly accounting. Bound or charge concurrent engine work and resident trees. |
| W/2-p6:103–118 Endpoint | Publish and remove only under redb lock, at exit | Preserve data rule at instance boundaries. Device control uses its election lock and identical filesystem safeguards. |
| W/2-p6:124–141 Starting, CLI | Spawn on miss. No election. N children allowed | Probe, ensure, elect, poll. Separate device failure, store refusal and transient capacity. Preserve deadline precedence. |
| W/2-p6:147–155 Starting, host | Arguments through closed form one lifecycle | Device startup and per-instance activation/drain are separate. Instance close need not exit the process. |
| W/2-p6:157–162 Starting | Pipe, signals, idle listener race, log and versions | Device pipe and signal fanout, two idle decisions, per-instance logs, compatible occupant retained. |
| W/2-p6:170–172,179 Failures | Malformed, trial, signer, slow client | Unchanged caller or connection scope. |
| W/2-p6:173–177,182–189 Failures | Storage failures stop host and all connections. Every access on engine thread | Affected instance only. Shared reader stop participates. Preserve first cause and fatal ordering. |
| W/2-p6:178,180 Failures | Any panic aborts. Kill ends host | Process-wide interruption, with existing disposable comparison exception and repeated-start quarantine. |
| W/2-p6:191–203 Recovery | Start fresh host. Running host locks recovery | Reactivate instance. Only target ownership excludes offline access. |
| W/2-p6:251,266–275,310–317 | Session opens at start. Volatile tokens expire at restart. `init` starts with descriptor | Scope all three to instance activation and lifetime. No automatic session transplantation. |
| W/2-p6:373–380,388,444–446,643–650,655–670 | Process tests, startup errors, pipe timing and stderr | Test both scopes. Device diagnostics and activation failures have distinct destinations. |
| W/2-p6-wire:1669–1673,1680–1692,1705,1719–1720 | Clean/fatal close. Opening means store, ready means data socket, failed means exit | Close codes retain their meaning. Distinguish device pipe from per-instance control replies. |
| W/2-p6-9:98,123–145,149–165 §4 | Defaults and measurements for one host | Device totals, engine shares and concurrent workloads. Retain the original single-store comparator. |
| W/2-p7:79–112,163,204,220–233 | Runtime independent of state, two roots join, start one host | Preserve cross-root rendezvous and lazy state. Define election identity and device startup. |
| W/2-p7:455,516–525,588–591,988,1163,1209,1245 | Startup outcomes, old key and refused host | Document control refusals and capacity. Preserve canonical path, creating key and old-writer exclusion. |
| W/2-p8:50,81,88,108,114–117,130,134,166,242 | One-repository retirement rationale | Restore multi-repository obligations. Separate session switching from opening another connection. |
| W/3:80, W/3-host:8,51,66–74,128 | One repository per host. Folder survives idle. Process exits after five seconds | One folder per instance pins it. Instance failure needs a surviving-worker fence. Device stop retains bounded folder shutdown. |
| W/3-publish:116–123, W/3-rows:75 | Folder lock until host ends. Ordinary host stops | Lock until folder worker ends. Test instance and device idleness independently. |
| W/5-sync:48–53,618–621,681–682,716–721,725–785,811–815 §7 | One rotation, fatal stop, followers, FIFO and Z/6 | Rotation and failure per engine. Shared followers, page FIFO and temporary quota. Re-establish fairness with proofs. |
| W/5-sync-authority:65–77 | Disclosure, four proof places, replacement by key | Preserve signed disclosure. Share proof capacity and scope replacement and authorization by instance. |
| W/6a-client:50–55,65,360,386–387 | Two dying hosts, retry, idle and twelve places | Count activation reports and damage per repository. Shared process capacity. Quarantine ends automatic retries. |
| W/6b:122–126,241–247,257,363 | Start a host for each repository. Old host exits after ten minutes | Join one device through independent connections. Explain that another repository or folder may keep it alive. |
| W/6b-platform:167–168,190,194 | Launch, retry, stalled sibling, version remedy | Exercise shared-device launch and independent recovery. |

ADR 0027 remains a proposal (`docs/adr/0027-embedding-the-whole-notebook.md:3,53–74,91,105`). Correct its desktop rationale. Update the draft `W/5:82,272–301` and operator instructions in `docs/guide/host.md:3–31,47–57,68–78,95–108,140–174`, `docs/guide/cli.md:3,33,68` with implementation.

## 5. Buildable sequence and acceptance

Each step retains the existing single-instance entry until its replacement is tested.

1. **Extract the lifecycle.** `H/{mod,boot,engine,serve,signals,log}`, `A/{main,cli/host,device}`. Preserve the library adapter. Run `T/host:422–498,619–731,919–1130`, `T/entry:327–477`. Cover `ipc_signal_shutdown`, `ipc_drain_takes_no_call`, `ipc_engine_panic`.
2. **Add shared accounting and the instance supervisor.** `H/{size,versions,missing,folder/link,sync/{resources,places,comparison,scratch}}`, `P/server/admission`. Exercise two stores through the library. Extend `ipc_default_connections`, `ipc_read_admission_budget`, `host_memory_allowance`, `ipc_frontier_cache_bound`, `ipc_request_missing_expiry`, `sync_rotation`, `sync_session`, `sync_scratch` (`T/ipc_writes:227,321,382`, `docs/acceptance/flows.toml:3896,4597,4881,5604,5988,9759–9825`).
3. **Switch activation atomically.** `L/{endpoint,launch,state}`, `A/{endpoint/socket,launch,session,identity_ipc,cli/{args,mod,host,error}}`. Update `T/{launch,start_decision,entry,host_rows,ipc_init,ipc_identity,common}` and `scripts/usable.sh:38–62`. `cli_spawn_race` currently permits losing children. Count actual executions and compare both peer PIDs. Change the two-process expectation at `T/ipc_identity:521–536`. Exercise simultaneous different stores, lock takeover, two roots, restored copies, stale sockets, alternate runtime, UID/ACL, failed creation, lost pipe, legacy versions and 503 (`T/entry:553–616,656–681`, `T/host_rows:249–278,517–539,596–705`, `flows.toml:4370–4446,4707–4780,4830–4841,5556–5626,5819–5841,6560–6623`).
4. **Prove containment and idleness.** Extend `T/ipc_fatal:72–548`, `T/ipc_commit_errors:66–206,343`, `T/cli_folder/events:214–242`, `T/host_rows:706–733`. Change `ipc_corruption_stop`, `ipc_damaged_page_stops_host`, `ipc_idle_exit`, `folder_host_stays`, `folder_one_host`. Repeat commit, fatal subscriber, queued push, greeting, Close, recovery and journal cases with B continuously writable (`flows.toml:4383–4435,4501–4548,6048–6129,6192–6227,6294,8959,9707–9719`).
5. **Desktop and integration.** Change `apps/deve-desktop/src/connector.rs:19–47,73–102,145–197`, shell status and `crates/deve-i18n/locales/{en,zh-CN}.toml:139`. Keep `deve-client` connection scheduling. Test `desktop_open_document`, `desktop_opening`, `desktop_connection`, `desktop_version`, `desktop_leave`, `desktop_layout`, all three `two_windows_*` cases and client recovery (`T/desktop_app:463–514,565–632,1529–1659`, `flows.toml:8139–8174,8519–8542,8627–8636,8795–8854`).

Add `serve_repositories` to **both** inventories. It is specified in `W/5:30` and absent from `flows.toml:9820–9849` and `row-ids.txt:675–686`. Cover STORE-013b, STORAGE-FEAT-03b and 06b, including an empty supervisor. Keep join and network evidence at their assigned stages (`W/5:268–270,335–343`).

Run D77 and negative controls per slice, including damaged A, blocked opening, stale worker, duplicate election, cross-instance delivery, capacity exhaustion and crash-loop recovery. Measure cold reopen, idle reclamation, thread/FD counts, RSS, container peak and latency under 12 clients plus six peers. Preserve the 400 MB and 16 ms gates (`W/5:369–382`, `AGENTS.md:17–44`).

## 6. Decisions and remaining uncertainty

D172 delegates ordinary design changes and assigns independent review to antigravity. The following are recommendations with explicit costs.

- **Control socket.** Extra endpoint and startup parser. Alternative is a versioned device-routed handshake.
- **Keep windows external.** Extra IPC and process memory. Embedding couples window crashes and host availability.
- **Keep live engines.** Higher connected-idle memory and possible admission delay. Paging requires continuity proofs and repeated opening work.
- **Fixed shares.** Wasted capacity and smaller hot caches. Dynamic redistribution requires acknowledged shrink before growth.
- **Abort with quarantine.** All repositories disconnect and some harmless starts may need intervention. Panic containment requires ADR 0027's missing proof.

Refer any weakening of data recovery or authority isolation to the owner under D172 (`D:46–47`).

**Unchecked.** The moving 5-5a work currently suggests authority is acquired before listener negotiation and replacement compares peer keys alone (`../Deve-Notebook-codex-sync/apps/deve/src/host/sync/resources/early.rs:72–98`, `sync/places.rs:78–131`). Recheck after integration. Directory-lock portability, final D119 timing, memory headroom, release of allocator pages and concurrent network behavior remain unverified.

No files changed, builds, tests or commits. The checkout was clean at `52d6301f8`. Implement 5-5h after 5-5a, before 5-5b, with no entry into `main` before Phase 2 acceptance (`docs/adr/0029-one-process-per-device.md:49–50`, `AGENTS.md:3`).

