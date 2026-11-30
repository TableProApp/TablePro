# 0081: A sign-in on a new device row takes over the state file its last row left

- **Status**: Accepted; amends 0054 and 0056; the erase of keys no key table names amended by 0087; the owed team steps a file keeps and moves with amended by 0100
- **Date**: 2026-11-29

## Context

[0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md), The state file, names a TablePro Sync file by the sign-in key and the account, and binds it to the device row it was made for: the engine refuses it for any other. [0056](0056-end-to-end-keys-per-account-and-device.md), Keys, ties device keys to (origin, account, device row), and Erasing says a sign-out the server causes, `device_removed` included, erases nothing.

Since E2E F33 a device told `device_removed` signs out at once. The row is gone on the server, so its next sign-in to the same account gets a new row. Its file still names the removed row, and every call answered `sync.state.wrong_identity`: Sync Now, the key screens, Team Library, and Sign Out's key erase and Team Library delete. Nothing the device or the person could do cleared it (E2E F36). The same happens after another device's reset removes the row, or after a row the server dropped while this device was signed out.

## Decision

- **A new row of the same account takes the file over.** When the service engine starts and the file at its place is bound to another row of the same origin and account, it:
  1. opens the file under the row it is bound to, so the MAC and anchor checks run as on any open;
  2. erases that row's keys as Sign Out does: its device keys, the account keys of every `av` from 1 to its own pin's and of each own certificate the key tables hold, the reset keys `key_pending` names, then the key tables, with every scope's cursor cleared so each pull starts from a snapshot. It sends no revoke, since the sign-in it holds proves only the new row. Sign Out takes the same `av`s: a file repaired from its checkpoint keeps the pin but no older certificate;
  3. binds the file to the new row in one commit, which a file that still holds key rows refuses;
  4. opens it under the new row.

  Each step can run again after a crash. Sign Out's record of what it erases is the same, so an erase cut off finishes at the next start.
- **The sync tables stay.** Bases, standing, held and deferred changes, the outbox, approvals and conflicts describe the account's records, not the row. The person's unsent edits, personal and Team Library, are judged against the same bases and go up from the new row: Team Library ones once it syncs, personal ones once the device is approved.
- **The device joins as a new one.** With its key tables empty it asks another device or the recovery key for approval, as after Sign Out (0056, Sign Out).
- **Only the account's own rows.** A file at that place bound to another provider, server or account stays refused with `sync.state.wrong_identity`.
- **The server's signal still erases nothing.** `device_removed` locks the device and signs it out, as before. The erase happens at the person's next sign-in, when the server has given this device another row, and the old row's keys can no longer serve: 0056 refuses a removed device's key device on another row.

## Consequences

- A Mac or Windows device stuck on `sync.state.wrong_identity` after a removal heals at its next start while signed in, with no step by the person beyond the approval.
- A server that answers `device_removed` falsely and then gives a new row can make the device erase its keys and ask for approval again, as Sign Out would. It gains nothing it could not get by refusing the device: the approval or the recovery key re-establishes the account's keys, and the approver's trust plaintext its pins (0056, Approving a device).
- Key state never crosses rows: the file moves only once its key tables are empty.
- A file put back from a copy older than its anchor is repaired from the checkpoint, which keeps no `key_pending`. Keys of a reset that row proposed then stay in the device store, as they do after Sign Out on such a file, since the device store lists no items by account.
