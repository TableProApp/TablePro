# 0138: Server variables and status are read through the FFI

- **Status**: Accepted
- **Date**: 2026-12-15

## Context

PostgreSQL, MySQL/MariaDB and SQL Server each expose server variables and status counters in their own catalogs and with their own scope rules. Windows needs one read that returns the same rows on every engine, without a second mapper per app. The macOS app already has parts of this in its server dashboard.

## Decision

`ServerSettingsDialect` sits beside the other engine dialects, reached through `SqlDialect::settings()`. It is `None` for an engine whose settings the app does not show. It answers two statements, `variables_sql()` and `status_sql()`, and the column names each answers with.

An engine aliases its columns to `setting_name`, `setting_value`, `setting_category`, `setting_description` and `setting_unit`. Where a statement cannot take aliases, the dialect names the native columns instead. MySQL's `SHOW GLOBAL` statements do this. The core maps one row by those names (`ServerSettingColumns`, `setting_at`), turning numbers into text and reading a missing or empty optional value as absent. A result set with no name column is refused as unreadable.

The FFI exports `server_settings_support`, which says whether variables and status are available, and `server_variables` and `server_status`, each a read on an editor session of its own. PostgreSQL reads `pg_settings`, `pg_stat_database`, `pg_stat_bgwriter` and, on 17 and later, `pg_stat_checkpointer`. MySQL and MariaDB read `SHOW GLOBAL VARIABLES` and `SHOW GLOBAL STATUS`. SQL Server reads `sys.configurations`, a curated set of `sys.dm_os_performance_counters`, and `sys.dm_os_sys_info`.

## Rationale

- One reader for every engine, with the statement and its column names owned by the engine's dialect.
- `SHOW GLOBAL` on MySQL and MariaDB gives the whole status set and needs no extra privilege. Its native column names are part of the dialect, so the core does not special-case an engine.
- Version-specific catalog differences stay in the driver: PostgreSQL 17 moved checkpoint counters, MySQL 8 and MariaDB differ in their information schema.
- An editor session reads the statement in autocommit, so a workspace transaction never sees it.

## Consequences

- Variables and status are read-only. Nothing here changes a server setting.
- A counter is the raw value the server reports. A per-second or ratio counter is not presented as a rate without the samples a rate needs.
- A low-privilege login can see fewer PostgreSQL settings or be refused a SQL Server DMV. The app shows that error rather than inventing values.
- An engine with no settings dialect offers no menu item. Its FFI calls answer `settings.unsupported`, and a malformed answer answers `settings.unreadable`.