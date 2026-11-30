# 0084: The Mac's readings of providers, settings and account keys are settled

- **Status**: Accepted; amends 0054, 0056 and 0066
- **Date**: 2026-11-29

## Context

The Mac lanes M5b-1 (provider picker and moves), M5b-2 (settings adapter, the Keychain following the provider), M5c-1 (account keys) and M5c-2 (team keys) read places where [0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md), [0056](0056-end-to-end-keys-per-account-and-device.md) and [0066](0066-the-state-file-keeps-refused-changes-and-per-kind-refills-and-the-engine-rulings-are-settled.md) leave a choice to the app or say what the Mac does not do. They shipped with the Mac chain, #4685. [0073](0073-moves-the-account-choice-and-the-policy-gate-are-settled.md) took the forced provider readings, and [0074](0074-the-state-file-refills-the-device-store-and-the-key-readings-are-settled.md), QR and words, took M5c-2's. The rest go here, checked against the Mac's code on main. 0054, 0056 and 0066 are Accepted, so they change only their Status lines.

## Decision

### Providers (0054, Providers)

- **The provider key's reader and writer ship in one release.** 0054 had the reader ship a release first. A build before the key reads only `enabled`, which is false on TablePro Sync, so it sees iCloud off and does nothing. A build that turns iCloud on writes `enabled`, and `enabled` wins over the provider at the next read, so a provider an older build left behind never holds.
- **The Keychain on TablePro Sync** gives each iCloud Keychain item a device-only copy, as 0054 says. A read takes the device item. Until every iCloud item has its copy, a read falls back to the iCloud item only for a secret not removed on this Mac; after that it never falls back.
- **Delete iCloud Data** is offered only while the provider is not iCloud and the policy (0055) leaves iCloud among the choices.

### Settings (0054, Rules for both providers; 0066, Settings)

- **A category goes up only once this Mac saved it.** A category never saved here reports no document.
- **What the stores can't keep as sent goes back as sent.** A theme this build can't read, an option a newer build added or a value this build reads another way goes back to the engine as the pull sent it, until the person edits it here. This extends 0066's rule for a category the registry does not name.
- **`apply` returns once the stores wrote**, and a UserDefaults write counts as durable then.

### Account keys (0056, The recovery key, Approving a device, Removing a device and Sign Out)

- **Show Key Again.** The check step can go back to the new recovery key until the flow sees its push succeed. After a push whose answer was lost, the key still shows, though the server may already hold it. That is the Mac's reading of "Shown once".
- **Copy and print.** The recovery key can be copied, as the concealed pasteboard type clipboard managers skip, or printed.
- **Taken elsewhere.** When another of the person's devices answered an approval request first, the sheet names the requesting device and says "another of your devices", since the core gives no name for the approver.
- **The person's own account** shows as "You" in the removal review and can't be marked for removal.
- **Sign Out with no key engine.** `sync.unimplemented` from the key erase reads as nothing to erase: such a build holds no key device.
- **A member's QR.** The Mac shows this device's own code. It reads another person's code through Continuity Camera with Vision's barcode detection, so the app needs no camera entitlement. The six words stay the main path.

## Consequences

- A secret deleted on TablePro Sync can come back from its iCloud item after a downgrade or a move back to iCloud.
- A power loss or kernel panic after `apply` and before cfprefsd writes can lose a pulled setting, and the old local value then goes up as an edit.
- No build ever reads the provider key without also writing it, so the reader-only release 0054 planned never ships.
- A recovery key copied to the pasteboard stays there until something replaces it. Clipboard managers that honor the concealed type don't keep it.
