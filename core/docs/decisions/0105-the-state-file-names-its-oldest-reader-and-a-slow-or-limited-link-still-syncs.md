# 0105: The state file names its oldest reader, and a slow or limited link still syncs

- **Status**: Accepted; amends 0051, 0054 and 0066; a changed meaning that waits for its first row amended by 0152
- **Date**: 2026-11-30

## Context

The R3 review of the engine (2026-11-29) found seven gaps the ADRs left open or the engine got wrong.

- **A rollback.** The state file refused any format newer than its build's as damage: an unknown migration, table, column or enum value read as `sync.state.integrity`. A newer build's file could never be opened by an older one, and the error said the file was damaged when it was not.
- **Local only, then synced again.** A pull takes nothing for a copy kept on the device (0054, Rules for both providers), yet its cursor moves past that copy. A connection set back to sync never met what another device wrote meanwhile, and its next edit met the same push conflict on every pass: the conflict's pull brought nothing.
- **A slow link.** Every TablePro Sync call ran under the account client's 30 s whole-call timeout, body included. A 4 MiB page or push on a slow link never finished, and one scope's failed pull ended the pass before any scope pushed.
- **A proxy.** A self-hosted server behind a proxy with a smaller body limit than 0051's answered 413 to the same batch on every poll, and a `Retry-After` given as an HTTP date was ignored.
- **One settings document.** A saved Mac settings category that no longer decoded failed the read of every category, so every pass failed for every kind, with a message that named none.
- **Pass cost.** A journal pass for one new query run read and encoded the whole history, and a history snapshot read the whole history again for every page.
- **The Mac's mirror.** `CoreMirror` judged a record both sides changed as one value and kept the Swift store's, which took back another device's edit of another field.

## Decision

### The state file names its oldest reader

- **Two numbers.** The binding's `schema_version` stays the format a file was written in. The file's SQLite `user_version` holds its oldest reader: the oldest format whose build may open it. A build reads it before any row, and writes its own (`OLDEST_READER`) whenever it opens a file in its own format. It never lowers a higher one.
- **Two kinds of change.** A format that only adds sync tables, each in the standard shape (`key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL`, `WITHOUT ROWID`), keeps the oldest reader. Any other change raises it to itself: a new column, an enum value, a changed meaning, a new key table, a new digest. When only some rows carry the changed meaning, the file names the new reader in the transaction that stores the first of them, and the old one until then (0152).
- **A newer file this build may read.** When the file lists a migration this build lacks and its oldest reader is this build's format or older, the build opens it: it leaves those migrations and tables as they are, checks that the tables it does not know are plain, and verifies the MAC with them. Its first commit writes the file as its own format again.
- **Every format has a migration,** one that changes no table too. The migration is what tells an older build that the file is newer; without it that build calls the file damaged and writes its own oldest reader over it.
- **The digest order.** The digests take the tables of formats 1 and 2 in `Table::SYNC` order, then every later table in name order, known to the build or not, so an older build sums a newer file the way it was sealed. A build leaves out the tables it does not know once the file is in its own format.
- **Back on the newer build.** That build finds the file in an older format and clears the tables it added, as the upgrade does today, then rebuilds what they keep.
- **Rows this build cannot read.** The digests frame values, not where a row's key ends and its columns begin, and only a build that decodes a table can check each of its rows reads back as itself. A table this build does not know is one it never reads: once it wrote the file, the newer build clears that table, and while the file is still the newer build's own, that build checks its rows on open. A row moved across that boundary gains a writer nothing.
- **A newer file this build may not read.** A file whose oldest reader is past this build's format, or that names none, is refused with `sync.state.newer_format`, before its shape is checked, since a later format may change it. It is never refused as damage, never started over, and kept as it is: the person updates TablePro to sync again (the Mac says so). 0012's way back for storage files is a copy; the state file's is this rule, since a copy of it put back is a stale file its anchor repairs with a refill.
- **Format 6** adds `team_scopes`, a team scope's owning team and name (0152), and keeps the oldest reader: 4, or 5 once 0152 raised it.
- **Format 7** adds `team_joins`, who may hold the version a device joined a team at (0108), and keeps the oldest reader the same way.
- **Format 8** adds `vault_requests`, the vaults this device was asked to start a key for (0163), and keeps it the same way.
- **Format 9** adds `compared_names`, the name and email someone was compared under (0160), and keeps it the same way.
- **Formats 2 and 3.** Format 2 raised the oldest reader to 2 (0066 added columns). A format 3 that only adds a table keeps it at 2. A build before this ADR reads no oldest reader and refuses any newer file, as before.

### A copy kept on the device meets the server again

- **Syncing again reads again.** When the file records a connection as Local only (`standing`) and its store now syncs it, the next pull drops that row and the personal and history scopes read a snapshot, as a kind turned on again does (0054, Rules). The snapshot merges each copy the pulls skipped with what the device holds. Both happen in one commit, so a crash before the snapshot still reads it.
- **A conflict whose pull brings no copy.** A push conflict names a stored copy; when the pull after it does not bring that record, the scope reads a snapshot before the next push, so the edit merges instead of meeting the same conflict again. A conflict that names no copy lets go of the base, as before.

### A slow or limited link

- **Transfers keep reading.** A page or a push keeps going while its bytes move: its answer starts within 30 s for a page and 60 s for a push, which also sends its body, each read of the answer comes within 30 s of the last, and the call ends within 10 minutes, in place of the client's 30 s whole-call timeout. The other calls keep that timeout, and the scopes body its 10 s answer window (E2E F21).
- **Smaller after a cut.** A page or a push the network cut off asks for half as many records or half as many bytes on the next calls, down to 16 records and 64 KiB. A pass with no cut doubles both back toward the server's limits. A push the server took before the cut is a new request at its new size, so its changes meet themselves as conflicts, which the pull after them settles; history pushes were new requests on every try already, as each seals its entries again.
- **One scope's network failure.** A scope whose pull or push the network cut off waits for the next pass; the other scopes still pull and push, and the pass then fails with that error, so it backs off. The key push-back after a new epoch still ends the pass when the network cuts it off, since nothing else may go up before it (0051, After a restore).
- **A proxy's 413.** A push answered 413 goes again in halves, and the bodies after it stay at that size. A change too large alone is refused as `too_large`, as the server refuses a record over its limit: it stays out of later pushes until it changes, and the rest still go.
- **`Retry-After` as a date.** An HTTP date counts from now, a past one asks for no wait, and both stay under the day's cap.

### A settings category the app cannot read

- A host reports a category it holds and cannot read with no document. The settings adapter lists it as unreadable: it is not sent, not taken for deleted, and a pulled copy of it is held by id. The other categories sync. A document that is no JSON is held the same way.
- The Mac reads each preferences category, the slash commands and each theme on its own and logs the one that fails. A column layout file and a theme file that does not read name no category, so their store still fails the read, and the failure names the store.

### What a pass reads

- A journal pass reads, of each kind outside the team library, only the records and bases it names, and a pull page only the records it brings. The history reads them by id. A team library kind still reads every id, which a collision is judged against.
- **Measured** on a debug build of the core on an M-series Mac mini: reading the whole history took 20 ms at 1,000 entries and 182 ms at 10,000, once per journal pass and once per pull page. A journal pass for one entry now reads it in 0.3 to 0.6 ms, and a page of 500 by id in 15 to 18 ms whatever the history holds, so the store reads of a 10,000-entry snapshot of 20 pages went from 3.6 s to 0.36 s.
- **Kept as they are.** The sync digest is one SHA-256 over every row in order, so a commit hashes the whole file: on the same build a one-row commit took 6.6 ms with 1,000 bases, 37 ms with 10,000 and 187 ms with 50,000; an incremental digest is a new MAC construction, and would be a format change no older build verifies. The anchor's two device store writes per commit are what lets an open tell a cut-off commit from a restored file (0054, A commit writes its anchor in two steps). `deleted_history` rows and `user` tombstone bases stay, as 0051, Tombstones, keeps a `user` tombstone for good and a device refuses a history id that comes back after one.

### The Mac's mirror merges per field

- `CoreMirror` keeps, beside each record's agreed digest, the digest of each field of that value, under `com.TablePro.coreMirror.<store>.fields`. A record both sides changed takes each side's changed fields, and the Swift store's where both changed one. The previous stable reads and writes the record digests as before; a field base whose record digest it moved is not used, and that record is compared whole as before.

## Consequences

- From this build on, a rollback across a format that only added tables syncs on; across any other change the older build says to update TablePro and keeps the file for the newer one. A rollback from a later build to 0.89.0-beta.3 or earlier still refuses the file, as those builds read no oldest reader.
- Every format change says which kind it is: a new table goes through `ADDED_AFTER_FORMAT_2` in the digest, and anything else raises `OLDEST_READER`.
- A connection set back to sync costs one snapshot of the personal scope and one of the history window.
- A slow link syncs at the size it sustains, and a stalled call fails within its read window. A proxy that takes less than the server's limit costs one refused body per halving, once per process.
- A settings category that does not decode stays on this Mac as it is until it decodes or is saved again; the rest of sync goes on.
- A commit still costs time in step with the whole file, about 4 ms per 1,000 bases on a debug build.

## Alternatives considered

- **Refuse every newer format by name, with no tolerance.** Simpler, but a rollback across a release that only added a table would stop sync for nothing.
- **Start a newer file over.** Loses the bases, so the refill's server copy wins over edits not yet sent.
- **Keep a copy before each upgrade, as 0012 does for storage files.** A copy put back is a stale file to its anchor, which refills it the same way.
- **The oldest reader in the binding.** The binding is a row this build must decode before it knows the format, and a later format may change it.
- **Hold each copy a pull skipped while Local only.** Covers the record itself but not the history, which a row cannot replay, and needs a new held reason, a format change an older build refuses.
- **Per-field bases in UserDefaults as values.** The whole saved query text of every record would sit in the defaults; digests per field are small and enough to tell which side changed what.
