> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Independent review of P5-1 (Codex-authored, `08c3557d9..37c00557f`) by a fresh Opus subagent with the codex-reviewer charter. Local paths are shortened; links point to the files in the repo, whose line numbers may have moved since.

# P5-1 review (Opus, independent, adversarial)

Artifact: branch `p5-1-command-form`, range `08c3557d9..37c00557f` (HEAD `37c00557f`), worktree `~/gitclone/Deve-Notebook-p5-model`. The original worktree was not modified; `git status` was clean and HEAD unchanged after the review. All experiments ran in a copy at `<scratchpad>/p5/review-p5-1-20261216091549/tree`, with a separate target dir.

## Verdict

**PASS / no blocker.** I found no byte-level, decoder-strictness or code-list defect. There are two SHOULD_FIX findings:
- the code strings are checked by sampling only, and a mutant typo survives;
- no independent vector pins the bytes of a multi-ID set. That one is for P5-0's owner, not P5-1.

The other findings are NICE_TO_HAVE or forward-looking NEEDS_VERIFICATION items.

## What I checked, and how

1. **Byte layout against the contract.** I read `emit_args` and `decode_args` against S2 §1.4, §1.10, §6, the P5 errata row "§1.4, §1.10, §6: the command form (owner item 2)" and the args table at `2-p5.md:89–103`. All twelve methods match: field order, `B = branch[16] ‖ set32(base) ‖ intent[16]`, `u8(merge)` and then the input tag `0x01`/`0x02` for `doc.edit`, `opt` written as `00` or `01 ‖ id[16]`, `redo.ops` as `B ‖ set32(targets)`, and the alias methods without `B`. `tree.delete` writes no `TRASH`, and T5 and T6 are separate methods. `set32` order is raw byte order: `OpId` derives `Ord` on `[u8; 32]` (`id.rs:8`), which is unsigned lexicographic order, and `Frontier` and `BTreeSet<OpId>` iterate in that order. The redo test uses `0x01…` against `0x80…`, so it would catch a signed comparison.
2. **Independent differential against the generator's own Python encoder and strict decoder** (`gen_vectors.py`, imported by path, no change to the source). Rust encoded 20,000 random typed commands across all 12 methods, with multi-element bases and target sets, both `opt` forms, `merge` set and clear, both input forms, empty and non-ASCII text, U+0000 and `e`+U+0301. Rust also made 400,000 random byte mutations (overwrite, delete or insert). The Python decoder agreed with Rust's accept/reject decision on all 420,000 inputs, with 0 disagreements. Python re-encoded every accepted input byte for byte (132,482 accepted, 0 mismatches). This covers shapes the vectors do not pin: no valid vector has a base of more than one ID, and no valid vector has a non-empty `redo.ops` set.
3. **Canonicality of the strict decoder** (Rust). I tried every single-byte overwrite (all 256 values), every single-byte insertion and every single-byte deletion of every valid and encodable vector: S2's C1–C5, P5's 18 commands, and D1–D4 and X1–X17. That is 21,428,523 inputs, of which 4,653,712 were accepted. For every accepted input, `encode(decode(b)) == b`, `encoded_len` matches, and `RequestV1::command` accepts the decoded command and gives an equal value. Over 200,000 random typed commands, `decode(encode(c)) == c`, and one trailing byte always gives `TrailingBytes`.
4. **Allocation safety.** `Reader::count(min)` limits a count to `remaining / min` before any allocation. The minimums are 32 per `set32` item, 12 per splice (`pos 4 + len 4 + str count 4`, which is exact) and 1 per string byte. `take(count * 32)` cannot overflow, on wasm32 too, because `count ≤ remaining / 32`. The set's order is checked on the raw chunks before any `Frontier` or `BTreeSet` is built. My hostile cases all answer `Length` with no large allocation: `u32::MAX`, `0x0800_0000` and 2 as a set count with 40 bytes left, `u32::MAX` as a splice count, and an exactly fitting splice count followed by one splice too many. I ran them in both the release and the dev profile, so overflow checks were on and nothing panicked. The existing test covers `u32::MAX` as a base-set count and every truncated prefix of C5.
5. **The tests depend on the independent vectors.** Typed inputs are built from the JSON's typed fields: B5 op IDs, the intent labels cross-checked against B5's `intents`, actors zero-padded as in B5 §F, and `B = 0x42 × 16` as in the vector set's `inputs`. They are never built from the Rust output. The tests compare bytes, length and digest with `request`, `request_len` and `digest`. For S2's C1–C5 and E1–E4, they also compare length and digest with P5's `reproduced`. Each loop asserts its count (18 commands, 7 N cases, 17 X cases), so none can pass vacuously. Coverage is as the spec asks:
   - every valid vector decodes back to its typed input;
   - group 1: N1–N7, each with its exact `DecodeError`;
   - group 2: D1–D4, and N6's digest recomputed with the test's own SHA-256 and shown to differ from RD1's;
   - C1–C7;
   - E1–E4 unchanged.
   The X group's encoding is checked too, which the spec does not require.
6. **The code enum against "### The code list", S2 §8 and S1 §3.** All S2-owned recorded codes are present, each with the tag S2 §8's detail-tag table gives: `0x0010` BaseConflict ×4, `0x0011`, `0x0012` ×14, `0x0013` ×6, and `0x0000` for `DependsOnRejectedRequest`, `UnknownBase` and `AliasChanged`. The unrecorded list is exactly the spec's (`2-p5.md:128`), plus `InvalidParams` with the three field-bound reasons. Nothing reserved for P6 or P7 is included: no `DerivedMissing`, `StoreMissing`, `DigestMismatch` or CLI codes. I also compared B5's names in `code.rs` mechanically against the implementation's names (`deve-ledger` `Rejection::name`, `Unauthorized::name`, `Hold::name`, `Error`'s `#[error]` strings, and `Malformed::as_str`, leaving out the five enrolment-request-only details `version`, `server`, `account`, `device_key` and `challenge`, which `decode.rs` never produces for an op). That is 73 implementation names against 73 B5 names in the enum, with 0 missing either way, all in the stored form `Name:Sub` / `Malformed{x}` of S1 §3 and its U6 erratum. `MissingDependency` is correctly absent: a parked op gives `waiting`, never a receipt code (S2 §1.5 row 9). **What the store actually writes:** I read the existing record writer, `deve-ledger/src/store/settlement.rs:296–345`. Its only sources of a rejected `code` are `Error::to_string()` (copy refusals and static rejections), `Rejection::name()`, the literal `"DependsOnRejectedRequest"`, and `Hold::name()`. All of them are covered by the comparison above, together with the S2 codes the enum adds. **An independent source:** S1's record vectors (`docs/research/2026-12-05-s1-record-vectors/vectors.json`) use these code strings: `BaseConflict:{RunBroken, GapBroken, AmbiguousSlide, MovedToTrash}`, `SigningRefused:Revoked`, `NodeNotPlaced:node`, `Unauthorized:Revoked` and `CapacityExceeded`. All 12 records that carry a code pair it with a `detail_tag` (`0x10`, `0x13`, `0x12`, `0x00`), and each string resolves in the enum to that same tag.
7. **API, wasm and dependencies.** `cargo build --locked -p deve-model --target wasm32-unknown-unknown` succeeds. The normal dependency tree is `sha2` only, and `serde_json` is a dev-dependency only. Rustdoc with `-D warnings` is clean. `RequestV1`, `RequestForm` and `SignedEntry` have no users outside `deve-model` that rely on `Copy`: `apps/deve` and `deve-proto-bench` call `signed_entry(..)` and then `.digest()` on the temporary. No spec text requires `Copy`. `CommandV1`'s fields are private, so a `RequestForm::Command` can only come from `CommandV1::new`, which checks lengths, or from the decoder, whose lengths are already u32. That makes the `as u32` in `Writer::count` sound. The signed-entry branch of `emit` produces the same bytes as before, because E1–E4 reproduce.

## Findings

### SHOULD_FIX 1: B5's frozen code strings are sampled, not pinned; a typo survives the tests

- **Evidence:**
  - `tests/command_form.rs:496–` round-trips about 14 of the 76 `0x0000` names.
  - I ran a mutant in the scratch copy: `"Malformed{signer}"` → `"Malformed{signers}"`, `"WrongParentDag"` → `"WrongParentDAG"`, `"Unauthorized:SignerMismatch"` → `"Unauthorized:Signer"`. All 9 tests still pass. The file was then restored and checked with `cmp` against the original.
- **Mechanism:** nothing ties the strings in `code.rs` to B5's spec text or to `deve-ledger`'s names. The dependency direction stops `deve-model` from reading the ledger's types.
- **Impact:** today the strings are correct (item 6 above). The spec says these strings are frozen and stored in durable receipts. A later edit or merge slip in this macro would pass the gate, and receipts would then be stored under a name that matches neither B5 nor `deve-ledger`.
- **Smallest repair:** either of these:
  - (a) Make the test's table complete: every recorded variant with its exact string and tag, taken from B5 §A.7 and §A.3's field names, so that it fails on any drift.
  - (b) In P5-4, where the record writer maps B5 outcomes to `Code`, add a `deve-ledger` test that sends every `Rejection`, `Unauthorized`, `Hold`, `Error` and op-level `Malformed` value through `Code::from_recorded_name(x.name())` and checks the recorded flag and tag `0x0000`.

  (b) gives the stronger guarantee. (a) is the fix that fits inside P5-1's boundary.

### SHOULD_FIX 1b (forward to P5-0's owner; it cannot be repaired inside P5-1): bytes of a multi-ID set in a valid command are pinned by no independent vector

- **Evidence:**
  - Every valid P5 vector has a base of at most one ID (`{}`, `{m1}` or `{t0}`), and RD1's `redo.ops` set is empty.
  - The only multi-ID sets among the vectors are the negatives N4 (out of order) and N5 (repeated).
  - The only committed check of raw-order encoding for a set of two or more IDs is `command_form_redo_encodes_nonempty_sets_in_raw_order`. It is hand-built in Rust, although independently of the encoder.
  - My Python differential (item 2) covered these shapes, but it is not committed.
- **Impact:** today, nothing. The encoder is correct, and the Rust test would catch signed order or reversed order. But the gate the spec names ("reproduces every generator vector byte for byte") is not where the multi-ID rule is pinned. Multi-element bases are the common case after concurrent edits (C6's `{e1, tX}` reading).
- **Repair:** P5-0's generator adds one valid vector with a base of two or more IDs, for example `{c0, t0}` in raw order, and one non-empty `redo.ops`. P5-1's test picks them up through the existing loop with no code change. Until then, the hand-built Rust test stands.

### NICE_TO_HAVE 2: `Code::is_recorded()` is per code, but two codes are also unrecorded in another context

- **Evidence:** S2 §8 lists `UnknownBase` both for writes (recorded) and for reads (§5.6, an error). It lists `BaseNotRepresentable` both for commands (recorded) and for §6.2's CLI refusal (L).
- **Mechanism and impact:** `Code::UnknownBase.is_recorded()` returns `true`. A P5-5 read path or a P7 CLI path that reuses `Code` might trust that flag. This is not wrong for the record writer, which is the enum's stated purpose.
- **Repair:** a doc line on `is_recorded`/`detail_tag` saying "as a write outcome; S2 §8 also lists `UnknownBase` and `BaseNotRepresentable` as unrecorded read and CLI errors".

### NEEDS_VERIFICATION 3 (spec gap, forward to P5-6 and P6): `InvalidParamsReason` cannot express every `InvalidParams` P5 itself emits

- **Evidence:**
  - The S2 errata row for owner item 8 and `2-p5.md:320` say that until P5-7's constants, `Engine::new` answers a `whole` input with row 1's `InvalidParams`, which needs a detail naming the field and its reason.
  - The README's open point leaves the alias-name bounds unspecified.
  - The enum has only `ReservedNode`, `InvalidName` and `MessageTooLong`, which is exactly the field-bounds table. So P5-1 matches the signed text.
- **Impact:** P5-6 will need another reason, such as "whole input not yet supported", and must add a variant that no spec text names.
- **Repair:** none in P5-1. Flag it to the owner or P5-6, so the reason string is named before it becomes wire-visible in P6.

### NICE_TO_HAVE 4: decoder memory on maximal `doc.edit`

- **Evidence:** a `Splice` is 24 bytes against a 12-byte minimum on the wire. `collect::<Result<Vec<_>, _>>()` starts from a lower size hint of 0, so it grows by doubling.
- **Impact:** for a 16 MiB request of zero-text splices (about 1.4 M splices), the final `Vec` is about 34 MB, with a transient peak of about 67 MB while it reallocates. That is acceptable against 768 MB, but P5-7 measures this case ("10⁶ one-character splices").
- **Repair:** use `Vec::with_capacity(count)`, which is safe because `count ≤ remaining / 12`, to remove the doubling peak. Optional.

### NICE_TO_HAVE 5: borrowed `&'a str` in `Splice`, `EditInput` and the name fields

- **Mechanism:** this saves copies on the byte-decode path. P6's JSON layer cannot borrow escaped JSON strings, so it must keep owned `String`s alive beside a `Command<'_>`. That works, but it shapes P6's code.
- **Repair:** none now. Note it for P6. `Cow<'a, str>` would serve both paths at a small cost.

### NICE_TO_HAVE 6: diagnostics

`DecodeError` implements `Display` and `Error` by hand, while AGENTS.md says "`thiserror` in libraries". This follows the existing `RequestError` and keeps `deve-model`'s normal dependencies to `sha2`, as befits a light wasm crate. It is a deliberate and defensible deviation, recorded here so the owner sees it was considered. `DecodeError::{Length, Utf8, SetOrder}` do not name the field. Row 1 answers are unrecorded and P6 owns the wire, so this only affects how errors read. `#[derive(Debug)]` on `SignedEntry` (and so on `RequestV1`) prints every frame byte, which is up to 16 MiB in a log line.

### NICE_TO_HAVE 7 (existing before P5-1, outside its boundary): the wasm build is not in CI

`.github/workflows/check.yml` runs fmt, clippy and test only. The spec's P5-1 test list includes "the wasm build", which so far has only been run by hand. Adding `cargo build --locked -p deve-model --target wasm32-unknown-unknown` to CI needs a file outside `crates/deve-model/`.

## Not covered

- I did not re-run the integrator's full gates on this tree: workspace clippy and test, `gen_vectors.py --check`, the ledger and CRDT suites. I ran `deve-model`'s tests, my scratch tests, the wasm build and rustdoc.
- I did not run anything on a 32-bit target. The wasm32 overflow argument is reasoned from `count ≤ remaining / min`.
- CX1–CX5, the alias fingerprints F1–F2 and owner item 6's vectors are P5-5's and P5-6's (op construction, store and query), not P5-1's.
- I did not check whether the integrator's eight negative controls were applied as described. I ran my own one mutant, under SHOULD_FIX 1.
- I did not judge whether P6's JSON layer will fit this typed API beyond the borrowing note.

## Side note on the scratch copy

The scratch copy was made with `rsync` (excluding `target/`), so it holds the worktree's `.git` pointer file, which points at the real repository's worktree gitdir (`.git/worktrees/Deve-Notebook-p5-model`). I ran one git command in the copy, `git diff --stat`. It is not strictly read-only: it can refresh the shared index's stat cache. It changes no content, ref or HEAD. After it, `git status --short` in the original worktree was empty, and HEAD was still `37c00557f` (checked twice, the second time after the rustdoc run). Deleting the pointer file was blocked by a hook, so anyone who reuses the copy should run no git commands in it.
