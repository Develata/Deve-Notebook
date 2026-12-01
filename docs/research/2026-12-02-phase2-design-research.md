# Phase 2 design study with Codex (2026-12-02)

- **Why.** The owner read the Phase 2 plan r2 and asked for research, with Codex, into better implementations.
- **Scope.** `docs/work/2.md` r2, at commit `2824c3a13`.
- **Method.**
  1. Claude wrote its own positions before reading anything from Codex.
  2. Codex (`gpt-6.2-astra`, reasoning effort max, read-only, web search) surveyed prior art and answered nine questions.
  3. Claude replied on five points of disagreement or open detail (D1–D5), and Codex answered once.
- **Outcome.** Plan r3 adopts the settled designs; its "Changes in r3" table maps them.
- **Spot-checked by Claude** against the B6 artifact (`2026-12-01-b6-spike2-official.json`): cold-load p95 10.1 ms with a maximum of 220.5 ms, and 3,225 ops with several parents.
- **Not verified:** the exhaustive DAG check, the synthetic index-row count, and the external sources. P2, P4 and P6 measure the open quantities.
- **Corrections to Claude's positions** (D5):
  - `git merge-file` writes a merged result with conflict markers and reports the conflict in its exit status. Refusing before signing is Deve's own product choice, not Git's.
  - Tailscale streams JSON on an ordinary HTTP response for its long subscription.

  WebSocket was adopted because Deve shares one client between local and remote use.
- **Paths:** home-directory and scratch paths are redacted.

## 1. Claude's independent positions (before Codex's report)

1. **Persistent ledger: KEEP the two implementations.**
   - The reference uses past walks and the store uses indexes, so a differential test compares two algorithms. That is the point, as in 1a.
   - One validator over a storage trait would test only the storage, not the index algorithms.
2. **Authority index: CHANGE.**
   - Replace B6's interned per-op sets with a *governance frontier* per op: the maximal governance ops in its past, usually one. Add a reachability index over governance ops only.
   - Governance ops are root-signed and mostly come from one owner device, so their DAG is nearly a chain. A chain cover (Synapse-style chain ID plus sequence number) makes `down(g)` a prefix, with O(N × chains) space.
   - Then `g ∈ past(o)` holds iff `g ≤ f` for some `f ∈ F_gov(o)`.
   - Revocations: check each revocation of `g` (there are few) the same way.
   - Anchors need general reachability. Options: a Synapse-style chain cover over the whole DAG, or a bounded walk with depth pruning. Discuss.
3. **IPC: CHANGE, leaning toward HTTP/1.1 over a Unix socket, with WebSocket for subscriptions, as Docker and Tailscale LocalAPI do.**
   - The same server stack serves Phase 5 over TCP and TLS.
   - Framing, body limits and status codes come from the standard.
   - `curl --unix-socket` helps diagnose.
   - Costs `hyper` (and maybe `axum`).
4. **Settlement: KEEP** ADR 0024 decision 6. Stripe-style keys are the same idea.
5. **Keys: CHANGE toward a standard format.**
   - Store the root key as an encrypted OpenSSH Ed25519 private key (bcrypt-pbkdf with aes256-ctr), through RustCrypto's `ssh-key`. Standard tools can then re-encrypt it and back it up.
   - Or use age's scrypt recipient (the `age` crate is pre-1.0 and heavy).
   - Device key: keep a 0600 file for Phase 2.
6. **Overlap: KEEP refusing on overlap.** Git also refuses overlapping hunks. Codex to bring the prior art.
7. **Catalog: small CHANGE.** Derive `schemars::JsonSchema` now, and keep a golden schema snapshot test, so every protocol change shows in review. Generating MCP tools waits for Phase 4.
8. **Crates: KEEP** the feature. `deve-protocol` may shrink if HTTP is used (its job becomes route and client glue).
9. **Hosts: KEEP one per repository,** for failure isolation. Write the engine with no process globals, so `deve serve` can host several repositories later.

## 2. Codex's research report (verbatim)

### Deve-Notebook Phase 2 implementation research

I would change three things before signing off S1 and S2: use an exact chain-cover index for ancestry, specify when trial changes become visible in memory, and define stale edits as preconditions on character identities. I would also replace the custom root-key envelope with age. The proposed receipt state machine, local wire protocol, and crate boundaries can stay. (inferred)

I verified a clean `main` at `2824c3a13297625af9823e53fd2c8557c1760c84`. The baseline is r2, including its answers to the r1 review. All work was read-only. [Phase 2 plan](~/gitclone/Deve-Notebook/docs/work/2.md) · [Op v1](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md) · [Client protocol ADR](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md)

#### 1. Persistent ledger structure

**CHANGE** — Keep the independent reference validator. Share small, stateless validation rules with the persistent implementation. (inferred)

Matrix specifies authorization and state resolution independently of Synapse’s physical indexes. Synapse can answer an auth-chain question by traversal or by indexed lookup. p2panda likewise separates ingest from storage and shows how to read a log head and insert its successor in one transaction. Keyhive illustrates the limit of the analogy: it supports delegated authority and retroactive revocation semantics. Deve v1 has a root-issued grant and tests revocation in the particular op’s past. [Matrix state resolution](https://spec.matrix.org/v1.14/rooms/v11/#state-resolution) · [Synapse chain index](https://element-hq.github.io/synapse/latest/auth_chain_difference_algorithm.html) · [p2panda ingest](https://docs.rs/p2panda-stream/latest/p2panda_stream/ingest/index.html) · [p2panda transactions](https://docs.rs/p2panda-store/latest/p2panda_store/) · [Keyhive design notebook](https://www.inkandswitch.com/keyhive/notebook/)

A single validator over a trait is credible if the trait answers semantic questions such as `in_ledger_past` and `in_replay_past`. A generic `get`/`put` trait would carry the reference implementation’s history walks into production. Sharing the entire validator would also make differential tests insensitive to a shared staging or first-error mistake. The useful middle ground is to share the codec, signature checks, and pure grant-field predicates while independently implementing past lookup, pending-work scheduling, and transaction effects. The frozen vectors still test the shared rules. (inferred) [Reference judgment](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:300) · [B6 validator](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/validate.rs:781)

Automerge Repo stores incremental changes and periodically combines them into snapshots. Loro separates its operation log from document state and loads history in blocks. These support an append-oriented layout for kept frames. Frames alone cannot reconstruct a rejected-request-only `OpId`, a local alias, or the arrival-dependent prefix preserved by a capacity hold. A journal containing *all* those decisions could work, at the cost of another record format and rebuild path. (inferred) [Automerge storage model](https://automerge.org/docs/reference/under-the-hood/storage/) · [Loro storage design](https://loro.dev/blog/v1.0)

**Plan edit (inferred).** In Principles, S1, and P2, name the shared pure functions and the independently tested paths. Keep frames and primary decision records in one redb transaction. Keep the reference’s exact walk as the oracle. This requires neither an additional log file nor a kernel crate.

#### 2. DAG reachability and A3

**CHANGE** — Use online chain decomposition with persisted cross-chain prefix maxima. Apply it to the full admitted ledger DAG. (inferred)

Synapse numbers events along genuinely linear chains and stores cross-chain links sufficient for a reachability query without recursion. Chain-decomposition research gives bounds parameterized by the number of chains. The distinction matters here because Op v1 permits one signer to produce two incomparable ops on the same base. Scuttlebutt’s per-feed sequence summary relies on the previous-message link of a linear feed. A signer ID alone supplies no such guarantee in Deve. [Synapse algorithm](https://element-hq.github.io/synapse/latest/auth_chain_difference_algorithm.html) · [Chain-decomposition paper](https://arxiv.org/abs/2212.03945) · [Scuttlebutt protocol](https://ssbc.github.io/scuttlebutt-protocol-guide/) · [Op v1 dependency rules](~/gitclone/Deve-Notebook/docs/adr/0025-op-v1.md:94)

**Index and invariant (inferred).** On admission, extend a chain whose current tail is a direct dependency, or start a new chain. Give the op a local `(chain, position)`. For every op `v` and chain `c`, its inclusive past intersects `c` in exactly a prefix. Its endpoint is the maximum inherited from `parents ∪ auth_deps`, extended by `v` on its own chain. Persist a cross-chain row only where that endpoint increases. A same-chain query compares positions. A cross-chain query finds the last applicable row. Chain assignments can differ after rebuild because these labels are derived and never signed.

| Question | Exact test (inferred) |
|---|---|
| Is `g` in the candidate’s strict past? | Test whether any direct dependency’s inclusive prefix reaches `g`. This also works when `g` names an op of the wrong kind and B5 must distinguish `NotAGrant` from `GrantNotInPast`. |
| Is a revocation of `g` in that past? | Store the **first** position revoking `g` on each chain that revokes it. Compare those positions with the candidate’s inherited prefixes. Repeated revocations on one chain cost one record for `g`. |
| Is anchor frontier `F` valid? | Test all members for past membership, then pairwise incomparability, then branch visibility, in D36 order. An anchor can name text or tree ops, so a governance-only index cannot answer this query. |
| Is a target in `replay_past`? | Where validation needs this relation, use the same algorithm over **own-DAG parents only**. An `auth_deps` shortcut would change validity. |

For `N` ops, `k` allocated chains, `d` direct dependencies and `f` frontier elements, the conservative bound is `O(Nk)` index records. An append needs at most `O((d+1)k)` indexed probes and `O(k+1)` logical row writes. Ancestry takes one indexed predecessor lookup after locating the IDs. Anchor checks take `O(fd + f²)` lookups. Revocation takes at most `O(d r)` probes for `r ≤ k` chains revoking that grant, or `O(r)` comparisons with inherited maxima already available. Each redb lookup also pays B-tree height. A chain of `N` governance ops takes **O(N)** space. Wide histories can still approach quadratic space. A3 bounds historical revalidation, while index reads and page writes deserve their own counters. (inferred)

Roaring bitmaps compress runs well. Persistent HAMTs and treaps share structure across versions. Both are credible for governance-only sets, but unions across forks still cost work and arbitrary anchor membership still needs coverage. Tree intervals are cheaper on a tree. GRAIL-style DAG intervals can rule out reachability, while ambiguous positives require a search. That fallback loses A3’s bound on visited history. (inferred) [Roaring containers](https://roaringbitmap.org/) · [Persistent HAMTs](https://ir.cwi.nl/pub/24029/) · [Treap set operations](https://arxiv.org/abs/1602.02120) · [GRAIL paper](https://www.cs.rpi.edu/~zaki/PaperDir/VLDBJ12.pdf)

**Verification and plan edit.** I checked the prefix-change representation against DFS on all **32,768 DAGs** compatible with one six-vertex topological order. All 1,179,648 ancestry comparisons, 3,244,032 one-grant revocation checks, and 12,582,912 anchor membership/antichain outcomes agreed. For S1/P2, add a long governance chain, wide forks and joins, repeated revocations, a same-signer fork, and anchors crossing document and governance edges. Record chain count, index bytes and pages written alongside the existing A3 counters. (inferred)

#### 3. Host, IPC, wire, and runtime

**KEEP** — One host per repository, a bounded length-prefixed JSON stream over a Unix socket, and current-thread Tokio alongside the synchronous writer. (inferred)

HTTP/1.1 over Unix sockets has a real operational advantage: Docker commands can be inspected with `curl --unix-socket`, and Tailscale’s LocalAPI demonstrates a long-lived notification stream. It could share an HTTP listener implementation with Phase 5. After an HTTP Upgrade, however, WebSocket supplies its own duplex message protocol. Local HTTP requests plus streamed responses would still need a mapping for sessions, unsolicited events, and receipts. **WebSocket over the Unix socket** is the stronger alternative if sharing the entire wire implementation becomes valuable. For Phase 2, one shared JSON envelope and dispatcher already deliver ADR 0024’s compatibility benefit. (inferred) [Docker API examples](https://docs.docker.com/reference/api/engine/sdk/examples/) · [Tailscale LocalAPI](https://github.com/tailscale/tailscale/blob/main/ipn/localapi/localapi.go) · [Tailscale notification client](https://pkg.go.dev/tailscale.com/client/local#Client.WatchIPNBus) · [WebSocket RFC](https://www.rfc-editor.org/rfc/rfc6455.html)

JSON-RPC with LSP `Content-Length` framing offers correlation IDs and notifications. Its request ID does not implement durable settlement. Watchman’s subscriptions are a close precedent for unsolicited events on a persistent connection. gRPC brings HTTP/2 stream semantics, and Cap’n Proto brings schemas, capabilities and promise pipelining. Phase 2 has little use for those additional mechanisms. (inferred) [JSON-RPC](https://www.jsonrpc.org/specification) · [LSP framing](https://github.com/microsoft/language-server-protocol/blob/gh-pages/_specifications/lsp/3.17/specification.md) · [Watchman subscriptions](https://github.com/facebook/watchman/blob/main/website/docs/cmd/subscribe.md) · [gRPC protocol](https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-HTTP2.md) · [Cap’n Proto RPC](https://capnproto.org/rpc.html)

| Daemon | Relevant startup or stale-endpoint behavior |
|---|---|
| gpg-agent | The launcher takes a spawn lock and reconnects before spawning. On a bind collision, the agent checks for a live agent before removing the socket. [Launcher](https://github.com/gpg/gnupg/blob/master/common/asshelp.c) · [Agent](https://github.com/gpg/gnupg/blob/master/agent/gpg-agent.c) |
| Bazel | Clients coordinate on the output base. Startup removes stale port metadata and verifies the recorded process identity. [Bazel launcher](https://github.com/bazelbuild/bazel/blob/7.7.0/src/main/cpp/blaze.cc) |
| Gradle | The client looks for compatible idle daemons, can start another, and removes unreachable registry entries. Its registry serves a pool. [Daemon connector](https://github.com/gradle/gradle/blob/master/platforms/core-runtime/client-services/src/main/java/org/gradle/launcher/daemon/client/DefaultDaemonConnector.java) |
| sccache | Unix startup serializes bind and stale-socket cleanup, checks socket type and owner, and reports child readiness separately. [Server](https://github.com/mozilla/sccache/blob/main/src/server.rs) · [Launcher](https://github.com/mozilla/sccache/blob/main/src/commands.rs) |
| Emacs | `server-running-p` probes the named endpoint before leftover socket or authentication files are removed. [Emacs server](https://github.com/emacs-mirror/emacs/blob/master/lisp/server.el) |

A per-user host could pool caches across active repositories. A per-repository host gives independent crash recovery and matches redb ownership. Blocking threads are attractive for a few short requests, but long-lived subscriptions occupy threads. Rust documents a 2 MiB default stack on Tier 1 platforms, which is a reservation, not an RSS measurement. Tokio documents 64 bytes of task overhead before application state and buffers. smol also offers a single-threaded executor. These numbers do not establish a whole-host memory winner. [Rust threads](https://doc.rust-lang.org/std/thread/index.html#stack-size) · [Tokio tasks](https://tokio.rs/tokio/tutorial/spawning) · [smol executor](https://docs.rs/smol/latest/smol/fn.spawn.html)

**Plan edit (inferred).** In P6, bind rendezvous to the local database instance so two restored copies with the same `RepoId` cannot steal each other’s endpoint. Only the redb-lock winner cleans a verified stale socket. Losers reconnect with a deadline. In Q7, specify one envelope per WebSocket **message** and bound its reassembled size, since messages may be fragmented. Measure idle RSS, RSS with subscribers, and p99 through the host. B6’s 412,643,328-byte peak and 55.5 ms p99 belong to its prototype workload. [B6 results](~/gitclone/Deve-Notebook/docs/work/1b-b6.md:295)

#### 4. Request settlement and idempotency

**KEEP** — ADR 0024 decision 6 already fits this ledger better than a generic idempotency cache. (inferred)

Stripe API v1 saves the result once execution starts, including a `500`, detects changed parameters, and permits pruning keys after 24 hours. EC2 scopes client tokens regionally or zonally and detects parameter mismatches within scope. AWS explicitly couples token recording and mutations in one ACID operation. Deve needs longer retention and one additional distinction: `waiting` must be reevaluated when missing dependencies arrive. Copying Stripe’s expiry or caching every first response would break that contract. (inferred) [Stripe idempotency](https://docs.stripe.com/api/idempotent_requests) · [EC2 client tokens](https://docs.aws.amazon.com/ec2/latest/devguide/ec2-api-idempotency.html) · [AWS retry design](https://aws.amazon.com/builders-library/making-retries-safe-with-idempotent-APIs/)

**Plan edit (inferred).** Add digest vectors to S2 §1 for both write forms. Bind the versioned request kind, resolved target, branch, base, options and content. For signed entries, cover the ordered complete frame bytes, including signatures. For host-built commands, hash the client’s frozen command before generating ops. Make transport framing and JSON member ordering immaterial. Test a restarted CLI reusing the original ID and request after a lost reply.

The single writer needs no separate durable “executing” state. Preserve atomic whole-request admission, the creating-key scope, rejected-only dependency evidence, original terminal receipts, and `unknown` after a restore missing the record. The root-side issuance record still fixes the remote settling origin when remote enrolment arrives. [ADR 0024 decisions 4 and 6](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:196)

#### 5. Device and root keys

**CHANGE** — Keep the headless device key in a protected file. Put the root-key backup in a standard passphrase-encrypted age file. (inferred)

For the device, an Ed25519 PKCS#8 file has a published encoding and support in `ed25519-dalek`. Create it exclusively with mode `0600` behind the planned `KeyStore`. An OS keychain is valuable on desktop, but Linux backends have different persistence and service requirements, including D-Bus Secret Service. The file gives an unattended host one predictable identity across restarts. (inferred) [RFC 8410](https://www.rfc-editor.org/rfc/rfc8410.html#section-7) · [dalek PKCS#8 support](https://docs.rs/ed25519-dalek/latest/ed25519_dalek/pkcs8/index.html) · [keyring backends](https://docs.rs/keyring/3.6.3/keyring/)

For the root, age specifies the scrypt recipient, authenticated encryption and file envelope, and its Rust library exposes a decryption work-factor limit. OpenSSH’s bcrypt-PBKDF container is viable for an Ed25519 key. Minisign also stores an encrypted Ed25519 secret. Both require a separate convention for repo recovery metadata. FIDO2 `hmac-secret` can derive wrapping material. Apple documents P-256 Secure Enclave signing. Hardware wrapping adds device availability and backup decisions to a key that v1 cannot rotate. (inferred) [age specification](https://age-encryption.org/v1) · [Rust scrypt limits](https://docs.rs/age/latest/age/scrypt/struct.Identity.html) · [OpenSSH key format](https://github.com/openssh/openssh-portable/blob/master/PROTOCOL.key) · [Minisign key layout](https://github.com/jedisct1/minisign/blob/master/src/minisign.h) · [FIDO CTAP](https://fidoalliance.org/specs/fido-v2.2-ps-20250714/fido-client-to-authenticator-protocol-v2.2-ps-20250714.html#sctn-hmac-secret-extension) · [Apple Secure Enclave signing](https://developer.apple.com/documentation/cryptokit/secureenclave/p256/signing)

**Plan edit (inferred).** Replace the custom envelope in Q5/Q8/P4 with age over a small payload containing the root seed and repository descriptor. On recovery, derive the public key and verify the descriptor against the pinned `RepoId`. Keep decryption in the CLI. Test interoperability with an independent age implementation and measure the CLI alongside a live host: at `logN=18`, scrypt’s main array alone is about **256 MiB** with age’s parameters. Use one stable unlock failure where ciphertext damage and a wrong passphrase are indistinguishable. [age scrypt parameters](https://github.com/C2SP/C2SP/blob/main/age.md#the-scrypt-recipient-type) · [scrypt specification](https://www.rfc-editor.org/rfc/rfc7914.html)

#### 6. Stale bases and overlap

**KEEP** — Refuse overlapping stale CLI edits, preserve the draft, and keep explicit local `--merge`. Define overlap as a check on the proposed splice. (inferred)

Git/diff3 exposes overlapping line hunks. Eg-walker can merge concurrent edits using their parent versions. Peritext demonstrates stable character endpoints, and Automerge exposes both a diff between heads and cursor-based splices. Google described OT for live editing, while its public Docs API offers both strict `requiredRevisionId` and merge-oriented `targetRevisionId`. Zed’s agent has an explicit failed-match test when expected old text is absent. A stale batch command has a stronger reason to stop than a live keystroke: Phase 2 can return a recoverable conflict immediately, while the review workflow arrives in Phase 4. (inferred) [Git merge-file](https://git-scm.com/docs/git-merge-file) · [Eg-walker paper](https://arxiv.org/abs/2409.14252) · [Peritext](https://www.inkandswitch.com/peritext/) · [Automerge diff](https://automerge.org/automerge/api-docs/js/functions/diff.html) · [Automerge splice](https://automerge.org/automerge/api-docs/js/functions/splice.html) · [Google OT](https://drive.googleblog.com/2010/09/whats-different-about-new-google-docs.html) · [Docs write controls](https://developers.google.com/workspace/docs/api/reference/rest/v1/documents/batchUpdate#WriteControl) · [Zed edit tests](https://github.com/zed-industries/zed/blob/main/crates/agent/src/tools/edit_file_tool.rs)

**Plan edit for S2/P5/P7 (inferred).** For a known base contained in the current document and branch view, let `B` and `C` be their visible sequences of `(OpId, scalar offset)` identities. Normalize the draft to disjoint splices against `B`.

- **Delete or replace.** The targeted IDs must all remain visible, consecutive, and in the same order in `C`. An insertion strictly inside the run conflicts. Insertions immediately outside the run survive. Replace exactly the matched run.
- **Insert.** Record the two neighboring IDs in `B`, using start/end sentinels. They must still be adjacent in that order in `C`. Two insertions into the same gap conflict, as does losing a required neighbor.
- **Whole-file and multi-splice edits.** Check every splice before signing any. If repeated text makes the stale whole-file diff ambiguous about which IDs to change, retain the draft and report the ambiguous range. A positional edit can disambiguate it.
- **Undo and explicit merge.** This tests net visible identity. Undo that restores the same IDs satisfies the precondition. Retyping identical text with fresh IDs does not. `--merge` signs on the stated base with current signing authorization. Deleting old `abc` after another writer inserts `X` between `b` and `c` therefore conflicts by default and leaves `X` under `--merge`.

#### 7. Command catalog

**KEEP** — One typed Rust catalog and thin, hand-written adapters. Defer schema generation until MCP consumes it. (inferred)

Schemars can derive JSON Schema using Serde attributes. MCP tools need an input schema and tool-specific descriptions. Typeshare emits foreign-language types, which solves a different integration problem. Generating artifacts now would still leave CLI argument mapping, custom ID encodings, and stable error behavior to verify. [Schemars](https://docs.rs/schemars/latest/schemars/) · [MCP tools](https://modelcontextprotocol.io/specification/2025-11-25/server/tools) · [Typeshare](https://1password.github.io/typeshare/)

**Plan edit (inferred).** Add an exhaustive Rust dispatch match and one shared wire-example table to S2/P7. Check that CLI parsing and raw IPC produce the same typed request as well as the same error. In Phase 4, derive schemas from the actual per-tool input types and test custom scalar encodings against those examples.

#### 8. Crate boundaries

**KEEP** — Keep `deve-ledger[store]` and create the small `deve-protocol` crate now. (inferred)

Jujutsu’s library exposes a Git feature that selects a backend crate. Automerge Repo separates storage and networking from the document library. Loro has a public facade over `loro-internal`, and Zed’s collaboration crate consumes a separate RPC crate. These splits follow actual dependency and consumer boundaries. [jj-lib manifest](https://github.com/jj-vcs/jj/blob/main/lib/Cargo.toml) · [Automerge Repo Rust manifest](https://github.com/automerge/automerge-repo-rs/blob/main/Cargo.toml) · [Loro manifest](https://github.com/loro-dev/loro/blob/main/crates/loro/Cargo.toml) · [Zed collab manifest](https://github.com/zed-industries/zed/blob/main/crates/collab/Cargo.toml)

**Plan edit (inferred).** Keep the redb feature off by default. A separate store crate would require exposing ledger internals for one backend. `deve-protocol` earns its boundary now because P8 can build a functioning client independently of the engine and redb, and ADR 0024 already commits desktop and Android to a shared client. Put framing, handshake and client session code there. Keep daemon spawning and repository ownership in `apps/deve`. Make P8 build that client path explicitly. [Architecture §5](~/gitclone/Deve-Notebook/docs/architecture.md:62)

#### 9. Work to cut and behavior to add

**CHANGE** — Specify live-process recovery from a failed trial or commit. Cut unconditional kernel diagnosis when P0 cannot reproduce the anomaly. (inferred)

B6 explicitly terminates on commit failure because its in-memory replica may already be ahead of disk. Production also has the ordinary case where the first op of a trial succeeds and a later op makes the request `waiting` or `rejected`. A process-kill test cannot observe a contaminated cache in a host that stays alive. redb also tracks active readers to determine when old pages can be reclaimed. [B6 writer behavior](~/gitclone/Deve-Notebook/docs/work/1b-b6.md:98) · [redb transactions](https://docs.rs/redb/5.0.0/redb/struct.WriteTransaction.html) · [redb 5.0.0 storage design](https://github.com/cberner/redb/blob/v5.0.0/docs/design.md)

**Plan edit (inferred).** In S1/P5, make touched replicas private during trial and publish events only after durable commit. Evicting and rebuilding touched replicas on abort is a simple alternative to cloning every hot document. On an indeterminate commit error, reopen and consult the durable request record before serving. Test the next read, subscription, and write in the same surviving host. In P6, release each page’s read transaction before waiting on the client, then resume from the immutable Frontier. In P0, retain the original Undo workload and size series. A documented negative result should close the investigation if the anomaly does not reproduce.

#### Recommended changes, ranked by project value

| Rank | Plan edit (inferred) | Value |
|---:|---|---|
| 1 | S1/P5 isolate trial state through commit or abort | Prevents uncommitted text, authority, or events from escaping |
| 2 | S1/P2 adopt and measure the two reachability relations | Gives A3 an exact implementation and exposes its width cost |
| 3 | S2/P5/P7 specify ID-run and gap preconditions | Makes conflict decisions predictable and protects concurrent text |
| 4 | Q5/P4 use age and verify recovery against the pinned repository | Removes custom cryptographic framing from an irreplaceable key |
| 5 | S2 §1 publish digest vectors and retry across CLI restart | Preserves request identity after a lost reply |
| 6 | S1/P2 share pure rules and retain independent past/fixpoint paths | Reduces drift while preserving a meaningful oracle |
| 7 | P6 bind rendezvous to the database instance and bound reader lifetimes | Handles restored copies and slow subscribers |
| 8 | S2/P8 test the typed client boundary and make P0 diagnosis conditional | Removes speculative schema and investigation work |

#### Claims I could not verify

- Production index size, redb page-write amplification, and latency on real wide DAGs. The exhaustive six-node check covers query logic. End-to-end A3 still needs kernel and cold-load counters.
- Comparative whole-host RSS for Tokio, smol, blocking threads, or HTTP over Unix sockets. I also did not measure the root-unlock peak alongside this host.
- An independent audit covering the exact Rust age implementation and scrypt path P4 would ship. The format specification and interoperability are verifiable separately.
- macOS/Linux behavior of the proposed rendezvous and live-rollback designs. I ran the in-memory DAG experiment only. Repository builds, daemon races, crash tests, and interoperability tests remain implementation evidence for P2–P7.

## 3. Round 2: Codex's answers to D1–D5 (verbatim)

The question brief was D1, the wire; D2, the cost of the reachability index; D3, `age` and the work factor; D4, trial isolation; D5, other errors.

#### D1　IPC 分帧

**AGREE**。Phase 2 就在 Unix socket 上跑 WebSocket。`tokio-tungstenite` 的握手接受 `AsyncRead + AsyncWrite + Unpin`，启用 `handshake` 即可，无需 `hyper`。短长度前缀省一次 Upgrade，也少一个依赖，但共用分片、消息限额、关闭处理和客户端会话更有价值。两端仍各自鉴权，本地查 peer UID，远端按 ADR 0024 建立认证会话。诊断可用 `websocat` 的 `ws-c:unix:`。具体内存代价是 `tungstenite` 默认每连接预分配 128 KiB 读缓冲，P6 可从 4 KiB 起测。[握手源码](https://github.com/snapview/tokio-tungstenite/blob/v0.28.0/src/lib.rs) · [依赖与特性](https://github.com/snapview/tokio-tungstenite/blob/v0.28.0/Cargo.toml) · [缓冲配置](https://github.com/snapview/tungstenite-rs/blob/v0.28.0/src/protocol/mod.rs) · [websocat 手册](https://github.com/vi/websocat/blob/master/doc.md) · [ADR 0024 决议 2](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:58)

建议**每条重组后的 JSON 文本消息上限 2 MiB**，单个 WS 帧也限 2 MiB。G9 限的是 **op 正文**。完整账本帧最大为 `4 + 1,048,576 + 64 = 1,048,644` 字节，base64 后恰为 **1,398,192** 字节。一条最大 op 连同 JSON 有余量。多 op 请求若需跨消息，分片共用 request ID 和整单 digest，设请求总字节上限，收齐后一次结算。[B5 G9](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:57) · [账本帧布局](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:119) · [RFC 6455 §10.4](https://www.rfc-editor.org/rfc/rfc6455.html#section-10.4)

#### D2　可达性索引

**REFINE**。S1 应在接纳时建立覆盖全仓的精确 `ledger_past` 索引，并给文本和树的 own-DAG 单独建立 `replay_past` 索引。我修正上一轮的物理表示建议：**分叉时共享父版本的链端点表**。

B6 正式记录中，12 个交互生成器含预热共发出 **29,941** 个 op，其中 **3,225 个（10.77%）**有多个 own-DAG 父节点。这个计数不能直接换算成索引行数。按每 op 的 `(chain, position)` 占 16 B、每条跨链变化用四个 `u64` 占 32 B 估算，若一个 op 推进三条其他链，就是 **3 行、112 B/op**，未计 redb 页。[B6 正式计数](~/gitclone/Deve-Notebook/docs/research/2026-12-01-b6-spike2-official.json:669) · [生成器计数口径](~/gitclone/Deve-Notebook/crates/deve-proto-bench/src/spike2/load.rs:189)

更大的成本出现在**新链继承旧端点**。我用上述 op 数和合并数做了内存对照：8 个文档均分 3,225 次两路分叉再合并，其余 op 线性续接。按上一轮“只能续接直接依赖中的链尾”算法，平铺表示产生 **654,877 条跨链行，平均 21.87 行、716 B/op**。这是合成拓扑的计数，正式 B6 没有测该索引。建议把**平均超过 4 条跨链行/op**（128 B 跨链载荷）定为切换到共享表示的阈值。这个对照已越线，因此我会直接采用持久化稀疏前缀表：分叉复用父根，合并逐链取最大值。P2 再测真实页写入。[链覆盖原理](https://element-hq.github.io/synapse/latest/auth_chain_difference_algorithm.html)

治理前沿可加速授权。沿两类依赖传播前沿，每个 `(grant, 治理链)` 只需记最早撤销位置。但一般可达性还有两个非锚点用途：文档创建可经 grant 间接到达；`grant` 字段指向普通 op 时，必须先查它是否在过去，才能区分 `GrantNotInPast` 和 `NotAGrant`。锚点还可跨文档。若首次遇锚才回填，或按 Lamport 深度剪枝，固定大小的锚仍可能访问任意长的历史；硬截断则会误判。预建精确索引可将锚点检查限定为 `O(|F|d + |F|²)` 次成员查询，`d` 为直接依赖数。[B5 §B.3–B.4](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:323) · [A3 计数定义](~/gitclone/Deve-Notebook/docs/work/2.md:133)

**创建文档查 `ledger_past`。** 显式需要 own-parent 成员查询的是阶段 9 的 `Revert` 目标，以及阶段 11 树 `Move` 的已有子节点和新父节点。文本范围和 `EmptyUndo` 也由内核按 replay 版本判断。`rvL` 正好区分两种过去：目标仅经 `auth_deps` 到达，结果为 `InvalidRevert`。[B5 各类 op 的检查](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:286) · [创建检查](~/gitclone/Deve-Notebook/crates/deve-ledger/src/views.rs:122) · [Revert 检查](~/gitclone/Deve-Notebook/crates/deve-ledger/src/views.rs:156) · [ledger.rs 的树检查](~/gitclone/Deve-Notebook/crates/deve-ledger/src/ledger.rs:200)

#### D3　根密钥

**REFINE**。选 **(a) `age` 0.12.1，仅由 `apps/deve` 的 owner CLI 调用**。Claude 对 beta 标记和非可选依赖的判断成立。同一可执行文件包含 host，二进制增量应实测；KDF 内存只在解锁进程支付。(b) 即使只支持 scrypt，仍须正确实现 header MAC、分块认证和末块检查。(c) `ssh-key` 可行，但指定的 AES-CTR 没有认证标签，注释或 sidecar 还需恢复绑定约定。(d) 则由项目长期维护整个密钥容器。对 v1 无法轮换的根密钥，我更看重独立 Go `age` 能恢复备份。加密载荷放 seed 和 descriptor，恢复时核对派生公钥与受信 `RepoId`。[age 包与依赖](https://docs.rs/crate/age/0.12.1) · [age v1 格式](https://age-encryption.org/v1) · [OpenSSH 密钥格式](https://github.com/openssh/openssh-portable/blob/master/PROTOCOL.key) · [OpenSSH 密码表](https://github.com/openssh/openssh-portable/blob/master/cipher.c) · [B5 的仓库绑定](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:302)

**建议新建统一写 `logN=17`，768 MB 共机解锁硬上限 17，独立 owner 设备读上限 18。** age 使用 `r=8,p=1`，17 和 18 的主数组分别为 128、256 MiB。若 host 接近 B6 的 600,000,000 B 线，加一次 KDF 就分别达到 734,217,728 和 868,435,456 B；D40 总额是 768,000,000 B。共机按一次并发解锁预算，超限在昂贵派生前返回明确错误。Go `age` 默认写 18，这类备份可在 owner 设备恢复或重封装。[Go age 参数](https://github.com/FiloSottile/age/blob/main/scrypt.go) · [Rust 解密上限](https://docs.rs/age/latest/age/scrypt/struct.Identity.html#method.set_max_work_factor) · [B6 容器与峰值](~/gitclone/Deve-Notebook/docs/work/1b-b6.md:305)

#### D4　试运行隔离

**REFINE**。单论正确性，**(i) 独占试算、失败后驱逐已改动副本**最简单。实际落地我选 **(iv) 有总预算的小副本克隆，大副本按需驱逐**。单 op 且无后续唤醒时，内核 `apply` 自身失败会保持副本原状，无需驱逐。多 op 时，小副本在私有克隆上执行；大副本由 writer 独占，只有先前 `apply` 成功而整单最终失败才需重建。读者继续使用已提交的 viewer 和 Frontier，下一次依赖该内核的操作可能要等。B6 冷读 p95 为 10.1 ms，最长为 220.5 ms，这个差别值得保留。[单次 apply 契约](~/gitclone/Deve-Notebook/docs/work/1b-b6.md:395) · [冷读分布](~/gitclone/Deve-Notebook/docs/research/2026-12-01-b6-spike2-official.json:285)

**(ii) 只能预检。** 例如第一条合法插入，第二条以它为父、签名和授权都正确，却删除越界。第二条在阶段 11 才报 `OutOfRange`。`EmptyUndo`、树的 `UnknownNode`、`NotADirectory` 也可能晚失败，阶段 12 还可能 hold。批内依赖只能暂认，最终须保持 ADR 的拒绝、限额、缺依赖优先级，并隔离被唤醒的副本。[B5 阶段 7–12](~/gitclone/Deve-Notebook/docs/work/1b-b5.md:224) · [ADR 0024 整单结算](~/gitclone/Deve-Notebook/docs/adr/0024-remote-client-mode.md:198)

**(iii) 单截事件日志不能回滚。** Eg-walker 同时修改可见文本、frontier、旧事件的撤销计数、intent 索引和 walker 状态。完整 savepoint 需要覆盖这些可变结构。上述方案可用现有 `Clone` 和单 op 契约实现；若引入内核 savepoint，须做性质或差分测试及跨模型审查。P2/P5 对账本与历史的门槛本来就适用。[EgWalkerText 状态](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker.rs:364) · [事件存储的原地更新](~/gitclone/Deve-Notebook/crates/deve-crdt/src/text/egwalker/store.rs:481) · [AGENTS.md](~/gitclone/Deve-Notebook/AGENTS.md:25)

#### D5　其余勘误

**DISAGREE**。独立意见里有两处先例应改写。`git merge-file` 遇到重叠冲突时，默认产出带标记的合并结果，并用退出值报告冲突；Deve 签名前保留草稿是自己的产品决定。Tailscale 的 `WatchIPNBus` 在普通 HTTP 响应上连续编码并 flush JSON，可作为长订阅的先例。D1 采用 WebSocket 的依据是 Deve 已承诺共享本地和远程客户端。[Git 手册](https://git-scm.com/docs/git-merge-file) · [Tailscale 服务端实现](https://github.com/tailscale/tailscale/blob/main/ipn/localapi/localapi.go#L839-L876)

**未验证项。** 本轮在 `2824c3a13` 只读核对。尚无正式 B6 DAG 上的索引行数与 redb 物理写放大、WebSocket 空闲 RSS、host 与解锁 CLI 联合峰值、项目备份双向互通结果，以及大副本拒绝后的生产延迟。也未核实覆盖 `age` 0.12.1 所选路径的独立审计。

| Item | Settled design | What S1, S2 or P-items must say |
|---|---|---|
| D1 | Unix socket 上使用 WebSocket，重组消息限 2 MiB | S2 定整单限额与结算边界。P6 测最大合法 op、分片累计超限和空闲连接内存 |
| D2 | 接纳时建立精确 ledger 与 replay 索引，共享链端点 | S1 写明两种边、查询界和 4 行/op 切换线。P2 测 B6 热流、重复分叉合并、跨文档锚及物理页写入 |
| D3 | CLI 使用 age；新建 17，共机读至 17，独立设备读至 18 | P4 测 Go `age` 双向互通、超限拒绝、仓库绑定和共机峰值 |
| D4 | 有预算的私有克隆，失败时仅驱逐已改动的大副本 | S1/P5 覆盖晚拒绝、hold、唤醒及提交结果不明；验证同一存活 host 的下一次读、写和订阅 |
| D5 | 修正 Git、Tailscale 的先例描述 | S2 直接陈述 Deve 的冲突与会话契约 |
