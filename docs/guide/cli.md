# The command line

`deve` reads and writes a repository through its host, which it starts if none runs ([host.md](host.md)). `deve --help` lists the commands, and `deve <command> --help` lists what one takes. This page says how they fit together, for people and for programs.

## Beginning

```bash
export DEVE_STORE=~/notes-store
deve init --root ~/keys/notes-root.age
deve dir create --path /notes
deve doc create --path /notes/today
deve doc edit --path /notes/today --base tip --file today.md
deve view --path /notes/today
```

- **`init`** makes the root key, the store and this device's rights. It shows the recovery card: write it down. If it was stopped, run it again. [identity-recovery.md](identity-recovery.md) says how to add a device, take its rights away, and recover from a loss.
- **`--store DIR`,** or `DEVE_STORE`, names the store. The repository behind it is in the state root, `~/.deve`, once `init` ran here. Without that, give `--repo HEX`.
- **A build without the owner's commands** (`--no-default-features`) has neither `init`, `root`, `grant` nor `revoke`. It reads and writes like the other one, on a device that has its rights already.

## Shell completions

Load the suggestions for your shell in the current session.

```bash
source <(deve completions bash)
```

In Zsh, run `autoload -Uz compinit && compinit` first if you have yet to
enable completion, then run `source <(deve completions zsh)`. Try typing
`deve repo sta` and pressing Tab. You should see `deve repo status`.

`deve completions SHELL` writes a script to standard output for
`bash`, `zsh`, `fish`, `powershell` or `elvish`. It leaves your shell
configuration alone. You can save the script and load it at startup.
Regenerate it whenever your build changes. Suggestions come from the
commands that build supports. Pressing Tab needs no connection to a host.
If writing or flushing the script fails, the command exits with code 1.
Discard any partial output.

## Naming things

| What | How |
|---|---|
| A directory or document | `--path '/notes/a b'`, `--path-encoded /notes/a%20b`, or `--id` with its 64 digits. `--trash` starts the path at the trash. |
| A new one | `--path /notes/new`, or `--parent-id ID --name new` |
| Where to move it | `--to-path`, `--to-path-encoded` or `--to-id`: the directory that it goes into |
| A version | `tip`, `heads:ID,ID,…`, `anchor:ID` or `ref:HEX` |
| A branch | `--branch NAME` or `--branch-id HEX`. `main` if you give neither. |

- A path is taken as it is: no `.` or `..`, and capitals count.
- An ID is never looked up as a name, nor a name as an ID.
- Paths are printed in the encoded form, for `--path-encoded`.
- `ref:` is what the host has given out for a version with more than 64 heads. It ends when the store closes, a minute after its last use, or earlier, and means nothing to another host. `heads:` is good everywhere and for good.

## Editing

An edit says which version it starts from, with `--base`. There is no default: the new text is compared with that version, so an edit from the wrong one would undo what others wrote.

```bash
deve view --path /notes/today
deve doc edit --path /notes/today --base heads:ID --file today.md
```

`view` prints the version above the text, as `--base` takes it.

- **`--file`** takes the whole new text, and `--splices` a JSON array of `{"pos","len","text"}` against the base, counted in Unicode characters. `-` is standard input. To insert or replace one passage, send splices.
- **If others changed another part since then,** both changes stay. If they changed the same part, nothing is written: the answer is `BaseConflict`, with the places. Your text stays in your file, or in a draft whose path is printed. Read the new version, put your change into it, and send that.
- **`--merge`** writes such an edit anyway, after a question at the terminal. A program cannot answer it.
- **One edit** takes at most 10,000 operations. Send a larger change in parts.

`deve undo INTENT` takes back one action of yours, by the `intent` that each write prints. `deve redo OP…` takes an undo back, by the IDs of its operations, which `deve history` shows.

## When something goes wrong in the middle

| Exit code | `outcome` | Meaning |
|---|---|---|
| 0 | `done` | It is done. |
| 1 | `refused` | It was refused or failed, and the code says why. No request of it is left open. |
| 2 | `usage` | The command is written wrongly. Nobody was asked. |
| 3 | `unsettled` | The answer did not come. It may be done, or be done later. |

**After 3, run the same command again.** It does not write twice: each write lies in a journal before it is sent. The next run finds it there, asks the host what became of it, and sends the same request once more if the host does not know it. After `Ctrl-C` or a killed process, do the same.

- **`RecoveredPending`** (exit 1): this run gave the result of the earlier request, and did nothing of its own. Run it once more if you still want it.
- **`NeedsConfirmation`** (exit 1): the earlier request could not be settled either, so running this one could do the same thing twice. Settle the earlier one, or say with `--new-action` that this is another one. At a terminal, you are asked.
- **The journal knows a request by its command and by what it is about,** not by its content. A second edit of the same document therefore meets the first one, also with another text. Write the command in the same way each time: one that names the same thing differently may not be recognized.
- **`init`** never gives 3. Whatever stopped it, run it again.
- **`--deadline-ms N`** ends the waiting. Without it, a command waits 30 seconds for a host to start and without a limit for an answer.

Requests that nobody ran again are named by each later write, and listed here:

```bash
deve request list --status
deve request resend --all
deve request abandon ID
```

`resend` settles a request, shows the result and keeps it for its own command. `abandon` then removes it. **Abandoning takes nothing back:** what the host has already can still be written.

## Export, backup and restore

Stop the host first. Set `$PIN` to the repository's trusted 64 hexadecimal digits. Both commands require explicit `--store` and `--repo` and work without a key. As for `deve check`, allow temporary space outside the store for one private copy of the ledger. Keep the results private. They include deleted text and other history.

```bash
umask 077
set -C
deve export --store "$DEVE_STORE" --repo "$PIN" > history.jsonl
deve backup --store "$DEVE_STORE" --repo "$PIN" --to /backups/notes-01
```

Choose a fresh export filename outside the store. A shell opens it before Deve runs. Discard it if the command fails. The [JSON Lines format](../design/export.md) includes the signed bytes, the text of edits and each operation's state. Its header reports how much of the original order across documents survives.

For a restorable ledger, use `backup`. The parent must already exist, be under your control and stay in place. Use a fresh name outside the store, preferably on another volume. Exit 0 means the new directory is ready. A hidden `.deve-backup-*.tmp` is unfinished. If the final parent sync fails, check the visible copy and make another backup at a fresh name.

1. Stop the host and preserve the current store and any linked Markdown folder separately. Keep the saved directory intact. Restore to a fresh path with `deve backup --store /backups/notes-01 --repo "$PIN" --to /new/notes`. Never combine files from different stores.
2. Run `deve check --store /new/notes --repo "$PIN"`. A check cannot tell how recent the backup is. An older copy can lack later edits and receipts. Keep the journal and review unsettled writes before retrying them.
3. Use the restored path with the same pin or [restore the original path](host.md#restoring-a-backup) to keep its configuration. Check the folder binding before resuming file edits. Local folder records and kept versions travel with the ledger. The external files, keys, device configuration and client journal need their own backups. See [identity recovery](identity-recovery.md).

## For programs and agents

Use `--json` except with `host`, `recover`, `check`, `export` and `backup`. `export` has its own JSON Lines format. The following rules apply to `--json`.

- **One JSON object on each line of standard output,** and nothing on standard error.
- **`{"page": …}`** is a part of a listing, **`{"settled": …}`** the result of one write, also of an earlier one that this command has settled.
- **The last line has `outcome`.** If there is none, the output was cut short. Its `error.code` is stable, and so are the exit codes. `error.message` is for people and can change.
- **For an edit,** take the version from the `page` line of `view --json`: its `heads`. A version with more than 64 of them comes without, and has a `frontier_ref` for an edit soon after. After an edit, `next_base` in the `settled` line has the version for the next one.
- **After exit 3,** run the same command with the same arguments and the same input.
- **`BaseConflict`** is an answer and no fault: read again, and decide again.

```bash
deve view --path /notes/today --json | head -1 | jq -r '"heads:" + (.page.version.heads | join(","))'
```

`deve checkout --repository --output FILE` writes one version of everything to a new file. Its first line has the version, so the same version always gives the same file.
