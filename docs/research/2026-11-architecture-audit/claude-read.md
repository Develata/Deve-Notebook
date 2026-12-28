# Claude independent read (draft, before seeing Codex)

> Historical record. For current scope and status see [README.md](../../README.md).

Measured (verified):
- Rust ~324k lines / 2455 .rs files; ~110k in test files; 578 files <60 lines; 344 `foo.rs + foo/` pairs; 1968 files carry `//! plan_ref`.
- core 88k (ledger 30k, of which ledger/manager 22k; sync 12k; remote_import 10k; git_bridge 5.7k; source_control 5k; plugin 4.8k; protocol 4.6k; native_adapter 3.4k)
- cli 106k (server/handlers 22k, server/tests 17k, server/runtime 14k, ws 6k, ai_chat 3k, p2p 2.3k, agent_bridge 1.4k; remote_projection_transport 6k)
- web 89k (components 37k, hooks 22k of which use_core 21k, runtime 7.5k, i18n 6.5k)
- desktop 8k, mobile 9k, baseline 25k (~60+ subcommands), scripts 187, workflows 4.3k YAML (native-target-host 1.4k), docs ~630 files (plan 11.7k lines, report 10.6k, features 7.9k, acceptance 5.7k), ~50 AGENTS.md.
- Commits: 3752 in Jan–Aug 2026; last 600 dominated by fix(web) 83 / fix(release) 48 / fix(android) 19 / fix(ci) 13.
- Positioning (docs/plan/02_positioning.md §2): "personal deployment on a server, for own use only, personal wiki Markdown notes with LaTeX".
- RepoManager: 53 `impl RepoManager` blocks across 52 files, ~362 pub fns (god object split by file, not responsibility).
- AppState (apps/cli/src/server/state.rs:79): fields `#[cfg(not(test))]`, test accessors keyed by `self as *const Self as usize` into global OnceLock<Mutex<HashMap>>; 42 cfg(test) toggles in that file. Prod and test compile different struct shapes.
- deve_web wasm compile graph includes rhai, argon2, aes-gcm, config, dotenvy, ignore, walkdir, ropey, similar+dissimilar (352 crates vs cli 359): no protocol/types crate split.
- Dup deps: similar+dissimilar; notify-debouncer-full+mini; toml 0.5 + config(toml 1.x); getrandom 0.2+0.3.

Hypotheses (inferred):
1. Scope mismatch is the root cause: single-user wiki vs P2P multi-peer replication, shadow DBs, remote import sessions, S3 remote projection, git bridge, native Tauri shells (+Android/iOS CI), Rhai plugins, AI chat, agent bridge.
2. Inverted authority for the use case: Ledger authority + Markdown projection forces watcher/pending_fs_ops/stage/commit/repair/locator/mount-state machinery. Files-as-truth + history is the main alternative. Owner decision.
3. Concept explosion in terminology (pending overlay / pending_fs_ops / confirmed ledger changes / commit anchor / shadow / import session-candidate-receipt / locator / alias / mount state / health / writer gate / scope nonce / generation).
4. Fragmentation from 250/500-line rule + plan_ref coupling; `_runtime/_support/_helpers` suffix inflation.
5. Governance machinery > product: release hardening for a never-released product.
6. Essential product estimate: auth + tree + editor(KaTeX/Mermaid) + history + backup/multi-device ≈ 15–25% of current code.

Direction: decide product core first; delete/freeze non-core subsystems (cheap, big win); then split protocol crate and re-architect core around a smaller model; replace governance with a thin version.
