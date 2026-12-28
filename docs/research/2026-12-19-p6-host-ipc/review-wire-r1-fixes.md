> Historical record. For current scope and status see [work/2-p6.md](../../work/2-p6.md).

> Record. What each finding of the [first review](review-wire-r1.md) changed in the [wire document](../../work/2-p6-wire.md), in the examples and in the checker, 2026-12-20. "Control" names entries of `wire/controls.py`; those that begin with `r1` are the review's own cases. A control counts only when the rule it breaks is the one that reports it.

**All findings are accepted, B3 in part.** Nothing in P6, S2, P4b, P5 or `flows.toml` is amended yet (V3).

## Blockers

| # | The document | Examples | Checker and controls |
|---|---|---|---|
| B1 | "Multipart writes": each part has a place; an assembly never holds more than it declared; `Gap` also for a part beyond the last; `PartTooLarge` over the part's place; a short part comes out as `Incomplete`. The same four checks for both kinds, in one order. W17. | `write.part.extra`, `.past-total`, `.short`, `write.finish.short`, `write.begin.65-parts`, `.widest`, `frontier.part.past-total`, `frontier.two.*` | `host.py` holds one assembly and charges it at `begin`. Controls: an assembly that forgives a gap, with a wrong progress, that outlives its break; a part one byte short; `r1` `Gap` leaves the assembly |
| B2 | "Streams", "Once either has answered, a failure is a push": three codes, each with its cause; a storage failure is the fatal Close. The client's step when a wide version's ref expires before it has the heads. W5, W6. | `stream.reset.versions`, `.snapshot`, `.snapshot.exact`, `.commit`, `stream.resume.evicted`, `frontier.heads.expired` | The model subscribes, builds and charges. Control: a reset one byte early |
| B3 | "The staged size": one sum that both ends compute from the messages, each entry charged its widest variant, so it also bounds the decoded storage. See below. W16. | every `snapshot.end` (`bytes`), `stream.reset.snapshot.exact`, `stream.reset.commit` | The model computes it. Controls: `r1` a snapshot's size, its parts; a staged size in the table |
| B4 | "The order of checks", the table of three sets: the bind call, the write calls (with `write.finish`), the settling calls. One `session.bind` per connection, whatever its answer (W20). | `session.bind.after-refused`, `.after-invalid`, `.after-finish`, `.after-part`, `.after-notification`, `.twice`, `fatal.finish` | The sets are compared with the model's. Controls: `r1` the write before a bind left out; a write call left out |
| B5 | "Around the messages": answers, then at most one Close; `StoreStopped` followed by the cause's Close; a Close on an idle connection; after either stop an unanswered write is open, and the client asks. The claim that it reads `unknown` is gone. | `fatal.*` (`fatal.queued` with its Close, `fatal.idle`, `fatal.finish`), `clean-stop` | Controls: `r1` a failed write without its outcome, a fatal error with another close; a read with an outcome; a stop whose cause is not its close |
| B6 | `StatusOutcome` has `RequestConflict`, the stable code. | `request.status.conflict` | Replayed |
| B7 | `BuilderDefect` is -32000, and only the engine's `CommandError::BuilderDefect`; every other defect of a builder stays `StoreCorrupt`. W14. | `row.BuilderDefect`, on a `doc.edit` | Its number, and that its call is an edit |
| B8 | `StartDetail.path` says which path; `EndpointReason` gains `Io`, and `NameInUse` every name that may not be replaced; a fixed table of remedies. W24. | `pipe.EndpointRefused.*`; `TooLong` with a path of 104 bytes | Each reason has one remedy, and a path's length is measured. Controls: `r1` a path called too long; a reason without a remedy; a system error without its number |
| B9 | — | `next-base.unavailable` now runs on a host whose sets hold one head; signed entries' refusals are sealed in their own form, with the failing op, and with no OpId after a framing fault; each tree code's detail shows its own cause; `history.list.kinds` and the anchor pages run on the store | `check_rejection`, `check_tree_detail`. Controls: `r1` a next base wider than it can be, an entry's refusal without its op, one sealed as a command's, an OpId for a frame that has none, a placed target called trashed, a history row under another op's ID, an anchor's token at the wrong height |
| B10 | "Checks". | 427 of the 584 examples are replayed. The rest are typed, and held to what the stores give. | New: `host.py`, a model of the host with no code of `gen.py`. Coverage comes from the rule that fired, not from a label (`covers` is gone). Each of the 18 rows of the review's table is a control named `r1`, pinned to the words of the rule that finds it. `--sweep` then makes every single change of a value, and of a table's row |

**B3, accepted in part.** The review is right that the first numbers were less than the storage, that a deletion was charged 8 bytes, and that the insert's text was counted twice. It also asks for a separate reservation of real memory. Instead the one sum is made large enough to be that bound:

- A Rust program with the fields of each element ([`wire/sizes.rs`](wire/sizes.rs)) printed `size_of`: `Run` 72, `Node` 96, `TextChange` 104, `TreeChange` 152 (aarch64, rustc's own layout; part 1 asserts them at compile time). Those are the table's numbers. A `Content` is 32 bytes and a snapshot part's 48, inside the 128 of a part.
- The client keeps entries in storage of exactly their size, so there is no spare capacity to charge. The message being decoded is in that connection's budget (P6, "Limits").
- The sum still depends on how runs and parts are cut. That is now stated: both ends count the same messages, and the host judges the parts it would send.

## Should-fixes

| # | The document | Examples | Checker and controls |
|---|---|---|---|
| S1 | "The params": one order for an object, a choice and a value, at every depth. `hello.version` is a field's own bound, so nothing after it counts. `PartData` is the assembler's. A tree name's rules are P5-0's, in each command. W1, W2. | `strict.first-field`, `.missing-before-duplicate`, `.element-before-order`, `.field-before-unknown`, `.choice-*`, `hello.no-version`, `.version-twice`, `.other-version`, `write.part.surrogate`, `bounds.name.*` | Controls: `r1` params judged by the client's order, two members of a choice as another rule, a lone surrogate refused before the assembler |
| S2 | "At `write.finish`": the decoder's order, as `command.rs` has it; counts and lengths before items; the bytes are canonical, so encoding again gives them. | `bytes.method-after-version`, `.method-after-length`, `.count`, `.repeated`, `.digest` and the other `bytes.*` | The model decodes, encodes again and compares. Control: `r1` the method judged before the header's end |
| S3 | — | `frontier.two.*` (8,193 heads), `write.begin.second` with `write.part.after-second`, `write.genesis`, `write.entry` (two parts, 1,025 ops) | One held assembly is the only state |
| S4 | "Reads": every page makes progress; an empty listing is one page; what a fragment repeats and what it must carry. "Tokens": a place has one position. | `history.list.filter`, `anchor.list.empty`, `tree.list.empty`, `view.get.empty-tree`, `view.get.no-docs`, the pages and fragments | The pages of one version join to the model's whole answer. Controls: a cut inside a run, and inside an alias, one character off |
| S5 | "Tokens": a position names the next thing to send, and part 6 turns it into the engine's cursor. "Reads": the order of a read's checks. `tree.resolve`: what the engine's errors still lack. W23. | `page.*`, `tree.resolve.invalid.unknown-base` | The model judges the position in its own listing |
| S6 | W8: the refs of one response are held together; a page ends before a row whose ref does not fit; a first row that does not fit is `ResourceExhausted:Versions`. `Version.frontier_ref`: how long it lasts. | `at.evicted`, `anchor.list.too-wide`, `view.get.too-wide`, `tree.list.page-2.by-heads` | The model evicts by a budget of heads |
| S7 | `stream.ack`: three checks, made on the connection. `stream.open`: one window is lowered to the cap, the total never lowers one. "Order on the connection". `stream.reset` needs no credit. W9, W10. | `stream.ack.*`, `stream.open.total`, `.window-cap`, `.credit`, `stream.close.*`, `stream.reset.commit` | Controls: `r1` a commit with the snapshot's cursor, an acknowledgement of what was not sent, a message's number; more sent than the credit |
| S8 | `branch.alias.resolve`: a longer name is found through the list. No new limit. W21. | — | — |
| S9 | "The order of checks", step 3: nesting deeper than 127 is `ParseError`; a lone surrogate keeps its identity. "Values": an integer is judged by its text. W19. | `envelope.depth`, `.too-deep`, `strict.range-long`, `.exponent-huge`, `.surrogate-names` | The parser counts its depth, and reads numbers as text |
| S10 | "The test host": the implicit `hello`, the store's filling by delivery, new connections, every budget a test host takes, what is volatile, the order of pushes. | A chain's links and `limits` are explicit. `stream.resume.generation` and `.prefix` each have one fault | `volatile` must be exactly the paths that can differ, and a chain's refs must match one to one. Control: `r1` a command with a clock it must not have, a generation with another's prefix |

## The rest

- **N1.** The column is "Constructed", an upper bound; `view.inclusion` is exact (1,381,696). The widest cases no longer hold repeated IDs, U+0000 in a tree name or unknown capabilities.
- **V1.** `Unavailable.count`, `request.detail.page` and the alias token's row are `u64`.
- **V2.** Open until parts 4 to 8, and said so in the document. The examples' `host` answers are derived twice, by `gen.py` and by the model, and neither is the engine.
- **V3.** The amendments of S2, P4b, P5 and `2.md`, and the rows of `flows.toml`, come after the owner's answers. They are part 0's last step.
- **The choices that the review found unnamed** are W17 to W25, or are listed under the table as spelling only.

## Found while fixing

- **The order of text changes** of one commit is the engine's: op by op. The document said only "in document order". The model had it wrong, and the engine's code (`events.rs`) decided.
- **`stream.commit.governance`** showed a second first grant on an initialized store, which is `InitLedgerNotEmpty`. It is `stream.commit.anchor` now.
- **A document's history row always has a `grant`** (B5 §B.4: the root key signs no such op), so the member is no longer optional.
- **The continuation of `branch.alias.list`** is 287 bytes since its row is a `u64`.

## Which examples changed, and why

Against `e189693af`, the last commit with the reviewed examples. 248 are as they were but for notes and labels, and 198 are new. The rest:

| Examples | Changed by |
|---|---|
| `session.bind*`, `row.host-session`: no `limits.challenge` | S10: the challenge is the fixture's |
| `session.bind.twice`: `AlreadySent` | B4 |
| `row.*`, `fatal.*`: another `request_id` | None: the numbers moved by one |
| `row.BuilderDefect`; `fatal.queued`'s Close | B7; B5 |
| `request.detail.*`: `page` is a string | V1 |
| `request.status.conflict` | B6 |
| `receipt.*` of a tree code: the detail; of a signed entry: `form`, `failing`, the fingerprint | B9 |
| `next-base.unavailable`, `request.detail`, `tree.resolve.ambiguous*`, `history.list.kinds`, `anchor.list.page-1`, `write.begin.budget`, `stream.resume.limit`, `stream.commit.unseen`, `stream.reset.snapshot`: from `codec` to `host`, so with the stores' own values | B9, S3, S6, S7 |
| `identity.grants.kinds`, `view.checkout.page-1`, `history.list.fragment-1`, `view.inclusion` | B9, S4: values that the stores' ops give |
| `view.get.no-docs` | W13 |
| `stream.open.*`: `bytes`; `stream.commit*`: `version` for `fingerprint` | B3; W15 |
| `stream.resume.generation` | S10: one fault only |
| `branch.alias.list.page-1`, `.page-2`, `.changed`: the token | V1 |
| `pipe.EndpointRefused.TooLong`, `.NameInUse` | B8 |
| `hello.capability`, `frontier.heads.expired`, `write.part.too-large` | A second capability, a plainer ref, the form of `fill` |

**Gone:** `stream.reset.` with five cursor codes (W5 leaves three codes); `stream.part.tree` (now `stream.commit.created`); `at.too-wide` (now `at.evicted`, `view.get.too-wide` and `anchor.list.too-wide`); `request.detail.detail` (now both pages); `stream.resume.AheadOfHead`, `.Evicted` and `.PrefixMismatch` (now `.ahead`, `.evicted` and `.prefix`, with a store's values).

**The reviewer's own values still stand** (section 5 of the review): the `doc.edit` digest, both OpIds, its receipt and next base; the stream's two prefixes and two versions, and the sizes of its pushes but for `commit.end`, which has the version now; the `tree.list` token byte for byte; the two-part entry's digest and receipt; the `BadSignature` receipt; the waiting entry's digest. One is replaced: the wide detail's receipt was `fb029844527560aa` and is `3f0dbbd4f4c7580b`, since its 2,100 IDs are now the numbers 1 to 2,100, which `fill` can make. With the former IDs the checker's routine still gives `fb029844527560aa`.
