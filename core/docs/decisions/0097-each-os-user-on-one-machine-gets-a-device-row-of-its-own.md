# 0097: Each OS user on one machine gets a device row of its own

- **Status**: Accepted; amends 0016, 0026, 0047 and 0056; two Windows installs of one user, and which row the device list marks as this one, amended by [0166](0166-two-windows-installs-of-one-user-are-two-devices.md)
- **Date**: 2026-11-29, accepted 2026-11-30

## Context

A machine ID names the machine, not the person using it: the SHA-256 of the hardware UUID on the Mac ([0047](0047-the-apple-apps-sign-in-through-the-core.md)), an HMAC of `/etc/machine-id` on Linux ([0016](0016-tablepro-accounts.md)) and of `MachineGuid` on Windows ([0026](0026-the-windows-app-signs-in-through-the-ffi.md)). iOS makes 32 random bytes per install. The server kept one active device row per account and machine ID: `POST /v2/devices` updated the row it found. A license slot belongs to a row, and an entitlement names both the row (`dev`) and the machine (`mid`). An offline file is bound to the machine.

[0056](0056-end-to-end-keys-per-account-and-device.md) binds one key device to a row, and approving a key device on a row replaces the one it held. Each OS user has their own Keychain, secret store and data folder, so two OS users on one Mac signed in to one account each made their own device keys on the same row. Approving one left the other's key device off the row. That device locked and asked for approval again, which then locked the first. The E2E rig met this and works around it with a Debug-only device profile that changes the machine ID.

A machine ID per OS user would fix the keys but change what the machine ID means. Each OS user would take a license slot, an offline file would no longer open for the machine's other users, and an existing single-user machine would need to keep its old ID, which a build can't tell apart from a second user's without state shared across users.

## Decision

### The install ID

- **The machine ID stays per machine** on every platform. License slots, the entitlement's `mid` and offline files keep their meaning.
- **An install ID per OS user**, derived, not stored: HMAC-SHA256 keyed with `app.tablepro.TablePro.install` over the machine ID's 64 characters, a zero byte and the OS user as the system names it, as 64 lowercase hex characters. The user is the uid as decimal text on macOS, Linux and iOS (`getuid`), and the bytes of the SID the process token names on Windows. `InstallId::of_this_user` derives it in the core: the FFI's account settings for the Mac, iOS and Windows, and the Linux app's. iOS has one user, so its ID stays one per install, as its machine ID is.
- **Only to a server that takes it.** `DeviceRegistration` refuses members it does not name, so the core sends `install_id` with `POST /v2/devices` only to a server whose RFC 9728 protected resource metadata says `device_install_id_supported`. A company server's discovery reads it. For tablepro.app and a development stack, whose endpoints are compiled in, the core reads the same document once a run when a registration needs it; one that serves none takes none, and a server out of reach fails the registration as any call does. The Mac's license key exchange registers the device too, so it sends `install_id` as a form parameter under the same rule.

### The server

- **A row per account, machine and install.** One active row per account, machine ID and install ID, a row with none among them, so an app that sends none keeps one row per machine.
- **Existing rows stay.** The first registration of a machine that sends an install ID takes the machine's row that has none, if the install has no row yet. It keeps its id, its key device, its slot and its offline file, so a single-user machine keeps the row it has. Any other registration that sends one makes a row of its own.
- **Slots count machines.** A row of a machine that holds a slot takes it with no slot of its own and no email, and the machine frees the slot once its last licensed row goes. `device_limit_reached` lists the rows that hold slots.
- **The license key exchange** takes `install_id` and registers that install's row, as `POST /v2/devices` does.
- **Machine-wide calls.** A `/v1` activation registers the machine as an app that sends no install ID does. A `/v1` check-in or deactivation and an offline file from the portal act on the machine's row with no install ID, else its oldest.
- **The typed refusal.** A sign-in bound to another row than the one its registration names is refused with 403 `sign_in_elsewhere`, and nothing is stored. It was `forbidden` before.
- **Registrations of one account wait for each other** on the account's row, since an upsert handles a conflict only on the key it names.
- **Two releases.** The first adds the column, its check and the new key, and moves the upserts to it; the second drops the key on account and machine, which every release before infers from, and says `device_install_id_supported`. tablepro-cloud's operations.md, Migrations, has the order.

### A sign-in from before

- The account file keeps the install ID the row was registered with. A sign-in whose file names none, or another, registers again with its install ID once the server takes one, at its next entitlement refresh.
- The first OS user to do so takes the shared row. For the other, the server would need a new row, but the sign-in is bound to the shared one and a token family never moves between rows: it answers `sign_in_elsewhere`. The core revokes that sign-in and signs out with `SignOutCause::Refused`, keeping the data, and each app shows what it shows for a sign-in the server refused. The next sign-in gets a row of its own, the state file follows to it as [0081](0081-a-sign-in-on-a-new-device-row-takes-over-the-state-file-its-last-row-left.md) says, and the device is approved again.
- A server out of reach when the core reads whether it takes install IDs leaves the row as it is until the next refresh.

### Older builds and names

- A build that sends no install ID gets the machine's row with none. Once a newer build took that row, it makes a new row with none, which its own newer build takes later through the step above.
- Both rows carry the computer's name, and both are this machine to the app (`is_this_machine`). The device list and the approval sheets tell them apart by when each was added. No OS user name leaves the machine, and the server sees the uid or SID only through the HMAC.

## Rationale

The fix has to give each OS user their own key device without changing what a machine is for licensing. A per-user install ID beside the machine ID does that, and the server's adoption rule keeps every existing row as it is.

The ID is derived rather than random in each user's secret store: there is no new secret item on three platforms, it survives a reinstall and a reset of the secret store, and every build one OS user runs gets the same row, as those builds share the user's secret store and so its key device. It is not a secret: a process that could send another user's install ID still needs that account's sign-in.

The capability lives in the metadata the core already reads for a company server. Reading it from tablepro.app too, instead of compiling it in as RFC 9207's `iss` is, means an app release that reaches people before tablepro.app's server takes the member still signs in.

## Consequences

- Two OS users on one machine, signed in to one account, sync side by side, each with its own key device, and share one license slot.
- On a machine where two OS users already share a row, whichever registers with an install ID first keeps it; the other is signed out once, signs in again and is approved again on a new row. The row's key device is whichever was approved last, so the user who keeps the row may still need its approval.
- A machine's rows show once per OS user in the device list, with the same name.
- A sign-in to tablepro.app or a development stack reads `/.well-known/oauth-protected-resource` once a run before it registers or registers again.
- The server's release that drops the old key ships after the release that adds the new one runs everywhere, and in a later self-hosted minor version.

## Alternatives considered

- **A machine ID per OS user** (SHA-256 of the hardware UUID and the user's id). Each OS user takes a slot, an offline file stops opening for the machine's other users, and a single-user machine keeps its row only while its account file remembers the old ID.
- **32 random bytes per OS user in the secret store.** Three new secret items, a new row after a reset of the store, and builds of one user that share a key device but would each register a row.
- **Several key devices on one row.** It changes 0056's model, where a row, its token family, its DPoP key and its key device are one device, and removal, Sign Out and approval all act on that one.
- **One OS user per machine.** The app would refuse a second OS user's sign-in, which needs state shared across users and leaves a real setup unsupported.
- **The capability compiled in for tablepro.app.** An app release out before the server's would send a member the server refuses, and no one could sign in.
- **A new sign-out cause and wording for the refusal.** It happens once per machine, to a sign-in the server will not keep, which is what `Refused` already says; a cause of its own would change every app's bindings for that one step.
