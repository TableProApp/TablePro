# Oracle Database

Driver id `oracle`, crate `core/crates/drivers/oracle`. It runs on Oracle's own `oracledb` crate, from [our fork](https://github.com/TableProApp/rust-oracledb) of `26.0.0-beta.7`: pure Rust, the thin protocol, and no Instant Client to install. The contract it implements is in [adding-drivers.md](../adding-drivers.md).

The driver needs Oracle Database 11.2 or later. The fork is what adds 11.2 ([ADR 0153](../decisions/0153-oracle-11-2-through-a-fork-we-keep.md)).

## Signing in

A connection names a service or a SID, and signs in as itself, as `SYSDBA` or as `SYSOPER`. The Mac keeps these in fields of its own, and `core/crates/storage/src/connections/oracle.rs` reads and writes the same ones, so the connection syncs whole.

- An account whose password has only a 10G verifier signs in through the fork too. The server compares that password in capitals.
- A login in the last days of its password opens, with `ConnectionWarning::PasswordExpires`. Without a number of days, the password has expired and its profile sets no last day (ORA-28011).
- A name with a parenthesis, a quote, `=`, `\`, `#` or a space in it is refused before the login, because it goes into a connect descriptor.

## TLS

A new connection starts with TLS off, as Oracle's own clients do on port 1521, and on `VerifyFull` on port 2484. `Require` and `VerifyFull` take a client certificate beside the password. `VerifyFull` also takes a CA file and another server name, on every route.

The forms offer those three. Two more modes come from a connection the Mac saved (`tls_modes.rs`):

- `Prefer` connects without TLS and gives `ConnectionWarning::TlsNotUsed`, because the protocol has no TLS that is used only when offered. Only the Mac sends it to the driver. On the other apps a saved connection on Preferred opens as `Disable` ([core ADR 0168](../decisions/0168-a-connection-opens-by-the-fields-the-mac-reads.md)), and the session gives the same warning.
- `VerifyCa` checks that the certificate comes from the given CA file and not whose it is. Without a CA file it is refused. The session of the other apps refuses this mode (`UnsupportedTlsMode`).

A port that takes only TLS closes on a login in the clear without a word. The driver then tries a TLS handshake on that port, and reports `ServerRequiresTls` when it works.

## Network encryption

Oracle's own encryption, which a server can require in `sqlnet.ora` with no certificate. The client library refuses it, so the relay speaks it (`network_encryption/`) and shows the library a server that asked for nothing.

`OracleLogin::encryption` has the four levels of `SQLNET.ENCRYPTION_CLIENT`, for encryption and checksums alike. `Accepted` is the default: encrypted only when the server asks. With `Required`, a server that offers none is `ConfigError::OracleNetworkEncryption`, before anything of the login goes out. With TLS on, `Required` counts as `Accepted`, since the connection is encrypted already.

- The ciphers are AES with 256, 192 and 128 bits. The checksums are SHA-512, SHA-384, SHA-256, SHA-1 and MD5, and a server before 12.1 knows only the last two. The server picks. DES, 3DES and RC4 are never offered.
- A server with no level or algorithm in common refuses with ORA-12660 or ORA-12650, as `LoginRefused`.
- **A server with `SQLNET.ALLOW_WEAK_CRYPTO_CLIENTS=FALSE` refuses the login with ORA-12269.** It wants the newer exchange of Oracle's 2021 security patch, which the driver doesn't speak. TLS works there.
- **It doesn't prove who the server is.** The keys come from a Diffie-Hellman exchange nobody signs, so it stops someone who listens, not someone in between. Only TLS with `VerifyFull` does both.
- A packet gets longer when it is sealed, so a full one goes out as two.
- The checksums of each direction follow a stream of masks, which starts again at a reset marker. A packet that fails its check ends the connection, and so does one that came unsealed, other than a marker, a control packet or one with no data.
- A server takes the login in one packet (23ai) only in the clear, so the relay hides that offer from the library once it has negotiated.

## Connections

| Connection | Used for |
|---|---|
| Workspace pool, 4 connections (`WORKSPACE_POOL_MAX_SIZE`) | The sidebar, the grid, counts, saves |
| One connection per call | A read that runs long, such as an export, and the liveness check when every pool slot is busy |
| One connection per editor tab | `EditorSession`, whose transaction and session settings stay on it |

An account or a server can have room for one session only (ORA-02391, 00018, 00020, or a listener with no handler free). The Mac and iOS apps then use one for both: with `may_share_connection`, the editor session takes the driver's connection, and browsing runs on it between the person's statements. The debugger, `stream_read`, `stream_bound` and `write_batch` still need another.

Each connection sets `DDL_LOCK_TIMEOUT` to the lock timeout, so a blocked structure change reports the lock. Oracle has no such setting for row changes: the statement's own limit ends one that waits.

A pool member is rolled back before it is used again, which also finds a dead connection.

The crate's calls block, so each runs on Tokio's blocking pool.

## The relay

The crate opens a TCP address by itself and has no way to stop a running call. So each connection dials a small relay on `127.0.0.1` inside the app (`relay.rs`), and the relay talks to the server:

- It opens the stream through the target's transport, so an SSH tunnel works.
- It does the TLS, with rustls, and the [network encryption](#network-encryption). The certificate is checked against the server name, never the relay's address.
- It follows a listener's redirect through the same transport, and checks the certificate against the server it leads to unless the connection names one. A redirect it can't follow is `TransportError::Redirect`, with the address and a `RedirectProblem`. It runs the TLS handshake again when the listener hands the socket to a server process.
- It writes Oracle's break marker between two packets, which is how Stop works.

When the server's end fails, the relay keeps the reason. The client library sees only a closed socket.

## Stops and timeouts

`StopDelivery::OutOfBand(StopScope::Connection)`. Stop writes an INTERRUPT marker on the connection in use, with no second login. The server raises ORA-01013, and the connection and its open transaction survive.

- The marker names the connection, not the statement. A call sends one at most. A connection whose break got no answer isn't used again.
- No break is sent once a `COMMIT` or a `ROLLBACK` is on its way, the person's own included.
- Work on the CPU stops at once, a lock wait 3 or 6 seconds after it began to wait, and `DBMS_SESSION.SLEEP` when the server next looks, 2 to 9 seconds apart. Past the cancel grace the connection is dropped. An editor tab waits twice as long, since its transaction would go too.
- A server with `DISABLE_OOB=ON`, or with `BREAK_POLL_SKIP` raised, notices a break later while it waits for a lock.

| Server answer | Reported as |
|---|---|
| ORA-01013 | `Cancelled`, or `Timeout` when the deadline asked for it |
| ORA-01005, 01017, 28040 at login | `Auth` |
| ORA-01031, 01035, 01045, 28000, 28001, 28009 at login | `LoginRefused`, since typing the password again changes none of them |
| An unknown service or SID | `DatabaseNotFound` |
| Any other refusal of the listener, such as ORA-12516, 12520 or 12528 | `LoginRefused`, with that number |
| ORA-00054, 30006 | `Timeout { phase: LockWait }` |
| ORA-01456, 16000, 00372 | `ReadOnly(ServerRejected)` |
| ORA-00018, 00020 | `Busy(NoFreeConnection)` |
| ORA-00028, 01012, 01033, 01034, 01089, 01090, 01092, 02396, 03113, 03114, 03135 | `ConnectionLost` |

## Users and roles

`principals/` implements `PrincipalManagement`. It reads on the pool and plans changes as SQL, which the app runs.

- A login that can't read every `DBA_` view it needs reads the `ALL_`, `USER_` and `ROLE_` ones, which show what it may see. The driver asks on each read, since a login can be granted one view alone. The refusal is ORA-00942, ORA-01031 or, on 23ai, ORA-41900.
- Oracle's own accounts aren't listed. Its roles are, since those get granted.
- One statement can't grant a privilege on a table and on its column (ORA-01711), so the column goes in a second one.
- A role takes no object privilege `WITH GRANT OPTION` (ORA-01926), and never `UNLIMITED TABLESPACE`, `INDEX` or `REFERENCES` (ORA-01931). `plan_grant` refuses those itself, since 11.2 answers success to the last three. It records `UNLIMITED TABLESPACE` and drops the other two.
- The grants of a user or a role, as SQL, have every object a `GRANT` can name and the roles it holds. `fetch_grants` lists tables and views only.
- A column's privilege can't be revoked alone (ORA-01750), so the driver refuses it. Revoking the table's privilege takes the same privilege on its columns too.
- A drop has no `CASCADE`. A user who owns objects stays, with ORA-01922.
- Privileges on a whole schema (23ai) aren't read or granted.
- `ALTER SESSION SET CONTAINER` moves the editor's session and not the pool. `principal_database` names both containers, and the Mac app changes nothing while they differ.

## Read-only

`ReadOnlyEnforcement::LoginPrivileges`. Oracle has no read-only session, so the login's own privileges are the guarantee, and the connect dialog says so. A person's text on a read-only connection has to pass `statement_access(..) == Read`. An export refuses anything that isn't one query, on any connection. Without a sort, it reads a table in the order of its primary key.

The driver doesn't use `SET TRANSACTION READ ONLY`: a table read right after a structure change fails there with ORA-01466.

## Writes

- **Row changes** are `WriteAtomicity::Transactional`: a save is one transaction. An import sends up to 1,000 rows together. When the server refuses one, they are undone to a savepoint and go one by one, so the error names its row.
- **Structure changes** are `StatementByStatement`. Oracle commits before and after each one, so what ran before a failure stays. A row copy inside one is committed before the next step.
- A connection lost during a `COMMIT`, in a save or in an editor tab, is `CommitOutcomeUnknown`. There's nothing to ask the server afterwards (`CommitResolutionSupport::Unavailable`).

## Editor sessions

- A script runs one statement at a time, up to the first that fails.
- Each statement is committed as it ends, as in the Mac app. The locks of a `SELECT ... FOR UPDATE` go with it. `SET TRANSACTION`, `SAVEPOINT` and `LOCK TABLE` open a transaction, which then lasts until a `COMMIT`, a `ROLLBACK` or a structure change.
- What a block prints with `DBMS_OUTPUT`, and the errors and warnings of a unit, arrive as notices. The lines of one read are one notice.
- `DBMS_TRANSACTION` says whether a transaction is open. For a login that may not use it, one the script opened counts as open until a `COMMIT`, a `ROLLBACK` or a structure change ends it. A private temporary table made `ON COMMIT DROP DEFINITION`, or dropped, ends none.
- A value the driver can't send, such as a number of 41 digits, fails its statement alone. The session and its transaction stay.
- `EditorSession::schema` is the server's own answer. It comes with the output at the end of each run, so it follows an `ALTER SESSION SET CURRENT_SCHEMA` in the text, in a block or in a function a query calls. `use_schema` moves the session and leaves an open transaction alone.
- `held_state` asks each temporary table that keeps rows for the session whether it has any. From 18c it adds the private temporary tables. A table the login may not read isn't counted.
- `reopen` gives a lost session a new connection in the same schema, when all it ran was plain reads. It looks up the names of those queries, and a function, a view over one, a synonym to one or another user among them means no. The driver never does this by itself. A run that finds the connection closed sends nothing and ends in `ConnectionLost { during: Idle }`, so it can be run again after a `reopen`.
- The plans are Estimated, which doesn't run the statement, and Actual, which does.

## Catalog

`Connection::catalog_details` reads what the sidebar and a diagram of a whole schema need, a schema at a time (`catalog/details.rs`): table comments and partition counts, columns, foreign keys, whether a routine compiles, triggers of tables, schemas and the database, partitions, and the size of each schema. Sizes come from `DBA_SEGMENTS`, and a login that can't read it sees its own.

## SQL dump

`OracleDump` writes a SQL\*Plus script, 50 rows to a PL/SQL block. A comment at the top names the commands SQL\*Plus needs first, since no other client reads them.

SQL\*Plus looks for commands on every line, inside a string or a quoted name too. A line that is only `/` in a view's text ends the statement, and a `HOST` on the next line then runs on the machine of whoever loads the file. So `dump/client_text.rs` checks each statement. It rewords a comment that would split, and skips an object whose strings or names would (`DumpSkipReason::SplitsApart`). A value never spans lines, in a dump or in an export of rows.

The type, the default and the generated expression of a column, the condition of a check, the keys of an index and the next refresh of a materialized view are text from a server that go inside a statement for another one. `fragment.rs` checks that each is one expression, and the type has to parse. One that would close our brackets or add to the list is refused, in a structure change as in a dump, which skips the object. It isn't parsed as SQL: the catalogue keeps comments, and has syntax our parser doesn't read.

External tables, tables of objects and tables with a nested table are skipped too. The export names everything it skipped.

A dump writes a partitioned table as an ordinary one with all its rows, and names it with `DumpSkipReason::PartitioningNotCarried`.

`fetch_table_script` has nowhere to name what it skipped, so it fails instead: with `IncompleteTableScript` when a key, an index or a comment can't go in, as when the login can't see the table a foreign key points at, and with `PartitionedTableScript` for a partitioned table.

`fetch_object_script` gives any other object the same way: each statement as `client_text.rs` leaves it for SQL*Plus, with a materialized view's indexes in `after_rows`. It fails with `ScriptRunsCommands` where a line of a string or a name would run as a command. `fetch_object_definition` keeps the server's own text, for the editor.

`CREATE OR REPLACE VIEW` drops the triggers on the view. So the definition of a view with triggers comes with `EditorRefusal::LosesTriggers`, and the apps show it without opening it in the editor. A login sees another user's triggers only where it may, so this isn't certain for a view it doesn't own.

## Oracle 11.2

- **The dictionary.** Nothing marks Oracle's own accounts there, so `catalog/dictionary.rs` lists them. It also says what stands in for each column and view 12.1 added.
- **Paging** wraps the sorted read in two queries that count with `ROWNUM` (`OracleDialect::page_read`).
- **No identity columns.** A new table with one is refused before anything is sent, and the editor's `ctab` snippet has one.
- **Stop from the sessions list** ends a session. `ALTER SYSTEM CANCEL SQL` came with 18.
- **Checksums** are SHA-1 and MD5 only.

## Debugging PL/SQL

Behind the cargo feature `debugger`, off by default. `OracleConnection` is the `RoutineDebugger`, and `src/debugger/` holds two engines. Each session opens two connections of its own.

| | `DBMS_DEBUG_JDWP` | `DBMS_DEBUG` |
|---|---|---|
| How | The server connects back to a listener here (`CONNECT_TCP`). The second connection reads sources and line maps | The second connection attaches to the target and drives it |
| Needs | An address the server can reach, and from 12.1 on the `jdwp` privilege on that host (else ORA-24247) | Only the database connection, so it works through a tunnel |
| A stop while the routine runs | Closes the socket, which ends it with ORA-30687. A call that never returns to PL/SQL is killed | Kills the session, which takes `ALTER SYSTEM` |

- Automatic tries JDWP and falls back to `DBMS_DEBUG`, except on a missing privilege, which both need, and on an error nobody recognizes.
- The listener takes only the addresses the database host resolves to, and this computer's own behind SSH. A database on `127.0.0.1` or `::1` may connect back from either. The first peer that sends the JDWP greeting is kept.
- JDWP is plain TCP, whatever protects the connection. With TLS or network encryption in use the plan offers no address of this computer, so Automatic takes `DBMS_DEBUG`. An address a person types is used.
- An entry point's identity holds its signature. A start refuses one that no longer matches, or a unit that is no longer compiled for debugging: `debug.plan_outdated`.
- The first stop is the call our own block makes, two frames deep. A package's initialization may call the same subprogram before it, and runs on.
- A routine that ends is committed. One that raises, is stopped, or was never held at its first line (`debug.entry_missed`) is rolled back. JDWP never lets a target go on without a breakpoint on the entry point.
- A stop does not undo a COMMIT on its way. One the server refuses, for a deferred constraint, is the routine's own failure. One without an answer is a lost connection, and the stop says `Unconfirmed`.
- A stop answers within 3 seconds: `Ended` only when the server answered for the routine's own call, else `Unconfirmed` with the session's number and the statement that ends it.
- Both connections close when the routine ends, when it is stopped, and when a start fails or is cancelled. After ORA-30687 the server keeps the session's transaction and locks until its client goes, and it took 1 to 4 seconds more to free them.
- What a block hands back is written with `ASCIISTR`, so no character set or piece boundary changes a value. A CLOB result is cut after 1,000,000 characters, with an ellipsis.
- A wait of the `DBMS_DEBUG` supervisor lasts 1 second, so that a stop is seen between two. A question to a paused target gets 10: 11.2 took over 2 now and then, and a late answer leaves the two out of step.
- JDWP bytes come from whoever connects, so every length and count is checked against what was sent, and an event is at most 64 KB. Every loop over the server's answers has a limit.
- `DBMS_DEBUG` tells no variable's name, so `declaration_scan` reads the declarations a line sees from the source: a subprogram's, a trigger's, and those of a block that initializes a package.
- 11.2 numbers a trigger's lines from its `DECLARE` or `BEGIN`, and the source from its header. `DBMS_DEBUG`'s line numbers are moved to the source's.
- 11.2 reads no string of 1,000 characters through `DBMS_DEBUG`, and such a variable shows as unreadable.
- A plan compiles a package's body alone, so the specification's own variables show only once it is compiled for debugging too.
- The driver writes no variable, as in the Mac app.

## Values

- An empty CLOB or BLOB reads as NULL in the grid and the editor. A SQL dump tells them apart, and it writes JSON in Oracle's extended form, so a binary value or a timestamp inside keeps its type.
- `TIMESTAMP WITH TIME ZONE` reads as it was stored, in the grid and the editor: with its offset, or as text with its region, such as `2024-01-02 03:04:05.5 Europe/Paris`. In the hour a region's clock runs twice the text ends in `CET` or `CEST` too. Where one name covers both times, as in `Europe/Moscow` in 2014, or the name is a number, as in `Australia/Lord_Howe`, the value has its offset in place of the region. Oracle sends a region as a number, so the names are read once from `V$TIMEZONE_NAMES`. A login that can't read it, and a region nobody knows here, gets UTC.
- `TIMESTAMP WITH LOCAL TIME ZONE` reads in the session's time zone.
- A `BFILE` reads as the call that names it, `BFILENAME('DIRECTORY', 'file')`, and is edited as one.
- `XMLTYPE` is read as text with `NO INDENT`, so it is the text that was stored. 21c ignores that and adds line breaks and indents. An edited value holds up to 32,767 bytes, or 4,000 where `MAX_STRING_SIZE` is `STANDARD`.
- Oracle compares no LOB, `LONG`, JSON or XML value with `=`, so a filter offers only what works on each: text searches on a CLOB, JSON or XML column, and the NULL tests on a BLOB, BFILE or `LONG`.
- The driver asks `DBMS_SQL` for a query's columns before it runs it: `XMLTYPE` has to be read as text, and the crate aborts the process on an object type it hasn't met beside a LOB. A login that may not use `DBMS_SQL` reads no `XMLTYPE`, and has every object type it can see loaded first.
- A query that ends in `FOR UPDATE` reads no `XMLTYPE` either, because no query around it may hold the lock.
