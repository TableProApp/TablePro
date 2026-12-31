# 0167: A lost team leaves only what it never took

What this person hasn't sent stays theirs, everything else goes.

- **Status**: Accepted; amends 0054 and 0160
- **Date**: 2027-01-01

## Context

When an account loses a team or a vault, this device drops its copy ([0160](0160-a-vault-has-its-own-people-and-anyone-with-a-seat-can-make-one.md)). One unsent edit kept the whole copy, saved passwords included, until the person copied or discarded it.

Dropping the rest and leaving the edits in the library isn't safe. The library and the state file are two files, and the diff reads an item missing from one of them as new or as deleted.

## Decision

- **One write of the library file** takes the team's items and passwords out and puts the unsent edits beside them, in the list that holds 0.88's edits (0054). It also marks the team as leaving. Then its rows in the state file go, then the mark. A pass finishes a marked team before it reads any scope.
- **What stays of an edit:** its content, and a digest of the version it was made on. The team's own version goes.
- **What stays of a password never sent:** the envelope as it was sealed, a digest of the one it replaces, and the connection's name to list it by.
- **An open conflict** keeps this device's side.
- **An unsent deletion goes,** a cleared password too. What the team has isn't this person's.
- **A move into or out of the team ends first.** Its item is in one of the two places by then.
- **Nothing left is in the diff,** so nothing gone reads as a deletion.
- **The apps list them as they did,** refused with `sync.team_library.unknown_team`, to copy or discard. A copy to My Queries takes the edit off the list, so a second one doubles nothing.

### Back in the team

- An edit goes up when the team's item is still the version it was made on, and a new item when its id is free. Otherwise the person is asked, Keep Mine or Keep Theirs, as for any edit both sides made.
- A password goes up when the team's is still the one it replaces. Otherwise it stays listed until it is discarded. Keep Mine or Keep Theirs needs two versions a person can tell apart, and both are sealed values the app never shows.
- A role that only reads takes none. They stay listed.

## Consequences

- A connection's edit can be discarded but not copied: My Queries has no place for one.
- A copied query lands outside any folder, since its folder was the team's. The answer to the copy names the new queries and says nothing of a folder.
- An older app that writes the library file drops the digests. Its edits then ask once the person is back.
- A crash after a copy and before the edit leaves the list shows it once more. Copying again makes a second query.
