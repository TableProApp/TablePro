# 0101: A team secret carries the version its value was first sealed under, and only the person's clear removes it

- **Status**: Accepted; amends 0056, 0079 and 0080
- **Date**: 2026-11-29

## Context

A review of Team Library found five ways a team password was lost or reported wrongly.

- An editor whose seat went and came back, or whose team was missing from one scopes body, deleted every team password. Dropping the team took its library rows and its store copy but left the `secret_envelope` bases. The snapshot after the rejoin read each base with no copy in the store as this device's deletion, and pushed it.
- "Credentials to rotate" ([0056](0056-end-to-end-keys-per-account-and-device.md), Teams, Old data) listed an envelope by the version of the copy the server last gave the device. A move or a publish after a member's removal seals the same password again under the new version, and the list dropped it while the removed member still knew it.
- After Keep Theirs, an edit of the team's copy that matched the copy turned down was skipped whole, a new password with it.
- Keep Mine put the team's password back where this device had cleared it: an absent envelope fits no copy, and the team's did.
- A publish of a saved connection whose password this device never stored sent an empty set. Under [0079](0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md) a kind left out loses its envelope, so the team's password went.

## Decision

### A lost seat takes the team's envelope rows (0079, The store)

- When a team leaves the scopes body, and in Sign Out's verified delete, the team scope's `secret_envelope` rows go with its library rows: bases, pending bases, standing, held, deferred, refused, approvals and conflicts. A rejoin starts the envelopes from the snapshot as well.

### The envelope plaintext carries `since` (0056, Envelopes and history)

- A team envelope's plaintext gains `"since": <version>`, the team key version its secret's value was first sealed under: `{"v": 1, "secret": <string>, "dest": <object>, "since": <version>}`. It stays format 1, since a reader ignores a member it does not know.
- A seal of the value the team's copy already holds carries that copy's `since`: a publish or an edit that moves the copy, a publish under a newer version, and the seal again of an unsent copy after a rotation. A new value starts at the version it is sealed under.
- A seal whose team copy does not open here, so it cannot tell the values apart, carries version 1: that copy may hold the same value, first sealed under any version up to its own, so the lowest lists more, never less. A failure that is not about the copy, as a locked device store, leaves the publish's secrets out as any failed seal does.
- A reader takes a missing `since` as the envelope's `kv`, and one above `kv` as `kv`. A `since` that is not a version is `keys.encoding`.
- A personal envelope carries none.

### Credentials to rotate follows the value (0056, Teams, Old data)

- An envelope is listed when the copy the server last gave this device was sealed under a version a removed party read, or when a copy this device holds opens here and its `since` is such a version. The copies are the server's last one and the Team Library store's, which differ while a new value or a removal waits to go up, so the value the team still holds stays listed until the change reaches it.
- A copy that does not open here, as one under a version this account was not given, counts by the others. A device that cannot read the team key it holds now, or whose key tables are not verified, answers with an error, never with a shorter list.
- Every member that opens the envelope reads the same `since`, so every device lists the same values.
- A value set again after it was changed, as a password changed back to an old one, starts a new `since`.

### An edit is never turned down (0080, An edit of a team copy names what changed)

- Keep Theirs still turns this device's copy down for a later publish of the saved connection. An edit of the team's copy is the person's own, so it goes up with the secrets it names whatever the turned-down copy holds.

### Keep Mine keeps this device's removal (0080, An envelope waits with its connection's conflict)

- Under Keep Mine, a secret this device removed stays removed, even where the team's envelope fits the kept copy. Keep Theirs still puts the team's back.

### A publish keeps what it has no value for (0079, Publishing)

- A publish of a saved connection names the secrets this device holds a value for. A kind with no value here keeps the team's envelope, sealed again for a moved copy when it opens here for the destination the team's copy names now, as an edit's other secrets are (0080). A kind the copy no longer uses still loses its envelope.
- Only the person's clear in the edit form removes a secret the copy still uses.

## Consequences

- A team's passwords survive a seat that goes and comes back, and Sign Out leaves no sealed team secret in the state file.
- An owner sees a password a removed member read until someone sets a new value for it, however often it is sealed again.
- Once the team removes a value that was sealed again, no copy is left to tell its `since`, so it leaves the list; one whose last copy from the server was under an exposed version stays listed, as before.
- An older build that seals the same value again writes no `since`, so that value then reads as new and leaves the list early.
- A secret taken off a saved connection, as a password the person stopped storing, stays with the team until someone clears it in the team copy's edit form.
- The list opens the team's held copies on the device, as a connect does.

## Alternatives considered

- **Keep the first version in the state file's `key_envelopes` row.** Only a device that saw the old copy would know it, so a member who joined later would list less, and the row sits in the anchored checkpoint, so schema 2 would change.
- **Send `since` beside the ciphertext.** The server could raise it and hide an exposed password.
- **Keep the team's secrets only when a publish names none.** A saved connection that stores its password but not its SSH password would still drop the team's SSH password.
