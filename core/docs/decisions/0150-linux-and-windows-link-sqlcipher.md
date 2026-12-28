# 0150: Linux and Windows link SQLCipher as their SQLite

- **Status**: Accepted; amends 0114 (Secrets kept only on the device), amended by 0158 (one changed line)
- **Date**: 2026-12-26

## Context

SQLite files encrypted with SQLCipher opened in no app (#5587). SQLCipher is SQLite with encryption built in, so the library that reads such a file replaces SQLite: a process can not have it beside the one sqlx uses. Its format changed with each major version, 1 to 4, and a file says neither that it is encrypted nor which version wrote it.

Linux linked the distribution's SQLite and Windows the copy sqlx ships. `libsqlite3-sys` can build SQLCipher (`bundled-sqlcipher`), but on OpenSSL: `deny.toml` bans `openssl-sys` ([Linux 0009](../../../linux/docs/decisions/0009-crypto-provider-and-sources.md)), and Windows would need an OpenSSL the project neither ships nor builds.

## Decision

- **One SQLite, and it is SQLCipher.** On Linux and Windows `core/crates/sqlcipher-sys` compiles SQLCipher 4.22.0 (SQLite 3.55.0) and links it for every crate that uses SQLite: `drivers/sqlite`, `storage`, `sync` and `foreign-import`. `libsqlite3-sys`'s `in_gecko` feature makes it link no SQLite of its own. Apple targets link the system's SQLite as before; there the crate is empty unless its `on-apple` feature is on, which only tests turn on.
- **The source is the `sqlcipher-src` crate**, pinned to an exact version. `tests/source.rs` holds the SHA-256 of `sqlcipher.c` and `sqlite3.h`. A new version goes in like this: unpack SQLCipher's release archive, run `./configure && make sqlite3.c`, compare the two files byte for byte with the crate's, then write their hashes in the test.
- **The cryptography is aws-lc's.** `src/provider.rs` fills SQLCipher's provider table (`SQLCIPHER_CRYPTO_CUSTOM`) with calls to `aws-lc-rs`, which rustls already links: AES-256-CBC, HMAC and PBKDF2 with SHA-1, SHA-256 and SHA-512, and its random numbers. It holds no cipher of its own. `tests/common_crypto` opens files this build wrote with SQLCipher's CommonCrypto provider, the one the macOS app uses, and the other way round, for each version.
- **The driver finds the settings.** It reads the file without a key, then with the key and SQLCipher 4's settings, then 3, 2 and 1. Only `SQLITE_NOTADB` moves it on. Other page sizes and key derivations are not looked for.
- **The key is the connection's password.** A `FileKey` is a passphrase or a raw `x'…'` key. It is stored, synced and deleted as the password, so no store or sync record gets a new secret. A saved key is read only once the file turns out to need one, so a file without encryption never makes the user unlock a keyring.
- **A password never turns into a key, or a key into a password.** A connection whose engine changes between a server and a file drops its stored password: in a save, before the record is written, and in a pull, before the record lands. SQLCipher would otherwise encrypt a new file with the server's password, and a server would be sent the file's key. A password typed for the new engine, or one that syncs sealed for it, is kept. This holds for a password kept off sync too, which 0114 lets follow its record through every other change.
- **Typed answers.** `DriverError::FileKeyRequired` when there is no key, `FileKeyRefused` when it opens nothing. `ConnectionWarning::EncryptionKeyNotUsed` when a key the user gave was not needed; a saved key that was never read raises none.
- **The key goes in through `sqlite3_key_v2`**, not `PRAGMA key`, so no SQL text holds it.

How the driver uses it is in [sqlite.md](../drivers/sqlite.md#encrypted-files).

## Consequences

- SQLite fixes reach Linux users with a TablePro release, not with the distribution's update.
- On Linux GTK's own libraries may load the distribution's SQLite in the same process. The two share no symbol, since ours is compiled hidden. They must not open the same file: SQLite's POSIX locks are per process. Ours opens the user's files and the app's own, which no GTK library opens.
- `SQLITE_TEMP_STORE` is 2, which SQLCipher requires, so temporary tables would move to memory for every file. The driver and the query history set `temp_store = FILE` on a file without encryption.
- Some SQL the Debian and Ubuntu packages took is gone, since those distributions compile their SQLite with options the others do not:
  - `UPDATE` and `DELETE` take no `ORDER BY` or `LIMIT`. The option needs a parser generated for it, and the release's amalgamation has none.
  - `LIKE` matches a BLOB, so `x'616263' LIKE 'abc'` is 1. `SQLITE_LIKE_DOESNT_MATCH_BLOBS` stays off: it would change the answer on Fedora, Flatpak and Windows, and part from the Mac.
  - A view has no `rowid`, and `fts3_tokenizer()` is off, as SQLite ships.
- `sqlite_dbpage` and the percentile functions work on both platforms. `sqlite_dbpage` can write raw pages, as it could with the distributions' SQLite. SQLite counts that as a write of the file, so a read-only connection and a read-only read refuse it. Reading it gives only pages of a file the connection already has open.
- The packages declare a bundled SQLCipher and need no SQLite development package.

## Alternatives considered

- **`bundled-sqlcipher`**: OpenSSL, as above.
- **SQLCipher's LibTomCrypt provider**: a second cryptography library in the binary.
- **The distribution's SQLCipher on Linux**: Ubuntu 26.04 ships 4.13.0 and Fedora 4.5.2 (checked 2026-12-26), and Windows has none, so each platform would open files its own way.
- **A vendored copy, or a download in `build.rs`**: a crate is already checksummed in `Cargo.lock` and carried by `cargo vendor` to the Flatpak, Launchpad and COPR builds, which have no network. A copy puts 9 MB of generated C in the repository.
- **Reading the first bytes to see whether a file is encrypted**: closing a second descriptor on a file drops the POSIX locks this process holds on it.
