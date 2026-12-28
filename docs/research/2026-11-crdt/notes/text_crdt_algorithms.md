# Text/sequence CRDT algorithms for concurrent Markdown editing (algorithmic foundations; R2, R10, algorithmic part of R1/R9)

> Historical record. For current scope and status see [adr/0025-op-v1.md](../../../adr/0025-op-v1.md).

Research date: 2026-11-18. Evidence labels used in every bullet:
- **[V]** verified: I read the primary text (Eg-walker arXiv:2409.14252v1 PDF and Fugue arXiv:2305.00583v3 PDF, extracted with pdftotext).
- **[A]** abstract/landing-page level only (page summary, full paper not read).
- **[S]** search-engine digest or snippet only; unverified.
- **[I]** my inference from cited findings.
Numbers from figures: pdftotext scrambled some figure rows (Eg-walker Fig. 8 Yjs rows, Fig. 10 Ref-CRDT/Yjs C2/A1 rows, Fig. 11). Per-trace numbers are quoted only where the row label was unambiguous; otherwise ranges, flagged.
Primary-source gap: I never opened the original RGA (Roh 2011), Causal Trees, YATA (Nicolaescu 2016), Logoot (Weiss 2009), LSEQ (Nédelec 2013), Treedoc, WOOT (Oster 2006) papers (HAL was bot-blocked). Their behaviour is described only through Fugue's Table 1/Appendix A and Eg-walker's text.

---

## Q1. Which algorithms provably avoid character-level interleaving (maximal non-interleaving), and with what proof?

### Takeaway
Only FugueMax is proven *maximally* non-interleaving (Fugue paper Thm 9; uniqueness Thm 10); Fugue is proven forward non-interleaving only; RGA and Yjs are proven forward-only (RGA by OpSets; Yjs by an unpublished "in-progress paper") and both still interleave backward insertions. All these proofs are paper proofs, not machine-checked. Eg-walker's non-interleaving is asserted, not proven; dense-identifier schemes (Logoot, LSEQ, Treedoc) interleave.

### Cited Findings
- [V] Definition of *maximal non-interleaving* (Def. 4, §5.2): strong list specification + (1) forward non-interleaving (if A is left origin of B and B is the earliest element with left origin A, then A,B are consecutive), (2) backward non-interleaving with exceptions (right-origin version, except where Lemma 5 forces interleaving), (3) same left and right origin ⇒ lower ID first. The earlier definition by Kleppmann et al. (PaPoC 2019) is unsatisfiable and its algorithm does not converge (§3.2, App. A.3). — [Fugue, arXiv 2305.00583v3](https://arxiv.org/abs/2305.00583)
- [V] Pure forward+backward non-interleaving is impossible in general (Fig. 6: three replicas insert A,B,C; X inserted between A and C; forward rule forces AXBC), which is why the "with exceptions" form is needed. — [Fugue §5.2, Fig. 6](https://arxiv.org/abs/2305.00583)
- [V] Theorem 9: FugueMax satisfies conditions (1)–(3), hence maximally non-interleaving. Theorem 10: any maximally non-interleaving algorithm is semantically equivalent to FugueMax (the order is uniquely determined). Theorem 1: Fugue/FugueMax satisfy the strong list specification of Attiya et al. Fugue is forward non-interleaving (§5.4) but can fail maximality (§5.3, example Fig. 7/8). — [Fugue §4, §5.3–5.5](https://arxiv.org/abs/2305.00583)
- [V] Fugue paper's Table 1 (columns: forward / backward one-replica / backward multi-replica; ● = interleaving can occur, ○ = none found, ○✓ = proven none): adOPTed ● ○ ●; Jupiter ● ○ ○; GOT ● ↯ ↯ (↯ = may incorrectly reorder); SOCT2 ● ● ●; TTF ● ○ ●; WOOT ● ○ ○; Logoot ● ● ●; LSEQ ● ● ●; Treedoc ● ● ●; RGA ○✓ ● ●; Yjs ○✓ ○ ●; Sync9 ○ ○ ○; YjsMod ○ ○ ○; Fugue ○✓ ○✓ ○✓; FugueMax ○✓ ○✓ ○✓. Concrete counterexamples in Appendix A.1.1–A.1.9 (e.g., A.1.8 RGA backward; A.1.9 Yjs 13.6.8 backward multi-replica, runnable code). — [Fugue Table 1, App. A](https://arxiv.org/abs/2305.00583)
- [V] Provenance of the other "proven" cells: RGA forward non-interleaving "proved by Kleppmann et al. [12]" = OpSets extended version (arXiv 1805.04263); Yjs forward non-interleaving "is proved in an in-progress paper" (no published proof as of the paper). — [Fugue §3.1 and ref. [12]](https://arxiv.org/abs/2305.00583)
- [V] Fugue conjectures (unproven) Sync9 ≡ Fugue and Gentle's YjsMod ≡ FugueMax; FugueMax adopts the "reverse order of right origins" technique from YjsMod. — [Fugue §3.1, §5.3](https://arxiv.org/abs/2305.00583)
- [V] Fugue data model: a tree of nodes (id, value|⊥, parent, side∈{L,R}). Insert(i): if the element at i−1 has no right child → new node becomes its right child; else new node becomes a *left child of the next node in traversal (including tombstones)* (Alg. 1 lines 23–28). Same-side concurrent siblings are ordered by replica ID lexicographically (lines 32–37). Traversal = in-order (left children, node, right children). Delete only marks ⊥; nodes are never removed because they may be ancestors of concurrent inserts (§4). — [Fugue §4, Alg. 1](https://arxiv.org/abs/2305.00583)
- [V] FugueMax differs only in ordering of right-side siblings: reverse order of their right origins, ties by ID; it needs each right child tagged with its right origin (extra metadata: FugueMax Simple save size 1,237 kB vs Fugue Simple 1,021 kB). Differences only arise with multiple interacting concurrent updates "which should be rare"; authors judge plain Fugue the better practical trade-off. — [Fugue §5.3, Table 2](https://arxiv.org/abs/2305.00583)
- [V] Eg-walker §3.1 states it is "maximally non-interleaving" by citing Fugue, but §3.3 says its implementation uses "a variant of the Yjs algorithm … that we conjecture to be maximally non-interleaving. We leave a detailed analysis … to future work", and Appendix C says "we also leave the proof of non-interleaving out of scope". — [Eg-walker §3.1, §3.3, App. C](https://arxiv.org/abs/2409.14252)
- [V] Notation caveat for locators: the Fugue PDF's cross-references print "Theorem 4/2/5" where the statements are Definitions 4/2 and Lemma 5; cite as Def. 2, Def. 4, Lemma 3/5/7, Thm 1/9/10.

### Inferences
- [I] Eg-walker's tie-breaking for concurrent same-position inserts is (probably) YjsMod, which Fugue conjectures ≡ FugueMax; so a "maximally non-interleaving Eg-walker" is currently a *conjecture chain* (Eg-walker variant ≈ YjsMod ≈ FugueMax), not a theorem. If the owner needs a theorem, adopt Fugue/FugueMax ordering as the replay tie-break (Eg-walker §3.3 says RGA or YATA "could be used"; any list CRDT could be slotted in) and cite Thm 9/10.
- [I] For R2 (humans + bulk agent rewrites): bulk agent insertions are forward sequences at one position; forward non-interleaving (Fugue, FugueMax, RGA, Yjs, proven) is what protects them. Backward interleaving matters only for prepend-style patterns (e.g., list items inserted at top), where RGA/Yjs fail and Fugue/FugueMax do not.
- [I] Thm 10 means "maximal non-interleaving" pins the list order uniquely; therefore the order function is a stable *specification* one can version in the ledger and formalize once.

### Gaps
- No machine-checked proof of non-interleaving for any algorithm was found (Fugue paper text contains no mention of Isabelle/Coq/Lean; grep over extracted text).
- Yjs forward non-interleaving "in-progress paper": publication status unknown.
- Fugue peer-reviewed venue not confirmed from a primary source (a README digest [S] claims IEEE TPDS 2025; the arXiv v3 PDF I read states only arXiv v3, 21 Oct 2025).
- Whether OpSets' RGA forward-non-interleaving proof is mechanized in Isabelle: not verified (arXiv 1805.04263 not opened).

---

## Q2. Eg-walker: what is persisted, how merge works, steady-state memory, relation to Fugue/YATA, benchmarks

### Takeaway
Eg-walker persists only the immutable event graph of original index-based ops (id, parents, op) plus optionally the plain-text final state; CRDT state is built transiently during merge of concurrent regions and discarded. Steady-state memory ≈ the text itself (hundreds of KiB vs 20–850 MiB for CRDTs on ~500k-char traces), at the cost of peak memory/CPU on concurrent merges and worst case O(n² log n).

### Cited Findings
- [V] Metadata: Gentle & Kleppmann, "Collaborative Text Editing with Eg-walker: Better, Faster, Smaller", arXiv:2409.14252 v1 (21 Sep 2024, only version), EuroSys '25, Rotterdam, 30 Mar–3 Apr 2025, DOI 10.1145/3689031.3696076, CC-BY 4.0. Rust implementation = diamond-types; TS reference implementation separate. — [arXiv](https://arxiv.org/abs/2409.14252)
- [V] **Persisted/replicated state (§3, §2.2, §3.8):** three parts: (1) event graph on disk; (2) document state = plain text (rope/piece table in memory); (3) internal CRDT state — "not persisted or replicated, and it is discarded when the algorithm finishes". An event = operation (Insert(i,c)/Delete(i), index-based, single character logically, run-length-compressed in practice) + unique ID + set of parent IDs; graph is transitively reduced; events are immutable "as originally generated, not as a result of any transformation"; graph grows monotonically; new event's parents = previous frontier. Version = frontier = Version(G) (§2.3), "rarely more than two events in practice". Replicas assume non-Byzantine (§2.1). — [Eg-walker §2.1–2.3, §3](https://arxiv.org/pdf/2409.14252)
- [V] **On-disk format (§3.8):** events topologically sorted locally; column-oriented (Automerge-inspired): (a) type/start position/run length, varint; (b) inserted text, UTF-8, LZ4; (c) parents (default: predecessor in the sort order; only exceptions listed); (d) event IDs as (replicaID, seqNo) runs. Optional cached final document text for fast load. Same encoding is sent over the network; subsets reference outside parents by (replicaID, seqNo). — [§3.8](https://arxiv.org/pdf/2409.14252)
- [V] **Merge mechanics (§3.2–3.6):** replay = topological sort (DFS, smaller branches first as heuristic, same-branch events kept consecutive) then process events one at a time, maintaining an internal state that represents two versions simultaneously: *prepare version* (version in which the event was generated; can move backward/forward) and *effect version* (all events applied so far; monotone). Operations: apply(e), retreat(e), advance(e). Internal state = sequence of records, one per character incl. tombstones: inserting event ID, s_p ∈ {NotInsertedYet, Ins, Del 1, Del 2…}, s_e ∈ {Ins, Del}, plus fields for the list CRDT ordering. Indexes→records via an order-statistic B-tree (counts of s_p=Ins and s_e=Ins per subtree) and an event-ID→record B-tree (O(log n) retreat/advance). Output = transformed index op appliable to current text; a delete whose target is already deleted becomes a no-op. — [§3.2–3.4](https://arxiv.org/pdf/2409.14252)
- [V] **State clearing / partial replay (§3.5–3.6):** a *critical version* V partitions the graph so that every event of Events(V) happened-before every other event. At a critical version the internal state is discarded; events whose own version and parent version are both critical are emitted untransformed (no CRDT work). To integrate a concurrent event after state was discarded, replay only from the latest critical version before it, starting from a single placeholder record for "unknown content [0,∞]". "In the worst case, this algorithm replays the entire event graph." — [§3.5–3.6](https://arxiv.org/pdf/2409.14252)
- [V] **Ordering of concurrent inserts:** delegated to a list CRDT inside the internal state ("RGA or YATA could be used"); implementation uses "a variant of the Yjs algorithm … that we conjecture to be maximally non-interleaving". Claims of consistency with Attiya et al.'s strong list specification are proven (App. C); non-interleaving not proven. — [§3.1, §3.3, App. C](https://arxiv.org/pdf/2409.14252)
- [V] **Complexity (§3.7):** merging branches with k and m events: O((k+m) log(k+m)); arbitrary graph with n events worst case O(n² log n) "unlikely to occur in practice"; OT ≥ O(n²) for n ops per side (§1). — [§3.7, §1](https://arxiv.org/pdf/2409.14252)
- [V] **Correctness (App. C):** Definition C.1 valid event graph, Def. C.2 strong list specification, Lemmas C.3–C.9, Theorem C.10 (Eg-walker satisfies strong list specification) — paper proof; "randomised property testing" of implementations (§4). — [App. C](https://arxiv.org/pdf/2409.14252)
- [V] **Benchmarks (§4; Ryzen 7950x, rustc 1.78, Automerge v0.5.9, Yjs v13.6.10, Yrs omitted as slower than Yjs):** Traces (Table 1): S1 779k events/2 authors, S2 1,105k/1, S3 2,339k/2 (sequential); C1 652k, C2 608k (concurrent, 2 authors, avg concurrency 0.43/0.44, 92k/134k graph runs); A1 947k (node.cc, 194 authors, avg conc 0.10), A2 698k (git Makefile, 299 authors, avg conc 6.11, no critical versions). All normalised to ≈500k inserted chars (S3 ≈ 2×).
  - Merge-all time (Fig. 8, unambiguous rows): Eg-walker S1 1.8 ms, S2 2.7, S3 3.6, C1 56.1, C2 82.6, A1 8.9, A2 23.5 ms. OT: S1 2.4 ms, S2 2.8, S3 3.8, C1 365 ms, C2 378 ms, A1 6.3 s, A2 61.1 min (=160,000× slower than Eg-walker on A2). Reference CRDT (authors' own): ≈17.9/19.1/26.9 ms (S1–S3), C1 52.5, C2 64.2, A1 42.7, A2 26.2 ms. Automerge: S1 620 ms, S2 747 ms, S3 1.4 s, C1 11.8 s, C2 24.6 s, A1 485 ms, A2 520 ms. Yjs: roughly 55–88 ms across traces (row labels scrambled in extraction).
  - Load from disk: Eg-walker/OT with cached text 0.01–0.12 ms; CRDTs load time = merge time (§4.3).
  - Eg-walker vs reference CRDT: 7–10× faster on sequential traces, 5× on A1; ≈ equal on C1/C2/A2 (Fig. 8 text). Clearing optimisation (Fig. 9): S1 1.8 vs 9.8 ms, S3 3.6 vs 24.4, C1 56.1 vs 69.8, C2 82.6 vs 95.4, A1 8.9 vs 23.9, A2 same (no critical versions). A poor traversal order can make A2 up to 8× slower (§4.3).
  - Memory (Fig. 10): Eg-walker **steady state** ≈ the text: S1 597 KiB, S2 324 KiB, S3 233 KiB, C1/C2 ≈1 MiB, A1 72.9 KiB, A2 ≈432 KiB. Eg-walker **peak** (full replay): S1 4.7 MiB, S2 7.4, S3 14.9, C1 68.5, C2 79.5, A1 7.7, A2 8 MiB. Reference CRDT steady: roughly 6.5–34 MiB (rows partly scrambled); Yjs ≈19.5–30.3 MiB; Automerge 241–848 MiB (S1 294, S2 426, S3 848, C1 462, C2 511, A1 241, A2 271 MiB); OT peak up to 6.8 GiB (A2, memoized). Text: Eg-walker steady state is "1–2 orders of magnitude lower than the best CRDT"; peak ≈ ref-CRDT steady (≈2× on concurrent traces); Yjs up to 3× and Automerge ~10× the ref CRDT.
  - File size (§4.5, Figs. 11–12): event-graph encoding smaller than Automerge's persisted state; vs Yjs (which drops deleted text and happens-before) smaller on sequential/async, larger on concurrent traces; "overhead of storing the event graph is between 20% and 3× the final plain text file size".
  — [Eg-walker §4](https://arxiv.org/pdf/2409.14252)
- [V] Authors' caveat: performance differences among Yjs/Automerge/ref-CRDT/Eg-walker are largely implementation differences, "not fundamental algorithmic reasons" (§4.3); benchmarks are single-node CPU/memory, no network; the authors compare against their own reference CRDT and OT. — [§4.2–4.3](https://arxiv.org/pdf/2409.14252)
- [V] Related-work positioning: Eg-walker is a *pure operation-based CRDT* (cf. Baquero et al.) adding a list datatype, a hybrid CRDT/OT, and a concrete optimisation of Toomim's "time machines"; unique IDs used only transiently. — [§5](https://arxiv.org/pdf/2409.14252)
- [S] Loro docs/blog (snippets only; direct fetch returned 403): Loro's text/list CRDT "is based on the Fugue algorithm"; Loro "is not a strict implementation of Event Graph Walker", borrowing index-based ops and replaying history; shallow snapshot "works like a Git shallow clone". Not verified against the pages. — [loro.dev docs](https://loro.dev/docs/advanced/event_graph_walker), [Loro 1.0](https://loro.dev/blog/v1.0)
- [A] diamond-types README: "WIP", plain text only, ISC licence, crates.io package "quite out of date", no stability guarantees, each char identified by (client ID, seq). — [GitHub](https://github.com/josephg/diamond-types)

### Inferences
- [I] **Steady-state memory is workload dependent.** The big win comes from critical versions (S1–S3, A1). On C1/C2 the optimisation helps little; A2 has none; peak ≈ 2× a reference CRDT. With many humans + agents continuously editing one document, frontier may rarely collapse to a single critical version, so the document spends more time in the "CRDT-like" regime; no benchmark in the paper covers many always-concurrent writers (max avg concurrency 6.11, from git history, not live typing). Spike needed for R9.
- [I] Eg-walker's relation to Fugue/YATA: Eg-walker is a *replay framework*; Fugue/YATA/RGA are *ordering rules* pluggable into its internal state. They are not competitors at the same level of the stack.
- [I] Benchmark numbers for Automerge are from v0.5.9 (2024 experiments); Automerge 2.x/3.x numbers will differ — other researchers cover implementations.

### Gaps
- The paper gives no protocol for discarding the event graph under P2P other than the condition "no future event will be concurrent with any existing event" (§3.1); no snapshot/rebase recovery path for a returning peer.
- Fig. 11/12 per-trace file sizes not extractable reliably.
- No measurement of Eg-walker with many always-concurrent writers or with AI-agent bulk rewrites.

---

## Q3. Machine-checked proofs, and how hard would Lean 4 formalization be

### Takeaway
Mechanized proofs exist for RGA (Isabelle, Gomes et al. 2017), WOOT (Isabelle, Karayel & Gonzàlez 2020), and for Yjs convergence (Lean 4, lean-yjs, 2026). None exist for Fugue, Eg-walker, or any non-interleaving property. Formalizing Eg-walker replay + strong list spec or FugueMax in Lean 4 is plausible, with Eg-walker's convergence trivial and its content in the list-spec lemmas.

### Cited Findings
- [A] Gomes, Kleppmann, Mulligan, Beresford, "Verifying Strong Eventual Consistency in Distributed Systems", OOPSLA 2017 (PACMPL 1, Art. 109, DOI 10.1145/3133933; arXiv:1707.01747 v1 6 Jul 2017, v3 29 Aug 2017): Isabelle/HOL framework with axiomatic network model; first machine-checked proofs for RGA, OR-Set, increment-decrement counter; abstract states many published algorithms were later found incorrect, including some with mechanised proofs. — [arXiv](https://arxiv.org/abs/1707.01747)
- [A] AFP entry "A framework for establishing Strong Eventual Consistency for CRDTs" (Gomes et al., 7 Jul 2017; original Isabelle2016-1; release list continues to Isabelle2026, Oct 2026): sessions Util, Convergence, Network, Ordered_List, RGA, Counter, ORSet. Page does not mention non-interleaving. — [AFP CRDT](https://www.isa-afp.org/entries/CRDT.html)
- [A] AFP "WOOT_Strong_Eventual_Consistency" (Karayel & Gonzàlez, 25 Mar 2020; journal: Distributed Computing 2022): formal proof of WOOT SEC, previously only bounded-model checked. — [AFP](https://www.isa-afp.org/entries/WOOT_Strong_Eventual_Consistency.html)
- [A] lean-yjs (GitHub iasakura/lean-yjs; Reservoir page: v0.1.0, MIT, 20 stars, last updated 11 Nov 2026): Lean 4 formalization of the Yjs integration algorithm; main theorem `YjsOperationNetwork_converge'` (`LeanYjs/Network/Yjs/YjsNetwork.lean`): replicas delivering the same operation set under causal delivery converge; also `LeanYjs/Order` (total order: totality, asymmetry, transitivity), `LeanYjs/Algorithm`; randomized differential tests vs Yjs; notes the YATA paper proved only selected lemmas and its algorithm contained a mistake; README does not state whether `sorry`/axioms remain or whether non-interleaving is handled. — [Reservoir](https://reservoir.lean-lang.org/@iasakura/lean-yjs), [README](https://raw.githubusercontent.com/iasakura/lean-yjs/main/README.md)
- [A] "Composing CRDTs: Convergent by Construction" (Städing Dominguez, Zakhour, Weisenburger, Salvaneschi; DOI 10.1145/3839478; OOPSLA 2026 per search digest [S]): Lean 4 framework/library Crdtlib with five combinators (Product, MapState, Associate, Traverse, MapInterpretation), case studies include Shapiro et al. CRDTs and a JSON tree CRDT; no sequence CRDT evident on the page. — [citedrive](https://www.citedrive.com/en/discovery/composing-crdts-convergent-by-construction/)
- [S] Sal: Lean 4 framework for state-based CRDTs / MRDTs (listed only as a Reservoir hit). — search digest
- [V] Eg-walker correctness is a paper proof (App. C, Thm C.10) + randomized testing; Fugue's Thm 1, 9, 10 are paper proofs; neither paper mentions a proof assistant. — [Eg-walker](https://arxiv.org/pdf/2409.14252), [Fugue](https://arxiv.org/abs/2305.00583)
- [V] Eg-walker §2.3: "any pure function of the set of events results in convergence" — convergence of the log-replay architecture is by construction; what needs proof is that the replay function is a *useful* text function (Strong List Spec). — [§2.3](https://arxiv.org/pdf/2409.14252)
- [A] ESBT (Mechaoui & Imine, arXiv:2607.28101 v1, 30 Jul 2026): claims SEC and bounded identifier growth; abstract does not state whether proofs are mechanized. — [arXiv](https://arxiv.org/abs/2607.28101)

### Inferences (difficulty ranking; no effort numbers — none are evidenced)
- [I] **Eg-walker (replay over event DAG)**: statement of replay as a pure function on a finite DAG is easy in Lean 4. Main burden = strong list spec (App. C Lemmas C.3–C.9: retreat/advance invariants, commutation of adjacent concurrent events C.5–C.7, determinism C.8, list-order existence C.9) and the *critical-version lemma* underpinning clearing/compaction (§3.5: events at/before a critical version do not affect transformation of later events). That lemma is the natural base for a compaction-correctness theorem "replay(G) = replay(compact(G)) when no future event is concurrent to the dropped prefix" — but this theorem is not in the paper; it would be new work.
- [I] **Fugue/FugueMax**: a tree/traversal order; Thm 1 (list spec), Thm 9 (3 conditions) and Thm 10 (uniqueness) are combinatorial proofs over origin trees; fits Lean well and would be the first mechanized non-interleaving proof (none found). Risk: the paper's own locators/Lemmas (7, 8) involve case analysis over left/right-origin forests.
- [I] **Yjs/YATA**: lean-yjs shows a single-author Lean 4 formalization of a text-list CRDT exists (at v0.1.0) — evidence of feasibility and a reusable network/causal-delivery model; but it covers convergence, not non-interleaving (unverified).
- [I] **Dense-identifier schemes (Logoot/LSEQ/ESBT)**: convergence is easy (order on identifiers); intention preservation is trivial but interleaving is built in; the formalization is simple but proves little of what R2 needs.

### Gaps
- Not checked: whether lean-yjs has `sorry`s; whether OpSets (arXiv:1805.04263) is mechanized in the AFP (search digest says an Isabelle mechanization exists [S]); whether any AFP/Lean entry for Fugue exists (search found none).
- Isabelle proof sizes (lines) not found.

---

## Q4. Best fit when the authoritative artifact is an append-only attributed op log with causal parents (ledger)

### Takeaway
Eg-walker's persisted artifact *is* such a log (id, parents, original index op), so it is the closest match; Fugue/YATA/RGA ops can also be logged (ID-based ops with origins) but their state is tied to a materialized tree. Ordering tie-break and replay algorithm become part of ledger semantics and must be versioned.

### Cited Findings
- [V] Eg-walker events are immutable, original (untransformed), identified (replicaID, seq), carry parents; union of two replicas' graphs = merge; graph never loses events, parents never added later (§2.2). "The underlying event graph is not specific to the Eg-walker algorithm, so we expect that the same data format will be able to support future collaborative editing algorithms" (§6). — [Eg-walker §2.2, §6](https://arxiv.org/pdf/2409.14252)
- [V] Eg-walker supports history display and restoring arbitrary past versions by replaying subsets of the graph (§6), and explicit branching/merge workflows (§1) — maps to R4/checkpoints. — [§1, §6](https://arxiv.org/pdf/2409.14252)
- [V] Eg-walker is non-Byzantine (§2.1); event IDs carry only (replicaID, seq), no signatures or hashes in the format (§3.8). — [§2.1, §3.8](https://arxiv.org/pdf/2409.14252)
- [V] Fugue/Collabs operations: `(insert, node=(id, value, parent, side[, rightOrigin]))` and `(delete, id)` over causal broadcast; per-op network size 46 bytes/op (Fugue), 29 (Yjs, Y-Wasm), 126 (Automerge-Wasm) on the 260k-op trace. — [Fugue Alg. 1, Table 3](https://arxiv.org/abs/2305.00583)
- [A] Pure op-based CRDTs (Baquero, Almeida, Shoker, arXiv:1710.04469, 12 Oct 2017): types keep a PO-Log (partially ordered log of operations) and use Tagged Causal Stable Broadcast; causal-stability notifications allow "further PO-Log compaction". — [arXiv](https://arxiv.org/abs/1710.04469)

### Inferences
- [I] Ranking for R1: (1) Eg-walker-style log (original ops + parents) with a pluggable, versioned tie-break (FugueMax order recommended for provability); (2) Fugue/FugueMax as the replay function with ID-based ops stored in the ledger (bigger ops, smaller replay machinery, tree must be in memory: Fugue 2.4 MB / 105 kB text optimized, 64.8–71.9 MB unoptimized "Simple" variants); (3) RGA/YATA state-based persistence (state, not log, becomes de-facto authority — conflicts with R1).
- [I] Ledger caveats arising from the paper: (a) index-based ops are meaningless without all ancestors (replay needs the prefix) so compaction is only safe at critical versions / when no future concurrent event can exist (§3.1) — the P2P definition of "no future concurrent event" is not supplied; (b) per-character attribution of surviving text is *not* part of the steady state — it must be derived from event IDs by replay or maintained as an extra index; (c) the replay tie-break is semantic: changing it changes historical states, so ledger needs algorithm version tags/checkpoint-pinned materializations; (d) non-Byzantine assumption means hash-chaining/signatures (R7) must be added outside the algorithm.
- [I] Fugue's per-op ID-based representation records the *position context at generation time* (parent, side), which is an intention-preservation snapshot that index ops lack; for auditing an agent's change ("what did it see?") the parents set in Eg-walker gives the same information only by replay.

### Gaps
- No source describes a compaction protocol (stability under intermittent peers) for Eg-walker or Fugue; the Baquero causal-stability condition was not read beyond the abstract.
- Byzantine-tolerant variants for text CRDTs not covered here (R7, other researcher).

---

## Q5. Known pitfalls: tombstone growth, identifier growth (LSEQ), long-lived branches

### Takeaway
Tombstones are inherent to list CRDTs (a lower bound exists for a large protocol class); Eg-walker moves them out of persistent state but the event graph still grows monotonically; dense-ID schemes trade tombstones for identifier growth and interleaving; long-lived or highly concurrent branches degrade Eg-walker toward worst-case behaviour.

### Cited Findings
- [V] Fugue: "We cannot remove a deleted element's node entirely: it may be an ancestor to non-deleted nodes, including nodes inserted concurrently." Text promises tombstone mitigation in "Section 6", but §6 (implementation/evaluation) contains no GC algorithm (no hits for garbage/stable/compact in the extracted text). Measured: optimized Fugue ≈ 23 bytes per char in memory (13 bytes per char counting tombstones) on the 182,315-insert / 77,463-delete trace (final 104,852 chars), versus 618 (Fugue Simple) and 685 (FugueMax Simple) bytes/char; saved doc 168 kB vs 105 kB text; save size decreases when text is deleted despite tombstones (Fig. 9). — [Fugue §4, §6, Tables 2–3, Fig. 9](https://arxiv.org/abs/2305.00583)
- [V] Fugue Tables 2–4 (Node.js 18.15, i7 1.9 GHz, single replica, sequential 260k-op trace): Save size/save time/load time: Fugue 168 kB/20 ms/13 ms; Fugue Simple 1,021 kB/583/334; FugueMax Simple 1,237 kB/788/522; Automerge-Wasm 129 kB/180/2,746; Yjs 160 kB/17/63; Y-Wasm 160 kB/5/15. Memory MB / bytes per op / kops/s: Fugue 2.4/46/94; Fugue Simple 64.8/151/17; FugueMax Simple 71.9/188/16; Automerge-Wasm –/126/52; Yjs 3.3/29/39; Y-Wasm –/29/7. Trace repeated 100× (10.5M chars): Fugue 17,845 kB save, 1,405 ms save, 640 ms load, 223 MB memory; Yjs 15,989 kB, 479 ms, 2,316 ms, 294 MB. — [Fugue §6, Tables 2–4](https://arxiv.org/abs/2305.00583)
- [S] Attiya et al., "Specification and Complexity of Collaborative Text Editing", PODC 2016 pp. 259–268 (DOI 10.1145/2933057.2933090 per Eg-walker's reference list [V]); journal "Specification and space complexity…" TCS 855 (2021): RGA variant meets the strong list specification with metadata overhead O(D lg k) (D = deletions); lower bound: for a large class of list protocols metadata overhead is at least linear in the number of deleted elements, also for P2P with causal atomic broadcast. Only seen via digest. — [MSR page](https://www.microsoft.com/en-us/research/publication/specification-and-space-complexity-of-collaborative-text-editing/)
- [V] Eg-walker: tombstones live only in transient internal state; persisted event graph keeps deleted text content unless omitted (Fig. 12 shows an encoding that omits deleted content, as Yjs does); event graph size 20%–3× final text. Event graph must be stored "as long as concurrent operations may arrive". — [§3.8, §4.5, §5](https://arxiv.org/pdf/2409.14252)
- [V] Eg-walker long-running branches/concurrency: merge of k+m divergent events O((k+m) log(k+m)); A2 (avg concurrency 6.11, no critical versions) merges in 23.5 ms but traversal-order choice can make it up to 8× slower; worst case O(n² log n); peak memory ≈2× reference CRDT on concurrent traces; OT on A2 61.1 min / 6.8 GiB. — [§3.7, §4.3–4.4](https://arxiv.org/pdf/2409.14252)
- [V] Dense-identifier CRDTs (Treedoc, Logoot, LSEQ): each element gets an ID from a dense total order, inserting between id1<id2 picks id3 in between; concurrent same-interval inserts get arbitrary relative order ⇒ character-level interleaving ("easily able to trigger interleaving in practice" for Logoot/LSEQ, per [21] cited by Fugue). — [Fugue §2, §3.1](https://arxiv.org/abs/2305.00583)
- [A] ESBT (arXiv:2607.28101 v1, 30 Jul 2026, Mechaoui & Imine): identifier scheme (Extended Stern–Brocot tree) that "bounds identifier growth"; reports 50–75% lower identifier memory vs Logoot and LSEQ for beginning/random insertions, 100,000 ops across 50 sites; page does not mention Fugue, Eg-walker, RGA, Yjs, tombstones or interleaving. Single-version preprint, not peer-reviewed as far as seen. — [arXiv](https://arxiv.org/abs/2607.28101)
- [A] Search digest: older survey (arXiv:2310.18220) notes tombstones can be removed once causally stable; no dedicated 2025–2026 text-CRDT paper on causal-stability GC was found. — [Almeida, "Approaches to CRDTs"](https://arxiv.org/pdf/2310.18220)

### Inferences
- [I] For a Markdown notebook with agent rewrites (large delete+insert pairs), tombstone volume is driven by agent churn; under Eg-walker the churn is paid in the event graph (original ops incl. deleted text) rather than in RAM, which fits "lazy per-document loading" (R9) if the graph can stay on disk except during concurrent merges.
- [I] Dense-ID identifier growth: no verified quantitative bound for Logoot/LSEQ obtained (primary sources inaccessible); ESBT's bounded-growth claim is unreviewed and does not address interleaving, so ESBT cannot satisfy R2 on current evidence.
- [I] Long-lived agent branches (R4) map to Eg-walker's best case (branch point is a critical version, merge O((k+m) log) with no quadratic behaviour) as long as the number of simultaneously open concurrent branches stays small; hundreds of mutually concurrent agent branches merged at once is outside any evidence found.

### Gaps
- LSEQ/Logoot identifier-length complexity and measured sizes: not obtained (HAL blocked; LSEQ DocEng 2013 not read).
- No evidence found on tombstone GC under P2P for Fugue; no text-CRDT-specific causal-stability GC paper read.
- Attiya bounds only via digest [S].

---

## Q6. Algorithm-by-algorithm comparison (data model, same-position ordering, interleaving, cost, persistence, discardability)

### Takeaway
Fugue/FugueMax = best-specified ordering (tree, ID-sorted siblings, proven non-interleaving); Yjs/YATA and RGA = engineered, forward-safe, backward-interleaving; dense-ID = interleaving-prone; Eg-walker = persistence/memory architecture on top of any of these.

### Cited Findings
- **RGA / Causal Trees** — [V via Fugue/Eg-walker; original not read]: element has a left origin (and timestamp/s4vector); concurrent inserts with the same left origin are placed in descending s4vector order (App. A.1.8); tombstones kept; forward non-interleaving proven (OpSets), backward interleaves (Table 1, A.1.8: A types "b" then prepends "a" while B inserts "x" ⇒ "axb"); strong list specification satisfied by an RGA variant (Attiya et al.); mechanized SEC proof in Isabelle (Gomes 2017, [A]). Metadata cost O(D lg k) [S]. — [Fugue App. A.1.8](https://arxiv.org/abs/2305.00583), [AFP CRDT](https://www.isa-afp.org/entries/CRDT.html)
- **YATA / Yjs** — [V via Fugue; original not read]: items with left and right origins in a linked list; forward interleaving proven absent ("in-progress paper"), backward interleaving possible with multiple replica IDs (A.1.9, Yjs 13.6.8); Yjs persists a state (drops deleted content); on the sequential 260k-op trace: 160 kB saved, 3.3 MB heap, 39k ops/s (Fugue Tables 2–3); convergence mechanized in Lean 4 (lean-yjs [A]); YATA's published algorithm had a mistake [A]. — [Fugue](https://arxiv.org/abs/2305.00583), [lean-yjs](https://reservoir.lean-lang.org/@iasakura/lean-yjs)
- **Fugue / FugueMax** — see Q1; optimized implementations compress sequential nodes into "waypoint" objects and Protocol Buffers; 1,132 lines (optimized TS, Collabs v0.6.1), 298/435 lines (Simple variants). Persisted: CRDT state (tree incl. tombstones). — [Fugue §6](https://arxiv.org/abs/2305.00583)
- **Eg-walker** — see Q2: persisted = event graph + optional text; ordering delegated to an internal list CRDT (Yjs variant); O((k+m)log(k+m)) merge; history can be dropped only if no future concurrent event is possible. — [Eg-walker](https://arxiv.org/pdf/2409.14252)
- **Logoot / LSEQ / Treedoc** — [V via Fugue only]: dense/path identifiers sorted lexicographically; interleaving ● ● ● in Table 1 (A.1.5, A.1.7 examples). — [Fugue Table 1](https://arxiv.org/abs/2305.00583)
- **WOOT** — [V via Fugue Table 1]: forward interleaving ●, backward ○○ (A.1.6); SEC mechanized in Isabelle (AFP 2020 [A]). — [AFP WOOT](https://www.isa-afp.org/entries/WOOT_Strong_Eventual_Consistency.html)
- **ESBT (2026)** — see Q5 [A].
- **Pure op-based CRDTs** — Eg-walker §5 positions itself as a pure op-based list CRDT; Baquero et al. [A] provide causal-stability-driven PO-Log compaction in general (not shown for sequences). — [Eg-walker §5](https://arxiv.org/pdf/2409.14252), [arXiv:1710.04469](https://arxiv.org/abs/1710.04469)

### Inferences
- [I] "Choose between Fugue and Eg-walker" is a false dichotomy: use Eg-walker-style persistence (log of original ops) + Fugue/FugueMax ordering for the internal state. Evidence: Eg-walker §3.3 allows any list CRDT; Fugue Thm 9/10 provide the strongest ordering guarantee.
- [I] Yjs is a weaker ordering choice than FugueMax for R2 (backward interleaving, proof of forward only unpublished) but has the only Lean 4 convergence proof I found.

### Gaps
- Original-paper details (RGA 2011, YATA 2016, Logoot 2009, LSEQ 2013, Treedoc 2009) not read; asymptotic complexities for these only available via Attiya digest [S].
- Peritext/rich-text anchors, movable trees out of scope for this note.

---

## Q7. Is OT unsuitable for serverless P2P (no central sequencer)?

### Takeaway
As a blanket claim it is refuted: P2P-capable OT algorithms exist (adOPTed, SOCT2, GOT, TTF) and Eg-walker is itself an OT/CRDT hybrid that runs without a server. But server-sequenced OT (Jupiter, ShareDB) is restricted to a single main branch, general-DAG OT costs ≥O(n²), and the P2P OT algorithms in Fugue's survey interleave and have a record of convergence bugs — so "unsuitable in practice as a foundation" is supported.

### Cited Findings
- [V] "Although all existing CRDTs and a few OT algorithms can be used peer-to-peer, most of them have poor performance compared to the centralised OT commonly used in production software." — [Eg-walker §1](https://arxiv.org/pdf/2409.14252)
- [V] "server-based OT corresponds to event graphs with one main branch representing the server's view; all other branches may merge to and from the main branch, but not with each other"; some OT algorithms handle only restricted graphs. Authors excluded Jupiter and ShareDB from benchmarks because they do not support the branching/merging patterns; they implemented TTF instead. — [Eg-walker §3.1, §4.2](https://arxiv.org/pdf/2409.14252)
- [V] OT merge cost ≥ O(n²) for n ops per side; some algorithms cubic or worse; measured 61.1 min (A2), 6.3 s (A1), 6.8 GiB peak on A2 (TTF-based reference OT). — [Eg-walker §1, §4.3–4.4](https://arxiv.org/pdf/2409.14252)
- [V] "Following bugs in several OT algorithms, which failed to converge in some situations [17,18], CRDTs were developed as an alternative"; OT algorithms in Table 1 all show forward interleaving (adOPTed, Jupiter, GOT, SOCT2, TTF: ●), GOT additionally "reorders characters" (A.2); "affects both CRDTs and Operational Transformation". — [Fugue §3, Table 1, App. A.1–A.2](https://arxiv.org/abs/2305.00583)
- [A] Gomes et al. abstract: many published replication algorithms were later found incorrect, including some with mechanised proofs. — [arXiv 1707.01747](https://arxiv.org/abs/1707.01747)
- [V] Eg-walker is described as "also an operational transformation algorithm" that replaces the transformation-function/control-algorithm architecture with internal CRDT state. — [Eg-walker §5](https://arxiv.org/pdf/2409.14252)
- [V] Fugue's closing remark: whether maximally non-interleaving OT algorithms exist is open future work. — [Fugue §7](https://arxiv.org/abs/2305.00583)

### Inferences
- [I] For Deve-Notebook: server-first deployment could use Jupiter-style OT, but R7 (symmetric LAN P2P), R4 (branches) and R1 (log of original ops with parents) all require general-DAG merging; the viable "OT-like" option is Eg-walker, not classic OT.
- [I] Sun et al. 2020 (CSCW, "Real differences between OT and CRDT") is cited by Eg-walker as a source for OT complexity (ref [57]); I did not read it and cannot report its counter-arguments for OT.

### Gaps
- No primary statement from Kleppmann that "OT requires a central server" was found; the Kleppmann claim must be rephrased as above.
- Sun et al. 2020 not read.

---

### Source list (all accessed 2026-11-18)
- Gentle & Kleppmann, Eg-walker: https://arxiv.org/abs/2409.14252 (PDF read)
- Weidner & Kleppmann, Fugue: https://arxiv.org/abs/2305.00583 (v3, 21 Oct 2025, PDF read)
- Gomes et al. OOPSLA 2017: https://arxiv.org/abs/1707.01747 ; AFP: https://www.isa-afp.org/entries/CRDT.html
- Karayel & Gonzàlez WOOT SEC: https://www.isa-afp.org/entries/WOOT_Strong_Eventual_Consistency.html
- lean-yjs: https://reservoir.lean-lang.org/@iasakura/lean-yjs ; https://raw.githubusercontent.com/iasakura/lean-yjs/main/README.md
- Crdtlib / Composing CRDTs: https://www.citedrive.com/en/discovery/composing-crdts-convergent-by-construction/
- ESBT: https://arxiv.org/abs/2607.28101
- Baquero et al. pure op-based: https://arxiv.org/abs/1710.04469
- Attiya et al. (digest only): https://www.microsoft.com/en-us/research/publication/specification-and-space-complexity-of-collaborative-text-editing/
- diamond-types: https://github.com/josephg/diamond-types
- Loro (snippets only): https://loro.dev/docs/advanced/event_graph_walker , https://loro.dev/blog/v1.0
- Almeida, Approaches to CRDTs: https://arxiv.org/pdf/2310.18220
