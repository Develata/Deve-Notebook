# repo_file_operations.md - 文档结构写操作流

> P8 (D117): repo_file_operations.a: replaced, "Create a document or a directory" (ipc_reads.rs::a_directory_and_a_document_made_in_it_are_listed_by_another_connection); repo_file_operations.b: replaced, "Rename and move" (commands/tree_change/mod.rs::rename_keeps_doc_id_and_current_parent, ipc_flows.rs::a_move_from_a_stale_base_keeps_a_concurrent_rename); repo_file_operations.c: replaced, "Delete" (ipc_flows.rs::a_deleted_document_is_restored_by_id_into_another_directory); repo_file_operations.e: retired (R1), "A spectator cannot send any of them". Stays: repo_file_operations.d: "Copy a document" (Phase 6); repo_file_operations.f: "A broken Markdown folder stops them" (Phase 3).

## Metadata

- `Flow ID`: `flow.repo.file-operations`
- `Domain`: `repository`
- `Related Feature Chapters`: `docs/features/06_repository.md`, `docs/features/08_ui_design.md`
- `Related Acceptance Cases`: `REPO-FEAT-01`, `UI-DESK-003`, `STORE-012`, `STORE-013`

## Operations

### `op.repo.file-ops.open-surface`

- `Name`: `Open File Operation Surface`
- `Surface`: `search-box-or-sidebar`
- `Trigger`: SearchBox file command, Explorer context menu, or create action
- `Preconditions`: local repo scope is active
- `Immediate Result`: app prepares create / rename / copy / move / delete intent
- `Application Entry`: `apps/web/src/components/search_box/`, `apps/web/src/components/sidebar/`

### `op.repo.file-ops.type-path`

- `Name`: `Type File Operation Path`
- `Surface`: `search-input-or-dialog`
- `Trigger`: user types target path or confirms prefilled command
- `Preconditions`: operation surface is open
- `Immediate Result`: path draft is normalized and candidate action is built
- `Application Entry`: `apps/web/src/components/search_box/file_ops/`

### `op.repo.file-ops.submit-create`

- `Name`: `Submit CreateDoc`
- `Surface`: `search-box-or-explorer`
- `Trigger`: choose `CreateDoc` candidate or create control
- `Preconditions`: repo write gate allows local write and Projection Workspace identity is valid
- `Immediate Result`: sends `ClientMessage::CreateDoc`
- `Application Entry`: `apps/web/src/hooks/use_core/callbacks/doc/write/create.rs`

### `op.repo.file-ops.submit-path-op`

- `Name`: `Submit Rename Copy Move Delete`
- `Surface`: `search-box-or-explorer`
- `Trigger`: choose file op candidate or context-menu action
- `Preconditions`: repo write gate allows local write, Projection Workspace identity is valid, and target path is scoped
- `Immediate Result`: sends `RenameDoc`, `CopyDoc`, `MoveDoc`, or `DeleteDoc`
- `Application Entry`: `apps/web/src/hooks/use_core/callbacks/doc/write/path.rs`

### `op.repo.file-ops.receive-result`

- `Name`: `Receive File Operation Result`
- `Surface`: `explorer`
- `Trigger`: server applies document structure mutation
- `Preconditions`: request scope nonce matches current repo scope
- `Immediate Result`: tree / doc list projection refreshes
- `Application Entry`: `apps/cli/src/server/ws/route/docs.rs`

## Response Flow

1. User opens SearchBox file command or Explorer context menu.
2. App builds a create / rename / copy / move / delete action.
3. Write gate checks local repo, readonly state, and current scope nonce.
4. Web sends the corresponding document structure `ClientMessage`.
5. CLI routes through `route_docs` and applies the docs handler.
6. Ledger and tree projection update, then the client refreshes doc list state.

## Notes

- Rename is represented as the `MoveDoc` path operation in SearchBox prefill.
- Shared command-shell parsing, destination prefill, and action construction are modeled separately in `repo_file_op_shell_routing.md`.
- These operations mutate document structure, not document text content.
- Spectator / remote views must fail closed before sending structure writes.
- Broken Projection Locator or `.notegit` identity marker state must keep the repo out of writable file operations until repair succeeds.
