# 0066: A page for each vault

- **Status**: Accepted; amends [0031](0031-team-library-and-team-keys.md) (Team keys page)
- **Date**: 2027-01-01

## Context

A vault has its own people and its own key ([core 0160](../../../core/docs/decisions/0160-a-vault-has-its-own-people-and-anyone-with-a-seat-can-make-one.md)). Whoever has a seat can make one, so people who never managed a team now add and remove others, and answer questions about keys. The Team keys page shows one card per team and has room for one key's state and members.

## Decision

- **Vaults are listed on Team keys.** Settings gets no new entry. The page keeps its name, which the texts of the app already send people to, and its card in Settings names vaults only while a team offers them.
- **Each vault opens a page of its own.** It holds the vault's people with what each may do, the state of its key with one button for what comes next, and its name, Leave and Delete.
- **New vault makes the vault first, then puts the people in.** A person the server refuses stays in the dialog with why, and trying again sends only who is left. The vault is there by then, so closing the dialog opens its page. Create waits until the team's owner is known, since the owner gets into every vault. When its answer is lost, the name and the team stay as they were: the core finds the vault by both. Team keys has the button, and so has File > Vault, which is hidden until a team offers vaults and leads to each vault's page too.
- **The server's list decides what shows.** `TeamVaultsModel` reads it for each team. A server that keeps vaults closed answers `sync.not_found`, and then nothing here shows them. Team Library names only teams with a vault this person is in, so the account's own teams are asked too: someone in no vault can still make one. The list is read again when Team Library changes, when a page opens and after ten minutes.
- **The core says what comes next, the app says it in words.** `VaultKeyNotes` turns each state of the key into named strings, by who reads it: whoever can act reads "you". Tests go through every state for every reader.
- **New keys that a vault waits on are compared.** The dialog leaves out accepting them without comparing, since a server could have made the key up.
- **A change that may lose the vault asks twice.** Removing someone and leaving first ask the core whether anyone else can still open the vault. When the danger comes up only as the change is sent, the question is asked again with the warning.
- **A role changes from a menu, not a combo box.** A closed `ComboBox` changes its choice on every arrow key, and each would go to the server.
- **Changes to a lost vault stay until someone decides.** The core keeps them. Team keys lists them, copies queries and folders to My Queries, and discards them after a question.

## Consequences

- The window's UI tests have no team to sign in to, so the pages are covered by tests of their models.
- The page is drawn again whole after each change, and puts the keyboard back on the control it was on. When that one is gone, the keyboard goes to the page's back button.
- A computer that can't open a vault doesn't know who else can, so its page says nothing about anyone waiting for a confirmation.
