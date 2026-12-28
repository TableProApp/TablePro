# 0080: Team secrets follow their connection's conflict, and an edit names only the secrets it changes

- **Status**: Accepted; amends 0051 and 0079; envelopes under a conflict against a deletion amended by 0085; an edit against a turned-down copy and Keep Mine over a cleared secret amended by 0101; a password still to go up while its connection's place changes amended by 0152
- **Date**: 2026-11-29

## Context

[0079](0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md) seals a team connection's secrets for the destination its copy names, and [0051](0051-sync-protocol-and-record-rules.md), Conflict rules, lets the later pusher win an envelope, since ciphertext does not merge. E2E finding F35 met both at once. Two writers moved one connection to different ports while offline, each sealing the password for their own. The later one's connection waited for Keep Mine or Keep Theirs, but its envelope went up at once over the team's. The team then held one side's copy with the other side's password: no member opened it, and after Keep Theirs neither did the owner. The owner's Edit form showed an empty password field. Saving a port change from it sent an empty set of secrets, which under 0079 deleted the team's password.

## Decision

### An envelope waits with its connection's conflict (0051, Conflict rules)

- While a team connection has an open conflict, the envelopes of it that this device wrote do not go up. The diff leaves them out as it leaves the connection out, so the team keeps the secrets sealed for the copy it holds.
- A connection's envelopes go up after the connection's own write is taken. The server answers each change on its own, so an envelope sent beside a write it turns down as a conflict would land before the person chose. The push sends the connection, the pull after it shows whether the team took it, and the next round sends the envelopes or holds them with the conflict.
- A choice keeps, of each secret, the envelope that opens for the copy the team holds once the choice is sent: the chosen side in the contested members, this device's own changes in the others, the team's copy for the rest.
  - The chosen side's envelope stays when it fits that copy.
  - Otherwise the other side's stays when only it fits, as when this device's own move of the connection outlives Keep Theirs.
  - When neither fits, the chosen side's stays.
- This device's envelope goes up on the stored tag once the conflict is gone. The team's is put back as the server last agreed on it, or removed when the server holds none, as a discard does for a whole team.
- The choice settles the envelopes before the conflict goes, so a failure leaves the conflict open and the choice can be made again. A discard puts the envelopes back before its conflicts go, for the same reason.
- The later pusher still wins an envelope whose connection has no open conflict and no write waiting.

### An edit of a team copy names what changed (0079, Publishing)

- An editor's edit names only the secrets the person set or cleared. Every other secret keeps the team's envelope:
  - When the edit moves the copy, the secret is sealed again for the new destination if this device opens it for the destination the team's copy names now.
  - An envelope that does not open here, or was sealed for another destination, stays as it is.
- A secret the edited copy no longer uses loses its envelope, as in a publish that names every secret.
- An edit that names no secret, does not move the copy and uses the same secrets changes no envelope and reports no reason for leaving secrets out.
- A field the app could not fill, or one the person did not touch, is not named, so it never removes a team secret. An empty value clears the secret.
- A publish of a saved connection still names every secret it signs in with.

## Consequences

- Each choice leaves the copy and its password together where either side sealed one for it, and the team's password stays readable while the choice waits.
- A password changed here, with no change to where the connection goes, gives way to the team's on Keep Theirs, since the team's still fits.
- The app no longer reads the team's secrets to save an edit. A typed password goes up even when the team's secrets cannot be read.
- A publish that writes a connection and its secrets takes one more pull before the secrets go up.
- When neither side's envelope fits the settled copy, as when each side moved a different member of the destination, members are asked for the password until a writer seals it again.
- A deletion pulled against an edit here still deletes the envelopes this device left unchanged, so Keep Mine brings the connection back without them, as before this decision.

## Alternatives considered

- **Seal this device's waiting envelope again for whichever copy the choice keeps.** Keep Theirs would then seal this device's secret for the other writer's destination, which the person never chose.
- **Keep the full set in the edit and have the app read the team's secrets first.** A secret the app could not read still drops out of the set, which is the F35 loss.
