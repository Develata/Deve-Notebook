# Phase 4, work item MCP: agents read and write through `deve mcp`

- **Status:** accepted (D150). See [decisions](#decisions-d150) and [execution evidence](4.md#mcp-evidence). Uses P7 part 6 (`deve grant`, `deve revoke`).
- **Goal:** Claude Code, Codex and other MCP clients read and write notes through a repository's host, and every write names its agent.

## Tools

`deve mcp --store DIR --agent NAME [--branch-id HEX32]` speaks MCP over stdio and `deve.v1` to the host, starting one as the CLI does. It works on `main` unless the flag is given; it takes no alias, which can be re-pointed between runs. Each tool is one catalog command (S2 §6), after at most a path resolution.

| Tool | Arguments | Method | Returns |
|---|---|---|---|
| `list` | `path` or `id` (default `/`), `cursor?` | `tree.resolve`, `tree.list` | `{name, kind, id}` per child, `version`, `cursor?` |
| `read` | `path` or `id`, `version?`, `line?`, `cursor?`, `limit?` | `tree.resolve`, `view.get` | `id`, `version`, a page of text, `cursor?` |
| `find` | `path` or `id`, `text`, `line?`, `limit?` | `tree.resolve`, `view.get` | `id`, `version`, `stage`, `places` |
| `edit` | `path` or `id`, `version`, `edits: [{old, new, line?}]` | `doc.edit`, splices | outcome |
| `write` | `path` or `id`, `version`, `text` | `doc.edit`, whole | outcome |
| `create` | `path`, or `parent` ID and `name`; `kind: document \| directory`; `version` | `doc.create`, `dir.create` | outcome, new `id` |
| `move` | `path` or `id`, `version`, one of `to_path`, `to_id`, `name` | `tree.move`, `tree.rename` | outcome |
| `delete` | `path` or `id`, `version` | `tree.delete` (to the trash) | outcome |
| `undo` | `intent`, `version` | `undo.intent`, own author only | outcome |

Repository-wide search, history, restore, redo, anchors, proposals and their review remain outside this interface.

The adapter maps nine tools by hand (invariant 8, D43). Dispatch is exhaustive, and a parity test holds each tool's fields to its command's. The pure search lives in `deve_model::places`.

- **Which `version`.** `edit` and `write` take one from `read`, `find`, or from a `create`, `edit` or `write` of that document. `create`, `move` and `delete` take one that holds the node, `undo` one that holds the write.
- **Paths** follow S2 §7's `--path` form. With a `version` they are resolved there. `read` at the newest version does P7's recheck (resolve, take the document's version, resolve again, start over if the tree moved). On `AmbiguousPath` the agent picks an ID.
- **`version`** is a Frontier in the CLI's form `heads:ID,…`. One of more than 64 heads is held in the server as `held:HEX32`, the first 16 bytes of the SHA-256 of its sorted heads, so a name never means another version. After a restart of `deve mcp` it is `FrontierRefExpired`, and a write made with it whose answer was lost can be checked only by `read`.
- **`edit`** finds each nonempty `old` literally in the whole text at `version` (CRLF and BOM stay). Count overlaps (`aa` is twice in `aaa`). No match gives `OldTextNotFound`. A single match needs no hint. With several, exactly one must **start** on the supplied `line`, even for multiline text. A missing line or zero or several starts on it gives `OldTextNotUnique`. Each line number must be positive. Edits may touch but overlap gives `EditsOverlap`. The nonempty list becomes ascending scalar splices. The line never enters a request. An empty document takes `write`.
- **No tool sets `merge`.**

### Places in one text

`find` uses the same tip recheck as `read`. A place has just a row and column, both from 1. LF starts another row. Each Unicode scalar, including CR, advances one column within a row. Each result gives `row`, `column`, exclusive `end_row` and `end_column`, and `text` from the starting line (up to 200 scalars around the start, excluding LF). Only the whole answer carries the version.

Search up to 16 MiB of UTF-8 (`CapacityExceeded` above it) for 1–256 query scalars. Return at most `limit` hits (1–64, default 16). A line hint must be positive. Invalid bounds give `InvalidParams`. Use the first nonempty stage, allowing overlaps.

1. `exact` compares verbatim.
2. `folded` maps each scalar to lowercase then uppercase and each run of Unicode whitespace to one space. Match whole expansions only. Positions still cover the original characters.
3. `near` allows at most ⌊m/4⌋ insertions, deletions or substitutions of original scalars for m query scalars. Take the least cost at each start. Break ties there by length closest to m, then shorter. Rank by cost, then absolute distance from `line` if supplied, then document order. The latter two rules apply at all stages.

On a miss return `stage: "none"` and `places: []`. The first two scans use KMP. The last uses [Myers (1999)](https://doi.org/10.1145/316542.316550) backwards over n scalars, O(n ⌈m/64⌉) word operations after mask construction. Only the bounded best starts need a forward scan of at most m + ⌊m/4⌋ scalars each. No index or alignment matrix is kept.

### What the agent gets back

Results are `structuredContent`, repeated as text. A refusal has `isError: true` and the wire's complete `code` (such as `NodeChanged:name`), unchanged (A4).

A commit returns `intent`, `request_id`, the receipt's `already_achieved` or `visible_changed`, and `version`, the next base, unless the host says `unavailable`. **None of these says what the text is now:** `already_achieved` means no op was needed, and the next base can lack others' work or bring in unseen edits. `read` to know.

**A recorded refusal stays** for that identical call, even when its cause goes (`SigningRefused` excepted, below). If a fresh `read` or `list` gives the same version and the cause stands, stop and tell the owner.

| Code | The agent's next step |
|---|---|
| `BaseConflict`, with the current version and each hunk's reason, range and up to 200 characters of base text (large details via `request.detail`) | `read` and redo |
| `UnknownBase`, `NodeNotInBase` | `read` or `list` again |
| `TargetTrashed`, `TargetUnplaced`, `NodeChanged:*`, `NodeNotPlaced:*`, `NotADirectoryTarget:*`, `DescendantsChanged`, `NameExists`, `WouldCreateCycle` | `list` again and decide; restoring a trashed node is the owner's |
| `EmptyUndo` (also for a write that was `already_achieved`) | Nothing to undo |
| `TooManyChanges` (over 10,000 ops), `RequestTooLarge` (over 16 MiB) | Send independent edits in several calls, each on the last version. A whole `write` over a limit cannot be sent; never split it, since each replaces everything |
| `CapacityExceeded`, `BaseNotRepresentable`, `SigningRefused:*`, `AuthorNotBound`, `SignRefused`, `DeviceKeyUnavailable`, `StoreCorrupt` (after one reconnection) | Stop and tell the owner |
| `unsettled`, with `request_id`: no answer, `ClockUnavailable`, an unknown store outcome | Make the same call again |

## Who the agent is

**One agent is one Ed25519 key and one actor of kind agent.**

1. `deve agent create NAME` (new) makes the key in `<device-dir>/agents/NAME/` (0700, 0600, the device key's format) and prints the public key. `NAME` is `[a-z0-9-]{1,32}`.
2. The owner grants it:
   `deve grant --root FILE --device KEY --author new:agent:NAME --caps text,tree,undo_own --proposals none --lease 7776000 --label NAME`
   That is 90 days from now, as its help says. The CLI signs the moment at which the lease ends, now plus these seconds (D46).
3. `deve mcp` proves the key with `session.bind`, and stops if it is the host's own key.
4. **New host rule.** A bound key other than the host's has an author only if the host holds it under `agents/` and the key's default author (S2 §1.2) is **of kind agent in every grant of the ledger that names that actor,** to any key, revoked or not. The host applies this at the bind and again before each write, at the writer's cut (`AuthorNotBound`), by a scan of all grants (no new table). It signs the session's commands with that key, their creating key. Alias commands stay with the host key's session (`CommandNeedsHostSession`).

- **Revoking:** `deve revoke grant ID --root FILE` or `deve revoke device KEY --root FILE`. The next write is judged against it (S2 §2.6). To renew a lease, or to rotate to a new key and revoke the old one, grant the same actor ID (`ACTOR:agent:NAME`); `new` would add a second author.
- **Two agents** have two names, keys, actors and request-ID spaces. A grant does not restrict reads.

**Can an agent write as a person?** Not through MCP. But any process of the same OS user gets the person's session without reading a key (S2 §1.2), so an agent with a shell can run `deve` as the person. This is attribution, not a boundary.

**Compatibility.** No message changes shape, but today's client rejects an author for another key in `session.bind`'s answer, so the client change ships first or together. Against an older host `deve mcp` says to restart it.

## Where writes land

**Recommended: `main` in this version.**

- Op v1 and the wire take proposal branches in grants, commands and reads.
- **Rules version 1 cannot bring proposal content onto `main`** (`1b-b5.md`, D33). There is no merge, whole or partial.
- The wire has no method that lists open proposals or compares one with `main`.

So nobody could accept a proposal. **The review before landing that ADR 0018 asks for is not in this version.** Review comes afterwards: `deve history` names the author of each text op, and `deve undo INTENT --author ACTOR` takes one write back (the first grant has `undo_any`). **Tree changes are in no history.** A deletion is restored from the trash (`deve tree restore`); a move or rename is undone only with the `intent` the agent was given, or by hand; and undoing a `create` can hide what others have put inside.

`--branch-id` serves a `--no-main --proposals ID` grant; a person can read that proposal, not merge it. Proposals by default need the rules version of D96 (`adoption.md`), its engine, and wire methods to list, adopt and decline.

## Retries, disconnects and restarts

- **A write call determines its request,** though a client or model may repeat it. Paths are resolved at its `version`, so it gives the same command **while the repository instance, the agent's key and actor, the branch and the request encoding stay the same.**
- **The IDs are derived.** With `R` the canonical request of S2 §1.4, its own intent zeroed, `intent` is the first 16 bytes of `SHA-256("deve-notebook.mcp-intent\0" ‖ creating key ‖ R)`, and `request_id` those of `SHA-256("deve-notebook.mcp-request\0" ‖ n ‖ R)`, where `n` is a big-endian `u32` from 0.
- **An identical call is then the same request,** also after a restart of `deve mcp` or of the host, and gets the recorded receipt (S2 §1.5).
- **After a key rotation, a change of actor or an upgrade** it is a new request and can write twice. An unanswered call is then checked by `read`, not resent; the guide says to change these while no write waits.
- **After a new grant.** `SigningRefused` is recorded, and a grant changes no `version`. So the server asks `request.status` and sends with the first `n` whose record is not `SigningRefused:*` for that ID and digest; `unknown`, a conflict or a signer's failure never advances `n`. At 32 it returns the last refusal. After such a refusal, or `AuthorNotBound`, it closes the connection, so the next call binds afresh.
- **Inside one call** the server follows P6's recovery: reconnect, ask `request.status` under the same key, resend the same bytes, at most three times and within `--deadline-ms` (default 30,000). Then `unsettled`.
- **To ask what happened, make the same call again;** one that never arrived is performed then. To repeat a change on purpose, `read` first: the old version returns the old receipt, even after an undo.
- **No journal, no rejected record, no draft:** the agent holds its content.
- **`notifications/cancelled`:** no response; the write may still commit.

## Paging and memory

- **A page** of `read` is whole lines up to `limit`, 1 to 64 KiB, by default 16 KiB: about 5,500 tokens of Chinese (an estimate), under the 10,000 at which Claude Code warns ([docs](https://code.claude.com/docs/en/mcp)). A longer line is split between scalars. A `cursor` is bound to its query and version. `list` passes the host's pages on.
- **Over one message,** `read` collects `view.get`'s pages, and a command that fits 16 MiB goes through `write.begin`.
- **The cache** keeps the last texts read, 32 MiB in all; an evicted version is read again.
- **Input.** A message is at most 20 MiB. Standard input is always read, to see cancellations; one call runs; 8 calls and 20 MiB may wait, more get a JSON-RPC error.
- **The queue** charges the original message without LF. Copy the arguments once, including the outer tag for a change in the same buffer. Keep whitespace, escapes and duplicate fields verbatim. Decode only when the job runs and release that buffer before host IO. Unknown tools and non-object arguments still wait their turn and can be cancelled. The RPC tests check the charge and error position. In `a_cancelled_write_stays_cancelled_when_the_id_is_reused`, use both protocol versions. Hold a real read open, queue two writes under the same ID with a cancellation and two invalid calls in between, check the order of results and JSON-RPC errors and reopen the store to count the writes.
- **Queue cost.** On macOS arm64 with Rust 1.97.0 in release, compare 16 alternating pairs per input, one write plus a full readback. Median MCP process peak fell from 15.96 to 12.83 MB for 3 MiB of ASCII and from 43.81 to 34.45 MB for 9 MiB of Chinese text. For 3 MiB of Chinese text sent with JSON escapes it stayed at 24.99 MB. For 32 successive writes near 64 KiB and one readback it rose from 3.93 to 4.00 MB. No consistent change in latency.
- **The host connection** opens at the first call and closes after 10 s idle. It holds one of 12 places and about 26 MB of the host's reservation (`2-p6.md`, part 4).
- **The process** holds that, `held:` names (1 MiB, oldest dropped) and the document in hand. Its peak is measured at acceptance (D68); D104's 512 MB is the host's.

## Dependency

| | `rmcp` 3.17.0, the official Rust SDK | A server of our own |
|---|---|---|
| Spec | 2026-07-28 and 2025-11-25 | Both, by hand |
| Toolchain | `rust-version` 1.88; ours is 1.97 | — |
| New crates | With `server` and `transport-io`, at least `tracing`, `tokio-util`, `schemars`, `jiff`, `uuid`, `pastey`, `percent-encoding` and two Unicode tables | None |
| Upkeep | 3.13 to 3.17 came within about two weeks | We follow the spec |
| Code | Handlers | About 400–600 lines on `serde_json` (estimate) |

`deve.v1`'s JSON-RPC code cannot be reused (string IDs only, unknown fields refused, S2 §4). Size is unmeasured.

**Recommended: our own,** for `initialize`, `server/discover`, `ping`, `tools/list`, `tools/call` and the two notifications, serving both eras, since not all clients have moved to 2026-07-28. `rmcp` only as the protocol test's client, to check our reading of the spec.

## Acceptance rows

The `MCP` rows in `flows.toml` and `row-ids.txt` are required on the `mcp` surface in the `linux+macos` lane. Each uses a real `deve mcp` child process and its sentence here as `quote`.

| ID | Outcome |
|---|---|
| `mcp_read_edit_conflict_redo` | An agent reads and edits a note, a person edits the same words through the CLI, the agent's edit on its old version gets BaseConflict, the redo on a new read commits, and after a restart of the server and the host the text reads back with each change under its author. |
| `mcp_repeated_call_once` | Each write tool, on its own target, loses its reply and is called again, twice at once and after a killed server and a restarted host, with one set of ops and one receipt each. |
| `mcp_retry_after_new_grant` | A write refused for an expired lease commits, once, when the identical call follows a new grant. |
| `mcp_agent_author` | A granted agent writes as its agent; the host's key, a key the host does not hold and an actor that any grant names as a person get no author; a revocation or a person grant that lands before a queued write refuses it; a rotated key writes under the same actor; alias commands are refused; the person's CLI keeps its author. |
| `mcp_wide_version` | A note with 65 heads is read and written through `held:`, and after a restart of `deve mcp` the name is FrontierRefExpired. |
| `mcp_codes_match_cli` | BaseConflict, UnknownBase, TooManyChanges, NameExists and SigningRefused carry the same code through MCP as through the CLI. |
| `mcp_both_lifecycles` | A client that opens with initialize and one that opens with server/discover both list and call the nine tools, and standard output holds only MCP messages. |
| `mcp_find` | An agent finds a passage by path or ID at the current version and sees the matching stage, original coordinates and a bounded excerpt. |
| `mcp_edit_line` | An agent selects repeated old text by its starting line, gets a refusal if still ambiguous and reads back only the selected changes after reconnecting. |
| `mcp_read_pages` | A 3 MiB note read page by page equals the note at that version while a person goes on editing it. |

Negative controls: random request IDs (the second row fails), `n` never advanced (the third), the kind read from one grant only (the fourth).

## Parts, in order

1. **Agent keys:** `deve agent create`; key lookup, author rule and a signer per session in host and `deve-core`; the bound author carried through `deve-protocol`; errata. Engine writes: differential tests and the cross-model review.
2. **The server:** both lifecycles, `list`, `read`.
3. **The write tools:** derived IDs with frozen vectors, refusals.
4. **Rows and the guide** for agents (`docs/guide/agents.md`, with the setup commands), ADR 0018's skill document.

**Errata to signed text:**

- `2-s2.md`: §1.1 (who signs a command; request IDs drawn at random), §1.2 and §1.3 (a bound key with an author), §1.4 (two tags), §1.7 rules 1–3 (derived IDs, nothing kept past the call), §1.8 (only the host key's session sends a command), §2 (each rejected command keeps its draft: this client keeps none), §2.6 (the grantee is the session's key), §8 (three codes).
- `2-p6.md`: the client's recovery keeps the bytes only while the call runs; D69's sentence that a session bound to another key has no author.
- `2-p6-wire.md`: `session.bind` (`author` for an agent's key).

## Decisions (D150)

1. **Do agents write to `main` in this version?**
   *Decision:* yes. *Cost:* departs from L2 and ADR 0018: agent text lands unreviewed, and tree changes show in no history. *Alternative:* ship MCP only after the adoption rules version.
2. **May the host hold agent keys and sign with them?**
   *Decision:* yes. *Cost:* the errata above, and changes in the engine, the protocol client and what `session.bind` answers. *Alternative:* grant the host key the agent authors, with a new wire call to pick one and a default-author rule that skips agents.
3. **Is attribution enough, without a boundary against a local process?**
   *Decision:* yes for this version. *Cost:* an agent with a shell can write as you without any key. *Alternative:* isolate agents and give them Phase 5's HTTP MCP, waiting for Phase 5.
4. **May the adapter derive request IDs and keep no journal?**
   *Decision:* yes, as D126 (5) lets the editor keep a request in memory only. *Cost:* errata to S2 §1.7; repeating on an old version returns the old receipt; after a key rotation, actor change or upgrade a repeat can write twice. *Alternative:* the CLI's journal, one per agent: the signed rules stay, but each write costs fsyncs, and a repeat after a settled, lost answer is a new request.
5. **Our own protocol code, or `rmcp`?**
   *Decision:* our own, `rmcp` in tests only. *Cost:* we follow spec revisions by hand, and `rmcp`'s crates still enter `Cargo.lock`. *Alternative:* `rmcp`, with its crates and its release pace.

## What the build settled

- Step 1. Creating the same name reopens its key. A missing, insecure or unreadable candidate grants no authority.
- Step 1. At bind and at the writer's cut, the host logs directory, name and key errors once per entry and cause in the current log. A readable key that simply differs gives no error. A new log or rollover clears that set. P6 excludes names, paths and key material. The [agent guide](../guide/agents.md#connect) explains how to match an ID to an entry. Lookup still stops at the first matching key. A failure does not change the reply or block a later candidate.
- Step 1. A journal command stranded by a host key change is refused locally, even if the host could now bind that key as an agent.
- Step 1. The host key keeps its own session even if copied under an agent name. MCP refuses that key.
- Step 1. For `mcp_agent_author`, the command test compares 24 seeded histories of 24 writes each with the grants as issued. It checks fresh binds and delayed writes across changes to the key set, mixed author kinds, multiple grants, revocations and exact lease boundaries. Either author in a sorted pair must sometimes be the only reason a bind loses its author. It checks the chosen grant on a commit and distinguishes a recorded signing refusal from a session refusal that leaves no receipt.
- Step 2. Accept the CLI store options and pin the agent key across reconnects. Never follow an alias.
- Step 2. List children as documents or directories. A read by ID can give empty text for a missing node or a directory.
- Step 2. Lines start at one. The limit counts KiB. Repeat the query with a checksummed cursor holding the version and offset. Reject a conflicting version.
- Step 2. Retry a moving tree at most 32 times. Count input before JSON expansion and without LF. Skip cancelled waiting work and suppress its reply.
- Step 2. Bound text metadata to 4,096 entries. Charge 16 bytes per held name and 32 per sorted head. Evict oldest first. Refuse one oversized set with `BaseNotRepresentable`.
- Step 2. A single tool borrows the cached text until it has made the reply or the splices. Release old entries before boxing the buffer, discarding spare capacity. An empty text or one above 32 MiB stays in the caller's string and displaces nothing. An over-limit `find` cannot promote an existing entry. Check both limits, recency and buffer reuse in the cache tests, and read the pinned version through a concurrent edit in `three_mib_while_the_owner_edits`.
- Step 2. A broken output pipe ends the worker without waiting for input EOF. A failed tool call drops its host connection.
- Step 3. Reject explicit null, empty edit lists and empty old strings. A move destination names a directory.
- Step 3. Use the existing `memchr` package directly in the Unix CLI. The LF iterator borrows the note and one finder borrows each literal for the local and global searches. Neither needs a heap index. A complete match begins and ends on scalar boundaries even if the byte window does not. Check multibyte overlaps and the LF boundary in `byte_windows_preserve_overlaps_and_exclude_a_start_after_lf`.
- Step 3. Reads and edits share one LF rule. An LF can start a multiline match on the line it ends. One literal start on the hinted line always wins, two prove ambiguity and a miss needs a global search. Match and report errors in input order. Compare every start on small strings.
- Step 3. In `edit_across_lf_retries_by_the_same_scalar_splices`, stop both product processes after an edit across LF. Start them again, reverse the edit order and remove redundant hints. Check the same receipt and version, the exact text and unchanged operations and request rows after reopening the store.
- Step 3. On the first usable hint, collect line numbers strictly below the greatest earlier usable hint. Sort and deduplicate those numbers before reserving ranges. The forward iterator saves a range before passing any such line. A tie can use its current range. This visits line ends only through the highest line needed so far. For k edits and b hints below a previous maximum, the extra work outside line traversal and literal searches is O(k log(b+2)) with O(b) scratch. Nondecreasing hints need no table. Both cases keep O(k) matches. Drop the index before building scalar splices. Match windows and fallback searches can still revisit the whole note per edit.
- Step 3. Recheck the deadline before each edit and after blocks of at most 4096 line starts during location. A single string search, sort or encoding can still run past it.
- Step 3. Only a later call advances past a recorded signing refusal. Keep the same candidate ID across reconnects. Derive the next ID only on advancing. Status lacks the next base, so replay an identical commit even after revocation.
- Step 3. While asking for status, retain the command with its own intent zeroed and the actual digest. Move the heads and splices through preparation. Make a separate command with the derived intent only for sending. If it does not fit a message, move that command into multipart preparation. The byte and identity test covers both edits and targeted undo at candidates 0, 1 and 31.
- Step 3. Preparation and settlement share three reconnects. Recheck the deadline after synchronous preparation, before deriving the first ID. Before an ID exists, timeout gives `DeadlineExceeded`. Afterwards it gives `unsettled` with that ID.
- Step 3. Failure to fetch or hold the next base leaves a commit intact with `unavailable` and the count.
- Step 3. Keep host reasons and zero-width ranges. Count snippet characters as Unicode scalars.
- Step 4. A failed reconnect after a lost send returns `unsettled` with its cause. A terminal `StoreCorrupt` keeps its code and marks the request ID unsettled after a send.
- Step 4. Keep one structured result and its text form for the two kinds of MCP client. Move both into the JSON-RPC reply. Check the ID, error flag, both representations and reuse of the original strings on success and failure for both protocol versions in `tool_replies_move_the_original_tree_and_include_its_text`.
- Step 4. Measure the adapter alone on macOS arm64, Rust 1.97.0 in release. In eight alternating pairs per case, recover lost detail and return 2,048 of 2,101 conflict hunks. Median peak footprint fell from 9.79 to 7.82 MB with short excerpts and from 18.02 to 14.48 MB with 200-scalar excerpts. Median call times changed by less than 2%.
- Step 4. If the base text is unavailable, keep the conflict without excerpts. Show at most 2,048 hunks and report `total_hunks` when truncated.
- Step 4. A session opened before the grant can still give `AuthorNotBound` once. The next call binds again.
- Step 4. Race two clients after a lost answer, a killed adapter and a host restart. Check the stored counts before and after replay.
- Step 4. Use P7's typed relay comparison. A tool cursor, line or limit can control paging locally. The branch, actor, intent and merge choice come from the server.
- Step 4. The owner-driven authority test needs `owner`. The other MCP tests keep their own feature requirements. The `deve` product feature check also runs `cargo check --locked -p deve --tests --no-default-features` once. This checks the test targets without linking a second suite.
