# 0097: Each OS user on one machine gets a device row of its own

- **Status**: Proposed; amends 0016, 0026, 0047 and 0056
- **Date**: 2026-11-29

## Context

A machine ID names the machine, not the person using it: the SHA-256 of the hardware UUID on the Mac ([0047](0047-the-apple-apps-sign-in-through-the-core.md)), an HMAC of `/etc/machine-id` on Linux ([0016](0016-tablepro-accounts.md)) and of `MachineGuid` on Windows ([0026](0026-the-windows-app-signs-in-through-the-ffi.md)). iOS makes 32 random bytes per install. The server keeps one active device row per account and machine ID: `POST /v2/devices` updates the row it finds. A license slot belongs to a row, and an entitlement names both the row (`dev`) and the machine (`mid`). An offline file is bound to the machine.

[0056](0056-end-to-end-keys-per-account-and-device.md) binds one key device to a row, and approving a key device on a row replaces the one it held. Each OS user has their own Keychain, secret store and data folder, so two OS users on one Mac signed in to one account each make their own device keys on the same row. Approving one leaves the other's key device off the row. That device locks and asks for approval again, which then locks the first. The E2E rig met this and works around it with a Debug-only device profile that changes the machine ID.

A machine ID per OS user would fix the keys but change what the machine ID means. Each OS user would take a license slot, an offline file would no longer open for the machine's other users, and an existing single-user machine would need to keep its old ID, which a build can't tell apart from a second user's without state shared across users.

## Decision

- **The machine ID stays per machine** on every platform. License slots, the entitlement's `mid` and offline files keep their meaning.
- **An install ID per OS user.** Each app keeps 32 random bytes in its secret store, readable only by this OS user on this device: a device-only Keychain item on the Mac, the Credential Manager on Windows and Secret Service on Linux. iOS sends its existing machine ID, already one per install. The core takes it in `AccountConfig` and sends it, as 64 hex characters, with `POST /v2/devices`, only to a server that says it takes the member: `DeviceRegistration` refuses members it does not name (`additionalProperties: false`), so an older server, a company server included, never sees it and keeps one row per machine as today.
- **A row per account, machine ID and install ID.** The server registers a row per account, machine and install. License slots count machines: a second row of a machine that already holds a slot takes no slot of its own, and an account's device limit counts machines.
- **Existing rows stay.** A row with no install ID is taken by the first registration from its machine that sends one. It keeps its id, its key device and its slot, so a single-user machine keeps the row it has. A second OS user's registration then makes a row of its own.
- **A sign-in that predates the install ID.** The account registers only when it holds no device row, so a sign-in that already holds one registers once more with its install ID when it first reaches a server that takes it, and keeps whether it did beside the account file. The first OS user to do so takes the row. For the other, the server would need a new row, but `POST /v2/devices` refuses a sign-in already bound to another device, and a token family never moves between rows. The server answers with a typed refusal, and the app signs out, keeping the data, and asks the person to sign in again. The new sign-in gets a row of its own, the state file follows to it as [0081](0081-a-sign-in-on-a-new-device-row-takes-over-the-state-file-its-last-row-left.md) says, and the device is approved again.
- **Older builds.** A build that sends no install ID gets the machine's row with none. Once a newer build took that row, it makes a new row with none, which its own newer build takes later through the step above.
- **Names.** Both rows carry the computer's name. The device list and the approval sheets tell them apart by when each was added. No OS user name leaves the machine.

## Rationale

The fix has to give each OS user their own key device without changing what a machine is for licensing. A per-user install ID beside the machine ID does that, and the server's adoption rule keeps every existing row as it is. A machine ID per user, the other client-only fix, changes license slots and offline files, and can't keep a single-user machine's row after a sign-out without state that crosses OS users.

## Consequences

- Two OS users on one machine, signed in to one account, sync side by side, each with its own key device, and share one license slot.
- On a machine where two OS users already share a row, whichever registers with an install ID first keeps it; the other signs in again and is approved again on a new row. The row's key device is whichever was approved last, so the user who keeps the row may still need its approval.
- A machine's rows show twice in the device list, one per OS user, with the same name.
- The server needs a migration (the install column, the unique index on account, machine and install, slot counting by machine) before any client sends the member.

## Open before acceptance

- How a server says it takes the install ID: a version the license or discovery names, or a capability member.
- The typed refusal's code, and its wording on each platform.
- The maintainer's call on counting slots by machine rather than by row.

## Alternatives considered

- **A machine ID per OS user** (SHA-256 of the hardware UUID and the user's id). Each OS user takes a slot, an offline file stops opening for the machine's other users, and a single-user machine keeps its row only while its account file remembers the old ID.
- **Several key devices on one row.** It changes 0056's model, where a row, its token family, its DPoP key and its key device are one device, and removal, Sign Out and approval all act on that one.
- **One OS user per machine.** The app would refuse a second OS user's sign-in, which needs state shared across users and leaves a real setup unsupported.
