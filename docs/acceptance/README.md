# Acceptance matrix

`flows.toml` is the source of flow-to-verification bindings. Each row describes one
observable promise at one surface, from starting state through action to result.
For persistent effects, check the result after reopening, reconnecting or
reading independently. Keep one row per independently observable obligation and
tag it with every applicable gate. The work item owns the specification,
runnable commands and negative controls.

## Schema

The top-level `due` array declares the accepted work-item IDs. Every
`[[flows]]` entry uses the following fields.

| Field | Meaning |
| --- | --- |
| `id` | Stable, unique identifier matching `[a-z0-9_]+`. Keep it when a test is renamed. |
| `outcome` | One sentence with an observable result. |
| `surface` | `library`, `engine`, `ipc`, `cli`, `mcp`, `ws`, `desktop`, `browser`, `android`, `ios`, or `external`. |
| `audience` | `agent`, `human`, or `both`. |
| `phase` | Roadmap phase `1a`, `1b`, `2`, `3`, `4`, `5`, `5b`, `6a`, `6b`, `7`, `8`, or `9`. |
| `due` | Work item from the top-level list. |
| `spec` | Repository-relative path, optionally followed by `#` and the literal text of an ATX heading, including inline Markdown. Line numbers are forbidden. |
| `quote` | Verbatim excerpt from the clause. Required when the clause is not itself a heading. |
| `covers` | Gate, command or case keys, such as `A1`, `C8` or `history.list`. |
| `state` | `planned`, `required`, or `conditional`. |
| `condition` | Triggering decision, required for `conditional` rows. |
| `mode` | Required verification method from the ladder below. Changing it requires owner approval. |
| `mode_reason` | Required for `review` and `manual`, forbidden otherwise. Explain in one sentence why no higher level works. |
| `lane` | `pr` for routine checks, `linux+macos` for evidence on both OSes, `macos` for a Mac-specific check, or `external` for a dedicated run. A platform lane can also carry an external evidence contract. |
| `tests` | Exact nextest keys `{ binary = "package::target", test = "module::function" }`. Top-level tests use the function name alone. Every listed key is required when the binding applies. |
| `features` | Optional package-qualified Cargo features for the Rust binding, such as `["deve-ledger/store", "deve-ledger/testkit"]`. |
| `external` | An external evidence contract with an artifact path pattern in `artifact` and required artifact field names in `fields`. Braces mark runtime substitutions. The work item owns the workload and its thresholds. |
| `control` | Optional reference to the work item's negative control. |
| `legacy` | Optional legacy `requirement_id` or `case_id` values for clearly overlapping behavior. A reference only addresses the overlap described in the row. P8 records the dispositions of the legacy cases. |

Every list that appears must be non-empty and have distinct entries. A required
row takes either `tests` or `external`. A planned row omits `tests` and may
describe its future external evidence. A conditional row may describe either
binding and states the decision that activates it.

## Verification ladder (D64)

Choose the first feasible check. It must reject a prepared bad sample.

1. `automated` — A program asserts the outcome directly or checks an artifact.
2. `agent` — An agent operates the program. Use observable state first
   (accessibility tree, logs, files or processes), then program-captured
   screenshots. Two agents independently judge the same run's evidence.
   The owner resolves disagreements.
3. `review` — The program captures screenshots or, if needed, a recording.
   The owner judges the evidence.
4. `manual` — The owner operates the program and judges the outcome.

## Run results (batch 2)

The matrix stores no results. Lint rejects `status` and `passed`. Reports derive
only these five terms from run evidence.

| Result | Meaning |
| --- | --- |
| `RAN PASS` | The check ran and passed in this run. |
| `REUSED PASS` | The input fingerprint matches a previous success. Report its origin SHA. Phase exit requires a fresh run. |
| `NOT TESTED` | The outcome has not been verified. |
| `BLOCKED` | A prerequisite prevented verification. |
| `SKIPPED` | Give the reason. A skip never counts as a pass. |

For `review` and `manual`, only an explicit owner receipt can establish a pass.
Automated evidence alone cannot do so.

## Lint

```sh
cargo run --locked --manifest-path tools/acceptance/Cargo.toml -- lint
cargo run --locked --manifest-path tools/acceptance/Cargo.toml -- lint --json
```

The tool resolves spec and legacy references from the repository root. Use
`--matrix PATH` to read a different matrix. If the legacy TSV exists, lint
checks both ID columns. It reports schema findings together after TOML parsing succeeds.

Give each row a heading, a quote, or both. For a clause inside a section,
keep its heading and quote a distinctive phrase from the clause's own sentence
(usually 30–100 characters). Lint requires exactly one occurrence in the entire
file, preserving case, whitespace and markup. With a heading, the whole quote
must also fall inside its section, including subsections up to the next
heading of equal or higher rank. Edits above the clause can change its line
number without breaking the reference.

JSON has `well_formed`, `execution_checked` (always false in batch 1),
`counts` (planned, required and conditional, or null on error), and
`findings` (each with `code`, `location` and `message`). Lint exits with 0
for a well-formed matrix, 1 for findings and 2 for invalid command syntax.
Batch 2 adds compiled discovery and execution checks. Batch 3 adds CI and the
reverse check from spec clauses to rows.
