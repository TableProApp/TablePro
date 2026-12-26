# 0060: A server's databases are listed under its connection

- **Status**: Accepted; amends 0028 and 0030
- **Date**: 2026-12-26

## Context

A PostgreSQL or SQL Server connection sees the tables of one database. The sidebar showed only that database, so nothing said which others the server has. Open Database… listed them in a dialog, and each one opened as a second row beside the connection ([0030](0030-a-database-is-a-session-of-its-own.md)). On MySQL every database is in the sidebar already, as the connection's catalog covers them all.

## Decision

Where the connection's catalog describes one database at a time, the connection's row lists the server's databases.

- **The connection's own comes first**, marked Active, open over its schemas. The others follow by name, and the ones the server keeps for itself come last.
- **A closed database is a leaf.** Click it or press Enter to open it, as a closed connection connects ([0028](0028-sessions-share-a-window.md)). It then gets its expander and opens on its schemas. Nothing connects before that.
- **It is still a session of its own.** What 0030 decided about siblings holds. Only the place of the row changes: under the connection, not beside it. Eject on the row closes it, and folding the row does not.
- **The connection's own session reads the list**, with the same metadata request the editor's database menu makes, and reads it again on Refresh, after a reconnect and when a database is created or dropped. Refresh on any of its databases asks for it too.
- **The server's own databases are hidden** until Show System Databases is on. It is one setting for the app (`show-system-databases`), in Preferences and in the menu of a database's row. One that is open is listed either way.
- **Search names databases too**, open or not, in a section for each connection.

A key-value engine keeps its numbered databases beside the connection. They have no names, schemas or tables to browse.

## Rationale

- **An expander would connect on a hover.** GTK expands a row a drag stays over for half a second. With an expander on a closed database, dragging a connection past it would open a network connection, which 0028 rules out.
- **The tree nests from the start.** The connection's own database has its row before the server answers, so the list landing late moves no row, and folds or deselects none. A list that cannot be read leaves that one row.
- **One setting, not one per connection.** Whether someone wants to see `template1` is about them, not about the server.

## Consequences

- Schemas on these engines are one level deeper than on the others.
- A connection that names no database shows Default Database until the server says which one it is.
- The databases open beside a connection open again at the next launch, as before.

## Alternatives considered

**Open a database when its row expands.** The issue asked for it, and a drag would open one, as above. Enter and a click do the same with one press.

**Load every database's schemas up front.** One connection per database, on servers that can hold thousands.

**Group the databases that are closed under a row of their own.** Another level to open for the thing people look for.
