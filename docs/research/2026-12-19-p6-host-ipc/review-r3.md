> Historical record. For current scope and status see [work/2-p6.md](../../work/2-p6.md).

> Record. Review of Codex's draft r3 of the P6 spec (`78cb0ae8b` to `d2b05b085`) by a fresh Opus subagent with the codex-reviewer charter, 2026-12-19. PASS, no blocker. Local paths are shortened.

# Review of the r3 increment of `docs/work/2-p6.md`

**Verdict: PASS / no blocker.** Two SHOULD_FIX and seven NICE_TO_HAVE items. All are repairs to the text. F1 adds one code to O5's list, and F2 adds a few words to O10's second promise; neither reverses a decision.

Scope: `git diff 78cb0ae8b d2b05b085 -- docs/work/2-p6.md`, read against the whole spec at `d2b05b085`. Bare line numbers are that commit's. `01af4998f` was used as evidence only. Claims marked "derived" were reasoned from text or source, not run. Findings are F1 to F9; S1, S2 and N1 to N9 keep their meaning in the contracts and the spec.

## 1. Closure of R1 to R11

| # | State | Evidence |
|---|---|---|
| R1 | Closed | 178, 182, 353. The old case (blocked subscriber, no room for the cause) now ends in a forced drop at one deadline counted from the stop. The client treats a disconnect without a cause as an unknown outcome and keeps the original bytes and last installed cursor. A Close reason does not settle a write either. Idle and blocked subscribers are separate rows. The narrowing of C30 is listed in O5 (409). |
| R2 | Closed | 260-262. The component array is capped on the first call, so page two always fits: 2,093,056 + 4,096 = 2,097,152. I built the widest continuation for 11 paged methods from the spec's field list. The part outside the array was at most 2,006 bytes (`anchor.list`, 255 escaped control characters). `tree.resolve` at its cap is 2,093,544 bytes. Alias tokens hold a row and an offset, never a name. |
| R3 | Closed | 205, 215-217. The comparison covers one view, on `n` to `n + 1`, with `reset = false`. Abbreviation, same-transaction eviction and a gap are tested apart. N1's heads rule matches S1 §4, `live_heads` and the merge in `cache.rs`. F5 is a wording problem in the comparison. |
| R4 | Closed | 185, 258, 354. Status, detail, missing and resend all use the original creating key, with one fresh connection per key and no fallback to the host key. Several keys work, because S2 §1.2 allows one bind per connection. A lost key stops that recovery only. |
| R5 | Closed for the old case; F1 has a variant that still gets through | 105, 344, 389. The inheritance check covers inheritable deny entries and runs before `bind`, and the negative control now omits the umask step under 0777. The committed probe reproduces the failure on both systems. |
| R6 | Closed | 115-130. I enumerated child state × last report × endpoint answer × deadline × backoff. Every combination matches a rule, and no path spawns after the deadline. A death after `opening` or `ready` is now counted. F4 lists edge cases. |
| R7 | Closed | 213, 293, 350. N9 equals `Store::identity_author` and P4b's rule. B5 requires a grant's `authors` to be non-empty, so "no actor" cannot arise from a live grant. Grants and revocations are matched by ID over all pages at one version, so a split across pages changes nothing. O8 lists the P4b amendment. |
| R8 | Closed | 68-79, 351. Empty refs cost a slot, container storage is charged, and resumes are limited. Two accounting rules need repair: F2 and F3. |
| R9 | Closed | 325, 348. The malformed bytes go through a complete upload and fail at `write.finish` before the digest comparison. That agrees with S2 §4.3 (decode before digest), S2 §1.5 row 1 and P5-0's "decode error (row 1, P6's)". |
| R10 | Closed | 239, 352. Form, then width, then part count, with the encoded count checked at finish. 16,777,189 gives no integer `k`. 16,777,220 gives `k` = 524,288 in 65 parts and answers `FrontierTooWide`. Consistent with S2 §5.6. |
| R11 | Closed | 316, 345-347, 381-384. The acceptance tool runs a planned row only with `--row`, keeps artifacts per SHA and OS, and refuses a planned row in a closed item. P6 is not in `closed`, so later parts and P7 are not blocked. |
| Closing suggestion | Closed | 268-270, 353. Only width gives `unavailable`. A damaged required ops page gives `StoreCorrupt` and no receipt, even when status succeeded from inline pages. |

## 2. Findings

### F1. SHOULD_FIX: the runtime-directory rule can refuse the host's own directory for ever, has no code, comes late, and misses one deny case

**Where:** 98, 105, 136-148, 323, 344, 411.

**Observed:**
- The spec never says who creates `~/.deve/run`.
- A new directory inherits such entries from its parent. On this Mac, `mkdir -m 700` with umask 077 under a parent carrying `file_inherit,directory_inherit` gave a child with the same two flags. On Linux v6.12, `posix_acl_create` returns the parent's default ACL for a directory ([`posix_acl.c` 669-672](https://github.com/torvalds/linux/blob/v6.12/fs/posix_acl.c#L669-L672)), and `ext4_init_acl` stores it as the new directory's default ([`ext4/acl.c` 288-291](https://github.com/torvalds/linux/blob/v6.12/fs/ext4/acl.c#L288-L291)).
- The existing `Directory` check can accept these entries. `apps/deve/src/acl.rs` ignores inheritance flags and skips deny entries on macOS, and reads only the access ACL on Linux.
- Line 148 says the pipe's codes are S2 §8's for a host's start. None of those seven fits, and O5 adds only `DeviceKeyUnavailable` and `DerivedMissing`.
- On macOS a **non-inheritable** deny entry passes the rule. With `deny delete_child` on the directory, my probe could bind. After the listener closed, connect gave `ECONNREFUSED` and `unlink` gave "Permission denied".

**Trace 1 (derived):** the user's home on macOS has an inheritable deny entry. This is not the default; this Mac's home has only `everyone deny delete`, without inheritance flags.
1. `init` creates `~/.deve` through `open_or_create_private`, and it is accepted.
2. The host creates `run`, which inherits the entry.
3. State 3 creates or repairs the store. State 4 opens the log inside `run`.
4. State 5 checks the ACL and refuses. No listed code fits.
5. Every later start does the same. Deleting `run` does not help, because it inherits again.

**Trace 2 (bind and unlink run, the host's part derived):** `run` has a plain `deny delete_child`. The host binds and is killed. Every later start finds a refused socket that it cannot unlink.

**Impact:** both fail closed, so nothing is unsafe. But that user cannot start a host and gets no defined reason, and `cli_runtime_acl` cannot name what it expects. The missing code is not new: in r2 the owner, mode, length and foreign-endpoint refusals already had none. r3 adds another and a row that depends on it. Part 0 can still settle it before any code, which is why this is not a blocker.

**Repair:**
- Say that the host creates the directory. Then choose one rule: clear inherited entries through the descriptor when this process created it, or refuse.
- Refuse **any** extended ACL entry on the directory. That is simpler than listing cases, and covers trace 2.
- Add one code for a refused runtime directory or endpoint to O5. Its detail gives the path, the reason and the remedy (`setfacl -b`, `chmod -N` or `--runtime-dir`).
- Check the directory before state 3, and at the latest before the log is opened.
- Add the inherited-parent case to `cli_runtime_acl`. The committed probe's README lists it as untested.

### F2. SHOULD_FIX: "charge before allocation" cannot hold for sets the engine computes

**Where:** 77, against 72, 73, 92-94 and 268. This is a conflict inside the text; O10's decision stands.

| Pool | Size known before allocation? |
|---|---|
| Connections, calls in flight | Yes, fixed reservation |
| Assemblies, registered frontiers | Yes, from the declared total |
| Subscriptions, credit windows | Yes, from the request |
| Client staging | Yes, as each part arrives |
| Versions issued by a read, next bases | **No** |
| `request.missing` lists | **No**, built at the trial's fixpoint |

**Trace (derived):** a `doc.edit` of 10⁶ splices at a base of one head, which P5 requires to commit.
1. The only upper bound known beforehand is the base plus the ops, about 10⁶ heads.
2. That exceeds a budget sized for "one set of 524,287 heads and one wider set", if the wider set is below that bound.
3. Following 77, the host cannot reserve it and answers `unavailable`.
4. The real next base is a few heads, because the splices form a chain. So the answer breaks 268, "only when the set is too wide to hold".

Building the set first satisfies 268, which also needs the finished count, but breaks 77. `Reader::next_base` (`crates/deve-core/src/read.rs` 819-848) does build it first. Promise 2 covers only "a settlement or a view's update" (94), so a read that builds a wide version (N6) falls under neither promise.

**Impact:** an implementer must break one of the two sentences, and a reviewer of parts 4 and 6 cannot judge compliance.

**Repair:** for computed sets, charge before the cache **keeps** the set, and build at most one at a time on the engine thread. Add "or a read's version" to promise 2, so part 9 measures it.

### F3. NICE_TO_HAVE: two new sentences disagree on when a connection's reservation ends

**Where:** 68 ("Each reserves its worst case before upgrade through codec drop") against 77 ("Keep charges until the last owner drops them, including queued writes after disconnect"). Also 79.

By 79 a single write lives inside its connection's reservation, and by 68 that reservation ends with the codec. Line 77 keeps the charge, but no line says which pool then holds it. If an implementer follows 68 alone, a client can repeat "connect, send a 2 MiB write, disconnect" behind one long settlement, and each round leaves an uncharged write in the queue. No limits test (351) disconnects with a write queued.

**Repair:** change 68 to "until the codec and every call it admitted are dropped". Add that loop as a test, and expect 503 once the reservations are used up.

### F4. NICE_TO_HAVE: edges of the start table

**Where:** 119-130.

- **503 after an earlier `StoreLocked`.** A CLI loses the race and remembers `StoreLocked`. The winner is at its connection limit and answers 503 until the deadline. The report is `StoreLocked`, though a healthy host is serving this endpoint. With no earlier lock, the report is a start timeout that omits the 503. *Repair:* a 503 as the last answer at the deadline reports "host at its connection limit".
- **"If unanswered" (129)** does not say whether a 503 is an answer. If it is not, a second unexpected exit reports death while another host is alive. *Repair:* a 503 counts as an answer and clears the exit count.
- **Other connect errors.** Step 3 lists when to spawn, but the last row says "Otherwise spawn one child". On Linux a full backlog gives `EAGAIN` on a non-blocking connect ([`af_unix.c` 1609-1612](https://github.com/torvalds/linux/blob/v6.12/net/unix/af_unix.c#L1609-L1612)), which step 3 does not list. The result is harmless, since the child exits with `StoreLocked`, but the two rules differ. *Repair:* make the last row refer to step 3's conditions.
- A start timeout and a host death have no stable code either. They could be added together with F1's.

### F5. NICE_TO_HAVE: N5's comparison does not say how to tell a paging split from the kernel's own

**Where:** 216, "reversing only splits introduced by paging".

`crates/deve-crdt/src/text/egwalker/reporting.rs` 12-14 says runs are not guaranteed maximal: one callback can continue the previous one. P5-3's signed test therefore compares fragmented cases after normalizing both sides to maximal runs (`2-p5.md` 152).

**Trace (derived):** an event holds two callbacks for one op, offsets 0..3 and 3..6, at adjacent positions. A page ends between them. From the changes alone this looks like a paging split, so a simple reassembler joins them, and the comparison fails on correct code. A reassembler that reads the page position can tell the two apart, but the spec does not ask for that.

**Repair:** normalize both sides to maximal runs of one op with consecutive offsets and adjacent positions, then compare.

### F6. NICE_TO_HAVE: most source anchors in the ACL rule point at unrelated lines

**Where:** 105-107. The source supports the claims, but the cited lines do not show them.

| Cited | What is there | Where the claim is shown |
|---|---|---|
| Linux v6.12 `af_unix.c` 1189-1219 | `unix_autobind` | [1254-1289](https://github.com/torvalds/linux/blob/v6.12/net/unix/af_unix.c#L1254-L1289), umask at 1258 |
| Linux v6.12 `ext4/acl.c` 264-269 | end of the set-ACL path | [from 278](https://github.com/torvalds/linux/blob/v6.12/fs/ext4/acl.c#L278), `ext4_init_acl` |
| Linux v6.12 `posix_acl.c` 438-440 | the permission check | [464-466](https://github.com/torvalds/linux/blob/v6.12/fs/posix_acl.c#L464-L466), in `posix_acl_create_masq` |
| Libc `acl.h` 117-121 | entry-iteration constants | [129-132](https://github.com/apple-oss-distributions/Libc/blob/main/include/sys/acl.h#L129-L132) |
| XNU `uipc_usrreq.c` 1158-1177 | argument checks in bind | [1214-1231](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/uipc_usrreq.c#L1214-L1231), umask at 1216 |
| XNU `uipc_usrreq.c` 1282-1294 | comment and signature of `unp_connect` | [1345](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/uipc_usrreq.c#L1345) (write check), 1404 (listener check) |
| XNU `kern_authorization.c` 846-865 | entry counting | [896-905](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_authorization.c#L896-L905) |
| XNU `vfs_subr.c` 7685-7703 | mount lookup | near [8158](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/vfs/vfs_subr.c#L8158), the call to `kauth_acl_inherit` |

The Apple links follow `main`, so they will move again. I read XNU `main` at `f6217f891ac0`.

**Repair:** correct the ranges and pin the Apple links to a tag or commit, or cite the committed probe and drop the links.

### F7. NICE_TO_HAVE: two start tests need a child the product CLI cannot supply

**Where:** 323, 338-340, 344.

`cli_start_after_exit` needs a child that dies at three chosen points. The retry case in `ipc_one_database_two_paths` needs one that stays in `opening`. The product binary has no fault flag, and neither row is in the "Product processes" list. The spec gives no way to stop the real binary between `ready` and `hello`.

**Repair:** say that the launcher takes its child command and its clock from the caller, that these tests pass their own child, and that `cli_spawn_race` covers the real binary.

### F8. NICE_TO_HAVE: "the owner's one `sudo` run" holds only if the first candidate passes

**Where:** 347, 414, against D64, which 414 applies in full.

D64 needs fresh evidence on the candidate's SHA, so each new candidate needs another `sudo` run. The root client is also started by hand, while the matrix command has the tool's 600-second limit.

**Repair:** write "once per candidate", and have the root client wait for the listener's path with a stated limit.

### F9. NICE_TO_HAVE: three small gaps in recovery and H16

- **186:** after a restore in place, `request.detail` can find a different receipt, which S2 §1.5 answers with `PageCursorInvalid{ReceiptChanged}`. The recovery list names only `WaitingExpired`. *Repair:* on `ReceiptChanged`, discard the old pages and ask for status again.
- **186:** a `waiting` write with missing pages outstanding matches both "resend" and "continue outstanding pages". Both are safe. *Repair:* say which comes first.
- **348:** H16 lists unsupported method versions but not an unknown method **name** inside a binary command. S2 has `MethodNotFound` (`-32601`) as its own code, and H16 expects `-32602`. *Repair:* state the class once.

## 3. Checked and found sound

- **Fatal sequence (174-182).** Connections drain independently against one deadline. A half-sent message is finished first or dropped with the transport. A refused queued write is still treated as unresolved, so a resend of an already committed write is not misjudged.
- **A full write buffer (178).** In tungstenite 0.30.0, `close()` changes the state before it buffers the frame (`protocol/mod.rs` 597-607). If the buffer is full it returns `WriteBufferFull`, and a second call only flushes, so that Close is lost despite the documented guarantee. The spec's order avoids this, because the answers are flushed before the Close. Keep that order: it matters.
- **Alias paging.** The fingerprint covers the whole table, so a row number and an offset are enough. N7 checks both against the store.
- **`At` in all four forms.** A page token with `tip` or `anchor(A)` is refused, so an old page never joins a new tip. An expired ref leads to registration up to 524,287 heads, or a restart.
- **N1 at both cuts,** for `MAIN` and a proposal. A valid position below the tip always has a full next row, because an abbreviated row moves the eviction boundary to itself.
- **`frontier.begin` and `finish`** against S2 §5.6, including that `RequestTooLarge` is unreachable.
- **Row accounting.** 5 + 9 + 9 + 8 + 13 + 11 + 13 + 10 + 4 = 82, with none missing or repeated. The 44 new row names do not collide with `flows.toml`.
- **The sign-off list.** The items marked changed in r3 are the five named at 403.
- **[`poll_close`](https://docs.rs/tokio-tungstenite/0.30.0/src/tokio_tungstenite/lib.rs.html#388-407)** is cited at the right lines and can stay pending, as 178 says.
- **Removed sentences.** I found no lost rule.

## 4. Not checked

- No cargo build or test was run, as instructed. No host exists, so every trace against the host is derived.
- Linux directory inheritance was read from source, not run. File systems other than ext4 were not considered.
- The 4 KiB allowance was computed from the spec's field list with my own spelling of the parameters. Part 0's wire examples still have to confirm it.
- `tokio-tungstenite` 0.30.0 was read only at the cited lines on docs.rs. `unix(7)` was not re-read; the committed probe shows the `EACCES` result directly.
- Whether hot and cold replicas ever split runs differently (F5) was not tested.
- `2-p2b.md`, `2-p2d.md` and `2-p2e.md` were read only where the increment touches them (recovery, C30, the page read).
- Parts of the spec outside the increment were read for context, not reviewed again.

## 5. Verdict

**PASS / no blocker.** R1 to R11 and the closing suggestion are closed. I recommend fixing F1 and F2 before sign-off: F1 needs a new code in O5, and F2 leaves two sentences that cannot both be followed.
