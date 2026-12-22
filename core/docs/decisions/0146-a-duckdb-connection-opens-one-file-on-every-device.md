# 0146: A DuckDB connection opens one file on every device, and its file access is for that file

- **Status**: Accepted; the first merge after a move off iCloud amended by [0147](0147-a-move-marker-holds-a-connection-s-driver-fields-by-unit.md)
- **Date**: 2026-12-21

## Context

A synced DuckDB record can name its file twice. The macOS app writes the additional field `duckdbFilePath` and opens it. iOS, Linux and Windows wrote and opened the record's `database`. So a connection made on a Mac had no file on Linux and Windows, a file chosen on either never reached the Mac, and one connection could open two databases.

`duckdbAllowFileAccess` lets a connection's SQL, and the views and triggers stored in its file, reach files outside the database. It syncs between a person's own devices, and it said only `true`. Access given to one file went to whatever file the connection opened next: after a file change on another device, after a merge of two edits, or after an edit in a released build, which keeps the fields it does not know. No release holds the field yet, so its stored shape could still change.

`duckdbMode` says whether the Mac opens a file, a DuckDB server or MotherDuck. Linux and Windows ignored it and opened the file the record had held before.

## Decision

1. **One file per connection on macOS, Linux and Windows.** In local mode, which is `duckdbMode` absent, empty or `local`, the file is `duckdbFilePath` when it is not empty, else `database`. A file change on Linux or Windows writes `database`, and `duckdbFilePath` too when the record has one. One on macOS writes `duckdbFilePath`. iOS opens and writes `database` alone.
2. **Access is for a path.** `duckdbFileAccessPath` holds the path as the device that gave the access opens it, and is classed `OwnDevices` as the choice is. Access is on only while `duckdbAllowFileAccess` is `true` and that path equals, as stored text, the path this device would open. Turning it off removes the path.

## Consequences

- **In the core.** A store that names drivers by the core's ids, which is Linux's and Windows's, reads a record with its Mac file as `SavedConnection::database`, so every reader of that member follows. The record's own `database` stays beside it in `DeviceOnly::recorded_database`. The list on disk, an export and every sync push write that one, so reading a record never changes it, with or without a synced base to compare with. The Apple stores name the driver `DuckDB` and keep the two members apart.
- **iOS.** An iOS path is inside the app's sandbox, and a Mac path names nothing there. A file changed on iOS leaves `duckdbFilePath` alone, so the other devices keep theirs. A record without `duckdbFilePath` has one file for all, and a change on iOS moves it. A file changed on Linux or Windows replaces the iOS path, which then has to be chosen again there.
- **An edit that touches neither the file nor the switch.** It leaves the stored access as it is, even when that was given for the file another device opens. The switch shows off there, and saving that as off would take the other device's access away. The form's save names the file it was filled with (`FileEdit`), so one left alone stays the file the connection opens at the write, with its access. A switch changed for a file that has moved since is refused with `storage.connection_file_moved`, and so is Test Connection on a form left on a file the connection no longer opens. A file or switch change to a connection whose mode is not local is refused the same way; other edits save.
- **One setter.** `SavedConnection::set_database_file` is the only way to another file. It writes both paths and takes the access back.
- **Merging.** A personal merge of two edits to `additional_fields` takes `duckdbFilePath` as one unit and `duckdbAllowFileAccess` with `duckdbFileAccessPath` as another, apart from the other driver fields, so a file moved on one device and access given on another both stand, and the access stays with the path it was given for. The first merge after a move off iCloud still takes `additional_fields` whole, so the access stays with its path there too, but a file moved on one side can be lost.
- **Imports.** An import under a held id that records another `database` is another connection, as one with another destination is.
- **Giving access.** `ConnectionStore::allow_file_access_blocking(id, file)` writes only while the connection still opens `file`, so an app asks about a path and asks again when it has moved.
- **The same path with another file.** The binding is the path, not the file's contents. Whoever can put a different file at that path gets the access given to the one before. So does a file at the same path on another of the person's devices.
- **Two devices, two paths.** A Mac at `/Users/a/x.duckdb` and a PC at `/home/a/x.duckdb` can no longer share one connection: Locate on one moves the other. SQLite connections already work that way.
- **Not a local file.** A record whose mode is anything but local is refused with `config.duckdb_not_a_file` on Linux and Windows.
- **Upgrades.** Unset is off for every connection, old or new, and the refusal's Allow File Access turns it on for the file open then. Linux 0.2.0 turned access on once for each DuckDB connection it found without a choice, as a bare `true`, in a list without `file_access_kept`. That `true` names no path, so it reads as off here and the app asks once more. Every list and export this build writes carries `file_access_kept`, so a return to 0.2.0 turns nothing on.

## Alternatives considered

- **`database` alone, with the Mac moved to it.** Released Macs read `duckdbFilePath` and would lose their file.
- **An accessor each reader calls for the file.** One missed reader opens the wrong file again, and there are about ten.
- **The opened path in `database` and no record of the old value.** The sync engine drops an edit equal to its own reading of the base, so a push would usually leave it out. With no base, on a new account or after lost state, it would overwrite the path iOS opens.
- **A hash or inode beside the path.** A database file changes with every write, and an inode means nothing on another device.
- **Access that stays on the device.** The person would be asked again on each device for a file they already trust there.
