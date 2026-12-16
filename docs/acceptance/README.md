# Acceptance matrix

`flows.toml` is the source of flow-to-verification bindings. Each row describes one
observable promise at one surface, from starting state through action to result.
For persistent effects, check the result after reopening, reconnecting or
reading independently. Keep one row per independently observable obligation and
tag it with every applicable gate. The work item owns the specification,
runnable commands and negative controls.

## Schema

The top-level `due` array declares the accepted work-item IDs. List completed
items in `closed`, a required subset of `due` that can be empty. Closing an
item makes any remaining or reintroduced `planned` gate for it a lint error. Every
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
| `kind` | `gate` (default) or `observation`. An observation reports the result without imposing a pass threshold or blocking closure. |
| `state` | `planned`, `required`, or `conditional`. |
| `condition` | Triggering decision, required only for `conditional` rows and forbidden otherwise. |
| `mode` | Required verification method from the ladder below. Changing it requires owner approval. |
| `mode_reason` | Required for `review` and `manual`, forbidden otherwise. Explain in one sentence why no higher level works. |
| `lane` | `pr` for routine checks, `linux+macos` for evidence on both OSes, `macos` for a Mac-specific check, or `external` for a dedicated run. A platform lane can also carry an external evidence contract. |
| `tests` | Exact nextest keys `{ binary = "package::target", test = "module::function" }`. Top-level tests use the function name alone. Every listed key is required when the binding applies. |
| `features` | Optional package-qualified Cargo features for the Rust binding, such as `["deve-ledger/store", "deve-ledger/testkit"]`. |
| `inputs` | Optional repository-relative paths to additional files read by the tests. Include every out-of-package file detected in the bound package. |
| `external` | An external evidence contract with an artifact path pattern in `artifact` and required artifact field names in `fields`. Braces mark runtime substitutions. The work item owns the workload and its thresholds. |
| `control` | Optional `{ spec = "...", quote = "..." }` pointing to a negative control listed in a governing work item. The row’s anchor rules apply. |
| `legacy` | Optional legacy `requirement_id` or `case_id` values for clearly overlapping behavior. A reference only addresses the overlap described in the row. P8 records the dispositions of the legacy cases. |

Lists must have distinct entries and, except for `closed`, be non-empty. A required
row takes either `tests` or `external`. A planned row omits `tests` and may
describe its future external evidence. A conditional row may describe either
binding and states the decision that activates it. Only automated rows outside
the external lane may bind tests. Features require a test binding.

External artifact paths are relative, use forward slashes and allow only
`{source_sha}` and `{os}` substitutions. Empty, `.` and `..` components are
invalid. Every contract requires `source_sha`, `toolchain` and `os`. Gates also
require `verdict`. Agent evidence names two independent reviewers and their
individual decisions in `reviewer_1`, `verdict_1`, `reviewer_2` and `verdict_2`.
The gate verdict records the final decision. Use the binary SHA-256 as
`binary_identity` for measured builds. P6 measurements include `inputs_sha256`,
`seed` and `workload`. A planned command check may give the literal invocation
in `external.command` and requires `command` in the artifact. Batch 2 validates
the contract only. It neither runs those commands nor verifies receipts.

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

A spec must name a Git-tracked file with the exact indexed spelling, outside
`.git` and without symlink redirection. Give each row a heading, a quote, or both. For a clause inside a section,
keep its heading and quote a distinctive phrase from the clause's own sentence
(usually 30–100 characters). Lint requires exactly one occurrence in the entire
file, preserving case, whitespace and markup. With a heading, the whole quote
must also fall inside its section, including subsections up to the next
heading of equal or higher rank. The target ATX heading must be unique.
Setext headings also end sections. Fenced code and `<pre>` blocks cannot
introduce headings. Reviewers check that the cited clause actually states the
promise or names the negative control. Lint checks the reference itself.

Lint JSON has `well_formed`, `execution_checked` (always false),
`counts` (planned, required and conditional, or null on error), and
`findings` (each with `code`, `location` and `message`). Lint exits with 0
for a well-formed matrix, 1 for findings and 2 for invalid command syntax.

Lint scans tracked Rust files throughout each bound package, including tests
outside the selected binary. It checks literal `include_str!` and
`include_bytes!` paths, `concat!` with `env!("CARGO_MANIFEST_DIR")` and
literal `.join(...)` chains from the manifest directory. Simple local string
bindings are recognized. This is a lexical check. Declare dynamic reads,
generated paths and other macro expansions explicitly. Paths must stay inside
the repository and point to files.

## Check

Run in the checkout with Git, the pinned Rust toolchain and **cargo-nextest
0.9.151**. The standalone tool uses serde and serde_json for typed Cargo and
nextest output and ledger records, quick-xml for JUnit and sha2 for digests.
These dependencies stay outside the product workspace.

```sh
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check --json --row store_resend
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check --lane pr
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check --no-reuse
```

Choose at most one of `--row ID` and `--lane LANE`. All rows in scope are
reported. The default includes `pr`, `linux+macos` on either named OS and
`macos` on a Mac. A result covers only the current OS. Other lanes, external
evidence, planned and conditional rows and outstanding human or agent
judgments are `NOT TESTED`. Exit 0 means no findings in scope. It gives no
credit for unverified rows. Unknown selections fail. JSON adds `rows` with
the kind, status, reason, invalid-record flag and origin commit on reuse.
`execution_checked` is true when at least one runnable row was selected and
every such row has an execution result or a valid reused result, including
an entirely reused run. An executed failure is a result. A blocked or skipped
job, or a selection with no runnable jobs, gives false. Rows reported only
for context (such as planned rows) are outside this calculation. Check the
row statuses and findings separately to determine success.

Every check of runnable rows lists compiled tests with `--locked --workspace`
and the union of their features, even on a cache hit. The binary ID must exist,
its short binary name must be unique and each named test must be listed and
enabled. A missing, renamed, ignored, compiled-out or ambiguous binding
blocks only rows using it, before any cache lookup. Each affected gate gets
a `discovery` finding with its full `binary::test` key. Nextest runs the remaining exact pairs once, without retries or
fail-fast. A fresh directory under Cargo's `target/nextest/acceptance-*/`
holds the configuration and `report.xml`. The report must be fresh, carry
the generated report name and nextest run UUID, and match the expected set
exactly, with no duplicates. Missing tools, build errors, identity mismatches,
unreadable storage or incomplete evidence block the run. A failed test gives
its rows `NOT TESTED` with a failure finding. A skipped test gives its rows
`SKIPPED` with a reason. Either exits 1 for a gate. An observation reports a row-local issue in its
reason without failing the command. Environment and evidence integrity checks
still apply to the run. Partial or failed runs publish no records.

## Reuse (D63 and D64)

The SHA-256 fingerprint covers the following inputs.

- Tracked files throughout each bound package and its transitive workspace
  dependencies. Locked Cargo metadata supplies the declared path edges for
  normal, dev and build dependencies, including optional edges.
- Root Cargo manifest, lockfile, toolchain file, tool sources and the tool's
  own Cargo manifest and lockfile, plus the row's declared files. Declare new
  file inputs or add them to Git before relying on reuse.
- The original row text from its TOML header up to the next row or EOF,
  the sorted feature union and the Cargo test and nextest default profiles.
  A narrower selection can change the feature union and force a fresh run.

Paths are repository-relative and sorted. Each file contributes its content
digest. Lengths frame variable fields. Fingerprints are rechecked before
publication. Commit and dirty state describe origin, so unrelated commits
can reuse unchanged inputs. OS, architecture, rustc and nextest must match.

Linked worktrees share `<git common dir>/deve/acceptance-ledger/<row>/<fingerprint>.json`.
A short file lock protects lookups and publication. Only a complete successful
selection publishes records, each by temporary file and rename. The newest
eight per row are retained by recorded time. Each record binds the origin,
environment, fingerprint, JUnit SHA-256 and Unix time in nanoseconds. A checksum
detects accidental edits. A malformed or mismatched record is `INVALID`. The
row runs and the finding keeps the command red. Use `--no-reuse` to replace
invalid records after a successful run. Always use it at phase exit.

Batch 3 adds CI and the reverse check from spec clauses to rows.
