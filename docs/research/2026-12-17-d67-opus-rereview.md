> Historical record. For current scope and status see [README.md](../README.md).

> Record. Narrow re-review of D67's fixes (`b315104e9`, Codex; the binding commit, Claude) by a fresh Opus subagent. PASS, no blocker. Its SHOULD_FIX 1 (a row for the multi-level walk) is `engine_tree_resolve_path`, and SHOULD_FIX 2 (a dangling reference) is fixed, both in `65c8df635` (the row approved in advance by the orchestrating session). Local paths are shortened.

**Verdict: PASS.** There is no blocker. There are two SHOULD_FIX findings, both on the binding and docs side. The code change and the new tests do what the earlier findings asked for.

## Evidence
The acceptance ledger has passing records for `engine_tree_list` and `engine_checkout_tree`, recorded at `1931f1d80` with `dirty=false`. The two junit reports under `target/nextest/acceptance-58528-…` and `target/nextest/acceptance-58838-…` list all six bound test keys, with no `<failure>` or `<skipped>`. Because of that I ran no build and no test. I also could not run mutants (read-only), so every kill claim below is argued, not executed.

## The `??` change
It behaves exactly as before.

- **Store error inside the closure:** `tree_node` or `kind` turns it into `ReadError::Store` through `From`. The second `?` passes it on, and `with_cut` (`read.rs:270-277`) maps `ReadError::Store(e)` back to `Err(e)` inside `at_cut`, so the shared stop still fires.
- **Store error from `Views::read` itself:** the first `?` turns it into `ReadError::Store`, with the same result.
- **Any other `ReadError`** (PathNotFound, PathNotADirectory, AmbiguousPath): it becomes `Ok(Err(..))` in `at_cut`, so it sets no stop.
- **Cache insert after `extract`:** unchanged, since `T` was already opaque to `Views::read`.

The `FnOnce(&TreeView) -> T` signature is simpler and decouples `cache.rs` from `ReadError`. The cost is two `Ok::<_, ReadError>` turbofishes in `read.rs`; I see no allocation change.

## Mutant analysis
- **`more` set only on replacement (`read.rs:~405`):** at limit 1 with r keys left, a page has no replacement with probability about 1/r, and then the mutant returns `next = None` where a next page is due. The chance that every page has a replacement is about 1/n per case, n being 16 to 26 children. Over 6 cases and limits 1, 2 and 3 the mutant is all but certainly killed, and IDs are hashes of seed-varied intents, so the ID order really is random. The seed is fixed (`0xd67`), so this is NEEDS_VERIFICATION in the narrow sense: it has not been executed against that seed.
- **Other `tree.list` mutants, all killed:**
  - `<=` instead of `<` in the cursor filter (cursor item comes back twice).
  - Cursor compared by name only (skips equal names; duplicates are dense, 7 names over 16 to 26 children).
  - Cursor compared by ID only.
  - `keys.len() <= limit` (one item too many).
  - `next` set on an exactly full last page (the `children.len()` limit and `views_tree_snapshot_and_checkout_by_id` at limit 1).
  - `BinaryHeap::with_capacity(limit)` (the `ALL = NonZeroUsize::MAX` limit).
  - Min-heap instead of max-heap.
  - Parent filter dropped (the directory node itself would be listed).
  - `key < *largest` versus `<=` is an equivalent mutant, because the `(name, id)` keys are unique.
- **Name ordering:** byte order versus char order is an equivalent mutant, because UTF-8 byte order equals scalar-value order. The name set does catch Unicode normalisation (`é` vs `e\u{301}`), case-insensitive order (`Z` vs `a`), length-first order (`é` vs `e\u{301}` again) and prefixes (`a` vs `aa`).
- **The oracle is independent of the code under test.** IDs come from `NodeId(op.id.0)` in the fixture, names and kinds come from the fixture, and the sort is `(as_bytes, id)`.
- **Resolve mutants:**
  - Only `node_kind` updated: `["dir","child"]` returns PathNotFound, so it is killed.
  - Only `parent` updated: the kind comes back as Dir, and `["dir","child","other"]` gives PathNotFound, so it is killed.
  - Name filter dropped: ambiguous result, so it is killed.
  - **Parent filter dropped:** not killed by the new test, because every name it uses is unique across the tree. It is killed only by `views_tree_resolve_errors_and_trash` (`["gone"]` from ROOT), which no row binds. See SHOULD_FIX 1.

## Findings

**SHOULD_FIX 1: tree.resolve's ordinary walk has no row** (`docs/acceptance/flows.toml:967-987` and `:206-221`)
- **Problem:** `views_tree_resolve_and_list_directory_children` is bound only to `engine_tree_list`, whose outcome is about list order. The only tree.resolve row is `engine_tree_resolve_ambiguity`. No row states the multi-component walk, PathNotFound, PathNotADirectory, InvalidPath or resolving from TRASH. `views_tree_resolve_errors_and_trash` was already unbound on main, but D67 rewrote `tree_resolve`, and the README asks for one row per observable obligation.
- **Scenario:** if the `engine_tree_list` binding is later trimmed, the walk mutants from finding (2) and the dropped-parent-filter mutant survive the matrix.
- **Repair:** add a required P5-5 row, e.g. `engine_tree_resolve_path`, anchored to the `tree.resolve` clause. Bind both `pages::views_tree_resolve_and_list_directory_children` and `pages::views_tree_resolve_errors_and_trash`. Keep the directory test on `engine_tree_list` as well, since it proves listing below a non-root parent. Closing P5-5 again may need the owner's say.

**SHOULD_FIX 2: dangling "(below)"** (`docs/work/2-p5.md:589`)
- **Problem:** the line reads "D67 (below) removes those clones…", but nothing below it in the file mentions D67; the later headings are only "Changes in r2…r5.1". D67 is recorded in `docs/research/2026-11-18-decision-log.md:45`.
- **Repair:** point to the decision log, e.g. "D67 (decision log) removes…".

**NICE_TO_HAVE**
- **Kind in listings** (`pages.rs` `assert_list_pages`): no list assertion includes a Dir child, so `Node.kind = Dir` is only checked by the export. `tree_node` is shared, so the risk is low. Listing ROOT in `views_tree_resolve_and_list_directory_children` would cover it.
- **Empty directory:** never listed. `assert_list_pages` makes zero calls for an empty child set, so it cannot catch a wrong `next` on an empty page.
- **Export page sizes:** the export runs only at limits 2 and 3, so an exactly full last page depends on the seed producing a node count divisible by 2 or 3. The existing limit-1 test already covers that case.
- **UTF-16 order:** not discriminated; that would need a BMP character at or above U+E000 next to `🦀`. Purely theoretical in Rust.

## Not covered
- No mutant was actually run; every kill above is argued.
- No test injects a store fault inside the tree closure, so the shared-stop path is proven by type reasoning only.
- I did not re-review `00660fc46`, `1faa9dd21` or `e4618465d` beyond the lines these fixes touch, nor the `919c3ebe7` merge.
- I did not check the matrix lint with `check` on the new bindings; the recorded passes suggest it is clean.
