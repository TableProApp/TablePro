# 0166: Two Windows installs of one user are two devices

- **Status**: Accepted; amends 0026, 0088 and 0097
- **Date**: 2026-12-31

## Context

The Microsoft Store's app and the one we ship directly are separate packages to Windows ([windows 0005](../../../windows/docs/decisions/0005-distribution.md)), and a build from source is a third install. Each has a data folder of its own, and so its own library, account file and sync state.

[0097](0097-each-os-user-on-one-machine-gets-a-device-row-of-its-own.md) derives the install ID from the machine and the OS user, on the ground that every build one user runs shares the secret store and so the key device. The secret store is shared, the sync state is not. Two installs signed in to one account therefore make two key devices for one device row, and approving one takes the other's off it. They also keep their keys under the same Credential Manager names, so signing out in one erases the other's.

Saved passwords have the same names too. Sync and a team's library give a connection one id in both installs, so deleting it in one removed the password the other uses.

## Decision

- **An install scope.** `Core::with_system_secrets` takes which install this is: the Microsoft Store's app, or another with its scope. A package we ship directly passes its package family name, and a build with no package, or one given a data folder, passes the folder. The core compares it in any case and with no last separator. A host has to say which: an empty scope is refused with `ffi.no_install_scope`, since taking it for the Store's app would hand over that app's keys. A core over the host's own secret store, as on the Mac, has no scope.
- **The install ID takes it.** With a scope, a zero byte and the scope follow the user in 0097's HMAC. With none the ID is what it was.
- **Credential Manager names take it.** With a scope the core's prefix is `TablePro/install/<32 hex of SHA-256 of the scope>` in place of `TablePro`, for everything it keeps: connections, SSH and credential profiles, AI keys, the sign-in and sync's items. With none every name is what it was.
- **The MCP token keeps its name.** It is named by the data folder already ([0036](0036-mcp-and-the-command-line-through-the-ffi.md)), and the `tablepro` command finds it by the folder alone.
- **This device is a row, not a machine.** The account's device list marked every row of the machine as this one, so each install, and each OS user, showed the other as this computer and offered no way to remove it. On every platform it now marks the row the sign-in is bound to. Before the sign-in has a row, any row of the machine counts.
- **Nothing is carried over.** An install with a scope reads nothing from the names without one: they may be the Store app's.

## Consequences

- The two installs sync side by side as two devices. Each is approved once, and they share one license slot, since slots count machines.
- The Store's app keeps its device row, its keys and its passwords, and an older version of it reads the same names.
- No direct package is out yet, so only builds from source change: each signs in, is approved and asks for its passwords once more. What they kept under the old names stays in Credential Manager.
- The device list shows the computer once per install, with the same name. The registration has no field for which install it is. The other one can be removed there.
- A Store bundle installed by hand isn't signed by the Store, so it has a scope. Its tester signs in once more when the Store's app replaces it.
- An older server that takes no install ID keeps one row for both installs, as before. Both show as this device, neither can remove it, and approving one locks the other.

## Alternatives considered

- **One device for both installs.** They would share the sync state and the library, which Windows keeps in each package's own folder.
- **The data folder as every scope.** Windows can move a package's data with the app to another drive. A changed path would lose the saved passwords and make a new device.
- **A random ID per install.** It needs a file or an item of its own, and a reinstall would be a new device.
- **A scope for the Store's app too.** Everyone who has it would sign in and be approved once more.
