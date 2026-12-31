# 0065: Team vaults in the lists

- **Status**: Accepted; amends [0031](0031-team-library-and-team-keys.md) (Connections page, Saved queries pane)
- **Date**: 2027-01-01

## Context

A team can have several vaults, each with its own people and its own key ([core 0160](../../../core/docs/decisions/0160-a-vault-has-its-own-people-and-anyone-with-a-seat-can-make-one.md)). The core lists each vault as a team of its own, with the team it belongs to and its name. The first vault has the team's id. A server can keep vaults closed, and most teams have only the first one.

## Decision

- **A vault stays a team to the app.** `TeamView`, `QueryPlace` and every call already go by the scope's id, so moves, conflicts and unsent edits need no second kind of place. `TeamView.VaultOf` tells a later vault from a team's first.
- **Nothing changes until a second vault exists.** `TeamLibraryModel.Vaults` is empty until then, and the lists, menus and questions read as before.
- **One place names them.** `TeamVaultNames` makes the name the lists, the menus and the questions use. It adds the team's name once the lists hold several teams, and a number while two vaults of one team have the same name. The number goes by the id, so every computer shows the same one.
- **Each vault is a section.** The Connections page gives each its own row, also while it is empty, with its own count of conflicts and edits not uploaded. The Saved queries pane does the same through its team sections.
- **A paused vault is one people read.** Once the plan or the server's license takes no changes, `TeamView.TakesChanges` is false and nothing offers to edit, delete, publish or move there. This holds for a team without vaults too.
- **A later vault speaks for itself.** The team's texts name its owner, its admins and the team key. `TeamLibraryNotices.TextKey` picks the vault's own words.
- **A list never makes a vault's key.** The owner's first publish makes a team's first key. A later vault's key belongs to whoever made the vault and may wait for a comparison, so a publish there sends nothing and says why, and no move goes there.

## Consequences

- A conflict in someone's own synced items counts beside no vault. The Saved queries pane and Settings still show it.
- The number after a name can change when another vault of that name is made or renamed.
