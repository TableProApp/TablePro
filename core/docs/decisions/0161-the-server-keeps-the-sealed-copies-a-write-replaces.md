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
- **At most 10 versions and 4 MiB per item,** the oldest going first. One answer then fits the size of a page.
- **At most one version in 10 minutes from one person's edits.** An edit keeps no copy when its writer also wrote the copy it replaces and the item's newest version was kept less than 10 minutes ago. Otherwise saving often would push everything else out. An edit of someone else's copy always keeps it.
- **A deletion and a restore always keep the copy they replace,** whoever wrote it and however recently. The server can't tell either from an edit, so the app says so: the change carries `keep_replaced`. The server never skips the copy for such a write.
- **An app sends `keep_replaced` only to a server that lists `record_versions`** (Reading, below), and checks that when it sends, not when the change is made. A server refuses a member it doesn't know, so on an older one the whole push would fail.

### Reading

- **`GET /v2/sync/scopes/{scope}/records/{kind}/{id}/versions`** answers every version, newest first. It needs what a pull needs, so a Viewer can read it.
- **The app opens each version under the `kv` it names,** through the ring. It is only shown: it touches no floor, base or store, since its revision is below the floor and an ordinary pull would refuse it as `keys.stale`.
- **A body that isn't sealed or doesn't open** is listed as unreadable, with no content.
- **The scopes body lists `record_versions`** among its capabilities. An app that doesn't see it offers no history.
- **Who and when are the server's word.** It can leave a version out or put a wrong name or time on one. It can't make up content without the key.

### Restoring

- **A restore is an ordinary sealed write** of the old fields at the next revision, on the current tag. It needs a role that writes. It carries `keep_replaced`, so the text it replaces is always a version. Conflicts work as always.
- **A deleted item comes back the same way,** as its last text was kept when it was deleted.
- **An old host or tunnel waits for approval on every other computer,** as any changed destination does. The password has to be typed again when the old address differs from the current one.
- **An item whose folder is gone** lands at the top level.

### When versions go

- **A rotation changes nothing.** The ring opens the older versions.
- **A restart with no ring deletes the vault's versions** in the same transaction, since nobody can open them. A restart whose signer still held the key comes with a ring and keeps them.
- **Clear History on an item** deletes its versions. Only an Owner or Admin can, with the proof and the interactive sign-in an item write needs.
- **Deleting a vault, or its team at the purge,** deletes them.
- **A move takes no history along,** as the target has another key. The versions stay in the vault it left, and the app says so before the move.

## What this changes in earlier records

| Where | Change |
|---|---|
| 0051, Protocol | One path to read an item's versions, one to clear them, `keep_replaced` on a change, and the `record_versions` capability |
| 0152, Keys over time, A restart | With no ring, the server deletes the vault's versions too |
| 0152, What stays readable | Also how many versions an item has, and the size, writer, device and time of each. `keep_replaced` shows that a write is a deletion or a restore |

## Consequences

- Someone who joins later can read the older versions, as the ring already lets them read items sealed before they came. The docs have to say it.
- Editing a secret out of a query, or moving the query out, doesn't remove the old text. Clear History does, except from backups until those expire.
- Someone who kept an old key and gets at the server's data can read the versions sealed under it, as they can the items.
- A query of about 1 KB takes about 2.8 KB as a sealed, padded row. 200 queries with 10 versions each are about 5.6 MB. The server logs the table's size per team from the first day, and a cap per vault can follow.
- An app from before this sends no `keep_replaced`. When its person edits and then deletes within 10 minutes, the last edit is lost and the version before it stays.
- A vault that isn't encrypted has no history.

## Alternatives considered

- **The 10 minutes for every write, deletions too.** Someone who edits, edits again two minutes later and deletes would lose the second edit.
- **The app uploads each version.** That doubles the traffic, and an older app that edits would leave a gap.
- **Versions as records of their own kind.** Every device would pull all of them, and the server would have to be told which ones to drop.
- **History only on each computer.** It misses teammates' edits made while the computer was off, and a new computer has none.
- **Seal old versions again after a rotation.** The ring makes it unnecessary, and it would not take back what someone already read.
- **Plaintext history for vaults that aren't encrypted.** It would leave readable copies on the server after the vault is encrypted.
