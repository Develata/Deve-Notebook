# Phase 2 P6, part 0: the wire document (`deve.v1`)

- **Status: draft, not reviewed.** Part 0 of [2-p6.md](2-p6.md) (D71). `codex-reviewer` reviews it, then the owner answers ["Choices made here"](#choices-made-here), before part 1 starts. After that, a change to this document or its examples is a change to P6's spec.
- **What it fixes:** the JSON of every call, result, error and push between a client and `deve host`, and the state after every refusal. What a call means is S2's ([2-s2.md](2-s2.md)) and P6's, cited here and not restated.
- **The examples:** [`wire/examples.json`](../research/2026-12-19-p6-host-ipc/wire/examples.json), written by `gen.py`.
- **The checker:** [`wire/check.py`](../research/2026-12-19-p6-host-ipc/wire/check.py). It reads the tables of this document as the schema, and shares no code with `gen.py`.

**How to read a table.** The checker parses them, so their form is fixed:

- `### Type`, `### Method` and `### Push` headings name what the next tables define.
- A `Field` table is a JSON object. `name?` is optional: an absent member means "none".
- A `Variant` table is a choice. A variant whose content is `—` is the JSON string of its name. Any other is an object with exactly one member, the variant's name. So `At` is `"tip"` or `{"anchor": "…"}`.
- `list<T>` keeps its order. `set<T>` is an array strictly increasing by decoded raw bytes. `[a..b]` bounds the number of elements, or the bytes of a `Text`.

## Values

| Name | JSON | Meaning |
|---|---|---|
| `bool` | boolean | `true` or `false` |
| `u8`, `u16`, `u32` | number | Unsigned decimal, in range. No sign, fraction or exponent. |
| `u64` | string | `0` or `[1-9][0-9]*`, at most `18446744073709551615` |
| `Text` | string | Any Unicode scalar values. No normalization. |
| `OpId`, `NodeId`, `DocId`, `RepoId`, `ActorId`, `SignerKey`, `Digest` | string | 64 lowercase hex digits |
| `BranchId`, `IntentId`, `RequestId`, `Judgment`, `FrontierRef` | string | 32 lowercase hex digits |
| `Bytes` | string | Canonical base64 (S2 §4.2) |
| `Bytes32`, `Signature` | string | Canonical base64 of exactly 32 and 64 bytes |
| `Token` | string | Canonical base64 of a token (["Tokens"](#tokens)). Opaque to a client. |
| `PartData` | string | Base64 that the assembler checks, not the params decoder: bad base64 is `AssemblyBroken:InvalidBase64` |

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

1. **Size.** Over 2 MiB, by the frame header or the sum of the frames: `MessageTooLarge` with `id` null, then Close.
2. **A binary message:** `InvalidRequest` (`Binary`), `id` null.
3. **JSON syntax** (RFC 8259): `ParseError`, `id` null. An escaped lone surrogate is legal syntax, and step 10 refuses it.
4. **One object.** An array is `InvalidRequest` (`Batch`), another value `NotObject`, a member name that occurs twice at the top level `Duplicate`. `id` is null in all three.
5. **The call ID.** With no `id` member the message is dropped, with no answer, whatever else it holds. An `id` that is not a string of 1–128 bytes of `[A-Za-z0-9._:-]` closes the connection with the reason `InvalidCallId`. An `id` still in flight closes it with `DuplicateCallId`. An ID is in flight until its response has been handed to the transport.
6. **The rest of the envelope:** a member other than the four is `InvalidRequest` (`Unknown`), then `jsonrpc` not `"2.0"` (`Version`), then a missing `method` or one that is not a string (`Method`).
7. **`hello`.** Before it has succeeded, any other method is `HelloRequired`. After it has, `hello` is `InvalidRequest` (`HelloRepeated`).
8. **The method:** `MethodNotFound`.
9. **A write call** closes `session.bind` here, also when a later step refuses it. The write calls are the 12 commands, `entry.submit` and `write.begin`.
10. **The params,** below.
11. **The method's own checks,** in the order its section gives.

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

**An object** is checked in this order, at every depth:

1. a member the table does not have: `Unknown`, on the object itself;
2. a member that occurs twice, compared after unescaping: `Duplicate`, on the first such member in the table's order;
3. each member of the table, in the table's order, completely before the next one: `Missing`, then its value.

**A value** is checked in this order: `Null`, `Type`, then the rules of its type. An array checks its length first, then each element, then `Order`, on the first element that is not above the one before it. A command's own bound (`ReservedNode`, `InvalidName`, `MessageTooLong`, `AliasReserved`, `SplicesOutOfOrder`) is the last rule of its field, so it comes before any later field is read (P5-0).

So the member order a client chose never changes the answer. The one exception is **`hello`: its `version` is read first,** before unknown members. Another version answers `IncompatibleClient`, whatever else a later protocol put beside it.

### Type `InvalidParamsDetail`

| Field | Type | Meaning |
|---|---|---|
| `field` | `Text` | The path from `params`, such as `at.frontier[2]`; `params` for the object itself. Only names of this document and indices, never a client's text. |
| `rule` | `ParamRule` | The rule that failed |

At `write.finish` the assembled bytes are called `request`. A failure of their strict decoding names `request`, or `request.version`, `request.form`, `request.method_version`, `request.merge`, `request.input` or `request.expected` where that field's own value is wrong: `Value` for the two versions, `Variant` for the others. An entry with no frame is `Length` on `request`. A command's own bound then names `request.name` and so on, in the order above.

### Type `ParamRule`

| Variant | Content | Meaning |
|---|---|---|
| `Unknown` | — | The object has a member that its table does not have |
| `Duplicate` | — | The member occurs twice |
| `Missing` | — | A required member is absent |
| `Null` | — | `null` |
| `Type` | — | Another JSON type; for a choice, neither a string nor an object with one member |
| `Surrogate` | — | A lone surrogate |
| `Integer` | — | Not the one decimal form of an unsigned integer, or out of range |
| `Hex` | — | Not the exact number of lowercase hex digits |
| `Base64` | — | Not canonical base64, or not the exact number of bytes |
| `Variant` | — | A choice this document does not have, or one spelled in the other form |
| `Order` | — | A set is not strictly increasing |
| `Length` | — | Too few or too many elements or bytes |
| `Value` | — | A legal integer that this field does not take |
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

A set the host already holds keeps its `frontier_ref`, and using it makes it recent again. So every page of one listing carries the same ref.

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
| `docs` | `set<DocId>[1..30000]` | A set of documents |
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
| `count` | `u32` | The number of heads |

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
| `new` | `bool` | `true` when this occurrence stored it |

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
| `whole` | `Text` | The whole new text. `Unsupported` until P5-7 fixes the diff's constants. |

### Method `doc.create`

**Params:** `Command`, then

| Field | Type | Meaning |
|---|---|---|
| `parent` | `NodeId` | |
| `branch` | `BranchId` | |
| `base` | `set<OpId>` | |
| `intent` | `IntentId` | |
| `name` | `Text` | 1–255 bytes, or `InvalidName` |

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
| `name` | `Text` | Not `main`, or `AliasReserved` |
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

One connection has at most one assembly, a write's or a Frontier's (S2 §4.3, §5.6).

- **`begin`, its own checks:**
  1. `write.begin`: `CreatingKeyMismatch`, then `RequestTooLarge`. `frontier.begin`: `total_bytes` is `4 + 32 × k` for a `u32` `k`, else `InvalidParams` (`Value`), then `FrontierTooWide` (P6, "Sessions").
  2. `total_bytes` at least 1, and `part_count` its number of 256 KiB parts: `InvalidParams` (`Value`) on the one that is wrong.
  3. An open assembly with the same description answers its progress. Any other open assembly is `AssemblyLimit` (`Connection`), and goes on.
  4. The host's budget: `AssemblyLimit` (`Host`).
- **`part`, `finish` and `abort`, their own checks:** `UnknownUpload` when the connection has no assembly of that kind under that ID. Then, for a write, `AssemblyBroken:IdentityChanged`.
- **`part`:** then `Gap`, `InvalidBase64`, `PartTooLarge`, and for a repeated index `PartChanged`. A part that is neither full nor the last, or a last one of the wrong length, is found at `finish`.
- **`finish`:** then `AssemblyBroken:Incomplete`. For a write, the strict decoding (`InvalidParams` or `MethodNotFound`), the command's own bounds, and S2 §1.5 from row 3. For a Frontier, its digest (`DigestMismatch`), then its count and its order (`InvalidParams` on `heads`, `Mismatch` and `Order`). **The assembly is gone after any `finish` that found it,** whatever the answer.

### Type `Upload`

| Field | Type | Meaning |
|---|---|---|
| `upload_id` | `u32` | Numbered from 1 on each connection, never reused |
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
| `request_conflict` | — | A record with another digest |

### Method `request.detail`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `request_id` | `RequestId` | |
| `digest` | `Digest` | |
| `fingerprint` | `Digest` | The receipt's |
| `section` | `u8` | 1, the ops; 2, the detail; else `Value` |
| `page` | `u32` | From 0 |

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

**Its own checks:** a judgment the host does not hold is `PageCursorInvalid:WaitingExpired`; one of another key, request ID or digest is `InvalidParams` on `judgment` (`Mismatch`); then `NoSuchPage`.

## Reads

- **Every page carries its `version`,** and `next` while the listing goes on. The host chooses the page's size. A page holds at least one row or fragment.
- **A continuation** repeats the call with `page` set to `next`, and `at` naming the returned version (P6, "Versions, pages and tokens"). With a `page`, `at` as `tip` or `anchor` is `InvalidParams` on `at` (`Value`).
- **A read's own checks:** `at` resolves (`FrontierRefExpired`, `UnknownAnchor`, `AnchorBranchMismatch`), then the token (`InvalidParams` on `page`, `Token`), then the heads (`UnknownBase`, or with a token `PageCursorInvalid:FrontierUnknown`), then the token's position (`Token`).
- **A row too large for a page** goes out in fragments. Each repeats the row's fixed-width fields. Each `list`, `set` or `Text` marked *sliced* holds only this fragment's slice, possibly empty; the row's value is the slices joined in order. The sliced fields fill one after another in the table's order, and `more` is `true` on every fragment but the last.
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

`InvalidPath` is judged over all components, after `UnknownBase` and before any lookup.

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
| `parts` | `list<ViewPart>` | The tree first, then the documents by ID. Each part of the scope appears at least once, also when it is empty. |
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
| `grant?` | `OpId` | The grant it was signed under |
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

A response never evicts a ref that it carries: the page ends before the row whose ref would, and always holds one row.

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

### Method `frontier.heads`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `frontier_ref` | `FrontierRef` | Or `FrontierRefExpired` |
| `page` | `u32` | From 0, or `NoSuchPage` |

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `heads` | `set<OpId>[1..1024]` | |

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

**Result:**

| Field | Type | Meaning |
|---|---|---|
| `version` | `u32` | 1 |
| `capabilities` | `list<Text>` | Empty in Phase 2 |
| `repo` | `RepoId` | |
| `instance` | `Bytes` | The store path's raw bytes |
| `host_key` | `SignerKey` | |
| `author?` | `ActorId` | The bound author, when there is one |
| `challenge` | `Bytes32` | |
| `limits` | `Limits` | |

### Type `ClientInfo`

| Field | Type | Meaning |
|---|---|---|
| `name` | `Text` | |
| `version` | `Text` | |

### Type `Limits`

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
| `author?` | `ActorId` | Present only for the host's own key, as at `hello` |

**Its own checks:** `BindNotAllowed` (`AlreadyBound`, `AfterWrite`, `RootKey`, in this order), then `BadSessionProof`.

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

- **One numbering.** `subscription` counts from 1 on each connection and is never reused. Every push of a subscription carries `message`, consecutive from 1, also across a snapshot and the changes after it. `part` counts from 0 in each snapshot and each commit.
- **`stream.open`** answers at once, then pushes `snapshot.begin`, its parts and `snapshot.end`, then each commit after the cut. A subscription has one snapshot, so it needs no other ID.
- **`stream.resume`** pushes the commits after the cursor, with no snapshot.
- **A write's answer and the pushes of its commit** come in no fixed order.
- **`stream.reset`** is a subscription's last push. A later `stream.ack` or `stream.close` of an ended subscription answers `{}` and does nothing. A number this connection never had is `InvalidParams` on `subscription` (`Value`).
- **The staged size** is what the client's staging is charged, and both ends compute it from the entries as sent:

| Entry | Bytes |
|---|---|
| A head of `snapshot.begin`'s version, listed or not | 32 |
| Text, inserted or in a snapshot | Its UTF-8 bytes |
| A `Run` | 72 |
| A `Node` | 65, and its name's bytes |
| An `insert` change | 76, and its text |
| A `delete` change | 8 |
| A `TreeChange` | 33, and for each `before` and `after` 32 and its name's bytes |

### Type `Subscription`

| Field | Type | Meaning |
|---|---|---|
| `subscription` | `u32` | |
| `window_bytes` | `u32` | The window granted: what was asked, or the connection's cap if that is less |

### Method `stream.open`

**Params:**

| Field | Type | Meaning |
|---|---|---|
| `branch` | `BranchId` | |
| `scope` | `Scope` | `tree` or `doc`; another is `Unsupported` |
| `window_bytes` | `u32` | At least `window_min_bytes`, or `Value` |

**Result:** `Subscription`

**Its own check:** `ResourceExhausted:Subscriptions`.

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

**Its own checks:** `InvalidAck` for a message not sent yet. An `applied_cursor` is `InvalidParams` (`Token`) unless it is a live cursor of this branch and scope, and `InvalidAck` when it is later than the last one sent. A lower number than before adds nothing.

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
| `text` | `list<TextChange>` | Applied one after another: each position counts after the changes before it |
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
| `fingerprint` | `Digest` | The new version's |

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

A snapshot over `snapshot_bytes` is reset with `SnapshotTooLarge`, as soon as the host knows it. A commit over it is reset with `CursorInvalid:Evicted`, as a commit over the delivery row's budget is (S2 §5.1), and a new snapshot recovers both.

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
| `BindNotAllowed` | error | -32000 | `BindDetail` | `session.bind` | same | same |
| `BadSessionProof` | error, close | -32000 | `Empty` | `session.bind` | closed | gone |
| `RequestTooLarge` | error | -32000 | `ByteLimit` | `write.begin` | same | same |
| `AssemblyLimit` | error | -32000 | `AssemblyLimitDetail` | Either `begin` | same | same |
| `UnknownUpload` | error | -32000 | `Empty` | Any call after `begin` | same | same |
| `AssemblyBroken:Gap` | error | -32000 | `Empty` | Either `part`: an index past the next one | same | gone |
| `AssemblyBroken:PartChanged` | error | -32000 | `Empty` | Either `part`: an index already held, with other bytes | same | gone |
| `AssemblyBroken:IdentityChanged` | error | -32000 | `Empty` | `write.part`, `write.finish`, `write.abort` | same | gone |
| `AssemblyBroken:PartTooLarge` | error | -32000 | `Empty` | Either `part`: over 256 KiB | same | gone |
| `AssemblyBroken:InvalidBase64` | error | -32000 | `Empty` | Either `part` | same | gone |
| `AssemblyBroken:Incomplete` | error | -32000 | `Empty` | Either `finish`: the count or the total differs | same | gone |
| `CreatingKeyMismatch` | error | -32000 | `SessionKey` | Row 2 | same | same |
| `DigestMismatch` | error | -32000 | `ComputedDigest` | Row 3; `frontier.finish` | same | same; gone at a `finish` |
| `RepositoryMismatch` | error | -32000 | `HostRepo` | Row 3a | same | same; gone at `write.finish` |
| `RequestConflict` | error | -32000 | `Empty` | Row 4b; `request.detail` | same | same; gone at `write.finish` |
| `NotInitialized` | error | -32000 | `Empty` | Row 4c | same | same; gone at `write.finish` |
| `InitLedgerNotEmpty` | error | -32000 | `Empty` | Row 4c | same | same; gone at `write.finish` |
| `CommandNeedsHostSession` | error | -32000 | `Empty` | Row 5 | same | same; gone at `write.finish` |
| `AuthorNotBound` | error | -32000 | `Empty` | Row 5 | same | same; gone at `write.finish` |
| `ClockUnavailable` | error | -32000 | `Empty` | Row 8a | same | same; gone at `write.finish` |
| `SignRefused` | error | -32000 | `Empty` | The host's key store refused to sign; nothing is recorded | same | same; gone at `write.finish` |
| `DeviceKeyUnavailable` | error | -32000 | `Empty` | The host's key is unavailable; nothing is recorded | same | same; gone at `write.finish` |
| `BuilderDefect` | error | -32603 | `Empty` | A command's builder broke an invariant of its own, a bug: nothing is recorded, and the host goes on | same | same; gone at `write.finish` |
| `SnapshotTooLarge` | reset | — | `SnapshotLimit` | A snapshot over `snapshot_bytes` | same | same |
| `CursorInvalid:ScopeMismatch` | error, reset | -32000 | `Empty` | `stream.resume` | same | same |
| `CursorInvalid:NewGeneration` | error, reset | -32000 | `Empty` | `stream.resume` | same | same |
| `CursorInvalid:PrefixMismatch` | error, reset | -32000 | `Empty` | `stream.resume` | same | same |
| `CursorInvalid:Evicted` | error, reset | -32000 | `Empty` | `stream.resume`; a slow subscriber; a commit over a budget | same | same |
| `CursorInvalid:AheadOfHead` | error, reset | -32000 | `Empty` | `stream.resume` | same | same |
| `CursorInvalid:StateMismatch` | error, reset | -32000 | `Empty` | `stream.resume` | same | same |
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
| `ResourceExhausted:Versions` | error | -32000 | `Empty` | A read whose version cannot be held | same | same |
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
| `AlreadyBound` | — | A `session.bind` succeeded before |
| `AfterWrite` | — | After the first write call |
| `RootKey` | — | The root key is never bound |

### Type `AssemblyLimitDetail`

| Field | Type | Meaning |
|---|---|---|
| `limit` | `AssemblyLimitKind` | |

### Type `AssemblyLimitKind`

| Variant | Content | Meaning |
|---|---|---|
| `Connection` | — | Another assembly is open here |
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
| `outcome?` | `FatalOutcome` | Present when the call was a write |

### Type `FatalOutcome`

| Variant | Content | Meaning |
|---|---|---|
| `unknown` | — | Ask `request.status` of the next host |

### Type `StopCause`

| Field | Type | Meaning |
|---|---|---|
| `cause` | `Text` | `StoreCorrupt`, `StoreIo` or `CounterOverflow`. The call was not tried. |

### Codes that never cross this wire

`RecoveredPending`, `JournalCorrupt`, `JournalInstanceMismatch`, `JournalKeyUnavailable`, `NeedsConfirmation`, `NotAbandonable`, `RevocationTooLarge`, the codes of P4's key files except the two signer codes above, and P4b's identity refusals except `InitLedgerNotEmpty` are the CLI's own. The codes of a host's start go through the pipe, below.

## Around the messages

**HTTP,** before the upgrade: 400 for a missing or other subprotocol, 503 at the connection limit. Each has an empty body and closes the connection.

| Close code | Reason | When |
|---|---|---|
| 1008 | `InvalidCallId`, `DuplicateCallId`, `IncompatibleClient`, `BadSessionProof` | As in "Errors", after the error if there is one |
| 1009 | `MessageTooLarge` | After the error, if it can still be sent |
| 1011 | `StoreCorrupt`, `StoreIo`, `CounterOverflow` | The fatal sequence |
| 1001 | empty | A clean stop: a signal or the idle exit |

- **A clean stop** stops reading, so a call the host has not read gets no answer, only the Close. The client treats it as an unexpected disconnect: an unanswered write has an unknown outcome, and here the next host says `unknown`.
- **The read, write and handshake deadlines** drop the connection with no Close frame.
- **A frame that is not legal WebSocket,** or text that is not UTF-8, is closed by the WebSocket layer, with its own code.

### Type `PipeLine`

One JSON line for each event, in the compact form, on the standard output of `deve host --spawned`.

| Field | Type | Meaning |
|---|---|---|
| `event` | `PipeEvent` | |

### Type `PipeEvent`

| Variant | Content | Meaning |
|---|---|---|
| `opening` | — | The store is about to be opened |
| `ready` | — | The socket accepts |
| `failed` | `StartFailure` | The host exits |

### Type `StartFailure`

| Field | Type | Meaning |
|---|---|---|
| `code` | `Text` | A start code |
| `detail` | `StartDetail` | |

### Type `StartDetail`

| Field | Type | Meaning |
|---|---|---|
| `path?` | `Bytes` | `EndpointRefused`: the path, raw |
| `reason?` | `EndpointReason` | `EndpointRefused` |
| `length?` | `u32` | `EndpointRefused` with `TooLong`: the path's bytes |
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
| `NameInUse` | — | The name is no socket of the user's, or one that still answers |

| Start code | Detail |
|---|---|
| `StoreMissing`, `StoreLocked`, `LocksUnsupported`, `StoreCorrupt`, `StoreIo`, `CounterOverflow`, `PinMismatch`, `LimitsLowered`, `DerivedMissing`, `DeviceKeyUnavailable` | `{}` |
| `SchemaUnsupported` | `found` |
| `EndpointRefused` | `path`, `reason`, and `length` for `TooLong` |

`HostStartTimeout` and `HostDied` are the CLI's own reports.

## Tokens

A client keeps a token and sends it back, and never reads it. The layouts are fixed here so that two hosts of one protocol agree, and so that a test can damage one.

`token = version: u8 ‖ kind: u8 ‖ fields ‖ SHA-256("deve-notebook.token\0" ‖ all before)[0..16]`, with version 1 and integers big-endian.

| Kind | Token | Fields |
|---|---|---|
| 1 | Live cursor | `SHA-256(instance)[32] ‖ generation[16] ‖ repo[32] ‖ branch[16] ‖ scope: u8 (0 tree, 1 document) ‖ DocId[32] (zeros for the tree) ‖ n: u64 ‖ prefix fingerprint[32] ‖ version fingerprint[32]` |
| 2 | Read page | `query[32] ‖ version fingerprint[32] ‖ order: u8 (1) ‖ position` |
| 3 | Alias page | `table fingerprint[32] ‖ row: u32 ‖ offset: u32` |

- **`query`** is the SHA-256 of the compact form of `{"method":…,"params":…}`, with `at`, `page` and an empty `filter` left out.
- **The position names the next thing to send:**

| Method | Position |
|---|---|
| `tree.list` | `name length: u8 ‖ name ‖ NodeId[32]` |
| `tree.resolve` | `component: u32 ‖ NodeId[32]` |
| `view.get`, `view.checkout` | `0x00 ‖ NodeId[32]` in the tree, or `0x01 ‖ DocId[32] ‖ scalar offset: u32` |
| `anchor.list` | `h: u64 ‖ OpId[32]` |
| `history.list`, `identity.grants` | `h: u64 ‖ OpId[32] ‖ field: u8 ‖ offset: u32` |

- **`field`** is 0 `parents`, 1 `auth_deps`, 2 the payload's first sliced field, 3 its second. `offset` counts elements, or scalars of a text. Both are 0 at the start of a row.

## Sizes

`check.py` builds each widest case in the compact form and compares it with the last column.

| Case | Bound | Widest |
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
| A continuation of `branch.alias.list` | 4,096 | 283 |
| `request.detail` | 4,096 | 425 |
| `request.missing` | 4,096 | 379 |
| `frontier.heads` | 4,096 | 258 |
| 30,000 document IDs, as an array | 2,010,001 | 2,010,001 |
| A write's answer with a full receipt and `next_base` | 262,144 | 180,594 |
| A page of 1,024 ops of `request.detail` | 2,097,152 | 88,248 |
| The answer to the widest `view.inclusion` call | 2,097,152 | 1,381,740 |
| One `anchor.list` row with its page | 2,097,152 | 109,186 |
| One fragment of `identity.grants` without its slices | 4,096 | 1,293 |
| One fragment of `history.list` without its slices | 4,096 | 630 |
| `AmbiguousPath` without its candidates | 8,192 | 6,567 |

## The examples

Each entry of `examples.json` is one exchange: what the client sends, and what the host answers or pushes.

- **`id`** is stable, and names the example in tests.
- **`class`** is `host` or `codec`.
  - A `host` example can be replayed. It names its `store`, the `session`, the examples to run `before` it, and any limit that is not the default. The stores are P5's ([the vector set](../research/2026-12-15-p5-vectors/README.md)), with every op signed by its own test seed.
  - A `codec` example shows a form that needs a state the fixtures do not have. A test decodes and encodes it, and no host sends it.
- **`send`** is the call, or **`raw`** its exact text where the spelling is the point. `binary` sends that text as a binary message. `size` stands for a message of so many bytes. `fill` puts the base64 of so many zero bytes at a path of `send`.
- **`use`** replaces a value of `send` by the one an earlier example's actual reply had there, for the volatile ones.
- **`reply`**, **`pushes`** and **`close`** are what comes back. `http` is a refused upgrade, and `pipe` a line of a starting host.
- **`limits`** fixes a value that a test host takes as a knob: the `challenge`, a page cut after `page_rows` rows, the number of `connections` or `subscriptions`, or `clock` (null: none).
- **`method`** types a reply that has no call, and **`covers`** names the rule or form the example is there for.
- **`volatile`** lists the paths whose values a replay compares by type only: `challenge`, `instance`, `judgment`, `frontier_ref`, cursors and `received_ms_local`.
- **The `host` replies are derived from the specs.** A throwaway test ran the single calls that the engine already had on 2026-12-20 (`4301f1663`): creates, `doc.edit`, signed entries and the one-page reads gave the same receipts, versions, rows and codes. The others wait for a real host (parts 4 to 8). A wrong one is corrected here, as a change to this spec.

## Choices made here

S2 and P6 leave these open, and they are behaviour, not spelling. Each stands only if the owner accepts it.

| # | Choice | Why |
|---|---|---|
| W1 | **One order of errors in `params`:** unknown members, then repeated ones, then each field completely, in the table's order. Faults of the envelope are `InvalidRequest`. | The answer must not depend on the member order a client chose, and the examples are exact. |
| W2 | **`hello.version` is read before anything else in `hello`.** | A later protocol may add members. Its client must get `IncompatibleClient`, not `InvalidParams`. |
| W3 | **A second `hello`** is `InvalidRequest`, and changes nothing. | S2 says only that it is the first call. Closing would also do, and gains nothing. |
| W4 | **`request.detail` with no record, or only a claim,** is `PageCursorInvalid:ReceiptChanged`. | After a restore the receipt is no longer there. The client's next step is the same: ask for the status. |
| W5 | **A snapshot over the limit is a pushed reset** with `SnapshotTooLarge`, not an error. | The host answers `stream.open` before it has read the pages, so it cannot know. This changes S2 §8's row. |
| W6 | **A commit over the client's staging limit** is reset with `CursorInvalid:Evicted`. | The client must take a new snapshot, and that code already says so for a commit over the delivery row's budget. `SnapshotTooLarge` would tell it that a snapshot cannot help. |
| W7 | **A second `begin`** with the same description answers the progress; with another, it is refused, and the open assembly goes on. | S2 states the first half. Replacing the open one would lose its parts to a mistake. |
| W8 | **A set already held keeps its ref,** and a page of `anchor.list` ends before it would evict a ref that it carries. | A page whose own refs had expired would be useless. The cost is shorter pages when anchors are wide. |
| W9 | **An `applied_cursor` is checked** and then only noted. | The client resumes with its own cursor, so the host needs it for nothing else. A wrong one is a client fault worth reporting. |
| W10 | **A window below the minimum is refused; one above the cap is lowered,** and the answer says what was granted. | S2 says "negotiated upward" and "capped". |
| W11 | **A clean stop does not read further calls,** and closes with 1001. | P6 says "refuses new calls" and names no code. Not reading them needs none, and the client's recovery is the one it has for any disconnect. |
| W12 | **Signer failures keep S2's key-file codes** `SignRefused` and `DeviceKeyUnavailable` on the wire. | P6 says "an error, unrecorded", and names none. |
| W13 | **An empty document set is refused** (`Length`). | No caller needs it, and the tree has a scope of its own. |
| W14 | **A new code `BuilderDefect`,** unrecorded, with JSON-RPC's number for an internal error. The host keeps running. | P5-6 step 3 gave the engine this error: the store is intact. Neither S2 nor P6 says what a client gets. Stopping the host, as for `StoreCorrupt`, would turn one bad command into an outage. |

**Also in S2's errata with O5,** since this document needs them: `SnapshotTooLarge`'s row (W5), the two signer codes as errors (W12), and `BuilderDefect` (W14).

## Checks

```bash
python3 docs/research/2026-12-19-p6-host-ipc/wire/check.py
python3 docs/research/2026-12-19-p6-host-ipc/wire/check.py --controls
```

The first reads this document, S2's catalog and code list, and `crates/deve-model/src/code.rs`, then every example. It decodes each message by the tables, in the order of checks above. It recomputes the digests, the fingerprints, the tokens' checksums and queries, the session proof's message, and the answers of the multipart calls. It fails unless every method, result form, code and refusal of S2 §4.2 has an example.

The second damages the document, its sources and the examples, one rule at a time. Each damage must be found by the rule it breaks.

**What it does not check:** signatures, the IDs of the ops a command builds, what a read returns, and the limits of a running host. Those wait for the real host (parts 4 to 8).
