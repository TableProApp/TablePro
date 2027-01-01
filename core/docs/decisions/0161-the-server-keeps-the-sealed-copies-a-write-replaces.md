# 0161: The server keeps the sealed copies a write replaces, as an item's history

- **Status**: Accepted; amends 0051 and 0152
- **Date**: 2026-12-29

## Context

- With one copy of a query that every Editor changes ([0157](0157-a-vault-is-a-team-scope-and-queries-move-into-it.md)), a bad edit or a deletion reaches the whole team. Nobody can get the text back.
- The server stores each item as one row and overwrites it. In an encrypted vault the row it overwrites is already sealed under a key the ring still opens ([0056](0056-end-to-end-keys-per-account-and-device.md), Ring).
- The Mac keeps local versions of personal queries. They are not part of this.

## Decision

The server keeps the sealed copy that a write replaces. Apps upload no version, and there is no new key or format.

### What is kept

- **Items of an encrypted vault, sealed only.** The replaced copy is stored in the transaction that replaces it: scope, kind, record id, version, sealed body, writer, device and time.
- **Never kept:**
  - a copy from before the vault was encrypted, which is any row at or below `sealed_from`, whatever it looks like. So a conversion leaves no plaintext behind;
  - `key.*` objects and the marker;
  - `secret_envelope`, so a password someone removed doesn't stay.
- **At most 10 versions and 4 MiB per item.** Past that, copies out of bursts go first, then the oldest of the rest. The newest always stays. A copy is out of a burst when its writer has a next one both written and kept less than 10 minutes after it, whoever writes now. So a burst, even with `keep_replaced` on each write, costs its own copies and leaves the ones from before it.
- **At most one version in 10 minutes from one person's edits.** An edit keeps no copy when its writer also wrote the copy it replaces and the item's newest version was kept less than 10 minutes ago. Otherwise saving often would push everything else out. An edit of someone else's copy always keeps it.
- **A deletion and a restore always keep the copy they replace,** whoever wrote it and however recently. The server can't tell either from an edit, so the app says so: the change carries `keep_replaced`. The server never skips the copy for such a write.
- **An app sends `keep_replaced` only to a server that lists `record_versions`** (Reading, below), and checks that when it sends, not when the change is made. A server refuses a member it doesn't know, so on an older one the whole push would fail.

### Reading

- **`GET /v2/sync/scopes/{scope}/records/{kind}/{id}/versions`** answers every version, newest first. It needs what a pull needs, so a Viewer can read it.
- **The app opens each version under the `kv` it names,** through the ring. It is only shown: it touches no floor, base or store, since its revision is below the floor and an ordinary pull would refuse it as `keys.stale`.
- **A body that isn't sealed or doesn't open** is listed as unreadable, with no content.
- **So is one out of order.** Each write goes one revision up, under the same key or a later one, and both numbers are sealed in. When two copies stand the wrong way round, or one stands twice, the app believes neither. An old text passed off as a newer version shows only that way: alone, or with the copies that contradict it left out, it goes unnoticed.
- **Nothing is kept on the computer.** Offline, the app says that history needs the network.
- **The scopes body lists `record_versions`** among its capabilities. An app that doesn't see it offers no history.
- **Who, which device, when, and that the list is whole are the server's word.** Nothing signs them. A screen shows them as information, and builds no warning and no permission on them. The server can put a wrong name, device or time on a version, or leave one out, and no app can tell.
- **What a version says is sealed.** The server alone can't make it up, or show another item's or another vault's as this one's: the seal names the item, its kind and the vault. Someone who holds or once held the vault's key can, together with the server. A rotation shuts a removed person out of the items, not out of the history, since versions under an older key still open.

### Restoring

- **A restore is an ordinary sealed write** of the old fields at the next revision, on the current tag. It needs a role that writes. It carries `keep_replaced`, so the text it replaces is always a version. Conflicts work as always.
- **It brings back what was shown.** The app names the version by the digest of what it opened, reads the versions again and stops when that one isn't there.
- **A deleted item comes back the same way,** as its last text was kept when it was deleted. The sealed deletion it replaces then stands among its versions.
- **A restore replaces the copy that was shown.** The app gives back the digest of the vault's copy it showed beside the version. The core reads the vault first. When that brings another copy, it answers `sync.changed` and writes nothing. The app reads the history again and asks again. When the versions load but that read of the vault fails, or someone writes right after it, the core can't tell: the restore goes up as any edit does, merged member by member, and the person is asked where both changed the same one.
- **A restore still unsent when the app quits** goes up later as an edit, since the app doesn't store that it was a restore. The server may then leave out the text it replaces, when the same person wrote that less than 10 minutes before.
- **It is judged by the vault's copy, not by the computer's own.** The two differ while a colleague's new address waits for approval here or was refused. Restoring the old address then goes up over the new one, and that answers the review of that change. The same change made again asks again. A value the restore leaves as the vault has it stays in review, and the computer keeps its own.
- **A connection this computer never took is decided first.** It waits whole for approval here, or was refused. A restore of any version stops with `sync.team_library.needs_approval`, and a refused one is put up for approval again, as nothing else would list it. Otherwise a restore that changes only the name would bring in an address nobody here accepted. Once it is approved, the restore works.
- **It takes the place of an edit that hasn't gone up.** The app says so before it asks.
- **A restore that is dropped before it went up answers nothing.** What it had answered asks again, also what was refused before.
- **An old host or tunnel waits for approval on every other computer,** as any changed destination does. On the one that restores it doesn't, so its app shows the host, port, user and tunnel that change, old and new, and asks first. For a deleted connection this computer never had, it shows the whole address. A forged version could name a planted host.
- **The password has to be typed again** when the vault's is sealed for another address than the version's. The restore seals none of those for the old one. One typed on this computer for the old address, and not sent since the new address was in review, goes up with it. One a move left behind for the old address works there again.
- **An item whose folder is gone** lands at the top level.

### When versions go

- **A rotation changes nothing.** The ring opens the older versions.
- **A restart with no ring deletes the vault's versions** in the same transaction, since nobody can open them. A restart whose signer still held the key comes with a ring and keeps them.
- **A deleted item keeps its versions,** up to 10 and with no end date, so it can be restored at any time. They go with Clear History, the vault or the team, or a restart with no ring.
- **Clear History on an item** deletes its versions. Only an Owner or Admin can, with the proof and the interactive sign-in an item write needs. A deleted item stays in each computer's list of deleted items, with the last text that computer had.
- **Clear History on the vault** does the same for every item in one call, deleted ones too: `DELETE /v2/sync/scopes/{scope}/versions`. An app offers it only when the scopes body lists `clear_vault_versions`. It never goes through the items instead, as it would miss the deleted ones its computer never knew.
- **Deleting a vault, or its team at the purge,** deletes them.
- **A move takes no history along,** as the target has another key. The versions stay in the vault it left, and the app says so before the move.

## What this changes in earlier records

| Where | Change |
|---|---|
| 0051, Protocol | One path to read an item's versions, one to clear them, one to clear the vault's, `keep_replaced` on a change, and the `record_versions` and `clear_vault_versions` capabilities |
| 0152, Keys over time, A restart | With no ring, the server deletes the vault's versions too |
| 0152, What stays readable | Also how many versions an item has, and the size, writer, device and time of each. `keep_replaced` shows that a write is a deletion or a restore |

## Consequences

- Someone who joins later can read the older versions, as the ring already lets them read items sealed before they came. The docs have to say it.
- Editing a secret out of a query, or moving the query out, doesn't remove the old text. Clear History does, except from backups until those expire. That is the server's word too: a dishonest one can keep what it was told to delete. So a password pasted into a query has to be changed, not just cleared.
- An item moved to a place this account can't see can be restored here, and is then there twice.
- Someone who kept an old key and gets at the server's data can read the versions sealed under it, as they can the items.
- A query of about 1 KB takes about 2.8 KB as a sealed, padded row. 200 queries with 10 versions each are about 5.6 MB. The server logs the table's size per team from the first day, and a cap per vault can follow.
- An app from before this sends no `keep_replaced`. When its person edits and then deletes within 10 minutes, the last edit is lost and the version before it stays.
- A vault that isn't encrypted has no history.
- Someone who writes to an item over 50 minutes can still push out every older version, or over 20 minutes when each copy is near 1 MiB. Two accounts need about 30 minutes, or 10 near 1 MiB; ten accounts, or four near 1 MiB, do it in seconds. A copy under 10 minutes old can go when its own writer writes again within 10 minutes.

## Alternatives considered

- **The 10 minutes for every write, deletions too.** Someone who edits, edits again two minutes later and deletes would lose the second edit.
- **The app uploads each version.** That doubles the traffic, and an older app that edits would leave a gap.
- **Versions as records of their own kind.** Every device would pull all of them, and the server would have to be told which ones to drop.
- **History only on each computer.** It misses teammates' edits made while the computer was off, and a new computer has none.
- **Seal old versions again after a rotation.** The ring makes it unnecessary, and it would not take back what someone already read.
- **Plaintext history for vaults that aren't encrypted.** It would leave readable copies on the server after the vault is encrypted.
