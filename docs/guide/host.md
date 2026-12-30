# Running the host

One process, the host, serves all repositories of a device: those that you use with one device directory. It runs on the same machine as its clients and listens on one local socket. Each client says which store it wants. A server runs the same program. `<hex>` below is a repository's `RepoId`, 64 hex digits.

- **A store is open while somebody uses it:** a client, an attached folder, or work that is not finished. A minute after the last use it is closed and its memory is given back. The next client opens it again.
- **One program at a time has a store.** Another host with another device directory, `deve recover` and `deve check` all keep it from others while they use it.

## Starting

A command that needs the host starts one when none runs:

```bash
deve repo status --store <dir> --repo <hex> --device-dir <dir>
```

To run a host in the foreground instead:

```bash
deve host --device-dir <dir>
```

`deve serve` is the same command. With `--store <dir> --repo <hex>` it also opens that store at once, and does not start if the store cannot be opened.

Both take `--runtime-dir <dir>`, a private directory for the socket and the logs. The default is `.deve/run` under your account's home directory. All commands for one device must name the same one.

| Code | Meaning | What to do |
|---|---|---|
| `StoreLocked` | Another process has the store: a host with another device directory, `deve recover` or an offline check, export or backup | Use that device directory, or wait until the process is done |
| `DeviceLocked` | A host for this device runs and does not answer in this runtime directory | Name the runtime directory it was started with, or stop it |
| `DeviceBusy` | All places for open stores or for clients are taken | Close a client or detach a folder, then try again |
| `FolderStopping` | The store was closed, and a folder attached to it still waits for its file system | Look at the disk or the network share that the folder is on |
| `RepeatedCrash` | The host crashed three times over this store | [See below](#when-the-host-crashes-over-one-store) |

## Memory

The host sets its sizes when it starts, once for all stores. A second client joins that host even if it has a different `DEVE_MEMORY`. To change the allowance, stop the host first.

- For a foreground host, add `--memory 1GB` to `deve host`. For a host started by a client, set `DEVE_MEMORY=1GB` in the client's environment. A flag takes precedence.
- Use whole bytes or an integer followed by `MB`, `GB`, `MiB` or `GiB`. 512 MB is 512,000,000 bytes. Explicit values below 128 MB are refused.
- Otherwise the host takes the tightest readable Linux memory limit on its cgroup or an ancestor, at most 4 GB. Without a limit, or with one above what the machine has, it takes one eighth of the machine's memory, between 512 MB and 1 GB. On a machine with less than 512 MB it takes all of it. Below 128 MB it logs a warning and starts with the smallest sizes. If it cannot read either, it uses 512 MB.

A store's [log](#logs) records the allowance, source and sizes in bytes and slots. The host accepts 12 connections at 512 MB and 23 at 1 GB. Growth stops at eight times the 512 MB sizes. The log shows how many stores can be open at the same time (`instances`) and how many redb cache bytes each gets (`redb`). At 512 MB each of two stores gets 32 MiB. The view and judging caches are shared. When all places are taken, the store that has been without use the longest is closed for the next one. If all are in use, the next one waits five seconds and is then told `DeviceBusy`. The allowance sizes caches and admission. It does not cap the process's memory use. Large edits can still run out of memory, especially at 128 MB. Unlocking the owner's key needs memory in a separate process.

## Your private directories

The state root holds what belongs to you and not to the store: this device's key, and which repository each store holds. It is `.deve` under your account's home directory, or what `--state-dir` names.

- **The state root and the directories in it** must be yours, with mode 0700 and no ACL that lets another user in. A command that takes `--state-dir` checks those it uses before it contacts a host. If one is open to others, it stops with `StateInsecure` and names it.
- **A directory that you give with `--device-dir`** is checked by the host in the same way. It does not start otherwise.
- **The runtime directory** must have mode 0700 and no ACL entry at all. Otherwise the host does not start, with `EndpointRefused`.

Nothing is repaired for you.

**On Linux, the check sees POSIX ACLs only.** A file system with ACLs of another kind, such as NFSv4, looks like one without any, so an entry there can let another user read the device key without a warning. Keep these directories elsewhere, or look at such ACLs yourself, for NFSv4 with `nfs4_getfacl`.

## Stopping

There is no stop command. A host that a command started stops by itself ten minutes after its last store has closed, if nobody is connected. To stop any host now, send its process `SIGTERM` (Ctrl-C for one in the foreground). It finishes the writes it has accepted in every store and exits 0. It gives the answers five seconds to go out; a client that has not received one by then asks again. To find the process:

```bash
pgrep -fl "deve host"
```

The host has stopped when its socket is gone and its process has ended.

## Logs

The logs lie in the runtime directory. None holds your text, a name or a path.

- **Each store has its own,** `<name>.log`. This prints the name:

```bash
printf %s "$(realpath <dir>)" | shasum -a 256
```

  A store is closed when the last line begins with `closed`. **The next opening empties the log,** so copy it first if you want to keep it.
- **The process has one,** named after the socket, with `.process.log`. It says which store failed or crashed, by the same name, and which user was refused. The next start of the host empties it.

## When a store fails

A store that fails under a running host is closed with `StoreCorrupt`, `StoreIo` or `CounterOverflow`: each of its connections is closed with that code. **The other stores go on.** The store's log then holds `store_failed cause=<code>`, then `close_failed` if closing the store failed too, and no `closed` line. The log of the process holds the first of them as well. A write that got no answer may or may not be in the store: the client asks for it again under the same request ID. The next client opens the store again.

- After `StoreIo`, look at the disk, then go on.
- After `StoreCorrupt`, run no command on this store yet. Opening it can rewrite the store, and it empties the store's log. Go on with [When a store stays closed](#when-a-store-stays-closed).

## When the host crashes over one store

A crash ends the process, with all its stores. The next command starts it again, and nothing that was confirmed is lost. A host that crashed three times over the same store no longer opens it by itself, so that the others can be used, and says `RepeatedCrash`. The count starts again after the store has been open for an hour without a break. To open the store all the same, stop the host and name the store at the start:

```bash
deve host --device-dir <dir> --store <dir> --repo <hex>
```

## When a store stays closed

A host that finds a changed page closes the store with `StoreCorrupt` and leaves in `ledger.sums` what the ledger should hold. As long as the page is wrong, each opening, `deve check` and `deve recover` refuse with `StoreCorrupt` as well. That is on purpose: the damaged page may belong to your last edit, and an opening without that file could go back to the state before it without a word.

A store can also refuse with `StoreCorrupt` when every page is whole and a row in it is wrong. Then `ledger.sums` is not the reason, and moving it away does not help.

Take these steps in this order, and do not open the store before step 4. Most other `deve` commands open it, and start the host for that. "Start the host" below means any command that opens this store, for example `deve repo status`.

1. **Close the programs that use this store and stop the host,** and wait until its process is gone.
2. **Copy the store directory and both [logs](#logs),** and keep the copies. Look at the disk too: it may have returned bytes that were not written there.
3. **Look whether `ledger.sums` is in the store directory,** then run [`deve check`](#checking-a-store-offline), which leaves the store as it is.
   - **If the file is not there,** the host was killed before it could leave it, or could not write it, or an earlier start has used it up. Then no answer of the check can tell you whether your last edit is still there. The next start or `deve recover` is like one after a crash: it can go back by an edit without a word. If you have a backup, look at what it holds before you go on. An unreadable or malformed file is as good as none, and the check refuses it.
   - **If the check passes,** every page that the host remembered is whole. This does not say that the contents are the newest, for example if an older copy of the whole directory was put back. Go on with step 4.
   - **If it reports `StoreCorrupt` or `DerivedMissing`,** a page is damaged, or only a row that can be rebuilt is wrong or missing. The code does not tell which. Go on with step 5.
   - **If it reports `StoreIo`,** the check itself could not read the store or write its private copy. That says nothing about the contents. Look at the disk, the access rights and the temporary space, then run it again.
4. **Start the host.** If it refuses with `StoreCorrupt` or `DerivedMissing`, go on with step 5. If it starts and later stops with `StoreCorrupt` again, do not go round once more: a row may be wrong that neither the check nor a start looks at. Copy the directory again and go on with step 5.
5. **Run `deve recover`** ([below](#rebuilding-the-derived-tables)), then start the host. It mends the rows that can be rebuilt. It refuses when it meets a damaged page. Run it once. Go on with step 6 only if it still reports `StoreCorrupt` or `DerivedMissing`, or the host does, at the start or later. Any other code, for example `DeviceKeyUnavailable`, does not say that the contents of the store are wrong. Then leave the store as it is, remove the cause that the code names and start again.
6. **Do one of these two, not both:**
   - **Restore a backup,** [as below](#restoring-a-backup). You lose what came after it.
   - **If you have none, or it is too old,** and `ledger.sums` is there, first make sure that `ledger.redb` is the file that the host last used in this directory. If somebody, or a backup program, has put an older `ledger.redb` there alone, `ledger.sums` refuses it for that reason. Without `ledger.sums` the host would then start with the old contents, and **everything after that copy would be gone,** not only the last edit. If you are not sure, leave the file where it is. If you are, move **only that file** out of the store directory and start once. The host checks the whole ledger and takes the last commit that is whole. **This can cost the last confirmed edit,** and nothing will say so. Look at the documents you edited last. It can still refuse with `StoreCorrupt`: if the damage lies in older data, if the last commit is one that the ledger does not go back from, as after a clean shutdown, or if a row is wrong in whole pages. Then only a backup helps.

The damage may also lie in a part of the file that is not in use, or `ledger.sums` may remember a wrong read. Then moving the file away costs nothing, but you cannot tell from outside.

Do not interrupt a start or `deve recover` on such a store. A process killed in between can leave it without `ledger.sums`.

## When the files disagree

The ledger is `ledger.redb`. After a clean shutdown, or after a host that found a changed page, you will usually see `ledger.sums` beside it. It holds the checksums the host uses to detect changed pages. Opening consumes the file. If it is missing, unreadable or damaged, the next start checks the ledger in full and can take longer. A file called `.ledger.sums.tmp` left by an interrupted shutdown is ignored.

A complete checksum file that disagrees with the ledger's size or header stops both startup and `deve recover` with `StoreCorrupt`. Keep a copy of the directory as found. If the files may have been damaged, restore a known good backup. Rebuilding derived tables cannot repair a damaged ledger page.

If you know the ledger is the one you want and the checksum file is stale, for example because you copied only the ledger over another store or opened it with an older build, stop the host and move **only `ledger.sums`** out of the working directory after making that copy. Start once more. A full check may select an earlier complete commit. It cannot prove that the last acknowledged write survived. This can also happen after a crash.

## When the host does not start

If the command reports `HostStartTimeout` with `ConnectionLimit`, the last attempt reached a running host that had no place for another connection. The host returns HTTP 503 before it hears which store is asked for. The command waits and retries up to its start deadline. Close any clients you no longer need, let large writes finish, then try again. Even a client that has already disconnected can occupy a slot until the host processes the close.

The command prints the code and exits 1. After `StoreCorrupt` or `DerivedMissing` it adds what to do, for example:

```text
deve repo status: DerivedMissing
copy the store directory, then run `deve recover --store '/path/to/store' --repo <hex>`
```

## Checking a store offline

The store must be closed: wait a minute after its last use, or stop the
host. The check makes a private copy of the ledger, so it needs
about that much space in the temporary directory. The variable `TMPDIR`
chooses the place, which must lie outside the store. On many Linux systems
`/tmp` is kept in memory: for a large ledger name a directory on a disk,
as in `TMPDIR=/var/tmp deve check …`. Run

```bash
deve check --store <dir> --repo <hex>
```

The command locks the original for reading and keeps every file in place.
It verifies all the block checksums in `ledger.sums` when present. It
checks the committed pages and the repository identity and tables on a
private copy. A successful check exits with 0. After a crash the copy
may open at an earlier commit. A pass cannot tell you whether the last
edit survived or whether all application data agree.

On refusal the command exits with 1 and reports the reason on stderr.
If only the output fails, stderr says that the check passed. The exit
code is still 1 because the result could not be delivered.
For `StoreLocked`, the store is still open. Close its clients or stop the host. For `PinMismatch`,
check the path and repository ID. For `StoreIo`, check read access and
temporary space. An unreadable or malformed checksum file fails this
diagnostic even if startup could proceed without it. For `StoreCorrupt`,
preserve the directory and see [When a store stays closed](#when-a-store-stays-closed)
and [When the files disagree](#when-the-files-disagree).
An argument error exits with 2.

## Rebuilding the derived tables

A store holds primary data, the signed operations and the receipts, and tables derived from it. `deve recover` rebuilds every derived table and changes no primary row.

1. Stop the host.
2. Copy the store directory. Opening a store can rewrite its header.
3. Check the path and the `RepoId`, since the command opens the store for writing, and run:

```bash
deve recover --store <dir> --repo <hex>
```

It exits 0 after a rebuild and 1 with a code otherwise, `StoreLocked` while a host has the store open.

**A success does not prove that the primary tables are whole.** A damaged row that the rebuild does not read, such as a page of a receipt, is found only when it is read. If the same error returns, restore a backup.

## Backing up

Stop the host and use [`deve backup`](cli.md#export-backup-and-restore) for a checked ledger copy. To preserve a damaged store as found, copy the whole store directory into an empty folder. Include `ledger.sums` if present. Run no `deve` command on the store until the copy is done. Copying live files under a running host can mix commits.

## Restoring a backup

1. Stop the host.
2. Move the damaged store directory aside. Do not delete it.
3. Put the entire copy in a new, empty directory at the same path. The host knows a store by its real path.
4. Start the host.

**What came after the backup is gone.** The restored store numbers its commits from where the copy stood, so the numbers of the lost writes are used again. A client that resumes a stream is told that its position no longer matches and takes a new snapshot. How repositories that sync with each other deal with reused numbers is Phase 5's question.

To recover the repository's identity as well, see [Recovering a repository identity](identity-recovery.md).

## Removing a repository from this machine

There is no command for it yet. You delete the repository's directories yourself.

**The history in the store is gone with it.** If you may want it again, make a backup first and keep the root file or the paper card. Copies on other machines stay, and so do this device's grants in them.

1. Look for requests that are not finished, with `deve request list --store <dir>`. Finish or give up each one, with `deve request resend` or `deve request abandon`. An entry that stays would name a store that is gone.
2. Stop the host.
3. Find the repository's configuration directory while the store is still there. It is `repos/<name>` under the state root, and this prints the name:

```bash
printf %s "$(realpath <dir>)" | shasum -a 256
```

4. Delete the store directory and that configuration directory, and nothing else under `repos/`.

**Do not delete** `device/` and `unlock.lock` in the state root: every repository on this machine uses them. `rejected/` and `drafts/` hold the texts that hosts refused, for all repositories together. Their names do not say which repository they belong to, so look into a file before you delete it. Files that you made with `deve checkout` are yours and lie where you put them.
