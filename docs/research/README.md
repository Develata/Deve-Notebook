# Research

Dated research behind the re-architecture (ADR 0016–0020). Evidence, not live contracts: when a finding is adopted, the decision lives in an ADR or `docs/architecture.md`.

| Path | What |
|---|---|
| `2026-11-18-decision-log.md` | Discussion-time decision log (D1–D17 decided, L1–L7 leaning, O1–O7 open); superseded by the ADRs for decided items |
| `2026-11-architecture-audit/` | Two independent audits of the legacy implementation: Claude (`claude-read.md`) and GPT-6.2 (`gpt62-audit.md`) |
| `2026-11-19-competitor-survey.md` | Competitor survey (Obsidian, Logseq, SilverBullet, Joplin, Zettlr and others) ranked by format standards, then performance and architecture, then features; proposals R1–R11, a "deliberately not copying" list, and local comrak/RaTeX measurements |
| `2026-11-19-stickymd-sharing.md` | O6 module-by-module review of StickyMD for sharing (none qualifies; resolved as D22) and the porting plan for math delimiter rendering and one-click conversion (D21) |
| `2026-11-19-adr0022-codex-review.md` | GPT-6.2 adversarial review of ADR 0022 r1 (19 findings; r2 resolved 6 in full and 13 in part, per the delta review) |
| `2026-11-19-adr0022-codex-delta-review.md` | GPT-6.2 delta review of ADR 0022 r2 (verdict BLOCK, 12 new findings; per the r3 review, r3 resolved 4 in full and 8 in part) |
| `2026-11-19-adr0022-r3-codex-review.md` | GPT-6.2 review of ADR 0022 r3 (verdict BLOCK, 13 new findings; per the r4 review, r4 resolved 8 in full and 5 in part) |
| `2026-11-19-adr0022-r4-codex-review.md` | GPT-6.2 review of ADR 0022 r4 (verdict BLOCK, 11 new findings); r5 drops r4's recovery mechanism claims and corrects the conformance overrides |
| `2026-11-21-adr0024-codex-review.md` | GPT-6.2 adversarial review of ADR 0024 r1 (12 findings) |
| `2026-11-21-adr0024-r2-codex-review.md` | GPT-6.2 review of ADR 0024 r2 (verdict BLOCK; 3 blockers, 9 should-fix) |
| `2026-11-22-adr0024-r3-codex-review.md` | GPT-6.2 review of ADR 0024 r3, with the F11/F12 format-fit table (verdict BLOCK; 6 blockers, two of them format gaps for B7: enrolment grant contents and adoption receipts) |
| `2026-11-22-undo-spec-r1-codex-review.md` | GPT-6.2 review of the Phase 1b undo spec r1 (verdict rejected: intent-level redo cannot revert one specific undo; rebuild base; two notions of past; F7 self-reference) |
| `2026-11-22-compaction-spec-r1-codex-review.md` | GPT-6.2 review of the Phase 1b compaction spec r1 (verdict rejected, 11 blockers: frontier order, per-DAG lower bounds, sticky late ops, tree timestamps, anchors after reclaim, archive receipts, owner-signed manifests) |
| `2026-11-22-undo-spec-r2-codex-review.md` | GPT-6.2 delta review of the undo spec r2 (BLOCKER narrowed: Revert past the undo horizon, retreat of a Revert; Revert model itself confirmed) |
| `2026-11-22-compaction-spec-r2-codex-review.md` | GPT-6.2 delta review of the compaction spec r2 (BLOCKER: Revert past the horizon, sealing liveness with anchors, seal-evidence dependencies, eligibility cut per call site, late anchors, receipt scope) |
| `2026-11-22-b1-<trace>.json` | Phase 1b B1: trace replay through the 1a kernel (S1–A2, automerge-paper), per-event latency, heap, B2 trigger verdicts; A1/A2 ID-order investigations. Summary in `docs/work/1b.md` (B1 results) |
| `2026-11-22-undo-spec-r3-codex-review.md` | GPT-6.2 delta review of the undo spec r3 (BLOCKER on reporting: effectiveness is per control–primary pair; hot-layer summaries and frozen-target authorization) |
| `2026-11-22-compaction-tables-codex-review.md` | GPT-6.2 review of the B4 r3 design tables (verdict no, 10 blockers incl. barrier re-signing liveness, manifest eligibility, remote view rollback, adoption content, pending comparison; one walk error by Claude) |
| `2026-11-22-adr0024-r4-codex-review.md` | GPT-6.2 delta review of ADR 0024 r4 (not ready for acceptance; 7 blockers, three of them in the barrier and rejoin parts that depend on B4) |
| `2026-11-22-epoch-deferral-codex-review.md` | GPT-6.2 assessment of freezing Op v1 without the epoch protocol: unsound as written (ADR 0017 gate; needs a version-monotonic dependency rule), but v1 ops need no epoch fields if originals are kept |
| `2026-11-22-b2-<trace>.json` | Phase 1b B2: the same traces after the kernel rewrite. Every B2 trigger passes; summary in `docs/work/1b.md` (B2 results) |
| `2026-11-22-b2-codex-review.md` | GPT-6.2 review and delta review of the B2 kernel diff (one blocker, fixed; PASS) |
| `2026-11-22-undo-spec-r4-codex-review.md` | GPT-6.2 review of the undo spec r4 (rules v1 single-DAG kernel PASS; two local blockers fixed in r5; implementability mapped onto the B2 kernel) |
| `2026-11-23-b3-u1-codex-review.md` | GPT-6.2 review of B3 U1, undo in ReferenceText (PASS; three tests added as shared fixtures) |
| `2026-11-23-b3-u2-codex-review.md` | GPT-6.2 review of B3 U2, undo in EgWalkerText (2 blockers: control-pool capacity, written obligations; equivalent representations accepted) |
| `2026-11-23-b3-u3-codex-review.md` | GPT-6.2 review of B3 U3, tree undo and V4 (PASS; 5 should-fix) |
| `2026-11-23-b3-u4-codex-review.md` | GPT-6.2 review of B3 U4, test infrastructure (2 blockers in the gates) |
| `2026-11-30-b6-codex-review.md` | GPT-6.2 reviews of the B6 spike 2 harness: the initial review (6 blockers), a delta review and two checks; each was answered by a fix round |
| `2026-11-30-b6-spike2-diag.json`, `…-diag.receipt.json` | B6 Linux diagnostic run in the D40 container: `VmHWM` 438 MB, keystroke p95 23.9 ms (full `visible()` of long documents; led to D41) |
| `2026-12-01-adr0025-codex-review.md` | GPT-6.2 review of ADR 0025 r1, the Op v1 freeze. 3 blockers, all misstatements with no byte changes; answered in r2. B7 tests mergeable after fixes |
| `2026-12-02-phase2-plan-codex-review.md` | GPT-6.2 review of the Phase 2 plan r1 (`docs/work/2.md`). BLOCK: 6 blockers, 8 should-fix and 2 to verify, all accepted and answered in r2 |
| `2026-12-02-phase2-design-research.md` | Design study with Codex (GPT-6.2 Astra) on the Phase 2 plan r2, at the owner's request: Claude's positions, Codex's prior-art survey, and one round of discussion. It led to WebSocket over the Unix socket, chain-decomposition reachability indexes, trial isolation, ID-run overlap rules, and age for the root key (plan r3) |
| `2026-12-02-phase2-q5-q7-study.md`, `2026-12-02-q5-q7-exp/` | The second design study, at the owner's request, on Q5 (keys) and Q7 (wire). It has Claude's local measurements of binary size, scrypt memory, WebSocket idle memory and latency, and JSON against binary; Codex's prior-art report; and one round of discussion. Outcome (plan r4): an `owner` build feature containing `age`, an optional paper card, a JSON-RPC profile over WebSocket with `deve.v1`, credit windows, admission and buffer limits |
| `2026-12-02-phase2-r4-design-review.md`, `2026-12-02-phase2-r4-design-review/` | The design review of plan r4 before batch 1. Codex reviewed Claude's parts (BLOCK: CLI resend, the creating key, the root-key open check); Opus reviewed Codex's designs (PASS, 6 should-fix). Opus's brute-force check of the chain reachability index passed on all 6- and 7-vertex DAGs and on random histories (source kept). All findings answered in the plan |
| `2026-12-02-p0-position0-replay.md`, `.json` | Phase 2 P0: undoing after `k` inserts at position 0 costs about `k^2.24` (228 s at 10⁵ on one character; 1.7 s at 10⁴ on C2), against `k^1.08` typed forward with the same events replayed. Cause: `Walker::has_right_child` climbs left-child edges one lookup per step. A fix item follows |
| `2026-12-02-p0a-codex-review.md`, `2026-12-02-p0a-after-fix.json` | P0a, the kernel fix: (W6) caches the right-child climb. Position-0 replay at `k = 10⁵` fell from 228 s to 28 ms; forward typing +4.2% median (interleaved A/B). Codex (Astra, max): PASS, wording corrections applied |
| `2026-12-02-p1-reachability.md`, `.json` | Phase 2 P1: S1's chain reachability index, prototyped and measured on spike 2 (1.1 × 10⁶ ops) and adversarial inputs, with its method fixed before the run. The shared representation passes the criterion on the stream as specified, at most 124 logical bytes per op (the stored size was not measured). The concurrent documents C1 and C2 alone cost 274–375 and hold 28% of the ops. The flat representation fails, at 174–1,250 rows per op. A repository-wide anchor's literal check costs 7.7 × 10⁸ node reads under the method's chain policy, and 1.5 × 10⁸ under the own-DAG variant. Correct exhaustively up to seven vertices; five mutants caught |
| `2026-12-02-s2-vectors/` | Phase 2 S2 §1: the request digest of both write forms (four signed entries from L0's frames, four `doc.edit` commands with provisional args) and the local session proof. Encoded in Python from the draft spec. Single implementation until the Rust encoder reproduces them |
| `2026-12-02-s2-semantics-study.md` | Phase 2 S2: eight open semantic questions studied with Codex (Astra, max) in two rounds, with Claude's positions written first. Settled between the two: the interior-gap rule for a replace, refusal of edits to trashed documents, stale undo and redo on the base's DAG heads, `--merge` limited to text overlap, conflict receipts in two coordinate sets, minimal `auth_deps`, field-level tree preconditions, and one base Frontier. Open for the owner: the meaning of `lease_term` (Q-S2-2) |
| `2026-12-03-s1-s2-joint-review.md` | Batch 1's joint cross-model review of S1 and S2 at `73552aa08`. Codex on Claude's parts: BLOCK, 13 blockers; every §1.10 vector reproduced independently. Opus on the parts from Codex's studies: BLOCK, 1 blocker (the `detail` bytes); S1 §7's index exact and S2 §2.2's single-splice rules sound, by models kept in `2026-12-03-s1-s2-joint-review/`. Verified: 6 blockers kept, all 14 fixed in r2; one study with Codex for the points that change D46, D48 or the plan |
| `2026-12-03-s2-study2.md` | Phase 2 S2: the remaining open points, studied with Codex in two rounds. Settled: live order by a host-local commit number with a bounded, derived delivery cache and fingerprinted cursors; history pages by `(height, OpId)`; snapshot handover at one read cut, with credit per consumed message; multipart writes of the canonical bytes; strict JSON rules; the full catalog; `--path` verbatim, with `--path-encoded`. No primary-data addition. An independent encoder reproduced the §1.10 vectors |
| `2026-12-03-p4a-r7-codex-rereview.md` | Codex's re-review of P4 §A r7 (BLOCK: a FUSE view of a `casefold` directory passes both checks). r8: a restore never removes an entry it did not create |
| `2026-12-03-p4a-r6-codex-rereview.md` | Codex's re-review of P4 §A r6 (BLOCK: an ext4 `casefold` alias defeats the name comparison). r7 refuses a restore source in the destination's directory |
| `2026-12-03-p4a-r5-codex-rereview.md` | Codex's re-review of P4 §A r5 (BLOCK, one blocker: a restore source in the destination's temporary namespace could be deleted by the cleanup). r6 answers it |
| `2026-12-03-p4a-r4-codex-rereview.md` | Codex's re-review of P4 §A r4 (BLOCK, one blocker: `init` with only a descriptor persisted). r5 answers it, with the Opus code review's restore-name finding |
| `2026-12-03-p4a-r3-codex-rereview.md` | Codex's re-review of P4 §A r3 (BLOCK, one blocker: `init` adoption with a pin already persisted). r4 answers it |
| `2026-12-03-p4a-r2-codex-rereview.md` | Codex's narrow re-review of P4 §A r2 (BLOCK, five blockers): four were text lagging the code or a missing rule, the fifth is Q-P4-1. r3 answers them |
| `2026-12-02-p4a-codex-spec-review.md` | Codex's review of P4 §A r1 (BLOCK, five blockers: the publication race, the restore pin, the unlock lock's scope, the payload's byte order, macOS ACLs). r2 adopts every fix |
| `2026-12-02-s1-redb-probe/` | Phase 2 S1: a standalone redb 5.0.0 probe. A second ephemeral savepoint is refused after a restore, and a record written after a restore commits. On B6's 2.28 GB store, a reopen after SIGKILL took 11.5 s without `quick_repair` and 8.2 ms with it. Immediate commits take 4.0 ms p50 without it and 9.0 ms with it (this Mac) |
| `2026-12-01-b6-spike2-official.json`, `…-official.receipt.json` | **B6 spike 2 official run** (D40 container, D41 timing): keystroke p95 8.14 ms, `VmHWM` 412.6 MB, both gates pass. Home directory redacted to `~` in the committed copies |
| `2026-12-01-b6-b3-container.json` | B6.4 B3 micro-benchmarks in the D40 container (2 cores) |
| `2026-11-30-b6-spike2-diag2.json`, `…-diag2.receipt.json` | B6 second Linux diagnostic, D41 end: keystroke p95 6.71 ms, `VmHWM` 420 MB |
| `2026-11-30-b6-t1b-codex-review.md` | GPT-6.2 review of B6.7 `apply_reporting` (2 blockers: lookups per re-shown edit, the C2 check missing) |
| `2026-11-29-b6-b3-mac.json` | B6.4 B3 micro-benchmarks on the Mac (schema v2) |
| `2026-11-24-adr0024-r5-codex-review.md` | GPT-6.2 review of ADR 0024 r5 under D37 (3 blockers: receipt matching, delivery proofs after a revocation, one grant per digest; answered in r6) |
| `2026-11-24-b5-l4-codex-review.md` | GPT-6.2 code review of the B5 implementation, L4 (not ready on 1 blocker: the test-only decoder is public; no consensus defect; the vectors were recomputed in full) |
| `2026-11-24-b5-vectors/` | B5 L0: Op v1 test vectors encoded independently from the signed-off spec (18 ops, every payload kind, G-1). The cross-checks against the reviewers' values agree in full |
| `2026-11-24-b5-r9-delta-codex-review.md` | GPT-6.2 delta review of the B5 spec r9 (Part A ready under D34; wording items applied) |
| `2026-11-24-b5-r8-codex-review.md` | GPT-6.2 review of the B5 spec r8, scoped by D34 (Part B ready; Part A one blocker, the 1 MiB bound on the frame instead of the body; fixed in r9) |
| `2026-11-24-b5-fixture-model.md` | The throwaway model that checked B5's fixtures: what it modelled, the final run, fifteen mutation checks, and its limits; P3 is the binding test (D34) |
| `2026-11-24-b5-r6-codex-review.md` | GPT-6.2 review of the B5 spec r6 (both parts not ready; 3 blockers: closure serving after upgrades, numeric IPv4 hosts, model containers; answered in r7) |
| `2026-11-24-b5-r5-codex-review.md` | GPT-6.2 review of the B5 spec r5 (both parts not ready; 2 blockers: model evidence, IPv6 server form; answered in r6) |
| `2026-11-24-b5-r4-codex-review.md` | GPT-6.2 review of the B5 spec r4 (both parts not ready; 3 blockers: grant statics, large-frontier base, oracle independence; answered in r5) |
| `2026-11-24-b5-r3-codex-review.md` | GPT-6.2 review of the B5 spec r3 (both parts not ready; 5 blockers, all precision gaps; answered in r4) |
| `2026-11-24-b5-r2-codex-review.md` | GPT-6.2 review of the B5 spec r2 (both parts not ready; 7 blockers, four in adoption; G8 goes to the owner) |
| `2026-11-23-b5-r1-codex-review.md` | GPT-6.2 review of the B5 Op v1 encoding spec r1 (both parts not ready; 8 blockers, 10 should-fix; answered in r2) |
| `2026-11-23-b3-fix-round-codex-review.md` | GPT-6.2 delta reviews of the B3 fix round (one new blocker, `control_edges` overflow, fixed; then PASS) |
| `2026-11-22-loro-fuguemax-diff.md` | W5: Loro 1.18.0 against FugueMax on the shared fixtures and 4,500 random histories. Loro orders like plain Fugue, so ADR 0017's fallback condition is not met |
| `2026-11-19-competitor-bench/` | Standalone crate (not a workspace member) behind the survey's comrak timings and plain-CommonMark degradation cases |
| `2026-11-crdt/` | CRDT / replicated-history survey: brief, synthesized report (`report.md`), GPT-6.2 independent report, five research notes, and a reproducible benchmark harness (`notes/crdtbench/`, standalone crate) |

The native UI spike (Dioxus Native vs. the StickyMD stack, Android IME notes) lives under `experiments/ui-spike/`.

Paths inside these files that point at `.handoff/` or `research_notes/` refer to the working copies these were taken from.
