# 0024. Remote client mode for native apps

- Status: Accepted (owner, 2026-11-25, at r8; decision D38)
- Date: 2026-11-20. Revisions:
  - r2 (2026-11-21): after the first GPT-6.2 review; owner decisions on read trust and the outbox (D26).
  - r3 (2026-11-21): after the second review.
  - r4 (2026-11-22): after the third review, with D30 applied.
  - **r5 (2026-11-24): re-scoped to rules v1, after the r4 review** ([record](../research/2026-11-22-adr0024-r4-codex-review.md)). "Changes in r5" is at the end.
  - **r6 (2026-11-24): after the r5 review** ([record](../research/2026-11-24-adr0024-r5-codex-review.md)). "Changes in r6" is at the end.
  - **r7 (2026-11-24): after the r6 delta review** (same record, appended). "Changes in r7" is at the end.
  - **r8 (2026-11-24): after the r7 check** (same record, appended). "Changes in r8" is at the end.
  - **Wording erratum (D56, 2026-12-16):** in decision 3's reconciliation, "committed after" reads "committed, not in the snapshot's closure" (owner item 12 (a) of `docs/work/2-p5.md`). The decision is unchanged.
  - **Amended 2026-12-17 (D58):** iOS and iPadOS join remote mode. The changes: decision 1 (remote mode only on iOS at first, since iOS allows no resident host process; decision 8 does not apply there), decision 2's shared client crate, decision 4's device key (left open), the storage line of decision 6, and the gates (the two-mode rows are scoped to platforms with both modes).
  - **Amended 2026-12-24 (D111):** iOS and iPadOS have both modes from the first version; full mode runs the engine inside the app's process. The changes: decision 1; decision 8 and the rows for platforms with both modes now apply there.
  - **Amended 2026-12-29 (D163):** the outbox of a revoked device is taken only after a new grant, as in sync (D153 (4)). The change: decision 4, "The outbox is kept".
  - **Amended 2026-12-29 ([ADR 0028](0028-deleting-old-history.md), D167):** a host can have deleted a document's old history, under rules v1 too. Where this text says that nothing is reclaimed, read it with that.
- **Scope of r5.** This ADR decides remote mode **under rules v1**: the Op v1 format signed off as `docs/work/1b-b5.md` r9 (D35). Two parts moved out:
  - **Rules v2 (D31; [epochs-v2.md](../work/epochs-v2.md)).** Barriers, the lower bound, seals, late ops and rejoin. Under rules v1 nothing is reclaimed, so no op is ever late and nothing needs a rejoin. The r4 review's blockers 1–3 moved there.
  - **The adoption rules version (D33; [adoption.md](../work/adoption.md)).** `AdoptionReceipt` and partial adoption. The r4 review's blocker 7 moved there.
- **Owner decisions for r5 (D37, 2026-11-24).**
  - r5 completes the rules v1 part and goes for acceptance.
  - **Exit bar:** a review finding blocks only if it breaks one of these guarantees:
    - **device signing and attribution:** the device signs its own ops, with the right author;
    - **the enrolment grant:** its content, and what its approval checked;
    - **revocation:** what it does;
    - **no loss:** nothing that reached the outbox is lost;
    - **one effect per request.**

    Wire bytes, UI and platform detail belong to the Phase 5–8 work items.

## Context

In the current design every native client (desktop, Android) is a full peer. It opens or connects to a local host process (architecture §5), and the host owns:

- the redb ledger and the cold-archive handling;
- the watcher and Markdown projection;
- peer sync.

The owner asked for a light mode (2026-11-19). For someone who only uses the remote server, the native app should load no heavy backend. It should connect to the server with a URL and account credentials, and otherwise behave exactly like the normal native app. The legacy product had a similar setting ("本地后端 / 远端后端", desktop `--remote-url`).

Forces:

- **Memory, disk and battery**, especially on Android. A full peer keeps the hot ledger, an index and a projection directory on the device.
- **Shared endpoints.** Phase 5 adds a client API (WS/HTTP) on `deve serve`, and Phase 7 browser editing uses it too. A native remote client can reuse those endpoints.
- **Signing and authorship.** The device's writes must carry the device's own signature; the server must never sign for it. Signer and author are separate fields (§4), and browser signing is still open (O8).
- **Trust without a ledger.** Text ops are interpreted against their `text_parents` (§4). A full peer checks what it sees by replaying signed history, and keeps its own ops in its own ledger. A client without a ledger sees whatever the server materializes, and keeps a write only until the server acknowledges it.
- **Not every full-mode capability survives without local state.** Offline editing, Markdown files on disk for external editors, and local stdio MCP all need it.

Alternatives considered:

- **A native shell around a WebView** that loads the browser client. Rejected by ADR 0020: native clients are self-drawn.
- **Full mode with a read-only on-disk ledger cache.** It exceeds the "no local ledger" request, and still needs somewhere to keep input that has not reached the server.
- **Server co-signing for native clients** (signer ≠ author). It would trust the server with authorship. It stays an O8 option for browsers only.
- **Verifying every read on the device** by replaying signed history in memory. This is the strongest option. It is deferred (decision 5) because it needs verifiable snapshots, which need a later rules version.

## Decision

1. **Two modes for native apps.**
   - **Full mode** is the current design: a local host, a local ledger, and the device as a peer.
   - **Remote mode** runs no local host for that repository. The app is a client of the host inside `deve serve`.
   - The mode is chosen per repository when connecting. The welcome screen offers both and states the trade-offs.
   - **iOS/iPadOS** (D58, D111) has both modes. In full mode the engine runs inside the app's process, since iOS allows no resident host process, and the app is the host of that repository. What suspension, a kill and a locked device do to an open store is tried on a real iPad first.【开】

2. **One client protocol, two transports.**
   - **Same protocol.**
     - The UI reaches a host only through the client protocol: commands, events and error codes.
     - Local IPC and remote WebSocket are two transports of the same protocol. A4 compares a command under the same permissions on both.
   - **Shared client crate.**
     - The client side lives in one crate shared by desktop, Android and iOS/iPadOS (iOS added by D58). It is `deve-client`, begun in Phase 6a with the editor's adapter (D141).
     - A browser client reuses it only if O2 picks the self-drawn route.
   - **Versions and capabilities** are exchanged at connect. A host refuses an incompatible session before any write.
   - **Authorization per command.** The server authorizes every command. Local-only commands return a stable error code over WS.

3. **Reads, subscriptions and memory.**
   - **Not run on the device:** the redb ledger, the watcher, Markdown projection, peer sync, the archive, and a local CLI/MCP host.
   - **Binding.** A snapshot, a history page and a subscription are each bound to a repository, a branch, a document or query, and a Frontier. A subscription starts from its snapshot's Frontier.
   - **Paging.** Within a fixed Frontier, events follow one stable order. Pages neither skip nor repeat. The order and the cursor encoding belong to the protocol spec.
   - **Resume.** The client resumes from the last event it has applied. It fetches a new snapshot when its state does not match or the cursor is invalid. A cursor never holds back reclamation.
   - **Reconciliation.** A client without a ledger cannot walk a closure. For each outbox entry and a given snapshot and branch, the host therefore answers one of:
     - **included:** the snapshot already contains it;
     - **committed after:** it is committed, but not in the snapshot's closure (wording erratum, D56: a set relation, not a time order; S2's errata after D52, owner item 12 (a));
     - **unknown.**

     The answer is given **per op**, for the snapshot's branch. The editor overlays exactly the ops of the entry that the answer does not show as included, and that are visible on the viewed branch by B5 §B.3. A `MAIN` op is visible on a proposal; a proposal op is not visible on `MAIN`. The resend decision follows the answer for the whole entry.
   - **Overlay after the receipt.**
     - **`committed`.** The receipt can arrive before the snapshot or event that shows its ops. Deleting the entry (decision 6) does not remove the overlay: it stays in memory until the view includes the ops, so text the user just typed never disappears and reappears.
     - **`rejected`.** The ops leave the normal editing view once the rejected record is durable. The rejected record shows their material.
   - **Memory.**
     - Pages, messages, the receive queue and the cache have byte limits.
     - A snapshot has a limit on total decoded size. Only one is assembled at a time.
     - A complete snapshot and its Frontier become visible together. An interrupted one is discarded, and the previous complete state stays.
     - A full receive queue applies backpressure.

4. **Identity, enrolment, grants and revocation** (rules v1).
   - **Device key.** The device generates its own Ed25519 key and signs its own ops, as a full-mode device does.
     - **Desktop:** the OS keychain.
     - **Android:** the Keystore. Native Ed25519 needs KeyMint 2 (Android 13), reported as hardware keystore feature version 200.
     - Older or incapable devices use a seed encrypted by a Keystore-held key, or stay read-only. The fallback and the minimum version are left to the Android device spike.【开】
     - **iOS/iPadOS** (D58): CryptoKit's Secure Enclave API offers no Ed25519 key, and CryptoKit's Ed25519 keys are software keys. A candidate is a Keychain item, possibly wrapped by a Secure Enclave key. Where the key is kept, what a backup and restore do to it, and the minimum system version are left to the iOS device spike.【开】
   - **Signing domains.** Every signature the device key makes is one of these, each under its own domain tag, over bytes the device builds itself. It never signs bytes supplied by the server as they are.
     - **Ops:** `TAG_OP_SIG`, B5 §A.4.
     - **Enrolment requests:** `TAG_ENROL_SIG`, B5 §B.5.
     - **Session proofs:** a message that binds the purpose, the server origin, the `RepoId` and the server's fresh challenge.
     - **Delivery proofs** (below). The message binds the purpose, the server origin, the `RepoId`, the request ID and the digest of the whole request. **It is signed when the entry is written, in the same step as the ops (decision 6), and stored with the entry.** So the device never has to sign anything after it learns of a revocation. The proof carries no server challenge. It names the service the device enrolled with (its origin), and **only that service settles the request** (decision 6, "Who settles a request"). Another host may pass the frozen request and its proof on to that service, but never judges it from its own replica.

     The session- and delivery-proof bytes are fixed by the Phase 5 protocol spec.
   - **Two kinds of session.**
     - An **enrolment session**, authenticated by account and password, can read what the account may read and submit an enrolment request. It cannot write.
     - A **device session** carries writes. Issuing or renewing one requires a session proof.
     - When a session expires, the server stops its pushes. Session expiry is the server's serving decision, never an op-validity rule.
   - **Enrolment request** (outside the op DAG), encoded and digested as in B5 §B.5. It binds the server origin, the account, the `RepoId`, the new key, the requested scope and a one-time challenge, under the new key's own signature.
   - **The grant.** Approval is a root-signed `Grant` (B5 §B.4).
     - Its fields:
       - `grantee` = the device key;
       - `authors` = exactly the actors approved for the account;
       - the branch scope and capabilities;
       - an advisory `lease_term`;
       - `enrolment` = the request digest.
     - Peers validate the grant from the root signature and ledger facts alone. They never ask the server about the challenge.
     - The canonical request and grant pair (G-1) is published, and matches independent encodings: `docs/research/2026-11-24-b5-vectors/`.
     - Until the grant exists, the client is read-only.
   - **Who checks what before the root signs.** The enrolment service runs on the server. The root key is on an owner device, which may be a different machine. A digest proves which request a grant answers, not that the grant matches it, so the checks are split:

     | Check | Performed by | Relies on |
     |---|---|---|
     | The request's signature verifies, and its digest recomputes | the owner device | the request bytes only |
     | `repo` is this repository | the owner device | its own pinned `RepoId` |
     | The raw `server` string in the signed request equals the server's canonical origin. That origin is derived once from the server's public HTTPS URL by the WHATWG URL parser, pinned to the snapshot the Phase 5 protocol spec names. The request's string is compared as given and never re-parsed, so a non-canonical spelling such as `https://127.1` fails (B5 §B.5). | the enrolment service, and the owner device for the server it is connected to | each one's own connection |
     | `account` is the account of the authenticated enrolment session that submitted the request | the enrolment service | its account authentication |
     | The challenge was issued to that session, is accepted only from it, and is consumed once, recorded with this digest | the enrolment service | its challenge store |
     | The account's `ActorId` | the owner device, from the account table, where the owner binds it at account creation (D34) | the server's account table, confirmed by the owner on screen |
     | The device's fingerprint matches the one the device shows | the owner, by eye | the out-of-band comparison |
     | `grantee` = the request's `device_key`; `enrolment` = `Some(digest)`; `authors` = exactly the approved actors | the owner device, which builds the grant | nothing |
     | Scope and capabilities are within the request, unless the owner widens them, and the screen shows the final actor, branches, capabilities and lease | the owner device | nothing |
     | At most one grant is released per digest | the owner device, through the root key's single issuance record (below) | that record, not a ledger view |
     | A device key has one settling service per repository: a later enrolment of the same key through a different origin is refused | the owner device, through the same issuance record | that record |

   - **What the root-key holder takes on the server's word:** the account's authentication, the challenge's freshness and single use, the binding of session to request, and the account's `ActorId`. A dishonest server could put a device under the wrong account. The fingerprint check and the actor shown on the approval screen are the owner's defence. Peers are unaffected: they check only the root-signed grant.
   - **Re-approval.**
     - **One issuance record per repository.** It is kept with the root key, and is durable and serialized. Before a grant leaves the owner device, the decision `(RepoId, digest) → that grant` is recorded there.
       - The record also fixes `(RepoId, device key) → settling origin` at the key's first remote enrolment (decision 6, "Who settles a request").
       - A later enrolment of the same key through another origin is refused. A device that moves to another service enrols a new key.
       - A crash after the decision is recorded but before the grant is sent re-sends the recorded grant.
       - A crash after signing but before the decision is recorded leaves no record of that grant. That grant is never released, and approval proceeds from the record as it is.
       - Restoring the record from a backup older than a released grant cannot prove that the record is complete, so approval pauses. Neither an empty record nor a ledger view is enough to sign again.
       - Every approver that can use the root key works through this one record.
       - When the record's state cannot be confirmed, for example while another approver may have issued, approval pauses.
       - A ledger view is never enough, because it may be missing a grant another approver issued.
     - **Approving a digest that already has a grant** returns that grant.
     - **If that grant was revoked,** the request is spent. The device enrols again with a new request and a new challenge; the old digest is never approved twice.
     - **If two grants for one digest exist anyway** (a broken issuance record), revoking the device still revokes both, because a device revocation covers every grant whose `grantee` is its key (below).
   - **If no device holds the owner key** (all of them were lost or reset), nothing can issue grants. The recovery bundle must first restore the ability to sign with the root key. Where it lives in that case is open.【开】 Root-key rotation and loss recovery are not in rules v1 (D34; `docs/work/1b-b5.md` G6).
   - **Membership** (D30: membership and lease are fields of grants).
     - A remote device may write while one of its grants authorizes the op, under B5 §B.4's steps.
     - When the lease lapses, the owner revokes the grant with reason `LeaseExpired`.
     - Under rules v1 nothing is reclaimed, so a device that stays disconnected holds nothing back. Barriers, lower bounds and rejoin are rules v2 ([epochs-v2.md](../work/epochs-v2.md)).
   - **Revocation** is a ledger op that names one grant.
     - **Revoking a device** means revoking every grant whose `grantee` is its key. One key can hold several grants (for example B5's `g4` and `g5`). The device-management screen revokes them all and says so.
     - The server ends the revoked device's sessions and subscriptions. An honest client that learns of the revocation signs nothing further, and an open composition stays as unsent text.
     - **The outbox is kept.**
       - **The entries wait on the device until the owner gives its key a new grant (D163).** The service that settles an entry takes it only while the key that signed its ops holds a grant that is not revoked, whoever brings the entry. It answers without a receipt, so the entry stays in the outbox and can be settled later. Until then those edits are on that device only, and the device says so.
       - With a new grant the device delivers them as they are: each frozen request with the delivery proof stored beside it, under the original deduplication records. A device that has learned of its revocation signs nothing new, not even a proof.
       - The same applies to entries under an old key that are forwarded through an authorized channel: the stored proof, signed by the old key when the entry was written, binds the original request ID and digest.
       - Each op is judged by B5's stages. It is rejected when the revocation is in its ledger past, and accepted when it is concurrent.
     - **Stolen keys (a stated product limit of rules v1, D31).**
       - Ops are accepted when the revocation is not in their ledger past, so ops concurrent with it are valid. No receiver can tell an op signed before the revocation from one that a holder of a stolen key signs later, on old parents.
       - Under rules v1 no rule of validity bounds this: such ops stay acceptable for ever. What bounds it is who may deliver them: a host that knows the revocation takes nothing from the revoked key, in sync (D153 (4)) and in remote mode (D163). What a member that did not know yet has taken over stays.
       - Rules v2 adds a bound, and is a gate before the first release. Stating that bound precisely is an input to [epochs-v2.md](../work/epochs-v2.md).
       - The device-management screen states the limit.
     - **Account and device are separate.** Revoking a device does not revoke the account's password. Disabling account read access is a separate owner action.

5. **What remote mode trusts the server for.**
   - **Never signed by the server.** The device builds each op from the user's edit against its own copy of the document, and never signs op bytes supplied by the server.
   - **Checked before signing:**
     - repository, target, branch, author and capability;
     - `text_parents` and `auth_deps`;
     - **whether the exact base can be named.** An edit whose exact base has more heads than one op can carry (B5 G9) is refused as `BaseNotRepresentable`. It is not signed, and stays on screen as unsent. It is never re-based on a smaller version.
   - **What the server cannot do.** While the device key is not leaked, the server cannot forge, alter or re-parent the device's ops.
   - **What the server can do:**
     - decide what the device sees;
     - serve an older Frontier;
     - withhold, delay, reorder or replay genuine ops;
     - acknowledge a write and then drop it.
   - **Reads, accepted for v1** (owner decision, D26). A server that misreports the text of a Frontier can make the device sign an edit the user did not intend. Remote mode trusts the server for reads, as a browser does, and the connect form says so. Full mode keeps the stronger guarantee.
   - **Acknowledgements.** After a terminal receipt, the device deletes its copy. Durability therefore rests on the host committing before it answers (A1). This follows from having no local ledger (D25), and is recorded with D26.
   - **Later hardening.** A later rules version adds a versioned state commitment to epoch manifests, bound to the `RepoId`, document, branch and Frontier. It commits to character IDs, attribution and undo state, not just text bytes. A client can then replay a verified snapshot and its signed tail before signing. This verifies the history it was given, but not that it is the newest. Op v1 manifests carry no such commitment.

6. **Disconnection and the outbox.**
   - **Write states:**
     - **composing:** IME preedit, not yet an op;
     - **pending:** signed, persisted, without a terminal receipt;
     - **saved:** terminal receipt `committed` received;
     - **rejected:** terminal receipt `rejected` received, with the material kept until the user disposes of it;
     - **unsent:** not signed or not persisted, still on screen.
   - **Sign and persist as one step.**
     - The device signs the entry's ops and its delivery proof, durably writes them with the request ID to the outbox, and only then sends it.
     - A process death before that write completes loses at most about the last second of typing in that window (D126). This is D26 as narrowed by D30: nothing that reached the outbox is lost.
     - Each window has its own composition, so several windows killed together may each lose that much.
     - If quota, signing or persistence fails, the text stays on screen as unsent, with retry, copy and abandon.
   - **One entry per command.**
     - An entry holds every op a command produces, and its request ID.
     - Entries keep a durable order.
     - Partial adoption arrives with the adoption rules version (D33). Rules v1 has no adoption receipt.
   - **Receipts, from B5's per-op outcomes.** The host judges an entry in one transaction: it commits all of the entry's ops or none of them. Each op is judged by B5's pipeline (§A.7). The entry's receipt then follows the first matching row:

     | The entry's ops | Receipt | Terminal | The device |
     |---|---|---|---|
     | any op is rejected (stages 2–11) or refused as a copy (bad framing or signature, unsupported version); or any op depends on an op that is not admitted and that the host has seen only in an earlier rejected entry from this device | `rejected`, naming the op and its stable code | yes | writes the rejected record (below), then deletes the entry |
     | otherwise, any op is held by B5: beyond a replica limit (`CapacityExceeded`, stage 12) or depending on a held op (`DependsOnHeld`, stage 7) | `rejected`, with that reason | yes | as above. Under rules v1 a hold lifts only when the server's limits are raised; the host's ledger may then re-judge, but this request's result stays as recorded. |
     | otherwise, any op waits for a missing dependency | `waiting`, naming the missing dependencies | no | keeps the entry and resends when asked. The user can abandon it. |
     | every op is admitted, newly or as a duplicate | `committed` | yes | deletes the entry |

     - **Why one row.** Given the settling host's current state, the precedence (rejected, then limit, then missing) is stage 7's, and picks exactly one row. Across requests, the order still matters. For example, a dependency first seen only in a rejected entry can later be admitted by another request, and then satisfies the same dependency.
     - **An entry never commits in part.** A `rejected` or `waiting` entry admits none of its ops on the host.
     - **The host remembers the outcome of each entry.**
       - A later entry that depends on an op seen only in a rejected entry is therefore rejected, not left waiting for ever.
       - An admitted `OpId` always satisfies a dependency, whichever copy or path brought it.
       - The ops of a rejected or waiting entry never enter the host's ledger, so no later re-evaluation commits part of a command.
   - **Who settles a request.** One service settles every request of a device key in a repository. It is the origin that the issuance record fixed for that key (decision 4), and the one the request's delivery proof names. It has one durable deduplication record, and its terminal receipt is the request's only outcome.
     - **The proof must name the settler.** A host settles a request only if the proof names its own origin. A proof that names another origin is forwarded, never settled.
     - **Why the key matters.** The deduplication key `(RepoId, device key, request ID)` and the settling origin both belong to the key. So two requests with one key and one request ID meet the same record, as long as the settling service's state includes the first of them (after a restore to an earlier point, see `unknown` below).
     - **A1.** "A resend returns the original receipt" holds across hosts and reconnects, as long as the settling service's state includes the original transaction. After a restore to an earlier point, it answers `unknown` (below).
     - Other hosts serving the same repository may forward the frozen request and proof to it. They never execute or settle the request against their own replica.
     - While the settling service cannot be reached, the entry stays in the outbox.
     - Two hosts can therefore never give opposite terminal receipts for one request, and, while the settling service's state includes the original transaction, the same request key with different content meets the one record that returns the stable conflict.
   - **Which receipt deletes which entry.** A terminal receipt acts only on the entry it matches in all four: the `RepoId`, the device key that created the entry, the request ID, and the digest of the whole request. A transport may supply an equivalent correlation. A late or misrouted receipt that matches no entry changes nothing. Two entries with the same request ID under different keys are different requests.
   - **The rejected record.** When a `rejected` receipt arrives, the device first writes a durable record: the material and the stable error. The material is the inserted text, the target IDs, the base and the action. Only then does it delete the entry. A crash between the two leaves the entry, which a resend answers with the same receipt. The record stays until the user disposes of it, and the material is never lost.
   - **Deduplication.**
     - The key is the repository, the key of the device that created the entry, and the request ID. The signers of the ops inside the entry do not change it.
     - The host compares the whole request, records the request digest, the result and the key in the same transaction as any ops, and answers only after the commit.
     - A repeated request returns the request's **current** state: a recorded terminal receipt as it was, and for `waiting`, a fresh evaluation.
     - The same request ID with different content returns a stable error.
     - The guarantee covers restores from a backup that includes the transaction.
     - **`unknown`:** the host has no record, for example a request committed after the restore point. The device may resend the original bytes.
     - **`forgotten`:** an honest rules v1 host never returns it. Rules v1 keeps every original (D31), and the per-repository `forget` comes with rules v2 (roadmap Phase 5b). A device that receives it keeps the entry. Its meaning is defined when `forget` is enabled.
   - **Limits.**
     - The outbox has a byte limit with a reserve for one composition commit.
     - It does not make remote mode offline-editable.
   - **When the connection drops.** Documents become read-only and a banner says so.
     - Only the composition open at that moment may still commit or be cancelled, within the reserve. It stays bound to its original document and base. A commit that does not fit is not signed and stays unsent.
     - No other new write starts. Late IME callbacks, including those for another document, are ignored.
   - **Resend.** On reconnect, entries are resent in order with their original bytes and request IDs.
   - **Restart.** Nothing that reached the outbox is lost.
     - Closing the window does not ask, unless unsent text is on screen.
     - Commits from several windows are serialized through the device key's one signing path.
   - **Storage.** The outbox, rejected records and their control metadata live in private storage, excluded from OS backup; on Android this is the no-backup directory. On iOS/iPadOS the mechanism is fixed by the iOS device spike (D58).【开】
     - Each entry carries its device key ID.
     - Entries under an old or invalid key are shown with their count. They can be forwarded through an authorized channel after their original signature is verified. They keep their original request subject and ID, and are never silently re-signed with a new key.
   - **Removing or signing out** with a non-empty outbox or a rejected record asks first, naming the number of each.

7. **Parity.** The app behaves like full mode wherever the host can do the work over the client protocol.
   - **On the device:**
     - input, IME composition, layout and rendering, and the editor model;
     - device settings;
     - the device key and the outbox.
   - **On the server's host:**
     - authorization, materialization, queries and commits;
     - review, external-change review, and per-actor undo (partial adoption arrives with the adoption rules version, D33);
     - history, anchors, playback and attribution;
     - repository settings;
     - search and plugins (Phase 9).
   - **Unavailable, greyed out with the reason shown:**
     - Markdown files for external editors, and "reveal in file manager";
     - local stdio MCP;
     - host handover and peer management;
     - offline editing.
   - **Open:** whether the terminal panel exists in remote mode.【开】
   - **While disconnected:** only what is cached in memory is readable.

8. **Switching.**
   - **Handover point.** From the moment a switch starts, the window accepts no new input. It first finishes or cancels its own composition and in-flight commands; a composition stays bound to its document and base. Other clients of the host keep running.
   - **Cancelling** a switch keeps the remaining entries. Saved and abandoned results stay as they are.
   - **Remote → full.**
     - Reuses the existing local replica of the same `RepoId`, after checking its unsynced commits, or creates one, then syncs fully.
     - Outbox entries are delivered first. The switch waits while they cannot be, and the user can cancel or abandon them explicitly.
   - **Full → remote.**
     - After the handover point, fixes the local Frontier and syncs local commits up to it.
     - The window then detaches from the local host, which keeps serving its other clients (§5).
     - Local data stays until the user removes it.

9. **Transport security.**
   - **Transport.** The server URL must be HTTPS, and the WebSocket uses WSS. The exception is loopback addresses only.
   - **Credentials.** Remembered credentials go to the OS keychain.
   - **Sessions.** Session tokens are short-lived. A device session is bound to the device's grant and renewed by a device-key challenge. The device key is what makes writes attributable.

## Consequences

- **Client API (Phase 5).** It must serve, all bound to Frontiers:
  - snapshots, history pages, review data and subscriptions;
  - the per-op reconciliation answers of decision 3;
  - the receipts of decision 6;
  - the delivery-only call;
  - the bytes of the session and delivery proofs.
- **Format inputs for Op v1.** These are settled by B5, `docs/work/1b-b5.md` r9 (D35):
  - the grant's fields, with `enrolment` = the request digest;
  - revocation naming one grant, with reason `Revoked` or `LeaseExpired`;
  - the enrolment request's encoding, digest and signing domain;
  - the canonical G-1 pair.

  Not in Op v1: `AdoptionReceipt` (D33), and barriers and their lower bound (D31).
- **Acceptance gates for remote mode** (Phase 6, and Phase 8 for Android and iOS/iPadOS). Step-by-step scripts are in `docs/work/remote-mode-gates.md`.
  - **Signing:** device signature, right author.
  - **No local backend:** the outbox is the only repository data written.
  - **Resend (A1):** one effect per request, including compound commands and partial responses; terminal receipts only; the current state on repeat; backup restore points.
  - **Receipts:** the table of decision 6, one case per row; a crash between the rejected record and deleting the entry.
  - **Process death and write failures:** D26 as narrowed by D30; unsent text stays visible.
  - **Composition at disconnect.**
  - **Protocol:** A4 parity; refusals.
  - **Subscriptions:** no gaps or repeats; reconciliation answers; snapshot size limit.
  - **Revocation:** concurrent accepted, causal-past rejected, the material shown; revoking a device revokes all its grants.
  - **Enrolment:**
    - read-only session; grant replayable from the ledger;
    - the approval table's negative cases: another account, a challenge from another session or already consumed, a fingerprint mismatch, a grant that differs from the request, a widening, and re-approval after revocation.
  - **Mode switch** (platforms with both modes): the handover point.
  - **Android:** key capability; backup exclusion.
  - **iOS/iPadOS** (D58): key storage; backup exclusion; resend after the system terminates the app.
  - **Footprint** (platforms with both modes): remote against full.
- **UI reference boards:** D11 (connect form), D12 (remote chrome), D8 ⑤ (disconnected with pending writes), D16 ⑥ (removing a remote repository with unsent writes).
- **Risks:**
  - History and playback depend on server latency.
  - Server load grows with remote clients.
  - Users may expect offline editing.
  - **Reads.** A compromised server can mislead what a remote device signs (D26). Verifiable snapshots, a later rules version, would let the device check the history it reads, but not that the history is the newest.
  - **Acknowledgements.** A compromised server can acknowledge a write and then drop it, and no snapshot can restore it, because the device has deleted its copy. The durability of acknowledged writes rests on the server under D26, and verifiable snapshots do not change that.
  - **Stolen keys.** Under rules v1, a stolen device key can sign ops on old parents that stay acceptable for ever (decision 4). Rules v2 bounds this before the first release.

## Changes in r8 (from the r7 check)

| r7 check finding | r8 |
|---|---|
| Blocker: one key enrolled through two origins could have two settlers, so the same key and request ID could take effect twice (guarantee 5) | The issuance record fixes `(RepoId, device key) → settling origin` at the first remote enrolment. A later enrolment of the key through another origin is refused, and moving to another service needs a new key. A host settles only proofs that name its own origin (decisions 4, 6). |
| The two guarantees' limits stated where they apply (and, after the r8 check, the restore condition added to the "same record" sentences) | "At most one grant is released per digest" (signing may be retried); a resend returns the original receipt as long as the settling service's state includes the original transaction |

## Changes in r7 (from the r6 delta review)

| r6 delta finding | r7 |
|---|---|
| Blocker: any host could settle a request, so two hosts could give opposite terminal receipts (one effect per request) | Only the service named by the delivery proof settles a device's requests, with one durable deduplication record; other hosts only forward; the entry stays while that service is unreachable (decisions 4, 6) |
| The arrival-order claim was too strong | Precedence picks one row given the settling host's current state; across requests, the order can matter |
| Two crash points of issuance were one | Crash after the recorded decision: re-send. Crash before it: the grant is never released. Restore from a backup older than a released grant: pause |
| The URL snapshot | The raw-string rule is fixed; the pinned snapshot is a Phase 5 deliverable |

## Changes in r6 (from the r5 review, `docs/research/2026-11-24-adr0024-r5-codex-review.md`)

| r5 finding | r6 |
|---|---|
| Blocker: the device's receipt matching was lost | A terminal receipt acts only on the entry matching `RepoId`, device key, request ID and request digest; equal IDs under different keys are different requests (decision 6) |
| Blocker: a revoked device would have to sign a delivery proof | The proof is signed when the entry is written and stored with it; after a revocation the device only forwards frozen requests with their stored proofs; old-key forwarding uses the same stored proof (decisions 4, 6) |
| Blocker: one grant per digest rested on partial views | One durable, serialized issuance record per repository, kept with the root key; the decision is recorded before a grant leaves; approval pauses when the record is uncertain (decision 4) |
| Transitive holds | Any B5 `held` outcome (`CapacityExceeded` or `DependsOnHeld`) gives `rejected` with that reason |
| Dependencies on rejected entries | Only for dependencies still unmet; an admitted `OpId` always satisfies a dependency; the ops of a rejected or waiting entry never enter the ledger |
| Overlay after a rejection; proposal views | Only `committed` keeps an overlay until the view catches up; visibility follows B5 §B.3 (decision 3) |
| `forgotten` in v1 | An honest v1 host never returns it, and the device keeps the entry |
| The pinned URL snapshot | The raw `server` string in the request is compared, never re-parsed, against the canonical origin derived once. That rule is fixed; naming the pinned snapshot is a Phase 5 protocol deliverable |
| Delivery proof scope; the adoption assertion in the resend gate | The proof's bindings and its reuse across hosts are stated; adoption removed from the v1 gate |
| The r4 change log on the Android spike | Marked as pending device records |

## Changes in r5 (from the r4 review, `docs/research/2026-11-22-adr0024-r4-codex-review.md`)

| r4 finding | r5 |
|---|---|
| B1 Rejoin without an archive | Rules v2 (D31): nothing is reclaimed under v1, so there is no rejoin; recorded in `epochs-v2.md` |
| B2 Committed writes missing from the barrier check | Rules v2 (D31) |
| B3 Barrier publishing and recovery | Rules v2 (D31) |
| B4 The terminal receipt against the last recoverable material | The receipts table, built on B5's outcomes; the rejected record is written durably before the entry is deleted; there is no `held for rejoin` in v1 (decision 6) |
| B5 The stolen-key promise exceeded the seals' guarantee | v1's unbounded window stated without reference to seals; revoking a device means all its grants; v2's bound handed to `epochs-v2.md` (decision 4) |
| B6 No field checks at the approving end | The approval table: check × performer × reliance; re-approval rules; what the root-key holder takes on the server's word (decision 4) |
| B7 `AdoptionReceipt` attribution | Adoption left Op v1 (D33); handed to `adoption.md` |
| S1 Retry subject and states | The deduplication key is the entry's device key; the current state on repeat; `unknown` and `forgotten` defined (decision 6) |
| S2 Display of compound commands | Per-op reconciliation, per branch; the overlay outlives the receipt until the view includes it (decision 3) |
| S3 Session and delivery proof domains | Signing domains (decision 4) |
| S4 Freeze checklist gaps | The tree target is in B5; archive receipts and old-anchor references are rules v2 |
| S5 Composition and switch race | A composition is bound to its document and base; no new input after a switch starts; per-window loss (decisions 6, 8) |
| S6 Snapshots and acknowledgement durability | The risks state the two separately |
| N1 Wording | The owner-key paragraph is conditional; history is in the revision notes |
| V1, V2 (Android) | Still gates (`remote-mode-gates.md`) |

## Changes in r4 (from the r3 review, `docs/research/2026-11-22-adr0024-r3-codex-review.md`)

| r3 finding | Fix |
|---|---|
| B1 Delivery after revocation | The honest-client scope stated; the stolen-key limit, bounded by the next seal, accepted as a product limit (decision 4) |
| B2 Rejoin without archive | Late ops are held by the server, which builds the proposal; the device never needs a baseline (decision 4); no exception to ADR 0019 |
| B3 Barrier bound across restart | Durable bound in the outbox control metadata, serialized signing, read-only below the bound (decision 4) |
| B4 What the root signs | Enrolment request outside the DAG; grant payload contents and request digest; canonical examples in B5 (decision 4) |
| B5 Adoption approval facts | `AdoptionReceipt` signed by the device as approver, carried in the command's entry (decision 6; D30) |
| B6 Per-op verdicts versus whole commands | Atomic commands; terminal and non-terminal receipts (decision 6) |
| S1 Time bases | Session expiry is serving only; device-key challenge on session renewal; account and device separated (decisions 4, 9) |
| S2 Backup restore and acknowledgements | Guarantee scoped to backups that include the transaction; "forgotten" result (decision 6) |
| S3 Material for rejected and old-key entries | Recoverable material kept until disposal; old-key entries forwarded, never re-signed (decisions 4, 6) |
| S4 Write failures | The unsent state (decision 6) |
| S5 Included versus committed | Three reconciliation answers (decision 3) |
| S6 Snapshot reassembly | Size limit, one at a time, atomic visibility (decision 3) |
| S7 Switch cut-off | The handover point (decision 8) |
| S8 Snapshot commitment | Later rules version; not in Op v1 (decision 5) |
| V1 Android Ed25519 | Feature version 200 noted; to be verified by the device spike (decision 4; gates), with records still pending |
| V2 Backup scope | Side files in the gate (`remote-mode-gates.md`) |
| V3 D26 narrowing | Confirmed by the owner (D30) |
| N1 Executable detail in the ADR | Moved to `docs/work/remote-mode-gates.md` |

## References

- docs/architecture.md §4 (two dependency sets, signer and author, deterministic validity), §5 (process model), §6 (write path, compaction and rejoin), §7 (identity), §9 (platforms), O2, O8
- docs/roadmap.md Phases 1b (spike 3), 2 (A1, A4), 5, 5b, 6, 7, 8
- docs/work/1b-b5.md r9 (Op v1: grants, revocation, the enrolment request, the validation outcomes), docs/research/2026-11-24-b5-vectors/ (G-1)
- docs/work/epochs-v2.md (rules v2: barriers, seals, rejoin), docs/work/adoption.md (adoption)
- docs/work/1b-compaction.md and docs/work/1b-compaction-tables.md (superseded; input to rules v2)
- docs/work/remote-mode-gates.md (gate scripts)
- docs/research/2026-11-crdt/report.md §4.4 step 6 (rejoin paths)
- docs/adr/0019-peer-symmetric-sync-and-sealed-compaction.md
- docs/adr/0020-self-drawn-native-clients.md
- docs/adr/0023-localization-and-platform-conventions.md (stable codes over CLI, MCP and WS)
- docs/research/2026-11-18-decision-log.md (D25, D26, D30, D31, D33, D34, D35, D37, O8)
- docs/research/2026-11-21-adr0024-codex-review.md, 2026-11-21-adr0024-r2-codex-review.md, 2026-11-22-adr0024-r3-codex-review.md
- docs/research/2026-11-ui-reference/inventory.md (D8, D11, D12, D16)
- AOSP Keystore release notes for Android 13: https://source.android.com/docs/security/features/keystore
- Android PackageManager `FEATURE_HARDWARE_KEYSTORE`: https://developer.android.com/reference/android/content/pm/PackageManager#FEATURE_HARDWARE_KEYSTORE
- Android Auto Backup file scope: https://developer.android.com/identity/data/autobackup
- Apple CryptoKit `SecureEnclave` (P-256 only among elliptic curves): https://developer.apple.com/documentation/cryptokit/secureenclave
- docs/research/2026-11-18-decision-log.md (D58) and docs/research/2026-12-17-embeddable-libraries/joint-record.md (item 2)
