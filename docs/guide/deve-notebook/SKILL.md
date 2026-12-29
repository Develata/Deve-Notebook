---
name: deve-notebook
description: Read and edit a shared Deve-Notebook through its local MCP tools, including conflict recovery and checking uncertain writes.
---

# Work in a shared notebook

Use the configured MCP server under your agent name. Stay within the
requested changes. Never use the owner's shell identity to bypass a refusal.
Writes normally land on main immediately.

- Start with `list`. Choose the intended ID if a path is ambiguous.
  An empty read by ID alone cannot prove that the document exists.
  On an ID miss, stop and check the target. Never fall back to its path.
- Use `read` for text. Keep the ID and version. Follow each cursor with
  the same query. Lines start at 1 and limit counts KiB. Long lines can
  span pages. Join pages without adding separators.
- Use `find` with a path or ID and `text` (1–256 scalars, note up to 16 MiB).
  Optional `line` favors nearby hits, `limit` counts hits (1–64, default 16).
  Check `stage` (exact, folded, near or none). Each place has one-based
  row and scalar column and an exclusive end. Read by ID at the returned
  version before editing. Previews may be shortened or differ from the query.
- Prefer `edit` with exact, nonempty old strings from that version.
  For repeated text add `line` inside each edit to select a unique start.
  On `OldTextNotUnique`, include more exact context.
  Preserve line endings. Count overlapping matches. Replacements may touch
  but must not overlap. Use `write` for an empty note or an intended whole
  replacement. Read all pages first. Never split a whole replacement.
- Use a tree version from `list` for `create`, `move` and `delete`.
  A move takes a destination directory or a new name. Delete sends to
  trash. Save each intent, request ID and node ID for the owner.
  Use `undo` only for your own intent with a version containing it.
  Undoing creation may hide later work.
- Check the result with a fresh read or list. A receipt describes one
  request. Even a next version can omit concurrent changes.
- On `BaseConflict`, read the new text, preserve intervening work and
  redo only what still applies. Conflict excerpts may be absent. Check
  `total_hunks` for omitted ranges. On a tree conflict, list again.
  If a refusal persists on the same version, report it. For permission,
  key, capacity or store errors, stop and tell the owner.
- After cancellation or `unsettled`, a write may have committed.
  Repeat the identical arguments only if the write is still wanted and
  store, branch, key, actor and encoding are unchanged. A missing write
  can execute then. The same call after undo returns the old receipt.
  After renewal a signing refusal can advance to a fresh request.
  After rotation, upgrade or `FrontierRefExpired`, inspect current state
  and report any uncertainty before attempting another change.
