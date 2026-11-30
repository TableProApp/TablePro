# 0086: A move reads the zone's deletions, another provider ends a move, and the app closes sync

- **Status**: Accepted; amends 0016, 0054 and 0073
- **Date**: 2026-11-29

## Context

- [0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md), Moving between providers: a move whose last iCloud pass cannot run lists no zone, so a deletion made on iCloud after another device moved the record does not reach the service, and the record comes back to this device. The forced move of [0055](0055-managed-policies-for-the-sync-provider-and-tablepro-app-traffic.md) has the same gap ([0073](0073-moves-the-account-choice-and-the-policy-gate-are-settled.md), Policies). The iCloud engine drops a record's base when the zone sends its deletion, so the state file keeps nothing of it.
- 0073, The move row: an iCloud file a move to TablePro Sync marks runs no pass, in either phase, and sync resumes a move in flight as it opens. A move that stopped once iCloud stopped kept its rows after the person chose Off. Choosing iCloud later resumed it by itself, and sync opened Off resumed it as a first upload, which deletes the iCloud file. After a move that went through, Off and then iCloud left iCloud refusing every pass.
- The Mac and Windows let a sync service go by dropping it. Its scheduler ran passes until the last reference went, and its state files stayed held, so the service opened next waited for them (E2E F7, F17).
- E2E S14: relaunched with its server paused, a Mac showed Syncing… for about 25 s. The launch refresh held the account's session for the whole answer window, and sync's bearer then called the silent server again for as long ([0016](0016-tablepro-accounts.md), Tokens).

## Decision

### The deletions the zone sent

- Schema 3 of the state file adds `zone_deletions`, after `left_behind`: per record key, as the zone names it, a deletion the zone sent this device. The iCloud fetch writes the row in the commit that applies the deletion, whether a pull brought it, a full fetch inferred it or a refused push found it, once the kind's category is on. A copy of the record the zone sends again, one this build cannot read included, removes the row. A removed zone, Start empty and Upload Again clear the table with the bases.
- A schema 2 file takes schema 3 at its open, with the table empty, since schema 2 wrote none. A schema 1 file upgrades to 3 as it did to 2.
- Schema 3 only adds a table, so under [0105](0105-the-state-file-names-its-oldest-reader-and-a-slow-or-limited-link-still-syncs.md) its oldest reader stays 2 and `zone_deletions` is in `ADDED_AFTER_FORMAT_2`. A format 2 build that opened a schema 3 file left the table as written while its own passes changed the bases, so the table empties again when this build opens that file, as for a schema 2 file.
- A move with no zone listing reads a marked service record that neither its store nor its CloudKit bases hold, and whose deletion the table names, as deleted on iCloud. 0054's deletion rule then applies as for a listing: the record goes when its content still matches the marker. This holds for the move whose last pass could not run and for the forced move with iCloud forbidden.
- A file opened as restored or replaced, or whose zone still owes a refill, may hold a deletion older than a save the zone has since. Its rows count for no move until the refill read the zone whole, which removes each row of a record it lists. From then on they count again.
- A deletion made on iCloud after this device's last pass cannot be known. Its record stays on this device and moves with it, and the move sheet says so before the person goes ahead.

### Another provider ends a move

- A provider the person chooses over a move this device made ends it: Off chosen from iCloud or TablePro Sync, or iCloud chosen from Off.
  - A move begun before the choice commits nothing more, personal sync rests on the service, which stops an arrival in flight at its next check, and the service file's `moves` row goes, open or done.
  - An iCloud file a move to TablePro Sync marks, open or done, is left as the move back leaves it with nothing deleted: each CloudKit base whose record the device's stores no longer hold goes, the row goes and the token is cleared. iCloud chosen later syncs the file from a fetch that reads the zone whole, so a record the service deleted meanwhile comes back from the zone, and no deletion the person did not confirm goes up (0054, Back to iCloud).
  - Personal data stays where the choice puts it. A move that cannot be ended, as with no sign-in to start the service engine, is logged, and the choice stands.
- The Mac tells iCloud's service Off whenever iCloud stops: for the person's Off, for a license or policy that stops iCloud, and as TablePro Sync's service replaces iCloud's after a move that went through. There a move that is not done ends as above, so the person's Off stops one in flight at once, and a license or policy stop ends one too, which deletes nothing and leaves the person to move again. A done move is the app's to keep: the service file's row goes, and the iCloud file keeps its done mark, so the person's later Off or move back still finds it.
- One move, or the end of the moves, runs at a time on a service, so a move and a choice that ends it never interleave. A choice that ends the moves rests personal sync before it waits for the move in flight, and an arrival checks for such a choice under the service's session before it turns personal sync on, also when it goes on from an open row, so it sends nothing once the choice was made.
- As sync opens, a move to TablePro Sync that is not done resumes, while its row is still open when the resume runs, only from the provider it left: a move from iCloud while the app keeps iCloud, a first upload while it keeps Off. Any other is a move the person chose over, and it ends now. Under Off so does a move from iCloud that went through, in the service file or the iCloud file: the app never kept TablePro Sync, or left it before that service ran, and the iCloud file it marked would refuse every pass once iCloud is chosen again. While the service before still holds the state files, as when the Mac opens the next one before the last lets go, this waits until the new service starts, and `open_move` answers once it is done.

### The app closes sync

- `SyncService::close` stops every engine, ends each scheduler with the pass it runs, and returns once no pass runs. No pass runs after it, a pass asked for answers `cancelled`, and no engine starts again: a call that would start one answers `sync.not_allowed`.
- A call that is no pass still runs, so Team Library's delete after a sign-out reaches the service of the sign-in that ended. The iCloud engine lets go of its state file at the close. TablePro Sync's engine keeps its file until the app lets go of the service, which no scheduler holds any more, so the file goes as the last caller ends. A move in flight stops at its next pass, as after any stop, and a step of it that is no pass, as the move back's deletions on iCloud, runs to its end.
- Calling it again, or twice at once, returns once no pass runs, as the first call does.
- The Mac closes a service it lets go, at a sign-in change and a provider change, once that service's downgrade marks are flushed, and the open service at the quit once its marks are. Windows closes the service when it disposes it, which is after the last call holding it ends, and frees it once the close returns.

### A bearer behind a silent server

- A bearer for sync and Team Library, asked for while another call on the account went unanswered, takes that call's answer, `account.unreachable`, when it would make such a call itself: the token refresh, or a company server's discovery, license or keys, which it needs while it holds no fresh access token or the server is not vouched for yet. An API call that went unanswered refuses no bearer, since the token endpoint can be another host, and a fresh token is still given. This narrows 0016's single-flight refresh: a call that waited behind the window does not wait it out again. For the same reason a refresh whose install ID check ([0097](0097-each-os-user-on-one-machine-gets-a-device-row-of-its-own.md)) found the server out of reach stops there, rather than calling the token endpoint and the API for another window.

## Consequences

- A move without the last pass deletes on the service what this device already saw deleted on iCloud. Only what changed on iCloud since its last pass is lost to the move.
- Each deletion the zone sends keeps a row for the life of the iCloud file, about a hundred bytes each.
- A file this build opens takes schema 3, which a build before 0105 refuses as newer (0054, The state file).
- After Off, a device that moved to TablePro Sync can sync with iCloud again, and records deleted on TablePro Sync since the move come back from iCloud there. The move back stays the way to delete them on iCloud.
- A move that stopped short never resumes after the person chose another provider.
- A service the app let go runs no pass, whoever still holds a reference to it, and holds its state files only while a caller still uses it.
- The first pass after a relaunch with the server out of reach fails after one answer window, about 10 s, not two.
