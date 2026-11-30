# 0111: A pulled profile deletion reaches the linked connections where the Core keeps profile secrets

- **Status**: Accepted; amends 0088 and 0107
- **Date**: 2026-11-30

## Context

[0107](0107-the-approval-queue-meets-the-store-s-copy-and-four-adapter-rules-are-settled.md) leaves a pulled SSH or credential profile deletion's secrets in the device's store for the app, which hands the profile's settings and secrets to each connection still linked to it and then deletes them, as the Mac's `ConnectionStorage.handOverPulledProfileDeletions` does. [0088](0088-windows-keeps-profile-secrets-in-credential-manager.md) has the Core keep the profiles' secrets itself on Windows, where the app has no profile and no secret of its own. There no app can hand them over, so a pulled deletion would leave the profile's credentials in Credential Manager and its connections linked to a profile that is gone.

The device that deleted the profile converted its own connections and sends them unlinked, with their own secrets, in the same pull or a later one. What still links to the profile when its deletion lands is what that conversion did not reach, such as a Local only connection here, or a converted copy that has not arrived yet.

## Decision

- Where the Core keeps the profiles' secrets itself (the app passes no `HostSyncedSecrets` and the Core has its own, 0088), the sync service asks the connection store to keep each SSH or credential profile a synced write deletes, as the store held it at that write; a later deletion of the same profile replaces it. A write of the person's, a rebuild of a file the host cannot vouch for and a reset keep none.
- After each store write the service hands the kept profiles over under the library's lock, which keeps a save or a pulled secret out. The store plans the handover from the file as it stands and writes it only if the file has not changed since, so a pull that changes the connections or brings the profile back in between leaves the handover for the next try. A profile a later pull brought back is dropped.
- An SSH profile: each connection still linked takes the profile's SSH settings as its own and drops the link, marked as a link this device removed so the next pass sends it. The profile's SSH password and key passphrase become the connection's own, and one the profile does not hold leaves the connection without it. A connection has no one-time code secret in the Core's store, so the profile's goes with it.
- A credential profile: each connection still linked takes the profile's user and drops the link. A stored password becomes the connection's own, or none where the profile holds none, and a reference or a file or command on this device becomes the connection's. Ask or pgpass copies no password and deletes one the connection held from before the link, since a connection has no Ask mode of its own and would sign in with it.
- The secrets are copied first, then the connections written, then the profile's items deleted. A copy that fails, or a write the store refuses, puts back the connections' secrets the copy replaced and leaves the profile waiting, as does a handover the store's lock file is not held for, and the store's next write tries again. While the store holds a connection this build cannot read, which may still use the profile, the profile's items stay. A rebuild or a reset drops what waits, since the file it sets aside may still need the items.
- The converted connections go up on the next pass as this device's edits, as the Mac's do.

## Consequences

- A profile deleted on the Mac reaches a Windows PC's Local only connections with its settings and secrets, and its credentials leave Credential Manager.
- A copy the deleting device converted that arrives after the deletion merges with this device's conversion of the same connection as any two edits do; both name the profile's settings.
- The store keeps the deletions in memory from the first service the Core opens. A quit or crash between the pull and the handover leaves the items and the links, as 0107 says.
- The Mac keeps its own handover and passes its own `HostSyncedSecrets`, so nothing runs twice.
- Linux opens no sync yet; once its Core keeps profile secrets the same way, the same handover serves it.
