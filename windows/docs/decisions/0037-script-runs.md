# 0037: Run All as a script with an error policy

- **Status**: Accepted
- **Date**: 2026-12-11

## Context

Run with nothing selected sent the whole text as one run, which the driver split and sent on its own terms: a failure anywhere ended the run, and the pane listed only the result sets. The core runs a script batch by batch with an error policy and a structured log since #4656 (`tablepro_core::script_run`), and the Linux app lists that log. The macOS app stops a script at its first failed statement and goes on past a failed `GO` batch on SQL Server, as sqlcmd does.

## Decision

- **Core.** `script_run::plan_script` splits a text into the batches Run All sends, with each batch's place in the text, the engine's own policy and the plan's warnings; `script_run::gate_batches` marks what Safe Mode keeps back and lists what it asks about. The Linux app's planner and gate now call them. The FFI's `DatabaseSession::plan_script` returns both at the session's Safe Mode level, with offsets in UTF-16 units.
- **The split never cuts what one run would send whole.** On MySQL the plan takes the driver's own rule, now `sql_syntax::script::mysql_statements`: a text only the server can split, as a routine body with no `DELIMITER` line or a string whose backslash the session's sql_mode decides, is one batch sent as written. On PostgreSQL a plain string holding a backslash sends the whole text as one batch, since only the session's `standard_conforming_strings` says where it ends. On every engine the statement an open string or comment is in goes with the rest of the text, as the DuckDB driver sends it, so the server refuses it instead of running it cut short.
- **Nothing runs between two statements.** `RunOptions::script_part` tells the driver where a run sits in the script: the first run carries the text of every statement, the middle and last ones follow it. The MySQL driver sets the session up once before the first (the select limit every statement needs, a read-only transaction kept open to the last) and asks its own questions once after the last (where a `USE` left it, the transaction state); inside the script it says only what a BEGIN, COMMIT or ROLLBACK did. So `ROW_COUNT()`, `FOUND_ROWS()` and `SHOW WARNINGS` see the statement before, as in one run. The batch loop asks once where the session stands when the script stopped before its last statement, which also ends what the first run set up, and lists a stop between two runs of a `GO n` batch. SQL Server describes each batch before it runs, in one run as in a script, so its driver keeps asking after each batch.
- **Interop.** `DatabaseSession.PlanScript` gives a `ScriptPlan`. `QueryEditor.RunScript` returns a `ScriptRun` at once, as `Run` does: `ReadEventsAsync` gives one `ScriptEvent.Batch` per batch reached on the reading context and `Finished` last, a `CancellationToken` fires the core's cancel, `GetResultSet` and `ReleaseSet` reach a result's rows by its index.
- **Which runs are scripts.** Run with nothing selected plans the document's text. Two batches or more, or one batch sent several times (`GO n`), go through `RunScript`. One statement runs as Run statement does, so its rows still sort by running it again and edit in place. A selection and Run statement run as before.
- **Policy.** Settings > Queries > When a statement fails: As the database does (the default, the plan's own policy), Stop the script, or Go on with the next statement. A setting, not a per-run choice: the other apps always run the engine's own policy, which stays the default, and Run keeps one key. `scriptErrorPolicy` syncs in the `general` category (core 0091).
- **Safe Mode.** Each batch is judged on its own, as on Linux. Read-Only never sends a write: it reports each one as a failed statement, so the policy decides whether the script goes on past it; a script it keeps back whole opens no connection. Confirm writes asks once about every write it lists.
- **Results pane.** A list beside the grid has a line per result of each batch, in order: rows with their count and time, a command's rows affected, a notice, a failure worded from its code, a timeout, a stop, a batch never sent, and the plan's warnings first. Picking a line shows its rows in the grid, or what it said where the rows would be. The first result shows as it arrives; once the run ends the first failure is picked, its words go on the error bar and Go to error places it in the editor. Results kept per run lets the oldest sets go, and their lines say so.
- **The tab.** The history keeps the script as one run, failed when any batch failed. Fix with AI sends the failed batch's text. A script's rows are read only, since running its statement again on its own is not what produced them; a sort orders the rows held.

## Consequences

- The plan and the gate are one code path on Linux and Windows; the macOS app can take them when its editor moves to the core.
- A text of one statement keeps the single-run path, so a script of one never shows the list.
- The UI tests cover a three-statement script with a failure, under the engine's policy and under Go on; the pane's wording is covered by `LocalizationTests` and review.
