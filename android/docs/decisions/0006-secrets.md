# 0006: Passwords in one file sealed by a Keystore key

- **Status**: Accepted
- **Date**: 2026-12-28

## Context

The core asks the app to keep passwords, keys and tokens. Android has no store for them: its Keystore keeps keys that never leave the phone, and the app seals its own file with one. Google has stopped work on the library that did this for apps (`security-crypto`).

The core also reads a password when nobody is at the phone, for example to reconnect during an export.

## Decision

- **One AES-256-GCM key in the Keystore seals the secrets**, in one file in `noBackupFilesDir`. What a record is for is part of what is sealed, so one can't be swapped for another.
- **The key does not ask for a fingerprint.** App lock is a separate screen gate.
- **A secret is never** in saved state, in a log, or in a value that prints itself.
- **An answer is kept once a server took it.** A password typed while connecting waits in memory, and one that was refused never replaces the saved one.
- **When the key or the file can't be read, the app says so and asks for the password.** It doesn't delete the file, since a Keystore error can pass.
- **Backup leaves out everything the app keeps.** Its library names hosts and users, and a copy on another phone would also carry this phone's identity.

## Consequences

- A new phone starts empty. Sync, or an export and import, moves the connections.
- Passwords cross into Kotlin as strings, which can't be wiped from memory.
- Someone with root on an unlocked phone can use the key. Nothing an app does stops that.

## Alternatives considered

- **A key that asks for a fingerprint.** It protects against another process inside the app. A reconnect in the background could not read the password, and Android deletes the key when the person removes the screen lock, which would lose every password.
- **A hardware-backed StrongBox key.** Google says most apps don't need it. It is slower, and not every phone has one.
- **Backing up the library without the passwords.** It would be kinder on a new phone. It needs a restore that the core tests, and nobody has asked yet.
