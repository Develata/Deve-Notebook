# Research brief — replicated history & concurrent-editing core for Deve-Notebook

> Historical record. For current scope and status see [adr/0025-op-v1.md](../../adr/0025-op-v1.md).

## Goal

Deve-Notebook (Rust) is being re-architected. The owner wants an append-only, attributed operation history (the "ledger") as the sole authority, real-time concurrent editing of the same Markdown documents by several humans and several AI agents at once, peer-to-peer replication (server-first deployment, but also serverless LAN-only P2P), and in-house version control (named checkpoints, branches for agent proposals, review-then-merge). The owner is open to designing a custom CRDT / replication algorithm if it fits better than existing ones, and wants a broad survey before deciding.

The question to answer: **which algorithmic foundation and which (if any) existing implementation should the new core build on, and what must be designed in-house?** Possible outcomes range from "adopt library X as-is" through "implement published algorithm Y ourselves with our own data model" to "design a new algorithm" — argue from evidence.

## Requirements (R#) the foundation is judged against

- **R1 Ledger as authority**: the persisted artifact is an append-only log of original operations with causal parents and attribution (actor = human / named agent / external editor / plugin). State is derived from it deterministically.
- **R2 Concurrent plain-text editing**: Markdown *source* is the edited text (plain-text sequence, not rich text). Many humans + many agents, real-time, keystroke-level and also bulk agent rewrites. Interleaving anomalies matter (concurrent inserts at the same position must not interleave character-by-character).
- **R3 File tree**: documents live in a tree with create/rename/move/delete; concurrent moves must not create cycles or lose documents (movable-tree CRDT territory).
- **R4 Branches & review**: an agent forks, edits on a branch, a human reviews an attributed diff and merges (possibly partially). Branch merge must be deterministic; semantic conflicts are handled at review, not at sync.
- **R5 Per-actor undo** (selective undo of one actor's changes amid concurrent edits).
- **R6 Checkpoints + history compaction**: named anchors kept forever; fine-grained ops between old anchors compacted to net change; deleted text whose insertion and deletion are both causally stable can be dropped, while per-character attribution of surviving text is preserved. Must be correct under P2P: what is "causally stable" with intermittently-offline peers, and what is the recovery path for a peer that returns after its referenced history was compacted (snapshot + diff rebase, peer leases, …)?
- **R7 P2P sync**: transport-agnostic, peer-symmetric protocol; efficient catch-up (version vectors / frontiers / hash-DAG sync such as Automerge's Bloom-filter sync); authenticated actors (ed25519); consider integrity of the op DAG against a misbehaving peer (hash-chained / Byzantine-tolerant CRDT work).
- **R8 External file edits**: the Markdown files on disk may be edited by vim/VS Code; a save must be turned into ops (diff → ops) with good intention preservation; also detect conflicts with concurrent in-app edits.
- **R9 Resources**: target 768 MB RAM server hosting many documents; native desktop/mobile clients. Steady-state memory per document, load time from disk, lazy per-document loading, on-disk size growth, and WASM size if relevant.
- **R10 Formalizability**: existing mechanized proofs (Isabelle/Coq/Lean) of convergence/intention properties; how hard it would be to state and prove convergence and compaction-correctness in Lean 4. The owner is a mathematician; treat this as a real criterion.
- **R11 Engineering fit**: Rust implementations — maturity, maintenance, license, API fit for R1–R8, ability to own the data model; risk of lock-in.

## Candidates to cover at minimum

Algorithms: RGA/Causal Trees, YATA (Yjs), Fugue / FugueMax, Eg-walker, Peritext (only as it bears on annotations/anchors), Logoot/LSEQ-style dense identifiers, movable-tree CRDT (Kleppmann et al. 2021), pure op-based CRDTs and causal stability (Baquero et al.), Byzantine-tolerant CRDTs (Kleppmann 2022), OT (only to confirm/refute its exclusion under P2P), any 2024–2026 work.
Implementations: diamond-types, Loro, Automerge (Rust core, 2.x/3.x), yrs (y-crdt), cola, and anything newer worth knowing.
Systems with relevant patterns: automerge-repo, Loro's version/fork/shallow-snapshot features, Jujutsu (operation log, change identity) and Pijul (patch theory) for version-control semantics, Zed's collaboration model, Obsidian/Logseq sync approaches for file-backed CRDT.

## Method

- Primary sources first: papers (with arXiv/DOI and section/theorem locators), official docs, source code, benchmark repos. Mark every claim as verified (you read the primary source), inferred, or unverified. Give dates/versions — this field moves fast.
- Quantify where possible (memory per char, ops/sec, file sizes, benchmark names).

## Deliverable

A report in Chinese (technical terms may stay English):
1. Executive summary (≤12 lines) with a clear recommendation.
2. Requirement × candidate matrix (R1–R11), each cell a short verdict + source.
3. Deep dive on the top 2–3 candidates.
4. History compaction under P2P (R6): known techniques, their correctness conditions, and a concrete proposal.
5. Build-vs-adopt analysis: exactly which parts to adopt, which to write, and the main risks; estimate effort.
6. Open questions and suggested spikes (small experiments that would settle them).
7. Source list.
