# 0095: Open Quickly ranks in the core, and SQL Server's plans come from the driver

- **Status**: Accepted
- **Date**: 2026-12-11

## Context

Two rankers answered the same search. The Linux app's Open Quickly (`ui/quick_open/{matching,search_index}.rs`) sorted a prefix before a substring before a subsequence. The Windows palette ran a C# port of the macOS quick switcher: its fuzzy scorer, its `schema.name` search and its weights. Neither was in the core, so a third app would write a third. ROADMAP C-13 moves Open Quickly into the core, and W-51 lists past queries in the Windows palette, which only Linux showed.

The core's `ExplainVariant` already had a driver step, a plan the driver fetches itself, but no driver offered one and no app could run one: the Windows app threw for it. The macOS app offers SQL Server's estimated and actual plans as driver plans and parses the showplan XML they return.

## Decision

### Open Quickly

- `tablepro_core::quick_open` is the macOS quick switcher's ranking: `FuzzyMatcher`'s scorer over grapheme clusters (greedy past 1,024 characters or a 64-character query), `QualifiedSearchQuery`'s lenient `db.schema.name` reading, `QuickSwitcherRanking`'s weights (a kind's weight, the person's frecency, an open tab, a schema other than the one browsed) and its Recent group and kind sections. At most 200 rows per search or section, 10 recent rows.
- An app builds a `SearchIndex` once per set of rows (`QuickOpenItem`: key, name, kind, subtitle, keyword, location and flags) and ranks it per keystroke with `search` or `browse`, cancellable. `QuickOpenItem::body` is text a row is found by but never shows, at the subtitle's weight, so a word on a past query's second line still finds it; only its first 4,096 grapheme clusters are indexed, since a script can run to a megabyte.
- The FFI gives `QuickOpenIndex`. The Windows palette ranks every row through it and keeps only its own items, scopes and frecency store; Linux's Open Quickly ranks through the core directly and keeps its sources, rows and what each row opens.

### Past queries

- `QueryHistory::past_queries(connections, limit)`: runs that succeeded, started from the editor or Explain (`HistoryFilter::DEFAULT_SOURCES`), one row per statement and connection, whitespace around it aside, the newest run of each, pins aside. Runs are read 50 at a time, newest first, up to 5,000 per connection; each connection is read apart and the lists interleaved before the cut, as macOS reads them, then newest first. A row's name is its first line with text, cut to 120 characters, its head the statement's first 4,096 characters, which a search reads, and its key `history:` and the SHA-256 of the trimmed statement. `QueryHistory::statement(id)` reads the whole statement when a row opens, so a list of megabyte scripts holds only their heads.
- The FFI's `QueryHistoryStore::past_queries(connection, project, limit)` and `statement(id)` read the palette's own connection and every connection the shown project holds, the whole library outside a project; Linux reads its connection alone, as it did.

### Driver plans

- `EditorSession::explain_plan(variant, statement, options, sink)` runs a variant. Its default runs a prefix variant as `run` would with the prefix, and refuses a driver variant with `UnsupportedFeature::QueryPlan`; `ByteLimitedEditor` forwards it under the run's byte limit.
- SQL Server offers `estimated` (`SET SHOWPLAN_XML`, plans only) and `actual` (`SET STATISTICS XML`, runs the statement), format `sqlServerShowplanXML`. One locked turn on the editor's connection sends the setting, then the statement without the origin describe and keeping one row per set, then turns the setting off past the run's cancel, within the cancel grace. A session that cannot turn it off ends, since it would plan every later run instead of running it. Only plan documents are held, under the run's byte limit, and showplan XML the statement itself read gives its bytes back once the server's own plan column shows, which wins. The plan is one result set of those documents, ending with `ByteLimit` when the limit left some out. A timeout or cancel keeps its own end; a statement the server returned no plan for, or one it refused, fails the run.
- `plan::parse` reads `sqlServerShowplanXML` with a port of the macOS parser on roxmltree, DTDs refused.
- The FFI's `QueryEditor::explain(variant_id, statement)` runs any variant of the editor's engine, and `DatabaseSession::gate_explain` gives its Safe Mode gate: a prefix variant is judged as the text it sends, a variant that runs the statement as the statement, and a plan-only one as a read unless a statement in it opens with SET or USE, which SQL Server runs while it plans.

## Rationale

- One ranking means the same row comes first for the same typing on every app, and the macOS one is the reference the others port.
- An index built once and ranked per keystroke keeps a 50,000-object catalog off the UI thread and the FFI crossing to a list of positions.
- The plan setting belongs to the connection, so only the driver can promise it goes off again; an app sending three statements could not.

## Consequences

- Linux's Open Quickly orders matches as macOS and Windows do. A dotted search matches the container and the name each fuzzily, so `sales.orders` also finds `sales.order_items`; it found only a name typed whole before. A past query no longer comes from a run with no source or a run an MCP client made.
- Another engine's driver plan is a `explain_plan` override and a variant; the app needs nothing new.
