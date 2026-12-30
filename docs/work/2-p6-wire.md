# Phase 2 P6, part 0: the wire document (`deve.v1`)

- **Status: settled on 2026-12-20 (D71, D72).** Part 0 of [2-p6.md](2-p6.md). The fourth review found no blocker ([record](../research/2026-12-19-p6-host-ipc/review-wire-r4.md), [what changed after it](../research/2026-12-19-p6-host-ipc/review-wire-r4-fixes.md)). A change to this document or its examples is a change to P6's spec.
- **What it fixes:** the JSON of every call, result, error and push between a client and `deve host`, and the state after every refusal. What a call means is S2's ([2-s2.md](2-s2.md)) and P6's, cited here and not restated.
- **The examples:** [`wire/examples.json`](../research/2026-12-19-p6-host-ipc/wire/examples.json), written by `gen.py`.
- **The checker:** [`wire/check.py`](../research/2026-12-19-p6-host-ipc/wire/check.py). It reads the tables of this document as the schema, replays the examples on a model of the host, and shares no code with `gen.py` (["Checks"](#checks)).

**How to read a table.** The checker parses them, so their form is fixed:

- `### Type`, `### Method` and `### Push` headings name what the next tables define.
- A `Field` table is a JSON object. `name?` is optional: an absent member means "none".
- A `Variant` table is a choice. A variant whose content is `—` is the JSON string of its name. Any other is an object with exactly one member, the variant's name. So `At` is `"tip"` or `{"anchor": "…"}`.
- `list<T>` keeps its order. `set<T>` is an array strictly increasing by decoded raw bytes. `[a..b]` bounds the number of elements, or the bytes of a `Text`.

## Values

| Name | JSON | Meaning |
|---|---|---|
| `bool` | boolean | `true` or `false` |
| `u8`, `u16`, `u32` | number | Unsigned decimal, in range. No sign, fraction or exponent. Judged by its text, of any length. |
| `u64` | string | `0` or `[1-9][0-9]*`, at most `18446744073709551615` |
| `Text` | string | Any Unicode scalar values. No normalization. |
| `OpId`, `NodeId`, `DocId`, `RepoId`, `ActorId`, `SignerKey`, `Digest` | string | 64 lowercase hex digits |
| `BranchId`, `IntentId`, `RequestId`, `Judgment`, `FrontierRef`, `Nonce` | string | 32 lowercase hex digits |
| `Bytes` | string | Canonical base64 (S2 §4.2) |
| `Bytes32`, `Signature` | string | Canonical base64 of exactly 32 and 64 bytes |
| `Token` | string | Canonical base64 of a token (["Tokens"](#tokens)). Opaque to a client. |
| `PartData` | string | To the params decoder, any JSON string, also one with a lone surrogate. The assembler checks it: what is not canonical base64 is `AssemblyBroken:InvalidBase64`. |

- **Strict both ways.** The host and the client refuse an unknown member, an unknown variant and `null`. A new member or variant needs a capability that the client asked for in `hello`. Phase 2 has none.
- **`params` is always an object,** `{}` when the method takes nothing. `result` is always an object.
- **What the host writes** is compact: no space outside strings, members in the order of the tables, an absent optional left out. Strings escape only `"`, `\` and the controls below U+0020: `\b`, `\t`, `\n`, `\f`, `\r`, and otherwise `\u00xx` in lowercase. This is **the compact form** that the size bounds and the tokens use. A client may send any legal spelling.

## Messages

| Message | Form |
|---|---|
| A call | `{"jsonrpc":"2.0","id":<call ID>,"method":<name>,"params":{…}}` |
| A result | `{"jsonrpc":"2.0","id":<call ID>,"result":{…}}` |
| An error | `{"jsonrpc":"2.0","id":<call ID or null>,"error":{"code":<number>,"message":<code>,"data":{"code":<code>,"detail":{…}}}}` |
| A push | `{"jsonrpc":"2.0","method":<name>,"params":{…}}` |

`<code>` is the stable Deve code of S2 §8, the same string in both places. `detail` is always an object, `{}` when the code has none.

### The order of checks

The host takes one message through these steps, and the first that applies answers it:

1. **Size.** Before a valid local `hello`, each message is limited to 64 KiB to bound waiting sockets. After that the limit is 2 MiB. The frame header or the sum of the fragments exceeding the limit causes `MessageTooLarge` with `id` null, then Close. A call pipelined behind a valid `hello` uses the second limit, even if both headers were read together.
2. **A binary message:** `InvalidRequest` (`Binary`), `id` null.
3. **JSON syntax** (RFC 8259): `ParseError`, `id` null. So is nesting deeper than 127 arrays and objects, counting the message's own. Check this on every path, including raw values and skipped members. An escaped lone surrogate is legal syntax. It keeps its identity, so two names that differ in one are two names, and step 10 refuses it in a value.
4. **One object.** An array is `InvalidRequest` (`Batch`), another value `NotObject`, a member name that occurs twice at the top level `Duplicate`. `id` is null in all three.
5. **The call ID.** With no `id` member the message is dropped, with no answer, whatever else it holds. An `id` that is not a string of 1–128 bytes of `[A-Za-z0-9._:-]` closes the connection with the reason `InvalidCallId`. An `id` still in flight closes it with `DuplicateCallId`. An ID is in flight until its response has been handed to the transport. Then it may be used again.
6. **The rest of the envelope:** a member other than the four is `InvalidRequest` (`Unknown`), then `jsonrpc` not `"2.0"` (`Version`), then a missing `method` or one that is not a string (`Method`).
7. **`hello`.** Before it has succeeded, any other method is `HelloRequired`. After it has, `hello` is `InvalidRequest` (`HelloRepeated`).
8. **The method:** `MethodNotFound`.
9. **The bind call and the write calls** (below) are marked here, also when a later step refuses them.
10. **The params,** below.
11. **The method's own checks,** in the order its section gives.

| Set | Calls | What it decides |
|---|---|---|
| Bind call | `session.bind` | A connection has one (S2 §1.2), whatever its answer. A second is `BindNotAllowed` (`AlreadySent`). |
| Write calls | The 12 commands, `entry.submit`, `write.begin`, `write.finish` | After one, `session.bind` is `BindNotAllowed` (`AfterWrite`). |
| Settling calls | The 12 commands, `entry.submit`, `write.finish` | Only these can change the store, so only their fatal errors carry `outcome`. |

`write.part` and `write.abort` are in none of them: without an assembly they do nothing, and with one its `begin` has counted. A message that steps 1 to 8 end counts as nothing.

### Type `InvalidRequestDetail`

| Field | Type | Meaning |
|---|---|---|
| `reason` | `InvalidRequestReason` | Which rule failed |

### Type `InvalidRequestReason`

| Variant | Content | Meaning |
|---|---|---|
| `Binary` | — | A binary message |
| `Batch` | — | A top-level array, empty or not |
| `NotObject` | — | Another top-level value |
| `Duplicate` | — | A top-level member name occurs twice |
| `Unknown` | — | A top-level member other than `jsonrpc`, `id`, `method` and `params` |
| `Version` | — | `jsonrpc` is missing or not `"2.0"` |
| `Method` | — | `method` is missing or not a string |
| `HelloRepeated` | — | `hello` after a successful `hello` |

### The params

**An object** is read field by field, in the table's order, each completely before the next: `Missing`; then `Duplicate`, when the member occurs twice, its name compared after unescaping; then its value. Last comes `Unknown`, on the object itself, when it has a member that the table does not have. So it is at every depth.

**A choice** is a string, the name of a variant without content, or an object with exactly one member, a variant with content. An object with no member or with several, whatever their names, is `Type`, and so is any other value. A name that the choice does not have, or one in the other form, is `Variant`, on the choice.

**A value** is checked in this order: `Null`, `Type`, then the rules of its type. A string's first rule is `Surrogate`. An array checks its length, then each element completely, then `Order`, on the first element that is not above the one before it. A field's own bound (`ReservedNode`, `InvalidName`, `MessageTooLong`, `AliasReserved`, `SplicesOutOfOrder`, and a `Value` or `Unsupported` that the field's row states) is the last rule of its field, so it comes before any later field is read (P5-0).

So neither the member order a client chose nor a fault further on changes the answer. **`hello.version` has such a bound,** and is the first field: another version is `IncompatibleClient`, whatever else a later protocol put beside it.

### Type `InvalidParamsDetail`

| Field | Type | Meaning |
|---|---|---|
| `field` | `Text` | The path from `params`, such as `at.frontier[2]`; `params` for the object itself. Only names of this document and indices, never a client's text. |
| `rule` | `ParamRule` | The rule that failed |

**At `write.finish`** the assembled bytes are called `request`, and are read in their own order (S2 §1.4):

1. `request.version` (`Value`), the repository, `request.form` (`Variant`);
2. for a command: the method's string, `request.method_version` (`Value`), the author, and only then the method itself (`MethodNotFound`); then its arguments, with `request.merge`, `request.input` and `request.expected` as `Variant` on an unknown tag;
3. for an entry: the frames, at least one (`Length`);
4. `Trailing`.

Any other failure names `request`. A count or a length that the remaining bytes cannot hold is `Length`, before any item is read; an item takes at least 32 bytes in a set, 12 in the splices and 4 in the frames. `Order` is judged once the set is read whole. After the decoding, a command's own bound names `request.name` and so on, in the order above.

### Type `ParamRule`

| Variant | Content | Meaning |
|---|---|---|
| `Unknown` | — | The object has a member that its table does not have |
| `Duplicate` | — | The member occurs twice |
| `Missing` | — | A required member is absent |
| `Null` | — | `null` |
| `Type` | — | Another JSON type; for a choice, also an object without exactly one member |
| `Surrogate` | — | A lone surrogate |
| `Integer` | — | Not the one decimal form of an unsigned integer, or out of range |
| `Hex` | — | Not the exact number of lowercase hex digits |
| `Base64` | — | Not canonical base64, or not the exact number of bytes |
| `Variant` | — | A choice this document does not have, or one spelled in the other form |
| `Order` | — | A set is not strictly increasing |
| `Length` | — | Too few or too many elements or bytes |
| `Value` | — | A legal value of its type that this field does not take, or not in this call |
| `ReservedNode` | — | `ROOT` or `TRASH` as a tree command's `node` (P5-0) |
| `InvalidName` | — | A name outside its field's bounds (P5-0) |
| `MessageTooLong` | — | An anchor's message over 16,384 bytes (P5-0) |
| `Utf8` | — | In assembled bytes: a string that is not UTF-8 |
| `Trailing` | — | In assembled bytes: bytes after the request's end |
| `Token` | — | A damaged token, or one of another kind, query, version or ref |
| `Mismatch` | — | The value belongs to another request, or disagrees with one declared earlier |
| `NoSuchPage` | — | The page number is past the end, or names a part the receipt carries inline |
| `Unsupported` | — | Legal in S2 and not served in Phase 2 |

## Shared types

### Type `Version`

| Field | Type | Meaning |
|---|---|---|
| `count` | `u32` | The number of heads |
| `fingerprint` | `Digest` | SHA-256 of `u32 count ‖ OpId[count]` |
| `frontier_ref` | `FrontierRef` | Names the set while the host holds it (S2 §5.6) |
| `heads?` | `set<OpId>[0..64]` | The heads. Present exactly when `count` is at most 64. |

A set the host already holds keeps its `frontier_ref`, and using it makes it recent again. So the pages of one listing carry one set and one `fingerprint`, and one ref for as long as the host holds it. A set that is named again after an eviction or a restart gets a new ref.

**The refs of one response are held together.** A page ends before the row whose ref would not fit beside the others. If the response's own sets or the first row's ref cannot fit together, the answer is `ResourceExhausted:Versions`. This includes `identity.grants` when `version` and `governance` do not fit together, even with no row.

### Type `At`

| Variant | Content | Meaning |
|---|---|---|
| `tip` | — | The state at the call's cut |
| `frontier` | `set<OpId>` | Explicit heads |
| `frontier_ref` | `FrontierRef` | A set the host holds |
| `anchor` | `OpId` | An admitted `Anchor`'s version |

### Type `Scope`

| Variant | Content | Meaning |
|---|---|---|
| `tree` | — | The branch's tree |
| `doc` | `DocId` | One document |
| `docs` | `set<DocId>[0..30000]` | A set of documents. An empty one has no part, and the tree's version. |
| `repository` | — | The tree, then every document |

### Type `NodeKind`

| Variant | Content | Meaning |
|---|---|---|
| `dir` | — | A directory |
| `doc` | — | A document |

### Type `Node`

| Field | Type | Meaning |
|---|---|---|
| `id` | `NodeId` | The node |
| `parent` | `NodeId` | Its parent: 64 zeros for `ROOT`, 64 `f`s for `TRASH` |
| `name` | `Text[1..255]` | Its raw name |
| `kind` | `NodeKind` | Its kind |

### Type `Run`

| Field | Type | Meaning |
|---|---|---|
| `op` | `OpId` | The inserting op |
| `offset` | `u32` | The first character's offset in that op |
| `len` | `u32` | The number of characters, at least 1 |
| `author` | `ActorId` | The inserting op's author |

A run names consecutive characters of one op at consecutive positions. Offsets, lengths and positions count Unicode scalar values.

### Type `Empty`

| Field | Type | Meaning |
|---|---|---|

## Writes

### Type `WriteAnswer`

| Field | Type | Meaning |
|---|---|---|
| `outcome` | `WriteOutcome` | What settled |
| `next_base?` | `NextBase` | Present exactly when a command other than `branch.alias.put` and `branch.alias.remove` is `committed`, also on a resend |

### Type `WriteOutcome`

| Variant | Content | Meaning |
|---|---|---|
| `receipt` | `Receipt` | Terminal: committed or rejected |
| `waiting` | `Waiting` | A signed entry's claim (S2 §1.5 row 9) |

### Type `Waiting`

| Field | Type | Meaning |
|---|---|---|
| `count` | `u32` | The missing dependencies |
| `judgment` | `Judgment` | Names the list for `request.missing` |

### Type `NextBase`

| Variant | Content | Meaning |
|---|---|---|
| `version` | `Version` | The next base (S2 §2.7) |
| `unavailable` | `Unavailable` | The set is too wide to hold |

### Type `Unavailable`

| Field | Type | Meaning |
|---|---|---|
| `count` | `u64` | The number of heads |

### Type `Receipt`

| Field | Type | Meaning |
|---|---|---|
| `repo` | `RepoId` | The repository |
| `creating_key` | `SignerKey` | The request's namespace |
| `request_id` | `RequestId` | The request |
| `digest` | `Digest` | Its digest |
| `state` | `ReceiptState` | The outcome |
| `op_count` | `u64` | The op occurrences; 0 when rejected |
| `detail_tag` | `u16` | S1 §3's tag |
| `detail_bytes` | `u64` | The detail's length |
| `fingerprint` | `Digest` | The receipt fingerprint (S2 §1.5) |
| `ops` | `list<OpEntry>[0..1024]` | Page 0 of the ops |
| `detail?` | `Bytes` | The whole detail. Present exactly when `detail_bytes` is at most 65,536, so `""` for none. |

### Type `ReceiptState`

| Variant | Content | Meaning |
|---|---|---|
| `committed` | — | |
| `rejected` | `Rejection` | |

### Type `Rejection`

| Field | Type | Meaning |
|---|---|---|
| `code` | `Text` | A recorded code of S2 §8, in its stored form |
| `failing?` | `FailingOp` | The failing op, where there is one (S2 §1.6) |

### Type `FailingOp`

| Field | Type | Meaning |
|---|---|---|
| `index` | `u32` | Its index in the request, or in the build order of a command |
| `op?` | `OpId` | Absent when the frame failed stage 1 |

### Type `OpEntry`

| Field | Type | Meaning |
|---|---|---|
| `op` | `OpId` | The op |
| `new` | `bool` | `true` when this occurrence stored it. A command too can give `false` (S1, U13). |

### The wrapper

Each command takes the six fields of the wrapper and then its own, in one flat object. The host encodes `repo`, the method, `method_version`, `author` and the own fields as S2 §1.4 states, and compares the digest. `method_version` other than 1 is `InvalidParams` (`Value`).

**The method's own checks** are S2 §1.5's rows 2, 3, 3a, 4a, 4b, 4c, 5 and then the trial. Their codes are in ["Errors"](#errors).

### Type `Command`

| Field | Type | Meaning |
|---|---|---|
| `creating_key` | `SignerKey` | The session's key |
| `request_id` | `RequestId` | |
| `digest` | `Digest` | The client's own computation |
| `repo` | `RepoId` | |
| `method_version` | `u16` | 1 |
| `author` | `ActorId` | The session's bound author |

### Type `Splice`

| Field | Type | Meaning |
|---|---|---|
| `pos` | `u32` | |
| `len` | `u32` | |
| `text` | `Text` | |

### Type `EditInput`

| Variant | Content | Meaning |
|---|---|---|
| `splices` | `list<Splice>` | In S2 §2.2's order, or `SplicesOutOfOrder` |
| `whole` | `Text` | The whole new text. The product uses the signed diff v1 (D136). A host without whole-text support returns `Unsupported` at decode. |

### Method `doc.create`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `parent` | `NodeId` | |
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |
| `name` | `Text` | 1–255 bytes without `/` or U+0000, and not `.` or `..`; else `InvalidName` |

**Result:** `WriteAnswer`

### Method `dir.create`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `parent` | `NodeId` | |
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |
| `name` | `Text` | As for `doc.create` |

**Result:** `WriteAnswer`

### Method `tree.rename`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `node` | `NodeId` | Not `ROOT` or `TRASH`, or `ReservedNode` |
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |
| `name` | `Text` | As for `doc.create` |

**Result:** `WriteAnswer`

### Method `tree.move`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `node` | `NodeId` | As for `tree.rename` |
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |
| `dst` | `NodeId` | `ROOT` and `TRASH` included |

**Result:** `WriteAnswer`

### Method `tree.delete`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `node` | `NodeId` | As for `tree.rename` |
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |

**Result:** `WriteAnswer`

### Method `tree.restore`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `node` | `NodeId` | As for `tree.rename` |
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |
| `dst` | `NodeId` | |

**Result:** `WriteAnswer`

### Method `doc.edit`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `doc` | `DocId` | |
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |
| `merge` | `bool` | |
| `input` | `EditInput` | |

**Result:** `WriteAnswer`

### Method `anchor.create`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | May be empty |
| `intent` | `IntentId` | |
| `name` | `Text` | 1–255 bytes, or `InvalidName`. U+0000 is legal. |
| `message` | `Text` | At most 16,384 bytes, or `MessageTooLong` |

**Result:** `WriteAnswer`

### Method `undo.intent`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |
| `target_author` | `ActorId` | |
| `target_intent` | `IntentId` | |

**Result:** `WriteAnswer`

### Method `redo.ops`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |
| `targets` | `set<OpId>` | Empty is legal here, and gets a recorded `InvalidRevert` |

**Result:** `WriteAnswer`

### Method `branch.alias.put`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `name` | `Text` | Not `main`, or `AliasReserved`. No other bound (P5-0): it may be empty. |
| `expected?` | `BranchId` | Absent: the name must be free |
| `to` | `BranchId` | |
| `intent` | `IntentId` | |

**Result:** `WriteAnswer`

### Method `branch.alias.remove`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `name` | `Text` | As for `branch.alias.put` |
| `expected` | `BranchId` | |
| `intent` | `IntentId` | |

**Result:** `WriteAnswer`

### Method `entry.submit`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `creating_key` | `SignerKey` | |
| `request_id` | `RequestId` | |
| `digest` | `Digest` | |
| `repo` | `RepoId` | |
| `frames` | `list<Bytes>[1..]` | Signed frames, in request order |

**Result:** `WriteAnswer`

## Multipart writes

One connection has at most one assembly, a write's or a Frontier's (S2 §4.3, §5.6). Its `total_bytes` and `part_count` give each part a place: 256 KiB, and for the last part what is left. **An assembly never holds more than it declared,** and `begin` has charged that much.

- **`begin`, its own checks:**
  1. `write.begin`: `CreatingKeyMismatch`, then `RequestTooLarge`. `frontier.begin`: `total_bytes` is `4 + 32 × k` for a `u32` `k`, else `InvalidParams` (`Value`), then `FrontierTooWide` (P6, "Sessions").
  2. `total_bytes` at least 1, and `part_count` its number of 256 KiB parts: `InvalidParams` (`Value`) on the one that is wrong. So a legal `part_count` is at most 64.
  3. An open assembly with the same description answers its progress. Any other open assembly is `AssemblyLimit` (`Connection`), and goes on.
  4. No upload number left: `AssemblyLimit` (`Connection`). Then the host's budget: `AssemblyLimit` (`Host`).
- **`part`, `finish` and `abort`, their own checks:** `UnknownUpload` when the connection has no assembly of that kind under that ID. Then, for a write, `AssemblyBroken:IdentityChanged`.
- **`part`,** then, in this order:
  1. `Gap`: the index is neither one already held nor the next one, or the assembly has no such part;
  2. `InvalidBase64`;
  3. `PartTooLarge`: more bytes than the part's place;
  4. `PartChanged`: the index is held already, with other bytes. The same bytes are acknowledged.

  A part shorter than its place is held as it came, an empty one too. The total then comes out short, and `finish` says so.
- **`finish`,** then `AssemblyBroken:Incomplete`, when the number of parts or of bytes held is not the declared one. For a write, the strict decoding (["The params"](#the-params)), the command's own bounds, and S2 §1.5 from row 3. The decoder takes only canonical bytes, so the request encoded again is those bytes, and the digest is theirs. For a Frontier, its digest (`DigestMismatch`), then its count and its order (`InvalidParams` on `heads`, `Mismatch` and `Order`). **The assembly is gone after any `finish` that found it,** whatever the answer.
- **The deadline** runs from the first `begin`. A repeated `begin` or part does not move it.

### Type `Upload`

| Field | Type | Meaning |
|---|---|---|
| `upload_id` | `u32` | Numbered from 1 on each connection, never reused. After the last one, `begin` is `AssemblyLimit` (`Connection`). |
| `received` | `u32` | The parts held so far |

### Type `Received`

| Field | Type | Meaning |
|---|---|---|
| `received` | `u32` | The parts held so far |

### Method `write.begin`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `creating_key` | `SignerKey` | |
| `request_id` | `RequestId` | |
| `digest` | `Digest` | |
| `total_bytes` | `u64` | |
| `part_count` | `u32` | |

**Result:** `Upload`

### Method `write.part`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `upload_id` | `u32` | |
| `creating_key` | `SignerKey` | |
| `request_id` | `RequestId` | |
| `digest` | `Digest` | |
| `index` | `u32` | From 0 |
| `data` | `PartData` | |

**Result:** `Received`

### Method `write.finish`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `upload_id` | `u32` | |
| `creating_key` | `SignerKey` | |
| `request_id` | `RequestId` | |
| `digest` | `Digest` | |

**Result:** `WriteAnswer`

### Method `write.abort`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `upload_id` | `u32` | |
| `creating_key` | `SignerKey` | |
| `request_id` | `RequestId` | |
| `digest` | `Digest` | |

**Result:** `Empty`

### Method `frontier.begin`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `digest` | `Digest` | SHA-256 of the content, with no tag |
| `total_bytes` | `u64` | |
| `part_count` | `u32` | |

**Result:** `Upload`

### Method `frontier.part`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `upload_id` | `u32` | |
| `index` | `u32` | |
| `data` | `PartData` | |

**Result:** `Received`

### Method `frontier.finish`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `upload_id` | `u32` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |

### Method `frontier.abort`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `upload_id` | `u32` | |

**Result:** `Empty`

## Requests

`request.status`, `request.detail` and `request.missing` look in the session's key namespace.

### Method `request.status`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `request_id` | `RequestId` | |
| `digest` | `Digest` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `outcome` | `StatusOutcome` | |

### Type `StatusOutcome`

| Variant | Content | Meaning |
|---|---|---|
| `receipt` | `Receipt` | The recorded receipt |
| `waiting` | — | A claim: resend to judge again |
| `unknown` | — | No record |
| `RequestConflict` | — | A record with another digest: the stable code, here as a result (S2 §1.5) |

### Method `request.detail`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `request_id` | `RequestId` | |
| `digest` | `Digest` | |
| `fingerprint` | `Digest` | The receipt's |
| `section` | `u8` | 1, the ops; 2, the detail; else `Value` |
| `page` | `u64` | From 0 |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `content` | `DetailPage` | |

**Its own checks:**

1. a record with another digest is `RequestConflict`;
2. no record, a claim, or a receipt with another fingerprint is `PageCursorInvalid:ReceiptChanged`;
3. a page past the end, or one the receipt already carries inline, is `InvalidParams` on `page` (`NoSuchPage`).

### Type `DetailPage`

| Variant | Content | Meaning |
|---|---|---|
| `ops` | `list<OpEntry>[1..1024]` | Section 1 |
| `detail` | `Bytes` | Section 2: 65,536 bytes, the last page possibly short |

### Method `request.missing`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `request_id` | `RequestId` | |
| `digest` | `Digest` | |
| `judgment` | `Judgment` | |
| `page` | `u32` | From 0 |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `missing` | `set<OpId>[1..1024]` | |

**Its own checks:** a judgment that the host does not hold for the session's key is `PageCursorInvalid:WaitingExpired`, so no session learns of another key's; one of another request ID or digest is `InvalidParams` on `judgment` (`Mismatch`); then `NoSuchPage`.

## Reads

- **Only reads that take `At` carry `version` on every page.** The host chooses the page's size. A token-based listing carries `next` while it goes on.
- **Every page makes progress.** A listing with no row is one page, with an empty list and no `next`. Any other page holds at least one row or fragment, and `next` is past everything sent before it.
- **A token-based continuation** repeats the call with `page` set to `next`. For reads that take `At`, `at` must name the version returned for that scope. `branch.alias.list` uses the table's fingerprint. `frontier.heads`, `request.detail` and `request.missing` use page numbers and their own bindings (P6, "Versions, pages and tokens").
- **A read's own checks,** in this order:
  1. `tree.resolve`: `InvalidPath`, over all components.
  2. With a `page`: `at` as `tip` or `anchor` is `InvalidParams` on `at` (`Value`).
  3. `at` resolves: `FrontierRefExpired`, `UnknownAnchor`, `AnchorBranchMismatch`.
  4. The token: `InvalidParams` on `page` (`Token`) when it is damaged, or of another kind, query or version.
  5. The heads: `UnknownBase`, or with a token `PageCursorInvalid:FrontierUnknown`.
  6. The token's position (`Token`).
- **A row too large for a page** goes out in fragments. A `list`, `set` or `Text` marked *sliced* holds this fragment's slice, possibly empty, and the row's value is the slices joined in order. Each fragment repeats every other field, the optional ones and the payload's variant included. The sliced fields fill one after another in the table's order. `more` is `true` on every fragment but the last, and every fragment of such a row carries at least one element of a sliced field.
- **A document that the version does not hold reads as empty,** with the version's own heads (S2's errata, the `AN3` reads). So does a directory's children under an ID the tree does not hold.

### Method `tree.list`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `at` | `At` | |
| `parent` | `NodeId` | |
| `page?` | `Token` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |
| `nodes` | `list<Node>` | By name bytes, then ID |
| `next?` | `Token` | |

### Type `TreeRoot`

| Variant | Content | Meaning |
|---|---|---|
| `root` | — | `ROOT` |
| `trash` | — | `TRASH` |

### Method `tree.resolve`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `at` | `At` | |
| `root` | `TreeRoot` | |
| `components` | `list<Text>` | Empty names the root itself. At most 2,093,056 bytes in the compact form, or `Length`. |
| `page?` | `Token` | Only from an `AmbiguousPath` |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |
| `id` | `NodeId` | |
| `kind` | `NodeKind` | |

The engine's path errors do not carry `version`, `parent` and `component` yet. Part 6 adds them.

### Method `view.get`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `at` | `At` | |
| `scope` | `Scope` | |
| `page?` | `Token` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |
| `parts` | `list<ViewPart>` | The tree first, then the documents by ID. An empty tree or document of the scope is one empty part. No other part is empty. |
| `next?` | `Token` | |

### Type `ViewPart`

| Variant | Content | Meaning |
|---|---|---|
| `tree` | `list<Node>` | By ID |
| `doc` | `DocPart` | A slice of one document |

### Type `DocPart`

| Field | Type | Meaning |
|---|---|---|
| `doc` | `DocId` | |
| `text` | `Text` | |
| `runs` | `list<Run>` | They cover `text` exactly, in order |

### Method `view.checkout`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `at` | `At` | |
| `scope` | `Scope` | |
| `page?` | `Token` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |
| `parts` | `list<ExportPart>` | As for `view.get` |
| `next?` | `Token` | |

### Type `ExportPart`

| Variant | Content | Meaning |
|---|---|---|
| `tree` | `list<Node>` | By ID |
| `doc` | `ExportDoc` | A slice of one document |

### Type `ExportDoc`

| Field | Type | Meaning |
|---|---|---|
| `doc` | `DocId` | |
| `text` | `Text` | |

### Type `HistoryFilter`

| Field | Type | Meaning |
|---|---|---|
| `author?` | `ActorId` | |
| `intent?` | `IntentId` | |

`{}` means the same as no filter, also for a page token.

### Method `history.list`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `at` | `At` | |
| `doc` | `DocId` | |
| `filter?` | `HistoryFilter` | |
| `page?` | `Token` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |
| `rows` | `list<HistoryRow>` | In S2 §5.2's order |
| `next?` | `Token` | |

### Type `HistoryRow`

| Field | Type | Meaning |
|---|---|---|
| `op_id` | `OpId` | |
| `branch` | `BranchId` | |
| `author` | `ActorId` | |
| `signer` | `SignerKey` | |
| `grant` | `OpId` | The grant it was signed under. A document's op always has one: the root key signs none (B5 §B.4). |
| `intent` | `IntentId` | |
| `received_ms_local?` | `u64` | A local note. Absent when the host had no clock. |
| `parents` | `set<OpId>` | Sliced |
| `auth_deps` | `set<OpId>` | Sliced |
| `payload` | `HistoryPayload` | The variant is the row's kind |
| `more` | `bool` | |

### Type `HistoryPayload`

| Variant | Content | Meaning |
|---|---|---|
| `insert` | `InsertPayload` | |
| `delete` | `DeletePayload` | |
| `undo` | `UndoPayload` | |
| `revert` | `RevertPayload` | |

### Type `InsertPayload`

| Field | Type | Meaning |
|---|---|---|
| `pos` | `u32` | |
| `text` | `Text` | Sliced |

### Type `DeletePayload`

| Field | Type | Meaning |
|---|---|---|
| `pos` | `u32` | |
| `len` | `u32` | |

### Type `UndoPayload`

| Field | Type | Meaning |
|---|---|---|
| `target_author` | `ActorId` | |
| `target_intent` | `IntentId` | |

### Type `RevertPayload`

| Field | Type | Meaning |
|---|---|---|
| `targets` | `set<OpId>` | Sliced |

### Method `anchor.list`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | A filter |
| `at` | `At` | |
| `name?` | `Text` | A name outside 1–255 bytes matches nothing |
| `page?` | `Token` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |
| `anchors` | `list<AnchorRow>[0..64]` | In S2 §5.2's order |
| `next?` | `Token` | |

### Type `AnchorRow`

| Field | Type | Meaning |
|---|---|---|
| `id` | `OpId` | |
| `name` | `Text[1..255]` | |
| `message` | `Text[0..16384]` | |
| `frontier` | `Version` | What the anchor names |

### Method `identity.grants`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `at` | `At` | |
| `grantee?` | `SignerKey` | Its grants, and the revocations of its grants |
| `page?` | `Token` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |
| `governance` | `Version` | The governance heads of `version` (S2 §6.2) |
| `rows` | `list<GrantRow>` | In S2 §5.2's order |
| `next?` | `Token` | |

### Type `GrantRow`

| Field | Type | Meaning |
|---|---|---|
| `op_id` | `OpId` | |
| `signer` | `SignerKey` | The root key |
| `intent` | `IntentId` | |
| `parents` | `set<OpId>` | Sliced |
| `auth_deps` | `set<OpId>` | Sliced |
| `payload` | `GrantPayload` | |
| `more` | `bool` | |

The branch is always `MAIN`, the author `ActorId::ROOT` and the grant absent (B5 §B.1), so a row does not repeat them.

### Type `GrantPayload`

| Variant | Content | Meaning |
|---|---|---|
| `grant` | `Grant` | |
| `revocation` | `Revocation` | |

### Type `Grant`

| Field | Type | Meaning |
|---|---|---|
| `grantee` | `SignerKey` | |
| `authors` | `list<AuthorEntry>` | Sliced. By actor. |
| `main` | `bool` | |
| `proposals` | `ProposalScope` | Sliced when it is a list |
| `caps` | `u16` | B5 §B.4's bits |
| `lease_term` | `u64` | Seconds; 0 means none |
| `enrolment?` | `Digest` | |
| `label` | `Text[0..128]` | |

### Type `AuthorEntry`

| Field | Type | Meaning |
|---|---|---|
| `actor` | `ActorId` | |
| `kind` | `ActorKind` | |
| `label` | `Text[0..128]` | |

### Type `ActorKind`

| Variant | Content | Meaning |
|---|---|---|
| `person` | — | |
| `agent` | — | |
| `external_editor` | — | |
| `plugin` | — | |
| `peer` | — | |

### Type `ProposalScope`

| Variant | Content | Meaning |
|---|---|---|
| `none` | — | |
| `any` | — | |
| `list` | `set<BranchId>` | |

### Type `Revocation`

| Field | Type | Meaning |
|---|---|---|
| `grant` | `OpId` | The grant it revokes |
| `reason` | `RevocationReason` | |

### Type `RevocationReason`

| Variant | Content | Meaning |
|---|---|---|
| `revoked` | — | |
| `lease_expired` | — | |

### Method `branch.alias.list`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `page?` | `Token` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `aliases` | `list<AliasRow>` | By name bytes, `main` included |
| `next?` | `Token` | |

**Its own checks:** the token, then `PageCursorInvalid:AliasesChanged`, then its position.

### Type `AliasRow`

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `name` | `Text` | Sliced |
| `more` | `bool` | |

### Method `branch.alias.resolve`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `name` | `Text` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `branch?` | `BranchId` | Absent: no such alias |

A name so long that this call would pass 2 MiB can still be written by multipart. A client looks it up in `branch.alias.list`, whose pages belong to one table (S2 §6.3).

### Method `frontier.heads`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `frontier_ref` | `FrontierRef` | Or `FrontierRefExpired` |
| `page` | `u32` | From 0, or `NoSuchPage` |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `heads` | `set<OpId>[1..1024]` | An empty set has no page |

### Method `view.inclusion`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `at` | `At` | |
| `ops` | `list<OpId>` | |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |
| `answers` | `list<Inclusion>` | One for each op, in the call's order |

### Type `Inclusion`

| Field | Type | Meaning |
|---|---|---|
| `state` | `InclusionState` | |
| `visible` | `bool` | Whether the op is visible on the branch; `false` when unknown |

### Type `InclusionState`

| Variant | Content | Meaning |
|---|---|---|
| `included` | — | |
| `committed_after` | — | |
| `unknown` | — | |

## Session

### Method `hello`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `u32` | 1, or `IncompatibleClient` |
| `client` | `ClientInfo` | Informational |
| `required_capabilities` | `list<Text>` | One the host lacks is `IncompatibleClient` |
| `repo` | `RepoId` | Client's external pin |
| `instance` | `Bytes` | Raw absolute real path of the store directory |
| `descriptor?` | `Creation` | Only when the client may create a missing store |

`descriptor` must derive `repo`. A store that already exists is always opened and checked, never replaced.

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `u32` | 1 |
| `capabilities` | `list<Text>` | Empty in Phase 2 |
| `repo` | `RepoId` | |
| `instance` | `Bytes` | The store path's raw bytes |
| `host_key` | `SignerKey` | |
| `author?` | `ActorId` | The bound author, when there is one |
| `challenge` | `Bytes32` | Fresh on each connection (S2 §1.2) |
| `limits` | `Limits` | |

### Type `Creation`

| Field | Type | Meaning |
|---|---|---|
| `root_key` | `SignerKey` | The public root key |
| `nonce` | `Nonce` | Of the repository's descriptor |

### Type `ClientInfo`

| Field | Type | Meaning |
|---|---|---|
| `name` | `Text` | |
| `version` | `Text` | |

### Type `Limits`

`hello` reports the numbers in force. The table gives the normal values where fixed. Tests may lower them.

| Field | Type | Meaning |
|---|---|---|
| `message_bytes` | `u32` | 2,097,152 |
| `request_bytes` | `u32` | 16,777,216 |
| `part_bytes` | `u32` | 262,144 |
| `parts` | `u32` | 64 |
| `assemblies_bytes` | `u64` | 67,108,864 |
| `assembly_ms` | `u32` | 60,000 |
| `snapshot_bytes` | `u64` | The staged size a snapshot or a commit may have |
| `window_min_bytes` | `u32` | 2,097,152 |
| `read_deadline_ms` | `u32` | |

### Method `session.bind`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `key` | `SignerKey` | |
| `signature` | `Signature` | Over S2 §1.2's message |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `key` | `SignerKey` | The session's key from now on |
| `author?` | `ActorId` | For the host's own key keep the author read at `hello`, including none, whatever grants came or went. Absent for another key, but for a held agent's (D150, [erratum](#agent-binding-erratum-d150)). |

**Its own checks:** `BindNotAllowed` (`AlreadySent`, `AfterWrite`, `RootKey`, in this order), then `BadSessionProof`.

### Method `repo.status`

**Params:** `Empty`

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `repo` | `RepoId` | |
| `instance` | `Bytes` | |
| `state` | `RepoState` | |
| `readable_versions` | `list<u16>` | The rules versions this host reads, increasing |

### Type `RepoState`

| Variant | Content | Meaning |
|---|---|---|
| `uninitialized` | — | No op admitted: only a genesis entry settles (S2's errata, row 4c) |
| `initialized` | — | |

## Streams

- **One numbering.** `subscription` counts from 1 on each connection and is never reused; after the last number, `stream.open` and `stream.resume` are `ResourceExhausted:Subscriptions`. Every push of a subscription carries `message`, consecutive from 1, also across a snapshot and the changes after it. `part` counts from 0 in each snapshot and each commit.
- **`stream.open`** answers at once, then pushes `snapshot.begin`, its parts and `snapshot.end`, then each commit after the cut. A subscription has one snapshot, so it needs no other ID. An empty scope's snapshot has no part, and no part is empty.
- **`stream.resume`** pushes the commits after the cursor, with no snapshot.
- **Once either has answered, a failure is a push:** `stream.reset` with one of three codes.
  - `ResourceExhausted:Versions`: a version it must send cannot be held. This can be the subscription's first push.
  - `SnapshotTooLarge`: the snapshot's staged size is over `snapshot_bytes`.
  - `CursorInvalid:Evicted`: the delivery cache no longer covers the subscription's position, so that `F₀` or the next commit cannot be rebuilt; or the next commit is over the delivery row's budget (S2 §5.1) or over `snapshot_bytes`. A new snapshot gives the state after that commit.

  A storage failure is the fatal Close instead (["Around the messages"](#around-the-messages)).
- **`stream.reset`** ends the subscription for good. Drop all pending pushes, including later commits. The examples list it as early as it can come. A host may first push a part of what the reset cuts short, and `message` counts on from there. Only `stream.reset` needs no push credit. At zero credit the host asks for no page and acts only on a failure it already knows. It still handles acknowledgements and cancellation. A later `stream.ack` or `stream.close` of an ended subscription answers `{}` and does nothing. A number this connection never had is `InvalidParams` on `subscription` (`Value`).
- **Order on the connection.** The answer to `stream.open` or `stream.resume` comes before the subscription's first push. The answer to `stream.close` comes after its last one: what was still queued is dropped. Only one snapshot runs at a time. Answer a second `stream.open` at once. Its snapshot waits for the first snapshot's `snapshot.end`, reset or close. Take the cut when the snapshot starts (W27). Until then keep only the scope and window. Otherwise pushes of different subscriptions, and a write's answer and the pushes of its commit, come in no fixed order.
- **What a client installs** is a whole snapshot or a whole commit, with its version's heads (S2 §5.3). A version of over 64 heads arrives without them, and the client pages `frontier.heads` before it installs. While it waits for the heads, it acknowledges nothing on that subscription past the corresponding `snapshot.end` or `commit.end`. It keeps at most one window of later data in wire form and continues to read replies. If `frontier.heads` answers `FrontierRefExpired`, the client discards what it has staged and buffered, keeps its last installed state, closes the subscription and opens a new one.
- **The staged size** is what the client's staging is charged for a snapshot or a commit:

| Entry | Bytes |
|---|---|
| A snapshot or commit, from its first message | 1,024 |
| A head of the version in `snapshot.begin` or `commit.end`, listed or not | 32 |
| A `snapshot.part` or a `stream.part` | 128 |
| A snapshot's text | Its UTF-8 bytes |
| A `Run` | 72 |
| A `Node` | 96, and its name's bytes |
| A `TextChange` of either variant | 104, and an insert's UTF-8 bytes |
| A `TreeChange` | 152, and the bytes of each name it has |

- **It counts what was sent,** so both ends get one number from the same messages. How the host cuts runs and parts changes it, and the host judges the limit on the parts it would send.
- **It bounds one staged snapshot or commit.** An element costs its widest variant's size in memory on a 64-bit system (the Rust types give 72, 96, 104 and 152, and part 1 asserts them at compile time). Count bytes requested from the allocator, including layout padding, without the allocator's own rounding. Decode one message at a time inside the message budget. Before retaining anything, charge the fixed cost for the cursor, version fields, counters, paging state and container headers. Charge each part before keeping it. Keep entries and strings with no spare capacity. Allocate space for exactly `count` IDs once, also for a wide version filled by pages. Keep each charge until the last staged copy is installed or discarded. Each active stream has its own slot for the scope, last installed cursor and credit state (P6, "Limits").
- **The client checks the host.** A staged size over `snapshot_bytes`, or a `message`, `part`, `parts`, `bytes`, run or fingerprint that does not agree, is the host's fault. The client discards what it has staged and closes the connection.

### Type `Subscription`

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |
| `window_bytes` | `u32` | The window granted: what was asked, or the host's maximum for one subscription if that is less |

### Method `stream.open`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `scope` | `Scope` | `tree` or `doc`; another is `Unsupported` |
| `window_bytes` | `u32` | At least `window_min_bytes`, or `Value` |

**Result:** `Subscription`

**Its own check:** `ResourceExhausted:Subscriptions`, when the connection has its full number of subscriptions, or when their windows with the granted one would pass its total. A window is never lowered to what is left of the total.

### Method `stream.resume`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `scope` | `Scope` | As for `stream.open` |
| `cursor` | `Token` | The last installed one |
| `frontier_fingerprint` | `Digest` | The last installed version's |
| `window_bytes` | `u32` | As for `stream.open` |

**Result:** `Subscription`

**Its own checks:** a damaged cursor is `InvalidParams` on `cursor` (`Token`). Then `CursorInvalid`, in this order: `NewGeneration` (another instance, repository or generation), `ScopeMismatch` (another branch or scope), `AheadOfHead`, `Evicted`, `PrefixMismatch`, `StateMismatch`. Then `ResourceExhausted:Subscriptions`.

### Method `stream.ack`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |
| `consumed_message` | `u64` | Every message up to it is consumed |
| `applied_cursor?` | `Token` | The cursor of the last snapshot or commit installed |

**Result:** `Empty`

**Its own checks,** made on the connection, without a call to the engine (S2 §5.4):

1. `consumed_message` beyond the last message sent is `InvalidAck`.
2. `applied_cursor` that is not a live cursor of this instance, repository, generation, branch and scope is `InvalidParams` (`Token`).
3. `applied_cursor` whose `n` this subscription cannot have installed is `InvalidAck`. It can have installed every `n` from its start (the snapshot's cut, or the cursor it resumed from) to its last `snapshot.end` or `commit.end` up to the highest `consumed_message` so far, this one included. For `stream.open` there is none before the first `snapshot.end` is consumed. For `stream.resume` message 0 stands for the cursor it resumed from.

A lower `consumed_message` or an older cursor than before adds nothing. The cursor's fingerprints are not compared here: a client resumes with the cursor it holds, and `stream.resume` judges that one.

### Method `stream.close`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |

**Result:** `Empty`

### Push `snapshot.begin`

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |
| `message` | `u64` | |
| `version` | `Version` | `F₀` |

### Push `snapshot.part`

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |
| `message` | `u64` | |
| `part` | `u32` | |
| `content` | `SnapshotContent` | |

### Type `SnapshotContent`

| Variant | Content | Meaning |
|---|---|---|
| `tree` | `list<Node>` | By ID |
| `text` | `TextSlice` | |

### Type `TextSlice`

| Field | Type | Meaning |
|---|---|---|
| `text` | `Text` | |
| `runs` | `list<Run>` | They cover `text` exactly, in order |

### Push `snapshot.end`

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |
| `message` | `u64` | |
| `parts` | `u32` | How many were sent |
| `bytes` | `u64` | The snapshot's staged size |
| `cursor` | `Token` | `cursor₀` |
| `fingerprint` | `Digest` | `F₀`'s |

### Push `stream.part`

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |
| `message` | `u64` | |
| `part` | `u32` | |
| `content` | `ChangeContent` | |

### Type `ChangeContent`

| Variant | Content | Meaning |
|---|---|---|
| `text` | `list<TextChange>` | Op by op, as the commit admitted them, and each op's from the start of the text. Applied one after another: each position counts after the changes before it. |
| `tree` | `list<TreeChange>` | By ID |

### Type `TextChange`

| Variant | Content | Meaning |
|---|---|---|
| `insert` | `InsertChange` | |
| `delete` | `DeletePayload` | |

### Type `InsertChange`

| Field | Type | Meaning |
|---|---|---|
| `pos` | `u32` | |
| `op` | `OpId` | The inserting op, also when an undo restores its characters |
| `offset` | `u32` | |
| `len` | `u32` | |
| `author` | `ActorId` | |
| `text` | `Text` | |

### Type `TreeChange`

| Field | Type | Meaning |
|---|---|---|
| `id` | `NodeId` | |
| `kind` | `NodeKind` | |
| `before?` | `Placement` | Absent: unplaced |
| `after?` | `Placement` | Absent: unplaced |

### Type `Placement`

| Field | Type | Meaning |
|---|---|---|
| `parent` | `NodeId` | |
| `name` | `Text[1..255]` | |

### Push `commit.end`

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |
| `message` | `u64` | |
| `parts` | `u32` | 0 when the commit changed nothing in this scope |
| `cursor` | `Token` | |
| `version` | `Version` | The new version. `stream.resume` echoes its fingerprint. |

### Push `stream.reset`

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |
| `message` | `u64` | |
| `code` | `Text` | A code whose "Carried as" has `reset` |
| `detail` | `SnapshotLimit` | For `SnapshotTooLarge`; `{}` for the others |

### Type `SnapshotLimit`

| Field | Type | Meaning |
|---|---|---|
| `limit?` | `u64` | `snapshot_bytes` |

The host sends `SnapshotTooLarge` as soon as it knows. The client can then still read by pages.

## Errors

**Carried as:** `error` with its JSON-RPC number, `reset` (a pushed `stream.reset`), or `close` (a Close frame whose reason is the code). **Connection** and **Assembly** give the state after it: `same`, `closed`, or `gone`.

| Code | Carried as | Number | Detail | When | Connection | Assembly |
|---|---|---|---|---|---|---|
| `ParseError` | error | -32700 | `Empty` | Step 3 | same | same |
| `InvalidRequest` | error | -32600 | `InvalidRequestDetail` | Steps 2, 4, 6, 7 | same | same |
| `MethodNotFound` | error | -32601 | `Empty` | Step 8; an unknown method in assembled bytes | same | same; gone at `write.finish` |
| `InvalidParams` | error | -32602 | `InvalidParamsDetail` | Step 10, and where a method says so | same | same; gone at a `finish` that found it |
| `SplicesOutOfOrder` | error | -32602 | `SpliceIndex` | `doc.edit`'s `input` | same | same; gone at `write.finish` |
| `AliasReserved` | error | -32602 | `Empty` | An alias write naming `main` | same | same; gone at `write.finish` |
| `MessageTooLarge` | error, close | -32000 | `ByteLimit` | Step 1 | closed | gone |
| `InvalidCallId` | close | — | — | Step 5 | closed | gone |
| `DuplicateCallId` | close | — | — | Step 5 | closed | gone |
| `HelloRequired` | error | -32000 | `Empty` | Step 7 | same | same |
| `IncompatibleClient` | error, close | -32000 | `IncompatibleDetail` | `hello` | closed | gone |
| `OpenFailed` | error, close | -32000 | `StartFailure` | `hello`, including `StoreLocked` or `DeviceBusy` | closed | gone |
| `BindNotAllowed` | error | -32000 | `BindDetail` | `session.bind` | same | same |
| `BadSessionProof` | error, close | -32000 | `Empty` | `session.bind` | closed | gone |
| `RequestTooLarge` | error | -32000 | `ByteLimit` | `write.begin` | same | same |
| `AssemblyLimit` | error | -32000 | `AssemblyLimitDetail` | Either `begin` | same | same |
| `UnknownUpload` | error | -32000 | `Empty` | Any call after `begin` | same | same |
| `AssemblyBroken:Gap` | error | -32000 | `Empty` | Either `part`: an index that is neither held nor the next one, or beyond the last part | same | gone |
| `AssemblyBroken:PartChanged` | error | -32000 | `Empty` | Either `part`: an index already held, with other bytes | same | gone |
| `AssemblyBroken:IdentityChanged` | error | -32000 | `Empty` | `write.part`, `write.finish`, `write.abort` | same | gone |
| `AssemblyBroken:PartTooLarge` | error | -32000 | `Empty` | Either `part`: over the part's place, which is at most 256 KiB | same | gone |
| `AssemblyBroken:InvalidBase64` | error | -32000 | `Empty` | Either `part` | same | gone |
| `AssemblyBroken:Incomplete` | error | -32000 | `Empty` | Either `finish`: the number of parts or of bytes differs from the declared one | same | gone |
| `CreatingKeyMismatch` | error | -32000 | `SessionKey` | Row 2 | same | same |
| `DigestMismatch` | error | -32000 | `ComputedDigest` | Row 3; `frontier.finish` | same | same; gone at a `finish` |
| `RepositoryMismatch` | error | -32000 | `HostRepo` | Row 3a | same | same; gone at `write.finish` |
| `RequestConflict` | error | -32000 | `Empty` | Row 4b; `request.detail`. From `request.status` it is a result. | same | same; gone at `write.finish` |
| `NotInitialized` | error | -32000 | `Empty` | Row 4c | same | same; gone at `write.finish` |
| `InitLedgerNotEmpty` | error | -32000 | `Empty` | Row 4c | same | same; gone at `write.finish` |
| `CommandNeedsHostSession` | error | -32000 | `Empty` | Row 5 | same | same; gone at `write.finish` |
| `AuthorNotBound` | error | -32000 | `Empty` | Row 5 | same | same; gone at `write.finish` |
| `ClockUnavailable` | error | -32000 | `Empty` | Row 8a | same | same; gone at `write.finish` |
| `SignRefused` | error | -32000 | `Empty` | The host's key store refused to sign; nothing is recorded | same | same; gone at `write.finish` |
| `DeviceKeyUnavailable` | error | -32000 | `Empty` | The host's key is unavailable; nothing is recorded | same | same; gone at `write.finish` |
| `BuilderDefect` | error | -32000 | `Empty` | Exactly the engine's `CommandError::BuilderDefect`: an edit's diff failed its own check (P5's `DiffDefect`) before anything was stored. Nothing is recorded, and the host goes on. Any other defect of a builder is `StoreCorrupt` (S2's errata, "Explained parking"). | same | same; gone at `write.finish` |
| `SnapshotTooLarge` | reset | — | `SnapshotLimit` | A snapshot over `snapshot_bytes` | same | same |
| `CursorInvalid:ScopeMismatch` | error | -32000 | `Empty` | `stream.resume` | same | same |
| `CursorInvalid:NewGeneration` | error | -32000 | `Empty` | `stream.resume` | same | same |
| `CursorInvalid:PrefixMismatch` | error | -32000 | `Empty` | `stream.resume` | same | same |
| `CursorInvalid:Evicted` | error, reset | -32000 | `Empty` | `stream.resume`; a subscriber that fell behind the cache; a commit over a budget | same | same |
| `CursorInvalid:AheadOfHead` | error | -32000 | `Empty` | `stream.resume` | same | same |
| `CursorInvalid:StateMismatch` | error | -32000 | `Empty` | `stream.resume` | same | same |
| `InvalidAck` | error | -32000 | `LastSent` | `stream.ack` | same | same |
| `PageCursorInvalid:FrontierUnknown` | error | -32000 | `Empty` | A continuation whose version the store lacks | same | same |
| `PageCursorInvalid:AliasesChanged` | error | -32000 | `Empty` | `branch.alias.list` | same | same |
| `PageCursorInvalid:ReceiptChanged` | error | -32000 | `Empty` | `request.detail` | same | same |
| `PageCursorInvalid:WaitingExpired` | error | -32000 | `Empty` | `request.missing` | same | same |
| `FrontierRefExpired` | error | -32000 | `Empty` | A ref the host does not hold | same | same |
| `FrontierTooWide` | error | -32000 | `HeadLimit` | `frontier.begin` | same | same |
| `UnknownBase` | error | -32000 | `Empty` | A read's heads fail S2 §5.6's check | same | same |
| `UnknownAnchor` | error | -32000 | `Empty` | `at` names no admitted `Anchor` | same | same |
| `AnchorBranchMismatch` | error | -32000 | `AnchorBranch` | A branch read | same | same |
| `InvalidPath` | error | -32000 | `PathPosition` | `tree.resolve` | same | same |
| `PathNotFound` | error | -32000 | `PathFailure` | `tree.resolve` | same | same |
| `PathNotADirectory` | error | -32000 | `PathFailure` | `tree.resolve` | same | same |
| `AmbiguousPath` | error | -32000 | `AmbiguousDetail` | `tree.resolve` | same | same |
| `ResourceExhausted:Versions` | error, reset | -32000 | `Empty` | A read whose sets cannot be held together, or whose first row does not fit beside them. A stream's version that cannot be held. | same | same |
| `ResourceExhausted:Subscriptions` | error | -32000 | `Empty` | `stream.open`, `stream.resume` | same | same |
| `StoreCorrupt` | error, close | -32000 | `FatalDetail` | P6, "Failures" | closed | gone |
| `StoreIo` | error, close | -32000 | `FatalDetail` | P6, "Failures" | closed | gone |
| `CounterOverflow` | error, close | -32000 | `FatalDetail` | P6, "Failures" | closed | gone |
| `StoreStopped` | error | -32000 | `StopCause` | A call still queued at a fatal stop | closed | gone |

- **A `rejected` receipt is a result,** with any of the recorded codes of `deve-model`'s list. It changes neither the connection nor, except at `write.finish`, the assembly.
- **An assembly also goes** at its deadline and with its connection. The next call that names it gets `UnknownUpload`.
- **`same` for a write call** means after step 9: `session.bind` is closed already.

### Type `SpliceIndex`

| Field | Type | Meaning |
|---|---|---|
| `index` | `u32` | The first splice that starts before the previous one ends |

### Type `ByteLimit`

| Field | Type | Meaning |
|---|---|---|
| `limit` | `u32` | The bound in bytes |

### Type `HeadLimit`

| Field | Type | Meaning |
|---|---|---|
| `limit` | `u32` | 524,287 |

### Type `IncompatibleDetail`

| Field | Type | Meaning |
|---|---|---|
| `reason` | `IncompatibleReason` | |

### Type `IncompatibleReason`

| Variant | Content | Meaning |
|---|---|---|
| `version` | `SupportedVersions` | |
| `capability` | `MissingCapability` | |

### Type `SupportedVersions`

| Field | Type | Meaning |
|---|---|---|
| `supported` | `list<u32>` | |

### Type `MissingCapability`

| Field | Type | Meaning |
|---|---|---|
| `index` | `u32` | The first of `required_capabilities` that the host lacks |

### Type `BindDetail`

| Field | Type | Meaning |
|---|---|---|
| `reason` | `BindReason` | |

### Type `BindReason`

| Variant | Content | Meaning |
|---|---|---|
| `AlreadySent` | — | This connection has sent a `session.bind` before, whatever its answer |
| `AfterWrite` | — | After the first write call |
| `RootKey` | — | The root key is never bound |

### Type `AssemblyLimitDetail`

| Field | Type | Meaning |
|---|---|---|
| `limit` | `AssemblyLimitKind` | |

### Type `AssemblyLimitKind`

| Variant | Content | Meaning |
|---|---|---|
| `Connection` | — | Another assembly is open here or no upload number is left |
| `Host` | — | All assemblies together |

### Type `SessionKey`

| Field | Type | Meaning |
|---|---|---|
| `session_key` | `SignerKey` | |

### Type `ComputedDigest`

| Field | Type | Meaning |
|---|---|---|
| `computed` | `Digest` | The host's |

### Type `HostRepo`

| Field | Type | Meaning |
|---|---|---|
| `repo` | `RepoId` | The host's |

### Type `LastSent`

| Field | Type | Meaning |
|---|---|---|
| `sent` | `u64` | The last message sent |

### Type `AnchorBranch`

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | The anchor's |

### Type `PathPosition`

| Field | Type | Meaning |
|---|---|---|
| `component` | `u32` | The first component that breaks S2 §7 |

### Type `PathFailure`

| Field | Type | Meaning |
|---|---|---|
| `version` | `Version` | |
| `parent` | `NodeId` | The last node reached |
| `component` | `u32` | The component looked up under it |

### Type `AmbiguousDetail`

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `version` | `Version` | |
| `parent` | `NodeId` | |
| `component` | `u32` | |
| `name` | `Text[1..255]` | |
| `candidates` | `list<Candidate>` | By ID |
| `next?` | `Token` | The rest, by `tree.resolve` with this `page` |

### Type `Candidate`

| Field | Type | Meaning |
|---|---|---|
| `id` | `NodeId` | |
| `kind` | `NodeKind` | |

### Type `FatalDetail`

| Field | Type | Meaning |
|---|---|---|
| `outcome?` | `FatalOutcome` | Present exactly when the call was a settling call |

### Type `FatalOutcome`

| Variant | Content | Meaning |
|---|---|---|
| `unknown` | — | Ask `request.status` of the next host |

### Type `StopCause`

| Field | Type | Meaning |
|---|---|---|
| `cause` | `Text` | `StoreCorrupt`, `StoreIo` or `CounterOverflow`. The call was not tried. |

### Codes that never cross this wire

`RecoveredPending`, `JournalCorrupt`, `JournalInstanceMismatch`, `JournalKeyUnavailable`, `NeedsConfirmation`, `NotAbandonable`, `RevocationTooLarge`, the codes of P4's key files except the two signer codes above, and P4b's identity refusals except `InitLedgerNotEmpty` are the CLI's own. The pipe reports device startup failures. After upgrade a failed store opening is an `OpenFailed` answer to `hello` with the same `StartFailure` detail.

## Around the messages

**HTTP,** before the upgrade: 400 when `deve.v1` is not among the subprotocols offered, 503 at the connection limit. Each has an empty body and closes the connection.

| Close code | Reason | When |
|---|---|---|
| 1008 | `InvalidCallId`, `DuplicateCallId`, `IncompatibleClient`, `BadSessionProof` | As in "Errors", after the error if there is one |
| 1009 | `MessageTooLarge` | After the error, if it can still be sent |
| 1011 | `OpenFailed`, `StoreCorrupt`, `StoreIo`, `CounterOverflow` | A refused opening or the fatal sequence of this instance |
| 1001 | empty | A clean stop on a signal. An idle instance has no connections to close |

- **A connection ends** with zero or more answers, then at most one Close. Any of them can be lost at a deadline.
- **At an instance's fatal stop** (P6, "Failures"), the call whose job failed gets the cause as its error, with `outcome: "unknown"` if it was a settling call. Each call still queued gets `StoreStopped`: it was not tried. A call the host had not read when the failure reached its connection gets no answer, a `hello` among them, as at a clean stop (D121 (2)). Then comes the Close with the cause's code, also on an attached connection that had no call. A connection whose Close for a clean stop the host had already decided when the store failed is closed with 1001: a Close has the reason that was true when the host issued it (D121 (2)).
- **At a clean stop,** the host settles the writes the engine has queued and sends what is ready. A call it has not read gets no answer, and a `hello` that arrives once the stop has begun may get none.
- **After either, an unanswered write is open.** It can be committed, rejected, waiting or unknown, and the Close does not tell. The client keeps its journal and follows P6's recovery: it connects again, binds the original key, asks `request.status`, and resends the original bytes on `unknown` or `waiting`. A stream resumes from the last installed cursor.
- **The read, write and handshake deadlines** drop the connection with no Close frame.
- **A frame that is not legal WebSocket,** or text that is not UTF-8, is closed by the WebSocket layer, with its own code.

### Type `PipeLine`

One compact JSON line for each event on the standard output of `deve host --spawned`. An automatic launch starts the device listener without an initial store. A later store opening succeeds or fails on its own `hello`.

| Field | Type | Meaning |
|---|---|---|
| `event` | `PipeEvent` | |

### Type `PipeEvent`

| Variant | Content | Meaning |
|---|---|---|
| `opening` | — | Only for a store explicitly named at startup |
| `ready` | — | The device socket accepts |
| `failed` | `StartFailure` | The host exits |

### Type `StartFailure`

| Field | Type | Meaning |
|---|---|---|
| `code` | `Text` | A start code |
| `detail` | `StartDetail` | |

### Type `StartDetail`

| Field | Type | Meaning |
|---|---|---|
| `path?` | `Bytes` | `EndpointRefused`: the path at fault, raw. It is the directory, the one above it that fails, or for `TooLong`, `NameInUse` and `Io` on the name, the socket's whole path. |
| `reason?` | `EndpointReason` | `EndpointRefused` |
| `errno?` | `u32` | `EndpointRefused` with `Io`: the system's error number |
| `found?` | `u32` | `SchemaUnsupported`: the store's version |

### Type `EndpointReason`

| Variant | Content | Meaning |
|---|---|---|
| `Missing` | — | `--runtime-dir` names nothing |
| `NotADirectory` | — | Another file type, or a symlink |
| `Owner` | — | Not the user's, or above it one that is neither the user's nor root's |
| `Mode` | — | Not 0700, or above it one that others can write, without the sticky bit |
| `Acl` | — | It carries an ACL entry, or its ACL cannot be read |
| `TooLong` | — | The socket's path is over 103 bytes |
| `NameInUse` | — | The name exists and is not a socket of the user's, or a connection to it was not refused with `ECONNREFUSED`, or the device or inode changed between checks. Leave the file in place. |
| `Io` | — | Another system call on the directory or the name failed, such as opening it, `unlink`, `bind` or `listen` |

The CLI prints the path, the reason and the remedy. For `TooLong` it adds the path's length and the limit.

| Reason | Remedy |
|---|---|
| `Missing` | Create it with mode 0700, or name another with `--runtime-dir` |
| `NotADirectory`, `Owner` | `--runtime-dir` |
| `Mode` | `chmod 700` when the path is the directory itself, else `--runtime-dir` |
| `Acl` | `chmod -N` on macOS, `setfacl -b -k` on Linux, or `--runtime-dir` |
| `TooLong` | `--runtime-dir` |
| `NameInUse` | Check what owns the name or use `--runtime-dir` |
| `Io` | What the system says for `errno`, or `--runtime-dir` |

| Start code | Detail |
|---|---|
| `DeviceLocked`, `DeviceBusy`, `FolderStopping`, `RepeatedCrash`, `StoreMissing`, `StoreLocked`, `LocksUnsupported`, `StoreCorrupt`, `StoreIo`, `CounterOverflow`, `PinMismatch`, `LimitsLowered`, `DerivedMissing`, `DeviceKeyUnavailable` | `{}` |
| `SchemaUnsupported` | `found` |
| `EndpointRefused` | `path`, `reason`, and `errno` for `Io` |

A losing child reports `DeviceLocked` and its client keeps polling. `StoreLocked` is an exclusive store refusal. `DeviceBusy` is a capacity refusal. `FolderStopping` means the preceding instance has closed its store and its folder thread has yet to return. `RepeatedCrash` refuses an automatic open after three attributed crashes. A named initial store on an explicit host start is allowed. `HostStartTimeout` and `HostDied` are the CLI's own reports.

## Tokens

A client keeps a token and sends it back, and never reads it. The layouts are fixed here so that two hosts of one protocol agree, and so that a test can damage one.

`token = version: u8 ‖ kind: u8 ‖ fields ‖ SHA-256("deve-notebook.token\0" ‖ all before)[0..16]`, with version 1 and integers big-endian.

| Kind | Token | Fields |
|---|---|---|
| 1 | Live cursor | `SHA-256(instance)[32] ‖ generation[16] ‖ repo[32] ‖ branch[16] ‖ scope: u8 (0 tree, 1 document) ‖ DocId[32] (zeros for the tree) ‖ n: u64 ‖ prefix fingerprint[32] ‖ version fingerprint[32]` |
| 2 | Read page | `query[32] ‖ version fingerprint[32] ‖ order: u8 (1) ‖ position` |
| 3 | Alias page | `table fingerprint[32] ‖ row: u64 ‖ offset: u32` |

- **`query`** is the SHA-256 of the compact form of `{"method":…,"params":…}`, with `at`, `page` and an empty `filter` left out.
- **The position names the next thing to send,** not the last one sent:

| Method | Position |
|---|---|
| `tree.list` | `name length: u8 ‖ name ‖ NodeId[32]` |
| `tree.resolve` | `component: u32 ‖ NodeId[32]` |
| `view.get`, `view.checkout` | `0x00 ‖ NodeId[32]` in the tree, or `0x01 ‖ DocId[32] ‖ scalar offset: u32` |
| `anchor.list` | `h: u64 ‖ OpId[32]` |
| `history.list`, `identity.grants` | `h: u64 ‖ OpId[32] ‖ field: u8 ‖ offset: u32` |

- **`field`** is 0 `parents`, 1 `auth_deps`, 2 the payload's first sliced field, 3 its second. `offset` counts elements, or scalars of a text.
- **A place has one position.** The start of a row, a document or an alias is field 0 and offset 0, also when that field is empty. Inside a row it is the first element not yet sent, in the first field that still has one. When no field has one, the row is complete, and the position is the start of the next. Any other position is `Token`.
- **The engine's cursors differ:** a tree's or a repository's holds the last key sent (`read.rs`). Part 6 turns a position into the engine's cursor inside the cut that judges it (N7).

## Sizes

`check.py` builds each case in the compact form and compares it with the last column. It gives every field its own widest value, also where two of them cannot occur together, so the column is an upper bound. For the document array and `view.inclusion` it is exact, the call and its answer having the same ID.

| Case | Bound | Constructed |
|---|---|---|
| `stream.part` with one insert run, without its text | 1,148 | 374 |
| `snapshot.part` with one run, without its text | 1,148 | 357 |
| A continuation of `view.get` without its document array | 4,096 | 473 |
| A continuation of `view.checkout` without its document array | 4,096 | 478 |
| A continuation of `tree.resolve` without its components | 4,096 | 488 |
| A continuation of `tree.list` | 4,096 | 868 |
| A continuation of `history.list` | 4,096 | 675 |
| A continuation of `anchor.list`, its name escaped | 4,096 | 2,002 |
| A continuation of `identity.grants` | 4,096 | 507 |
| A continuation of `branch.alias.list` | 4,096 | 287 |
| `request.detail` | 4,096 | 437 |
| `request.missing` | 4,096 | 379 |
| `frontier.heads` | 4,096 | 258 |
| 30,000 document IDs, as an array | 2,010,001 | 2,010,001 |
| A write's answer with a full receipt and `next_base` | 262,144 | 180,594 |
| A page of 1,024 ops of `request.detail` | 2,097,152 | 88,248 |
| The answer to the widest `view.inclusion` call | 2,097,152 | 1,381,696 |
| One `anchor.list` row with its page | 2,097,152 | 109,186 |
| One fragment of `identity.grants` without its slices | 4,096 | 1,290 |
| One fragment of `history.list` without its slices | 4,096 | 630 |
| `AmbiguousPath` without its candidates | 8,192 | 6,567 |

## The examples

Each entry of `examples.json` is one exchange: what the client sends, and what the host answers or pushes.

- **`id`** is stable, and names the example in tests.
- **`class`** is `host` or `codec`.
  - A `host` example can be replayed, as the next section says.
  - A `codec` example shows a form that needs a state the fixtures do not have. A test decodes and encodes it, and no host sends it. Its own values still agree: a receipt with its fingerprint and pages, a version with its heads, a token with its call and its page. `form` is `entry` where a receipt is a signed entry's.
- **`send`** is the call, or **`raw`** its exact text where the spelling is the point. `binary` sends that text as a binary message, and `size` stands for a message of so many bytes.
- **`fill`** puts generated base64 at a path under `send` or `reply`. Start with `head`. Append so many `zeros`, or `unit` so many `times`, or the `ids` 1 to n of 32 bytes each. For `revocations`, append the sorted IDs of n root revocations of B5's `g4`. Each has that grant as its only parent, no auth deps, reason `revoked` and B5 intent 1 through n. Take bytes `from` to `to` of the result. **`repeat`** says how often the one element of a list under `reply` comes.
- **`cause`** explains a Close with no reply. It names a fatal error, a clean `stop` or a call ID still `in-flight`.
- **`reply`**, **`pushes`** and **`close`** are what comes back. `http` is a refused upgrade, and `pipe` a line of a starting host.
- **`diff: true`** marks `row.BuilderDefect` alone. A test host injects a failure of the diff's check. The product accepts whole texts with S2's signed v1 limits (D136). The negative codec fixtures keep explicit control of the decoder's capability.
- **`method`** types a reply that has no call. **`note`** is for the reader.

### The test host

- **Each example starts fresh:** a new copy of its `store`, a new host and a new connection. The examples in `before` run first, in their order, on that one connection. Each call waits for what the one before it lists.
- **`hello`** goes first, with the parameters of the example of that name, and is not listed. An example with `session: "new"` sends its own first message instead.
- **The session's key** is the store's `host_key` until `session.bind` succeeds.
- **A store** is P5's ([the vector set](../research/2026-12-15-p5-vectors/README.md)), with every op signed by its own test seed. It is filled by the ledger's delivery, not by calls: one commit for each op of `admitted`, in that order. So `store_C7` stands at commit 4. `store_0` is empty, and `store_G` holds `g1` alone.
- **`connection: "new"`** sends the example's call on a new connection to the same host, after its `hello`. The former one is closed, with its assembly and its subscriptions, and its call IDs may occur again. The records, the judgments and the refs are the host's, and stay.
- **`fixture`** gives the values that the exact bytes depend on: the `instance`, the `generation`, the first `challenge`, and the configured limits `snapshot_bytes` and `read_deadline_ms`.
- **Each later connection** adds one to the previous challenge as a big-endian 256-bit integer. Only the test host uses this sequence. The product uses fresh OS randomness.
- **`limits`** sets a host's budgets for an example and for those in its `before`:
  - `page_rows`: the rows of a page;
  - `held_heads`: the heads that all the held sets may have together, the least recently used going first;
  - `connections`, `subscriptions`: their number, for the host and for one connection;
  - `assemblies_bytes`, `snapshot_bytes`, `window_min_bytes`: also reported by `hello` in `Limits`, including the implicit `hello`;
  - `window_max_bytes`, `window_total_bytes`: the cap of one window, and of a connection's together;
  - `clock`: null for none, also while the store is filled.
- **`volatile`** lists paths that may differ on a real host. These are `frontier_ref`, `judgment`, cursors and `received_ms_local`, the `instance` in `hello` and `repo.status`, and the challenge and two configured limits in `hello`. A path set by the example's own `limits` is never volatile. The test host checks its fixture values and cursors exactly. It matches refs and judgments one to one and checks the form of local times.
- **`use`** replaces a value of `send` by the one that an earlier example's actual reply had there.
- **Order.** The pushes of one subscription come as listed, after the answer that opened it. A write's answer may come before, between or after the pushes of its commit.

The `host` replies are derived from the specs, twice: by `gen.py` and by the checker's model. A throwaway test ran the single calls that the engine already had on 2026-12-20 (`4301f1663`): creates, `doc.edit`, signed entries and the one-page reads gave the same receipts, versions, rows and codes. The others wait for a real host (parts 4 to 8). A wrong one is corrected here, as a change to this spec.

## Choices made here

S2 and P6 leave these open, and they are behaviour, not spelling. The owner waived a review of P6 part 0's open points (D72), so Claude took each answer below and listed them to the owner, who may change any. D72 names W1 to W25. W26 and W27 came out of the second and third reviews and were taken the same way.

| # | Choice | Why |
|---|---|---|
| W1 | **One order of errors in `params`:** field by field in the table's order, each field `Missing`, `Duplicate`, then its value; unknown members last. Faults of the envelope are `InvalidRequest`. | The answer must not depend on the member order a client chose, and the examples are exact. |
| W2 | **`hello.version` is its first field,** so another version is `IncompatibleClient` whatever else is there. | A later protocol may add members. Its client must get that code, not `InvalidParams`. |
| W3 | **A second `hello`** is `InvalidRequest`, and changes nothing. | S2 says only that it is the first call. Closing would also do, and gains nothing. |
| W4 | **`request.detail` with no record, or only a claim,** is `PageCursorInvalid:ReceiptChanged`. | After a restore the receipt is no longer there. The client's next step is the same: ask for the status. |
| W5 | **A failure after `stream.open` or `stream.resume` has answered is a pushed reset:** `SnapshotTooLarge`, `ResourceExhausted:Versions` or `CursorInvalid:Evicted`, and no other code. | The host answers before it has read the pages, so it cannot know. This changes S2 §8's rows. |
| W6 | **A commit over the client's staging limit** is reset with `CursorInvalid:Evicted`. | The client must take a new snapshot, and that code already says so for a commit over the delivery row's budget. `SnapshotTooLarge` would tell it that a snapshot cannot help. |
| W7 | **A second `begin`** with the same description answers the progress, and does not extend the deadline; with another, it is refused, and the open assembly goes on. | S2 states the first half. Replacing the open one would lose its parts to a mistake. |
| W8 | **A set already held keeps its ref.** The refs of one response are held together, so a page ends before a row whose ref does not fit. If the first row does not fit, the read is `ResourceExhausted:Versions`. | A page whose own refs had expired would be useless. The cost is shorter pages when anchors are wide. |
| W9 | **An `applied_cursor` is checked** against what this subscription can have installed, on the connection alone, and then only noted. | The client resumes with its own cursor, so the host needs it for nothing else. A wrong one is a client fault worth reporting. |
| W10 | **A window below the minimum is refused; one above the cap for one subscription is lowered,** and the answer says what was granted. A window is never lowered to fit the connection's total: that is `ResourceExhausted:Subscriptions`. | S2 says "negotiated upward" and "capped". |
| W11 | **A clean stop does not read further calls,** and closes with 1001. | P6 says "refuses new calls" and names no code. Not reading them needs none, and the client's recovery is the one it has for any disconnect. |
| W12 | **Signer failures keep S2's key-file codes** `SignRefused` and `DeviceKeyUnavailable` on the wire. | P6 says "an error, unrecorded", and names none. |
| W13 | **An empty document set is legal.** Its answer has no part, and the tree's version. | A client that computes the set needs no special case. |
| W14 | **A new code `BuilderDefect`,** unrecorded, only for the engine's error of that name: an edit's diff that failed its own check. The host keeps running. | P5-6 step 3 gave the engine this error, and the store is intact. Neither S2 nor P6 says what a client gets. Stopping the host, as for `StoreCorrupt`, would turn one bad command into an outage. |
| W15 | **`commit.end` carries the new `version`,** not only its fingerprint. | S2 §5.3 has the client install the heads with each commit, and its next write names them as the base. A fingerprint does not give them. |
| W16 | **Charge 1,024 bytes per staged snapshot or commit plus the sum over what was sent** (["Streams"](#streams)), and the client discards and closes when the host's count differs. | P6 wants one limit that both ends compute alike and that bounds the client's memory. |
| W17 | **No new code for a misshapen upload.** A part beyond the last is `Gap`, one over its place is `PartTooLarge`, and a short one is held until `finish` says `Incomplete`. | So the assembly never holds more than `begin` charged. |
| W18 | **`stream.resume` checks in one order:** generation, scope, ahead of the head, evicted, prefix, state. | The first three need no history. A client's next step is the same for all. |
| W19 | **JSON nested deeper than 127** is `ParseError`. | One protocol limit bounds nesting even on paths that skip values. |
| W20 | **One `session.bind` for each connection,** also when it was refused. | S2 §1.2 says "at most once". Connecting again is cheap. |
| W21 | **Alias names get no new limit.** A name too long for `branch.alias.resolve` is found through the list. | P5 left the name open, and a write can already store it. |
| W22 | **A number that runs out refuses the next call** with the limit's own code. | It takes 2³² calls on one connection. |
| W23 | **A read's checks have one order:** the path, `at`, the token, the heads, the position. | The examples are exact, and the engine already judges a path first. |
| W24 | **`EndpointRefused` gains the reason `Io`** with the system's error number, and the CLI takes the remedy from a fixed table. | P6 lists the checks, but not a failed `bind` or `unlink`. |
| W25 | **Another key's judgment is `WaitingExpired`,** like one that never was. | No session learns what another key has asked. |
| W26 | **Test connections count up from the fixture's challenge.** | Each proof has reproducible bytes and belongs to one connection. |
| W27 | **Take the cut when the snapshot starts.** | No cut can be evicted while the snapshot waits. The snapshot includes intervening commits, so the host need not replay them. |

**In S2's errata with O5,** since this document needs them: `SnapshotTooLarge`'s row, and `ResourceExhausted:Versions` also as a reset (W5); the two signer codes as errors (W12); `BuilderDefect` (W14); the version in each commit's end (W15).

**Frozen with the document, and spelling only:** the outer form of a choice; the field names, the order of members and the widths of the integers; `message` equal to the code; the added facts in an error's detail, such as `computed`, `session_key` and `sent`; `new` as a flag; the token layouts; the numbering from 1; the shape of a pipe line.

## Checks

```bash
python3 docs/research/2026-12-19-p6-host-ipc/wire/check.py
python3 docs/research/2026-12-19-p6-host-ipc/wire/check.py --controls
python3 docs/research/2026-12-19-p6-host-ipc/wire/check.py --sweep
python3 docs/research/2026-12-19-p6-host-ipc/wire/gen.py --check
```

**`check.py`** shares no code with `gen.py`. It checks:

- **The document.** Compare the tables with S2's catalog and code list and `crates/deve-model/src/code.rs`. Check selected passages of S1, S2 and P6 (`sources`). The checker states the other bounds and the staged charges itself.
- **The `host` examples.** [`host.py`](../research/2026-12-19-p6-host-ipc/wire/host.py) replays each chain on its store. It decodes by the tables, verifies proofs and frame signatures and derives the listed replies and pushes. Check each step, including `before`, and the list of volatile paths.
- **The `codec` examples.** Check spelling and types. Join receipt pages, check fingerprints and compare the details with known ops or S1 vectors where available. Join the listed split views, history and aliases. Check the calls and Close causes of injected errors. The whole edit uses a known live base. The checker does not run the diff or inject the fault.
- **Coverage.** Count methods, result forms, codes, both cases of optional members and the spellings and refusals listed for S2 §4.2 in `check.py`.
- **The sizes** of the table above.

**Limits of the model.** A refusal fails the check. Signed trials use the fixture bodies `g1`, `g4`, `c0`, `m1` and `t0`. Their validity is given. A successful trial with more than two new bodies out of dependency order is refused. The model also refuses competing inserts, concurrent tree histories, commands and streams on proposals, and commands outside its grant, edit and control cases. It refuses view continuations in host replay and a page on an unambiguous path. The assembly clock advances only in direct tests. The codec checks refuse overlap and conflict details outside S1's vectors and view cuts before an empty tree. Parts 4 to 8 replay the examples on the real host.

**`--controls`** expects a named diagnostic for each damage, no report for legal chains and exact results or faults for direct model tests. All three reviews have controls.

**`--sweep`** samples mutations. It drops members, changes scalars and trims, repeats or reverses arrays under the roots in `EXPECTED` and `GIVEN` of `controls.py`. It descends into the first four and last array items only. It skips example IDs, classes, notes, fixtures and store definitions. A changed host expectation is compared with a saved exchange. Other changes run one example and the page checks, without a new coverage pass. Only a replay that gives the original final reply, pushes, Close and HTTP status counts as the same answer. Other survivors must match `ACCEPTED`.

For tables it drops data rows and changes selected cells as listed in `rewritten`. It skips headers, separators and tables headed by `#` (the choices). These trials include coverage and sizes unless an earlier check stops them. Both counts separate rule reports, model refusals and unexpected exceptions. An exception gives no evidence for a rule.

## Agent binding erratum (D150)

For [`session.bind`](#method-sessionbind), the optional result field `author` can now be present for another key. Give the agent author chosen by the engine at bind under [S2's D150 rule](2-s2.md#agent-sessions-d150), or omit the field when there is none. On proof of the host key, keep the exact `hello` author, including its absence. The client must check the returned key and replace the binding as one pair. The field, the proof bytes and the protocol version are unchanged. Ship the client change first or together with this host.
