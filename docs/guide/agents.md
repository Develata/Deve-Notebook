# Connect a local agent

Start with a notebook you have [initialized](cli.md#beginning).
Use a build with the owner commands. Set `DEVE_STORE` to the store's
absolute path in your terminal. Replace `ROOT` with your root file path.

**Writes go straight to main.** Review them afterwards. This version
cannot merge a proposal. Use a client you trust. A program with shell
access as your OS user can run the CLI as you. The agent key identifies
its work through MCP. It cannot isolate the rest of your account.

## Give one agent a key

Run these commands yourself. Keep the root file, recovery card and
passphrase out of the client. Use a different name for each agent.
Names take 1 to 32 lowercase letters, digits or hyphens.

```sh
deve agent create bot
```

Copy the public key it prints in place of `KEY`. The same name reopens
the same key. Grant it once for 90 days.

```sh
deve grant --root ROOT --device KEY --author new:agent:bot --caps text,tree,undo_own --proposals none --lease 7776000 --label bot
deve identity grants --grantee KEY
```

Save the ID before `grants` as `GRANT`. Save the ID after `author` as
`ACTOR`. The agent can list and read even without a grant. This grant
lets it create notes and folders, edit text, move, rename, trash and undo
its own work on main. It can change notes you wrote.

## Connect

Choose one command below. Replace `DEVE` with the absolute path to
the executable. Replace `STORE` with the absolute store path. Quote
paths that contain spaces. Use the same account and device directory.
If you use both clients, give each its own key and grant.

For Claude Code, run this in the project where you want the connection.

```sh
claude mcp add --transport stdio --scope local notes -- DEVE mcp --store STORE --agent bot
```

For Codex, this adds the server to your user configuration.

```sh
codex mcp add notes -- DEVE mcp --store STORE --agent bot
```

The client starts the local server and talks to it over pipes.
Give the agent the [notebook skill](deve-notebook/SKILL.md).
Ask it to list the root and read a known note first. A read by ID can
return empty text for a folder or an unknown ID. Check the listing
before treating it as an empty document.
If it reports `CommandNeedsHostSession`, check the host version,
device directory and agent key permissions. Restart an old host.
If you connected before granting access, reconnect. A read can keep
the earlier session open until the first write gets `AuthorNotBound`.

For either error, look for `agent_key_failed` in the
[host log](host.md#stopping). Each entry and cause appears once in the current
log, starting afresh when the log rolls over or the host restarts.
`entry=directory` means the host could not open or list the agents
directory. Otherwise the entry ID is the first 32 hexadecimal digits
of SHA-256 of the agent directory entry name alone, with no newline.
For example, compare the ID for `bot` with the start of the output of
`printf %s bot | shasum -a 256`. Only use the name here.

`DeviceKeyInsecureDirectory` means to check the owner and 0700 mode of
the directories. For `DeviceKeyInsecureFile` check the owner and 0600
mode of the key file. `DeviceKeyInvalid` means the key could not be
decoded. `KeyFileIo` gives the I/O error kind. An `InvalidAgentName`
does not match the naming rule above. A bad entry can belong to a
different agent. The host keeps looking for the key it needs.

## Find a passage

Ask the agent to call `find` with the note's `path` or `id` and a fragment
as `text` (1–256 characters, notes up to 16 MiB). If you remember roughly
where it was, add `line`. For example, `{"path":"/note","text":"sum","line":40,"limit":3}`
asks for up to three places near line 40. The default is 16, the maximum 64.

The first successful stage wins. `exact` preserves case and spacing.
`folded` ignores case and collapses whitespace runs. `near` allows one
change per four characters, with fewer changes first. `none` means no hit.
Rows and Unicode scalar columns start at 1. The end is exclusive. The
starting line may be shortened to 200 characters around the match.

Read the passage by ID at the returned version before editing. If an
exact `old` repeats, add its starting `line` to that edit. Two starts on
the same line still need more surrounding text to distinguish them.

## Review and undo

Ask the agent to keep the intent and node ID for each change.
For a note called `/note`, look for the agent's author ID and the
intent of the edit. Replace `INTENT` with that intent.

```sh
deve history --path /note
deve undo INTENT --author ACTOR
```

The first device can undo other authors' work. Check the note again.
History shows text operations only. For a move or rename, use the
intent the agent saved or move the item back by hand. To restore a
trashed note called `/b` to the root, run

```sh
deve tree restore --trash --path /b --to-path /
```

Undoing a creation can hide other people's work inside it.

## Stop, renew or replace

To withdraw one grant, run

```sh
deve revoke grant GRANT --root ROOT
```

To withdraw all grants for that key in this notebook, run

```sh
deve revoke device KEY --root ROOT
```

Other grants can still allow a write after a single revocation.
A write that committed earlier stays. Disconnect the client and remove
its local access to stop reads.

To renew, replace `new:agent:bot` with `ACTOR:agent:bot` in the grant
command above. Substitute your saved ID for `ACTOR`.
A second `new` gives the key another author.
If a key is lost or exposed, revoke it promptly. For a replacement,
create a key under a fresh name, grant the same actor to that public
key and change the client arguments. Retire the old key's grants.

## When an answer goes missing

Cancellation can leave a committed change. With the same store, key,
actor, branch and software, repeating the exact call with its original
version returns the recorded result or performs the missing write.
This holds even after an undo. A recorded signing refusal can be retried
after renewal. Read again to start a new change.

Resolve pending writes before a planned key change, actor change or
upgrade. Afterwards a retry can write twice. Inspect the note and history
instead. Do the same if a `held:` version expired after a restart or
eviction. The server keeps no draft. If `StoreCorrupt` reports an unsettled
write, keep its request ID. Stop and check your backup.
