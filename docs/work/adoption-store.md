# Rules 2 · schema 2, requests and exchange

This is the byte annex to [rules 2](adoption-spec.md) §§2, 7–10. Apply [S1](2-s1.md),
[S2](2-s2.md), [P6](2-p6-wire.md) and [sync](5-sync.md) except where amended here.
[Exact vectors](../../experiments/adoption-model/tests/store-vectors.txt) ·
[generator and checks](../../experiments/adoption-model/store_vectors.py).

## 1. Common encodings

Concatenate fields in order. Numbers are unsigned big endian. Tags are hex bytes. I is a 32-byte ID,
A an address I ‖ u32, K an author I ‖ intent[16]. B5 str, blob, list and set use a u32 length.
Flags are 00/01. Option is 00 or 01 ‖ value. Keys compare as unsigned bytes. Check bounds, order,
uniqueness of set elements and exact consumption before use. The empty value () has no version byte.

| Name | Bytes |
|---|---|
| D, physical target, 33 | 00 ‖ zero[32] Repository, 01 ‖ zero[32] Tree, 02 ‖ DocId[32], 03 ‖ zero[32] Decision |
| d, projection, 33 | Tree or Doc in D encoding |
| L, line in bodies and commands | 00 ‖ BranchId[16], 01 ‖ creation I, 02 Fresh (destination of a creating receipt only) |
| B, line in fixed store fields, 33 | 00 ‖ BranchId[16] ‖ zero[16], or 01 ‖ creation I |

Reject nonzero padding. On creation the header B is 01 ‖ the new OpId even for a stored pending frame.
The signed line remains 02. A line field in a v1 body stays 16 bytes. State, aliases and indexes always
use B. Never infer the type from zeros, truncation or a display name.

## 2. Primary records and conversion

Under S1 §1 take the exclusive store lock. Check sums, pin, schema and limits before mutation.
Verify schema 1 records against frames, retaining exact IDs, first signatures, receive times,
sequence numbers, verdicts, holds and request bytes. Use one redb write transaction for conversion
and rebuild. Reject a corrupt or mismatched input. A failed migration leaves schema 1 intact.
Open schema 2 directly on repeat. Follow the existing block checksum and crash protocol for
`ledger.sums`. It has no new format. A schema-1 binary must read the version and refuse with
SchemaUnsupported before interpreting extended records.

| Primary table | Key → entire value in schema 2 | Conversion from 1 |
|---|---|---|
| meta | raw ASCII schema → 01 ‖ u32(2) | Publish with the new roots. Copy descriptor, repo and limits unchanged |
| ops | I → 02 ‖ state:u8 ‖ `option<str reason>` ‖ rules:u16 ‖ kind:u8 ‖ creates:u8 ‖ D ‖ B ‖ `option<u64 seq>` ‖ `option<u64 received>` | Replace version and widen branch as B tag 00. Keep the rest in S1 order, including absence of reason on parked rows |
| dag_log | D ‖ seq:u64 → 01 ‖ exact frame | Preserve rows. One new sequence for 03 starting at zero. Use the header's D and seq for every projection |
| pending_frames | I → 01 ‖ exact frame | Preserve. Move once to dag_log on admission |
| aliases | bare UTF-8 name → 02 ‖ B | Replace version and widen as tag 00. Keep implicit main implicit |

Preserve `requests`, `request_chunks`, `rejected_seen` and all Phase 3 tables in place, including
legacy digests and saved detail. No additional primary table. Keep S1 §3 page versions, lengths,
fingerprints and forms. One ID and flag per decision occurrence, one rejection index per failed frame.
Details use S1 u64 Seq counts. A review 0003 contains one (d, changed:u8) per affected projection target,
sorted and deduplicated. A new empty fork may have zero targets. For 0011 the **payload only** is

`D ‖ exact_parent_count:u64 ‖ required_body_bytes:u64 ‖ limit:u64`.

On 06 use 03 with zero padding, sum group parent counts **with repetitions**, and include all evidence
and the empty outer parent count in the byte size. Exclude length and signature. The tag 0011 lives
in the receipt header. Other kinds use their physical D and envelope count.

## 3. Derived tables

Rebuild all derived rows causally from admitted originals, checking headers, then apply waiting and
claim rules and reset delivery as in S1 §4. Rebuild from starts when 5b applies. The same procedures
populate the following rows online in the admission transaction. On conversion each v1 text or tree
event has one projection. Its control, if any, has ordinal zero. Initially no fork or incoming rows exist.

| Table | Key → entire value | Population |
|---|---|---|
| docs | DocId → 02 ‖ next_seq:u64 ‖ held:u8 ‖ events:u64 ‖ chars:u64 ‖ links:u64 | next_seq counts physical 02, events counts every Doc projection. Count scalar inserts and per-group links. Recover holds per S1 including held-only rows |
| heights | I → 01 ‖ h:u64 | L height, roots zero. Include every group parent and evidence |
| history_order | D ‖ h:u64 ‖ I → () | One physical target, including 03. Repository receipts stay in 00 |
| intents | K ‖ D ‖ I → () | Physical event once. Use projected keys below for selection |
| projections | d ‖ I → 01 ‖ offset:u32 ‖ length:u32 ‖ first:u32 ‖ count:u32 ‖ p:u64 | Group span from body byte zero, first global ordinal, item count, P-height (roots one). For ordinary events span the whole body, first 0, count 1 for a control else 0 |
| projection_order | d ‖ h:u64 ‖ I → () | One per projection. Seek by L height even when p differs |
| projection_keys | K ‖ d ‖ I → () | Event's own key on each touched target |
| parents | d ‖ child I ‖ parent I → () | Local edges only. Reverse lookup via children keyed d ‖ parent I ‖ child I → () |
| heads | d ‖ B ‖ I → () | Raw projection heads on the event's origin. Remove same-origin parents on d only |
| control_levels | A → 02 ‖ d ‖ author I ‖ level:u8 ‖ guarded:u8 ‖ crossing:u8 | Per item in global order. 01 OWN, 02 ANY. Recompute all three facts in the item's past |
| cancels | target A ‖ cancelling A → () | All direct Cancel references, including old Reverts |
| ranges | primary I ‖ from:u32 ‖ to:u32 ‖ mask A → () | Each Mask, exclusive end |
| sources | B ‖ h:u64 ‖ I → () | Native replay events once. Use original B |
| incoming | destination B ‖ receipt I → 01 ‖ source B ‖ start:u8 | Include creation. Read F from the original. Start is 01 exactly on creation |
| sync_heads | D ‖ I → () | Physical covers of §6 before directory grouping |

`reach_L_op` retains S1 keys. `reach_R_op` now uses d ‖ I for replay projections and D(00) ‖ I for
Repository parents. Both values stay 01 ‖ chain:u64 ‖ pos:u64 ‖ `option<u64 root>` ‖ `option<u64 leaf>`.
Allocate chains globally within each index as in S1. No 03 replay chain. Rebuild the unchanged node,
chain, revocation, grant and claim tables. `waiting` remains missing I ‖ waiter I → (), one pair across
all groups. Re-evaluate only whole waiters. Keep S1 counter names and encoding.
Allocate physical 03 seq by the next unused sequence in that range, starting at zero. Do not
reuse released numbers after a cut. At K retain the high-water marks with 5b starts.

`delivery` uses key n:u64 → 02 ‖ form:u8 ‖ fp[32] ‖ `option<u64 committed>` and, only for full form 01,
`list<I admitted in order>` ‖ `list<(d,B,set<I> prior heads)>`. Group by (d,B) in key order. For each
affected view remember its prior visible heads, even if empty. Include following proposals on MAIN changes,
and the actual destination for imports. A review-only change still carries the ID. Reconstruct witnesses
from the commit cut. Use abbreviated form 02 and S1 eviction if exact replay or size fails.
Conversion and rebuild drop all delivery rows and use fresh generation, next_commit=1, evicted_through=0
and fp_evicted=fp₀. Leave S2's delivery fingerprint over IDs unchanged.

### Sharing the summaries of §9

Two derived tables suffice for persistent maps. `roots` takes space:u8 ‖ D ‖ I → 01 ‖ node:u64.
Space 00 uses D(00) and the event ID for L⁺, 01 uses d and its projected ID for P⁺, 02 uses
D(00) and zero[32] for the committed tip. Root 0 means empty. A before-cut is a join of input roots.
`map_nodes` takes node:u64 → 01 ‖ 00 ‖ blob(key) ‖ blob(value) for a leaf,
or node:u64 → 01 ‖ 01 ‖ bit:u32 ‖ left:u64 ‖ right:u64 for a binary radix branch. Test key bits from zero, high bit
first, at the first differing bit. Children are nonzero, branch bits strictly increase down each path.
Allocate by counter next_map_node (01 ‖ u64, initially 1). Node numbers are local. Rebuild from empty.
Leaf keys below are prefix-free. A leaf value has no further version. Sets of unbounded size use one
key per member, sharing unchanged nodes. Use S1 checked counters.

| Space | Leaf key → value |
|---|---|
| P | 00 ‖ K → correction OR:u8 ‖ origin:u8 ‖ B (01 single, 02 mixed with zero B, absent key means empty) |
| P | 01 ‖ K ‖ primary I → () for each matching maximum. 02 ‖ I → correction:u8 ‖ piece_count:u32 for each primary |
| P | 03 ‖ address A ‖ earlier primary I → () for links to prior maxima (use index zero for a primary) |
| L or tip | 10 ‖ B ‖ I → () for native events or incoming receipts generating H. 11 ‖ B ‖ I → `option<I>` for membership and least direct incoming witness, absent for native. Store proposal inheritance by reference to MAIN |
| L or tip | 12 ‖ B ‖ d ‖ I → () for maximal replay heads. 13 ‖ B ‖ K ‖ d ‖ I → () for indexed line selection |
| L or tip | 14 ‖ B ‖ A → effective:u8 ‖ blocker_count:u64. 15 ‖ B ‖ primary I → undo_count:u64. 16 ‖ B ‖ A → mask_count:u64 ‖ active_delete_count:u64, A denotes a primary piece |
| L or tip | 20 ‖ insert I ‖ first:u32 → end:u32 for seen CharIds. 21 ‖ insert I ‖ clearer I ‖ first:u32 → end:u32 for cleared ranges. 22 ‖ insert I ‖ first:u32 → end:u32 for unapproved text |
| L or tip | 23 ‖ A ‖ role:u8 ‖ approval I → () per piece for release, single, maximal keep or maximal refusal (00–03 respectively). 24 ‖ A → () for disputed pieces. 25 ‖ d ‖ approval I → () for alarm candidates |

L roots contain deltas by path sharing, never duplicated per-version ancestor lists. For proposals
use the shared MAIN root plus native deltas, recomputing mixed effects on access. For joins use
§9's reduction rules. Do not sum overlapping counts twice. Coalesce adjacent ranges of the same
fact with exclusive end. Evict derived read caches independently. Source facts use the original B
even after several receipts. No map node or local handle goes on the wire.

## 4. Request and reply bytes

Under `adoption.v2` keep the S2 §1.4 prefix and compute

`SHA-256("deve-notebook.request-digest\0" ‖ u16(1) ‖ repo I ‖ 01 ‖ str(method) ‖ u16(method_version) ‖ author I ‖ args)`.

Here and below `\0` means a single NUL. Use L without padding. Set Q = L ‖ `set<I base>` ‖ intent[16].
The following old methods use method_version 2 with typed arguments. Use it for any fork or addressed
redo. Use version 1 for legacy arguments, including retries. Under 2 even a legacy line in a mixed
call carries 00. Keep P6's field names, including branch, and argument and wrapper order. Allow
02 Fresh only where §7 permits. Check strict order before resolution to sets.

| Method | Version 2 args |
|---|---|
| doc.create, dir.create | parent I ‖ Q ‖ str(name) |
| tree.rename | node I ‖ Q ‖ str(name) |
| tree.move, tree.restore | node I ‖ Q ‖ dst I |
| tree.delete | node I ‖ Q |
| doc.edit | doc I ‖ Q ‖ merge:u8 ‖ input as S2 §1.10 (retain diff v1) |
| anchor.create | Q ‖ str(name) ‖ str(message) |
| undo.intent | Q ‖ K |
| redo.ops | Q ‖ `set<A>` |
| branch.alias.put | str(name) ‖ `option<L expected>` ‖ L to ‖ intent[16] |
| branch.alias.remove | str(name) ‖ L expected ‖ intent[16] |

Use §7's field order for the six new writes, all at method_version 1. Each source, destination and line
uses L, each version `set<I>`, each intent 16 bytes, each receipt or actor I. Encode refuse as
`list<(I,u32,u32)>` only when required and restore targets as `set<A>`. Neither a presence byte nor a
zero count replaces an absent refuse. A Grant is a signed entry, never a method_version 2 command.
Keep S2 form 02 and `list<blob frame>`, with the same digest prefix through repo. The grant body itself
selects its signed rules version. No device key, caller ID or wrapper enters a command digest.

For the six writes a success returns S2's WriteAnswer. The original request plus receipt reconstruct
next_base per §7. Keep P6 Version and its SHA-256 over `set<I>`. For preview on definite G9 failure return refusal
BaseNotRepresentable with required_bytes and limit as decimal strings beside refusal, rows empty.
Grant-dependent excess on write uses 0011. Confirm only a complete preview.

### P6 rows and continuations

Keep [P6 HistoryRow](2-p6-wire.md#type-historyrow) member order. The document filter fixes d.
Emit its own projection, branch = original L in §7 JSON, parents = group parents, auth_deps = the
envelope evidence. Keep the global op_id and a single history position for all fragments.
Old payloads stay unchanged, including Revert's bare ID targets. A Decision has
`{"decision":{"items":[...]}}`. Flatten that projection to the following atoms in wire order.
Fields carrying IDs use lowercase hex strings. i, from and to are JSON u32 numbers.

```text
{"index":i,"undo":{"target_author":actor,"target_intent":intent}}
{"index":i,"cancel":{"op":target,"index":ordinal}}
{"index":i,"mask":{"op":target,"from":from,"to":to}}
```

Repeat the global index for every address of the same Cancel. On reassembly join that run before
interpreting it. Slice parents, evidence and atoms as fields 0, 1, 2 by element. More fragments
continue the same logical row. No sibling text is needed. 13 is a Repository event and has no Doc
HistoryRow. Use §7's receipt and head rows in compare. In identity.grants under this capability insert
own_forks:bool and forks:`set<OpId>` after proposals (false and [] for legacy grants). Slice forks as
field 4 after the authors and proposals lists. Preserve P6 token positions for fields 0–3.

Use P6 compact JSON and token checksums. A live cursor for a fork uses token version 2, kind 1 and B
instead of branch[16]. Keep old cursors for legacy lines subject to generation checks. For negotiated
alias pages hash each str(name) ‖ L in UTF-8 name order with implicit main included exactly once.
Without the capability keep the old raw BranchId hash. For review queries use P6 kind 2 and §7
positions. For previews encode base and source_version, if present, as resolved
frontier arrays for the query hash only. Omit page and append the raw bound ActorId to the compact
query before hashing. Compare uses the same expansion on source_version. No cursor changes an op or a request digest.

## 5. Export v2

Keep [export v1](../design/export.md) available for representable records. Refuse an unsupported
downgrade before writing anything. The v2 header is one compact UTF-8 line ending in LF, in this order.

```json
{"format":"deve-export","version":2,"repo":"<64 hex digits>","per_dag":"0","ordered":"16","unadmitted":"0"}
```

Count **frames**, including one per shared Decision. Keep v1 section order, sorting the first section
by physical D then seq. 03 follows all Docs. Preserve v1 record fields, optional nulls and validation.
Use §7 lines for branch and source, including "fresh" for the signed creation destination.
Use target "decision" and outer parents [] for 06. Its payload is kind "decision", groups in wire order.
Each group has target ("tree" or DocId), parents and items. Each item is a one-member object with
undo, cancel or mask. Use §4's inner fields, except cancel has targets (the entire ordered address array).
Array positions across groups give the ordinals. For 13 use kind "receipt", source and frontier.
For Grant insert own_forks and forks as in §4, without slicing. Verify the exact original frame once.
Before 5b defines exporting starts, refuse a complete-history export with gaps. Backup preserves local
starts and the whole database.

## 6. Sync covers and digests

Amend [5-sync §2](5-sync.md#2-compare-dags). Partition S by **physical D**. Each admitted ID has
exactly one such target. A Decision stays in 03 even if it projects to 8,593 documents.
For each target compute the following cover independently from the originals at the cut.

- Tree and Docs start with all physical IDs on each full typed origin B. Remove a parent only when
  a child with the same physical target and B names it as a parent. Union the resulting sets over B.
  Projected 06 heads never enter this scan. A projected edge from 06 cannot remove a physical 02 head.
- For 00 and 03 separately start with all physical IDs on that target. Remove direct dependencies of
  events in that target **only if the dependency has the same physical target**. Count every group
  parent and auth_dep. Ignore origin here. Equivalently scan history_order for each and subtract
  the corresponding IDs. Extra ancestors in the cover are intentional.

Each removal witnesses a strictly higher L endpoint in that slice. Thus every slice retains all its
L maxima. The union of downward closures equals S. Use `sync_heads` for these covers. Order, local aliases,
receipt visibility and delivery generation cannot change them.

**Directory.** Assign 03 to group zero. Merge its cover with 00's by sorted ID union into the **single**
00 directory entry. Keep Tree separate in group zero. For 02 use the first DocId byte, even zero.
Omit empty entries. Never transmit 03 as a Heads target. This preserves the existing 33-byte decoder
and monotone group order. The directory target is a routing key, never a claim about an op's body.
Use the same mapping for lookup at the cut, group equality, pending work and all residual scans.
A differing 00 entry visits both physical ranges in (L-height,ID) order. For each requested ID locate
the original by its own ops header and (D,seq). Use the same mapping for unsupported descendants.
Deduplicate IDs before probing or sending. The starts procedure of §8 precedes this comparison after deletion.

For group byte g hash exactly

`SHA-256("deve.sync.heads\0" ‖ g ‖ concat(D ‖ u64(count) ‖ sorted IDs))`.

Sort nonempty directory entries by unsigned D. No entry count, origin, line padding, page boundary,
state or projection ordinal enters the hash. An empty group still hashes the tag and g. Send all 256
digests in group order only above 256 heads. Otherwise list entries directly. Use the identical entries
for Dir and Heads totals and membership in search. A peer can compare unsupported IDs without accepting
their bodies. An unsupported authority record can still interrupt before Hello.

## 7. Reading the fixtures

The [rows](../../experiments/adoption-model/tests/store-vectors.txt) give name, exact bytes in hex,
then SHA-256 of those bytes (a file check only unless the row is a hash input). JSON rows are UTF-8.
Run `gtimeout 60 python3 -B store_vectors.py` beside the model. The fixture reads the signed IDs of
[§2](adoption-spec.md#connected-vectors). Request rows include the domain tag. Synthetic argument
examples check encoding, independent of the current base and grants.

The sync cut contains B5 g1, g2, c0, t0 and k1 followed by G, I, D, R, F, H, U, C, E, T and X.
The 00 cover is {X}. The 03 cover is {D,E}, since C names U and E names C as evidence.
The combined entry has three IDs. Tree has {c0}. Doc c0 has {t0,I}, since I succeeds k1 on B.
This also tests an interleaving of v1 and v2, a cross-DAG decision, and an empty group.
The export example assumes this interleaving is still available. The decision U has physical seq 1.
The size error is the 8,594-Doc shape with one Undo and one parent per Doc, no additional evidence.
