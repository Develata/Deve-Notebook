# Architecture Decision Records (ADR)

This directory is the project's **decision history slice**: a time-ordered log of
significant architecture decisions. ADR 0001–0015 shaped the legacy implementation
(branch `legacy/v0`); ADR 0016 onward govern the rebuild described in
`docs/architecture.md` and `docs/roadmap.md`. An `Accepted` status below 0016 does not make the
legacy mechanism part of the rebuild: what carries over is what those two
documents say.

## Numbering & naming

- Files are `NNNN-kebab-case-title.md`, `NNNN` a zero-padded sequential id starting at `0001`.
- Ids are never reused; a reversed decision is recorded as a new ADR that marks the old one `Superseded`.

## Status values

`Proposed` · `Accepted` · `Superseded by NNNN` · `Deprecated`

## Template

```markdown
# NNNN. <decision title>

- Status: <Proposed | Accepted | Superseded by NNNN | Deprecated>
- Date: <YYYY-MM-DD>

## Context
<forces, constraints, alternatives considered>

## Decision
<what was chosen and the core rationale>

## Consequences
<resulting trade-offs, follow-ups, what this commits us to>

## References
<plain paths to the documents this decision shaped or relies on>
```

## Role

- Keep the accepted rule, its reasons and rejected alternatives together. Fold amendments into the affected rule and cite the decision (D172). A reversal gets a new ADR. Git retains older wording.
- The legacy `plan_ref` / registry / baseline machinery that tied code to `docs/plan/` anchors was retired with the legacy code (decision D19).

## Index

| ADR | Title | Status |
|---|---|---|
| [0001](./0001-leptos-over-yew.md) | Leptos over Yew for the frontend | Superseded by 0016 |
| [0002](./0002-redb-over-sled.md) | redb over sled for embedded storage | Accepted |
| [0003](./0003-self-i18n-over-fluent.md) | Self-built i18n facade over Fluent | Accepted; superseded by 0023 for the rebuild |
| [0004](./0004-tauri-v2-as-native-target.md) | Tauri v2 as the native packaging target | Superseded by 0020 |
| [0005](./0005-uuid-first-not-path-first.md) | UUID-first identity, not path-first | Accepted |
| [0006](./0006-native-linux-gtk3-first-tag-route.md) | Native Linux GTK3 first-tag route | Superseded by 0020 |
| [0007](./0007-projection-backup-first-tag-route.md) | Projection Backup first-tag route | Superseded by 0011 |
| [0008](./0008-s3-compatible-remote-projection-credential-binding.md) | S3-compatible Remote Projection credential binding | Superseded by 0016 |
| [0009](./0009-first-public-websocket-protocol-epoch.md) | First public WebSocket protocol epoch | Superseded by 0014 |
| [0010](./0010-sealed-pre-tag-release-candidate.md) | Sealed pre-tag release candidate promotion | Accepted |
| [0011](./0011-immutable-ledger-first-remote-import.md) | Immutable ledger-first Remote Import | Superseded by 0016 |
| [0012](./0012-repo-local-redb-projection-fault-store.md) | Repo-local Redb Projection Fault store | Superseded by 0016 |
| [0013](./0013-immutable-repo-id-host-local-alias.md) | Immutable RepoId and host-local repo alias | Accepted in part (D117): the ID never changes, the display name is local to the machine |
| [0014](./0014-ownership-aware-local-repo-removal.md) | Ownership-aware local repository removal | Deprecated (D117): void |
| [0015](./0015-typed-idempotent-document-create.md) | Typed idempotent Document Create | Accepted |
| [0016](./0016-rebuild-on-a-new-core.md) | Rebuild on a new core; replace the legacy implementation | Accepted |
| [0017](./0017-signed-op-dag-ledger-with-published-crdts.md) | Signed op-DAG ledger with published CRDT algorithms | Accepted |
| [0018](./0018-agents-as-first-class-actors.md) | Agents as first-class actors | Accepted |
| [0019](./0019-peer-symmetric-sync-and-sealed-compaction.md) | Peer-symmetric sync, sealed compaction epochs, cold archive | Accepted; the parts on epochs and the archive superseded by 0028 |
| [0020](./0020-self-drawn-native-clients.md) | Self-drawn native clients, RaTeX, all-Rust Android target | Accepted; supersedes 0004, 0006 |
| [0021](./0021-live-render-editor-mode.md) | Live rendering (WYSIWYG) as the default editor mode | Accepted |
| [0022](./0022-projection-dialect-and-byte-fidelity.md) | Projection dialect: standard Markdown, byte-faithful files | Accepted |
| [0023](./0023-localization-and-platform-conventions.md) | Localization catalog and platform conventions | Accepted; supersedes 0003 for the rebuild |
| [0024](./0024-remote-client-mode.md) | Remote client mode for native apps | Accepted |
| [0025](./0025-op-v1.md) | Op v1: rules version 1, frozen | Accepted (D42) |
| [0026](./0026-embeddable-editor-and-renderer.md) | An independent project with an embeddable editor and renderer | Accepted (D57) |
| [0027](./0027-embedding-the-whole-notebook.md) | Another application can embed the whole notebook | Proposed |
| [0028](./0028-deleting-old-history.md) | A device deletes a document's old history from itself | Accepted (D162, D164, D166, D167, D168) |
| [0029](./0029-one-process-per-device.md) | One process on a device serves all its repositories | Accepted (D171, D173), built in 5-5h |
| [0030](./0030-rules-version-2.md) | Rules 2 for partial adoption, whole undo and fixed forks | Proposed |
