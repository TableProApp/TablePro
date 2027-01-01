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
- **An open conflict** keeps this device's side. A password typed for a connection the team deleted stays beside that connection's edit.
- **An unsent deletion goes,** a cleared password too. What the team has isn't this person's.
- **A move into or out of the team ends first.** Its item is in one of the two places by then.
- **Nothing left is in the diff,** so nothing gone reads as a deletion.
- **The apps list them as they did,** refused with `sync.team_library.unknown_team`, to copy or discard. A copy to My Queries takes the edit off the list, so a second one doubles nothing.

### Back in the team

- An edit goes up when the team's item is still the version it was made on, and a new item when its id is free. Otherwise the person is asked, Keep Mine or Keep Theirs. Keep Mine then takes all of this person's version, since the version it was made on is gone and nothing says which members they changed. 0.88's edits work the same way (0054).
- **One rule decides for a password, and its answer isn't kept.** It is asked after every pull and right before every push. The password stays on the list until the team took it, and is in the library only while the answer is yes.
  - It goes up when the team's sealed copy is still the one it replaces, byte for byte, and the connection still goes where the password was typed for. The place is sealed in the envelope itself, so nothing more is stored for it.
  - It waits while this device can't tell: the team's items or that password don't open here yet, passwords are off, or the connection has an open question.
  - Otherwise it stays listed: `item_differs` when the copy or the place is another, `item_gone` when the connection is gone.
- A key change leaves the sealed copy as it is (0056, Old data), so a removal alone doesn't stop a password. A teammate who saves the password again under a newer key seals it anew, the same value too. This device can't tell the two apart, so the password stays listed.
- Nothing is decided about an edit either while the team's copy of the item doesn't open here. So an app that syncs before the person is confirmed again gives no wrong answer.
- Back in the team, a connection is new to this device and waits for the person's approval. Its password goes up after.
- Nothing of a listed password is sent until the person saves the connection's password again, which takes the listed one's place, or discards it. Keep Mine or Keep Theirs needs two versions a person can tell apart, and both are sealed values the app never shows.
- The digest is of the sealed copy, never of the password. A digest that survived a new seal would have to be made from the password, and would be one more thing to protect.
- A role that only reads takes none. They stay listed.

## Consequences

- **Known: a move that can't end keeps the whole copy.** While a move into or out of the lost team waits, as for a query iCloud hasn't brought yet, nothing of the team goes, its saved passwords included. Letting the rest go first needs the move's item kept apart.
- Discarding the edits of a team on its way out ends the leaving first, so nothing of the team comes back.
- A connection's edit can be discarded but not copied: My Queries has no place for one.
- A copied query lands outside any folder, since its folder was the team's. The answer to the copy names the new queries and says nothing of a folder.
- An older app that writes the library file drops the digests. Its edits then ask once the person is back.
- A crash after a copy and before the edit leaves the list shows it once more. Copying again makes a second query.
