# 0033: Team Library connections, team passwords and local credentials

- **Status**: Accepted; amends 0031
- **Date**: 2026-11-29

## Context

[0031](0031-team-library-and-team-keys.md) showed a team's saved queries and counted its connections. The core seals a team connection's secrets with a publish and opens them at use ([core 0079](../../../core/docs/decisions/0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md)), and an edit of a team's copy names only the secrets it changes ([core 0080](../../../core/docs/decisions/0080-team-secrets-follow-their-connection-s-conflict-and-an-edit-names-what-it-changes.md)). A team's copy is never saved on a teammate's computer, and another account chose where it signs in, so the macOS app asks before such a row uses the device's own credentials (`LocalCredentialConsent`, `ConnectionApprovalStore.localCredentials`). The macOS app is the reference for behavior.

## Decision

- **Interop.** A team connection crosses as a `TeamConnectionCopy`: the `SavedConnection` it shows, the core's record a connect, an edit and the local use check pass back, and its `Destination`, the place the core seals its secrets for (`team_copy_destination`); no bundle JSON is read in C#. `PublishTeamConnectionsAsync` sends saved connections by id from the library's records, and `TeamPublish.SecretsLeftOut` says why the passwords stayed here. `GetTeamConnectionSecretsAsync` opens what the team keeps for where the copy points now. `TableProCore.ConnectSharedRowAsync` logs in with those and the prompter's answers only, never with Credential Manager's. `PublishTeamConnectionEditAsync` sends an edit with the secrets it changes.
- **Connections page.** A Team Library section after Connections lists every team's connections; its row counts conflicts or edits not uploaded, and its menu offers Resolve. Double-click or Enter connects. A saved connection's Publish to Team Library submenu names each team the account writes to and confirms what the team will see and whether passwords go; the page's bar says the outcome.
- **Connecting.** A team row opens as a workspace with `SessionConnection.TeamRow`, read from the team at each connect, so a teammate's change since is the one used. The team's password signs in with no prompt when the team's copy still has the destination of the row read; one the team keeps none of is asked for without Save. A team row starts at AI level Never until its copy is read, keeps its own table filters, and opens in another database as a saved connection does.
- **Local credentials.** Before a team row uses this computer's SSH agent, an SSH key file, the default SSH keys, an SSH profile or a database file (`Core.sharedRowLocalUses`), `LocalUseConsent` asks once per destination: "Sign in with credentials from this computer?", each use with the server it signs in to, Connect or Cancel with Cancel the default. `LocalUseApprovals` keeps the approvals in `local-use-approvals.json` in the data folder, never synced, as row id to a digest of the destination to the sorted uses. A new use or another destination asks again; a row the team no longer lists loses its approvals; a damaged file approves nothing; there is no trust on first use. Only a connect the person starts asks: opening the row, Retry and Reconnect. A restore refuses an unapproved row with "Connect again to review the sign-in". Cancel cancels the connect as closing a password prompt does.
- **Editing.** Owners, admins and editors get Edit on a team row. The connection form opens on the team's copy with the passwords the team uses, without Test or the group, and Save publishes the edit with only the passwords whose field changed; an emptied field clears one.
- **Conflicts.** A connection's conflict shows in 0031's dialog with its fields named and who changed the team's copy last.
- **Credentials to rotate.** Under each team on the Team keys page, every member sees each secret a member or device that left could read (`GetCredentialsToRotateAsync`), by connection and secret, to change on its server. A team's copy is named from that team's library.

## Rationale

- **The core signs in a team row.** Connecting through the library would read Credential Manager by the copy's id, which is the id of this computer's own connection when this computer published it, and send its password to wherever a teammate moved the copy.
- **The core's destination.** The same fields the core seals a secret for decide whether a row still signs in where its password goes and whether an approval still holds, so the two never disagree.
- **Asking only the person.** A question at launch would come before the person sees why, and a reconnect has no one to ask, as the macOS app's `needsPerson` holds.

## Consequences

- A team row's session is not in the library, so MCP and the command line never reach it.
- Windows passes no `fileBased` to `sharedRowLocalUses`: the core's registry holds every engine this app opens. The core's in-process SSH dials only what the copy names and reads no `~/.ssh/config`, so the uses asked about are the ones dialed.
- The secrets and the copy's destination come from two reads; a pull that moves the copy away and back between them goes unseen until the core opens the secrets against an expected destination.
- Windows still shows words only, no QR code (0031).
