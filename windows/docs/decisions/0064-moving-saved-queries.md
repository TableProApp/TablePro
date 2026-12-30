# 0064: Moving saved queries between My Queries and a team

- **Status**: Accepted; amends [0031](0031-team-library-and-team-keys.md) (Saved queries pane)
- **Date**: 2026-12-30

## Context

The core moves single saved queries and folders between a person's own queries and a team's library as one copy, and an undo is a move back ([core 0157](../../../core/docs/decisions/0157-a-vault-is-a-team-scope-and-queries-move-into-it.md)). Until now the pane could only publish every saved query, and a team's query opened as loose text whose save made a second query.

## Decision

- **One tree.** My Queries and each team are sections of the pane's one `TreeView`, so a drag, the selection and the keyboard cross between them. While someone can move items, both show even when empty.
- **The model decides.** `QueryMoveRules` says what can move where, `QueryMoveFlow` runs, answers, undoes and redoes moves, and `QueryMoveWords` picks the text for a state or a code. The pane shows them and asks through `IQueryMoveView`.
- **A row is a place and an id.** One id is in two places while a move is paused, so nothing looks a query up by its id alone.
- **Select has check boxes.** `TreeView` has no selection with Ctrl and Shift, so Select turns on its check boxes, as Home does. The tree also checks a folder once everything it shows is checked, but the pane leaves out the queries of other connections. The tree doesn't tell which box the person clicked, so a checked folder always moves whole, and the question says how many of its queries are from other connections and not shown. It says the same after a right-click or a drag. To move only the queries that show, move them outside Select.
- **Every command works without a mouse.** The context menu and the command bar both have Edit, Copy to My Queries, Move to, Show move status and Cancel move. Undo and Redo are in the command bar and on Ctrl+Z and Ctrl+Y while the pane has the focus, whatever tab is in front. Dragging is one more way to move.
- **Undo doesn't ask.** It moves each item back to the folder it came from, or to the top level when that folder was deleted, also while the move waits. What an undo couldn't move is what the next one tries, unless it is gone or in both places by now.
- **A team's query is saved in its tab.** `QueryTab` keeps a `TeamQueryOrigin`: the text the person started from, which the core compares with the library's. A save that went through becomes the next origin, sent or not. One whose end couldn't be read becomes it once the library shows that text. The Edit dialog follows the same rule (`TeamQueryDraft`).
- **A teammate's text is read before it is a start.** Once a held edit is discarded, the tab keeps the origin it had, so the next save meets a newer team version as a conflict. Only the version the person chose in the conflict dialog becomes the origin while their own text stays.
- **Unsaved until proven.** After a save, the tab reads the edits the core holds. A conflict, a refusal or a list it can't read leaves the tab unsaved, and it takes nothing from the library until that is settled. After a refusal the next save starts from the library's copy, which is the refused text.
- **One query per call.** The core refuses a whole `save_team_queries` call when one query moved away, and names none. Each tab sends its own, one at a time, so one gone query never holds back another tab's.
- **A gone query stays in its tab.** Nothing else has the text, so the tab stays on the team's query and unsaved until a new query is saved, with the text as it is then.
- **Publish waits for moves.** It creates the keys it needs, waits for a running move, then reads the moves and the person's queries, and leaves out those that wait, are paused or differ. It says how many a move has, with those the core left out. Otherwise it would write a second copy of a moved query.

## Consequences

- Publish saved queries to team stays for a person who wants a copy of everything in the library.
- Deleting or renaming a team's folder isn't offered. Its queries can be moved, edited and deleted.
- A team query open in another window opens in this one too, as a file does. Both tabs save to the same query, and the later save meets the earlier one as a conflict if both changed the text.
- Closing several tabs asks about them one after another and stops at the first that stays open, as for files.
