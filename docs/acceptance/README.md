# Acceptance matrix

`flows.toml` is the source of flow-to-verification bindings. Each row describes one
observable promise at one surface, from starting state through action to result.
For persistent effects, check the result after reopening, reconnecting or
reading independently. Keep one row per independently observable obligation and
tag it with every applicable gate. The work item owns the specification,
runnable commands and negative controls.

**No new `library` or `engine` rows (D86).** `cargo test --workspace` already
runs those tests. A new row states a promise at `ipc`, `cli` or a later
outward surface, or guards an invariant, crash recovery, a build boundary or
external evidence. Rows planned before D86 stay, and no existing row is
deleted or merged (D89).

Keep `docs/acceptance/row-ids.txt` under version control beside the
production matrix (D133, D146). Add each new row by hand as `<id> <state>`,
one per line in strictly increasing ID order. Change a state deliberately
in both files. Lint checks both directions, including when
the production path is supplied explicitly. It names a vanished row
(`missing_row`), an unlisted ID (`unlisted_row`) or mismatched states
(`row_state`), including a downgrade from required to planned. The tool never
updates the list. Independent fixtures need no inventory.

## Schema

The top-level `due` array declares the accepted work-item IDs. Each must be
defined in a Git-tracked `docs/work/<phase>.md` plan, even if no row uses it
yet (`unknown_work_item`). Take the part before the first hyphen (`P5` for
`P5-6`). An ATX heading title or the first cell of a table body row must equal
that name or start with the name followed by a space. The work item
identifies its phase. Do not put `phase` or `audience` on a row (D89).

List completed items in `closed`, a required subset of `due` that can be
empty. Closing an item makes any remaining or reintroduced `planned` row
for it a lint error, including observations. Every `[[flows]]` entry uses
the following fields.

| Field | Meaning |
| --- | --- |
| `id` | Stable, unique identifier matching `[a-z0-9_]+`. Keep it when a test is renamed. |
| `outcome` | One sentence with an observable result. |
| `surface` | `library`, `engine`, `ipc`, `cli`, `mcp`, `ws`, `desktop`, `browser`, `android`, `ios`, or `external`. |
| `due` | Work item from the top-level list. |
| `spec` | Repository-relative path, optionally followed by `#` and the literal text of an ATX heading, including inline Markdown. Line numbers are forbidden. |
| `quote` | Verbatim excerpt from the clause. Required when the clause is not itself a heading. |
| `covers` | Gate, command or case keys, such as `A1`, `C8` or `history.list`. |
| `kind` | `gate` (default) or `observation`. An observation requires evidence before closure but has no threshold on the measured value. It cannot bind `tests`. |
| `state` | `planned`, `required`, or `conditional`. |
| `condition` | Triggering decision, required only for `conditional` rows and forbidden otherwise. |
| `mode` | Omit on a row with `tests`, where it means `automated`. Otherwise write the method explicitly, including for a planned row or automated command. Changing the method requires owner approval. |
| `mode_reason` | Required for `review` and `manual`, forbidden otherwise. Explain in one sentence why no higher level works. |
| `lane` | `pr` for routine checks, `linux+macos` for evidence on both OSes, `macos` for a Mac-specific check, or `external` for a dedicated run. A platform lane can also carry an external evidence contract. |
| `tests` | Exact nextest keys such as `{ binary = "deve", test = "module::function" }`. Use `package` for library unit tests (even when the library has a different name), `package::bin/name` for binary unit tests and `package::target` for integration tests. Top-level tests use the function name alone. The binary's short name must be unique in the workspace, so a package whose library and binary share a name must rename one before either is bound. Every listed key is required when the binding applies. |
| `heavy` | Boolean, default `false`. Only valid with `tests`. Selects release builds with ignored tests included. |
| `features` | Optional package-qualified Cargo features for the Rust binding, such as `["deve-ledger/store", "deve-ledger/testkit"]`. |
| `packages` | Workspace package names for an automated command. Each includes the transitive workspace dependency closure. |
| `inputs` | Repository-relative files the check reads beyond the automatic coverage described under Lint. Commands may also declare directories. |
| `external` | An evidence contract with a path pattern in `artifact` and required field names in `fields`. An automated row with a literal `command` here runs under `check` on a runnable lane. On lane `external` the command describes a separate run. The work item owns the workload and its thresholds. |
| `control` | Optional `{ spec = "...", quote = "..." }` pointing to a negative control listed in a governing work item. Both fields are mandatory. The row’s anchor rules apply. |
| `legacy` | Optional legacy `requirement_id` or `case_id` values for clearly overlapping behavior. A reference only addresses the overlap described in the row. P8 records the dispositions of the legacy cases. |

Write a one-element array on one line. Lists must have distinct entries
and, except for `closed`, be non-empty. A required
row takes either `tests` or `external`. A planned row omits `tests` and may
describe its future external evidence. A conditional row may describe either
binding and states the decision that activates it. Only automated rows outside
the external lane may bind tests. Features require a test binding. A required
`pr` row must bind tests or an automated command. Command rows use a
runnable lane and declare `packages`, `inputs`, or both. For example, a
dependency graph check can declare `inputs = ["Cargo.lock"]` since all
member manifests are always included. A build declares its package.
For a script, declare the script itself and any files or packages it reads.

External artifact paths must be unique across rows, start with `evidence/`, use forward slashes and allow only
`{source_sha}` and `{os}` substitutions. Empty, `.` and `..` components are
invalid. The first component after `evidence/` cannot be `nextest` or `concurrent`.
Every contract requires `source_sha`, `toolchain` and `os`. Gates also
require `verdict`. Agent evidence names two independent reviewers and their
individual decisions in `reviewer_1`, `verdict_1`, `reviewer_2` and `verdict_2`.
The gate verdict records the final decision. Both `review` and `manual`
contracts require `owner_receipt`. Use the binary SHA-256 as
`binary_identity` for measured builds. P6 measurements (observations and measured builds with `binary_identity`) include `inputs_sha256`,
`seed` and `workload`. A contract with `external.command` requires `command`
in its fields. Every `external.fields` list must request `selections` and
`dependency_trees` together or omit both. Neither can be combined with
`script_exit_code` or `dependency_tree`. An executable command may request
only the fields recorded below.
Keep the original evidence contract on lane `external` until every field can
be recorded. Never substitute a successful exit or a log excerpt for a
required list of tests, selections or dependency trees. When a literal
acceptance command verifies only part of a clause, keep its own row and
add a separate row anchored to the clause for the full assertion.
Other external contracts still require separate evidence. Closing a work item
requires checking the actual evidence, including every observation.

### Converting an older matrix (D89 and D99)

Keep the pre-conversion matrix for comparison. With Python 3.11 or newer,
run `python3 -I scripts/compact-flows.py --evidence --write docs/acceptance/flows.toml`
on the merged file. Without `--write` this prints a preview. A second run
leaves the bytes unchanged. Unsupported edits to the old layout stop
conversion before replacement. Run
`python3 -I scripts/compare-flows.py --evidence OLD.toml docs/acceptance/flows.toml`
and lint. The independent comparison checks the declarations, row order,
field types and values, including quotes, controls, commands and test keys.
The separate `--evidence` option on both scripts changes only the artifact
prefix from `target/acceptance/` to `evidence/` alongside the D89 edits.
Omit it on both scripts to keep the previous prefix when integrating D89 alone.
The inventory stays manual. Exercise refusal and equality controls with
`python3 -I tools/acceptance/tests/conversion.py`.

### Obligations

The top-level `obligations` array checks coverage from the specification
back to the rows. Each entry is a table with `spec`, `kind`, an optional
row `surface` and only the additional field required by its kind. Unknown
fields are findings.

D89 requires seven sources in `docs/acceptance/flows.toml`, including when
selected by an explicit path. These are the P6 wire methods, pushes,
errors and endpoint start codes, the model's code literals, the Phase 2
gate map and the P6 scope table. Lint names each missing source with
`missing_obligation_source`. The document, anchor, extractor, column or
prefix and allowed surface set must match. Their order is immaterial.
Independent fixture matrices can declare their own sources or omit them.

| Kind | Source and keys |
| --- | --- |
| `headings` | Set `prefix`. In the whole document or the named section, each ATX title of the form `` Method `doc.edit` `` gives `doc.edit` for prefix `Method`. |
| `table` | Set `column` to the exact header text. In `path#Heading`, including subsections, take the first table with that column. Each body cell gives all its backticked spans, or its trimmed text if there are none. |
| `literals` | Use a Rust file outside `docs/`. For `path.rs#codes!`, take the string literals from the line beginning with `codes! {` through the next line equal to `}`. Comments do not count. |

The same Git spelling and symlink rules apply to every source. Markdown
sources follow the spec and section rules under Lint. An unreadable source,
missing heading, column or block, or a source with no keys gives
`obligation_source`.

For both extracted keys and `covers`, the family is the text before the
first `:` or `{`, or the whole key if neither occurs. Lint does not check
individual sub-codes. One row in any state covering any sub-code satisfies
the family.
An injected fault may stand behind a key only for a case that no input can
cause, and the row's outcome names the injection; a case that an input can
cause needs that input. One code may have both: a missing device key at start
is an input, and the same code at a later signing is injected.

An obligation accepts one surface name (`surface = "ipc"`) or a non-empty
array of distinct names (`surface = ["ipc", "cli"]`). The row covering the
family must use one of the listed surfaces. Omit `surface` to accept any
surface. Lint reports `uncovered_obligation` once per missing family and
set of alternatives, naming the allowed surfaces. Obligation findings fail
the run but leave unrelated rows runnable.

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

## Run results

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

A row or control must cite a Git-tracked file under `docs/` with exact indexed
spelling and no symlink redirection. The active matrix, `docs/acceptance/` and
the legacy directories `docs/plan/`, `docs/features/`, `docs/acceptance-cases/`
and `docs/registry/` cannot serve as specifications. Give each row a heading, a quote, or both. For a clause inside a section,
keep its heading and quote a distinctive phrase from the clause's own sentence
(usually 30–100 characters). Lint requires exactly one occurrence in the entire
file, preserving case, whitespace and markup. With a heading, the whole quote
must also fall inside its section, including subsections up to the next
heading of equal or higher rank. The target ATX heading must be unique.
Setext headings also end sections and count for duplicate detection. Fenced
code, HTML comments, `<details>` and `<pre>` blocks cannot introduce headings. Reviewers check that the cited clause actually states the
promise or names the negative control. Lint checks the reference itself.

Lint JSON has `well_formed`, `execution_checked` (always false),
`counts` (planned, required and conditional, or null on error), and
`findings` (each with `code`, `location` and `message`). Lint exits with 0
for a well-formed matrix, 1 for findings and 2 for invalid command syntax.
A directory with no tracked or non-ignored files contributes no file digests.
Lint and check issue a nonfatal warning in stderr or the JSON `warnings` array.
Declare ignored files individually when relying on a directory input.

Lint starts from tracked and non-ignored untracked Rust files throughout each
bound package and its workspace dependencies, including tests outside the
selected binary. Every Cargo target source of those packages must lie in its
package and be listed by Git. The scanner checks:

- literal `include_str!` and `include_bytes!` paths;
- `concat!` that starts with `env!("CARGO_MANIFEST_DIR")`, with its literals
  joined;
- literal `.join(...)` chains from `env!("CARGO_MANIFEST_DIR")`, or from a
  `let`, `const` or `static` declared earlier in the file whose value contains
  it and no `join`. A component is a string literal or an earlier simple
  string binding;
- literal `#[path = "…"]` and `include!("…")`, relative to the file containing
  them. Those sources are followed recursively, across package boundaries,
  with the file modules they declare.

This is a lexical scan. It does not model inline module directories or
`cfg_attr` paths, or expand arbitrary macros. Declare dynamic reads, generated
paths and any inputs the scanner cannot resolve. A simple relative path without
`..` may be absent. A reference that stops at a directory is a finding outside
the package. Inside it, no regression file below that directory is exempt from
the check after the run. A test that writes to a path the scanner recognizes
changes its own input and is `BLOCKED`, so write output below `target/` or a
temporary directory.

Rust test rows automatically hash existing regular files found by these
references anywhere in their package closure, including package-local data
and files Git ignores. Command rows also hash references outside the scanning
package. For commands, declare ignored, untracked files inside the package
explicitly, even for literal reads.

Lint reports `redundant_input` for a file in `inputs` that the scanner
already adds to that row's fingerprint. Omit that declaration. Other
automatic inputs, such as manifests and `Cargo.lock`, can still be declared
to satisfy the command input requirement.

Declared inputs and normalized scanned paths must be UTF-8 repository-relative
paths with forward slashes. They cannot contain `\` or `:`, empty components,
`.`, `..` or a `.git` component at any depth (case-insensitive). A relative Rust
reference may use `..` to reach another package within the repository. Lint
rejects a backslash in a recognized path literal without decoding escapes.
The tool resolves the checkout root first, so a symlink to the checkout is
allowed. Below that root, lint rejects symlink components in scanned package
directories, Rust sources and code or data references, including the final
file and components followed by `..`. Reference findings identify the source
file relative to the repository. Command input
directories cannot be redirected through symlinks. Planned and conditional
commands can name future files and packages. They must exist before execution
and when the row becomes required.

## Check

Run in the checkout with Git, the pinned Rust toolchain and **cargo-nextest
0.9.151**. The standalone tool uses serde and serde_json for typed Cargo and
nextest output and ledger records, quick-xml for JUnit and sha2 for digests.
These dependencies stay outside the product workspace.

```sh
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check --json --row store_resend
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check --no-reuse --row build_deve_no_defaults
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check --lane pr
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check --no-reuse
cargo run --locked -q --manifest-path tools/acceptance/Cargo.toml -- check --skip-heavy
```

Choose at most one of `--row ID` and `--lane LANE`. All rows in scope are
reported. The default includes `pr`, `linux+macos` on either named OS and
`macos` on a Mac. A result covers only the current OS. By default and with
`--lane`, only required bindings run. Explicit `--row ID` can also exercise a
planned automated command on a matching OS before promotion. This leaves its
state and closure obligation unchanged. Other planned rows, conditional rows,
unavailable lanes and outstanding separate evidence or judgments are `NOT TESTED`.

Exit 0 means there were no findings. Lint runs across the whole matrix even
with a selector, so an out-of-scope lint error still gives exit 1. A parseable
matrix reports all in-scope rows. A row with a lint error is `BLOCKED` with
the finding, while valid rows can still run. A matrix-wide error can block all
rows. Unknown selections fail. Invalid command syntax exits 2. Deliberate
`--skip-heavy` skips do not cause a nonzero exit by themselves.

JSON adds `rows` with the kind, status, reason, invalid-record flag and,
when computed, `fingerprint`. Reuse includes `origin` and `origin_dirty`.
Text marks dirty origins with `(dirty)`. `execution_checked` is true when
at least one runnable row was selected and all such rows have a result from
execution or reuse. A failed test or command counts as executed. A blocked
or skipped job makes this false. Context-only rows do not affect it.

### Commands

Only run trusted matrices. After the test groups, each selected command
without a valid hit runs from the workspace root with `bash -c`, closed
stdin and a 600-second timeout. In addition to the test environment policy,
the runner clears `BASH_ENV`, `ENV`, `SHELLOPTS`, `BASHOPTS` and every
`BASH_FUNC_*`, and sets `LC_ALL=C`. Unix timeout cleanup uses `/bin/kill`
on the process group; if `/bin/kill` cannot start, only the direct child is
killed. The command owns pipeline and wrapper exit statuses.

Exit 0 can earn `RAN PASS`. A missing Bash or shell exit 127 gives `BLOCKED`.
Other failures give `NOT TESTED`, including a wrapper that converts 127 to 1.
A spawn error always leaves `execution_checked` false. Before and after
each command, the tool compares Git index entries and the unstaged binary
diff, including pre-existing edits. A change fails the command and produces
a finding even outside declared inputs. The tool leaves the edit in place.
This comparison detects changes during one invocation. If a command rewrites
a tracked non-input file, a retry with the new bytes already present can
pass because the snapshots agree. Restoring that file later does not
invalidate the retry's fingerprint. Resolve the original finding before
retrying and avoid concurrent edits during verification.

All worktrees share `<git common dir>/deve/evidence/` (D99). Resolve the
common directory with `git rev-parse --path-format=absolute --git-common-dir`.
The suffix after `evidence/` expands `{source_sha}` and `{os}`. Cargo's target
directory has no effect. The tool rejects redirected or tracked destinations.
A check with commands reserves the normal paths with a nonblocking file lock
until it finishes publication. An overlapping command check uses the same
suffix under a fresh `evidence/concurrent/<pid>-<ns>/` instead. Its row output
names that path and the success record cites the actual file. The short
ledger lock still serializes publication and revocation in either case.
Only an intact artifact from the same row may be replaced,
including a previous failure. Missing or incomplete fields on exit 0 replace
an earlier pass with a `BLOCKED` artifact for this attempt. A publication
failure blocks that row, revokes its success and leaves other rows eligible
to publish. If a later ledger or retention step fails, the tool marks fresh
command passes `BLOCKED` and revokes their records under the same lock.
It reports any failures of those writes. Preserve
or move aside legacy, edited or unrelated files before retrying.

JSON records `row`, `artifact_checksum`, `source_sha`, the initial `dirty`
flag, `toolchain`, `os`, `command`, `exit_code` (null without an exit code),
`verdict`, `stdout_sha256`, `stderr_sha256`, `stdout_excerpt`, `stderr_excerpt`
and `fingerprint`. Digests cover the complete streams. Excerpts decode up to
4096 bytes with UTF-8 replacement. Stdout keeps the beginning. Stderr and
failure diagnostics keep the first 512 and last 3584 bytes of long output
with a separate `[... omitted ...]` line between them.
Keep secrets out of commands and diagnostic output.

Two optional fields consume complete UTF-8 stdout within that bound.
`dependency_tree` requires a nonempty tree printed by the command.
`script_exit_code` requires ASCII decimal digits without a sign, from 0
through 255, after trimming surrounding whitespace. The wrapper
sends the script's diagnostics to stderr and prints the inner status before
asserting it. Missing or truncated evidence prevents a pass.

For commands requesting `selections` and `dependency_trees`, stdout is limited
to **4 MiB (4,194,304 bytes)** including surrounding whitespace. Beyond the
limit the runner stops buffering, drains and hashes the entire stream, and
reports `BLOCKED` with the byte count and limit. It never accepts a prefix.
On exit 0, the entire UTF-8 stream must be one JSON object with exactly these
two keys, each appearing once. Only JSON whitespace (space, tab, LF and CR)
may surround the object. VT and FF are invalid there. Send diagnostics to stderr.

- `selections` is a nonempty array of nonempty arrays. Each inner array holds
  the Cargo arguments for one selection, each argument a nonempty string.
- `dependency_trees` is an array of the same length. Each entry is a nonempty
  string containing the `cargo tree` output for the selection at that index.

Each argument and tree must contain at least one character outside ASCII
whitespace (space, tab, LF, VT, FF and CR) and must not contain U+0000.
The artifact preserves both arrays in order, even beyond the 4096-byte
excerpt limit. On exit 0, missing or invalid evidence blocks the row and
is reported alongside any other failure, including input changes. Within
the size limit, a nonzero exit keeps its usual failure status without
requiring JSON. Valid arrays are still recorded.

### Command bindings

- P5-5 records the tree as the signed host pipeline checks it.
  `core_workspace_dependencies` checks direct normal and build edges across
  all features and targets. Only `deve-ledger` and `deve-model` may come from
  the workspace. A nonmember with a member's name or a `deve-` prefix fails
  even under a dependency alias. The second tree checks normal edges with
  `--no-default-features` so a feature or build dependency cannot supply
  a missing `deve-ledger[store]` or `deve-model`. Both trees are recorded.
- Both P5-6 scans set `external.reuse = false` (the default is true).
  User and parent ignore files can affect the literal `rg` scan.
  `apps_no_test_limit_callers` searches bytes on disk, including hidden,
  ignored and binary files, follows symlinks and disables ripgrep config
  and transcoding. Some of these files lie outside the fingerprint.
- `product_features` stays external until the P5-6 script emits the paired
  JSON evidence. The reference script prints only `ok` on success. Its six
  fault controls can already specify a checkable script status.

### Rust tests

Each distinct sorted feature set and build profile gets its own
`--locked --workspace` discovery and exact run. Metadata rejects unknown
features before building. Ordinary groups run discovery even on a cache
hit. The binary ID must exist, its short name must be unique and its named
tests must be present. Only `heavy = true` rows can bind ignored tests. They
use `--release --run-ignored all`. A heavy group skips release discovery when
every selected row has a valid hit. Any miss triggers discovery for that
group. When every selected binary, hits included, names a unique enabled
workspace integration target, discovery and execution both pass the same
sorted `--test` names. Units, collisions, missing or disabled targets, required
features, wrong owners and uncertain names keep full discovery for the group.
Both paths keep `--workspace` for feature unification. The listed ID,
package, integration target name and kind must agree with the binding.
The nextest version is checked even on hits. With `--skip-heavy`
they report `SKIPPED (--skip-heavy)` without discovery or execution.

Missing, renamed, ignored, compiled-out or ambiguous bindings block their
own rows with a `discovery` finding. Nextest runs the remaining exact pairs
once per group with retries and fail-fast disabled. The tool supplies
`--tool-config-file deve-acceptance:<path>` alongside the repository config.
The repository configuration takes precedence. The tool supplies a fallback
slow timeout of ten 60-second periods. Repository settings can change the
period or disable termination. All profiles and overrides are checked before
reuse or execution. Any `on-timeout` setting is forbidden, as are explicit
`leak-timeout.result = "pass"`, `flaky-result = "pass"` and
`junit.flaky-fail-status = "success"`. The tool also rejects `run-extra-args`
that can bypass the selected test through libtest help, listing or filtering.
A fresh `evidence/nextest/acceptance-<pid>-<ns>/` directory holds the
configuration and `report.xml`. The report must be fresh, match the generated
name and nextest run UUID, and contain the exact expected set once each.
An incomplete or mismatched report blocks the group. A failed test gives its
rows `NOT TESTED` with the failing key, a skipped test gives `SKIPPED` with
a reason, and both cause exit 1.

## Reuse (D63 and D64)

Each SHA-256 fingerprint covers the following inputs.

- Tracked and non-ignored untracked files in each bound package, its
  transitive workspace dependencies and `tools/acceptance/src/`. Untracked
  files mark the source dirty. Locked Cargo metadata supplies normal, dev,
  build and optional path edges. A path outside the workspace, a nonmember
  path dependency or a local `[patch]` path blocks verification.
- Every workspace member's manifest, the root manifest and lockfile,
  `rust-toolchain.toml`, the tool's manifest and lockfile and the row's
  declared files. The fingerprint for a Rust test includes the workspace
  owners and kinds of targets sharing its short name. Unit tests conservatively
  cover all short names in their package. An implicitly discovered target
  can make a name ambiguous without changing any manifest.
  Command directories include tracked and non-ignored
  untracked files recursively. Command file digests include Unix execute bits. Member manifests matter because Cargo can unify features.
- The row's original TOML from its header to the next row or EOF, its own
  literal command or sorted test features and profile, OS, architecture, nextest version and
  `-Vv` from `RUSTC` or `rustc`. Commit and dirty state describe the origin.
- `.config/nextest.toml`, both `.cargo/config` and `.cargo/config.toml` at
  the workspace root and each ancestor, plus `config` and `config.toml`
  under Cargo home, even when ignored.
- Inherited `RUST*`, `CARGO_*` and `NEXTEST_*` values and literal Rust environment
  reads. The scanner resolves simple `const`, `static` and `let` string bindings
  and also includes any present variable whose name matches a scanned Rust
  string literal. Values are hashed, never
  written into records. Exclusions are `CARGO_HOME`, `CARGO_TARGET_DIR`
  and `CARGO_TERM_*`. Rustup's `RUST_RECURSION_COUNT` and `RUSTUP_*` are also
  excluded. Compiler identity comes from `-Vv`. The tool removes its own Cargo invocation metadata
  (`CARGO`, `CARGO_MANIFEST_*`, `CARGO_PKG_*`, `CARGO_CRATE_NAME`,
  `CARGO_BIN_NAME`, `CARGO_PRIMARY_PACKAGE`) and `PROPTEST_*` from child
  commands and excludes them from identity. If any `PROPTEST_*` was set, a
  text or JSON notice reports it. Cargo config that would inject these
  variables through `[env]` blocks the run. Commands also hash `PATH` and
  `RIPGREP_CONFIG_PATH`. Per-session paths such as fnm's
  `fnm_multishells/<pid>_<timestamp>/bin` can cause a safe cache miss
  between shells. No PATH component is normalized away.
- Clippy commands include `CLIPPY_CONF_DIR` and both `clippy.toml` and
  `.clippy.toml` in each package directory in the declared workspace
  dependency closure, the workspace root, the override directory and
  all their ancestors, including ignored files. A fingerprint miss reruns
  the command. Cargo can still cache lint results when a config first
  appears, so use a fresh target directory for a guaranteed rebuild.

Sorted names are length-framed and paired with fixed-size digests. After
classifying tests and commands, the tool compares the entire matrix with
the bytes it linted. Any difference blocks passing results, including for a
single selected row. Across separate invocations only the bound row's text
enters its fingerprint. The tool checks the remaining inputs again per row. Changed
inputs are named and prevent a pass for the affected rows. Failures keep
their test diagnostics. An unrelated dirty-state change does not block reuse.
Only the post-run comparison can exempt a newly created or modified
`<package>/proptest-regressions/<target>.txt` for an unrelated integration
target. The exemption never applies if the row binds `package::target`,
declares the file in `inputs` or the scanner finds a reference to it anywhere
in the row's package closure, including inside the file's own package.
Binding `package` or `package::bin/name` protects every regression input of
that package because unit seeds follow source paths. Nested regression files
and removed inputs always count. Command rows compare the full input set.
The next invocation still hashes the full input set.

Linked worktrees share `<git common dir>/deve/acceptance-ledger/<row>/<fingerprint>.json`.
A short file lock protects lookups, revocation and publication. If an executed
row does not finish with `RAN PASS`, the tool revokes the success for its
**starting fingerprint**, even if inputs changed during the run. A failed
or skipped test also revokes cache hits sharing that test. A deliberate
`--skip-heavy` does not revoke evidence. After a complete JUnit
report each passing row can publish even if a different row failed. Each
record is published by temporary file and rename. A shared ledger failure blocks
the run. Records include
the origin, environment, fingerprint, JUnit or command artifact path
and SHA-256, Unix time in nanoseconds and a checksum. Reuse requires the
evidence type bound by the row and the original digest. During one check
the tool reads a shared JUnit report once, comparing its actual SHA-256
with each record independently. Only commands can supersede an artifact.
A command run with another fingerprint at the same
artifact path supersedes that evidence and forces a miss. Retention keeps the
newest eight records per row and the newest eight marked, completed report
directories per repository plus those referenced by retained records.
Pruning skips live ownership locks and reports completed since this check
started. It also reclaims abandoned, unreferenced runs with a matching
configuration that predate this check. These rules cover linked worktrees.
A different environment or missing evidence file causes a miss and
another run (D95). A malformed or inconsistent record,
including a changed JUnit report or a mismatched evidence type, is `INVALID`. The
row runs and the finding keeps the command red. Replace it with a successful
`--no-reuse` run.

### Phase exit and limits

Cargo can reuse a stale binary when source mtimes were backdated. Content
hashing and `--no-reuse` alone cannot force a rebuild. **At phase exit use a
fresh `CARGO_TARGET_DIR` and `check --no-reuse` on one SHA**, including
all heavy rows. Do the same after restoring files with old timestamps.
When the run has ended, delete only Cargo's own build folders (D99).
Keep all reports and logs, including earlier `target/acceptance/` and
`target/nextest/` evidence. The tool neither migrates nor consults those files.
Reuse assumes deterministic tests and commands. Dynamic environment reads outside the
tracked namespaces, ignored source files, undeclared external data and
changes to interpreters, tools or wrappers at unchanged paths are outside the fingerprint.
Avoid such inputs or run fresh.

## CI

On pushes and pull requests, three Linux jobs run in parallel. `gates`
runs workspace fmt, Clippy and tests. `tool` runs the standalone tool's
fmt, Clippy and tests, then lints the real matrix. `matrix` runs
`check --lane pr`. Both acceptance jobs install ripgrep and the same
checksum-verified nextest release. CI uploads no artifacts.
