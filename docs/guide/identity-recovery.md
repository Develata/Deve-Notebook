# Recovering a repository identity

Verify the repository's `RepoId` through an independent channel first. Keep the original backups and work in a new private directory. Recovery needs two sources. The root file and its passphrase, or a complete paper card, restore the identity that issues grants. To recover the operation history and request receipts, you also need a backup of the repository's ledger.

## Commands

| Below | Command |
|---|---|
| Create mode of `init` | `deve init --store DIR --root FILE` |
| Adopt mode of `init` | `deve init --store DIR --root FILE --adopt REPO` |
| Restore from a file | `deve root restore --store DIR --repo REPO --root NEW --from BACKUP` |
| Restore from a paper card | `deve root restore --store DIR --repo REPO --root NEW --card` |
| Show the card again | `deve root card --store DIR --root FILE` |
| The drill | `deve root drill --store DIR` |
| Give a device rights | `deve grant --store DIR --root FILE --device KEY --author PERSON:person:NAME --author new:external_editor --caps text,tree,undo_own,undo_any,anchor --label DEVICE` |
| Revoke every right of a device | `deve revoke device KEY --store DIR --root FILE` |
| Revoke one grant | `deve revoke grant GRANT --store DIR --root FILE` |
| Which grants there are | `deve identity grants --store DIR`, with `--grantee KEY` for one device |

- `REPO` is the `RepoId` that you know from an independent source. `FILE` and `NEW` must lie outside the store and outside the state root (`~/.deve`, or `--state-dir`).
- Passphrases and the card are asked for on the terminal. A script gives a passphrase with `--passphrase-fd N` (`--from-passphrase-fd N` for a backup's), and takes the card of `init` with `--card-fd N`.
- An `init` that was stopped is run again with the same arguments. It never makes a second first grant.
- `KEY` is a device's whole public key. `deve init --adopt` prints it on that device. `PERSON` is the `ActorId` that the person has already, or `new` for somebody who has none.
- `grant` shows whom it is for and what it lets them do, and signs after a `yes`. A script with `--json` is not asked.
- `--lease SECONDS` makes a grant that ends by itself, that long after it was made. The host's clock decides when that is.
- A `grant` or a `revoke` that was stopped is run again with the same arguments. It then gives the result of the first one, and stops. Run it once more only if you want another.
- `revoke device` is one request or none. If a device has too many grants for one, it says `RevocationTooLarge`, and `--batch` revokes them in parts. Until it ends, the device keeps the rest of its rights. A stopped one goes on when it is run again.
- `RevocationLost` means that a revocation had its receipt, and that the ledger was then put back to a state before it. The device has the rights again that the command names. Find out who restored the ledger, and revoke the device again.

## Lost machine

1. Retrieve a closed or consistent ledger backup from an independent source. Restore it to the target store directory. If the original configuration survives and contains `init.request`, keep the store directory's real path as recorded there.
2. Restore the root file in a trusted directory on the new machine. For a file backup, use §A's file restore operation with a source file in another directory. Supply its original passphrase, the independently verified `RepoId` and the passphrase for the new file. For a paper card, supply the version, all 24 words, the nonce and the printed `RepoId`. Also supply the independently verified `RepoId` and a new passphrase. Keep the source file. If the destination holds another identity, choose a new destination.
3. Run `init` in adopt mode with the trusted `RepoId`. It publishes the trusted pin and descriptor, and a marker that this repository exists already. From then on `init` never begins a new ledger from this configuration. It then reaches the repository's host over the restored ledger, starting one if none runs. It returns the local device's public key, whether it has a live grant, and the author it can bind. If it has a grant and no one author, `deve identity grants --grantee KEY` shows whom its grants name. If they name several, another grant does not help: revoke those that are not wanted. If they name external editors alone, a grant that names the person helps. If the old configuration still holds `init.request`, it also returns the first grant's person ID and operation ID and whether that grant is admitted, or says that the record could not be read. Verify a known operation and its original request receipt.
4. If the device key was also lost, verify the new device's public-key fingerprint through an independent channel. Find your original person `ActorId` in the restored ledger's admitted grants. If there are several candidates, the owner verifies the ID. Use the root key to grant the new device access under the same person ID, and under a new external editor for the edits that are made in its files. Revoke every live grant of the lost device with `deve revoke device`. It ends with a look at what that device has left: revoke each grant that it names with `deve revoke grant`, and settle each request that it names before you revoke the device again.
5. Submit a write with the new device and verify the receipt in its namespace. If you revoked in parts with `--batch`, check that the command ended: until then some grants are live.

If you have only the paper card or the root file, you can confirm that the identity was recovered and the history is still missing. Keep what you have and look for a ledger backup.

## Lost passphrase

Restore from the complete paper card and an independently verified `RepoId`. Write an encrypted root file at a new location with a new passphrase. Open it and verify that it gives the original identity. Keep the old file. The old ciphertext alone cannot recover the root key.

## Lost paper card

Run `deve root card` with the passphrase on a trusted device. It opens the root file, verifies the pin and descriptor, and shows the card. Copy the entire card, and answer `yes`, which clears the screen. Then answer `yes` to check the paper, and enter the version, all 24 words, the nonce and the printed `RepoId` from the handwritten copy. `deve root drill` makes the same check at any later time, without the root file. A successful drill verifies only that entry. If someone may have taken the old card, follow the next section.

## Copied paper card or exposed root file and passphrase

Someone with a copy can issue root grants too. The v1 root identity cannot be rotated.

1. Run create mode with new configuration and store directories. Generate a fresh root seed, key and nonce. Verify the new root public key and `RepoId`. Copy the new card and do the independent drill.
2. The owner selects verifiable, trusted content and moves it to the new repository. The old signed history belongs to the old repository.
3. Independently verify each device fingerprint and issue new grants in the new repository. Share the new `RepoId` with users through a trusted channel.

## Interrupted initialization

| Result | Owner action |
|---|---|
| Interrupted before the card was shown, card presentation declined, or receipt lost | Retry with the original configuration and store directories. If the first grant has yet to commit, the retry shows the card again and uses the frozen request bytes. If a matching committed receipt exists, verify it directly. |
| `InitLedgerNotEmpty` | This configuration cannot start this ledger. The store may hold only a rejected request or a waiting claim. Verify the backup and pin, then adopt with the trusted identity. Run grant if the device needs access. |
| The first grant was rejected: `init` prints a rejected receipt and stops with its code | No version of Deve is known to make such a grant. Keep the printed receipt and report it. Then run `deve init --recover-rejected --store DIR --root FILE`. It keeps the old record, adds a new first grant behind it as `init.recovery.1`, and sends nothing. Run `init` again to send the new one, after the card. If the new one is rejected too, the same two steps add `init.recovery.2`. |
| `InitNotRejected` | `--recover-rejected` is only for a request that was rejected. Run `init` without it. |
| `InitNoRecord` | `--recover-rejected` found no first request here. A configuration with a `repo.pin` alone, without an `init.request` and without a `repo.adopted`, can be a creation that was stopped early, or an adoption by an older build, whose ledger exists. The files do not tell which. Run `init` only if you know that no ledger was ever begun with this root file. Otherwise restore that ledger, then adopt. |
| `InitDeviceChanged` | The answer names the first grant in the record: the person ID, the operation ID, and whether the ledger has admitted that grant. Use adopt mode to create or open the local device key. Use the record's person ID only if the grant is admitted. If it is not, or the answer could not tell, verify the person's identity in the restored ledger's admitted grants before granting the new device access. Create mode for this configuration will keep reporting the device change. **If the ledger has no grant at all,** `deve grant` cannot work (`NotInitialized`), and neither mode of `init` goes on from here. The first request was made for a key that is lost, and was never committed in this ledger. Only if independent evidence proves that it was never sent to any other copy of the ledger, set the whole configuration directory aside, keep it as a backup, and run create mode again with the same root file. |
| `InitInstanceMismatch` | Verify the real store directory. Move the original ledger back to its recorded location, or restore it from an independent backup. |
| `RepoConfigCorrupt`, `InitRecordCorrupt` | Preserve the files as found. Restore the trusted configuration or adopt in a new configuration with an independently verified identity. If `init.request` exists and the pin is missing, the owner must independently verify the repository ID in the record. |
| `LedgerLost`, and the configuration has a `repo.adopted` | You adopted this repository, and its ledger is missing or has nothing in it. Restore the ledger backup, then adopt again. Do not remove `repo.adopted`: without it `init` would begin a second history under the same `RepoId`. Only if independent evidence proves that this repository never had a grant, set the whole configuration directory aside, keep it as a backup, and create again. |
| `LedgerLost`, without a `repo.adopted` | Restore the ledger backup, even if it holds only metadata. Once the record was saved, the machine could have stopped before sending or after commit but before receiving the receipt. Set aside and keep a backup of `init.request` and create again only if independent evidence proves the original request was never sent. Otherwise, mark the old history as unknown. |
| `IdentityNeedsRestore` or an identity conflict | Restore the matching root file using the independent pin. Keep any files for other identities that you find. |

If the configuration and ledger are both lost and the root file survives, the files look the same as just after root file publication, before the pin was written. Create mode will make a new ledger and a new first grant under the same `RepoId`. Restore the ledger first, then adopt. **Restore the ledger and the configuration to the same time.** If both are older than what happened last, `init` and the other commands take up requests again that had their result already. Before you run `init` on such a pair, look for a later copy of either, and compare `init.request`, each `init.recovery.N` and the receipts that you kept. If a committed first grant was later revoked, a retry in create mode still returns the original committed receipt. Check the grants that are still live to determine current access.

## Owner's manual checks

- [ ] Verify the pin and the new device fingerprint through an independent channel.
- [ ] Enter the real passphrase on a trusted device. Copy the real paper card by hand, put the displayed card away, and enter the full handwritten copy.
- [ ] Keep an independent, restorable ledger backup. Verify a known operation and receipt.
- [ ] After an exposure, the owner selects and moves trusted content and shares the new repository ID.
- [ ] Record only the date, software build ID and public `RepoId` for the drill. Keep the words, seed and passphrase under the owner's control.

P4b's automated drill uses public L0 material and a temporary redb store. It checks identity, grants, a known operation and its receipt. The owner still needs to verify the real material and any content migration by hand.
