# Review of the D57–D62 documentation revision

> Historical record. For current scope and status see [README.md](../../README.md).

- **Revision:** `d210fef35` applies D57–D60 and D62 to the architecture, the roadmap, ADRs 0016, 0020, 0021, 0024, the new ADR 0026, `docs/work/2.md` and `docs/work/remote-mode-gates.md`.
- **r1:** `codex-reviewer` (`gpt-6.2-astra`, high, read-only) on `d210fef35`: 2 blockers, 4 should-fixes, 1 nice-to-have ([r1-codex-review.md](r1-codex-review.md)). Claude checked each against the repository; all held. Fixed in `2ece811e5`.
- **r2:** narrow re-review of `2ece811e5` ([r2-codex-rereview.md](r2-codex-rereview.md)): 6 of 8 items resolved, 2 partly. One new blocker, which the r1 fix introduced: the iOS scoping sentence also pulled in the Android-only gates. Two should-fixes: the backup gate could pass with no rejected record to exclude; ADR 0026 extended five proofs, meant for one case, to every outside document. Fixed in `1e21e6f34`.
- **Stop (owner, 2026-12-17):** after the second blocker round the owner chose "不再审，就此定稿". The `1e21e6f34` fix and the next change had same-model checks only.
- **Owner addition (2026-12-17, "顺手补上"):** the Android backup gate's identical zero-sample gap, which predates this revision, is fixed the same way.
