# 0050: The SQL editor's snippets move into keyword saved queries

- **Status**: Accepted
- **Date**: 2026-11-29

## Context

The Linux SQL editor offered the user's own snippets from `.snippets` files in a folder, in GtkSourceView's format, scoped to an engine by `languages`. The macOS app never had snippet files: a saved query with a keyword expands in the editor, and that keyword syncs with the query. Sync on Linux carries saved queries, so a folder only this device reads was a second, unsynced way to do the same thing. The Linux betas shipped the folder, so users may have files in it.

## Decision

The editor's own snippets are saved queries with a keyword, read and written by the core's saved-query store, with the macOS app's rules. A launch copies the snippets folder into saved queries once, and Preferences no longer names the folder.

## Rationale

- **One model.** Keywords already sync, and a keyword typed on the Mac expands on Linux.
- **One parser.** `tablepro_core::sql_syntax::keyword_snippet` is a port of the macOS `SQLSnippet` parser, with its tests case for case, so Windows can use it too. A keyword's text has `${N}`, `${N:default}`, `${N|a,b|}`, a number written twice mirrors, `${0}` is the final stop, `\${` is a literal `${` and `;;` is where the caret ends. A bare `$1`, `$$` or `$tag$` stays as written, so PostgreSQL parameters and dollar quotes no longer need keeping out, as GtkSourceView's format required.
- **The Mac's rules.** A saved query is for one connection or for all, never per engine. A keyword is unique where its query shows: one with no connection collides with that keyword anywhere, compared NFC-lowercased, at most 64 characters, no whitespace. Completion offers the connection's own keyword before a global one, then the one created first (`expanding_in`). The core's built-in snippets per grammar stay as they are, and a keyword with a built-in's trigger replaces it.

## Consequences

- **The editor.** A keyword's text that parses becomes a `GtkSourceSnippet`: a chunk per stop, a mirror as GtkSourceView's own `$N` chunk, the stops numbered again from 1 since Tab moves from N to N + 1. Its chunks are flat, so a field nested in another is part of the outer one's text. GtkSourceView has no list to pick a choice from, so a choice field starts at its first choice. Text with no fields goes in as written, with the caret at its first `;;`, else between a closing `()`, else at the end. Unlike GtkSourceView's own snippets, a keyword's later lines take no indent from the line it is typed on.
- **The move.** `services/snippet_move/` reads the folder with GtkSourceView's `SnippetManager`, the first snippet per language and trigger as the editor offered it, and converts each one's chunks as GtkSourceView expands them: `$N` becomes `${N}`, `$0` becomes `${0}`, a default stays, a backslash keeps the next character, backticks expand what they hold, and text GtkSourceView wrote as `${` becomes `\${`. GtkSourceView reads `|` as a filter only after a variable (`${$1|upper}`, `${2:$1|upper}`), and the filter is dropped, keeping the stop's text; `${1:x|upper}` writes `x|upper` there and stays so. A variable such as `$CURRENT_YEAR` stays as its name, since a saved query has none. A stop held twice writes its last default where `$N` repeats it, as GtkSourceView does. A backslash just before a stop moves into that field's text, since the keyword syntax reads `\${` as an escape. Text that would read `;;` or a closing `()` as the caret gets a `${0}` at the end, where GtkSourceView left the caret.
- **Scope and keywords.** Each snippet becomes a query with no connection, whatever its `languages` named, named by the snippet's name or else its trigger. One text two languages share is one query. The trigger is its keyword when `SavedQueries::import` takes it: an SQL word, a keyword that is not one word, or one in use anywhere is dropped and the query still moves, as the macOS import does. Of two snippets with one trigger, the `sql` one comes first, then each engine's in the order of its language id, so the snippet written for every engine keeps it. A name the place holds takes `<name> (2)`, and a query already saved under its name with its SQL is skipped, so a move cut short and run again writes nothing twice.
- **Once.** The `snippets-moved` setting records the move once the queries are written; a launch whose write failed tries again. The files stay in the folder, and nothing reads them after.
- **Dropped.** A snippet's description, and Tab reaching a stop numbered after a gap, which GtkSourceView skipped and a keyword visits.
- The Saved Queries dialog sets a query's keyword, checking it as it is typed with the macOS wording, shows it on the row, and heads the queries with no connection All Connections.

## Alternatives considered

- **Keep the folder beside keywords.** Two ways to write one thing, and only one of them syncs.
- **One query per engine named in `languages`.** A saved query has no engine scope on any platform, and a connection scope would need a connection that may not exist.
- **Keep GtkSourceView's syntax in saved queries.** It reads every `$` as a stop, which breaks PostgreSQL text, and the Mac reads the other syntax.
