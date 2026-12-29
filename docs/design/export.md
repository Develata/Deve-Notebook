# Ledger export v1

`deve export` writes UTF-8 JSON Lines. Each object ends with LF, including the last. Member order is immaterial. Accept a file only after exit 0 and exactly the declared number of records. The first line has this shape.

```json
{"format":"deve-export","version":1,"repo":"<64 hex digits>","per_dag":"0","ordered":"6","unadmitted":"1"}
```

The three decimal counts give the lengths of consecutive sections. Each retained operation occurs once, in its state at one committed read.

1. `per_dag` older admissions, grouped by repository, tree, then document ID in byte order. Within a group, `seq` gives local admission order from zero.
2. `ordered` admissions in exact local order across all DAGs, including within a commit. This is the whole admitted history when `per_dag` is zero. [S1 sections 3–4](../work/2-s1.md) stores only a bounded suffix across DAGs. Eviction, an abbreviated commit or a rebuild can erase earlier interleaving. The first section makes no cross-DAG ordering claim.
3. `unadmitted` retained frames by ID. They have no admission position. Copies refused before storage and subsequent duplicates have no line.

## One operation

IDs, keys, signatures and bytes are lowercase hex. Unsigned 64-bit quantities are decimal strings. Other integers are JSON numbers. Optional fields use `null`. Text is ordinary JSON text, including newlines escaped inside strings.

- `id` and `frame` identify the first kept copy. `signature` repeats its final 64 bytes.
- The signed fields are `rules`, `repo`, `target` (`repository`, `tree` or document ID), `branch`, `signer`, `author`, `grant` (ID or null), `intent`, `parents` and `auth_deps` (ID arrays), and `payload`.
- Local fields are `seq` (null before admission), `state` (`admitted`, `parked`, `held` or `rejected`), `reason` (null for admitted, otherwise the ledger reason) and `received_ms`. This optional Unix time in milliseconds is untrusted and can be inherited from a peer. It determines no order.

| `payload.kind` | Remaining members |
|---|---|
| `insert`, `delete` | `pos` and respectively `text` or `len`. Offsets start at zero and count Unicode scalars. |
| `move` | `child` (`new_doc`, `new_dir` or existing node ID), `new_parent`, `name`. A new node takes this op's ID. |
| `undo`, `revert` | `target` with `author` and `intent`, or `targets` with the control IDs, respectively. |
| `anchor` | `name`, `message`, `frontier` (IDs). |
| `grant` | `grantee`, `authors` (objects with `actor`, `kind` and `label`), `main`, `proposals` (`any`, `none` or branch IDs), `caps` (bit mask), `lease_term`, `enrolment`, `label`. Actor kinds are `person`, `agent`, `external_editor`, `plugin` and `peer`. |
| `revocation` | `grant`, `reason` (`revoked` or `lease_expired`). |

## Checking a record

Decode `frame` as a four-byte big-endian body length, exactly that many body bytes and the signature. Compare `id` with SHA-256 of `deve-notebook.op-id`, a zero byte and the body. Check Ed25519 over `deve-notebook.op-sig`, a zero byte and the body using `signer`. Decode and compare every signed field under [Op v1](../work/1b-b5.md) and check the trusted repository pin. Signatures cover neither the local fields nor completeness or freshness. Keep a [backup](../guide/cli.md#export-backup-and-restore) for restoration.
