# 0122: A screen's states, counts and codes live in the core, and each app words them

- **Status**: Accepted; amends 0010
- **Date**: 2026-12-08

## Context

The three apps build the same screens: a pane that loads, comes back empty or fails; a bar that counts pending changes; a line under a run's results; an export's result; the History pane's filter; a Safe Mode picker; a shortcut list. Each app works out the same states and counts for them on its own, so nothing keeps the rules the same: which failure offers Retry, how a duration reads, when a transfer counts as failed. The Mac's redesign put some of these models in a Swift target both Apple apps share (`apple/Packages/TableProCore/Sources/TableProUIModels`), which Linux and Windows cannot read.

Principle 5 of `core/AGENTS.md` already splits an error this way: the core gives a stable code and typed fields, and an app words it. No decision said whether anything else a screen shows may move into the core, so the Mac kept its models in Swift.

## Decision

What a screen shows that holds no word moves into the core: its states, counts and codes, and the rules between them. Every word, symbol, colour and layout stays in each app.

### In the core

- **A pane's state.** `tablepro_core::ui_model::PaneState` is loading, empty, empty under a filter, failed, unavailable with a reason, or loaded with a stale failure beside its rows. `PaneState::resolve` applies the rule the Mac's tool panels follow: rows on hand always show, loading only while nothing is on hand, and a failure fills the pane only when it has nothing to show. A pane with a failure offers to read again (`offers_retry`), after the failure's own recovery steps. The failure is the caller's type: a Rust app passes its error, the FFI an `ErrorInfo`.
- **Recovery.** `ErrorCategory::recovery` lists the steps that can get past each category's failure, the main one first: Retry, Edit Connection, Show Details. Retry is among them only where trying again alone can work: never for a setting, a login or a file that has to change first, nor for a write whose outcome is in doubt. A step only one platform has, such as installing a plugin or opening the system's privacy settings, is the app's, ahead of the core's.
- **Pending changes.** `ChangeSummary` counts the rows a save inserts, updates and deletes, and `ObjectChanges` adds them up across tables. `TabChangeTracker::change_summary` counts a table tab's edits by row: a deleted row with edits counts once, as a delete.
- **A run's outcome.** `RunOutcomeSummary` counts a run's result sets, rows and changed rows as they finish, with how it ended. It counts no statements: a run's events mark no statement's end, and a procedure's call can return two result sets and then complete as a command. `DurationDisplay` is the one way to show a duration: under a millisecond, whole milliseconds under a second, seconds to the hundredth under a minute, then minutes and seconds, each rounded to the unit shown.
- **A transfer's outcome.** `TransferOutcome` holds an export's, import's, backup's or restore's items, each waiting, running with its progress, done with its size, failed, skipped or cancelled. It counts them and gives the whole transfer's state, where a failure decides over a cancel.
- **The History filter.** `tablepro_storage::query_history::HistoryFilter` holds the History pane's text, scope, sources, outcome and time range, says whether it is the pane's default, and builds the `HistoryQuery`. The default shows the person's own runs, from the editor and Explain. The app passes the start of its local day for Today, since the day is the app's calendar's.
- **Safe Mode's axes.** `SafeModeLevel::tile` and `SafeModeLevel::from_tile` map the six stored levels one to one onto a picker's four tiles (Off, Ask First, Ask with proof, Read-Only) and its every-statement switch, so a picker never widens or narrows what another app stored.
- **Commands.** `KeymapAction::context` says where a command's key reaches: everywhere, the editor or the grid, as the Mac's command registry places each. `keymap::conflicts` finds two commands on one chord where both can be reached at once. The default keys stay each app's: they follow each platform's conventions, which differ on purpose (0058, Context).

### Through the FFI

Each crosses as tags and numbers, never text the app shows:

- `ErrorInfo` gains `category` and `recovery`, set for a driver's error.
- `resolve_pane_state` resolves a pane's read; `PendingSummary` gains `changes`; `QueryRun::outcome_summary` gives a run's counts so far; `duration_display` takes microseconds; `transfer_outcome` reads a list of item states.
- `history_pane_filter_default`, `history_pane_filter_is_default` and `history_pane_search`, which builds the `HistoryFilterArg` that `QueryHistoryStore::search` takes.
- `safe_mode_axes` and `safe_mode_for_tile`.
- `keymap_action_context` and `keymap_conflicts`, over the actions the keymap file names.

### The Mac

The Mac's Swift models stay until the slice that holds each moves to the core (0010). It now reads two things through the core, where the core's reading is the Mac's or better:

- `parse_app_link` reads `tablepro://connect`, `tablepro://settings` and `tablepro://integrations/start-mcp`. `AppLink::OpenSettings` gains the page a second segment names, which the Mac's Settings opens. Import, share and pairing links stay the Mac's: the core reads none of them.
- `parse_query_plan` reads PostgreSQL's, MySQL's, SQLite's and CockroachDB's plans. Their JSON nests up to 512 deep, as Foundation read it, where serde_json alone stops at 128. The Mac's other plan formats stay Swift until the core has them.

It keeps its own connection URL parser and SQL formatter. The Mac's parser reads SSH routes, MongoDB host lists, a table and filter to open, a Safe Mode level and an environment from a URL, where `parse_connection_url` refuses those. The Mac's formatter takes eleven settings, where `format_sql` takes none.

## Rationale

- **One rule, three apps.** The states and counts are the same facts on every platform; only their words differ. Kept in each app, they drift.
- **Words stay out.** The core holds no translation catalog (Principle 5), and each platform words a state in its own voice: a pane that failed reads one way in the HIG and another in Fluent.
- **Generic failures.** A Rust app keeps its typed errors and the FFI its `ErrorInfo`, so no error is flattened to cross the boundary.
- **Default keys are a platform's facts.** Cmd+Enter runs the statement at the caret on the Mac, and Ctrl+Enter the whole text on Windows. A shared table of defaults would hold three platforms' choices in one place without sharing any.

## Consequences

- Linux and Windows read the models as they rebuild those screens; until then the FFI surface has no caller outside its tests, and the Windows bindings carry it unused.
- A new state, count or recovery step is a Rust change with its tests, and each app words it.
- The Mac's Swift models and the core's are two homes for the same rules until the Mac's slices move. A change to a rule changes both, in one pull request.
- The Mac's deep links and plan view now depend on the core's grammar and parsers, which `windows/` and the Mac test from their side.
- A link's table or database name is decoded once. The Mac decoded `%2520` twice, as a space, where it now reads `%20`, and dropped a segment holding a `%` that did not decode, where the link now fails. A connect or integrations link with a `.` or `..` segment fails too, where the Mac opened a table or database by that name: the URL standard would resolve it, and `table/x/../../query` would open a query the link does not seem to. A Settings link that does not decode still opens Settings.
- A PostgreSQL plan's extra node properties read as JSON: an array as `["id"]` and a boolean as `true`, where the Mac printed Foundation's descriptions.

## Alternatives considered

- **The Swift target alone (the Mac redesign's first plan).** Both Apple apps share it, and Linux and Windows would build the same rules a third and a fourth time.
- **Presentation with words in the core.** A string catalog in the core breaks Principle 5 and makes every app's voice one app's.
- **Shared views.** No toolkit spans AppKit, GTK and WinUI natively (0001).
- **Move the Mac's connection URL parser and SQL formatter now.** Either would drop what the Mac's users rely on: the URL options above, and every formatter setting.
