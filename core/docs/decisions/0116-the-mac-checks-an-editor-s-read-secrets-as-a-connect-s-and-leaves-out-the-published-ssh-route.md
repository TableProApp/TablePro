# 0116: The Mac checks an editor's read secrets as it checks a connect's, and leaves out the published SSH route

- **Status**: Accepted; amends 0114
- **Date**: 2026-12-02

## Context

[0114](0114-personal-records-go-up-sealed-under-the-personal-key-and-only-a-team-s-changes-wait-for-approval.md), A pulled destination does not take a stored secret, has a connect check a synced secret's sealed destination against where it dials. The Mac reads its Keychain itself, so it makes that check in `DialedSecrets`: a stored secret reads as missing when the dial points elsewhere than the library, before or after the read, or when a secret of the connection or its profiles lands during it. Two cases were left open.

- **The connection editor.** It reads a saved connection's secrets when it opens and keeps them in the form. Test Connection dials the record the editor loaded, through its SSH profile as it stands, and Save writes what the form holds. A pull that moves the profile or the connection while the editor stays open could send a password read for the old route to the new one.
- **The published SSH route.** [0061](0061-the-records-crate-settles-six-record-rules-the-adrs-left-open.md) binds `ssh_route` into a connection's sealed destination, and [0056](0056-end-to-end-keys-per-account-and-device.md), At use, builds `dest` by the same rule. The Mac's check leaves it out, which left open whether it should count for a connection a Mac dials through another device's resolution.

## Decision

- **An editor's read secret holds only while the library points where it did at the read.**
  - For each secret a connect checks (the database password, the SSL key passphrase, the driver's secure fields, and the SSH password, key passphrase and one-time code secret), the editor notes a reading when it reads the secret: the library's destination for the connection through its profiles, the connection and profiles it names, and how many landings there had been. A value it adopts when a profile is deleted is noted the same way. A field the person changes drops its reading for good, even when they type the read value again: it is theirs and goes where the editor points, as 0114 lets the person's own change on a device carry a secret.
  - Test Connection treats a read value as missing once the library points the connection elsewhere, or a secret of the connection or of a profile it named then or names now landed since the reading. It checks when it starts and again right before it dials, with nothing suspending between that check and the moment it takes the SSH profile as it stands. It signs in without the value, as a connect with no stored password does, and asks only where the connection asks every time.
  - Save never writes a value read from the connection's own item back to it, on any attempt: the item holds it, or what a pull left there, so no check is needed and none can be raced. An SSH secret read from the linked profile goes to the connection's own items, when the person switches to Inline, only while the reading holds.
  - It reads as missing; the editor does not read it again. Test dials the record the editor loaded, never a fresh read, so a secret read again for the new destination would go to the old one.
  - A read value keeps going after the person edits or deletes the linked SSH profile from this editor, unless a secret landed since. Any other move counts, a change the person made in another window included, as it does for a connect under way. Opening the editor again reads the secrets again.
- **The Mac's check leaves out the published SSH route, for every connection.**
  - The Mac resolves each hop through its own `~/.ssh/config` and never dials a route another device published; only the iOS app dials one. No connection on a Mac is dialed through another device's resolution, so the route cannot move where a Mac sends a secret.
  - A pulled route change still moves the sealed destination (0061), so the core takes the synced secrets out before the record lands, and the Mac's check reads that as a landing.
  - The Mac records its own route once its tunnel opens, after the SSH secrets are read and before the database password is. With the route in the comparison, a connect would drop its own password whenever the route it recorded differs from the stored one.

## Consequences

- A password read into an open editor before a pull moved its connection or SSH profile reaches neither Test Connection nor the Keychain through Save. The person types it again or opens the editor again.
- The check before an SSH secret carried from the profile to the connection's own items is not fenced against a landing on the core's thread in the instant before the write. Only the person's switch to Inline makes that write.
- An edit made in another window while the editor is open can make Test sign in without a read password, as it would a connect under way.
- The published route stays out of the Mac's comparison; the question 0114 left open for the Mac is closed.
