# Architecture audit, 2026-12-22

> Historical record. For current scope and status see [README.md](../../README.md).

- **Asked for by** the owner: audit the whole architecture, then give advice and changes.
- **By** Claude (Opus 5.6), at `80b57afdb`. It read the architecture, roadmap, ADRs, decision log, Phase 2 plans and crate code. Nothing here is decided. Proposals wait for the owner.
- **Reviewed** by two fresh Opus subagents, the same model family as the author (D92): [the claims](review-claims.md) and [the adoption candidate](review-adoption.md). The first round found five blockers. In the second, the adoption candidate passed, and the claims were blocked once more, by the anchor figures the first report had supplied. The author corrected those and checked them against `encode.rs`. No third round has run, since the owner decides on one after a second blocker (stop rule).
- **Labels.** *Observed*: read in the repository or measured. *Inferred*: reasoning from it. *Unverified*: needs a model, a study or a measurement.

## Verdict

The base is sound: signed ops in per-document DAGs, validity that depends only on bytes and causal past, one writer per repository, one-way crate dependencies, and an in-memory ledger as the test oracle. No finding asks to undo Phase 2 work.

The risk lies ahead. Several product promises need something Op v1 cannot say. Each is deferred to "a later rules version" on its own, and the most important of them, partial adoption, is due in Phase 4 without a working design.

| # | Finding | Severity | Decide by |
|---|---|---|---|
| 1 | Format needs have no plan for which version carries which; anchors that grow with the repository are one of them | High | Before Phase 3's spec |
| 2 | Partial adoption, the core of the product, has no working design | High | Start the model now |
| 3 | Images and other files have no place in the model | High | Before Phase 3's spec |
| 4 | After a sync, history shows arrival times | Medium | Before Phase 5's spec |
| 5 | A local agent can act as the person | High | Before Phase 4's spec |
| 6 | How much typing makes one op is undecided | Medium | Before Phase 6a's spec |
| 7 | Several repositories on one server are left open | Medium | Before Phase 5's spec |
| 8 | Each hot document is held twice in memory | Medium | With P5-7's figures |
| 9 | Reading a cold document replays its whole log | Medium | In Phase 3's spec |
| 10 | Gaps in the roadmap | Low | At their phases |
| 11 | Weight of test seams, prototypes and work specs | Low | P8 |

## 1. Which version carries what

**Observed.** Op v1 is frozen. ADR 0025 §4 and `1b-b5.md` ("Not in Op v1") list what it leaves out. They give no phase, and some needs are in neither list:

| Need | First needed | In those lists |
|---|---|---|
| Adoption receipt, `ADOPT` capability; perhaps a new decline op (finding 2) | Phase 4 | yes (D33), without the decline op |
| Epochs, seals, archive receipts, undo horizon, bound on a stolen key | Phase 5b | yes (D31) |
| Verifiable snapshots for remote reads | After release | no; ADR 0024 decision 5 |
| Root-key rotation | Before release | yes (G6); no phase in the roadmap or `epochs-v2.md` |
| Delegated grants: only the root issues grants, so each agent credential would need the root key (inferred) | Phase 4 | yes |
| Per-document grant scope | Phase 4 or 5 | yes |
| Branch names and a proposal's review state | Phase 4 or 5 | yes (G4) |
| Anchors that do not list every document | Phase 5b | no (below) |
| Files that are not documents | Phase 4, if they are tracked | no (finding 3) |
| Time of writing | Phase 5 | no; only "wall-clock validity" is excluded (finding 4) |
| Review marks on external edits; comments that move with text | Phase 3; Phase 6 | no; ledger or device-local is open |

**Anchors grow with the repository.** `anchor.create` signs the whole base as the anchor's frontier, and names the same heads again in `auth_deps`, because the frontier must lie in the anchor's past. That is 64 bytes per document head, unless one head's past covers another. No base may contain an anchor (S2 §2.7), so the next anchor lists every head again. At 10,000 documents that is about 640 KB each, and past about 16,000 documents a repository-wide anchor cannot be signed. S2 §5.6 gives about 32,000 heads. That is B5's bound, which lets `auth_deps` reach the frontier through other ops; the product's command names every head and stops at half of it. Anchors are the boundaries for reclaiming history (D6), so Phase 5b inherits this. P1's small later anchors came from a grant its input placed after each anchor; the product does not do that.

**Inferred.** Every version costs a decoder, a validator, vectors, a review and an upgrade path. Items decided one at a time risk a third and a fourth version before release.

**Proposal.** Extend the list in ADR 0025 §4 with the missing needs and a target for each: the version that carries adoption, the version that carries epochs, or never. Two versions before release look right, since epochs need their own protocol model and should not hold up Phase 4. The adoption version would then ship first and take number 2, while D31 and `epochs-v2.md` call epochs "rules v2", so the names need a correction.

## 2. Adoption

**Observed.** Two designs failed cross-model review (D33). `adoption.md` places the work right before Phase 4's spike 4, and Phase 4 is the first daily usable milestone.

**Proposal.** Start the model now, beside Phase 2, and give it this candidate first:

- The reviewer declines unwanted parts on the proposal branch, with control ops that name exact ops. v1's `Undo` names a whole intent, so this is a new form.
- A receipt adopts the proposal's version by its frontier, not by a list of ops.
- Bringing a declined part back is a `Revert` of the decline.

**What a scratch model showed** ([scripts](adoption-model/), run by the reviewer and again by the author). It covers text order, undo, branch views and receipts, with a small tree replay for item 9, and reproduces the undo spec's fixtures E2, E3, E8, E10, E13, E14 and E18. It is not exhaustive. Rows marked † are derived from the specs, not run.

| Case | Result |
|---|---|
| Spike 4, paragraphs in two ops | Reaches the required text at every step, with the `Revert` of the decline in place of the gate's "merge in full" |
| r2 item 3: keep a deleted character's identity | Solved: the original character returns |
| r2 item 4: undo finds nothing † | Solved for that history |
| r2 item 5: a peer sees the decline without the receipt | Solved for that history |
| r2 item 9: a decline overrides a person's move | Solved at adoption; **remains** when a decline is reverted late |
| r2 item 10: receipt size † | At least one head per touched document, instead of one ID per op |
| **Both paragraphs in one op** | **Fails.** One `doc.edit` splice is one `Insert`, and a decline cannot name half of it |
| **An op that arrives after the receipt** | **Fails if the receipt closes the proposal.** The op is stranded, and rewriting it can show the text twice |
| Two concurrent decisions; an edit at a restored paragraph's start | **Remain** |
| The undo horizon; permission to adopt a control op † | **Remain** |

**So the candidate must also say:**

- how an edit is split. Splitting by the host at paragraph boundaries covers inserts, deletes and replacements. A decline that names a character range covers only inserts: S2 puts a replacement inside the deleted run, so a kept half ends up in the wrong place;
- that a later receipt may extend the same proposal, and never cancels a decline;
- that a `Revert` which shows declined agent text on `MAIN` needs `ADOPT`, not only an undo right;
- who is shown as the approver of a restored part, which spike 4 checks;
- which `MAIN` heads the reviewer saw. Otherwise a concurrent edit can change the adopted result unseen;
- that the receipt takes only the proposal's own ops, and that the reviewer sees adopted control ops that act on `MAIN` text;
- what happens to parts that depend on a declined part, in text and in the tree;
- how an adoption is undone as one action;
- when the proposal stops holding its history against reclaim. *Unverified.*

The minimum suite of `adoption.md` should gain the histories with one `Insert`, one `Delete` and one replacement for both paragraphs.

**Independence.** The model can run beside P5 and P6 only as a standalone package outside the workspace, as `tools/acceptance` is. A new workspace member would change the inputs of recorded acceptance passes, and D93 will edit `deve-crdt`.

**A dependency to record.** P6's argument for visible heads uses "a parent path cannot leave a branch and return" (`2-p6.md`, part 7). A design that brings proposal ops themselves onto `MAIN`, this candidate included, breaks it. That code then needs revisiting in Phase 4.

## 3. Images and other files

**Observed.**

- `NodeKind` has only `Dir` and `Doc`, and the decoder rejects any other kind.
- ADR 0022 leaves attachments to a separate decision, but also requires that a relative image in the repository loads after its checks. The embeddable-libraries joint record ties attachment identity to 6a's design or an earlier need. `docs/architecture.md` and the roadmap do not mention attachments.

**Inferred.**

- An image stays on the disk it was put on. A second device, or a browser whose server does not hold the file, cannot show it.
- Phase 3 meets this first: when the ledger renames, moves or deletes a directory, the projection must do something with the untracked files inside it.

**Proposal.** Split the question in two:

- **Phase 3's spec** needs a rule for untracked files in a directory that the ledger moves or deletes. No format change.
- **Tracking them** needs a node kind that names content by hash, with the bytes stored and synced outside the op DAG. This is a new first-class concept, so it needs an ADR. The bytes cannot be rebuilt from the ledger, which touches invariant 1, and the ADR must say how an updated image is recorded. It would go into the adoption version.

The alternative is to state that Deve tracks Markdown only and the user syncs other files.

## 4. Time of writing

**Observed.** Ops carry no wall-clock time. This is a stated choice (`2.md`: "Times shown are local receive times, marked as such"). The store sets `received` from the local clock when an op is delivered. The UI plan shows author and time on hover.

**Inferred.** For local writing the two times agree. After Phase 5, a device that syncs a year of history shows the day of the sync for all of it, as does a device restored from a peer. No text states this consequence.

**Proposal.** Sync carries the origin host's receive time as unsigned, informational metadata. Op bytes stay as they are, but S1's stored record and the sync protocol change, and Phase 5 must say which time wins when peers disagree. A signed, claimed time can join finding 1's list. Neither may ever decide validity.

## 5. A local agent can act as the person

**Observed.**

- Every process of the same OS user is trusted, and the default session binding needs no proof (`2.md` Q6; S2 §1.2). This is a sound boundary for IPC.
- Phase 4 plans agent credentials issued by the host (architecture §7, ADR 0027 G). A session bound to another key has no author and submits signed entries only.
- No text says what happens when an agent ignores its credential and runs the CLI.

**Inferred.** An agent with a shell can run `deve`, and the text is recorded as the person's. It could also approve its own proposal. On one machine, attribution and review depend on the agent's cooperation, while the product shows them as facts.

**Proposal.**

- State the limit in architecture §7.
- Phase 4's spec makes the credential the path an agent gets by default, through the MCP server and the skill.
- Approval needs the person. The device key's grant leaves out `ADOPT`, and a separate key signs receipts after a passphrase or the platform's user check. On Apple hardware the Secure Enclave has no Ed25519 key, so it could at most wrap a software key.

This protects approvals. It does not stop a hostile process from writing to `MAIN` as the person.

## 6. The unit of typing

**Observed.**

- The store spec (`2-s1.md`) assumes one request per keystroke. The undo spec calls "a typing burst" one intent. No text fixes the unit. `Insert` already carries a run of text, so no format change is needed.
- [Store size](store-size.md), all bytes in tables: 1,184 per op for the imported trace S1, 1,898 for the trace C2, and 2,431 per op added through commands, which also write request records.
- The public automerge-paper trace has 259,778 edits ([script](typing_groups.py)). Joining up to 10 adjacent inserts, or up to 10 adjacent deletes, into one op gives 32,763 ops, 7.9 times fewer. Every typed character is still recorded.

**Inferred.** At one op per keystroke, that document of 105 KB would take 0.3 to 0.6 GB. Expect more than the low end, which has no request records. Nothing is reclaimed before Phase 5b. Grouping also divides the number of fsyncs.

**Limits.** The grouping ignores time, so it is a proxy, and the figures are not acceptance results (D68).

**Proposal.** Phase 6a's spec fixes a rule:

- echo locally at once;
- never join an insert with a delete, so that the history stays complete (D2);
- close a group on a pause, a cursor move, any command, or a bounded age. The age is the text a crash may lose, so the rule must fit D26 as narrowed by D30;
- say what an open group does when the connection drops, where ADR 0024 lets only the open composition commit.

## 7. Several repositories on one server

**Observed.** One host process serves one repository. Q10 names one host for several as the alternative, and the Phase 2 research keeps it possible: the engine has no process globals. The 768 MB target covers one host (`2-p6.md`, O10). No phase owns the question.

**Inferred.** Two or three repositories mean as many caches, replica budgets and runtimes, and the target no longer holds.

**Proposal.** Phase 5's spec chooses between one repository per server as a stated limit, small budgets per host, and one process with a shared budget. The last reopens Q10 and gives up S1's isolation of failures.

## 8. Two replicas per hot document

**Observed.** The ledger keeps a judging replica of each hot document and the core keeps a view replica, both of the same kernel type. D86 (4) defers sharing until P5-7's figures. It asks for a proof that both agree, and notes that sharing amends D79.

**New angle, inferred.** While a document has no op outside `MAIN`, both replicas hold the same ops. The core could borrow the ledger's replica read-only, and one authority would remain instead of two that must agree. Documents with open proposals keep a second one.

**Unverified.** Rollback during a trial, and the saving.

## 9. A derived current text

**Observed.** Every load of a long document replays its log. D93 will help commands on a stale base, not first loads. Projection, the read-only browser view and search will all need the current text of many documents.

**Proposal.** Phase 3's spec considers a derived, rebuildable table of current text per document, with the frontier it belongs to. It is never primary and never used for judging.

## 10. Gaps in the roadmap

- **Search** is in Phase 9 only, although a notebook is hard to use daily without it. A plain scan over finding 9's table may be enough for Phase 4.
- **Links after a rename.** ADR 0022 leaves rewriting to a later decision that no phase owns.
- **Accessibility.** The architecture and roadmap do not mention screen readers. A self-drawn UI gets no support for free, so Phase 6a's interfaces must leave room for it.
- **An early window.** Phase 4's milestone is a CLI. A plain source-mode window on macOS would let the owner use Deve daily sooner. It would amend D59, which allows only a library subset before Phase 6, and it would precede the live view that D20 puts first.

## 11. Weight

**Observed.**

- `crates/deve-ledger/src` has 535 `cfg(…)` uses naming `testkit` or `store-metrics`; no other crate's source has more than 57.
- `deve-proto-bench` has 29,249 source lines, more than any product crate, and every workspace gate builds it.
- P5's spec has about 39,700 words, P6's three files about 46,400.

**Proposal, at P8.**

- `docs/design/core.md` is already due (D43 Q2). Make it the short current contract, and treat `docs/work/2-*.md` as history from then on.
- Take prototype code that no acceptance row runs out of the workspace.
- Put the ledger's test seams behind fewer hook points.

D89 settles the acceptance matrix, and this audit does not reopen it.

## Checked and found sound

- Crate directions match the architecture.
- The in-memory `Ledger` is used only by tests and benches.
- Any panic aborts the host, so an unwinding thread cannot close the store in a bad state. ADR 0027 already covers what this means for an embedding app.
- The single engine thread is a known trade-off.

## Not checked

- The CRDT and settlement proofs were not re-derived. This audit relies on their tests and earlier reviews.
- Performance was not measured.
- No outside implementations were compared.
