# 0170: A deletion on another device is named before anything cleans up for it

- **Status**: Accepted
- **Date**: 2027-01-02

## Context

A connection leaves the library in several ways. Another device deleted it. Or sync starts empty, the iCloud account changes, the server loses the data, or a full fetch doesn't list it. The store saw the same removal each time.

So nothing could clean up safely. A password stayed on a computer after its connection was deleted elsewhere. An app that compared the library before and after a pull would have deleted passwords and history after a sync reset.

## Decision

- **The engine names a deletion just before it writes the store.** It names only a record the server holds as deleted by a person, one the iCloud zone's changes list as deleted, and a deletion the person chose in a conflict. Any other removal isn't named.
- **The store notes it in the write that removes the connection.** The password goes on `secrets_to_delete`, the connection's id on `deleted_elsewhere`. A crash loses neither.
- **The core deletes the password** after that write, and again later if the system's store refused. It deletes only this device's own copy. An iCloud Keychain item belongs to the device that deleted the connection.
- **On the Mac the core waits for the app.** The app reads the list together with the library's digest, and `forget_deleted_elsewhere` takes that digest back. The passwords go then.
- **The app clears what it keeps itself.** It reads `deleted_elsewhere`, and calls `forget_deleted_elsewhere` once everything is gone. Until then the id stays listed. What an open window or tab writes after that goes at the next start.
- **Query history stays.** The device that deleted the connection may have kept it, and clearing it here would delete it everywhere. If it was deleted there, those deletions arrive by themselves.
- **An id the library holds again leaves the list**, as after a restored backup.

## Consequences

- A connection that only leaves the library keeps its password, history and saved queries here.
- An iCloud full fetch names nothing, since a missing record isn't a deletion. A Mac that was away so long that iCloud makes it fetch everything keeps what the connection left.
- A connection made Local only on another device isn't a deletion. It stays here.
- Some iCloud deletions aren't named either, and the connection leaves without its cleanup: one that waited for its category to be turned on, one of a record held because this version can't read it, and one found by the record's name alone.
- An iCloud Keychain copy stays if the device that deleted the connection didn't remove it. No other device may.
- On the Mac two teams that had an item with the same id would share what its tables keep, so leaving one could clear it for the other. Ids are random, so this is left as it is.

## Alternatives considered

- **Comparing the library before and after a pull.** It can't tell a deletion from a reset.
