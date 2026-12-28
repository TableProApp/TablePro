# 0158: A plain file with reserved bytes attaches without a key

- **Status**: Accepted; amends 0150 (Linux and Windows link SQLCipher as their SQLite)
- **Date**: 2026-12-28

## Context

A SQLite file can keep some bytes at the end of each page for an extension. SQLCipher keeps its nonce and its checksum there. Apple's SQLite keeps 12 bytes in every file it makes, encrypted or not, so a plain database from a Mac or an iPhone has them.

SQLCipher takes those bytes for a sign of encryption. An `ATTACH` with no `KEY`, and the one inside `VACUUM INTO`, then sets a key on the new file though there is none, and that ends in `SQLITE_MISUSE`. sqlx takes that answer for a mistake of its own and stops the connection's thread. An editor tab lost its connection. A backup, whose statement seemed to end, renamed an empty file over the one it was to replace and reported success.

## Decision

- **`build.rs` changes one line of SQLCipher** before it compiles it: a file attached without a key gets one only when the main file has one. The build stops if the line isn't there exactly once, so a new SQLCipher can't lose the change unseen.
- The crate's source stays the release's, and `tests/source.rs` still checks it byte for byte.
- **A backup reads its copy before it renames it.** A copy with no bytes, or one that doesn't open as the original does, is an error, and the destination stays as it was.

## Alternatives considered

- **SQLite's backup API for plain files**: it attaches nothing, but a user's own `ATTACH` and `VACUUM INTO` would still end the connection.
- **An empty `key` in the copy's URI**: SQLCipher refuses an empty key given that way.
- **Refusing such files**: they are what every Mac and iPhone writes.
