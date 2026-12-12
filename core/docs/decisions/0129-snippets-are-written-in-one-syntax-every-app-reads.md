# 0129: Snippets are written in one syntax every app reads

- **Status**: Accepted
- **Date**: 2026-12-12

## Context

A SQL editor expands two kinds of snippet: a saved query's keyword, and the statements each grammar offers built in (`builtin_snippets`: `sel`, `ins`, `upd`, `del`, `selj`, `ctab`, `cidx`). Keywords are in the macOS app's `SQLSnippet` syntax, which `sql_syntax::keyword_snippet` parses for Linux (Linux ADR 0050). The built-ins were in GtkSourceView's syntax, which only the Linux editor reads, so the Windows editor could not offer them, and the two kinds had two parsers. Which snippets completion offers, and in which order, was Linux app code.

## Decision

- **One syntax.** The built-ins are written in the keyword syntax: `${N:text}` a field, `${N}` the text of field N again, `${0}` where the caret ends, `${N|a,b|}` a choice, `;;` the caret in text with no field. `keyword_snippet::parse` reads both kinds into the text and each field's byte ranges, choices and final range; `plain_insertion` places the caret in text with no field.
- **One offer.** `tablepro_storage::saved_queries::offered_snippets(queries, connection, grammar)` lists the keywords the connection shows, in `expanding_in`'s order, then the grammar's built-ins whose trigger no keyword takes in any case. Linux's `SnippetLibrary` and the FFI both call it.
- **Completion offers them where a statement can go**, as Linux did: in the `General` scope, and anywhere on an engine that is not SQL, which has only its keywords. `DatabaseSession::complete` takes the `SavedQueryStore` whose keywords it reads, and returns each as a `CompletionKindTag::Snippet` row ranked after functions and before keywords, its trigger the label, its template the insert text and its name in `snippet_name`. A store that cannot be read offers the built-ins alone.
- **The FFI reads a template for the editor.** `read_snippet(template)` gives the text, each field's ranges in UTF-16 units, its choices and the final range; text with no field comes back with the caret `plain_insertion` places as its final range.
- **The keyword field's checks are the core's.** `keyword_check` holds the macOS field's rules in its order (spaces, length, taken where the query shows, a SQL word it shadows), and `SavedQueries::check_keyword` reads whether the keyword is taken. Linux words it as before; the FFI exposes it as `SavedQueryStore::check_keyword`.

## Consequences

- Each app converts the parsed form into its editor's own: Linux into GtkSourceView chunks, a built-in's from specs so its later lines still take the line's indent, a keyword's from text as ADR 0050 has them; Windows into its editor model's fields (Windows ADR 0048).
- A new built-in is written once, and the core's tests parse every one and run each against every engine's conformance suite.
- A typed word that is a built-in's trigger now ranks the built-in first, as on Linux, so a test that typed `sel` for `SELECT` types `sele`.

## Alternatives considered

- **Keep GtkSourceView's syntax for the built-ins and convert it for Windows.** It reads every `$` as a stop, and two syntaxes in the core would need two parsers.
- **Have each app merge keywords and built-ins.** The order and the shadowing rule are the same everywhere, so they belong to the core.
