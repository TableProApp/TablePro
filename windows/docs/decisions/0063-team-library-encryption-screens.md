# 0063: Team Library encryption screens

- **Status**: Accepted; amends [0031](0031-team-library-and-team-keys.md) and [0033](0033-team-library-connections-and-local-credentials.md)
- **Date**: 2026-12-26

## Context

Team Library items go up sealed under the team key once an owner turns encryption on, and it can't be turned off ([core 0152](../../../core/docs/decisions/0152-team-library-items-go-up-sealed-under-the-team-key.md)). The app has to show where a team stands, let the owner turn it on without locking people out by accident, and say why a library is empty.

## Decision

- **One seam.** `ITeamEncryptionCalls` in `TablePro.App.Model`, part of `ITeamCalls`, has the calls. `TableProSync` in `Sync.TeamEncryption.cs` answers them and is the only place that touches the bindings. It maps the core's records and decides nothing.
- **The state is on the Team keys page.** Each team's expander has an encryption row with its state, its progress and what the owner can do. The connections list and the Saved queries pane show the state or the reason a library is missing, with one action. They never offer to turn it on. They also count the items this computer holds back until the owner's has encrypted them, and say nothing while there are none.
- **Null is not ready.** Before the server first answers, the core gives no access for a team this computer can open, and the app shows its items with no reason. For one it can't open, the core gives the reason at once, offline too.
- **Encrypted means every item.** "End-to-end encrypted" shows only once the server says so and this computer waits for no item, for every role. While some wait it says "Not fully encrypted", and the owner's Try again turns encryption on again, since the core resumes nothing at that point.
- **A stopped or ended key points to the Team keys page.** The lists say that edits wait, or stay on this computer for good. Only the Team keys page reads the cause, so only it says who ends the wait: the computer that made the key, or an owner or admin who held the version this computer stopped at.
- **Turning it on follows the server.** Only a team that is off, or was encrypted and is no longer, has the button, and only for its owner. A server that doesn't offer it gets no button. A check that finds the team already encrypted starts nothing.
- **Turning it on is one dialog.** It lists what is in the way, then each person who loses the library by name with their old computers. **Turn on anyway** names exactly the people on screen. When the server finds someone new, the dialog shows the new list and asks again. Enter doesn't start it while anyone is listed.
- **The first publish leads there.** Publishing to an empty team that isn't encrypted opens the dialog for the owner, then goes out. If the team has no keys, the app creates them first, since the core only answers `no_team_key`. A key another computer made meanwhile counts as made.
- **Keep or Remove has no default.** Each item shows its name and all its copy sets: the server, the tunnel and startup commands or the query, with the rest under a row that counts it. A part that can hold a password is marked as not shown. An item whose ID differs from another's only in case offers only Remove. One the server refused once encrypted offers Try again beside Remove, unless it was refused for a password in it. One the owner hasn't approved, or chose not to apply, says so, and a changed destination is said outright under any reason, with the new values. A Keep given before that warning showed is dropped. Keep decides for the team only and approves nothing on this computer, which the text says. An item that changed while the owner decided loses its answer. The owner can answer some and leave the rest.
- **Starting the key over shows the loss first.** The button stays off until the preview is read.
- **Accepting keys without comparing asks twice** once any team the person is in is encrypted, since the keys then open the whole library and not only its passwords.

## Consequences

- The items to send again after a restore are read from the server each time the Team keys page opens, not on every change.
- Approvals to use this computer's credentials stay while any team hides its items or holds some back. An approval names a connection and its destination but no team, and a hidden team still has its connections, so clearing them would only ask again. They are cleared once every team lists all its items.
- A row that converts changes in place. The page is drawn again only when what it lists changed, which keeps the keyboard focus on Pause.
