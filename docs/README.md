# Reading Deve-Notebook

Start with [the architecture](architecture.md) for the product and its invariants.
Use [the roadmap](roadmap.md) for phase boundaries and [the work index](work/README.md) for the next gate.
A phase can have code on a branch before it passes acceptance.

## Contract

| Question | Read |
|---|---|
| Which decisions apply? | [ADR index](adr/README.md), from 0016. Check status and scope. 0027 is a proposal. |
| Which bytes and rules are frozen? | [Op v1](adr/0025-op-v1.md) and the specs it names. |
| What does a host persist, accept or send? | [Core overview](design/core.md) (draft), [store](work/2-s1.md), [commands](work/2-s2.md), [wire](work/2-p6-wire.md). |
| How do I take history out or restore a ledger? | [Ledger export v1](design/export.md), [offline commands and restore](guide/cli.md#export-backup-and-restore). |
| Who shares or deletes what? | [Peer sync](work/5-sync.md), [authority](work/5-sync-authority.md), [sync design](design/sync.md), [local deletion](adr/0028-deleting-old-history.md). |
| Which process serves a repository? | [ADR 0029](adr/0029-one-process-per-device.md) sets the target. Phase 2 is judged with one host per repository (D171). |
| How do I check a flow? | [Acceptance](acceptance/README.md) and [the matrix](acceptance/flows.toml). Run gates as in [AGENTS](../AGENTS.md). |

## Plan and evidence

For projection, agents, clients and deployment, start with the [open items](work/README.md#open).
For usage see the [CLI](guide/cli.md), [host](guide/host.md) and [agent](guide/agents.md) guides.

Reviews, studies and measurements in [research](research/README.md) describe particular revisions.
Use the [decision log](research/2026-11-18-decision-log.md) to trace a D number or resolve a conflict.
The latest owner decision on the point governs. A proposal alone changes nothing.

ADRs 0001–0015 and the old reports describe `legacy/v0`.
Treat `plan/`, `features/`, `acceptance-cases/`, `registry/` and the old reference material as inventories of behaviour.
The [exit mapping](work/2-p8.md) tracks coverage and retirement.
