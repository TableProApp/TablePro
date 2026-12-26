# 0063: Team Library encryption screens

- **Status**: Accepted; amends [0031](0031-team-library-and-team-keys.md) and [0033](0033-team-library-connections-and-local-credentials.md)
- **Date**: 2026-12-26

## Context

Team Library items go up sealed under the team key once an owner turns encryption on, and it can't be turned off ([core 0152](../../../core/docs/decisions/0152-team-library-items-go-up-sealed-under-the-team-key.md)). The app has to show where a team stands, let the owner turn it on without locking people out by accident, and say why a library is empty.

## Decision

- **One seam.** `ITeamEncryptionCalls` in `TablePro.App.Model`, part of `ITeamCalls`, has the calls. `TableProSync` in `Sync.TeamEncryption.cs` answers them and is the only place that touches the bindings. Until the core has the calls, each fails with `sync.not_supported` and no team carries a state, so no screen changes.
- **The state is on the Team keys page.** Each team's expander has an encryption row with its state, its progress and what the owner can do. The connections list and the Saved queries pane show the state or the reason a library is missing, with one action. They never offer to turn it on.
- **Turning it on is one dialog.** It lists what is in the way, then each person who loses the library by name with their old computers. **Turn on anyway** names exactly the people on screen. When the server finds someone new, the dialog shows the new list and asks again. Enter doesn't start it while anyone is listed.
- **The first publish leads there.** Publishing to an empty team that isn't encrypted opens the dialog for the owner, then goes out. If the team has no keys, the publish creates them first.
- **Keep or Remove has no default.** Each item shows its name and its server or query in full. An item that changed while the owner decided loses its answer. The owner can answer some and leave the rest.
- **Starting the key over shows the loss first.** The button stays off until the preview is read.
- **Accepting keys without comparing asks twice** once any team the person is in is encrypted, since the keys then open the whole library and not only its passwords.

## Consequences

- The app counts the items no one can open from the preview it read before the restart, so the offer to remove them lasts until the app closes. The core has to report the count to change that.
- A row that converts changes in place. The page is drawn again only when what it lists changed, which keeps the keyboard focus on Pause.
