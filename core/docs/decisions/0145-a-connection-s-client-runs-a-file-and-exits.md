# 0145: A connection's client runs a file and exits

- **Status**: Accepted; amends 0133 and 0138
- **Date**: 2026-12-16

## Context

[0133](0133-a-session-opens-its-own-client-in-a-terminal.md) and [0138](0138-mongodb-clickhouse-sql-server-and-oracle-open-their-own-clients.md) open a connection's client at its prompt. A user with a script that needs the client itself, for `\copy`, `.mode`, `SET SERVEROUTPUT` or a client's own error rules, had to paste it. A script on the command line would show in the process list and stop at the argument limit.

Measured on 2026-12-16 with psql 14 and 17, mysql 8.4 and 9.7, mariadb 11.4, sqlite3 3.54, mongosh 2.14, clickhouse-client 26.11, the ODBC 18 and Go 1.11 sqlcmd, and SQL*Plus 23.26:

- psql, sqlite3, clickhouse-client and sqlcmd run a last statement with no `;`. SQL*Plus keeps reading: an open statement takes the next lines, `EXIT` among them, and waits at the terminal.
- `mysql --execute="source <path>"` takes a path with spaces, and none with `;`. mysql 9 turned its own commands off by default, so `source` needs `commands`; `loose-commands` in an option file is silent on 8.4, and MariaDB's client warns about it.
- mysql and clickhouse-client stop at the first error with exit 1. psql, mariadb and sqlcmd go on and exit 0. sqlite3 goes on and exits 1. SQL*Plus goes on.
- mongosh given two files runs both in one scope and exits without `--shell`. It prints only what the file prints, never an expression's value.
- sqlcmd splits `-i` at a comma, and the Go build fails on a quote. Both read UTF-16 with a byte order mark. Without `-I` the ODBC one reads `"name"` as a string.
- redis-cli reads commands only from its standard input, which in a terminal tab is the terminal.

## Decision

- **A script beside the open.** `CliScript` is the SQL, and the database and schema of the tab it came from. `plan_cli_script` and `prepare_script` take it with what `plan_cli` and `prepare` take, and add the file and its flags to the same plan. `CliEngine::runs_files` is false for Redis, whose request is refused with `cli.file_mode_unsupported`; the offer carries `runs_files`.
- **The SQL is a credential file.** It is written as `run.sql`, or `run.js` for mongosh, into the launch's folder: 0600 in a 0700 folder, or the account's own DACL on Windows, gone with the folder when the client exits. Only its path is an argument. `Debug` prints its size alone.
- **Each client's own file mode.**

  | Client | Added |
  | --- | --- |
  | psql | `--pset=pager=off`, `--command=SET search_path TO "<schema>"` when the tab names one, `--file`; `PGCLIENTENCODING=UTF8` |
  | mysql, mariadb | `--default-character-set=utf8mb4 --table --execute="source <path>"`; `loose-commands` in the option file but for MariaDB's client |
  | sqlite3 | `.read "<path>"` |
  | mongosh | `run.js` after `connect.js`, and no `--shell` |
  | clickhouse-client, clickhouse | `--format=PrettyCompact --queries-file` |
  | sqlcmd | `-I -i <path>`, the file in UTF-16 with its mark |
  | sqlplus | in `connect.sql`: `WHENEVER SQLERROR EXIT` around the login and the schema alone, `SET SQLBLANKLINES ON`, `@"<path>"`, then `.` and `EXIT`; `NLS_LANG=.AL32UTF8` |

- **A path the client would split is refused** with `cli.control_character` naming the credential folder: `;` and, off Windows, `\` for mysql, `,` and `"` for sqlcmd, `"` and `&` for sqlplus.
- **The tab's database moves the target.** A MongoDB login with no auth database of its own stays checked where the connection checks it.
- **SQL*Plus's last statement.** The macOS app, the only one with Oracle, gives it the `;` or `/` it lacks. One still open is ended unrun by the `.`, so the client always exits.
- **The same gate, asked about the file.** Read-Only refuses. A level that confirms asks once, before the keyring, and the question says the client runs the whole file without Safe Mode asking about each statement. The FFI checks the gate again as it opens. The macOS app, which opens a prompt again when the level changes under its start, stops a file that had started and says so: run again, it could write twice.
- **The app's menu.** The item stands with each editor's run commands, names the client where the platform's Open in does, and exists only while the terminal module is on and the client takes a file. It runs the whole text, never the selection. The tab keeps the output on screen once the client exits, and Run Again runs the same text again through every check.

## Consequences

- The file runs on a connection of the client's own: the app's temporary tables, settings and open transaction are not there.
- What follows an error is the client's rule, and so is the exit code. psql exits 0 after a failed statement, so the tab never calls a clean exit a success.
- A transaction the file leaves open ends as the client ends it: SQL*Plus commits on `EXIT`, and the server rolls back the others'.
- `:name`, `&name` and `$(name)` go as typed, and mean what the client makes of them.
- The statements are in no query history, since the app never sees them run.
- `\i`, `.read` and `source` inside the file resolve from the client's working folder, not from where the query was saved.

## Alternatives considered

- **`psql -c` and its kind.** The SQL would be an argument every local account can read.
- **Standard input.** It is the terminal, which the client also asks for a missing password.
- **Stop at the first error everywhere.** Each client has its own switch for it, and the script can set it.
- **Type the script into an open prompt.** Echoed, slowed by the line editor, and no end to show.
- **Run the selection.** The run commands beside it read the selection, and a second reading of it is easy to get wrong on a write.
