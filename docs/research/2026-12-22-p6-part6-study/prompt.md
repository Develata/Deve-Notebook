# Design study: P6 part 6, reads, versions, tokens and the identity seam

> Historical record. For current scope and status see [work/2-p6.md](../../work/2-p6.md).

You are an independent design reviewer. Read the repository (read-only) and answer five design questions. Do not edit, build or test anything. Form your own view from the code and the signed texts; the options below are listed in no order of preference, and none is endorsed.

## Repository

`~/gitclone/Deve-Notebook`, branch `main` at `32854d58e`. Read first:

- `AGENTS.md`, `docs/architecture.md`;
- `docs/work/2-p6.md`: "The host's side", "Versions, pages and tokens", "The next base", "Wide scopes", "`init` and the identity commands", "Limits", owner items O5 and O10, "Not verified" (G19), D2 of part 4, D81;
- `docs/work/2-s2.md` §5.6 (references to a Frontier, registration, the 524,287 limit) and §2.1 (containment);
- `docs/work/2-s1.md` §11 and Q-S1-4 (the anchor check report);
- `docs/acceptance/README.md` and the rows `ipc_next_base_registration_bound`, `ipc_next_base_reply`, `ipc_next_base_unavailable`, `ipc_frontier_cache_bound`, `ipc_anchor_check_report`, `ipc_token_damaged`, `ipc_wide_scope_read`, `ipc_init_*`, `ipc_adopt_author` in `docs/acceptance/flows.toml`;
- `crates/deve-core/src/{read,version,engine,cache}.rs`, `crates/deve-model/src/frontier.rs`, `crates/deve-model/src/wire/`, `apps/deve/src/host/`, `apps/deve/src/{identity_store,entries,init}.rs`, `apps/deve/src/{entries,init,launch}/`, `crates/deve-ledger/src/store/{settlement,probes,identity,requests}.rs`.

## What part 6 builds

The host serves reads over IPC with fixed versions, page tokens and host-held version references (`frontier_ref`), the next base of a committed command, and `init`'s identity commands through the host. The project's standing rules: each piece of state has one authority and others copy or ask; high cohesion, low coupling, simple design; memory matters (server target 768 MB); a signed text is not reinterpreted silently.

The planned authorities: core computes a version's head set and judges a position inside a listing; a registry on the host's engine thread holds the sets it has issued, with their references, eviction and budget; the host encodes, decodes and checks page tokens; core never sees a token.

## Questions

**Q1. How does core page a read whose continuation comes from the wire?** Today core's reads take an in-process `PageCursor` that owns the whole version (`Frontier`, a `BTreeSet<OpId>`), the query and a position.
- (a) Core's read methods take the version and a typed position, and return the next position. The host alone binds a token to the method, its arguments and the version. `PageCursor` leaves the wire path.
- (b) Keep `PageCursor` and add a public constructor that resumes it from a version and a position.
- (c) Something better.
Say who checks what, what each page costs for a wide version (up to 524,287 heads, or wider when the host issued it), and what happens to core's present callers and tests, `crates/deve-proto-bench` included.

**Q2. In what form does the registry hold a set?** (a) A sorted compact `Box<[OpId]>`, from which a `Frontier` is rebuilt for each call that needs one. (b) A `Frontier`, charged by an estimate of its node overhead. (c) Something else, such as core reading from a sorted slice or a shared handle. Look at how core uses the version: view cache keys, `for_frontier_l`, containment, `maximal_l`. Give the memory held, the transient memory, the time per page, and whether the charge can be exact.

**Q3. G19: what proves a next base wider than 524,287 heads?** The row `ipc_next_base_registration_bound` states the literal width, and line "The construction of a next base wider than 524,287 heads (G19)" in "Not verified" says that part 6 builds it through the engine.
- Find the cheapest **legal** construction at the literal width through the public write path. Consider at least: an `undo.intent` over an intent that edited many documents; a base of up to 524,287 registered heads to which one ordinary command adds a head; many concurrent heads in few or many documents; ops delivered in large signed entries, not one commit each. Check in the code that each step is allowed (intent rules, containment, representability of the base, entry and frame limits, tree and text costs, `next_base`), and estimate ops, entries, time and peak memory. Say which figures you derived and which you guess.
- Then say whether the literal test belongs in part 6's own heavy (`#[ignore]`, release) suite, or whether a test with a small injected limit suffices now and the literal one runs later, and whether the second would change what a signed row says.

**Q4. In whose types does the identity seam speak?** `IdentityStore` returns ledger types (`Receipt`, `Settlement`, `RequestStatus`, `IdentityCut`, `StoreError`). Part 6 adds an implementation over IPC, and the signed text says that the product then uses only that one.
- (a) Keep the seam's types; the IPC implementation rebuilds the ledger values from the wire answers.
- (b) Give the seam a small vocabulary of its own that both implementations can state truthfully.
- (c) Something better.
Check field by field whether the wire receipt can produce a `deve_ledger::store::Receipt` without inventing anything (`detail_tag`, `detail_bytes`, `inline_detail`, `inline_ops`, `fingerprint`), and which `StoreError` a lost connection, a host that cannot start, an unsupported protocol or a recorded refusal would become. List what the callers (`entries.rs`, `entries/batch.rs`, `init.rs`, `init/record.rs`, `identity_tests`) really read, and size the change of each option.

**Q5. The anchor check report.** The ledger offers the total time of a settlement's anchor checks. The signed text says "An anchor check that takes over 2 seconds is logged with its request ID and duration".
- (a) The host logs when the total passes the threshold, and the log calls it a total.
- (b) The ledger also reports the longest single check.
- (c) Something better.
Say whether (a) stays within the signed text.

Also: **anything in these texts and this code that would make part 6 fail or need an owner's decision and that the five questions miss.** Look in particular at error order, at a continuation after a commit or a restart, at the memory one client can make the engine thread hold, and at a second owner of some state appearing by accident.

## Report

For each question: your recommendation first, then the reasons with `file:line` evidence, the strongest argument against it, and what would change your mind. Separate what you verified in the code from what you infer. Mark each point as: settled by a signed text; a mechanical choice; or a real choice that the owner should make because it changes signed text, an observable behaviour, a public contract or a memory promise. Be concrete and brief; no general advice.
