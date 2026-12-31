# 0088: Windows keeps its SSH and credential profiles' secrets in Credential Manager

- **Status**: Accepted; amends 0076 and 0077; a pulled profile deletion's secrets amended by 0111, the names of a second install by [0166](0166-two-windows-installs-of-one-user-are-two-devices.md)
- **Date**: 2026-11-29

## Context

[0076](0076-personal-envelopes-go-up-from-the-device-secret-store-and-land-on-the-record-they-were-sealed-for.md) seals a connection's password, SSH password and key passphrase from the Core's secret store, and every other row of 0056's envelope table through the `HostSyncedSecrets` an app passes to `open_sync`. The Mac keeps its SSH and credential profiles' secrets there. [0077](0077-the-app-lands-every-synced-secret-it-names.md) says Windows passes no host, so on Windows a profile's secrets were a kind the device does not keep: their envelopes from a Mac were kept and sent back unchanged, never landed, and a team publish from Windows of a connection linked to a profile sealed none of the profile's secrets.

The Windows app keeps no secret itself. The Core writes Credential Manager on Windows, one write at a time under its own lock, since concurrent writes from one process lost each other's changes. It already names a profile's credentials, `TablePro/ssh-profile/<id>/<item>` and `TablePro/credential-profile/<id>/<item>`, and deletes them with the profile.

## Decision

- On Windows the Core's own store keeps the profiles' secrets for TablePro Sync, as the Mac's Keychain does: an SSH profile's `ssh_password`, `ssh_key_passphrase` and `ssh_totp_secret`, and a credential profile's `password`. It is a `HostSyncedSecrets` the Core holds itself, under the same lock as every other credential, with local machine persistence, so a pulled secret never roams.
- `open_sync` uses the app's `HostSyncedSecrets` when it passes one, else the Core's. Only a Core made with the system's secret store has one, so a Core made with `HostSecrets` behaves as before.
- A connection's password, SSH password and key passphrase stay with the Core's `SecretVault`, as 0077 says. The Core's store names no connection kind, so a connection's SSL key passphrase and SSH one-time code secret stay kinds Windows does not keep.
- The items are `ssh-password`, `ssh-passphrase` and `ssh-totp-secret` under the SSH profile, and `database-password` under the credential profile. A profile's delete takes every item its kind can hold, the one-time code secret included.

## Consequences

- Profile secrets sync between a Mac and Windows under TablePro Sync, and the Core seals a linked profile's password and SSH password into a team publish on Windows as it does on the Mac.
- The Windows app still shows no profile, and the Core's connect does not read a linked profile yet, so a landed secret is used once a connect follows the link.
- Linux opens no sync yet; when it does, its keyring store can hold the same kinds the same way.

## Alternatives considered

- **A `HostSyncedSecrets` in the Windows app.** It would name the Core's items again in C# and write Credential Manager outside the Core's lock.
- **Profile kinds in `SecretVault`.** The vault is keyed by connection id and three connection kinds; profiles would need a second key and kinds no other platform's vault has.
