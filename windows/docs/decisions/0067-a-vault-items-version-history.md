# 0067: A vault item's version history

- **Status**: Accepted; builds on [0031](0031-team-library-and-team-keys.md), [0046](0046-reviewing-changes-that-wait-for-approval.md) and [0066](0066-a-page-for-each-vault.md)
- **Date**: 2027-01-01

## Context

A server can keep earlier versions of a vault's connections, queries and folders ([core 0161](../../../core/docs/decisions/0161-the-server-keeps-the-sealed-copies-a-write-replaces.md)). The core says per vault whether there is a history and what this account may do with it. A restore is an edit: it goes out as any other, and can wait, conflict or be refused.

## Decision

- **Nothing shows without a clear yes.** `TeamLibraryModel.HistoryOf` is null while the access is unknown or unavailable, and the menus, the cards and the dialogs leave it out then.
- **One dialog for an item's versions.** It opens from the menu of a team connection or query, and from a vault's deleted items. It shows what differs from the vault's copy, or the whole version when there is no copy to compare with. It closes once this account no longer has the vault.
- **The vault's copy is read first.** A sync runs before the versions show, and again after the restore question. If the vault's copy changed in between, nothing is restored and the list shows again. The restore names the copy the person saw, so the core refuses it when a teammate wrote after that second read. A sync can fail over something this vault has no part in. The versions still show then, with a line that the vault's copy here may be out of date. Without the server the history says so and shows no versions.
- **The writer's name comes last.** The line starts with the app's own words and puts a device's name in quotes, so no name reads as this computer's own line.
- **The fields are the approval review's.** `SyncApprovalItems.Compare` makes the same rows, so a field added to the review shows here too.
- **A restore asks once.** For a connection the question always shows the whole address and every other setting of the version, changed or not. Only the name, the color, the icon and the timeouts are left out when they stay the same. What the core makes of a setting the version leaves out has a row too: localhost, safe mode off, no tunnel, and the encryption it connects with. It says whether a password has to be typed again, whether an edit not sent yet gives way, and whether the restore answers a waiting review.
- **A refusal leads to what settles it.** `ItemVersions.Next` maps each code to a step, and the dialog offers it as a button.
- **Clearing is a question of its own.** It is offered only where the access allows it. It says that it can't be undone, that computers keep the last version of a deleted item they had, and that a password typed into an item has to be changed too.
- **An ended plan reads and clears.** Restoring is an edit, so it stops with the others.
- **The vault's page holds the rest.** Deleted items and clearing the whole history stand on one card there, and on the team's card in Team keys while the team has no vault page.

## Consequences

- The writer, the device and the time of a version are what the server says.
- A field this build doesn't know stays as the vault has it when the version lacks it, as the core restores it. It shows at the vault's value and makes no difference between two versions. `ItemVersions.KnownMembers` follows the core's schema, and a test compares the two.
- A deleted item this computer never had is listed without a name.
