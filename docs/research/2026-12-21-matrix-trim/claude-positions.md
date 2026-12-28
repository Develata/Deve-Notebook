# Matrix trim: Claude's position, written before reading Codex's report (2026-12-21)

> Historical record. For current scope and status see [acceptance/README.md](../../acceptance/README.md).

Facts I checked: 503 rows, 353 required, 281 of those `engine` (193) or `library` (88) with test bindings; 24 required `external` rows, of which 19 are commands and 5 bind tests; 42 `ipc` and 6 `cli` required; 109 `ipc` and 23 `cli` planned. 201 of 491 bound tests are named by more than one row. All 503 rows cite `docs/work/`. About 30 % of commits since 2026-12-17 touch the matrix or its tool. The joint record of 2026-12-17 asked for "a small number" of existing library tests.

1. **Remove most `engine` and `library` rows.** The workspace tests run them anyway. Exceptions: a row that is the only guard of a signed promise that no later `ipc` row states; the crash and recovery rows; A1–A6 at the engine where the ipc row is still planned (remove when the ipc row turns required).
2. **Keep `ipc`, `cli`, `external` evidence, build-boundary commands.** Collapse the self-tests of the product-features script into one row or into the tool's own tests.
3. **Keep:** `id`, `outcome`, `surface`, `due`, `state`, `tests`/`external`, `covers` for the gates, `heavy`, `features`. **Drop or make optional:** `quote`, `audience`, `phase` (follows from `due`), `mode` where automated. `spec`: keep a document link, not a heading match. Unsure: `control`.
4. **Obligations:** the lists from `Method`, `Push`, `Code` have value: they show a method with no end-to-end row. An exhaustive Rust `match` proves that a case is listed, not that a test runs it. Keep them reading `code.rs`; I am unsure about the ones reading Markdown tables.
5. **Execution proof stays:** nextest list plus JUnit.
6. **Reuse:** with 60 to 180 rows, mostly ipc, it may no longer pay. The heavy ipc rows (16 MiB, 1,024 connections, the 10 minute idle exit) argue for keeping some reuse. Unsure; wants run times.
7. **CI:** one job builds once, runs nextest over the workspace, and compares the JUnit file with the required bindings. No second run.
8. **When:** after P6 closes, before P7 writes its 23 cli rows, so P7 writes them in the new form.

Would change my mind: a real defect that an engine or library row caught and the workspace tests did not.
