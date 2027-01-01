# Work by state

[Roadmap](../roadmap.md) for order and exit gates · [Document map](../README.md) for contracts.
“Done” below describes the work performed. Only the [matrix](../acceptance/flows.toml) records which groups are closed.

## Open

| Phase | Plan and remaining work | Specs and evidence |
|---|---|---|
| 2 | [Exit](2-p8.md) after the merge (D157) | [Phase plan and gate map](2.md). Use P8 for what still runs. |
| 3 | [Markdown folder](3.md) and [build steps](3-build.md) | [Names](3-names.md), [publication](3-publish.md), [intake](3-intake.md), [host](3-host.md), [rows](3-rows.md) |
| 4 | [Agents and review](4.md) | [MCP](4-mcp.md), [adoption gate](adoption.md), [rules 2 amendment](adoption-spec.md) and [proposed ADR 0030](../adr/0030-rules-version-2.md). D179 settled the amendment. With its [byte annex](adoption-store.md) it is reviewed. Two repairs of the annex come before the code. |
| 5 | [Server, sync and deployment](5.md) | [Sync](5-sync.md) and [authority](5-sync-authority.md) signed together (D153) |
| 5b | [Local deletion draft](5b-cut.md) | [ADR 0028](../adr/0028-deleting-old-history.md). Signed for implementation (D184). The signed text and its code are on `codex/local-deletion`. |
| 6a | [Shared libraries](6a.md) | [Editor](6a-editor.md), [renderer](6a-render.md), [client](6a-client.md) |
| 6b | [Desktop shell](6b.md) | [macOS platform](6b-platform.md). The shell spec governs if they differ. |

## Waits

- [Measurement plan](2-p6-9.md) for runs on demand (D157). The server prerequisites in P8 still apply.
- [One shared replica](2-one-replica.md) step 2 is parked (D110).
- [Remote mode gates](remote-mode-gates.md) belong to desktop and mobile. Apply [ADR 0024](../adr/0024-remote-client-mode.md) with D163.

## Done

- **1a** · [Kernel work](1a.md) and [algorithm semantics](1a-semantics.md). For frozen rules start at [ADR 0025](../adr/0025-op-v1.md).
- **1b** · [Plan](1b.md), [undo implementation](1b-b3.md), [validator implementation](1b-b5-impl.md) and [prototype](1b-b6.md). The [undo](1b-undo.md) and [encoding and validation](1b-b5.md) specs still apply.
- **2 implementation** · [Store](2-s1.md) and [commands](2-s2.md) are signed. The following items contain specs alongside their implementation records.
  - [Storage](2-p2a.md), [reachability](2-p2b.md), [replay](2-p2c.md), [crash tests](2-p2d.md), [settlement](2-p2e.md).
  - [Keys](2-p4.md), [identity](2-p4b.md), [engine](2-p5.md), [damage](2-damaged-store.md).
  - [Host](2-p6.md), [wire](2-p6-wire.md), [CLI](2-p7.md). Evidence includes [negative controls](2-p6-rows.md) and [measurements](2-p6-9-results.md).

The [compaction draft](1b-compaction.md), [tables](1b-compaction-tables.md) and [epochs study](epochs-v2.md) are historical designs. Phase 5b follows ADR 0028.
