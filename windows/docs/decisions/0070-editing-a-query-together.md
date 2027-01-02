# 0070: Editing a query together

- **Status**: Accepted
- **Date**: 2027-01-01

## Context

The core merges the text of a vault's query that several people edit at once, and keeps its sealed log ([core 0164](../../../core/docs/decisions/0164-people-edit-a-vault-s-query-together-and-the-server-orders-the-edits.md)). The app has the editor. The core and the editor must never hold two texts.

## Decision

- **Only after a click.** A tab joins when the person chooses Edit together, in the bar under the editor or in the Query menu. Before that the app opens nothing. Leave, or closing the tab, ends it. A restored tab doesn't join by itself.
- **The bar shows only where it works**: for a tab on a team's query whose vault the core says can be edited together. F6 reaches it between the editor and the results.
- **One session per tab.** `LiveQuerySession` is the only way a change passes between the editor and the core. What the person types is told at once, through the editor's undo history. What others typed is taken on the UI thread, between two key presses.
- **One session per query.** The same query can have a tab in two connections' workspaces. Edit together in the second one brings the first to the front, in whichever window it is.
- **The core keeps the undo history** of a text that is edited together. Undo takes back only the person's own typing. The editor's own history starts empty again when the tab leaves.
- **A word still open in an input method isn't in the document**, so nothing of it is shared before it's done and the core is never told of one.
- **The others' carets** have a color and a name. The names stand after the end of the line and never over SQL. In a contrast theme the carets differ by their line.
- **One message at a time** above the text. `LiveNotice.Of` has the order: what keeps the person from going on comes first. If the keyboard is on its button when another message takes its place, it goes to that one's button, or to the editor if there is none.
- **Joining has an end.** After 45 seconds the core says why it isn't in yet, and the message offers Try again. It goes away by itself once the tab is in.
- **Whoever loses the vault has nothing to join again.** A session that stopped ends as soon as the library says that the vault is gone or takes no live editing any more. The message says so, and the bar goes.
- **Run asks** when somebody changed the statement in the last three seconds, or when part of the text came under an older key. It then runs the text as it was at the click. A plan that runs the statement asks too, also with Safe Mode off.
- **The library doesn't replace the text** of a tab that is edited together. The core compares each saved version with the shared text, and asks where both changed the same lines. An answer counts only for the saved text the dialog showed. If another was saved meanwhile, it asks again.
- **A text that differs is never mixed in.** Where the others have another text than an unsaved tab, the person's own goes in a tab of its own. The core hears that it is kept once that tab is there and the session file has it. Without a connection, or while the session file can't be written, there is no such tab. The session then ends, and the editor and the core keep the text.
- **Text that can't go out any more is offered** on the teams page, with the reason: the vault is lost, the role only reads, the vault takes no changes or the query was deleted. Sign out says that text which never reached the others goes.

## Consequences

- Nothing shows that somebody has a query open without editing it together.
- Narrator hears when the tab goes offline and when it is together again, with who is here. Who came and went it hears at most once in ten seconds, and never over something else.
