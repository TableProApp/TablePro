# 0048: Snippets with tab stops

- **Status**: Accepted; amends 0002 and 0011
- **Date**: 2026-12-12

## Context

The macOS editor expands a saved query's keyword into a snippet: its fields are filled in with Tab and Shift+Tab, a field written twice changes in every copy, a choice field offers its choices and Escape leaves the snippet. The Linux editor does the same and also offers each grammar's built-in statements. The Windows editor's completion offered neither (0002), and a saved query's keyword could not be set here (0011). The core now writes both kinds in one syntax, offers them and reads a template into fields (core 0129).

## Decision

- **Completion offers snippets where a statement can go.** `DatabaseSession.CompleteAsync` takes the app's `SavedQueries` and returns the keywords this connection shows and the built-ins they do not shadow as `Snippet` rows, ranked by the core after functions and before keywords. A row shows the saved query's symbol, its trigger and its name, and Narrator reads "sel, SELECT … FROM … WHERE".
- **Taking a snippet** replaces the word with its text as one undo step and selects every copy of its first field; text with no field goes in with the caret where `;;` or a closing `()` puts it. `SqlSnippet.Read` reads the template through the core, and the editor model keeps the fields.
- **Filling it in** is the macOS `SnippetSession`, ported to `TablePro.Editor.Model`: Tab goes to the next field and past the last to the final stop, Shift+Tab goes back and stays on the first, typing in a field types in its copies, and a completion taken in one copy goes into all of them. An edit across a field's edge, a caret outside the snippet, Undo of the insertion, a new text and Escape end it. The list takes Tab and Escape first; with Vim on, Tab moves only in Insert mode, and Escape also leaves Insert mode.
- **A choice field** opens a `MenuFlyout` of its choices at the field when Tab reaches it; a pick replaces every copy as one undo step, and a pick after the snippet moved on is dropped.
- **The fields are outlined** one pixel in the gutter number color while the snippet is open, as macOS outlines them in its secondary label color, an empty one as a thin box.
- **The Saved queries pane's Insert in editor inserts a snippet** at the place 0011 gives it, so a saved query's fields are filled in as its keyword's are. Open in new tab keeps the text as saved.
- **The save and edit dialogs set a keyword**, checked as it is typed by the core's rules with the macOS words (a space, its length, one in use where the query shows, and a warning for a SQL word it shadows), with the macOS help under the box.

## Rationale

- The core decides what a snippet is and which are offered (core 0129), so all three apps expand the same text. The model owns the fields, so `tests/TablePro.Editor.Model.Tests` runs the macOS session's cases case for case.
- WinUI's `MenuFlyout` is the native list of choices at a point, as `NSMenu` is on macOS.

## Consequences

- A typed word that is a built-in's trigger ranks the built-in first, so Enter after `sel` takes it, as a row that changes the word does (0002).
- Snippets have no UIA element of their own; moving between fields moves the selection, which the text pattern reports.
