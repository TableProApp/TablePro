# 0140: Server variables and status are read through the FFI

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

PostgreSQL, MySQL/MariaDB and SQL Server each expose server variables and status counters in their own catalogs and with their own scope rules. Windows needs one read that returns the same rows on every engine, without a second mapper per app. The macOS app already has parts of this in its server dashboard.

Three facts shape the rows:

- PostgreSQL's `pg_settings` words its categories and descriptions in the server's language. Its statistics views and SQL Server's `sys.dm_os_sys_info` describe nothing, so any category or description beside their counters would be words the core writes.
- `sys.dm_os_performance_counters` reads a counter by its `cntr_type`. 65792 is the value now. 272696320 and 272696576, the counters named per second, hold a count since the server started, and their rate takes two readings. 537003264 is a ratio whose denominator is a base counter, type 1073939712, under the same object and instance. 1073874176 averages over a base and also takes two readings.
- MySQL's `SHOW GLOBAL` statements cannot alias their columns, and the tables that can name a status counter in capitals on MariaDB.

## Decision

`ServerSettingsDialect` sits beside the other engine dialects, reached through `SqlDialect::settings()`. It is `None` for an engine whose settings the app does not show. It answers two statements, `variables_sql()` and `status_sql()`, and the column names each answers with.

A statement aliases its columns to `setting_name`, `setting_value`, `setting_unit`, `setting_category` and `setting_description` for the server's own words, `setting_category_key` and `setting_description_key` for words the core would otherwise write, and `setting_measure`. Where a statement cannot take aliases, the dialect names the native columns instead, as MySQL's `SHOW GLOBAL` does. `read_settings` maps the rows by those names, turning numbers into text and reading a missing or empty column as absent. A category or description is `SettingText::Server`, shown as it is, or `SettingText::App`, a key such as `postgres.xact_commit` that each app words from its own strings, as it words an error code. The server's words win where a row carries both. A result with no name column is refused as unreadable.

`SettingMeasure::Total` marks a count the server has added to since it started. SQL Server's per-second counters answer `total`. A ratio is read over its base, as Performance Monitor shows it, as a percentage. A counter of any other type is left out.

The FFI exports `server_settings_support`, which says whether variables and status are available, and `server_variables` and `server_status`, each a read on an editor session of its own under `DefaultDeadlines::METADATA`, through the same helper the process list's action reads its list with (core 0137). PostgreSQL reads `pg_settings`, `pg_stat_database`, `pg_stat_bgwriter` and, on 17 and later, `pg_stat_checkpointer`. MySQL and MariaDB read `SHOW GLOBAL VARIABLES` and `SHOW GLOBAL STATUS`. SQL Server reads `sys.configurations`, a curated set of `sys.dm_os_performance_counters`, and `sys.dm_os_sys_info`.

## Rationale

- One reader for every engine, with the statement and its column names owned by the engine's dialect.
- `SHOW GLOBAL` on MySQL and MariaDB gives the whole status set, in the server's own spelling, and needs no extra privilege. An editor session sends it as typed; the pool prepares every statement, and which `SHOW` a server prepares depends on its release.
- A key keeps the core free of a language, as an error code does (core principle 5), and leaves the server's own words untouched.
- A per-second counter read once is a lifetime count, which a list that shows it as is would present as a rate. A ratio and its base read in one statement give the percentage Performance Monitor shows, so it needs no second reading.
- A read that never answers ends at the metadata deadline as `driver.timeout`, so an app waiting on it can say so.

## Consequences

- Variables and status are read-only. Nothing here changes a server setting.
- A counter that needs two readings shows the total its single reading gives, marked as one. No rate is computed.
- An app adds a string for each key a dialect answers.
- A low-privilege login can see fewer PostgreSQL settings or be refused a SQL Server DMV. The app shows that error rather than inventing values.
- An engine with no settings dialect offers no menu item. Its FFI calls answer `settings.unsupported`, and a malformed answer answers `settings.unreadable`.
