# 0007: Picked files are copied into the app

- **Status**: Accepted
- **Date**: 2026-12-28

## Context

People choose a database file, an SSH key or a certificate with the system's picker. Android answers with a document that belongs to another app, and gives no path. The core opens files by path. SQLite also needs a folder it can write to, because it keeps its log beside the database.

## Decision

- **A picked database is copied into the app**, and the connection opens the copy. The form says so. People bring their changes out with Save a copy, or with Save back to the original.
- **Save back asks first**, and stops when the original changed after it was copied. The app compares a digest of the bytes, because an app may give a file's old date or none. Replacing it then is a second, separate choice.
- **A copy going out is made by the core's backup**, not by copying the file. It has the changes that are still in the log.
- **A write to a file outside the app is noted before it begins.** The original can't be replaced in one step, so when a save back ends early, the app says that the original is incomplete and offers to write it again from its own copy. A copy that ended early is deleted.
- **The app keeps access to the original** for save back, and gives it up when the connection is deleted.
- **A picked SSH key is kept encrypted.** A key that comes without a passphrase gets one from the core, and [0006](0006-secrets.md) says where that is kept.
- **Something picked waits in the cache** until its connection is saved, so a form that is thrown away leaves nothing behind.

## Consequences

- A big database takes its size twice, and picking it takes a moment. Save back reads the original once more to compare it.
- Changes don't reach the original by themselves. Another app that has it open must close it before save back.
- The picker gives one file. When a database keeps a log beside it, the newest changes may be missing, and the form says how to get them.
- An encrypted database and a file that is no database look the same from outside. The form asks for a key and says both are possible.

## Alternatives considered

- **Open the document in place through its file descriptor.** It works for local files and only for reading. SQLite can't reach its log, and a cloud app gives a stream that can't be written in the middle.
- **Ask for access to all files.** Google Play allows it only for apps such as file managers, and it is far more than a database app needs.
- **Write every change back at once.** A failed upload would leave the original half written, and two apps could write at the same time.
