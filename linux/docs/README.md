# Linux docs

The reference for working on the Linux app. Start with [ARCHITECTURE.md](../ARCHITECTURE.md) for the crate graph and [CONTRIBUTING.md](../CONTRIBUTING.md) for the build; [features.md](features.md) says what is built, and the repository's [ROADMAP.md](../../ROADMAP.md) what is not.

## Guides

| Guide | What it covers |
|---|---|
| [core/docs/adding-drivers.md](../../core/docs/adding-drivers.md) | Adding an engine as a crate: the client library, capabilities, `Connection`, writes and editor sessions |
| [core/docs/error-handling.md](../../core/docs/error-handling.md) | The error types each layer returns and their categories |
| [error-handling.md](error-handling.md) | The text, logs and crash reports the app makes of errors |
| [state-management.md](state-management.md) | Where the application, window, workspace and tab state lives, and the rules every view follows |
| [storage.md](storage.md) | Which store holds which data: files, GSettings, the Secret Service and SQLite |
| [core/docs/storage.md](../../core/docs/storage.md) | The connection list, the query history and changing a stored format |
| [testing.md](testing.md) | The app's test suites, the manual passes and the CI workflows |
| [core/docs/testing.md](../../core/docs/testing.md) | The conformance and Docker tests |
| [toolkit-workarounds.md](toolkit-workarounds.md) | Each place the app steps around a GTK, libadwaita, GtkSourceView, IBus or gtk-rs defect, and when it can go |
| [troubleshooting.md](troubleshooting.md) | For users: saved passwords, SSH, Kerberos, logs, crash reports, bug reports and downgrades |
| [regression-tests.md](regression-tests.md) | The tests that guard each critical audit finding |
| [features.md](features.md) | What the app does today, area by area |
| [releasing.md](releasing.md) | The setup before the first release, the 0.1.0 release criteria, a release, a packaging fix and a fix release |
| [po/README.md](../po/README.md) | Marking strings for translation and generating the template |

## Drivers

| Engine | Page |
|---|---|
| PostgreSQL | [core/docs/drivers/postgresql.md](../../core/docs/drivers/postgresql.md) |
| MySQL and MariaDB | [core/docs/drivers/mysql.md](../../core/docs/drivers/mysql.md) |
| SQL Server | [core/docs/drivers/sql-server.md](../../core/docs/drivers/sql-server.md) |
| Oracle | [core/docs/drivers/oracle.md](../../core/docs/drivers/oracle.md) |
| ClickHouse | [core/docs/drivers/clickhouse.md](../../core/docs/drivers/clickhouse.md) |
| Cassandra and ScyllaDB | [core/docs/drivers/cassandra.md](../../core/docs/drivers/cassandra.md) |
| MongoDB | [core/docs/drivers/mongodb.md](../../core/docs/drivers/mongodb.md) |
| Redis | [core/docs/drivers/redis.md](../../core/docs/drivers/redis.md) |
| SQLite | [core/docs/drivers/sqlite.md](../../core/docs/drivers/sqlite.md) |
| libSQL and Turso | [core/docs/drivers/libsql.md](../../core/docs/drivers/libsql.md) |
| DuckDB | [core/docs/drivers/duckdb.md](../../core/docs/drivers/duckdb.md) |

## Decisions

[decisions/README.md](decisions/README.md) lists the decisions and says how to write one.
